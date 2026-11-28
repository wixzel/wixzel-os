#!/bin/sh
# Build the Wixzel icon theme (freedesktop icon theme spec) from Phosphor
# duotone shapes: Wixzel for the light look, Wixzel-Dark for the dark one.
# Aqeel chose A, duotone on quiet tiles (m4-gui-checklist.md, 2026-11-28):
# shapes in ink, apps on a muted tile, Terminal on an ink tile.
#
# The output, design/icons/Wixzel and Wixzel-Dark, is committed, so the image
# build only copies it (see docs/milestones/m4-gui-checklist.md, Icon set).
# Needs curl and tar; fetches Phosphor 2.1.1 (MIT) checked by hash, or takes
# a copy already on disk: PHOSPHOR_TGZ=path/to/core-2.1.1.tgz.
#   design/icons/build.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

url=https://registry.npmjs.org/@phosphor-icons/core/-/core-2.1.1.tgz
sum=313332be6190b724da24107addd781799b48bf76b13963f24501112ffe1baadd
if [ -n "${PHOSPHOR_TGZ:-}" ]; then cp "$PHOSPHOR_TGZ" "$tmp/core.tgz"; else curl -fsSL "$url" -o "$tmp/core.tgz"; fi
echo "$sum  $tmp/core.tgz" | sha256sum -c - >/dev/null 2>&1 \
    || echo "$sum  $tmp/core.tgz" | shasum -a 256 -c - >/dev/null \
    || { echo "Phosphor archive hash mismatch" >&2; exit 1; }
mkdir "$tmp/ph"
tar -xzf "$tmp/core.tgz" -C "$tmp/ph"
duo=$tmp/ph/package/assets/duotone

# The shape's paths, without the outer <svg> element.
inner() {
    sed -e 's|<svg[^>]*>||' -e 's|</svg>||' "$duo/$1-duotone.svg"
}

# Plain shape in one colour.
shape() { # phosphor colour > svg
    printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="%s">%s</svg>\n' "$2" "$(inner "$1")"
}

# App icon: the shape on a rounded tile, as in the dock.
tile() { # phosphor tile-colour shape-colour edge-colour > svg
    edge=""
    [ -n "$4" ] && edge=" stroke=\"$4\" stroke-width=\"3\""
    printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><rect x="8" y="8" width="240" height="240" rx="68" fill="%s"%s/><g fill="%s" transform="translate(56 56) scale(0.5625)">%s</g></svg>\n' \
        "$2" "$edge" "$3" "$(inner "$1")"
}

# context  freedesktop names...  =  phosphor shape
# Apps get a tile; "app-ink" gets the ink tile (Terminal).
map='
apps-ink   org.codeberg.dnkl.foot foot utilities-terminal org.gnome.Terminal = terminal-window
apps       system-file-manager org.gnome.Nautilus org.wixzel.Files = folder
apps       web-browser firefox org.mozilla.firefox = globe
apps       preferences-system org.wixzel.Settings preferences-desktop = gear
apps       accessories-text-editor text-editor = note-pencil
apps       image-viewer = image
apps       accessories-calculator = calculator
apps       multimedia-audio-player = music-notes
apps       application-x-executable application-default-icon = app-window
places     folder inode-directory = folder-simple
places     folder-open = folder-open
places     user-home = house
places     user-desktop = desktop
places     folder-download = download-simple
places     folder-documents = file-text
places     folder-pictures = image
places     folder-music = music-notes
places     user-trash = trash
places     drive-harddisk = hard-drives
mimetypes  text-x-generic text-plain = file-text
mimetypes  application-pdf = file-pdf
mimetypes  image-x-generic = file-image
mimetypes  audio-x-generic = file-audio
mimetypes  video-x-generic = file-video
mimetypes  text-x-script application-x-shellscript text-x-source = file-code
mimetypes  x-office-document application-msword = file-doc
mimetypes  package-x-generic application-zip application-x-archive = file-zip
mimetypes  application-x-generic unknown = file
status     network-wireless-signal-excellent network-wireless-connected = wifi-high
status     network-wireless-signal-good network-wireless-signal-ok = wifi-medium
status     network-wireless-signal-weak network-wireless-signal-none = wifi-low
status     network-wireless-offline network-wireless-disabled network-offline = wifi-slash
status     battery-full battery-good battery-level-100 battery-level-80 = battery-high
status     battery-low battery-level-50 battery-level-40 = battery-medium
status     battery-caution battery-empty battery-level-10 = battery-low
status     battery-full-charging battery-good-charging battery-low-charging = battery-charging
status     audio-volume-high = speaker-high
status     audio-volume-medium audio-volume-low = speaker-low
status     audio-volume-muted = speaker-x
status     microphone-sensitivity-high audio-input-microphone-high = microphone
status     microphone-sensitivity-muted microphone-disabled = microphone-slash
status     bluetooth-active bluetooth-disabled = bluetooth
status     dialog-information = info
status     dialog-warning = warning
status     dialog-error = x-circle
status     dialog-question = question
status     preferences-system-notifications notification = bell
status     changes-prevent = lock
status     security-high = shield-check
actions    edit-copy = copy
actions    edit-delete = trash
actions    edit-find system-search = magnifying-glass
actions    document-new = file-plus
actions    document-open = folder-open
actions    document-save = floppy-disk
actions    go-previous = arrow-left
actions    go-next = arrow-right
actions    go-up = arrow-up
actions    pan-down = caret-down
actions    pan-end pan-start-rtl = caret-right
actions    pan-start pan-end-rtl = caret-left
actions    list-add = plus
actions    list-remove window-minimize = minus
actions    window-close process-stop = x
actions    window-maximize = square
actions    window-restore = copy-simple
actions    view-refresh = arrows-clockwise
actions    edit-undo = arrow-counter-clockwise
actions    edit-redo = arrow-clockwise
actions    open-menu view-list = list
actions    view-more = dots-three
actions    view-grid = squares-four
actions    object-select = check
actions    system-shutdown = power
actions    system-lock-screen = lock
actions    media-playback-start = play
actions    media-playback-pause = pause
actions    media-playback-stop = stop
devices    computer = desktop
devices    input-keyboard = keyboard
devices    audio-input-microphone = microphone
devices    audio-speakers = speaker-high
devices    camera-photo camera-web = camera
devices    drive-removable-media = usb
devices    phone = device-mobile
devices    printer = printer
devices    input-mouse = mouse
devices    network-wired = plugs-connected
'

