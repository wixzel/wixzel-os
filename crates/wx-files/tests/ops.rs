//! File operations against a temporary folder: listing, copy, move, rename,
//! the Trash and undo. Nothing here may ever replace an existing file.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use wx_files::{apps, drives, format, ops, places};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wx-files-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, s: &str) {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(p, s).unwrap();
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

#[test]
fn lists_folders_first_by_name_and_hides_dotfiles() {
    let d = tmp("list");
    write(&d.join("b.txt"), "b");
    write(&d.join("A.txt"), "aa");
    write(&d.join(".hidden"), "");
    fs::create_dir(d.join("zeta")).unwrap();
    fs::create_dir(d.join("Alpha")).unwrap();
    write(&d.join("Alpha/one"), "1");
    write(&d.join("Alpha/.two"), "2");
    let v = ops::list(&d).unwrap();
    let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "zeta", "A.txt", "b.txt"]);
    assert_eq!(v[0].items, Some(1), "hidden files aren't counted");
    assert_eq!(v[2].size, 2);
    assert!(v[2].modified.is_some());
}

#[test]
fn copy_picks_a_free_name_and_never_overwrites() {
    let d = tmp("copy");
    write(&d.join("Report.pdf"), "original");
    write(&d.join("Report 2.pdf"), "already here");
    let c = ops::copy_into(&d.join("Report.pdf"), &d).unwrap();
    assert_eq!(c, d.join("Report 3.pdf"));
    assert_eq!(read(&c), "original");
    assert_eq!(read(&d.join("Report 2.pdf")), "already here");
    assert_eq!(read(&d.join("Report.pdf")), "original");
}

#[test]
fn copy_takes_whole_folders_and_links() {
    let d = tmp("copytree");
    let src = d.join("src/Trip");
    write(&src.join("day1/photo.jpg"), "jpg");
    write(&src.join("notes.txt"), "notes");
    std::os::unix::fs::symlink("notes.txt", src.join("link")).unwrap();
    let dest = d.join("dest");
    fs::create_dir(&dest).unwrap();
    let c = ops::copy_into(&src, &dest).unwrap();
    assert_eq!(c, dest.join("Trip"));
    assert_eq!(read(&c.join("day1/photo.jpg")), "jpg");
    assert_eq!(
        fs::read_link(c.join("link")).unwrap(),
        PathBuf::from("notes.txt")
    );
    assert!(src.join("notes.txt").is_file(), "the original stays");
}

#[test]
fn a_folder_cant_be_copied_or_moved_into_itself() {
    let d = tmp("self");
    let f = d.join("Folder");
    fs::create_dir_all(f.join("inner")).unwrap();
    assert!(ops::copy_into(&f, &f.join("inner")).is_err());
    assert!(ops::move_into(&f, &f.join("inner")).is_err());
    assert!(f.join("inner").is_dir(), "nothing changed");
    assert_eq!(fs::read_dir(f.join("inner")).unwrap().count(), 0);
}

#[test]
fn move_goes_under_a_free_name_and_into_the_same_folder_is_nothing() {
    let d = tmp("move");
    write(&d.join("a/song.mp3"), "new");
    write(&d.join("b/song.mp3"), "old");
    let m = ops::move_into(&d.join("a/song.mp3"), &d.join("b")).unwrap();
    assert_eq!(m, d.join("b/song 2.mp3"));
    assert_eq!(read(&m), "new");
    assert_eq!(read(&d.join("b/song.mp3")), "old");
    assert!(!d.join("a/song.mp3").exists());
    // Pasting a cut file back where it is leaves it alone.
    let same = ops::move_into(&m, &d.join("b")).unwrap();
    assert_eq!(same, m);
    assert_eq!(read(&m), "new");
}

#[test]
fn rename_refuses_a_taken_name_and_bad_names() {
    let d = tmp("rename");
    write(&d.join("draft.txt"), "draft");
    write(&d.join("final.txt"), "final");
    let e = ops::rename(&d.join("draft.txt"), "final.txt").unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(read(&d.join("final.txt")), "final", "never replaced");
    assert_eq!(read(&d.join("draft.txt")), "draft");
    for bad in ["", "  ", "a/b", ".", ".."] {
        assert!(ops::rename(&d.join("draft.txt"), bad).is_err(), "{bad:?}");
    }
    let r = ops::rename(&d.join("draft.txt"), "Letter to Sam.txt").unwrap();
    assert_eq!(r, d.join("Letter to Sam.txt"));
    assert_eq!(read(&r), "draft");
    // The same name is no change.
    assert_eq!(ops::rename(&r, "Letter to Sam.txt").unwrap(), r);
}

