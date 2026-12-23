#include "MetaKeys.hpp"

#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/desktop/view/WLSurface.hpp>
#include <hyprland/src/devices/IKeyboard.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/protocols/ShortcutsInhibit.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <algorithm>
#include <linux/input-event-codes.h>
#include <map>
#include <optional>
#include <set>

namespace {
    constexpr uint32_t SHIFT = 1, CONTROL = 4, OPTION = 8, META = 64;

    using SendKey  = void (*)(CSeatManager*, uint32_t, uint32_t, wl_keyboard_key_state);
    using SendMods = void (*)(CSeatManager*, uint32_t, uint32_t, uint32_t, uint32_t);
    using SendButton = void (*)(CSeatManager*, uint32_t, uint32_t, wl_pointer_button_state);
    CFunctionHook *g_key = nullptr, *g_mods = nullptr, *g_button = nullptr;
    bool           g_on = false, g_hooked = false;

    struct Mods {
        uint32_t down = 0, latched = 0, locked = 0, group = 0;
        bool     operator==(const Mods&) const = default;
    };
    Mods g_real, g_sent; // what the keyboard says, and what the app was told

    // Instead of these modifiers and this key, the app gets those.
    struct Change {
        uint32_t from = 0, to = 0, key = 0;
    };
    // XWayland works its modifiers out from the keys that go down and up, not from what it is told. So it gets those keys, too.
    std::set<uint32_t>    g_down;    // Meta and Option keys that are really down
    std::vector<uint32_t> g_instead; // keys that an X11 app believes to be down
    bool                  g_x11 = false;

    std::map<uint32_t, uint32_t> g_held;   // a changed key that is down, and what the app got for it
    Change                       g_change; // of the last one
    std::set<uint32_t>           g_done;   // keys that are down, but the app got something else that is over already

    void sendKey(uint32_t time, uint32_t key, wl_keyboard_key_state state) { ((SendKey)g_key->m_original)(g_pSeatManager.get(), time, key, state); }
    void sendMods(const Mods& m) {
        g_sent = m;
        ((SendMods)g_mods->m_original)(g_pSeatManager.get(), m.down, m.latched, m.locked, m.group);
    }
    // While a changed key is down: as soon as Meta is up, the Control in its place is, too.
    Mods changed(Mods m) {
        if (m.down & g_change.from)
            m.down = (m.down & ~g_change.from) | g_change.to;
        return m;
    }

    std::string lower(std::string s) {
        std::ranges::transform(s, s.begin(), [](unsigned char c) { return std::tolower(c); });
        return s;
    }
    bool has(const std::string& name, std::initializer_list<const char*> parts) {
        return std::ranges::any_of(parts, [&](const char* p) { return name.contains(p); });
    }
    // One of the words of an app's id: "zen" is not in "zenity"
    bool word(const std::string& name, std::initializer_list<std::string_view> words) {
        for (size_t at = 0; at <= name.size();) {
            const auto end = std::min(name.find_first_of(".-_ ", at), name.size());
            if (std::ranges::find(words, std::string_view(name).substr(at, end - at)) != words.end())
                return true;
            at = end + 1;
        }
        return false;
    }
    std::string className(const PHLWINDOW& w) { return w ? lower(w->metadata().appID()) : ""; }
    bool        isTerminal(const std::string& c) {
        return has(c, {"kitty", "alacritty", "ghostty", "wezterm", "konsole", "terminal", "terminator", "tilix", "xterm", "ptyxis", "kgx", "org.gnome.console", "warp"}) || c == "foot" || c == "footclient";
    }
    // Other computers and games get the keys as they are. Those that ask for all keys, as most do while they have the pointer, do so in any case.
    bool isOther(const std::string& c) {
        return has(c, {"qemu", "virt-manager", "virt-viewer", "remote-viewer", "virtualbox", "vmware", "looking-glass", "remmina", "freerdp", "rustdesk", "moonlight", "parsec", "anydesk", "vncviewer",
                       "gnome.connections", "gnome.boxes", "krdc", "wsm", "steam_app", "gamescope", "minecraft", "godot_game", ".exe", "liquidnix"});
    }
    bool hasTabs(const std::string& c) {
        return has(c, {"firefox", "librewolf", "waterfox", "chrom", "brave", "vivaldi", "microsoft-edge", "epiphany", "falkon", "qutebrowser", "codium", "sublime", "jetbrains", "kate",
                       "gedit", "texteditor", "dolphin", "nautilus", "nemo", "thunar", "pcmanfm", "okular", "evince"}) ||
            word(c, {"zen", "opera", "code", "cursor", "zed"}) ||
            (isTerminal(c) && c != "alacritty" && c != "foot" && c != "footclient" && c != "xterm");
    }

