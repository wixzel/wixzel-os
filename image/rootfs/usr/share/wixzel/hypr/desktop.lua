
-- Wixzel OS: the desktop (docs/milestones/m4-toolkit.md). The wallpaper
-- comes from swaybg; the desktop's apps, files and widgets, the dock, the
-- ask bar and Wixzel Home are wx-shell, each its own small process.
-- The monitor's highest resolution, at scale 1. With "preferred" and an
-- automatic scale, a 2560 x 1440 MSI monitor on the Pi came up as a 4:3
-- picture of about 510 x 380 logical pixels, too small for the welcome and
-- the desktop (2026-11-28). "highres" skips a preferred mode the Pi can't
-- send. Until there's a display setting, scale 1; the shell draws sharp at
-- any integer scale the output asks for.
hl.monitor({
    output   = "",
    mode     = "highres",
    position = "auto",
    scale    = 1,
})
-- Title bars on every window: hyprbars from wx-hyprland, with Wixzel's tile
-- buttons; its look is set in the theme (hyprland-theme-*.lua) once loaded.
-- Skipped when the wx-hyprland installed doesn't have it yet.
do
    local so = "/usr/lib/wixzel/hyprland/lib/hyprbars.so"
    local f = io.open(so, "r")
    if f then
        f:close()
        hl.plugin.load(so)
    end
