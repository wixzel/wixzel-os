-- The welcome setup's own Hyprland session (wixzel-welcome.service): no
-- binds, no bar, no Hyprland branding; just wx-welcome, then exit.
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
hl.config({
    misc = {
        force_default_wallpaper          = 0,
        disable_hyprland_logo            = true,
        disable_splash_rendering         = true,
        disable_hyprland_guiutils_check  = true,
        -- The welcome's own background (light theme bg) behind the first frame.
        background_color                 = "rgba(fcfcfbff)",
    },
    ecosystem = {
        no_update_news  = true,
        no_donation_nag = true,
    },
    animations = { enabled = false },
    cursor = { inactive_timeout = 0 },
})
-- When wx-welcome ends, the session ends, so tty1's login (the new user's
-- desktop) can start. Hyprland 0.57's dispatchers are Lua: the old
-- `hyprctl dispatch exit` does nothing, which left this session's white
-- background up after setup (found on the Pi, 2026-11-28). If the exit
-- doesn't take within 5 s, every process of this setup user (Hyprland and
-- start-hyprland too) is ended, so a blank screen can never stay up; systemd
-- counts SIGTERM as a clean stop.
hl.on("hyprland.start", function()
    hl.exec_cmd([[sh -c '/usr/bin/wx-welcome; hyprctl dispatch "hl.dsp.exit()"; sleep 5; kill -s TERM -- -1']])
end)
