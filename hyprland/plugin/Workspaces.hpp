#pragma once
#include <hyprland/src/helpers/math/Math.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <optional>
#include <string>

// The highlight behind the active workspace in Waybar or our own bar. Waybar's theme marks the button, and our bar says where it is; this moves the highlight there like Control Center moves the knob of
// a slider whose value something else has changed: spring(0.5, 0.85) (0x1004c2fb5), and while it is on its way it is glass instead of its colour and 1.25 times
// as large, both with spring(0.25, 0.75) (MacLinearSlider 0x7ffc0a59c980, MacSwitchSliderKnob 0x7ffc0a5cc7f0). macOS has no such highlight: the use is ours.
namespace Workspaces {
    struct Highlight {
        CBox  box; // on the surface
        float glass = 0; // 0: only the colour, 1: only glass
    };
    // Where the button is in our own bar on this display. Without a width there is none.
    std::string              mark(const std::string& monitor, const CBox& box);
    std::optional<Highlight> at(const SP<CWLSurfaceResource>& bar, const PHLMONITOR& monitor, bool own);
    void                     clear();
}
