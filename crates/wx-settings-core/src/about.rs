//! About this computer: what Settings › About shows, from os-release,
//! the device tree, /proc/meminfo and the disk.

/// `PRETTY_NAME`, or `NAME VERSION`, from os-release text.
pub fn os_version(os_release: &str) -> (String, String) {
    let get = |k: &str| {
        os_release.lines().find_map(|l| {
            let v = l.strip_prefix(k)?.strip_prefix('=')?;
            Some(v.trim().trim_matches('"').to_owned())
        })
    };
    let name = get("NAME").unwrap_or_else(|| "Wixzel OS".into());
    let version = get("VERSION")
        .or_else(|| get("VERSION_ID"))
        .unwrap_or_default();
    (name, version)
}

/// The board's name from `/proc/device-tree/model` ("Raspberry Pi 5 Model
/// B Rev 1.0", with a trailing NUL), shortened to "Raspberry Pi 5".
pub fn device_model(raw: &str) -> String {
    let m = raw.trim_end_matches('\0').trim();
    let m = m.split(" Model ").next().unwrap_or(m);
    m.to_owned()
}

/// Total memory from `/proc/meminfo`, in bytes.
pub fn mem_total(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|l| {
        let kb: u64 = l
            .strip_prefix("MemTotal:")?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse()
            .ok()?;
        Some(kb * 1024)
    })
}

/// Memory as it's sold: a board whose kernel sees 7.9 GiB is an "8 GB"
/// board. Memory well short of a sold size (a VM's 4.8 GiB) is shown as is.
pub fn mem_label(bytes: u64) -> String {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    match [1u32, 2, 4, 8, 16, 32, 64]
        .into_iter()
        .find(|g| gib <= f64::from(*g))
    {
        Some(g) if gib >= f64::from(g) * 0.85 => format!("{g} GB"),
        _ if gib < 10.0 => format!("{gib:.1} GB"),
        _ => format!("{} GB", gib.round() as u64),
    }
}

/// "6.1 GB", "58 GB": one decimal under 10.
pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 10.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} GB", g.round() as u64)
    }
}

/// About this computer, as plain words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    /// "Wixzel OS 0.1".
    pub version: String,
    /// "Raspberry Pi 5", or empty when the board doesn't say.
    pub model: String,
    /// "8 GB".
    pub memory: String,
    /// "21 GB of 58 GB used".
    pub disk: String,
}

/// Reads it. `disk` is a folder on the system's disk to measure (`/` in
/// Settings, `/usr` in a provider's sandbox, whose `/` is its own).
pub fn read(disk: &std::path::Path) -> About {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let (name, version) = os_version(&read("/etc/os-release"));
    let version = if version.is_empty() {
        name
    } else {
        format!("{name} {version}")
    };
    let disk = rustix::fs::statvfs(disk)
        .map(|s| {
            let total = s.f_blocks * s.f_frsize;
            let used = total.saturating_sub(s.f_bavail * s.f_frsize);
            format!("{} of {} used", gb(used), gb(total))
        })
        .unwrap_or_default();
    About {
        version,
        model: device_model(&read("/proc/device-tree/model")),
        memory: mem_total(&read("/proc/meminfo"))
            .map(mem_label)
            .unwrap_or_default(),
        disk,
    }
}
