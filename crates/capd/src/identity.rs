//! Who is calling, from kernel facts only (ADR-0007, architecture §4.3).

/// The caller of one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// `uid/<uid>`, `agent/<name>` or `unidentified`.
    pub id: String,
    /// The agent's task, or `-`.
    pub task: String,
    pub pid: i32,
    pub uid: u32,
}

/// Where the OS launcher puts agent scopes. Only the system manager can create
/// units here, so a process can't name itself an agent.
pub const AGENTS_SLICE: &str = "/wx.slice/wx-agents.slice/";

/// Identifies the process `pid`, owned by `uid` according to `SO_PEERCRED`.
pub fn subject_for(pid: i32, uid: u32) -> Subject {
    let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok();
    from_cgroup(cgroup.as_deref(), pid, uid)
}

/// Identifies a caller from the contents of its `/proc/<pid>/cgroup`.
pub fn from_cgroup(cgroup: Option<&str>, pid: i32, uid: u32) -> Subject {
    let path = cgroup.and_then(|c| c.lines().find_map(|line| line.strip_prefix("0::")));
    let (id, task) = match path.and_then(|p| p.strip_prefix(AGENTS_SLICE)) {
        None => (format!("uid/{uid}"), "-".to_owned()),
        Some(scope) => match parse_scope(scope) {
            Some((agent, task)) => (format!("agent/{agent}"), task.to_owned()),
            None => ("unidentified".to_owned(), "-".to_owned()),
        },
    };
    Subject { id, task, pid, uid }
}

/// `wx-agent-<agent>-<task>.scope` → (agent, task).
fn parse_scope(scope: &str) -> Option<(&str, &str)> {
    let name = scope.strip_suffix(".scope")?.strip_prefix("wx-agent-")?;
    let (agent, task) = name.split_once('-')?;
    let agent_ok = (1..=32).contains(&agent.len())
        && agent
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let task_ok = (1..=64).contains(&task.len())
        && task
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (agent_ok && task_ok).then_some((agent, task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_processes_are_their_uid() {
        let s = from_cgroup(
            Some("0::/user.slice/user-1000.slice/session-2.scope\n"),
            7,
            1000,
        );
        assert_eq!(s.id, "uid/1000");
        assert_eq!(s.task, "-");
    }

    #[test]
    fn agents_are_identified_by_their_scope() {
        let s = from_cgroup(
            Some("0::/wx.slice/wx-agents.slice/wx-agent-claude-fix-login.scope\n"),
            7,
            1000,
        );
        assert_eq!(s.id, "agent/claude");
        assert_eq!(s.task, "fix-login");
    }

    #[test]
    fn malformed_agent_scopes_are_unidentified() {
        for scope in [
            "wx-agent-claude.scope",
            "wx-agent-Claude-x.scope",
            "other.scope",
            "wx-agent-a-b/c.scope",
        ] {
            let cg = format!("0::{AGENTS_SLICE}{scope}");
            assert_eq!(
                from_cgroup(Some(&cg), 7, 1000).id,
                "unidentified",
                "{scope}"
            );
        }
    }

    #[test]
    fn unreadable_cgroup_is_just_the_uid() {
        assert_eq!(from_cgroup(None, 7, 1000).id, "uid/1000");
    }

    #[test]
    fn this_process_is_identified() {
        let pid = rustix::process::getpid().as_raw_nonzero().get();
        let uid = rustix::process::getuid().as_raw();
        let s = subject_for(pid, uid);
        assert_eq!(s.uid, uid);
    }
}
