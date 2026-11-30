# Wixzel OS services as one RPM, from binaries already built by cargo
# (image/Containerfile). Defines: wx_version, wx_bin (the binaries), wx_src
# (the repository, for manifests and units), and wx_build (CI's run number,
# 0 for a local build): the Release, so each CI build's packages upgrade the
# last ones (system updates, ADR-0026).
%global debug_package %{nil}
# No post-install rewriting (stripping, build-id fixes): the manifests pin
# each provider's SHA-256 as installed, and cargo already stripped them.
%global __os_install_post %{nil}
# The engine's own libraries come with it: no requirements or provides
# derived from them (it runs on Fedora as is; check.sh runs it).
%global __requires_exclude_from ^%{_libexecdir}/wixzel/llama/.*$
%global __provides_exclude_from ^%{_libexecdir}/wixzel/llama/.*$
%{!?wx_build:%global wx_build 0}

Name:           wixzel-os
Version:        %{wx_version}
Release:        %{wx_build}%{?dist}
Summary:        Wixzel OS system layer: capability broker, sandbox, MCP bridge, model and voice services
License:        Apache-2.0
URL:            https://github.com/wixzel/wixzel-os
Requires:       bubblewrap

%description
capd, the capability broker, with its providers and their manifests; os-mcp,
the MCP bridge for agents; wx and wxctl; wx-sandbox; wx-sys; the orchestrator,
the AI model service and the voice engine; wx-shell, the desktop, with its
icon and pointer themes, wallpapers and generated themes; wx-welcome, the
first-boot welcome setup, with its root helper (turned on per image, by preset);
wx-settings, Settings; wx-files, the Files app, the default for folders;
wx-store, the Store (apps from Flathub). Also the image's own files
(image/rootfs) and the system update tools (ADR-0026), so an update carries
them too.

%package rpi5
Summary:        Wixzel OS on the Raspberry Pi 5: its own files and its updates
Requires:       %{name} = %{version}-%{release}

%description rpi5
What only the Raspberry Pi 5 image has (image/rpi5/rootfs, except fstab):
the EDID fallback, the root partition's first-boot grow and its presets;
and the update target, arm64-rpi5, which turns system updates on.

%package -n wixzel-desktop
Summary:        The packages the Wixzel OS desktop needs
Requires:       %(sed 's/#.*//' %{wx_src}/image/desktop-packages.txt | tr -s ' \n' ' ')

%description -n wixzel-desktop
Every package in image/desktop-packages.txt, so a system update brings in
the ones a later build adds.

%install
# Every program in one folder: wx finds wx-orchestrator, wx-sys and os-mcp
# beside itself.
for b in capd wxctl os-mcp wx wx-sys wx-update-fetch wx-sandbox wx-orchestrator wx-model wx-voice wx-shell wx-welcome wx-settings wx-files wx-store; do
  install -Dm755 %{wx_bin}/$b %{buildroot}%{_bindir}/$b
done
mkdir -p %{buildroot}%{_libexecdir}/wixzel/providers %{buildroot}%{_datadir}/wixzel/manifests
# Each manifest pinned to the provider it names, by path and SHA-256, as
# dev/capd-dev.sh does in the VM.
pin() {
  exec_name=$(sed -n 's/.*"exec": "\([^"]*\)".*/\1/p' "$1")
  path=$2/$exec_name
  sha=$(sha256sum "%{buildroot}$path" | cut -d' ' -f1)
  sed -e "s|\"exec\": \"$exec_name\"|\"exec\": \"$path\"|" \
      -e "s|\"sha256\": \"0\{64\}\"|\"sha256\": \"$sha\"|" \
      "$1" > %{buildroot}%{_datadir}/wixzel/manifests/$(basename "$1")
}
for m in %{wx_src}/providers/manifests/*.json; do
  exec_name=$(sed -n 's/.*"exec": "\([^"]*\)".*/\1/p' "$m")
  install -Dm755 %{wx_bin}/$exec_name %{buildroot}%{_libexecdir}/wixzel/providers/$exec_name
  pin "$m" %{_libexecdir}/wixzel/providers
