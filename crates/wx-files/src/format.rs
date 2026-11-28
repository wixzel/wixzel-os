//! Sizes, dates and the drive bar's words, as the window writes them.

use std::time::{SystemTime, UNIX_EPOCH};

/// "820 bytes", "14 KB", "2.4 MB", "1.2 GB" (powers of 1000, as drives are
/// sold, so a 32 GB stick reads 32 GB).
pub fn size(bytes: u64) -> String {
    const U: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return if bytes == 1 {
            "1 byte".into()
        } else {
            format!("{bytes} bytes")
        };
    }
    let mut v = bytes as f64 / 1000.0;
    let mut u = 0;
    while v >= 999.5 && u < U.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 10.0 && u > 0 {
        format!("{:.1} {}", v, U[u])
    } else {
        format!("{:.0} {}", v, U[u])
    }
}

/// "1 item", "12 items".
pub fn items(n: u64) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// Gigabytes for the drive bar: whole numbers from 10 up, one decimal below.
fn gb(bytes: u64) -> String {
    let v = bytes as f64 / 1e9;
    if v >= 9.95 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.1}");
        s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
    }
}

/// "12 of 32 GB free".
pub fn free_of(free: u64, total: u64) -> String {
    format!("{} of {} GB free", gb(free), gb(total))
}

/// The local time zone's offset from UTC in seconds, read once from
/// `date +%z` (the shell does the same, to avoid a time-zone library).
pub fn local_offset() -> i64 {
    let out = std::process::Command::new("date").arg("+%z").output();
    let s = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    parse_offset(&s)
}

/// "+0530" → 19800; anything else → 0.
pub fn parse_offset(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() != 5 || !(b[0] == b'+' || b[0] == b'-') {
        return 0;
    }
    let (Ok(h), Ok(m)) = (s[1..3].parse::<i64>(), s[3..5].parse::<i64>()) else {
        return 0;
    };
    let v = h * 3600 + m * 60;
    if b[0] == b'-' { -v } else { v }
}

/// Days since 1970-01-01 to (year, month, day) (Howard Hinnant's civil
/// from days).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When something was modified, from where `now` is: "Today 14:02",
/// "Yesterday 09:15", "12 Nov", or "12 Nov 2025" in another year.
pub fn modified(t: Option<SystemTime>, now: SystemTime, offset: i64) -> String {
    let Some(t) = t else { return String::new() };
    let secs = |x: SystemTime| match x.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let (s, n) = (secs(t) + offset, secs(now) + offset);
    let (day, today) = (s.div_euclid(86_400), n.div_euclid(86_400));
    let hm = s.rem_euclid(86_400);
    let clock = format!("{:02}:{:02}", hm / 3600, hm % 3600 / 60);
    if day == today {
        return format!("Today {clock}");
    }
    if day == today - 1 {
        return format!("Yesterday {clock}");
    }
    let (y, m, d) = civil(day);
    let (ny, _, _) = civil(today);
    let mon = MONTHS[(m - 1) as usize];
    if y == ny {
        format!("{d} {mon}")
    } else {
        format!("{d} {mon} {y}")
    }
}

/// `YYYY-MM-DDThh:mm:ss` in local time, for a .trashinfo.
pub fn iso(t: SystemTime, offset: i64) -> String {
    let s = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + offset;
    let (y, m, d) = civil(s.div_euclid(86_400));
    let r = s.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        r / 3600,
        r % 3600 / 60,
        r % 60
    )
}