#[test]
fn trash_writes_the_spec_info_and_undo_puts_it_back() {
    let d = tmp("trash");
    let trash = d.join("data/Trash");
    let f = d.join("My notes #1.txt");
    write(&f, "keep me");
    let t = ops::trash(&f, &trash, "2026-11-28T14:00:00").unwrap();
    assert!(!f.exists());
    assert_eq!(t.to, trash.join("files/My notes #1.txt"));
    assert_eq!(read(&t.to), "keep me");
    let info = read(&t.info);
    assert!(
        info.starts_with("[Trash Info]\nPath=/"),
        "absolute path in the home trash: {info}"
    );
    assert!(info.contains("My%20notes%20%231.txt\n"), "{info}");
    assert!(info.ends_with("DeletionDate=2026-11-28T14:00:00\n"));
    t.undo().unwrap();
    assert_eq!(read(&f), "keep me");
    assert!(!t.info.exists() && !t.to.exists());
}

#[test]
fn two_files_of_one_name_get_their_own_trash_names() {
    let d = tmp("trash2");
    let trash = d.join("Trash");
    let a = d.join("a.txt");
    write(&a, "first");
    let t1 = ops::trash(&a, &trash, "x").unwrap();
    write(&a, "second");
    let t2 = ops::trash(&a, &trash, "x").unwrap();
    assert_ne!(t1.to, t2.to);
    assert_eq!(read(&t1.to), "first");
    assert_eq!(read(&t2.to), "second");
    assert!(t2.info.ends_with("a.txt.2.trashinfo"));
}

#[test]
fn undo_never_replaces_a_new_file_of_the_same_name() {
    let d = tmp("undo");
    let a = d.join("plan.txt");
    write(&a, "old");
    let t = ops::trash(&a, &d.join("Trash"), "x").unwrap();
    write(&a, "new");
    assert!(t.undo().is_err());
    assert_eq!(read(&a), "new");
    assert_eq!(read(&t.to), "old", "still in the Trash");
    assert!(t.info.exists());
}

#[test]
fn trashing_a_folder_keeps_everything_in_it() {
    let d = tmp("trashdir");
    let f = d.join("Holiday");
    write(&f.join("1.jpg"), "1");
    write(&f.join("sub/2.jpg"), "2");
    let t = ops::trash(&f, &d.join("Trash"), "x").unwrap();
    assert_eq!(read(&t.to.join("sub/2.jpg")), "2");
    t.undo().unwrap();
    assert_eq!(read(&f.join("sub/2.jpg")), "2");
}

#[test]
fn encode_and_decode_round_trip() {
    let p = "/home/sam/Ünïcode & spaces/100%.txt";
    let e = ops::encode(p);
    assert!(!e.contains(' ') && !e.contains('&'));
    assert_eq!(ops::decode(&e), p);
    assert_eq!(ops::decode("bad%zzend%4"), "bad%zzend%4");
}

#[test]
fn user_dirs_are_read_safely() {
    let home = Path::new("/home/sam");
    let text = "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/Fetched\"\nXDG_PICTURES_DIR=\"/data/Photos\"\nXDG_MUSIC_DIR=\"relative/no\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n";
    assert_eq!(
        places::user_dir_from(text, "XDG_DOWNLOAD_DIR", home),
        Some(PathBuf::from("/home/sam/Fetched"))
    );
    assert_eq!(
        places::user_dir_from(text, "XDG_PICTURES_DIR", home),
        Some(PathBuf::from("/data/Photos"))
    );
    assert_eq!(places::user_dir_from(text, "XDG_MUSIC_DIR", home), None);
    assert_eq!(
        places::user_dir_from(text, "XDG_DESKTOP_DIR", home),
        Some(home.to_path_buf())
    );
    assert_eq!(places::user_dir_from(text, "XDG_VIDEOS_DIR", home), None);
}

