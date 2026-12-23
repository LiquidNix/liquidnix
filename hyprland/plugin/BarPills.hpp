#pragma once
#include <hyprland/src/helpers/math/Math.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <optional>
#include <vector>

// Glass for GTK bars. A theme marks it with areas of the colour #000 at alpha 1/255, which nobody can see:
//     background-color: rgba(0, 0, 0, 0.004); border-radius: ...
// With rgba(255, 0, 0, 0.004) the area is a menu bar instead (MenuBar.hpp).
namespace BarPills {
    struct Pill {
        int   x, y, w, h;
        float radius;
        bool  bar = false;
    };
    const std::vector<Pill>& find(const SP<CWLSurfaceResource>& surface);
    // Left edge and width of all that is drawn, from the left. Parts up to `gap` apart belong together.
    std::vector<std::pair<int, int>> items(const SP<CWLSurfaceResource>& surface, int gap);
    // The one at x, or beside it.
    std::optional<std::pair<int, int>> item(const SP<CWLSurfaceResource>& surface, int x, int gap);
    // Left edge and width of the tray's icons, which a theme marks with rgba(0, 255, 0, 0.004), without gaps in a mark and with one between two.
    const std::vector<std::pair<int, int>>& tray(const SP<CWLSurfaceResource>& surface);
    // The active workspace's button, which a theme marks with rgba(0, 0, 255, 0.004). Without one it is empty.
    CBox                     active(const SP<CWLSurfaceResource>& surface);
    void                     clear();
    // The search itself: RGBA rows from the top.
    std::vector<Pill> search(const std::vector<unsigned char>& pixels, int width, int height);
}
