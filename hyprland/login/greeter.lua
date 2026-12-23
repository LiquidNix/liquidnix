-- Hyprland for the login screen, and nothing else. It runs as greetd's user before anyone is logged in: there are no keys that start programs, and no
-- file that a person can change is ever run here. What a person has published (../shell/src/publish.rs) is read as plain words and checked.
local function read(path, most)
    local f = io.open(path, "r")
    if not f then return "" end
    local text = f:read(most or 65536) or ""
    f:close()
    return text
end

hl.config({
    misc = { disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0, disable_watchdog_warning = true, background_color = 0xff000000,
             key_press_enables_dpms = true, mouse_move_enables_dpms = true },
    animations = { enabled = false },
    decoration = { blur = { enabled = false }, shadow = { enabled = false } },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    xwayland = { enabled = false },
    cursor = { inactive_timeout = 0 },
})

-- The keyboard as the computer has it. Before the login nobody's own settings count.
local input = dofile(debug.getinfo(1, "S").source:match("^@(.*/)") .. "../session/keyboard.lua")
input.touchpad = { tap_to_click = true, natural_scroll = true }
hl.config({ input = input })

-- The screens as the last person had them, so that nothing changes its size at the login: NAME WIDTHxHEIGHT@RATE XxY SCALE TURN
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })
local who = read("/var/lib/liquidnix/greeter/last.json"):match('"who":"([%w_][%w_.%-]*)"')
if who then
    for line in read("/var/lib/liquidnix/login/" .. who .. "/screens", 4096):gmatch("[^\n]+") do
        local name, mode, position, scale, turn = line:match("^([%w%-]+) (%d+x%d+@[%d.]+) (%-?%d+x%-?%d+) ([%d.]+) ([0-7])$")
        scale = tonumber(scale)
        if name and scale and scale >= 0.5 and scale <= 4 then
            hl.monitor({ output = name, mode = mode, position = position, scale = scale, transform = tonumber(turn) })
        end
    end
end

hl.on("hyprland.start", function()
    -- If it dies it is started once more; then all of this ends, and liquidnix-greeter decides what comes next
    hl.exec_cmd("export LIQUIDNIX_LOGIN_ALONE=1; liquidnix-login || liquidnix-login; hyprctl dispatch 'hl.dsp.exit()'")
end)
