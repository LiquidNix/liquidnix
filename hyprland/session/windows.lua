-- Which windows tile and which float. Apps tile; dialogs, small tools and our own windows float in the centre, as they open on a Mac.
-- "New windows float" in Settings (windows.float) makes everything float; the shell switches the rule on and off when that changes.
local function any(list) return "^(" .. table.concat(list, "|") .. ")$" end

local function setting(name) -- the shell's file holds one plain value per name
    local config = os.getenv("XDG_CONFIG_HOME") or os.getenv("HOME") .. "/.config"
    local file = io.open(config .. "/liquidnix/settings.json") or io.open(config .. "/macosui/settings.json") -- its first name, until the shell has copied it
    if not file then return end
    local text = file:read("a")
    file:close()
    return text:match('"' .. name:gsub("%.", "%%.") .. '"%s*:%s*([%w.]+)')
end

LIQUIDNIX_FLOAT = hl.window_rule({ name = "liquidnix-all-float", match = { class = ".*" }, float = true, enabled = setting("windows.float") == "true" })

hl.window_rule({ name = "liquidnix-tools", float = true, center = true, match = { class = any({
    "liquidnix-.*", "xdg-desktop-portal-.*", "hyprpolkitagent", "org\\.hyprland\\..*", "nm-connection-editor", "nm-openconnect-auth-dialog", "blueman-manager", "\\.?blueman-.*",
    "org\\.pulseaudio\\.pavucontrol", "pavucontrol", "gcr-prompter", "pinentry-.*", "org\\.gnome\\.(Calculator|font-viewer|FileRoller)", "org\\.kde\\.(kcalc|ark|polkit-kde-authentication-agent-1)",
    "system-config-printer", "qt[56]ct", "nwg-look", "kvantummanager",
}) } })
hl.window_rule({ name = "liquidnix-dialogs", float = true, center = true, match = { title = any({
    "Open( .*)?", "Save( .*)?", "Choose .*", "Select (a |an )?(File|Folder|Files).*", "File Upload.*", "Print.*", "Preferences", "Properties", "About .*", "Confirm .*", "Authentication Required.*",
}) } })
hl.window_rule({ name = "liquidnix-modal", float = true, center = true, match = { modal = true } })
-- A film in the corner stays over everything, on every Space
hl.window_rule({ name = "liquidnix-picture", float = true, pin = true, keep_aspect_ratio = true, match = { title = "^(Picture[- ]in[- ][Pp]icture)$" } })
hl.window_rule({ name = "liquidnix-no-maximise", suppress_event = "maximize", match = { class = ".*" } }) -- our green button does that
hl.window_rule({ name = "liquidnix-x11-drag", no_focus = true, match = { class = "^$", title = "^$", xwayland = true, float = true, fullscreen = false, pin = false } })