    bool isFiles(const std::string& c) { return has(c, {"dolphin", "nautilus", "nemo", "thunar", "pcmanfm", "caja", "krusader"}); }
    // Where Shift+Home and Backspace can only take text away. In a list of files or mails they would take everything above
    bool isEditor(const std::string& c) {
        return has(c, {"kate", "kwrite", "gedit", "texteditor", "text-editor", "mousepad", "pluma", "featherpad", "geany", "codium", "sublime", "jetbrains"}) || word(c, {"code", "cursor", "zed", "xed"});
    }

    // The window that gets the keys, unless it is a panel or the lock screen that does.
    PHLWINDOW target() {
        const auto focus  = g_pSeatManager->m_state.keyboardFocus.lock();
        const auto window = Desktop::focusState()->window();
        const auto own    = window && window->wlSurface() ? window->wlSurface()->resource() : nullptr;
        return focus && own && focus->client() == own->client() ? window : nullptr;
    }

    xkb_keysym_t plain(uint32_t key) {
        const auto keyboard = g_pSeatManager->m_keyboard.lock();
        if (!keyboard || !keyboard->m_xkbState)
            return 0;
        const xkb_keysym_t* symbols = nullptr;
        const int count = xkb_keymap_key_get_syms_by_level(xkb_state_get_keymap(keyboard->m_xkbState), key + 8, xkb_state_key_get_layout(keyboard->m_xkbState, key + 8), 0, &symbols);
        return count > 0 ? symbols[0] : 0;
    }

    std::optional<Change> change(uint32_t key) {
        const uint32_t with = g_real.down & (SHIFT | CONTROL | OPTION | META), but = with & ~SHIFT;
        if (but != META && but != OPTION)
            return {};
        const auto window = target();
        if (!window || PROTO::shortcutsInhibit->isInhibited())
            return {};
        const auto name = className(window);
        if (isOther(name))
            return {};
        const bool terminal = isTerminal(name);
        if (but == OPTION) { // by word
            if (key == KEY_LEFT || key == KEY_RIGHT || (!terminal && (key == KEY_BACKSPACE || key == KEY_DELETE)))
                return Change{OPTION, CONTROL, key};
            return {};
        }
        if (isFiles(name) && !(with & SHIFT)) // the Finder's: to the Trash, the folder above, open. Never with Shift: Shift+Delete is for ever
            switch (key) {
                case KEY_BACKSPACE: return Change{META, 0, KEY_DELETE};
                case KEY_UP: return Change{META, OPTION, KEY_UP};
                case KEY_DOWN: return Change{META, 0, KEY_ENTER};
                default: break;
            }
        // Control alone would end or stop the shell
        const uint32_t control = terminal ? CONTROL | SHIFT : CONTROL;
        switch (key) {
            case KEY_LEFT: return Change{META, 0, KEY_HOME};
            case KEY_RIGHT: return Change{META, 0, KEY_END};
            case KEY_UP: return Change{META, control, KEY_HOME};
            case KEY_DOWN: return Change{META, control, KEY_END};
            default: break;
        }
        const auto symbol = xkb_keysym_to_lower(plain(key));
        // What terminals have on Control+Shift: copy, paste, tab, window, close, find, size of the text. Other letters would do something else, or write signs
        if (terminal && (symbol > 0x7f || !std::string_view("cvtnwf+-=0").contains((char)symbol) || (symbol == 'f' && name.contains("kitty")))) // kitty moves the window with it
            return {};
        if (symbol != XKB_KEY_BackSpace && MetaKeys::isApps(symbol))
            return Change{META, control, key};
        return {};
    }

