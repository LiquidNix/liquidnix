#pragma once
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/render/Context.hpp>

// How windows open, close, go into the Dock and come back on macOS. Numbers.
namespace Animations {
    void init(HANDLE handle);
    void release(HANDLE handle);

    // Before the window is hidden, and after it is back on a workspace. `id` is the number of its tile in the Dock.
    void minimize(const PHLWINDOW& window, int id);
    void restore(const PHLWINDOW& window, int id);
    // Writes the window as it looks, with its title bar and with or without its shadow: "WIDTH HEIGHT\n" and premultiplied RGBA from the top. Says what went wrong.
    std::string picture(const PHLWINDOW& window, const std::string& file, bool shadow);
    void forget(int id); // the window is gone
    Vector2D size(int id); // of the window that was minimised
    // Where the Dock is on its monitor.
    enum class Side { Bottom, Left, Right };
    // A square on the screen, in monitor-local points, which the Dock keeps for that window.
    void tile(const PHLMONITOR& monitor, int id, const CBox& box, Side side);

    void draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor);      // below the Dock's glass
    void drawTiles(Render::CRenderContext& ctx, const PHLMONITOR& monitor); // on it
    void next(const PHLMONITOR& monitor);                                   // after a frame: asks for the next one
}
