-- The configuration of our own session. liquidnix.desktop starts Hyprland with it, so ~/.config/hypr is never read.
-- It is replaced by updates. Your own lines go to ~/.config/liquidnix/hyprland.lua, which is read last.
local here = debug.getinfo(1, "S").source:match("^@(.*/)")
local home = os.getenv("HOME")
local mine = (os.getenv("XDG_CONFIG_HOME") or home .. "/.config") .. "/liquidnix/"

-- A mistake in one file must not take the rest of the session with it.
local function read(path)
    local file = io.open(path)
    if not file then return end
    file:close()
    local ok, problem = pcall(dofile, path)
    if not ok then hl.notification.create({ text = "LiquidNix: " .. tostring(problem), timeout = 15000, icon = "error" }) end
end

for name, value in pairs({
    LIQUIDNIX_SESSION = "1",            -- not given to systemd, where it could outlive this session. The shell takes the defaults of a whole desktop (shell/src/settings.rs)
    XDG_CURRENT_DESKTOP = "LiquidNix:Hyprland", -- also when no login screen has said it, as with a login on a terminal
    QT_QPA_PLATFORM = "wayland;xcb",
    ELECTRON_OZONE_PLATFORM_HINT = "auto",
    XCURSOR_SIZE = "24",
    DCONF_PROFILE = here .. "dconf",     -- settings of GTK apps: our own on top of the person's (shell/src/look.rs)
    QT_QPA_PLATFORMTHEME = "gtk3",      -- Qt takes font and colours from there too
}) do hl.env(name, value) end

hl.config({
    general = { layout = "dwindle", gaps_in = 0, gaps_out = 0, -- as "Tiled windows have margins" is on a new Mac; turned on it is 4 and 8
        resize_on_border = true },
    dwindle = { preserve_split = true },
    input = { follow_mouse = 2, touchpad = { natural_scroll = true } }, -- typing goes to the window that was clicked, scrolling to the one below the mouse
    misc = { disable_hyprland_logo = true, disable_splash_rendering = true, disable_xdg_env_checks = true, force_default_wallpaper = 0, key_press_enables_dpms = true, mouse_move_enables_dpms = true },
    ecosystem = { no_update_news = true, no_donation_nag = true },
})
-- NVIDIA: after each picture Hyprland tells the driver that it no longer needs its buffers, and now and then a display then shows noise for a moment
local nvidia = io.open("/proc/driver/nvidia/version")
if nvidia then
    nvidia:close()
    if hl.get_config("debug.invalidate_buffers") ~= nil then hl.config({ debug = { invalidate_buffers = 0 } }) end -- an older Hyprland doesn't know it
end
hl.config({ input = dofile(here .. "keyboard.lua") }) -- Settings goes before it
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })
read(mine .. "monitors.lua") -- written by Settings

-- Hyprland lets a new monitor come from twice its size; the wallpaper is there from the login screen on and must not move
hl.animation({ leaf = "monitorAdded", enabled = false })

-- These two work even if nothing of ours starts. Everything else is in the shell's list of shortcuts, which people can change.
-- LIQUIDNIX_BASE: a shortcut of the person's previous configuration can take their place (shell/src/previous.lua).
LIQUIDNIX_BASE = {
    ["CTRL + ALT + SHIFT + RETURN"] = hl.bind("CTRL + ALT + SHIFT + RETURN", hl.dsp.exec_cmd("${TERMINAL:-kitty}"), { description = "Terminal" }),
    ["CTRL + ALT + DELETE"] = hl.bind("CTRL + ALT + DELETE", hl.dsp.exit(), { description = "End the session at once" }),
}
for key, message in pairs({ XF86AudioRaiseVolume = "volume up", XF86AudioLowerVolume = "volume down", XF86AudioMute = "volume mute",
    XF86MonBrightnessUp = "brightness up", XF86MonBrightnessDown = "brightness down" }) do
    LIQUIDNIX_BASE[key:upper()] = hl.bind(key, hl.dsp.exec_cmd("liquidnix-shell msg " .. message), { locked = true, repeating = message ~= "volume mute" })
end
hl.bind("XF86PowerOff", hl.dsp.exec_cmd("liquidnix-shell msg do power")) -- the shell keeps logind from shutting down at once
for key, command in pairs({ XF86AudioPlay = "play-pause", XF86AudioPause = "play-pause", XF86AudioNext = "next", XF86AudioPrev = "previous" }) do
    LIQUIDNIX_BASE[key:upper()] = hl.bind(key, hl.dsp.exec_cmd("playerctl " .. command), { locked = true })
end

read(here .. "windows.lua")
LIQUIDNIX_LOOK_ONLY = true -- the look only: the programs are systemd's here
read(here .. "../liquidnix.lua")

hl.on("hyprland.start", function()
    -- Hyprland gives systemd its variables by itself, but doesn't wait for that. Our services need them.
    -- "daemon-reload" makes the services of the Login Items again, for one that was added since this user first logged in.
    -- If the last Hyprland crashed, its session is still up and has the old variables, so it is ended first.
    hl.exec_cmd("systemctl --user import-environment WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP XDG_SESSION_TYPE PATH DCONF_PROFILE QT_QPA_PLATFORMTHEME; systemctl --user stop liquidnix-session.target 'liquidnix-*.service'; systemctl --user reset-failed 'liquidnix-*'; systemctl --user daemon-reload; systemctl --user start liquidnix-session.target; liquidnix-shell reopen")
end)

read(mine .. "hyprland.lua")
