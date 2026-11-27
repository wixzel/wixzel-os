-- The welcome setup's own Hyprland session (wixzel-welcome.service): no
-- binds, no bar, no Hyprland branding; just wx-welcome, then exit.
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
hl.on("hyprland.start", function()
    hl.exec_cmd("sh -c '/usr/bin/wx-welcome; hyprctl dispatch exit'")
end)
