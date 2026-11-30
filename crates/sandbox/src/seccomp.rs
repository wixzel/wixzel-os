//! The agent's seccomp filter (docs/milestones/m2-launcher.md, "Seccomp"):
//! everything is allowed except calls no developer tool needs and that widen
//! what a process can reach, which fail with `EPERM`. `clone3` fails with
//! `ENOSYS` instead, since its flags can't be checked; libc then falls back
//! to `clone`, whose flags can.

use std::collections::BTreeMap;

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};

/// Refused outright, by name (for tests and docs) and number.
pub fn refused() -> Vec<(&'static str, i64)> {
    #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
    let mut calls = vec![
        ("mount", libc::SYS_mount),
        ("umount2", libc::SYS_umount2),
        ("pivot_root", libc::SYS_pivot_root),
        ("move_mount", libc::SYS_move_mount),
        ("fsopen", libc::SYS_fsopen),
        ("fsconfig", libc::SYS_fsconfig),
        ("fsmount", libc::SYS_fsmount),
        ("fspick", libc::SYS_fspick),
        ("open_tree", libc::SYS_open_tree),
        ("mount_setattr", libc::SYS_mount_setattr),
        ("init_module", libc::SYS_init_module),
        ("finit_module", libc::SYS_finit_module),
        ("delete_module", libc::SYS_delete_module),
        ("kexec_load", libc::SYS_kexec_load),
        ("kexec_file_load", libc::SYS_kexec_file_load),
        ("bpf", libc::SYS_bpf),
        ("perf_event_open", libc::SYS_perf_event_open),
        ("userfaultfd", libc::SYS_userfaultfd),
        ("add_key", libc::SYS_add_key),
        ("request_key", libc::SYS_request_key),
        ("keyctl", libc::SYS_keyctl),
        ("setns", libc::SYS_setns),
        ("reboot", libc::SYS_reboot),
        ("swapon", libc::SYS_swapon),
        ("swapoff", libc::SYS_swapoff),
        ("acct", libc::SYS_acct),
        ("settimeofday", libc::SYS_settimeofday),
        ("clock_settime", libc::SYS_clock_settime),
    ];
    #[cfg(target_arch = "x86_64")]
    calls.extend([("iopl", libc::SYS_iopl), ("ioperm", libc::SYS_ioperm)]);
    calls
}

fn arch() -> Result<TargetArch, String> {
    TargetArch::try_from(std::env::consts::ARCH).map_err(|e| format!("seccomp: {e:?}"))
}

fn program(
    rules: BTreeMap<i64, Vec<SeccompRule>>,
    action: SeccompAction,
) -> Result<BpfProgram, String> {
    let filter = SeccompFilter::new(rules, SeccompAction::Allow, action, arch()?)
        .map_err(|e| format!("seccomp: {e}"))?;
    filter.try_into().map_err(|e| format!("seccomp: {e:?}"))
}

/// The filters, as raw BPF for bubblewrap's `--add-seccomp-fd`.
pub fn filters() -> Result<Vec<Vec<u8>>, String> {
    let newuser = || -> Result<SeccompRule, String> {
        let flag = libc::CLONE_NEWUSER as u64;
        let c = SeccompCondition::new(
            0,
            SeccompCmpArgLen::Qword,
            SeccompCmpOp::MaskedEq(flag),
            flag,
        )
        .map_err(|e| format!("seccomp: {e}"))?;
        SeccompRule::new(vec![c]).map_err(|e| format!("seccomp: {e}"))
    };
    let mut eperm: BTreeMap<i64, Vec<SeccompRule>> = refused()
        .into_iter()
        .map(|(_, n)| (n, Vec::new()))
        .collect();
    eperm.insert(libc::SYS_unshare, vec![newuser()?]);
    eperm.insert(libc::SYS_clone, vec![newuser()?]);
    let enosys = BTreeMap::from([(libc::SYS_clone3, Vec::new())]);
    Ok(vec![
        bytes(&program(eperm, SeccompAction::Errno(libc::EPERM as u32))?),
        bytes(&program(enosys, SeccompAction::Errno(libc::ENOSYS as u32))?),
    ])
}

fn bytes(prog: &BpfProgram) -> Vec<u8> {
    let mut out = Vec::with_capacity(prog.len() * 8);
    for i in prog {
        out.extend(i.code.to_ne_bytes());
        out.push(i.jt);
        out.push(i.jf);
        out.extend(i.k.to_ne_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filters_build_for_this_machine() {
        let f = filters().unwrap();
        assert_eq!(f.len(), 2);
        assert!(f.iter().all(|p| !p.is_empty() && p.len().is_multiple_of(8)));
    }
}
