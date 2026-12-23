#pragma once
#include <algorithm>
#include <cmath>
#include <vector>

// The Dock's genie (macOS 26.7.4): first the picture bends towards the tile, then it slides in, both along the same cosine. The numbers are the Dock's.
namespace Genie {
    struct Rect {
        double x = 0, y = 0, w = 0, h = 0;
    };
    // At height y the picture goes from left to right. v: which height of the picture, 0 to 1.
    struct Row {
        double y = 0, left = 0, right = 0, v = 0;
    };
    inline constexpr int ROWS = 64;

    inline double        ease(double t) { return .5 - .5 * std::cos(M_PI * std::clamp(t, 0., 1.)); }

    // Straight between two places: the scale effect, and a window that closes.
    inline std::vector<Row> straight(const Rect& r) { return {{r.y, r.x, r.x + r.w, 0}, {r.y + r.h, r.x, r.x + r.w, 1}}; }

    struct Steps { // of the Dock's animation: it counts, and p is the share of all
        double bend, slide, touch, lag;
    };
    inline Steps steps(const Rect& window, const Rect& target) {
        const auto& [x, y, w, h]     = window;
        const auto& [tx, ty, tw, th] = target;
        const double left = tx - x, right = tx + tw - x - w;
        const double lift   = std::min(0., ty - (y + h));
        const double travel = lift < 0 ? h : ty - y;
        Steps        s;
        s.bend  = (int)std::log(std::max(std::abs(2 * lift), (std::abs(left) + std::abs(right)) / 8) / 2 + 1) * 50;
        s.slide = (int)std::log(std::abs(travel) / 2 + 1) * 50;
        s.touch = std::acos(1 - 2 * std::abs(travel - h) / std::abs(travel)) / M_PI * s.slide;
        s.lag   = std::max(0., s.bend - s.touch);
        return s;
    }

    // How much of the picture shows in the tile, from its lower edge up: what the genie's function gives back to the tile (0x10004fbfc).
    inline double uncovered(double p, const Rect& window, const Rect& target) {
        const auto   s      = steps(window, target);
        const double travel = target.y < window.y + window.h ? window.h : target.y - window.y;
        const double left   = travel * (1 - ease((p * (s.slide + s.lag) - s.lag) / s.slide)), more = window.h - target.h;
        return more > 0 ? std::clamp(1 - left / more, 0., 1.) : left <= 0;
    }

    // Progress p: 0 is the window, 1 is in the Dock. For a Dock at the bottom.
    inline std::vector<Row> shape(double p, const Rect& window, const Rect& target) {
        const auto& [x, y, w, h]     = window;
        const auto& [tx, ty, tw, th] = target;
        const double left = tx - x, right = tx + tw - x - w;
        const double lift       = std::min(0., ty - (y + h));
        const double travel     = lift < 0 ? h : ty - y;
        const double gap        = std::abs(travel - h);
        const auto [bendSteps, slideSteps, touch, lag] = steps(window, target);
        const double step       = p * (slideSteps + lag);
        const double bend       = ease(step / std::max(bendSteps, touch));
        const double slide      = ease((step - lag) / slideSteps);
        const double base       = y + lift * bend;
        const double top        = base + travel * slide;
        const double bottom     = top + h;
        const double knee       = slide > 0 ? std::min(bottom, ty) : bottom;
        const int    length     = (int)(travel + .5);

        std::vector<Row> rows;
        for (int i = 0; i <= ROWS; i++) {
            const double yy = top + (knee - top) * i / ROWS, f = .5 - .5 * std::cos(M_PI * (yy - base) / length);
            rows.push_back({yy, x + left * bend * f, x + w + right * bend * f});
        }
        if (std::abs(travel * slide) > gap)
            rows.push_back({std::min(bottom, ty + th), x + left * bend, x + w + right * bend});
        const double first = rows.front().y, all = rows.back().y - first;
        for (auto& r : rows)
            r.v = all > 0 ? (r.y - first) / all : 0;
        return rows;
    }
}
