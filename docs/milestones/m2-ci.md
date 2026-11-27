# M2 · CI for the whole sandbox: plan

> **Status:** written 2026-11-27. Parent spec: [m2.md](m2.md#before-starting).

## The problem

CI today runs in a privileged `fedora:44` container on GitHub's `ubuntu-latest` runner. That's enough for bubblewrap, so M1's attack suite runs there. M2 adds tests that need what a container doesn't have:

- **systemd:** the user's systemd manager, for each agent's scope, its caps and `wx stop`.
- **SELinux:** an enforcing policy and our `wixzel_agent` module, for the second wall.
- **A logged-in user session:** `$XDG_RUNTIME_DIR` and the user's manager, as on a real machine.

The rule stays: these tests are never skipped silently. Until CI can run them, they're marked VM-only, run in the dev VM, and listed as such in the M2 checklist.

## Plan: boot Fedora under KVM on the runner

1. **Probe first: done, 2026-11-27, KVM works** ([run](https://github.com/wixzel/wixzel-os/actions/runs/45946888609)). On this private repository's standard `ubuntu-latest` runner (2 vCPUs, 8 GB, Intel Xeon Platinum 8573C), `/dev/kvm` exists, the CPU has virtualization flags, and QEMU ran with `-enable-kvm -cpu host` until the timeout. So step 2 is the plan, not the fallbacks. The manual workflow (`.github/workflows/kvm-probe.yml`) stays for checking again later.

   Before the probe, it wasn't clear from the docs: GitHub's docs say 2-vCPU Linux runners have hardware acceleration for Android emulators, but don't say plainly that `/dev/kvm` is usable on standard runners for private repositories ([runner docs](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), [changelog](https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/)).
2. **KVM is there, so:** a second CI job, `system`, boots Fedora 44 Cloud (x86-64, the image pinned by SHA-256 like everything else) in QEMU with KVM, configured by cloud-init, the same base as the dev VM. A POSIX `sh` script, `dev/ci-vm.sh`, does it, so it can also be run by hand:
   - download and check the image, make a cloud-init seed with a test user and an SSH key generated for that run,
   - boot it, wait for SSH, copy the repository in,
   - install the same packages as `dev/lima/wixzel-dev.yaml`, load the SELinux module,
   - run `cargo test --workspace` as the test user, in a real session, with `WX_REQUIRE_SYSTEM=1` so the VM-only tests fail instead of skip if something's missing.
   The existing container job stays as the quick check.
3. **Fallbacks, if KVM goes away later,** in order of preference:
   - **Run the system tests in the dev VM before each push** with one command (`dev/vm-cargo.sh test --workspace` already does; `WX_REQUIRE_SYSTEM=1` makes missing pieces fail), and say in the README that CI covers only the container tests.
   - A larger GitHub runner with nested virtualization. It's paid and doesn't use the free minutes for private repositories, so it's Aqeel's call.
   - A self-hosted runner. Not on the Mac, which sleeps; a Pi 5 or the Surface could do it after Phase 4.

The probe's own Fedora boot isn't tested yet: the probe only showed QEMU runs with KVM. `dev/ci-vm.sh` will show whether the 2-vCPU, 8 GB runner boots Fedora and builds the workspace in a reasonable time.

## Cost and time

- The Fedora image is about 500 MB, cached between runs with `actions/cache` keyed by its hash.
- Expected job time: about 2 minutes to boot and provision, plus the build and tests (about 2 minutes today). Measured once the job exists.

## What it tests that the container can't

| Test | Needs |
|---|---|
| Scope caps, `wx stop`, `wx ps` | The user's systemd manager |
| The SELinux wall (`wx_agent_t` can't read `ssh_home_t`) | SELinux enforcing, our module loaded |
| Task sockets under `$XDG_RUNTIME_DIR` | A user session |
| The scripted developer session with the dev container | Real `dnf` against Fedora's repositories |
