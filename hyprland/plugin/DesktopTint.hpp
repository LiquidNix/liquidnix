#pragma once
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <array>

// The colour that dark windows take from the wallpaper ("desktop tint", CAChameleonLayer), as macOS's window server computes it.
namespace DesktopTint {
    // The average of the wallpaper below `box` (global, in points), from 0 to 1. Needs a current GL context.
    std::array<float, 3> below(const CBox& box);
    // The strip `bar` of the wallpaper (in the monitor), with its colours stretched as CAFilter's colorSaturate does, then blurred: at x.
    std::array<float, 3> blurred(const PHLMONITOR& monitor, const CBox& bar, float x, float saturation, float sigma);
    // Below this relative luminance the window server gives the menu bar light text.
    bool dark(const std::array<float, 3>& colour);
    // `changed` is called when the wallpaper has a new picture.
    void init(std::function<void()> changed);
    void release();
}
