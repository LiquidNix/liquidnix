#pragma once
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/render/Context.hpp>

// The menu bar over a full-screen window: it is away until the pointer rests at the top edge, slides down and takes the clicks.
namespace BarReveal {
    void init(HANDLE handle);
    void frame(const PHLMONITOR& monitor);                                 // at the start of a frame
    void next(const PHLMONITOR& monitor);                                  // at its end: asks for another one
    void draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor);     // above the windows, below the bar
    bool full(const PHLMONITOR& monitor);                                  // whether a full-screen window covers the bar of this monitor
    void release();
}
