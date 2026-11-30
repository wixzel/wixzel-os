//! The disks Wixzel OS can go on, read from one `lsblk` call (ADR-0027,
//! "Steps 2–4"). Pure: tests feed it lsblk's JSON.

use serde_json::{Value, json};

/// "At least 32 GB", as disks are sold (decimal).
pub const MIN_BYTES: u64 = 32_000_000_000;
pub const MIB: u64 = 1024 * 1024;
/// The installer ISO's label (image/live/iso.yaml): the stick.
pub const STICK_LABEL: &str = "WIXZEL-OS";
/// Where the live initramfs mounts the stick.
pub const STICK_MOUNT: &str = "/run/initramfs/live";

/// What `lsblk` is asked for. `START` is in 512-byte units (sysfs).
pub const LSBLK_ARGS: &[&str] = &[
    "--json",
    "--bytes",
    "--output",
    "NAME,PATH,TYPE,SIZE,RM,RO,TRAN,MODEL,ID-LINK,PTTYPE,PARTTYPE,PARTUUID,UUID,FSTYPE,LABEL,START,MOUNTPOINTS",
];

pub const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const MS_BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
pub const MS_RESERVED: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";

/// The largest free stretch on a disk, whole MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Free {
    pub start_mib: u64,
    pub size_mib: u64,
}

/// The EFI system partition already on a disk (Windows' own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Esp {
    pub partuuid: String,
    /// The FAT volume id, for GRUB's `search --fs-uuid`.
    pub fs_uuid: String,
}

/// A disk Wixzel can go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// `/dev/disk/by-id/…`: the only name the install takes.
    pub id: String,
    /// `/dev/…`, what the by-id name must lead to.
    pub path: String,
    pub model: String,
    pub size: u64,
    /// Plugged in by USB (shown as such), not inside the computer.
    pub usb: bool,
    pub windows: bool,
    pub free: Option<Free>,
    pub esp: Option<Esp>,
    pub gpt: bool,
}

impl Disk {
    /// "Beside Windows" can be offered: Windows is on a GPT disk with an EFI
    /// partition to share, and 32 GB is free in one stretch.
    pub fn beside(&self) -> bool {
        self.gpt
            && self.windows
            && self.esp.is_some()
            && self.free.is_some_and(|f| f.size_mib * MIB >= MIN_BYTES)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "model": self.model,
            "size": self.size,
            "usb": self.usb,
            "windows": self.windows,
            "beside": self.beside(),
            "free": self.free.map_or(0, |f| f.size_mib * MIB),
        })
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn num(v: &Value, k: &str) -> Option<u64> {
    match v.get(k)? {
        Value::Number(n) => n.as_u64(),
        Value::String(t) => t.trim().parse().ok(),
        _ => None,
    }
}

/// lsblk's booleans: `true`, or `"1"` from older versions.
fn flag(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_u64() != Some(0),
        Some(Value::String(t)) => t == "1" || t == "true",
        _ => false,
    }
}

fn mountpoints(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(list) = v.get("mountpoints").and_then(Value::as_array) {
        out.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    if let Some(m) = v.get("mountpoint").and_then(Value::as_str) {
        out.push(m.to_owned());
    }
    out
}

/// Every node under (and including) `v`.
fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    out.push(v);
    if let Some(children) = v.get("children").and_then(Value::as_array) {
        for c in children {
            walk(c, out);
        }
    }
}

/// A by-id name is a plain file name in `/dev/disk/by-id`.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id.len() <= 200
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:+@,=".contains(c))
}

/// Why a disk can't be offered, or None when it can.
fn refused(disk: &Value) -> Option<&'static str> {
    if s(disk, "type") != "disk" {
        return Some("not a whole disk");
    }
    if flag(disk, "rm") {
        return Some("removable");
    }
    if flag(disk, "ro") {
        return Some("read-only");
    }
    let mut nodes = Vec::new();
    walk(disk, &mut nodes);
    if nodes.iter().any(|n| {
        s(n, "label") == STICK_LABEL || mountpoints(n).iter().any(|m| m.starts_with(STICK_MOUNT))
    }) {
        return Some("the USB stick Wixzel OS runs from");
    }
    if nodes.iter().any(|n| !mountpoints(n).is_empty()) {
        return Some("in use");
    }
    if num(disk, "size").unwrap_or(0) < MIN_BYTES {
        return Some("smaller than 32 GB");
    }
    if !plain_id(s(disk, "id-link")) {
        return Some("no stable name");
    }
    None
}

