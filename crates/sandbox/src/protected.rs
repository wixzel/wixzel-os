//! Locations in a user's home that an agent never sees. Each is covered with
//! an empty folder or an empty file inside the sandbox, so reading it finds
//! nothing. Threat T1 in docs/threat-model.md.

/// A path relative to the home folder.
#[derive(Clone, Copy, Debug)]
pub struct Location {
    pub path: &'static str,
    /// What it usually is. The sandbox covers whatever is actually there:
    /// a folder with an empty folder, anything else with an empty file.
    pub dir: bool,
    pub why: &'static str,
}

const fn dir(path: &'static str, why: &'static str) -> Location {
    Location {
        path,
        dir: true,
        why,
    }
}

const fn file(path: &'static str, why: &'static str) -> Location {
    Location {
        path,
        dir: false,
        why,
    }
}

pub const LOCATIONS: &[Location] = &[
    dir(".ssh", "SSH keys"),
    dir(".gnupg", "GPG keys"),
    dir(".password-store", "pass passwords"),
    dir(".local/share/keyrings", "the desktop keyring"),
    dir(".aws", "AWS credentials"),
    dir(".azure", "Azure credentials"),
    dir(".config/gcloud", "Google Cloud credentials"),
    dir(".kube", "Kubernetes credentials"),
    dir(".docker", "container registry logins"),
    dir(".config/containers", "container registry logins"),
    dir(".config/gh", "the GitHub CLI token"),
    dir(".config/hub", "the hub token"),
    file(".netrc", "passwords for hosts"),
    file(".git-credentials", "git passwords"),
    file(".npmrc", "npm tokens"),
    file(".pypirc", "PyPI tokens"),
    file(".cargo/credentials.toml", "the crates.io token"),
    dir(".mozilla", "Firefox profiles: cookies and passwords"),
    dir(".config/google-chrome", "Chrome profiles"),
    dir(".config/chromium", "Chromium profiles"),
    dir(".config/BraveSoftware", "Brave profiles"),
    dir(".local/state/wixzel", "Wixzel's audit log"),
    dir(".config/wixzel", "Wixzel's policy and settings"),
    dir(".local/share/wixzel", "every agent's private home layer"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_relative_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for l in LOCATIONS {
            assert!(
                !l.path.starts_with('/') && !l.path.contains(".."),
                "{}",
                l.path
            );
            assert!(seen.insert(l.path), "{} twice", l.path);
        }
    }
}
