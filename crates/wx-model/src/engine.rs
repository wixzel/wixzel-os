//! The local engine: `llama serve` from llama.cpp, started on demand with a
//! model whose hash was just checked, in its own sandbox, on a private Unix
//! socket, and stopped when idle or when memory runs low.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::config::LocalModel;
use crate::http;

const BWRAP: &str = "/usr/bin/bwrap";
const START_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Engine {
    program: PathBuf,
    /// A folder only this user can enter, for the engine's socket and log.
    dir: PathBuf,
    threads: Option<u32>,
    sandbox: bool,
    running: Option<Running>,
    pub in_flight: usize,
    pub last_used: Instant,
}

struct Running {
    child: Child,
    model: String,
}

/// The SHA-256 of a file, in hex.
pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl Engine {
    pub fn new(program: PathBuf, dir: PathBuf, threads: Option<u32>, sandbox: bool) -> Engine {
        Engine {
            program,
            dir,
            threads,
            sandbox,
            running: None,
            in_flight: 0,
            last_used: Instant::now(),
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.join("engine.sock")
    }

    /// The loaded model and the engine's PID.
    pub fn loaded(&mut self) -> Option<(String, u32)> {
        if let Some(r) = &mut self.running
            && let Ok(Some(_)) = r.child.try_wait()
        {
            self.running = None;
        }
        self.running
            .as_ref()
            .map(|r| (r.model.clone(), r.child.id()))
    }

    /// Makes sure `name` is loaded: checks its hash, then starts the engine.
    pub fn ensure(&mut self, name: &str, model: &LocalModel) -> Result<(), String> {
        if self.loaded().is_some_and(|(m, _)| m == name) {
            return Ok(());
        }
        self.stop();
        let actual = file_sha256(&model.file)
            .map_err(|e| format!("model {name}: can't read {}: {e}", model.file.display()))?;
        if !actual.eq_ignore_ascii_case(&model.sha256) {
            return Err(format!(
                "model {name} failed its hash check (expected {}, found {actual}); \
                 refusing to load it",
                model.sha256
            ));
        }
        if !self.program.is_file() {
            return Err(format!(
                "the local engine isn't installed at {} (dev/fetch-llama.sh fetches it)",
                self.program.display()
            ));
        }
        let socket = self.socket();
        let _ = std::fs::remove_file(&socket);
        let log = File::create(self.dir.join("engine.log")).map_err(|e| e.to_string())?;
        let mut cmd = self.command(name, model)?;
        cmd.stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log);
        let mut child = spawn(cmd).map_err(|e| format!("can't start the engine: {e}"))?;
        let started = Instant::now();
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!(
                    "the engine stopped while loading {name} ({status}): {}",
                    self.log_tail()
                ));
            }
            if let Ok(s) = UnixStream::connect(&socket)
                && let Ok(r) = http::call(s, "GET", "/health", None)
                && r.status == 200
            {
                break;
            }
            if started.elapsed() > START_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "the engine didn't start in time: {}",
                    self.log_tail()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.running = Some(Running {
            child,
            model: name.to_owned(),
        });
        self.last_used = Instant::now();
        Ok(())
    }

    fn command(&self, name: &str, model: &LocalModel) -> Result<Command, String> {
        let real = |p: &Path| {
            p.canonicalize()
                .map_err(|e| format!("{}: {e}", p.display()))
        };
        let program = real(&self.program)?;
        let file = real(&model.file)?;
        let socket = self.socket();
        let threads = self.threads.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(2, |n| n.get().min(4) as u32)
        });
        let args: Vec<String> = vec![
            "serve".into(),
            "-m".into(),
            file.display().to_string(),
            "--host".into(),
            socket.display().to_string(),
            "--no-webui".into(),
            "--offline".into(),
            "-c".into(),
            model.context.to_string(),
            "-np".into(),
            "1".into(),
            "-t".into(),
            threads.to_string(),
            "-a".into(),
            name.into(),
            // No thinking before the answer. Qwen3 and other reasoning models
            // write a long hidden chain first, which took minutes on the Pi
            // 5's CPU for a one-line request (m4-pi-issues R2.30).
            "--reasoning".into(),
            "off".into(),
        ];
        if !self.sandbox || !Path::new(BWRAP).is_file() {
            let mut c = Command::new(&program);
            c.args(&args);
            return Ok(c);
        }
        // No network, nothing of the user's: the program, the model, and its
        // own folder for the socket.
        let s = |p: &Path| p.display().to_string();
        let bin_dir = program.parent().ok_or("the engine has no folder")?;
        let mut c = Command::new(BWRAP);
        c.args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--symlink",
            "usr/bin",
            "/bin",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--ro-bind-try",
            "/sys/devices/system/cpu",
            "/sys/devices/system/cpu",
        ]);
        c.args(["--ro-bind", &s(bin_dir), &s(bin_dir)]);
        c.args(["--ro-bind", &s(&file), &s(&file)]);
        c.args(["--bind", &s(&self.dir), &s(&self.dir)]);
        c.arg("--").arg(&program).args(&args);
        c.env_clear();
        Ok(c)
    }

    /// The end of the engine's log, for error messages.
    fn log_tail(&self) -> String {
        let Ok(mut f) = File::open(self.dir.join("engine.log")) else {
            return String::new();
        };
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(600)));
        let mut s = String::new();
        let _ = f.read_to_string(&mut s);
        s.trim().replace('\n', " | ")
    }

    pub fn stop(&mut self) {
        if let Some(mut r) = self.running.take() {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
        let _ = std::fs::remove_file(self.socket());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

type SpawnRequest = (Command, mpsc::Sender<std::io::Result<Child>>);

/// Starts `cmd` from one thread that lives as long as the service. The
/// engine's sandbox dies with its parent (`--die-with-parent`), and Linux
/// takes "parent" to mean the thread that started it: started from a
/// request's thread, the engine would die when that request ended.
fn spawn(cmd: Command) -> std::io::Result<Child> {
    static SPAWNER: OnceLock<Mutex<mpsc::Sender<SpawnRequest>>> = OnceLock::new();
    let tx = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SpawnRequest>();
        std::thread::spawn(move || {
            for (mut cmd, reply) in rx {
                let _ = reply.send(cmd.spawn());
            }
        });
        Mutex::new(tx)
    });
    let (reply, answer) = mpsc::channel();
    tx.lock()
        .unwrap_or_else(|p| p.into_inner())
        .send((cmd, reply))
        .map_err(|_| std::io::Error::other("the spawner thread is gone"))?;
    answer
        .recv()
        .map_err(|_| std::io::Error::other("the spawner thread is gone"))?
}

