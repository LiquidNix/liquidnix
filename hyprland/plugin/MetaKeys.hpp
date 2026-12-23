#pragma once
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <xkbcommon/xkbcommon.h>

// Meta in apps does what Control does in Linux apps: Meta+C copies. Every key that Hyprland itself doesn't use passes here
// on its way to the app.
namespace MetaKeys {
    void init(HANDLE handle);
    void release(HANDLE handle);
    void turn(bool on);
    bool on();
    // Keys whose Meta shortcuts are the app's, by what they write without Shift: signs, Return and arrows.
    bool isApps(xkb_keysym_t symbol);
    // Closes the tab in front where the app has tabs, else the window.
    void close();
}
