#pragma once
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>

// The frame of a macOS window: the title bar with its three buttons, and one rounded outline around title bar and content.
namespace TitleBar {
    void attach(HANDLE handle, PHLWINDOW window);
    void detachAll(HANDLE handle);
    void damage(PHLWINDOW window);
    void setDark(bool dark);
    void init(HANDLE handle);    // window rule and mouse listeners
    void release(HANDLE handle); // with a current GL context
    // Its title bar in points, 0 if the window has none now.
    float height(const PHLWINDOW& window);
    // Of its corners in points: 26 for a window with a toolbar. Such a window draws the toolbar and the buttons itself, as LiquidNix
    // Settings does, or has the window rule "liquidnix:toolbar".
    float radius(const PHLWINDOW& window);
}
