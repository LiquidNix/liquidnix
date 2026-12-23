#pragma once
// The macOS window shadow, with SkyLight's numbers.
#include <hyprland/src/render/decorations/IHyprWindowDecoration.hpp>

namespace MacShadow {
    struct Style {              // of SkyLight
        float density, sigma, offset; // points
        float rim, line;              // alpha of the 1 pt black line around the window and the 1 px white line inside its edge
        bool  soft;                   // the black line fades outwards
    };
    Style style(bool active, bool dark);
    Style menuStyle(bool dark);

    // Drops the shader. Needs a current GL context.
    void release();
    // The decoration that belongs to a window, or a new one.
    void attach(HANDLE handle, PHLWINDOW window);
    void detachAll(HANDLE handle);
    void damage(PHLWINDOW window);
    // While a picture of a window alone is made.
    void leaveOut(bool on);
    // The colour over a window that is being chosen for a picture; none: nullptr.
    void tint(const PHLWINDOW& window);
    // The shadow alone, premultiplied RGBA from the top, of a window at `box` px. Needs a current GL context.
    std::vector<uint8_t> picture(const PHLWINDOW& window, const CBox& box, const Vector2D& size, float scale);
    void setDark(bool dark);
    void setFrame(bool frame); // windows have the corners of TitleBar.cpp
}
