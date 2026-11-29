//! Provider for `os.system.info`: OS name, CPU count, memory, disk, uptime,
//! load and battery, and all of it as plain lines of text (`summary`), the
//! string a plan's later step can use, such as the text of a file. Its
//! sandbox has a read-only `/sys` and nothing else extra.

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

/// "2 h 5 min", "3 days 4 h", "12 min".
fn uptime_text(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, h) => format!("{h} h {minutes} min"),
        (1, h) => format!("1 day {h} h"),
        (d, h) => format!("{d} days {h} h"),
    }
}

/// The information as plain lines, one fact a line.
fn summary(info: &Map<String, Value>) -> String {
    let n = |k: &str| info.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let gb = |mb: f64| mb / 1024.0;
    let mut lines = vec![
        format!(
            "System: {}",
            info.get("os").and_then(Value::as_str).unwrap_or("unknown")
        ),
        format!("Processors: {}", n("cpu_count")),
        format!(
            "Memory: {:.1} GB free of {:.1} GB",
            gb(n("memory_available_mb")),
            gb(n("memory_total_mb"))
        ),
        format!(
            "Disk: {} GB free of {} GB",
            n("disk_free_gb"),
            n("disk_total_gb")
        ),
        format!("Up for: {}", uptime_text(n("uptime_seconds") as u64)),
        format!("Load (1 min): {}", n("load_1m")),
    ];
    if let Some(status) = info.get("battery_status").and_then(Value::as_str) {
        lines.push(format!("Battery: {}% ({status})", n("battery_percent")));
    }
    lines.join("\n") + "\n"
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
        let text = summary(&info);
        info.insert("summary".into(), text.into());
        Ok(Value::Object(info))
    })
}

#[cfg(test)]
mod tests {
    use super::{meminfo_mb, summary, uptime_text};
    use serde_json::json;

    #[test]
    fn parses_meminfo() {
        let m = "MemTotal:        3051204 kB\nMemFree:  100 kB\nMemAvailable:    2048000 kB\n";
        assert_eq!(meminfo_mb(m, "MemTotal"), 2979);
        assert_eq!(meminfo_mb(m, "MemAvailable"), 2000);
        assert_eq!(meminfo_mb(m, "Missing"), 0);
    }

    #[test]
    fn says_it_all_in_plain_lines() {
        let info = json!({ "os": "Fedora Linux 44", "cpu_count": 4,
            "memory_total_mb": 8192, "memory_available_mb": 5120,
            "disk_total_gb": 58.0, "disk_free_gb": 40.2, "uptime_seconds": 7_500,
            "load_1m": 0.4, "battery_percent": 80, "battery_status": "charging" });
        assert_eq!(
            summary(info.as_object().unwrap()),
            "System: Fedora Linux 44\nProcessors: 4\nMemory: 5.0 GB free of 8.0 GB\n\
             Disk: 40.2 GB free of 58 GB\nUp for: 2 h 5 min\nLoad (1 min): 0.4\n\
             Battery: 80% (charging)\n"
        );
        assert_eq!(uptime_text(720), "12 min");
        assert_eq!(uptime_text(86_400 * 3 + 3_600 * 4), "3 days 4 h");
    }
}