/// `MemAvailable` in MB, from /proc/meminfo.
pub fn mem_available_mb() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

/// Resident memory of a process in KB.
pub fn rss_kb(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = text.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Resident memory of a process and all its descendants in KB (the engine
/// runs under bubblewrap, so its PID is bubblewrap's).
pub fn tree_rss_kb(root: u32) -> u64 {
    let mut parents = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for e in dir.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                continue;
            };
            // The fields after the command name, which may hold spaces.
            let ppid = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(1))
                .and_then(|p| p.parse::<u32>().ok());
            if let Some(ppid) = ppid {
                parents.push((pid, ppid));
            }
        }
    }
    let mut tree = vec![root];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(parents.iter().filter(|(_, pp)| *pp == p).map(|(c, _)| *c));
        i += 1;
    }
    tree.iter().filter_map(|p| rss_kb(*p)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_answers_without_thinking_first() {
        let dir = std::env::temp_dir().join(format!("wx-model-args-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.gguf");
        std::fs::write(&file, b"x").unwrap();
        let engine = Engine::new(file.clone(), dir.clone(), Some(2), false);
        let model = LocalModel {
            file,
            sha256: String::new(),
            context: 4096,
        };
        let c = engine.command("small", &model).unwrap();
        let args: Vec<String> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--reasoning" && w[1] == "off"),
            "{args:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashes_files() {
        let p = std::env::temp_dir().join(format!("wx-model-hash-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            file_sha256(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(&p);
    }
}
