#pragma once
#include "Glass.hpp"
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/render/Context.hpp>
#include <functional>

// Mission Control: every window of the space side by side, laid out and moved as the Dock does it. Numbers.
//   hyprctl liquidnix mission-control [on|off]      without a word: the other one
namespace MissionControl {
    void init(HANDLE handle);
    void release();

    bool        open();
    std::string command(const std::string& word);
    void        dock(const PHLMONITOR& monitor, float below, float left, float right); // the Dock's bar on that monitor, seen while drawing
    void        ring(Render::CRenderContext& ctx, const PHLMONITOR& monitor, const PHLWINDOW& window); // before a window: the ring below the chosen one
    void        title(Render::CRenderContext& ctx, const PHLMONITOR& monitor, const std::function<void(const MacGlass::Panel&)>& glass); // on the windows
    void        frame(const PHLMONITOR& monitor);              // before a frame
    void        next(const PHLMONITOR& monitor);               // after it
}
