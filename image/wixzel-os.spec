# Wixzel OS services as one RPM, from binaries already built by cargo
# (image/Containerfile). Defines: wx_version, wx_bin (the binaries), wx_src
# (the repository, for manifests and units).
%global debug_package %{nil}
# No post-install rewriting (stripping, build-id fixes): the manifests pin
# each provider's SHA-256 as installed, and cargo already stripped them.
%global __os_install_post %{nil}
# The engine's own libraries come with it: no requirements or provides
# derived from them (it runs on Fedora as is; check.sh runs it).
%global __requires_exclude_from ^%{_libexecdir}/wixzel/llama/.*$
%global __provides_exclude_from ^%{_libexecdir}/wixzel/llama/.*$

Name:           wixzel-os
Version:        %{wx_version}
Release:        1%{?dist}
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
wx-store, the Store (apps from Flathub).

%install
# Every program in one folder: wx finds wx-orchestrator, wx-sys and os-mcp
# beside itself.
for b in capd wxctl os-mcp wx wx-sys wx-sandbox wx-orchestrator wx-model wx-voice wx-shell wx-welcome wx-settings wx-files wx-store; do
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

%files
%{_licensedir}/%{name}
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