#[test]
fn recent_lists_new_files_newest_first_and_skips_old_and_hidden() {
    let d = tmp("recent");
    write(&d.join("Documents/new.txt"), "n");
    write(&d.join("Documents/deep/er/too-deep.txt"), "n");
    write(&d.join(".cache/hidden.txt"), "h");
    write(&d.join("old.txt"), "o");
    let old = SystemTime::now() - Duration::from_secs(60 * 24 * 3600);
    fs::File::options()
        .write(true)
        .open(d.join("old.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let r = places::recent(&d, SystemTime::now(), 50);
    let names: Vec<&str> = r.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["new.txt"]);
}

#[test]
fn xbel_paths_are_decoded() {
    let x = r#"<bookmark href="file:///home/sam/My%20File.pdf" added="x"/><bookmark href="https://example.com"/>"#;
    assert_eq!(
        places::xbel_paths(x),
        [PathBuf::from("/home/sam/My File.pdf")]
    );
}

#[test]
fn removable_drives_come_from_mountinfo() {
    let mi = "\
22 1 179:2 / / rw,relatime - ext4 /dev/mmcblk0p2 rw
40 22 8:1 / /run/media/sam/TRAVEL\\040USB rw,nosuid,nodev - vfat /dev/sda1 rw
41 22 0:30 / /run/media/sam/net rw - nfs server:/x rw
42 22 8:17 / /media/BACKUP rw shared:1 - exfat /dev/sdb1 rw
43 22 0:5 / /run/media rw - tmpfs tmpfs rw
";
    let d = drives::removable(mi);
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].name, "TRAVEL USB");
    assert_eq!(d[0].mount, PathBuf::from("/run/media/sam/TRAVEL USB"));
    assert_eq!(d[0].source, "/dev/sda1");
    assert_eq!(d[1].name, "BACKUP");
    assert_eq!(
        drives::drive_of(Path::new("/run/media/sam/TRAVEL USB/a/b"), &d).map(|x| &x.name),
        Some(&"TRAVEL USB".to_string())
    );
    assert!(drives::drive_of(Path::new("/home/sam"), &d).is_none());
}

#[test]
fn sizes_and_free_space_read_as_designed() {
    assert_eq!(format::size(0), "0 bytes");
    assert_eq!(format::size(1), "1 byte");
    assert_eq!(format::size(820), "820 bytes");
    assert_eq!(format::size(14_200), "14 KB");
    assert_eq!(format::size(2_400_000), "2.4 MB");
    assert_eq!(format::size(999_999), "1.0 MB");
    assert_eq!(format::size(1_200_000_000), "1.2 GB");
    assert_eq!(
        format::free_of(12_000_000_000, 32_000_000_000),
        "12 of 32 GB free"
    );
    assert_eq!(
        format::free_of(2_500_000_000, 8_000_000_000),
        "2.5 of 8 GB free"
    );
    assert_eq!(format::items(1), "1 item");
    assert_eq!(format::items(7), "7 items");
}

#[test]
fn dates_read_as_designed() {
    use std::time::UNIX_EPOCH;
    // 2026-11-28 15:30 UTC.
    let now = UNIX_EPOCH + Duration::from_secs(1_795_879_800);
    let at = |s: u64| Some(UNIX_EPOCH + Duration::from_secs(s));
    assert_eq!(
        format::modified(at(1_795_879_800 - 3600), now, 0),
        "Today 14:30"
    );
    assert_eq!(
        format::modified(at(1_795_879_800 - 86_400), now, 0),
        "Yesterday 15:30"
    );
    assert_eq!(
        format::modified(at(1_795_879_800 - 20 * 86_400), now, 0),
        "8 Nov"
    );
    assert_eq!(
        format::modified(at(1_795_879_800 - 400 * 86_400), now, 0),
        "24 Oct 2025"
    );
    // At +05:30 it's 21:00 the same day.
    assert_eq!(
        format::modified(at(1_795_879_800), now, 19_800),
        "Today 21:00"
    );
    assert_eq!(format::parse_offset("+0530"), 19_800);
    assert_eq!(format::parse_offset("-0800"), -28_800);
    assert_eq!(format::parse_offset("junk"), 0);
    assert_eq!(format::iso(now, 0), "2026-11-28T15:30:00");
}

#[test]
fn types_come_from_names() {
    assert_eq!(apps::mime("Photo.JPG", false), "image/jpeg");
    assert_eq!(apps::mime("a.tar.gz", false), "application/gzip");
    assert_eq!(apps::mime(".bashrc", false), "application/octet-stream");
    assert_eq!(apps::mime("Folder.pdf", true), "inode/directory");
}

