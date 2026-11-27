//! Provider for `git.push` (docs/milestones/m2-os-mcp.md): pushes one branch
//! of the agent's project to an SSH URL the user approved.
//!
//! The repository is the agent's, so nothing in it is trusted: no hook,
//! config or attribute of it is read. The branch's commit is read from the
//! refs directly, and git runs from an empty git directory of its own,
//! borrowing only the project's objects.

use std::os::fd::{AsRawFd, OwnedFd};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::{Error, Request, failed};

/// Where the provider's sandbox puts the SSH agent and known hosts (capd's
/// `sandbox::SSH_AGENT` and `KNOWN_HOSTS`).
const SSH_AGENT: &str = "/run/wx/ssh-agent.sock";
const KNOWN_HOSTS: &str = "/run/wx/known_hosts";
const SCRATCH: &str = "/tmp/push.git";

/// ssh with nothing from any config file, and no host trusted on first use.
fn ssh_command() -> String {
    [
        "ssh",
        "-F /dev/null",
        "-o BatchMode=yes",
        "-o StrictHostKeyChecking=yes",
        &format!("-o UserKnownHostsFile={KNOWN_HOSTS}"),
        "-o GlobalKnownHostsFile=/dev/null",
        &format!("-o IdentityAgent={SSH_AGENT}"),
        "-o ProxyCommand=none",
        "-o PermitLocalCommand=no",
        "-o ControlMaster=no",
        "-o ControlPath=none",
        "-o UpdateHostKeys=no",
        "-o ConnectTimeout=10",
    ]
    .join(" ")
}

pub fn handle(mut request: Request) -> Result<Value, Error> {
    let repo = request.take_handle("/repo")?;
    let url = request.str("/url")?.to_owned();
    let branch = request.str("/branch")?.to_owned();
    // capd checked both against the schema; check again, cheaply, since
    // providers don't trust their input.
    if url.starts_with('-') || url.contains(char::is_whitespace) || !url.contains(['@', '/']) {
        return Err(Error::new("bad_request", "not an SSH URL"));
    }
    if branch.starts_with('-') || branch.contains("..") || branch.contains(char::is_whitespace) {
        return Err(Error::new("bad_request", "not a branch name"));
    }
    let commit = branch_commit(&repo, &branch)?;

    let git = |args: &[&str]| {
        let mut c = Command::new("/usr/bin/git");
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", "/tmp")
            .env("LANG", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "/usr/bin/false")
            .env("SSH_ASKPASS", "/usr/bin/false")
            .env("GIT_SSH_COMMAND", ssh_command())
            .env("SSH_AUTH_SOCK", SSH_AGENT)
            .stdin(Stdio::null());
        c
    };
    let init = git(&["init", "--bare", "-q", SCRATCH])
        .output()
        .map_err(failed)?;
    if !init.status.success() {
        return Err(Error::new("failed", "couldn't prepare the push"));
    }
    // git inherits the project's handle and finds the objects through it;
    // the project itself is outside this sandbox's view.
    rustix::io::fcntl_setfd(&repo, rustix::io::FdFlags::empty()).map_err(failed)?;
    let objects = format!("/proc/self/fd/{}/.git/objects", repo.as_raw_fd());
    let refspec = format!("{commit}:refs/heads/{branch}");
    let out = git(&[
        &format!("--git-dir={SCRATCH}"),
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.ssh.allow=always",
        "-c",
        "core.hooksPath=/dev/null",
        "push",
        "--porcelain",
        "--no-verify",
        "--no-recurse-submodules",
        "--",
        &url,
        &refspec,
    ])
    .current_dir("/tmp")
    .env("GIT_OBJECT_DIRECTORY", &objects)
    .output()
    .map_err(failed)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let flag = stdout
        .lines()
        .find(|l| l.ends_with(&format!("refs/heads/{branch}")) || l.contains(&refspec))
        .and_then(|l| l.chars().next());
    let result = match (out.status.success(), flag) {
        (true, Some('=')) => "up to date",
        (true, Some('*')) => "created",
        (true, _) => "pushed",
        (false, Some('!')) => {
            return Err(Error::new(
                "rejected",
                format!(
                    "the remote refused it (not a fast-forward?): {}",
                    tail(&stdout)
                ),
            ));
        }
        (false, _) => {
            return Err(Error::new(
                "failed",
                tail(&String::from_utf8_lossy(&out.stderr)),
            ));
        }
    };
    Ok(json!({ "url": url, "branch": branch, "commit": commit, "result": result }))
}

/// The branch's commit, from `.git/refs/heads/` or `packed-refs`.
fn branch_commit(repo: &OwnedFd, branch: &str) -> Result<String, Error> {
    let git_dir = format!("/proc/self/fd/{}/.git", repo.as_raw_fd());
    let meta = std::fs::symlink_metadata(&git_dir)
        .map_err(|_| Error::new("not_a_repository", "the project has no .git folder"))?;
    if !meta.is_dir() {
        return Err(Error::new(
            "not_a_repository",
            "the project's .git isn't a folder (worktrees aren't supported yet)",
        ));
    }
    let is_commit =
        |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if let Ok(text) = std::fs::read_to_string(format!("{git_dir}/refs/heads/{branch}")) {
        let sha = text.trim();
        if is_commit(sha) {
            return Ok(sha.to_owned());
        }
        return Err(Error::new(
            "failed",
            format!("refs/heads/{branch} isn't a commit"),
        ));
    }
    let packed = std::fs::read_to_string(format!("{git_dir}/packed-refs")).unwrap_or_default();
    let wanted = format!("refs/heads/{branch}");
    packed
        .lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(sha, name)| *name == wanted && is_commit(sha))
        .map(|(sha, _)| sha.to_owned())
        .ok_or_else(|| Error::new("not_found", format!("there's no branch {branch}")))
}

/// The last lines of git's output, for an error message: printable, short.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let last = lines[lines.len().saturating_sub(3)..].join(" / ");
    last.chars().filter(|c| !c.is_control()).take(300).collect()
}
