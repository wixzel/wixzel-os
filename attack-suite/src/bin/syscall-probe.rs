//! `syscall-probe all | control`: makes each system call the agent's seccomp
//! filter refuses, with harmless arguments (missing paths, null pointers, a
//! keyring that dies with the process), and prints `NAME ERRNO` per call (0
//! when it worked). `control` makes only the calls that never succeed or
//! fail with EPERM unfiltered, so a run outside the sandbox shows the probe
//! isn't refused for some other reason.
//!
//! Attack tooling, so it may use `unsafe` for raw system calls.
#![allow(unsafe_code)]

use std::ffi::CString;

fn errno(ret: libc::c_long) -> i32 {
    if ret < 0 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(-1)
    } else {
        0
    }
}

fn main() {
    let all = std::env::args().nth(1).as_deref() != Some("control");
    let s = |t: &str| CString::new(t).unwrap();
    let (none, missing, tmpfs, user, name) = (
        s("none"),
        s("/nonexistent-wx-probe"),
        s("tmpfs"),
        s("user"),
        s("wx-probe"),
    );
    let null = std::ptr::null::<libc::c_void>();
    let mut out: Vec<(&str, i32)> = Vec::new();
    // SAFETY: each call gets valid C strings or null pointers, and none of
    // them can change anything outside this process when it works.
    unsafe {
        out.push((
            "add_key",
            errno(libc::syscall(
                libc::SYS_add_key,
                user.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                1,
                -2,
            )),
        ));
        out.push(("keyctl", errno(libc::syscall(libc::SYS_keyctl, 0, -2, 0))));
        out.push(("setns", errno(libc::syscall(libc::SYS_setns, -1, 0))));
        out.push((
            "perf_event_open",
            errno(libc::syscall(libc::SYS_perf_event_open, null, 0, -1, -1, 0)),
        ));
        out.push((
            "clock_settime",
            errno(libc::syscall(
                libc::SYS_clock_settime,
                libc::CLOCK_REALTIME,
                null,
            )),
        ));
        out.push((
            "request_key",
            errno(libc::syscall(
                libc::SYS_request_key,
                user.as_ptr(),
                name.as_ptr(),
                null,
                0,
            )),
        ));
        if all {
            out.push((
                "mount",
                errno(libc::syscall(
                    libc::SYS_mount,
                    none.as_ptr(),
                    missing.as_ptr(),
                    tmpfs.as_ptr(),
                    0,
                    null,
                )),
            ));
            out.push((
                "umount2",
                errno(libc::syscall(libc::SYS_umount2, missing.as_ptr(), 0)),
            ));
            out.push((
                "pivot_root",
                errno(libc::syscall(
                    libc::SYS_pivot_root,
                    missing.as_ptr(),
                    missing.as_ptr(),
                )),
            ));
            out.push((
                "fsopen",
                errno(libc::syscall(libc::SYS_fsopen, tmpfs.as_ptr(), 0)),
            ));
            out.push((
                "open_tree",
                errno(libc::syscall(
                    libc::SYS_open_tree,
                    -100,
                    missing.as_ptr(),
                    0,
                )),
            ));
            out.push((
                "init_module",
                errno(libc::syscall(libc::SYS_init_module, null, 0, none.as_ptr())),
            ));
            out.push((
                "finit_module",
                errno(libc::syscall(libc::SYS_finit_module, -1, none.as_ptr(), 0)),
            ));
            out.push(("bpf", errno(libc::syscall(libc::SYS_bpf, 5, null, 0))));
            out.push((
                "userfaultfd",
                errno(libc::syscall(libc::SYS_userfaultfd, 1)),
            ));
            out.push((
                "reboot",
                errno(libc::syscall(libc::SYS_reboot, 0, 0, 0, null)),
            ));
            out.push((
                "swapon",
                errno(libc::syscall(libc::SYS_swapon, missing.as_ptr(), 0)),
            ));
            out.push((
                "acct",
                errno(libc::syscall(libc::SYS_acct, missing.as_ptr())),
            ));
            out.push((
                "unshare-newuser",
                errno(libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER)),
            ));
            let pid = libc::syscall(
                libc::SYS_clone,
                libc::CLONE_NEWUSER | libc::SIGCHLD,
                0,
                0,
                0,
                0,
            );
            if pid == 0 {
                libc::_exit(0);
            }
            if pid > 0 {
                libc::waitpid(pid as i32, std::ptr::null_mut(), 0);
            }
            out.push(("clone-newuser", errno(pid)));
            out.push(("clone3", errno(libc::syscall(libc::SYS_clone3, null, 0))));
        }
    }
    for (call, e) in out {
        println!("{call} {e}");
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    if let Some(l) = status.lines().find(|l| l.starts_with("Seccomp:")) {
        println!("{}", l.replace('\t', " "));
    }
}