    bool isModifier(uint32_t key) { return key == KEY_LEFTMETA || key == KEY_RIGHTMETA || key == KEY_LEFTALT; }
    void lift(uint32_t time) {
        for (const auto key : g_down)
            sendKey(time, key, WL_KEYBOARD_KEY_STATE_RELEASED);
        for (const auto& [bit, key] : {std::pair{CONTROL, KEY_LEFTCTRL}, std::pair{SHIFT, KEY_LEFTSHIFT}, std::pair{OPTION, KEY_LEFTALT}})
            if ((g_change.to & bit) && !(g_real.down & bit)) {
                sendKey(time, key, WL_KEYBOARD_KEY_STATE_PRESSED);
                g_instead.push_back(key);
            }
    }
    void putBack(uint32_t time) {
        for (const auto key : g_instead)
            sendKey(time, key, WL_KEYBOARD_KEY_STATE_RELEASED);
        g_instead.clear();
        for (const auto key : g_down)
            sendKey(time, key, WL_KEYBOARD_KEY_STATE_PRESSED);
        g_x11 = false;
    }

    // One key with these modifiers in place of the ones that are down, at once
    void strike(uint32_t time, bool x11, uint32_t with, uint32_t key) {
        g_change = {CONTROL | SHIFT | OPTION | META, with, 0};
        if (x11)
            lift(time);
        Mods m = g_real;
        m.down = (m.down & ~g_change.from) | with;
        sendMods(m);
        sendKey(time, key, WL_KEYBOARD_KEY_STATE_PRESSED);
        sendKey(time, key, WL_KEYBOARD_KEY_STATE_RELEASED);
        if (x11)
            putBack(time);
        g_change = {};
    }
    // To the start of the line: no Linux toolkit has one key for it
    bool deletesLine(uint32_t time, uint32_t key) {
        if (!g_on || key != KEY_BACKSPACE || (g_real.down & (SHIFT | CONTROL | OPTION | META)) != META || !g_held.empty() || PROTO::shortcutsInhibit->isInhibited())
            return false;
        const auto window = target();
        if (!window || !isEditor(className(window)) || isOther(className(window)))
            return false;
        const bool x11 = window->backend().isX11();
        strike(time, x11, SHIFT, KEY_HOME);
        strike(time, x11, 0, KEY_BACKSPACE);
        sendMods(g_real);
        return true;
    }

    void release(uint32_t time);
    void onKey(CSeatManager* self, uint32_t time, uint32_t key, wl_keyboard_key_state state) {
        if (isModifier(key)) {
            if (state == WL_KEYBOARD_KEY_STATE_PRESSED)
                g_down.insert(key);
            else
                g_down.erase(key);
            if (g_x11)
                return; // the app has seen it go up
        }
        if (state == WL_KEYBOARD_KEY_STATE_PRESSED) {
            if (deletesLine(time, key)) {
                g_done.insert(key);
                return;
            }
            if (const auto c = g_on ? change(key) : std::nullopt) {
                if (g_x11)
                    putBack(time);
                g_change    = *c;
                g_held[key] = c->key;
                if (g_x11 = target()->backend().isX11(); g_x11)
                    lift(time);
                if (const auto m = changed(g_real); m != g_sent)
                    sendMods(m);
                return sendKey(time, c->key, state);
            }
            if (g_x11)
                putBack(time);
            if (g_sent != g_real)
                sendMods(g_real);
            return sendKey(time, key, state);
        }
        if (g_done.erase(key))
            return;
        const auto held = g_held.find(key);
        if (held == g_held.end())
            return sendKey(time, key, state);
        sendKey(time, held->second, state);
        g_held.erase(held);
        release(time);
    }
    void release(uint32_t time) {
        if (g_held.empty()) {
            if (g_x11)
                putBack(time);
            g_change = {};
            if (g_sent != g_real)
                sendMods(g_real);
        }
    }
    // Meta and a click is Control and a click: one more in a list, a link in a new tab. Bindings of Hyprland come before this
    void onButton(CSeatManager* self, uint32_t time, uint32_t button, wl_pointer_button_state state) {
        const auto send = [&] { ((SendButton)g_button->m_original)(self, time, button, state); };
        if (button != BTN_LEFT)
            return send();
        if (state == WL_POINTER_BUTTON_STATE_PRESSED) {
            const auto window = g_on && g_held.empty() && (g_real.down & (CONTROL | OPTION | META)) == META && !PROTO::shortcutsInhibit->isInhibited() ? target() : nullptr;
            const auto under  = g_pSeatManager->m_state.pointerFocus.lock();
            const auto name   = className(window);
            if (window && under && under->client() == window->wlSurface()->resource()->client() && !isOther(name)) {
                g_change         = {META, name.contains("kitty") ? CONTROL | SHIFT : CONTROL, 0};
                g_held[BTN_LEFT] = BTN_LEFT; // no key has this number
                if (g_x11 = window->backend().isX11(); g_x11)
                    lift(time);
                sendMods(changed(g_real));
            }
            return send();
        }
        send();
        if (g_held.erase(BTN_LEFT))
            release(time);
    }
    void onMods(CSeatManager* self, uint32_t down, uint32_t latched, uint32_t locked, uint32_t group) {
        g_real = {down, latched, locked, group};
        sendMods(g_held.empty() ? g_real : changed(g_real));
    }
}

