#include "Shortcuts.hpp"
#include "MetaKeys.hpp"

#include <hyprland/src/devices/IKeyboard.hpp>
#include <hyprland/src/keybinds/Manager.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <algorithm>
#include <vector>

namespace {
    std::vector<WP<Keybinds::CBind>> g_paused;

    bool begins(const Keybinds::PBind& b, std::string_view with) { return b->metadata().description.value_or("").starts_with(with); }

    // Everything that a key can write, at any level, on any keyboard and in any of its layouts: "SUPER + 1" and the place of the 1 are the same key, also
    // where it needs Shift.
    std::vector<Keybinds::SResolvedKey> presses(const Keybinds::CKey& key) {
        std::vector<Keybinds::SResolvedKey> all{{.sym = key.keysym().value_or(0), .code = key.keycode().value_or(0)}};
        for (const auto& keyboard : g_pInputManager->m_keyboards) {
            const auto keymap = keyboard->m_xkbState ? xkb_state_get_keymap(keyboard->m_xkbState) : nullptr;
            if (!keymap)
                continue;
            const auto each = [&](xkb_keycode_t code, bool every) {
                for (xkb_layout_index_t layout = 0; layout < xkb_keymap_num_layouts_for_key(keymap, code); layout++)
                    for (xkb_level_index_t level = 0; level < xkb_keymap_num_levels_for_key(keymap, code, layout); level++) {
                        const xkb_keysym_t* symbols = nullptr;
                        const int           count   = xkb_keymap_key_get_syms_by_level(keymap, code, layout, level, &symbols);
                        for (int i = 0; i < count; i++)
                            if (every || xkb_keysym_to_lower(symbols[i]) == xkb_keysym_to_lower(key.keysym().value_or(0)))
                                all.push_back({.sym = symbols[i], .code = code});
                    }
            };
            if (const auto code = key.keycode())
                each(*code, true);
            else
                for (auto code = xkb_keymap_min_keycode(keymap); code <= xkb_keymap_max_keycode(keymap); code++)
                    each(code, false);
        }
        return all;
    }

    void give() {
        for (const auto& ref : g_paused)
            if (const auto b = ref.lock())
                b->setEnabled(true);
        g_paused.clear();
    }

    void take() {
        give();
        const auto pause = [](const Keybinds::PBind& b) {
            if (b->enabled()) {
                b->setEnabled(false);
                g_paused.push_back(b);
            }
        };
        const auto binds = Keybinds::mgr()->registry().binds();
        const bool ours  = std::ranges::any_of(binds, [](const auto& b) { return begins(b, "LiquidNix: "); });
        const auto theirs = [](const Keybinds::PBind& b) { // Meta with a letter, and Option with an arrow, belong to the apps
            const auto modifiers = b->modifierMask() & ~Input::HL_MODIFIER_SHIFT;
            const bool option    = modifiers == Input::HL_MODIFIER_ALT;
            return b->metadata().submap.empty() && !b->hasFlag(Keybinds::BIND_FLAG_MOUSE) && (option || modifiers == Input::HL_MODIFIER_META) && std::ranges::any_of(b->keys(), [&](const auto& key) {
                if (key.isMod())
                    return false;
                return std::ranges::any_of(presses(key), [&](const auto& k) { return option ? k.sym == XKB_KEY_Left || k.sym == XKB_KEY_Right : MetaKeys::isApps(k.sym); });
            });
        };
        for (const auto& b : binds)
            if ((ours && begins(b, "LiquidNix look: ")) /* the few that we set before there was a list */ || (MetaKeys::on() && !begins(b, "LiquidNix: ") && theirs(b)))
                pause(b);
        for (const auto& mine : binds) {
            if (!begins(mine, "LiquidNix: "))
                continue;
            for (const auto& key : mine->keys()) {
                if (key.isMod())
                    continue;
                const auto all = presses(key);
                for (const auto& other : binds)
                    if (!begins(other, "LiquidNix: ") && other->modifierMask() == mine->modifierMask() && other->metadata().submap.empty() &&
                        std::ranges::any_of(all, [&](const auto& k) { return other->containsKey(k); }))
                        pause(other);
            }
        }
    }
}

std::string Shortcuts::command(const std::string& what) {
    if (what == "take" || what == "apps") {
        MetaKeys::turn(what == "apps");
        take();
    } else if (what == "give") {
        MetaKeys::turn(false);
        give();
    } else if (what == "close")
        MetaKeys::close();
    else if (!what.empty())
        return "usage: hyprctl liquidnix shortcuts [take|apps|give|close]";
    return "ok";
}

void Shortcuts::release() { give(); }
