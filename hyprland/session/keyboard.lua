-- The keyboard as the computer has it (localectl), for the login screen and our session: whoever could type their password has the same keys afterwards.
-- LIQUIDNIX_ETC: another /etc, for tests.
local etc = os.getenv("LIQUIDNIX_ETC") or "/etc"
local function read(path)
    local file = io.open(etc .. path)
    if not file then return "" end
    local all = file:read("a"); file:close()
    return all
end
local x11, console = read("/X11/xorg.conf.d/00-keyboard.conf"), read("/vconsole.conf")
local function key(option, name)
    local v = x11:match('Option%s+"' .. option .. '"%s+"([%w_,:%-%(%)]*)"') or console:match("\n" .. name .. '="?([%w_,:%-%(%)]*)') or console:match("^" .. name .. '="?([%w_,:%-%(%)]*)')
    return v or ""
end
local layout = key("XkbLayout", "XKBLAYOUT")
return { kb_layout = layout ~= "" and layout or "us", kb_variant = key("XkbVariant", "XKBVARIANT"), kb_model = key("XkbModel", "XKBMODEL"), kb_options = key("XkbOptions", "XKBOPTIONS") }
