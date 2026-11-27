//! Who is calling, from kernel facts only (ADR-0007, ADR-0011).
//!
//! A connection on `capd`'s main socket is the user it comes from
//! (`SO_PEERCRED`). A connection on a task's socket is that task's agent:
//! only that socket is inside the agent's sandbox, so nothing the agent sends
//! can change who it is.

/// The caller of one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// `uid/<uid>` or `agent/<name>`.
    pub id: String,
    /// The agent's task, or `-`.
    pub task: String,
    pub pid: i32,
    pub uid: u32,
}

impl Subject {
    /// A caller on the main socket.
    pub fn user(pid: i32, uid: u32) -> Subject {
        Subject {
            id: format!("uid/{uid}"),
            task: "-".into(),
            pid,
            uid,
        }
    }

    /// A caller on a task's socket.
    pub fn agent(name: &str, task: &str, pid: i32, uid: u32) -> Subject {
        Subject {
            id: format!("agent/{name}"),
            task: task.into(),
            pid,
            uid,
        }
    }

    pub fn is_agent(&self) -> bool {
        self.id.starts_with("agent/")
    }
}

/// Agent names: 1 to 32 lowercase letters, digits and `-`, starting with a
/// letter, so they're safe in paths, unit names and policy subjects.
pub fn valid_agent_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_and_agents() {
        let u = Subject::user(7, 1000);
        assert_eq!((u.id.as_str(), u.task.as_str()), ("uid/1000", "-"));
        assert!(!u.is_agent());
        let a = Subject::agent("claude", "t1", 7, 1000);
        assert_eq!((a.id.as_str(), a.task.as_str()), ("agent/claude", "t1"));
        assert!(a.is_agent());
    }

    #[test]
    fn agent_names() {
        for ok in ["claude", "codex", "gemini-cli", "a1"] {
            assert!(valid_agent_name(ok), "{ok}");
        }
        for bad in ["", "Claude", "1abc", "-x", "a b", "a/b", "../a", "a.b"] {
            assert!(!valid_agent_name(bad), "{bad}");
        }
        assert!(!valid_agent_name(&"x".repeat(33)));
    }
}