/// The largest free stretch between a GPT disk's partitions, kept 1 MiB
/// from each end (the tables), in whole MiB.
fn largest_free(size: u64, parts: &[&Value]) -> Option<Free> {
    let mut used: Vec<(u64, u64)> = parts
        .iter()
        .filter_map(|p| {
            let start = num(p, "start")? * 512;
            Some((start, start + num(p, "size")?))
        })
        .collect();
    used.sort_unstable();
    let end_limit = (size / MIB).saturating_sub(1) * MIB;
    let mut best: Option<Free> = None;
    let mut cursor = MIB;
    for (start, end) in used.into_iter().chain([(end_limit, end_limit)]) {
        let from = cursor.div_ceil(MIB);
        let to = start.min(end_limit) / MIB;
        if to > from && best.is_none_or(|b| to - from > b.size_mib) {
            best = Some(Free {
                start_mib: from,
                size_mib: to - from,
            });
        }
        cursor = cursor.max(end);
    }
    best
}

fn describe(disk: &Value) -> Disk {
    let parts: Vec<&Value> = disk
        .get("children")
        .and_then(Value::as_array)
        .map(|c| c.iter().filter(|p| s(p, "type") == "part").collect())
        .unwrap_or_default();
    let size = num(disk, "size").unwrap_or(0);
    let gpt = s(disk, "pttype") == "gpt";
    let windows = parts.iter().any(|p| {
        let t = s(p, "parttype").to_ascii_lowercase();
        t == MS_RESERVED || (t == MS_BASIC_DATA && matches!(s(p, "fstype"), "ntfs" | "BitLocker"))
    });
    let esp = parts
        .iter()
        .find(|p| {
            s(p, "parttype").eq_ignore_ascii_case(ESP_TYPE)
                && s(p, "fstype") == "vfat"
                && num(p, "size").unwrap_or(0) >= 100 * MIB
        })
        .and_then(|p| {
            let partuuid = s(p, "partuuid").to_ascii_lowercase();
            let fs_uuid = s(p, "uuid").to_owned();
            (is_uuid(&partuuid) && is_fat_id(&fs_uuid)).then_some(Esp { partuuid, fs_uuid })
        });
    Disk {
        id: format!("/dev/disk/by-id/{}", s(disk, "id-link")),
        path: s(disk, "path").to_owned(),
        model: s(disk, "model").trim().to_owned(),
        size,
        usb: s(disk, "tran") == "usb",
        windows,
        free: if gpt {
            largest_free(size, &parts)
        } else {
            None
        },
        esp,
        gpt,
    }
}

/// A GPT partition UUID, lower case.
pub fn is_uuid(u: &str) -> bool {
    u.len() == 36
        && u.chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_digit() || ('a'..='f').contains(&c)
            }
        })
}

