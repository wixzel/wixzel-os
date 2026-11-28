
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
    -- know the display: hand it to the user's systemd and D-Bus.
    hl.exec_cmd("systemctl --user import-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XCURSOR_THEME")
    -- Bring foot's and GTK's files in line with the stored light/dark
    -- choice before anything opens (the shell reads the choice itself).
    hl.exec_cmd("wx-shell theme --apply")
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
    hl.exec_cmd("wx-shell desktop")
    hl.exec_cmd("wx-shell")
end)
-- Super+Enter: a terminal. Super+Space: the ask bar. Super on its own
-- (on release, so Super+key shortcuts still work): Wixzel Home, which a
-- second press closes.
hl.bind(mainMod .. " + Return", hl.dsp.exec_cmd(terminal))
hl.bind(mainMod .. " + SPACE", hl.dsp.exec_cmd("wx-shell ask"))
hl.bind(mainMod .. " + SUPER_L", hl.dsp.exec_cmd("wx-shell home"), { release = true })
-- Super+H: show or hide minimised windows (the title bar's minimise moves a
-- window to this hidden workspace). A stopgap until the ask bar lists them.
hl.bind(mainMod .. " + H", hl.dsp.workspace.toggle_special("minimized"))
-- Home and the ask bar animate themselves.
hl.layer_rule({ name = "wixzel-home", match = { namespace = "^wx-home$" }, no_anim = true })
hl.layer_rule({ name = "wixzel-ask", match = { namespace = "^wx-ask$" }, no_anim = true })
