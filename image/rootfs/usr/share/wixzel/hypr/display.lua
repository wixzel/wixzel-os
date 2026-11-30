-- Wixzel OS: each monitor's resolution and size, and how more than one
-- display is used, as Settings saved them (docs/milestones/m4-settings.md).
-- ~/.config/wixzel/display has "main eDP-1", "mirror on|off", then one line
-- per monitor: "HDMI-A-1 2560x1440@60 1.25". Comes after the default rule
-- in desktop.lua, so a saved monitor overrides it. Settings runs
-- `hyprctl reload` after saving, which runs this again. Lines that don't
-- read are skipped.
--
-- With a main display saved: it sits at the top left (0 x 0) and the
-- others to its right, or, with "mirror on", the others show its picture.
-- Without one (an older file): every monitor placed automatically.
do
    local dir = os.getenv("XDG_CONFIG_HOME")
    if not dir or dir == "" then
        dir = (os.getenv("HOME") or "") .. "/.config"
    end
    local f = io.open(dir .. "/wixzel/display", "r")
    if f then
        local main, mirror, monitors = nil, false, {}
        for line in f:lines() do
            local m = line:match("^%s*main%s+([%w%-]+)%s*$")
            local mi = line:match("^%s*mirror%s+(%a+)%s*$")
            local out, w, h, hz, scale =
                line:match("^%s*([%w%-]+)%s+(%d+)x(%d+)@(%d+)%s+([%d%.]+)%s*$")
            local s = tonumber(scale or "")
            if m then
                main = m
            elseif mi then
                mirror = (mi == "on")
            elseif out and s and s >= 0.5 and s <= 4 then
                monitors[#monitors + 1] = { out = out, mode = w .. "x" .. h .. "@" .. hz, scale = s }
            end
        end
        f:close()
        for _, mon in ipairs(monitors) do
            local rule = {
                output   = mon.out,
                mode     = mon.mode,
                position = "auto",
                scale    = mon.scale,
            }
            if main then
                if mon.out == main then
                    rule.position = "0x0"
                elseif mirror then
                    rule.mirror = main
                else
                    rule.position = "auto-right"
                end
            end
            hl.monitor(rule)
        end
    end
end
