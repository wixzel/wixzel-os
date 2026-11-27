#!/bin/sh
# Build and load the wixzel_agent SELinux module, then relabel the user's
# home so the module's types apply. Needs sudo (loading policy is root's job).
# Usage: dev/selinux.sh [install | remove | permissive | enforcing]
set -eu
here=$(cd "$(dirname "$0")/../selinux" && pwd)
build=${TMPDIR:-/tmp}/wixzel-selinux
case "${1:-install}" in
install)
  rm -rf "$build" && mkdir -p "$build" && cp "$here"/wixzel_agent.* "$build"/
  make -s -C "$build" -f /usr/share/selinux/devel/Makefile wixzel_agent.pp
  sudo semodule -i "$build/wixzel_agent.pp"
  restorecon -R "$HOME" 2>/dev/null || true
  echo "wixzel_agent loaded; $HOME relabelled"
  ;;
remove) sudo semodule -r wixzel_agent && restorecon -R "$HOME" ;;
permissive) sudo semanage permissive -a wx_agent_t ;;
enforcing) sudo semanage permissive -d wx_agent_t ;;
*) echo "usage: dev/selinux.sh [install | remove | permissive | enforcing]" >&2; exit 2 ;;
esac