/// A FAT volume id as blkid gives it: `ABCD-1234`.
fn is_fat_id(u: &str) -> bool {
    u.len() == 9
        && u.chars().enumerate().all(|(i, c)| {
            if i == 4 {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// The disks Wixzel can go on, from `lsblk` with [`LSBLK_ARGS`].
pub fn disks(lsblk: &Value) -> Vec<Disk> {
    lsblk
        .get("blockdevices")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|d| refused(d).is_none())
                .map(describe)
                .filter(|d| d.path.starts_with("/dev/") && plain_id(&d.path[5..].replace('/', "_")))
                .collect()
        })
        .unwrap_or_default()
}

/// Why `name` (a device lsblk lists) can't be used, for messages and tests.
pub fn why_refused(lsblk: &Value, name: &str) -> Option<&'static str> {
    let list = lsblk.get("blockdevices").and_then(Value::as_array)?;
    let mut nodes = Vec::new();
    for d in list {
        walk(d, &mut nodes);
    }
    let node = nodes
        .into_iter()
        .find(|n| s(n, "name") == name || s(n, "path") == name)?;
    refused(node)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub use crate::testing::{GB, blank, machine, stick, windows_disk};

    #[test]
    fn a_windows_laptop_offers_its_disk_and_beside_windows() {
        let l = machine(vec![windows_disk(120), stick(true)]);
        let d = disks(&l);
        assert_eq!(d.len(), 1, "{d:?}");
        let d = &d[0];
        assert_eq!(
            d.id,
            "/dev/disk/by-id/nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456"
        );
        assert_eq!(d.path, "/dev/nvme0n1");
        assert_eq!(d.model, "Samsung SSD 970 EVO Plus 250GB");
        assert!(d.windows && d.gpt);
        let f = d.free.unwrap();
        assert_eq!(f.size_mib, 120 * 1024, "{f:?}");
        assert!(d.beside());
        assert_eq!(
            d.esp,
            Some(Esp {
                partuuid: "0a1b2c3d-0000-4000-8000-000000000001".into(),
                fs_uuid: "1A2B-3C4D".into()
            })
        );
        let j = d.to_json();
        assert_eq!(j["beside"], true);
        assert_eq!(j["free"], 120 * 1024 * MIB);
    }

    #[test]
    fn beside_windows_needs_32_gb_in_one_stretch() {
        let d = &disks(&machine(vec![windows_disk(29)]))[0];
        assert!(!d.beside());
        assert_eq!(d.free.unwrap().size_mib, 29 * 1024);
        let d = &disks(&machine(vec![windows_disk(30)]))[0];
        assert!(d.beside(), "30 GiB is over 32 GB");
    }

    #[test]
    fn beside_needs_windows_and_its_efi_partition() {
        let mut w = windows_disk(100);
        w["children"].as_array_mut().unwrap().remove(0);
        let d = &disks(&machine(vec![w]))[0];
        assert!(d.esp.is_none() && !d.beside());
        let b = &disks(&machine(vec![blank("vda", 64 * GB)]))[0];
        assert!(!b.windows && !b.beside() && b.free.is_none());
    }

    #[test]
    fn the_stick_removable_small_busy_and_partitions_are_never_offered() {
        let mut usb_ssd = blank("sdb", 500 * GB);
        usb_ssd["rm"] = json!("1");
        let small = blank("vdb", 31 * GB);
        let mut busy = windows_disk(50);
        busy["name"] = json!("sdc");
        busy["path"] = json!("/dev/sdc");
        busy["children"][2]["mountpoints"] = json!(["/mnt/c"]);
        let fixed_stick = stick(false);
        let mut ro = blank("vdc", 64 * GB);
        ro["ro"] = json!(true);
        let mut nameless = blank("vdd", 64 * GB);
        nameless["id-link"] = json!(null);
        let mut swap = blank("vde", 64 * GB);
        swap["children"] = json!([{ "name": "vde1", "path": "/dev/vde1", "type": "part",
            "size": 8 * GB, "start": 2048, "mountpoints": ["[SWAP]"] }]);
        let l = machine(vec![
            stick(true),
            usb_ssd,
            small,
            busy,
            fixed_stick,
            ro,
            nameless,
            swap,
        ]);
        assert!(disks(&l).is_empty(), "{:?}", disks(&l));
        assert_eq!(why_refused(&l, "sda"), Some("removable"));
        assert_eq!(why_refused(&l, "sdb"), Some("removable"));
        assert_eq!(why_refused(&l, "vdb"), Some("smaller than 32 GB"));
        assert_eq!(why_refused(&l, "sdc"), Some("in use"));
        assert_eq!(why_refused(&l, "vdc"), Some("read-only"));
        assert_eq!(why_refused(&l, "vdd"), Some("no stable name"));
        assert_eq!(why_refused(&l, "vde"), Some("in use"));
        assert_eq!(why_refused(&l, "sda1"), Some("not a whole disk"));
        let fixed = machine(vec![stick(false)]);
        assert_eq!(
            why_refused(&fixed, "sda"),
            Some("the USB stick Wixzel OS runs from")
        );
    }

    #[test]
    fn free_space_ignores_the_tables_and_rounds_inward() {
        // One partition from 1 MiB to 10 GiB on a 100 GiB disk.
        let size = 100 * 1024 * MIB;
        let p = json!({ "start": 2048, "size": 10 * 1024 * MIB - MIB + 4096 });
        let f = largest_free(size, &[&p]).unwrap();
        // It ends 4 KiB into the 10 GiB mark: the free part starts after it.
        assert_eq!(f.start_mib, 10 * 1024 + 1);
        assert_eq!(f.start_mib + f.size_mib, 100 * 1024 - 1);
        // Nothing on it: all but the first and last MiB.
        let f = largest_free(size, &[]).unwrap();
        assert_eq!((f.start_mib, f.size_mib), (1, 100 * 1024 - 2));
    }

    #[test]
    fn ids_are_plain_names() {
        for ok in [
            "nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456",
            "ata-WDC_WD10EZEX-08WN4A0_WD-WCC6Y0",
            "usb-Generic_Flash_Drive_0123-0:0",
            "wwn-0x5002538e40a1b2c3",
        ] {
            assert!(plain_id(ok), "{ok}");
        }
        for bad in ["", ".", "..", "../sda", "a/b", "a b", "a;b", "$(x)", "a\nb"] {
            assert!(!plain_id(bad), "{bad:?}");
        }
    }
}
