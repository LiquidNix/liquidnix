-- The shortcuts of the Hyprland configuration somebody had before, for our own session. shortcuts.rs runs this in the running Hyprland and calls what it returns.
-- The configuration is run once with a stand-in for `hl`, in which binding a key only writes it down and nothing else does anything: no bar, no look, no programs.
local real, modifiers = hl, { CTRL = 1, CONTROL = 1, ALT = 2, MOD1 = 2, SHIFT = 3, SUPER = 4, WIN = 4, LOGO = 4, META = 4, MOD4 = 4 }
local names = { "CTRL", "ALT", "SHIFT", "SUPER" }

-- "super+Control + left" is "CTRL + SUPER + LEFT", in the order in which shortcuts.rs writes them
local function plain(keys)
    local down, key = {}, ""
    for part in tostring(keys):gmatch("[^+%s]+") do
        local m = modifiers[part:upper()]
        if m then down[m] = true else key = (key == "" and "" or key .. " + ") .. (part:find(":") and part:lower() or part:upper():find("^XF86") and part or part:upper()) end
    end
    local out = {}
    for i, name in ipairs(names) do if down[i] then out[#out + 1] = name end end
    if key ~= "" then out[#out + 1] = key end
    return table.concat(out, " + ")
end

local function read(file)
    local found, maps, says, loading = {}, {}, setmetatable({}, { __mode = "k" }), true
    -- What a rule, a timer or a plugin gives back: every word of it can be called and does nothing
    local nothing
    nothing = setmetatable({}, { __index = function(_, k) if type(k) == "string" then return nothing end end, __call = function() return nothing end })
    -- Dispatchers are the real ones. What each does is kept as words, for those without a description
    local function dsp(space, path)
        return setmetatable({}, { __index = function(_, k)
            local v = space[k]
            if type(v) ~= "function" then return v and dsp(v, path .. k .. ".") end
            return function(...)
                local does, first = v(...), ...
                if does ~= nil then says[does] = type(first) == "string" and k:find("^exec") and first or path .. k end
                return does
            end
        end })
    end
    local stand_in = {
        dsp = dsp(real.dsp, ""),
        bind = function(keys, call, options)
            if not loading then return real.bind(keys, call, options) end
            local one = { keys = keys, call = call, options = options or {} }
            found[#found + 1] = one
            local function gone() one.gone = true end
            return { remove = gone, unbind = gone, is_enabled = function() return not one.off end, set_enabled = function(_, on) one.off = not on end }
        end,
        unbind = function(keys)
            if not loading then return real.unbind(keys) end
            local bare = function(k) return tostring(k):gsub("%s", ""):upper() end
            for _, one in ipairs(found) do if keys == "all" or bare(one.keys) == bare(keys) then one.gone = true end end
        end,
        define_submap = function(...) if loading then maps[#maps + 1] = table.pack(...) else return real.define_submap(...) end end,
        -- Programs that the keys start may be in a folder that only this variable names
        env = function(name, value) if not loading or name == "PATH" then return real.env(name, value) end end,
    }
    hl = setmetatable({}, { __index = function(_, k)
        if stand_in[k] and (loading or k ~= "dsp") then return stand_in[k] end
        if not loading or k:find("^get_") or k == "version" or k == "is_key_down" then return real[k] end
        return nothing
    end })
    local execute, exit, dir = os.execute, os.exit, file:match("^(.*)/")
    os.execute, os.exit = function() return true, "exit", 0 end, function() error("os.exit") end
    package.path = dir .. "/?.lua;" .. dir .. "/?/init.lua;" .. package.path
    local ok, problem = xpcall(dofile, function(e) return tostring(e):gsub("%s+", " ") end, file)
    hl, os.execute, os.exit, loading = real, execute, exit, false
    local kept = {}
    for _, one in ipairs(found) do
        if not one.gone and not one.off then
            local text = one.options.description or one.options.desc or says[one.call] or ""
            kept[#kept + 1] = { id = plain(one.keys), keys = one.keys, call = one.call, options = one.options, text = tostring(text):gsub("%s+", " ") }
        end
    end
    -- Keys with a map of their own work as soon as one of the shortcuts opens it
    for _, m in ipairs(maps) do pcall(real.define_submap, table.unpack(m, 1, m.n)) end
    return { all = kept, problem = ok and "" or problem }
end

-- on: whether they are wanted. changed: "KEY=on" or "KEY=off", a line each. list: where Settings reads what there is
return function(on, file, changed, list)
    local base = LIQUIDNIX_BASE or {}
    for _, b in ipairs(LIQUIDNIX_PREVIOUS_KEYS or {}) do pcall(function() b:remove() end) end
    for _, b in pairs(base) do pcall(function() b:set_enabled(true) end) end
    LIQUIDNIX_PREVIOUS_KEYS = {}
    if not on then return end
    if not LIQUIDNIX_PREVIOUS then
        local bin, path = os.getenv("HOME") .. "/.local/bin", os.getenv("PATH") or "/usr/local/bin:/usr/bin"
        if not (":" .. path .. ":"):find(":" .. bin .. ":", 1, true) then hl.env("PATH", path .. ":" .. bin) end
        LIQUIDNIX_PREVIOUS = read(file)
    end
    local set = {}
    for key, value in changed:gmatch("([^\n]+)=(%a+)") do set[key] = value == "on" end
    local lines = { LIQUIDNIX_PREVIOUS.problem }
    for _, one in ipairs(LIQUIDNIX_PREVIOUS.all) do
        -- The keys for volume, brightness and music are ours unless somebody wants the old ones
        local wanted = set[one.id]
        if wanted == nil then wanted = not (base[one.id:upper()] and one.id:find("^XF86")) end
        if wanted then
            local options = {}
            for k, v in pairs(one.options) do options[k] = v end
            options.desc, options.description = nil, one.text
            local ok, b = pcall(hl.bind, one.keys, one.call, options)
            if ok then LIQUIDNIX_PREVIOUS_KEYS[#LIQUIDNIX_PREVIOUS_KEYS + 1] = b else one.text = one.text .. " (" .. tostring(b):gsub("%s+", " ") .. ")" end
            local ours = base[one.id:upper()]
            if ours then pcall(function() ours:set_enabled(false) end) end
        end
        lines[#lines + 1] = one.id .. "\t" .. (wanted and "on" or "off") .. "\t" .. one.text
    end
    local out = io.open(list .. ".new", "w")
    if out then
        out:write(table.concat(lines, "\n"), "\n")
        out:close()
        os.rename(list .. ".new", list)
    end
end
