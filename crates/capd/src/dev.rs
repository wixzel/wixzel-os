//! Helpers for tests, the attack suite and the dev VM. Not used by the broker.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

use crate::client::Client;
use crate::server::{Config, Homes, Server};

/// A new, empty folder under the system temp folder, deleted when dropped.
pub struct TempDir(PathBuf);

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn temp_dir(label: &str) -> TempDir {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("wx-{label}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    TempDir(dir)
}

/// Fills in a manifest template: points `provider.exec` at `exec` and pins its hash.
pub fn pin(template: &Value, exec: &Path) -> Value {
    let bytes = std::fs::read(exec).unwrap_or_else(|e| panic!("{}: {e}", exec.display()));
    let mut m = template.clone();
    m["provider"]["exec"] = exec.display().to_string().into();
    m["provider"]["sha256"] = crate::sha256_hex(&bytes).into();
    m
}

/// A broker running in this process, on its own socket and state folder.
/// The folder is deleted when the `TestBroker` is dropped.
pub struct TestBroker {
    pub dir: TempDir,
    pub socket: PathBuf,
    pub home: PathBuf,
    pub refused: Vec<String>,
    pub loaded: Vec<String>,
    /// capd's state folder.
    pub state: PathBuf,
}

/// What a test broker can be started with.
pub struct Options {
    pub ssh_agent: Option<PathBuf>,
    /// The model service's control socket (a stand-in in tests).
    pub models: Option<PathBuf>,
    pub confirm_wait: std::time::Duration,
    /// Where the state, policy and manifests go, instead of the test's own
    /// folder: for tests that put them where the real system does.
    pub state: Option<PathBuf>,
    /// Every caller's home folder, instead of one in the test's folder.
    pub home: Option<PathBuf>,
    /// The session's runtime folder, for `session` providers.
    pub runtime: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            ssh_agent: None,
            models: None,
            confirm_wait: std::time::Duration::from_secs(10),
            state: None,
            home: None,
            runtime: None,
        }
    }
}

impl TestBroker {
    /// Starts a broker with these manifests and policy. `home` stands in for
    /// every caller's home folder.
    pub fn start(manifests: &[Value], policy: &Value) -> TestBroker {
        TestBroker::start_with(manifests, policy, Options::default())
    }

    /// The same, with `ssh_agent` as the user's SSH agent socket.
    pub fn start_with_ssh(
        manifests: &[Value],
        policy: &Value,
        ssh_agent: Option<PathBuf>,
    ) -> TestBroker {
        let options = Options {
            ssh_agent,
            ..Options::default()
        };
        TestBroker::start_with(manifests, policy, options)
    }

    pub fn start_with(manifests: &[Value], policy: &Value, options: Options) -> TestBroker {
        let dir = temp_dir("capd");
        let root = options.state.clone().unwrap_or_else(|| dir.to_path_buf());
        let manifest_dir = root.join("manifests");
        let home = options.home.clone().unwrap_or_else(|| dir.join("home"));
        std::fs::create_dir_all(&manifest_dir).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        for (i, m) in manifests.iter().enumerate() {
            std::fs::write(manifest_dir.join(format!("{i:02}.json")), m.to_string()).unwrap();
        }
        let policy_path = root.join("policy.json");
        std::fs::write(&policy_path, policy.to_string()).unwrap();

        let config = Config {
            socket: dir.join("capd.sock"),
            manifests: manifest_dir,
            policy: policy_path,
            state: match &options.state {
                Some(state) => state.clone(),
                None => dir.join("state"),
            },
            homes: Homes::Fixed(home.clone()),
            tasks: dir.join("tasks"),
            ssh_agent: options.ssh_agent,
            confirm_wait: options.confirm_wait,
            context_key: root.join("context.key"),
            models: options.models,
            runtime: options.runtime,
        };
        let server = Server::bind(&config).unwrap_or_else(|e| panic!("capd: {e}"));
        let refused = server.refused().to_vec();
        let loaded = server.loaded().map(str::to_owned).collect();
        std::thread::spawn(move || server.run());
        TestBroker {
            state: config.state.clone(),
            socket: config.socket,
            home,
            refused,
            loaded,
            dir,
        }
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.socket).expect("connect to capd")
    }

    pub fn audit_dir(&self) -> PathBuf {
        self.state.join("audit")
    }
}

/// The subject this test process has, for writing grants.
pub fn my_subject() -> String {
    format!("uid/{}", rustix::process::getuid().as_raw())
}
