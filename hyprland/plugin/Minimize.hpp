#pragma once
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>

// Minimised windows wait in a hidden special workspace. The yellow button, an app's own button and the Dock all end up here:
//   hyprctl liquidnix minimize|restore address:0x...      restore-all: every one
namespace Minimize {
    inline constexpr char WORKSPACE[] = "special:liquidnix-minimized";

    void init(HANDLE handle);
    void release(HANDLE handle); // brings all of them back: without the plugin nobody could
    bool is(const PHLWINDOW& window);
    void minimize(const PHLWINDOW& window);
    void restore(const PHLWINDOW& window, bool focus = true);
}