done
for m in %{wx_src}/crates/wx-sys/manifests/*.json; do pin "$m" %{_bindir}; done
install -Dm644 %{wx_src}/image/wixzel-capd.service %{buildroot}%{_userunitdir}/wixzel-capd.service
install -Dm644 %{wx_src}/image/policy.json %{buildroot}%{_datadir}/wixzel/policy.json
install -Dm755 %{wx_src}/image/capd-policy.sh %{buildroot}%{_libexecdir}/wixzel/capd-policy.sh
install -Dm644 %{wx_src}/LICENSE %{buildroot}%{_licensedir}/%{name}/LICENSE
# The desktop's look (m4-gui-checklist.md): the pointer theme with the icon
# theme over it (its index.theme wins), the dark icons, the wallpapers, the
# themes generated from the tokens, and the terminal's font.
mkdir -p %{buildroot}%{_datadir}/icons %{buildroot}%{_datadir}/backgrounds/wixzel %{buildroot}%{_datadir}/wixzel/theme
cp -r %{wx_src}/design/cursors/Wixzel %{buildroot}%{_datadir}/icons/Wixzel
cp -r %{wx_src}/design/icons/Wixzel/. %{buildroot}%{_datadir}/icons/Wixzel/
cp -r %{wx_src}/design/icons/Wixzel-Dark %{buildroot}%{_datadir}/icons/Wixzel-Dark
cp %{wx_src}/design/wallpapers/*.jpg %{wx_src}/design/wallpapers/CREDITS.md %{buildroot}%{_datadir}/backgrounds/wixzel/
cp -r %{wx_src}/design/wallpapers/thumbs %{buildroot}%{_datadir}/backgrounds/wixzel/thumbs
cp %{wx_src}/design/generated/* %{buildroot}%{_datadir}/wixzel/theme/
# The title bar's button icons, masks that wx-hyprland's hyprbars tints.
install -Dm644 -t %{buildroot}%{_datadir}/wixzel/titlebar %{wx_src}/design/titlebar/*.png
install -Dm644 %{wx_src}/design/fonts/JetBrainsMono-Regular.ttf %{buildroot}%{_datadir}/fonts/wixzel/JetBrainsMono-Regular.ttf
install -Dm644 %{wx_src}/design/fonts/OFL-JetBrainsMono.txt %{buildroot}%{_datadir}/fonts/wixzel/OFL-JetBrainsMono.txt
# The first-boot welcome setup (m4-gui-checklist.md §5): its root helper
# (the sudoers rule names this path; it installs the picked agents with
# `wx agent install`), its own Hyprland session, the unit (off unless an image's preset turns it on), the sudoers
# rule and its user.
w=%{wx_src}/crates/wx-welcome
install -Dm755 %{wx_bin}/wx-welcome-helper %{buildroot}%{_libexecdir}/wixzel/wx-welcome-helper
install -Dm644 $w/dist/hyprland.lua %{buildroot}%{_datadir}/wixzel/welcome/hyprland.lua
# Settings, as an app Home, the dock and the ask bar list (.desktop entry).
install -Dm644 %{wx_src}/crates/wx-settings/dist/wixzel-settings.desktop %{buildroot}%{_datadir}/applications/wixzel-settings.desktop
# The Store (m4-store.md), as an app the same way.
install -Dm644 %{wx_src}/crates/wx-store/dist/wixzel-store.desktop %{buildroot}%{_datadir}/applications/wixzel-store.desktop
install -Dm644 $w/dist/wixzel-welcome.service %{buildroot}%{_unitdir}/wixzel-welcome.service
install -Dm440 $w/dist/sudoers %{buildroot}%{_sysconfdir}/sudoers.d/wixzel-welcome
install -Dm644 $w/dist/sysusers.conf %{buildroot}%{_sysusersdir}/wixzel-welcome.conf
# Files (m4-gui-checklist.md §6): its app entry, and the default for folders
# in /etc/xdg/mimeapps.list (/usr/share/applications/mimeapps.list is
# shared-mime-info's). A user's ~/.config/mimeapps.list still comes first.
install -Dm644 %{wx_src}/crates/wx-files/dist/org.wixzel.Files.desktop %{buildroot}%{_datadir}/applications/org.wixzel.Files.desktop
install -Dm644 %{wx_src}/crates/wx-files/dist/mimeapps.list %{buildroot}%{_sysconfdir}/xdg/mimeapps.list
# Mounts drives when they're plugged in (udisks2), for every user session.
install -Dm644 %{wx_src}/crates/wx-files/dist/wixzel-automount.service %{buildroot}%{_userunitdir}/wixzel-automount.service
install -Dm644 %{wx_src}/crates/wx/dist/wixzel-agent-update.service %{buildroot}%{_userunitdir}/wixzel-agent-update.service
install -Dm644 %{wx_src}/crates/wx/dist/wixzel-agent-update.timer %{buildroot}%{_userunitdir}/wixzel-agent-update.timer
install -Dm644 %{wx_src}/crates/wx/dist/wixzel-crash-help.service %{buildroot}%{_userunitdir}/wixzel-crash-help.service
# The model service's engine: llama.cpp's pinned release (dev/fetch-llama.sh),
# its libraries beside the one program, where wx-model looks for it.
mkdir -p %{buildroot}%{_libexecdir}/wixzel/llama
cp -a %{wx_src}/.cache/llama/engine/. %{buildroot}%{_libexecdir}/wixzel/llama/
rm -f %{buildroot}%{_libexecdir}/wixzel/llama/.from-*
install -Dm644 %{wx_src}/crates/wx-model/dist/wixzel-model.service %{buildroot}%{_userunitdir}/wixzel-model.service
install -Dm644 %{wx_src}/crates/wx/dist/wixzel-agent-usage.service %{buildroot}%{_userunitdir}/wixzel-agent-usage.service
install -Dm644 %{wx_src}/crates/wx/dist/wixzel-agent-usage.timer %{buildroot}%{_userunitdir}/wixzel-agent-usage.timer
mkdir -p %{buildroot}%{_datadir}/wixzel/profiles
install -Dm644 %{wx_src}/crates/wx/get-more.json %{buildroot}%{_datadir}/wixzel/get-more.json
cp -r %{wx_src}/profiles/. %{buildroot}%{_datadir}/wixzel/profiles/

# The image's own files (image/rootfs), so updates carry fixes to them.
# Three are owned by Fedora's packages (greetd, nftables,
# zram-generator-defaults): ours wait in image-files and are put in place
# by %%posttrans and the triggers below. bootc's kernel arguments only
# matter in the bootc images, which copy image/rootfs themselves.
cp -a %{wx_src}/image/rootfs/. %{buildroot}/
rm -rf %{buildroot}/usr/lib/bootc
ifiles=%{buildroot}%{_datadir}/wixzel/image-files
for f in etc/greetd/config.toml etc/sysconfig/nftables.conf usr/lib/systemd/zram-generator.conf; do
  install -Dm644 %{buildroot}/$f $ifiles/$f
  rm -f %{buildroot}/$f
done
install -Dm755 %{wx_src}/image/desktop-setup.sh $ifiles/desktop-setup.sh
# The rootfs files no glob below covers, for %%files (/etc ones as %%config).
(cd %{wx_src}/image/rootfs && find . \( -type f -o -type l \) | sed 's|^\.||') \
  | grep -v -e '^/usr/bin/' -e '^/usr/libexec/wixzel/' -e '^/usr/share/wixzel/' -e '^/usr/lib/bootc/' \
      -e '^/etc/greetd/config.toml$' -e '^/etc/sysconfig/nftables.conf$' -e '^/usr/lib/systemd/zram-generator.conf$' \
  | sed 's|^/etc/|%%config /etc/|' > %{_builddir}/wixzel-rootfs.list
# The Pi's own files; fstab stays the image's (it names the root partition).
cp -a %{wx_src}/image/rpi5/rootfs/. %{buildroot}/
rm -f %{buildroot}/etc/fstab
# System updates (ADR-0026): what this system is, where updates come from,
# the keys their manifests may be signed with, the download service and
# its user, and the boot step that keeps what got installed.
u=%{buildroot}%{_datadir}/wixzel/update
install -Dm644 %{wx_src}/image/update/source $u/source
install -Dm644 %{wx_src}/image/update/channel $u/channel
echo %{wx_build} > $u/build
echo arm64-rpi5 > $u/target
mkdir -p $u/keys
for k in %{wx_src}/image/update-keys/*.pub; do
  if [ -e "$k" ]; then install -m644 "$k" $u/keys/; fi
done
d=%{wx_src}/crates/wx-sys/dist
install -Dm644 $d/wixzel-update-fetch.service %{buildroot}%{_unitdir}/wixzel-update-fetch.service
install -Dm644 $d/wixzel-update-fetch.timer %{buildroot}%{_unitdir}/wixzel-update-fetch.timer
install -Dm644 $d/wixzel-update-settle.service %{buildroot}%{_unitdir}/wixzel-update-settle.service
# What Settings › Updates starts (polkit rule below).
for u in install back restart; do
  install -Dm644 $d/wixzel-update-$u.service %{buildroot}%{_unitdir}/wixzel-update-$u.service
done
install -Dm644 $d/wixzel-update.tmpfiles %{buildroot}%{_tmpfilesdir}/wixzel-update.conf
install -Dm644 $d/wixzel-update.sysusers %{buildroot}%{_sysusersdir}/wixzel-update.conf
install -Dm644 $d/50-wixzel-update.rules %{buildroot}%{_datadir}/polkit-1/rules.d/50-wixzel-update.rules
# os-release (fedora-release owns /usr/lib/os-release): ours, with the
# build's date, put in place by %%posttrans.
install -Dm644 %{wx_src}/image/os-release $ifiles/os-release
echo "BUILD_ID=$(date -u +%%Y-%%m-%%d.%%H%%M)" >> $ifiles/os-release

%post
systemd-sysusers wixzel-update.conf >/dev/null 2>&1 || :
systemd-tmpfiles --create wixzel-update.conf >/dev/null 2>&1 || :

%posttrans
# The image's files other packages own, our os-release, and the desktop's
# shared setup (idempotent; the image builds run it again themselves).
i=%{_datadir}/wixzel/image-files
for f in etc/greetd/config.toml etc/sysconfig/nftables.conf usr/lib/systemd/zram-generator.conf; do
  [ -d "$(dirname /$f)" ] && install -m644 $i/$f /$f || :
done
install -m644 $i/os-release /usr/lib/os-release || :
sh $i/desktop-setup.sh >/dev/null 2>&1 || echo "wixzel-os: the desktop setup didn't finish" >&2

%triggerin -- greetd
[ -d /etc/greetd ] && install -m644 %{_datadir}/wixzel/image-files/etc/greetd/config.toml /etc/greetd/config.toml || :

%triggerin -- nftables
install -m644 %{_datadir}/wixzel/image-files/etc/sysconfig/nftables.conf /etc/sysconfig/nftables.conf || :

%triggerin -- zram-generator-defaults
install -m644 %{_datadir}/wixzel/image-files/usr/lib/systemd/zram-generator.conf /usr/lib/systemd/zram-generator.conf || :

%triggerin -- fedora-release-common
install -m644 %{_datadir}/wixzel/image-files/os-release /usr/lib/os-release || :

%posttrans rpi5
systemctl enable wixzel-update-settle.service wixzel-update-fetch.timer >/dev/null 2>&1 || :

%files -f %{_builddir}/wixzel-rootfs.list
%{_licensedir}/%{name}
%exclude %{_libexecdir}/wixzel/edid-fallback
%exclude %{_datadir}/wixzel/update/target
%{_unitdir}/wixzel-update-fetch.service
%{_unitdir}/wixzel-update-fetch.timer
%{_unitdir}/wixzel-update-settle.service
%{_unitdir}/wixzel-update-install.service
%{_unitdir}/wixzel-update-back.service
%{_unitdir}/wixzel-update-restart.service
%{_tmpfilesdir}/wixzel-update.conf
%{_sysusersdir}/wixzel-update.conf
%{_datadir}/polkit-1/rules.d/50-wixzel-update.rules
%{_bindir}/*
%{_libexecdir}/wixzel
%{_datadir}/wixzel
%{_userunitdir}/wixzel-capd.service
%{_userunitdir}/wixzel-automount.service
%{_userunitdir}/wixzel-agent-update.service
%{_userunitdir}/wixzel-agent-update.timer
%{_userunitdir}/wixzel-crash-help.service
%{_userunitdir}/wixzel-agent-usage.service
%{_userunitdir}/wixzel-agent-usage.timer
%{_userunitdir}/wixzel-model.service
%{_unitdir}/wixzel-welcome.service
%attr(0440,root,root) %config(noreplace) %{_sysconfdir}/sudoers.d/wixzel-welcome
%{_sysusersdir}/wixzel-welcome.conf
%{_datadir}/icons/Wixzel
%{_datadir}/icons/Wixzel-Dark
%{_datadir}/backgrounds/wixzel
%{_datadir}/applications/wixzel-settings.desktop
%{_datadir}/applications/wixzel-store.desktop
%{_datadir}/fonts/wixzel
%{_datadir}/applications/org.wixzel.Files.desktop
%config(noreplace) %{_sysconfdir}/xdg/mimeapps.list

%files rpi5
%{_libexecdir}/wixzel/edid-fallback
%{_datadir}/wixzel/update/target
/usr/lib/firmware/edid/wixzel-fallback.bin
/usr/lib/repart.d/10-root.conf
/usr/lib/systemd/system-preset/20-wixzel-rpi5.preset
/usr/lib/systemd/system/wixzel-edid-fallback.service
/usr/lib/udev/rules.d/70-wixzel-edid-fallback.rules

%files -n wixzel-desktop