#[test]
fn exec_lines_become_commands() {
    let f = Path::new("/home/sam/My File.pdf");
    assert_eq!(
        apps::command("viewer %f", f, "V").unwrap(),
        ["viewer", "/home/sam/My File.pdf"]
    );
    assert_eq!(
        apps::command("\"/opt/my app/run\" --open %U %i", f, "V").unwrap(),
        [
            "/opt/my app/run",
            "--open",
            "file:///home/sam/My%20File.pdf"
        ]
    );
    assert_eq!(
        apps::command("plain", f, "V").unwrap(),
        ["plain", "/home/sam/My File.pdf"]
    );
    assert_eq!(apps::command("   ", f, "V"), None);
}

#[test]
fn the_default_app_comes_from_mimeapps_then_mime_types() {
    let d = tmp("apps");
    let apps_dir = d.join("applications");
    write(
        &apps_dir.join("org.wixzel.Files.desktop"),
        "[Desktop Entry]\nType=Application\nName=Files\nExec=wx-files %U\nMimeType=inode/directory;\n",
    );
    write(
        &apps_dir.join("other-fm.desktop"),
        "[Desktop Entry]\nType=Application\nName=Other\nExec=other %F\nMimeType=inode/directory;text/plain;\n",
    );
    write(
        &apps_dir.join("hidden.desktop"),
        "[Desktop Entry]\nType=Application\nName=H\nExec=h\nNoDisplay=true\n[Desktop Action x]\nName=Nope\n",
    );
    let list = d.join("mimeapps.list");
    write(
        &list,
        "[Default Applications]\ninode/directory=missing.desktop;org.wixzel.Files.desktop;\n[Removed Associations]\ntext/plain=other-fm.desktop;\n",
    );
    let dirs = apps::Dirs {
        lists: vec![d.join("nope.list"), list],
        apps: vec![apps_dir],
    };
    let a = apps::default_app(&dirs, "inode/directory").unwrap();
    assert_eq!(a.id, "org.wixzel.Files.desktop");
    assert_eq!(a.name, "Files");
    assert!(apps::default_app(&dirs, "text/plain").is_none(), "removed");
    let with = apps::apps_for(&dirs, "inode/directory");
    assert_eq!(with[0].id, "org.wixzel.Files.desktop");
    assert_eq!(with.len(), 2);
    assert!(apps::find_app(&dirs, "../etc/passwd").is_none());
    let h = apps::find_app(&dirs, "hidden.desktop").unwrap();
    assert!(h.hidden);
}

#[test]
fn plugged_in_drives_to_mount() {
    // An SD card the Pi runs from (hot-pluggable, with a spare boot
    // partition), a USB stick with one new filesystem and one already
    // mounted, swap, an encrypted volume, and an empty disk.
    let lsblk = "\
/dev/mmcblk0  1   
/dev/mmcblk0p1 /dev/mmcblk0 1 vfat 
/dev/mmcblk0p2 /dev/mmcblk0 1 ext4 /
/dev/sda  1   
/dev/sda1 /dev/sda 1 exfat 
/dev/sda2 /dev/sda 1 ext4 /run/media/sam/BACKUP
/dev/sdb  1 crypto_LUKS 
/dev/sdc  1 swap 
/dev/sdd  1   
/dev/nvme0n1p1 /dev/nvme0n1 0 ext4 
/dev/zram0  0 swap [SWAP]
";
    assert_eq!(drives::to_mount(lsblk), vec!["/dev/sda1".to_string()]);
}

#[test]
fn a_usb_stick_on_the_pi_is_mounted_though_it_reads_not_hot_plugged() {
    // What the Pi 5 printed (2026-11-28), with RM and TRAN added: the USB
    // stick reads HOTPLUG 0, the SD card the system runs from reads 1.
    let lsblk = "\
/dev/sda  0   0 usb
/dev/sda1 /dev/sda 0 vfat  0 
/dev/mmcblk0  1   0 
/dev/mmcblk0p1 /dev/mmcblk0 1 vfat /boot/firmware 0 
/dev/mmcblk0p2 /dev/mmcblk0 1 ext4 / 0 
/dev/zram0  0 swap [SWAP] 0 
/dev/sdb  0   0 sata
/dev/sdb1 /dev/sdb 0 ext4  0 
";
    assert_eq!(drives::to_mount(lsblk), vec!["/dev/sda1".to_string()]);
    assert_eq!(
        drives::LSBLK_COLUMNS,
        "PATH,PKNAME,HOTPLUG,FSTYPE,MOUNTPOINT,RM,TRAN"
    );
}