# theme  ink  muted-tile  edge  ink-tile  shape-on-ink-tile   (from design/tokens.json)
build() {
    name=$1 ink=$2 tile=$3 edge=$4 inktile=$5 inkfg=$6 comment=$7
    out=$here/$name
    rm -rf "$out"
    dirs=""
    for ctx in actions apps devices mimetypes places status; do
        mkdir -p "$out/scalable/$ctx"
        dirs="$dirs${dirs:+,}scalable/$ctx"
    done
    echo "$map" | while read -r ctx rest; do
        [ -n "$ctx" ] || continue
        names=${rest%%=*}
        ph=$(echo "${rest#*=}" | tr -d ' ')
        [ -f "$duo/$ph-duotone.svg" ] || { echo "no Phosphor shape $ph" >&2; exit 1; }
        dir=$ctx
        [ "$ctx" = apps-ink ] && dir=apps
        for n in $names; do
            case $ctx in
                apps-ink) tile "$ph" "$inktile" "$inkfg" "" > "$out/scalable/$dir/$n.svg" ;;
                apps) tile "$ph" "$tile" "$ink" "$edge" > "$out/scalable/$dir/$n.svg" ;;
                *) shape "$ph" "$ink" > "$out/scalable/$dir/$n.svg" ;;
            esac
            # Symbolic: GTK recolours these to the text colour.
            shape "$ph" "$ink" > "$out/scalable/$dir/$n-symbolic.svg"
        done
    done
    {
        printf '[Icon Theme]\nName=%s\nComment=%s\nInherits=hicolor\nDirectories=%s\n' "$name" "$comment" "$dirs"
        for ctx in actions apps devices mimetypes places status; do
            case $ctx in
                actions) c=Actions ;; apps) c=Applications ;; devices) c=Devices ;;
                mimetypes) c=MimeTypes ;; places) c=Places ;; status) c=Status ;;
            esac
            printf '\n[scalable/%s]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\nContext=%s\n' "$ctx" "$c"
        done
    } > "$out/index.theme"
    # Window buttons, which GTK draws for apps with their own title bar
    # (Chromium, Electron): Phosphor bold, as on the title bar's tiles.
    for pair in window-minimize:minus-bold window-maximize:square-bold \
        window-restore:copy-bold window-close:x-bold; do
        sed -e 's/ width="24" height="24"//' -e "s/currentColor/$ink/" \
            "$here/../../ui/icons/${pair#*:}.svg" > "$out/scalable/actions/${pair%%:*}-symbolic.svg"
    done
    echo "built $out ($(find "$out" -name '*.svg' | wc -l | tr -d ' ') icons)"
}

build Wixzel      "#191815" "#E7E6E3" "#DDDCD9" "#191815" "#FCFCFB" "Wixzel OS icons and pointer"
build Wixzel-Dark "#F4F3F2" "#24231F" "#2C2B27" "#F4F3F2" "#0F0E0C" "Wixzel OS icons and pointer, dark"
