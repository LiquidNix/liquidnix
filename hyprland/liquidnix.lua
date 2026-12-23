-- macOS windows, Dock, menus and panels for Hyprland. Add this line at the end of your own hyprland.lua:
--     dofile(os.getenv("HOME") .. "/macos-ui/hyprland/liquidnix.lua")
-- or try it without changing any file: hyprland/try.sh on, and later hyprland/try.sh off.
local here = debug.getinfo(1, "S").source:match("^@(.*/)")
local shell = here .. "shell/target/release/liquidnix-shell "

-- Your choices
local dark = true
local dock = { "liquidnix-apps", "firefox", "kitty", "org.kde.dolphin" } -- "liquidnix-apps" is the view of all apps, the others are names of .desktop files; "Keep in Dock" in the right-click menu adds more
local dock_options = "--size 64 --magnified 96"         -- see liquidnix-shell --help

local titlebars = true                                  -- the three window buttons; false keeps bare tiles with macOS corners
-- Programs that draw their own title bar can go without ours, for example:
--     hl.window_rule({ name = "own bar", match = { class = "firefox" }, ["liquidnix:no_titlebar"] = true })

-- The Mac's own shortcuts; remove a line to keep the key for something else. Also possible: "msg apps" (all apps; the Mac has it in the Dock), "msg switcher" (Meta + Tab),
-- "msg notifications", "msg control-center", and "msg volume up|down|mute" for the volume keys, which shows the Mac's display.
local keys = {
    ["SUPER + SPACE"] = shell .. "msg spotlight",
    ["CTRL + UP"] = "hyprctl liquidnix mission-control",
}

-- The macOS window. With title bars the plugin cuts the exact corner itself. Without: 15 and 2.95 give the closest curve (README, "Window corners").
hl.config({
    general = { border_size = 0 },
    decoration = { rounding = titlebars and 0 or 15, rounding_power = 2.95, shadow = { enabled = false } },
})
-- Opening, closing, minimising and zooming are drawn by the plugin with the formulas of macOS. What Hyprland
-- moves itself uses macOS's own spring: windows that make room. The slide from one Space to the next, 64 apart, is a loop in the Dock's code
-- that the plugin runs; the spring "macos-space" is that loop at 72 Hz, for when the plugin is off.
hl.curve("macos-tile",   { type = "spring", mass = 1, stiffness = 767.49, damping = 55.407 })
hl.curve("macos-space",  { type = "spring", mass = 1, stiffness = 172.26, damping = 26.2 })
hl.config({ general = { gaps_workspaces = 64 } })
for _, leaf in ipairs({ "windowsIn", "windowsOut", "fadeIn", "fadeOut", "fadeSwitch", "border" }) do
    hl.animation({ leaf = leaf, enabled = false })
end
hl.animation({ leaf = "windowsMove", enabled = true, speed = 5, spring = "macos-tile" })
hl.animation({ leaf = "workspaces", enabled = true, speed = 7, spring = "macos-space", style = "slide" })
-- These surfaces move by themselves, as measured on macOS. Hyprland must not add its own animation or blur.
hl.layer_rule({ name = "liquidnix", match = { namespace = "^liquidnix-.*" }, no_anim = true, blur = false })

-- Dolphin as the Finder (finder/install.sh): its style draws the toolbar with the window buttons, so its windows get none from us, only the corners of the Mac
local finder = (os.getenv("XDG_DATA_HOME") or os.getenv("HOME") .. "/.local/share") .. "/macosui/qt"
local style = io.open(finder .. "/styles/libmacosui-finder.so")
if style then
    style:close()
    hl.env("QT_PLUGIN_PATH", finder)
    hl.window_rule({ name = "liquidnix-finder", match = { class = "^org\\.kde\\.dolphin$", title = ".* — Dolphin$" }, ["liquidnix:toolbar"] = true })
end

if LIQUIDNIX_LOOK_ONLY then keys = {} end -- there the shell binds its whole list of shortcuts
for key, command in pairs(keys) do
    pcall(hl.unbind, key) -- once is enough when this file is read again
    hl.bind(key, hl.dsp.exec_cmd(command), { description = "LiquidNix look: " .. key }) -- paused while the shortcuts of LiquidNix Settings are on
end

if not LIQUIDNIX_TRY then -- try.sh loads the plugin and starts the programs itself
    local built = here .. "plugin/build/liquidnix.so"
    local file = io.open(built)
    local off = io.open((os.getenv("XDG_CONFIG_HOME") or os.getenv("HOME") .. "/.config") .. "/liquidnix/no-glass") -- for a graphics driver that can't take it
    if off then
        off:close()
        if file then file:close() end
    elseif file then
        file:close()
        hl.plugin.load(built)
    else
        -- It only fits the Hyprland it was made for. After an update of Hyprland the session starts without it, and `liquidnix plugin` makes a new one.
        local function read(command) local p = io.popen(command .. " 2> /dev/null"); local text = p and p:read("a") or ""; if p then p:close() end; return text end
        local now = read("pacman -Q hyprland aquamarine hyprutils hyprlang hyprcursor hyprgraphics")
        local mine = (os.getenv("XDG_STATE_HOME") or os.getenv("HOME") .. "/.local/state") .. "/liquidnix/plugin"
        for _, dir in ipairs({ "/usr/lib/liquidnix", mine }) do
            local stamp = io.open(dir .. "/built-for")
            local fits = stamp and stamp:read("a") == now
            if stamp then stamp:close() end
            if fits then hl.plugin.load(dir .. "/liquidnix.so"); LIQUIDNIX_FITS = true; break end
        end
        if not LIQUIDNIX_FITS then hl.on("hyprland.start", function() hl.exec_cmd("liquidnix plugin --session") end) end
    end
    if not LIQUIDNIX_LOOK_ONLY then hl.on("hyprland.start", function() -- in our own session (session/) systemd starts them
        hl.exec_cmd(shell .. "dock " .. dock_options .. " " .. table.concat(dock, " "))
        hl.exec_cmd(shell .. "panels --apps-key 'SUPER + A'") -- all apps, instead of another launcher on this key
    end) end
end
for _, p in ipairs(hl.get_loaded_plugins()) do -- the plugin's options exist once it runs; Hyprland then reads the config again
    if p.name == "liquidnix" then
        hl.config({ plugin = { liquidnix = { dark = dark, shadow = true, titlebars = titlebars } } })
    end
end