bool MetaKeys::isApps(xkb_keysym_t symbol) {
    if (symbol == XKB_KEY_Return || symbol == XKB_KEY_KP_Enter || symbol == XKB_KEY_BackSpace || (symbol >= XKB_KEY_Left && symbol <= XKB_KEY_Down))
        return true;
    const uint32_t c = xkb_keysym_to_utf32(symbol);
    return c > ' ' && c != 0x7f;
}

void MetaKeys::turn(bool on) { g_on = on && g_hooked; }
bool MetaKeys::on() { return g_on; }

void MetaKeys::close() {
    const auto window   = target();
    const auto name     = className(window);
    const auto keyboard = g_pSeatManager->m_keyboard.lock();
    if (g_on && window && keyboard && keyboard->m_xkbState && hasTabs(name) && !isOther(name)) {
        const auto keymap = xkb_state_get_keymap(keyboard->m_xkbState);
        for (auto code = xkb_keymap_min_keycode(keymap); code <= xkb_keymap_max_keycode(keymap); code++)
            if (code > 8 && plain(code - 8) == XKB_KEY_w) {
                strike(0, window->backend().isX11(), isTerminal(name) ? CONTROL | SHIFT : CONTROL, code - 8);
                sendMods(g_real);
                return;
            }
    }
    if (const auto done = Config::Actions::closeWindow(); !done)
        Log::logger->log(Log::WARN, "[liquidnix] close: {}", done.error().message);
}

void MetaKeys::init(HANDLE handle) {
    const auto hook = [&](const char* name, const char* full, void* with) -> CFunctionHook* {
        for (const auto& f : HyprlandAPI::findFunctionsByName(handle, name))
            if (f.demangled.starts_with(full))
                return HyprlandAPI::createFunctionHook(handle, f.address, with);
        return nullptr;
    };
    g_key    = hook("sendKeyboardKey", "CSeatManager::sendKeyboardKey(", (void*)onKey);
    g_mods   = hook("sendKeyboardMods", "CSeatManager::sendKeyboardMods(", (void*)onMods);
    g_button = hook("sendPointerButton", "CSeatManager::sendPointerButton(", (void*)onButton);
    g_hooked = g_key && g_mods && g_button && g_mods->hook() && g_key->hook() && g_button->hook();
    if (!g_hooked) {
        release(handle);
        Log::logger->log(Log::WARN, "[liquidnix] can't see the keys on their way to the apps: Meta stays Meta there");
    }
}

void MetaKeys::release(HANDLE handle) {
    if (g_hooked && g_x11)
        putBack(0);
    if (g_hooked && g_sent != g_real)
        sendMods(g_real);
    g_held.clear();
    g_done.clear();
    for (auto* h : {g_key, g_mods, g_button})
        if (h)
            HyprlandAPI::removeFunctionHook(handle, h);
    g_key = g_mods = g_button = nullptr;
    g_on = g_hooked = false;
}
