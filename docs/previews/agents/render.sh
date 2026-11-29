#!/bin/sh
# Render the agents previews, light and dark, with slint-viewer.
#   docs/previews/agents/render.sh [OUT_DIR] [NAME...]
# NAME is a file's stem without .slint (01-agent-picker); default: all.
set -eu
cd "$(dirname "$0")/../../.."
here=docs/previews/agents
out=${1:-$here/png}
[ $# -gt 0 ] && shift
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# shot STEM SIZE [COMPONENT] [OUTNAME] [EXTRA_JSON]
shot() {
    stem=$1 size=$2 comp=${3:-} name=${4:-$1} extra=${5:-} key=${6:-dark}
    for t in light dark; do
        d=false; [ "$t" = dark ] && d=true
        echo "{\"$key\":$d${extra:+,$extra}}" > "$tmp/p.json"
        set -- -p ui/slint-project.json --load-data "$tmp/p.json" --size "$size" \
            --screenshot "$out/$name-$t.png"
        [ -n "$comp" ] && set -- "$@" --component "$comp"
        if ! slint-viewer "$@" "$here/$stem.slint" > "$tmp/log" 2>&1; then
            cat "$tmp/log"; echo "FAILED: $name-$t" >&2; exit 1
        fi
        grep -A6 '^error' "$tmp/log" && { echo "FAILED: $name-$t" >&2; exit 1; } || true
        echo "rendered $out/$name-$t.png"
    done
}

want() { [ -z "$only" ] || echo " $only " | grep -q " $1 "; }
only="$*"

want 01-agent-picker   && shot 01-agent-picker 2048x1152
want 02-settings-agents && shot 02-settings-agents 1200x1900 SettingsAgents
want 02-settings-agents && shot 02-settings-agents 1200x860 SettingsAgents 02-settings-agents-window
want 03-agents-popover && shot 03-agents-popover 2048x1152 AgentsPopover
want 03-agents-popover && shot 03-agents-popover 760x300 PillStates 03-dock-pill-states
want 04-files-home     && shot 04-files-home 1200x760 FilesFolderMenu 04-files-open-in-agent "" theme-dark
want 04-files-home     && shot 04-files-home 2048x1152 HomePinned 04-home-pinned-agent
want 05-crash-help     && shot 05-crash-help 2048x1152 CrashNotification 05-crash-notification
want 05-crash-help     && shot 05-crash-help 1200x860 CrashSettings 05-crash-settings
want 06-home-get-more  && shot 06-home-get-more 2048x1152
want 07-setup-models   && shot 07-setup-models 2048x1152
want 08-activity-context && shot 08-activity-context 1200x1000 ActivityPage 08-activity
want 08-activity-context && shot 08-activity-context 1200x940 ContextPage 08-context
want 09-ai-models     && shot 09-ai-models 1200x860 SettingsModels 09-ai-models
want 09-ai-models     && shot 09-ai-models 1200x860 SettingsModels 09-ai-models-adding-key '"adding":true'
want 09-ai-models     && shot 09-ai-models 1200x1060 SettingsAgentsNew 09-agents-models
want 09-ai-models     && shot 09-ai-models 1200x1180 SettingsAgentsNew 09-agents-model-menu '"menu":true'
want 10-settings-search && shot 10-settings-search 1200x860 SettingsSearch 10-search-results
want 10-settings-search && shot 10-settings-search 1200x860 SettingsSearchOpened 10-search-opened
want 10-settings-search && shot 10-settings-search 1200x860 SettingsSearchEmpty 10-search-none
want 11-store         && shot 11-store 1200x860 Discover 11-store-discover
want 11-store         && shot 11-store 1200x860 AppPage 11-store-app
want 11-store         && shot 11-store 1200x860 AppPage 11-store-installing '"installing":true'
want 11-store         && shot 11-store 1200x860 Installed 11-store-installed
true
