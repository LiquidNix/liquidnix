#pragma once
#include <hyprland/src/plugins/PluginAPI.hpp>

// A right click on an icon in Waybar's tray is for the shell, which shows the app's menu as a menu of the Mac. The theme marks the icons (BarPills.hpp).
namespace TrayClicks {
    void init();
    void release();
    // The process that shows the menus. Without one, or when it has ended, Waybar gets the clicks and shows its own.
    void shell(int pid);
}
