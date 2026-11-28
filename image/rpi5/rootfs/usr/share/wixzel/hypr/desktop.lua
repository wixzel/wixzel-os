
-- Wixzel OS: the desktop (docs/milestones/m4-toolkit.md). The wallpaper
-- comes from swaybg; the desktop's apps, files and widgets, the dock, the
-- ask bar and Wixzel Home are wx-shell, each its own small process.
hl.on("hyprland.start", function()
    -- Bring foot's and GTK's files in line with the stored light/dark
    -- choice before anything opens (the shell reads the choice itself).
    hl.exec_cmd("wx-shell theme --apply")
    hl.exec_cmd("swaybg -m fill -i /usr/share/backgrounds/wixzel/pastel-sea.jpg")
    hl.exec_cmd("wx-shell desktop")
    hl.exec_cmd("wx-shell")
end)
-- Super+Enter: a terminal. Super+Space: the ask bar. Super on its own
-- (on release, so Super+key shortcuts still work): Wixzel Home, which a
-- second press closes.
hl.bind(mainMod .. " + Return", hl.dsp.exec_cmd(terminal))
hl.bind(mainMod .. " + SPACE", hl.dsp.exec_cmd("wx-shell ask"))
hl.bind(mainMod .. " + SUPER_L", hl.dsp.exec_cmd("wx-shell home"), { release = true })
-- Home and the ask bar animate themselves.
hl.layer_rule({ name = "wixzel-home", match = { namespace = "^wx-home$" }, no_anim = true })
hl.layer_rule({ name = "wixzel-ask", match = { namespace = "^wx-ask$" }, no_anim = true })