#[test]
fn the_trash_lists_what_was_trashed_with_where_it_came_from() {
    let d = tmp("trashlist");
    let trash = d.join("Trash");
    let a = d.join("docs/a b.txt");
    write(&a, "a");
    let b = d.join("b.txt");
    write(&b, "b");
    ops::trash(&a, &trash, "2026-11-27T10:00:00").unwrap();
    ops::trash(&b, &trash, "2026-11-28T10:00:00").unwrap();
    // A stray info whose file is gone, and one that climbs out: not listed.
    write(
        &trash.join("info/gone.txt.trashinfo"),
        "[Trash Info]\nPath=/x/gone.txt\nDeletionDate=2026-11-28T11:00:00\n",
    );
    write(&trash.join("files/up.txt"), "u");
    write(
        &trash.join("info/up.txt.trashinfo"),
        "[Trash Info]\nPath=/x/../../up.txt\nDeletionDate=2026-11-28T11:00:00\n",
    );
    let items = ops::list_trash(&trash, None);
    let names: Vec<&str> = items.iter().map(|t| t.entry.name.as_str()).collect();
    assert_eq!(names, ["b.txt", "a b.txt"], "newest first");
    assert_eq!(items[1].from, a);
    assert_eq!(items[1].deleted, "2026-11-27T10:00:00");
    assert_eq!(items[1].entry.path, trash.join("files/a b.txt"));
}

#[test]
fn a_drives_trash_names_paths_from_its_top() {
    let d = tmp("trashdrive");
    let tr = d.join(".Trash-1000");
    write(&tr.join("files/song.mp3"), "s");
    write(
        &tr.join("info/song.mp3.trashinfo"),
        "[Trash Info]\nPath=Music/song.mp3\nDeletionDate=2026-11-28T10:00:00\n",
    );
    let items = ops::list_trash(&tr, Some(&d));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].from, d.join("Music/song.mp3"));
}

#[test]
fn restore_puts_it_back_and_never_overwrites() {
    let d = tmp("restore");
    let trash = d.join("Trash");
    let a = d.join("gone/a.txt");
    write(&a, "old");
    ops::trash(&a, &trash, "x").unwrap();
    // Its folder went away: made again.
    fs::remove_dir(d.join("gone")).unwrap();
    let t = ops::list_trash(&trash, None).remove(0);
    assert_eq!(ops::restore(&t).unwrap(), a);
    assert_eq!(read(&a), "old");
    assert!(!t.info.exists());
    // Something new took the name: it comes back beside it.
    ops::trash(&a, &trash, "x").unwrap();
    write(&a, "new");
    let t = ops::list_trash(&trash, None).remove(0);
    let to = ops::restore(&t).unwrap();
    assert_eq!(to, d.join("gone/a 2.txt"));
    assert_eq!(read(&a), "new");
    assert_eq!(read(&to), "old");
}

#[test]
fn delete_forever_and_empty_clear_the_trash() {
    let d = tmp("forever");
    let trash = d.join("Trash");
    let f = d.join("folder");
    write(&f.join("in/deep.txt"), "x");
    write(&d.join("one.txt"), "1");
    write(&d.join("two.txt"), "2");
    ops::trash(&f, &trash, "1").unwrap();
    ops::trash(&d.join("one.txt"), &trash, "2").unwrap();
    ops::trash(&d.join("two.txt"), &trash, "3").unwrap();
    let items = ops::list_trash(&trash, None);
    let folder = items.iter().find(|t| t.entry.name == "folder").unwrap();
    ops::delete_forever(folder).unwrap();
    assert!(!folder.entry.path.exists() && !folder.info.exists());
    assert_eq!(ops::list_trash(&trash, None).len(), 2);
    assert_eq!(ops::empty_trash(&trash), 0);
    assert!(ops::list_trash(&trash, None).is_empty());
    assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
}

#[test]
fn trashes_finds_each_drives_own_trash() {
    let d = tmp("trashes");
    let uid = rustix::process::getuid().as_raw();
    let usb = d.join("usb");
    fs::create_dir_all(usb.join(format!(".Trash-{uid}"))).unwrap();
    let bare = d.join("bare");
    fs::create_dir_all(&bare).unwrap();
    let home = d.join("Trash");
    let v = ops::trashes(&home, &[usb.clone(), bare]);
    assert_eq!(
        v,
        vec![
            (home, None),
            (usb.join(format!(".Trash-{uid}")), Some(usb.clone()))
        ]
    );
}
