//! Provider for `os.system.info`: OS name, CPU count, memory, disk, uptime,
//! load and battery. Its sandbox has a read-only `/sys` and nothing else extra.

use std::fs;

use serde_json::{Map, Value, json};
use wx_provider::{failed, serve};

/// A `Key:   123 kB` value from /proc/meminfo, in MiB.
fn meminfo_mb(meminfo: &str, key: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

fn first_number(path: &str) -> f64 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse().ok())
        .unwrap_or(0.0)
}

fn os_name() -> String {
    let release = fs::read_to_string("/usr/lib/os-release").unwrap_or_default();
    release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// The first battery in /sys/class/power_supply, if there is one.
fn battery() -> Option<(u64, String)> {
    for entry in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let dir = entry.path();
        let kind = fs::read_to_string(dir.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let percent = fs::read_to_string(dir.join("capacity"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let status = fs::read_to_string(dir.join("status"))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        return Some((
            percent,
            if status.is_empty() {
                "unknown".into()
            } else {
                status
            },
        ));
    }
    None
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn main() -> std::process::ExitCode {
    serve(|_request| {
        let meminfo = fs::read_to_string("/proc/meminfo").map_err(failed)?;
        // /usr is bound from the system's root filesystem, so this is its disk.
        let disk = rustix::fs::statvfs("/usr").map_err(failed)?;
        let gb = |blocks: u64| round1((blocks * disk.f_frsize) as f64 / 1e9);
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());

        let mut info = Map::new();
        info.insert("os".into(), os_name().into());
        info.insert("cpu_count".into(), cpus.into());
        info.insert(
            "memory_total_mb".into(),
            meminfo_mb(&meminfo, "MemTotal").into(),
        );
        info.insert(
            "memory_available_mb".into(),
            meminfo_mb(&meminfo, "MemAvailable").into(),
        );
        info.insert("disk_total_gb".into(), json!(gb(disk.f_blocks)));
        info.insert("disk_free_gb".into(), json!(gb(disk.f_bavail)));
        info.insert(
            "uptime_seconds".into(),
            (first_number("/proc/uptime") as u64).into(),
        );
        info.insert(
            "load_1m".into(),
            json!(round1(first_number("/proc/loadavg"))),
        );
        if let Some((percent, status)) = battery() {
            info.insert("battery_percent".into(), percent.into());
            info.insert("battery_status".into(), status.into());
        }
        Ok(Value::Object(info))
    })
}

#[cfg(test)]
mod tests {
    use super::meminfo_mb;

    #[test]
    fn parses_meminfo() {
        let m = "MemTotal:        3051204 kB\nMemFree:  100 kB\nMemAvailable:    2048000 kB\n";
        assert_eq!(meminfo_mb(m, "MemTotal"), 2979);
        assert_eq!(meminfo_mb(m, "MemAvailable"), 2000);
        assert_eq!(meminfo_mb(m, "Missing"), 0);
    }
}
