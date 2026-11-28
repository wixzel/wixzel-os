-- Wixzel OS: window frames and motion in the stored light/dark choice
-- (docs/milestones/m4-toolkit.md, "Light and dark"). The choice is one
-- word in ~/.config/wixzel/theme, written by `wx-shell theme`; anything
-- but "dark" is light. `wx-shell theme` runs `hyprctl reload`, which runs
-- this again.
do
    local dir = os.getenv("XDG_CONFIG_HOME")
    if not dir or dir == "" then
        dir = (os.getenv("HOME") or "") .. "/.config"
    end
    local f = io.open(dir .. "/wixzel/theme", "r")
    local word = f and f:read("a") or ""
    if f then f:close() end
    local theme = (word:match("^%s*(.-)%s*$") == "dark") and "dark" or "light"
    dofile("/usr/share/wixzel/theme/hyprland-theme-" .. theme .. ".lua")
end
