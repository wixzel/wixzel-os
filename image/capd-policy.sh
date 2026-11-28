#!/bin/sh
# capd's ExecStartPre: the user's policy, from the image's template with
# their uid filled in, the first time capd starts. These grants are the
# user's own (what the ask bar's plans act with, m2-orchestrator.md); agents
# get none from it. A policy still holding the old empty default (images
# before 2026-11-28) is replaced too; any other is left alone.
set -eu
policy="${XDG_CONFIG_HOME:-$HOME/.config}/wixzel/policy.json"
template=/usr/share/wixzel/policy.json
if [ -f "$policy" ] && ! tr -d ' \n' < "$policy" | grep -qx '{"version":0,"grants":\[\]}'; then
  exit 0
fi
mkdir -p "$(dirname "$policy")"
umask 077
sed "s/@UID@/$(id -u)/g" "$template" > "$policy.new"
mv "$policy.new" "$policy"
