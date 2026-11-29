//! "It can use": an app's Flatpak permissions (its summary's
//! `metadata.permissions`) in plain words. Only what people would care
//! about is shown; Flatpak enforces all of it, the Store only describes it.

use serde_json::Value;

/// One line: the icon to draw beside it and the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub icon: &'static str,
    pub text: String,
}

fn list(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The folders a filesystem permission names ("xdg-download/Foo:ro" is
/// Downloads), or None when it's one we don't mention (config, runtime).
fn folder(fs: &str) -> Option<&'static str> {
    let base = fs.split(':').next().unwrap_or(fs);
    let base = base.split('/').next().unwrap_or(base);
    Some(match base {
        "xdg-download" => "Downloads",
        "xdg-pictures" => "Pictures",
        "xdg-music" => "Music",
        "xdg-videos" => "Videos",
        "xdg-documents" => "Documents",
        "xdg-desktop" => "Desktop",
        _ => return None,
    })
}

/// "A", "A and B", "A, B and C".
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [a] => (*a).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the app can use, most far-reaching first.
pub fn reach(perms: &Value) -> Vec<Reach> {
    let mut out = Vec::new();
    let fs = list(perms, "filesystems");
    let has = |name: &str| {
        fs.iter()
            .any(|f| f.split(':').next() == Some(name) && !f.ends_with(":deny"))
    };
    if has("host") || has("host-os") || has("/") {
        out.push(Reach {
            icon: "hard-drive",
            text: "All your files".into(),
        });
    } else if has("home") || fs.iter().any(|f| f.starts_with("~:") || f == "~") {
        out.push(Reach {
            icon: "folder",
            text: "Your home folder".into(),
        });
    } else {
        let mut named: Vec<&str> = Vec::new();
        for f in &fs {
            if let Some(n) = folder(f)
                && !named.contains(&n)
            {
                named.push(n);
            }
        }
        if !named.is_empty() {
            out.push(Reach {
                icon: "folder",
                text: and_list(&named),
            });
        }
    }
    let shared = list(perms, "shared");
    if shared.iter().any(|s| s == "network") {
        out.push(Reach {
            icon: "globe",
            text: "The internet".into(),
        });
    }
    let devices = list(perms, "devices");
    let sockets = list(perms, "sockets");
    if devices.iter().any(|d| d == "all") {
        out.push(Reach {
            icon: "microphone",
            text: "Your camera, microphone and other devices".into(),
        });
    } else if sockets.iter().any(|s| s == "pulseaudio") {
        out.push(Reach {
            icon: "microphone",
            text: "Sound and your microphone".into(),
        });
    }
    if sockets.iter().any(|s| s == "bluetooth") || devices.iter().any(|d| d == "bluetooth") {
        out.push(Reach {
            icon: "bluetooth",
            text: "Bluetooth".into(),
        });
    }
    if out.is_empty() {
        out.push(Reach {
            icon: "check-circle",
            text: "Only its own files".into(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn texts(v: Value) -> Vec<String> {
        reach(&v).into_iter().map(|r| r.text).collect()
    }

    #[test]
    fn whole_disk_comes_first_and_hides_folders() {
        let p = json!({"filesystems":["xdg-config/kdeglobals:ro","host","xdg-run/gvfs"],
            "shared":["ipc","network"],"devices":["all"],"sockets":["pulseaudio","x11"]});
        assert_eq!(
            texts(p),
            vec![
                "All your files",
                "The internet",
                "Your camera, microphone and other devices"
            ]
        );
    }

    #[test]
    fn named_folders_are_listed_once() {
        let p = json!({"filesystems":["xdg-videos","xdg-music:ro","xdg-pictures/Shots:create","xdg-music"],
            "sockets":["pulseaudio"]});
        assert_eq!(
            texts(p),
            vec!["Videos, Music and Pictures", "Sound and your microphone"]
        );
    }

    #[test]
    fn home_and_bluetooth() {
        let p = json!({"filesystems":["home"],"sockets":["bluetooth"]});
        assert_eq!(texts(p), vec!["Your home folder", "Bluetooth"]);
    }

    #[test]
    fn a_denied_path_isnt_access() {
        let p = json!({"filesystems":["host:deny"]});
        assert_eq!(texts(p), vec!["Only its own files"]);
    }

    #[test]
    fn nothing_much() {
        assert_eq!(
            texts(json!({"sockets":["wayland"]})),
            vec!["Only its own files"]
        );
        assert_eq!(texts(Value::Null), vec!["Only its own files"]);
    }
}
