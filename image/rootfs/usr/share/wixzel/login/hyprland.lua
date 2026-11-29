-- The login screen's own Hyprland session (greetd, etc/greetd/config.toml):
-- no binds, no bar, no Hyprland branding; just `wx-shell login`, then exit,
-- so greetd starts the desktop of whoever logged in.
-- As in the welcome setup: the monitor's highest resolution, at scale 1.
hl.monitor({
    output   = "",
    mode     = "highres",
    position = "auto",
    scale    = 1,
})
hl.config({
    misc = {
        force_default_wallpaper          = 0,
        disable_hyprland_logo            = true,
        disable_splash_rendering         = true,
        disable_hyprland_guiutils_check  = true,
        -- The login screen's own ground (lock.slint) behind the first frame.
        background_color                 = "rgba(191815ff)",
    },
    ecosystem = {
        no_update_news  = true,
        no_donation_nag = true,
    },
    animations = { enabled = false },
    cursor = { inactive_timeout = 0 },
})
-- When wx-shell login ends (someone logged in), the session ends and greetd
-- starts theirs. If the exit doesn't take within 5 s, every process of the
-- login screen's user is ended, so a blank screen can never stay up (as in
-- crates/wx-welcome/dist/hyprland.lua). If wx-shell login fails to start,
-- greetd starts the login screen again.
hl.on("hyprland.start", function()
    hl.exec_cmd([[sh -c '/usr/bin/wx-shell login; hyprctl dispatch "hl.dsp.exit()"; sleep 5; kill -s TERM -- -1']])
end)