end
-- The Wixzel pointer in Hyprland and in every app it starts.
hl.env("XCURSOR_THEME", "Wixzel")
hl.on("hyprland.start", function()
    -- Services started on demand (the portals, gnome-keyring) need to
    -- know the display: hand it to the user's systemd and D-Bus. Then start
    -- the graphical session, which the portals require (wixzel-session.target),
    -- afresh: after Log out the old one may still run with the old display.
    hl.exec_cmd([[sh -c 'systemctl --user import-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XCURSOR_THEME; systemctl --user restart --no-block wixzel-session.target']])
    -- Bring foot's and GTK's files in line with the stored light/dark
    -- choice before anything opens (the shell reads the choice itself).
    hl.exec_cmd("wx-shell theme --apply")
    -- Each agent's command (claude, codex, gemini…) as a wrapper first on
    -- PATH in every Terminal (~/.bashrc.d/wixzel-agents.sh), so an agent
    -- typed there runs in its sandbox, as a session the dock lists (R2.45).
    -- Again at each login, so new agents and a moved wx are picked up.
    hl.exec_cmd("wx install-wrappers")
    -- Browsers started without an app's CHROME_DESKTOP, so a sign-in page
    -- an Electron app (the Claude app) opens hands claude:// back (R2.71):
    -- copies of the browsers' entries in ~/.local/share/applications.
    hl.exec_cmd("/usr/libexec/wixzel/browser-entry")
    -- URL handlers of apps installed for this user only (an AppImage or a
    -- tarball's .desktop in ~/.local/share/applications), so xdg-open finds
    -- e.g. claude:// for a sign-in callback.
    hl.exec_cmd([[sh -c 'd="$HOME/.local/share/applications"; [ -d "$d" ] && update-desktop-database -q "$d"']])
    -- The wallpaper chosen in Settings (~/.config/wixzel/wallpaper, one
    -- name), or pastel sea.
    local wall = "pastel-sea"
    do
        local dir = os.getenv("XDG_CONFIG_HOME")
        if not dir or dir == "" then
            dir = (os.getenv("HOME") or "") .. "/.config"
        end
        local f = io.open(dir .. "/wixzel/wallpaper", "r")
        local word = f and f:read("l") or ""
        if f then f:close() end
        word = word:match("^%s*([%w%-]+)%s*$")
        local path = word and ("/usr/share/backgrounds/wixzel/" .. word .. ".jpg")
        local img = path and io.open(path, "r")
        if img then img:close(); wall = word end
    end
    hl.exec_cmd("swaybg -m fill -i /usr/share/backgrounds/wixzel/" .. wall .. ".jpg")
    -- The desktop and the dock, started again if they end: they go when
    -- their display is unplugged, and Settings ends them when the main
    -- display changes, so they come back on the main one (m4-settings.md,
    -- "More than one display"). The loop stops with Hyprland.
    hl.exec_cmd([[sh -c 'while hyprctl version >/dev/null 2>&1; do wx-shell desktop; sleep 1; done']])
    hl.exec_cmd([[sh -c 'while hyprctl version >/dev/null 2>&1; do wx-shell; sleep 1; done']])
end)
-- Super+Enter: a terminal. Super+Space: the ask bar. Super on its own
-- (on release, so Super+key shortcuts still work): Wixzel Home, which a
-- second press closes.
hl.bind(mainMod .. " + Return", hl.dsp.exec_cmd(terminal))
hl.bind(mainMod .. " + SPACE", hl.dsp.exec_cmd("wx-shell ask"))
-- Super+A: the default agent in a new Terminal, in the last project
-- (wx agent start; m4-agents.md M2).
hl.bind(mainMod .. " + A", hl.dsp.exec_cmd("wx agent start"))
hl.bind(mainMod .. " + SUPER_L", hl.dsp.exec_cmd("wx-shell home"), { release = true })
-- Super+H: show or hide minimised windows (the title bar's minimise moves a
-- window to this hidden workspace). A stopgap until the ask bar lists them.
hl.bind(mainMod .. " + H", hl.dsp.workspace.toggle_special("minimized"))
-- Super+L: the lock screen (wx-shell lock; a second one does nothing). It
-- works while locked too, so if the lock screen ever dies, Super+L puts a
-- new one up in its place (allow_session_lock_restore) instead of leaving
-- Hyprland's "lock screen died" screen with no way back in.
hl.bind(mainMod .. " + L", hl.dsp.exec_cmd("wx-shell lock"), { locked = true })
hl.config({ misc = { allow_session_lock_restore = true } })
-- Windows float and stack, as on any desktop, never tile (architecture
-- §4.10: a tiling look is a Linux tell). The title bar's buttons assume it:
-- maximise fills the screen above the dock, dragging the bar moves the
-- window where it is (a tiled window jumped when dragged out of its tile,
-- on the Pi, 2026-11-28), and the edges resize it.
hl.config({
    general = { resize_on_border = true, extend_border_grab_area = 12 },
    -- Focus moves on a click (or Alt+Tab), never by just pointing at a
    -- window (the example config's follow_mouse = 1 did, on the Pi).
    input = { follow_mouse = 2 },
    -- Bringing a window forward from the dock or Alt+Tab leaves the pointer
    -- where it is (it jumped to the window's middle, on the Pi, R2.4).
    cursor = { no_warps = true },
})
hl.window_rule({ name = "wixzel-float", match = { class = ".*" }, float = true, center = true })
-- A minimised window (in special:minimized) comes back to the workspace
-- you're on when it's brought forward, from the dock or anywhere else.
-- Without this the dock showed it inside the hidden workspace, and
-- minimising it again did nothing (it was already there).
hl.on("window.active", function(w)
    local ws = w and w.workspace
    if ws and ws.special and string.find(ws.name or "", "minimized", 1, true) then
        local here = hl.get_active_workspace()
        if here then
            hl.dispatch(hl.dsp.window.move({ window = w, workspace = here, follow = false }))
            -- Bringing it forward opened the hidden workspace, showing every
            -- minimised window (the dock restored all of them, on the Pi);
            -- close it again so only this one comes back.
            local shown = hl.get_active_special_workspace()
            if shown and string.find(shown.name or "", "minimized", 1, true) then
                hl.dispatch(hl.dsp.workspace.toggle_special("minimized"))
            end
            hl.dispatch(hl.dsp.focus({ window = w }))
            hl.dispatch(hl.dsp.window.bring_to_top())
        end
    end
end)
-- An app's own minimise button (Chromium's, an Electron app's) does what the
-- title bar's does: the window goes to special:minimized (R2.11; needs
-- wx-hyprland's hyprland-xdg-states.patch, which passes the request here).
hl.on("window.minimize", function(w, minimized)
    if minimized and w and w.mapped then
        hl.dispatch(hl.dsp.window.move({ window = w, workspace = "special:minimized", follow = false }))
    end
end)
-- A new window always fits the screen above the dock, its top on screen.
-- Chromium opened as tall as the whole screen, and the centring rule put
-- its tab strip above the top edge, out of reach (R2.12).
hl.on("window.open", function(w)
    if not w or not w.floating or (w.fullscreen or 0) ~= 0 then return end
    local m, size, at = w.monitor, w.size, w.at
    if not m or not size or not at or not m.scale or m.scale <= 0 then return end
    local r, pos, gap = m.reserved or {}, m.position or { x = 0, y = 0 }, 16
    local ax = pos.x + (r.left or 0) + gap
    local ay = pos.y + (r.top or 0) + gap
    local aw = math.floor(m.width / m.scale - (r.left or 0) - (r.right or 0) - 2 * gap)
    local ah = math.floor(m.height / m.scale - (r.top or 0) - (r.bottom or 0) - 2 * gap)
    if aw <= 0 or ah <= 0 then return end
    local nw, nh = math.min(size.x, aw), math.min(size.y, ah)
    local nx, ny
    if nw ~= size.x or nh ~= size.y then
        hl.dispatch(hl.dsp.window.resize({ x = nw, y = nh, window = w }))
        nx, ny = ax + math.floor((aw - nw) / 2), ay + math.floor((ah - nh) / 2)
    else
        nx = math.max(ax, math.min(at.x, ax + aw - nw))
        ny = math.max(ay, math.min(at.y, ay + ah - nh))
    end
    if nx ~= at.x or ny ~= at.y then
        hl.dispatch(hl.dsp.window.move({ x = nx, y = ny, window = w }))
    end
end)
-- Screenshots (R2.7): Print takes the screen, Super+Shift+S an area you
-- drag out. Saved in Pictures/Screenshots, copied, and a notification says so.
hl.bind("Print", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/screenshot.sh screen"))
hl.bind(mainMod .. " + SHIFT + S", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/screenshot.sh area"))
-- Super+Shift+T: text in a dragged-out area to the clipboard, read on this
-- device by Tesseract (m4-agents.md, "Also from Omarchy").
hl.bind(mainMod .. " + SHIFT + T", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/screen-text.sh"))
-- Super+D to talk: typed into the window in front, or a request when no
-- window is (voice-key.sh; m4-agents.md Part 2 item 3). Held, letting go
-- sends; pressed once, the next press sends (voice-key.sh times it).
-- Aqeel's pick (m4-pi-issues R2.63; Super+V was Hyprland's float toggle).
hl.bind(mainMod .. " + D", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/voice-key.sh"))
hl.bind(mainMod .. " + D", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/voice-key.sh release"), { release = true })
-- The window keys (m4-pi-issues R2.65; Settings > Keyboard lists them).
-- Super+Left/Right: the left or right half of the screen above the dock.
-- Super+Up: maximise. Super+Down: back to where it was, or minimise.
hl.bind(mainMod .. " + left", hl.dsp.exec_cmd("wx-shell snap left"))
hl.bind(mainMod .. " + right", hl.dsp.exec_cmd("wx-shell snap right"))
hl.bind(mainMod .. " + up", hl.dsp.exec_cmd("wx-shell snap up"))
hl.bind(mainMod .. " + down", hl.dsp.exec_cmd("wx-shell snap down"))
-- Super+W closes the window, Super+F makes it full screen (or not); in
-- full screen the title bar comes back at the top edge (R2.68).
hl.bind(mainMod .. " + W", hl.dsp.window.close())
hl.bind(mainMod .. " + F", hl.dsp.exec_cmd("wx-shell full-screen-bar --toggle"))
-- Super+Shift+Left/Right: the window to the screen on that side.
hl.bind(mainMod .. " + SHIFT + left", hl.dsp.window.move({ monitor = "l" }))
hl.bind(mainMod .. " + SHIFT + right", hl.dsp.window.move({ monitor = "r" }))
-- Super+K: every key, in Settings. Super+Escape: lock, sleep, restart, off.
hl.bind(mainMod .. " + K", hl.dsp.exec_cmd("wx-settings keyboard"))
hl.bind(mainMod .. " + Escape", hl.dsp.exec_cmd("wx-shell home --quick"))
-- Alt+Tab and Alt+Shift+Tab: the switcher (wx-shell switch), the last used
-- window first. While it's open these keys still come here, and the new run
-- moves the open switcher's pick; letting go of Alt brings it forward.
hl.bind("ALT + Tab", hl.dsp.exec_cmd("wx-shell switch next"))
hl.bind("ALT + SHIFT + Tab", hl.dsp.exec_cmd("wx-shell switch prev"))
-- Home and the ask bar animate themselves.
hl.layer_rule({ name = "wixzel-home", match = { namespace = "^wx-home$" }, no_anim = true })
hl.layer_rule({ name = "wixzel-ask", match = { namespace = "^wx-ask$" }, no_anim = true })
hl.layer_rule({ name = "wixzel-switch", match = { namespace = "^wx-switch$" }, no_anim = true })
