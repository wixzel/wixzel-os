-- Wixzel OS: each monitor's resolution and size, as Settings saved them
-- (docs/milestones/m4-settings.md). One line per monitor in
-- ~/.config/wixzel/display: "HDMI-A-1 2560x1440@60 1.25". Comes after the
-- default rule in desktop.lua, so a saved monitor overrides it. Settings
-- runs `hyprctl reload` after saving, which runs this again. Lines that
-- don't read are skipped.
do
    local dir = os.getenv("XDG_CONFIG_HOME")
    if not dir or dir == "" then
        dir = (os.getenv("HOME") or "") .. "/.config"
    end
    local f = io.open(dir .. "/wixzel/display", "r")
    if f then
        for line in f:lines() do
            local out, w, h, hz, scale =
                line:match("^%s*([%w%-]+)%s+(%d+)x(%d+)@(%d+)%s+([%d%.]+)%s*$")
            local s = tonumber(scale or "")
            if out and s and s >= 0.5 and s <= 4 then
                hl.monitor({
                    output   = out,
                    mode     = w .. "x" .. h .. "@" .. hz,
                    position = "auto",
                    scale    = s,
                })
            end
        end
        f:close()
    end
end
