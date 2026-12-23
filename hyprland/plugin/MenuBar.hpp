#pragma once
#include "Glass.hpp"
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/render/Context.hpp>
#include <string>

// What the window server puts behind the menu bar of macOS 26: the "Underbelly" that keeps the text readable, the pill behind an open title, and the choice
// between light and dark text. The bar is our shell's (../shell/src/menubar.rs), or a Waybar whose background is marked (BarPills.hpp).
namespace MenuBar {
    inline constexpr const char* OWN = "liquidnix-bar";
    // The layer at the top of this monitor, ours before a Waybar. Not looked at: whether it can be seen now.
    PHLLS       layer(const PHLMONITOR& monitor);
    // Its height. The surface of ours may be higher, so that it ends on a whole pixel, but it only takes this much room.
    double      height(const PHLLS& layer);
    void        backdrop(Render::CRenderContext& ctx, const PHLMONITOR& monitor);                                 // right after the wallpaper
    void        pill(Render::CRenderContext& ctx, const PHLMONITOR& monitor, const MacGlass::Panel& panel);                       // in points
    std::string inks(); // for the shell: a line per monitor, its name and "light" or "dark"
    // For the shell: left edge, width and the bar's top and height for the item at x on a monitor. Everything counts from the monitor's corner.
    std::string item(const std::string& monitor, int x, int gap);
    std::string items(const std::string& monitor, int gap); // left edge and width of each, from the left
    void        release();
}
