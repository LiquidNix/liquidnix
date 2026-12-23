#pragma once

// Where Mission Control puts the windows: the Dock's own solver (macOS 26.7.4, 0x100073e70, 0x100074a94 and 0x100075007),
// for windows that aren't grouped by app. The windows shrink together around their own middles while they push each other apart and the area pushes them back
// in, until nothing has to move by more than 4 points. What it does is known from there, how it is written here is ours.
// hyprland/test/spread.sh compares it with the original on random windows.

#include <algorithm>
#include <cmath>
#include <vector>

namespace Spread {

struct Vec {
    double x = 0, y = 0;
};

struct Rect {
    double x = 0, y = 0, w = 0, h = 0;
};

constexpr double SPACING = 8;    // around every window (0x1003607c0)
constexpr double ENOUGH  = 4;    // points that may be left to move (0x100360810)
constexpr double GIVE    = .9;   // part of the shrinking that is left out in each round (0x100360818)
constexpr double CALM    = 10;   // moves are divided by 1 + the largest one / this (0x100360820)
constexpr int    ROUNDS  = 500;

struct Window { // a window's middle, which moves, and its own size, of which it keeps a share
    Vec middle, size;
};

/// A box with round corners around `to`, `half` as large each way. From `from`, which is inside, along `way`: how often `way` fits until the edge.
/// Exactly through where two sides would meet it is 0: such windows are left to the next round.
inline double leaves(Vec from, Vec to, Vec way, Vec half, double round) {
    const auto   side   = [](double off, double way, double half) { return (std::copysign(half, way) - off) / way; };
    const auto   beside = [&](double t) { return Vec{std::abs(t * way.x + from.x - to.x) - half.x, std::abs(t * way.y + from.y - to.y) - half.y}; };
    const double sideX = side(from.x - to.x, way.x, half.x), sideY = side(from.y - to.y, way.y, half.y);
    const bool   throughX = beside(sideX).y < 0, throughY = beside(sideY).x < 0;
    if (!throughX && !throughY)
        return 0;
    const double straight = throughX ? sideX : sideY;
    // The corner's circle, if the way ends beside it: the farther of the two places where the line crosses it
    const Vec end = beside(straight);
    if (straight == 0 || end.x + round < 0 || end.y + round < 0)
        return straight;
    const Vec    at = {std::copysign(half.x - round, straight * way.x + from.x - to.x) - (from.x - to.x), std::copysign(half.y - round, straight * way.y + from.y - to.y) - (from.y - to.y)};
    const double a = way.x * way.x + way.y * way.y, b = at.x * way.x + at.y * way.y, inside = b * b - a * (at.x * at.x + at.y * at.y - round * round);
    return inside < 0 ? straight : (b + std::sqrt(inside)) / a;
}

inline Vec middle(const Rect& r) {
    return {r.x + r.w / 2, r.y + r.h / 2};
}

/// Gives each of two overlapping boxes half of the way that gets them apart, along the line between their middles. Returns the longest way of all, on one axis.
inline double part(const std::vector<Rect>& boxes, double round, std::vector<Vec>& moves) {
    double longest = 0;
    for (size_t i = 0; i < boxes.size(); i++)
        for (size_t j = i + 1; j < boxes.size(); j++) {
            const Rect &a = boxes[i], &b = boxes[j];
            if (a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y)
                continue;
            const Vec    from = middle(a), to = middle(b), way = {from.x == to.x ? 1 : from.x - to.x, from.y == to.y ? 1 : from.y - to.y};
            const double t   = std::max(leaves(from, to, way, {(a.w + b.w) / 2, (a.h + b.h) / 2}, round), 0.);
            longest          = std::max({longest, t * std::abs(way.x), t * std::abs(way.y)});
            moves[i].x += t * way.x / 2, moves[i].y += t * way.y / 2;
            moves[j].x -= t * way.x / 2, moves[j].y -= t * way.y / 2;
        }
    return longest;
}

/// Moves and shrinks the windows until they fit side by side into the area; returns the scale they all have at the end.
inline double solve(std::vector<Rect>& rects, Rect area, double spacing = SPACING) {
    if (rects.empty())
        return 1;
    if (rects.size() == 1) // one alone keeps 20 more free above and below
        area = {area.x, area.y + 20, area.w, area.h - 40};
    std::vector<Window> windows;
    double              scale = 1;
    for (const auto& r : rects) {
        windows.push_back({middle(r), {r.w, r.h}});
        scale = std::min({scale, area.w / r.w, area.h / r.h});
    }
    const Vec         far = {area.w + area.x, area.h + area.y};
    std::vector<Rect> boxes(windows.size()); // with the space around them
    for (int round = 0; round < ROUNDS; round++) {
        for (size_t i = 0; i < windows.size(); i++) {
            const auto& w = windows[i];
            boxes[i]      = {w.size.x / -2 * scale + w.middle.x - spacing, w.size.y / -2 * scale + w.middle.y - spacing, w.size.x * scale + 2 * spacing, w.size.y * scale + 2 * spacing};
        }
        std::vector<Vec> moves(windows.size());
        const double     pushed = part(boxes, 2 * spacing, moves);
        double           left = 0, right = 0, up = 0, down = 0, longest = 0;
        for (size_t i = 0; i < windows.size(); i++) {
            const Rect& box = boxes[i];
            const Vec   lo = {box.x + spacing, box.y + spacing}, hi = {lo.x + (box.w - 2 * spacing), lo.y + (box.h - 2 * spacing)};
            rects[i]       = {lo.x, lo.y, hi.x - lo.x, hi.y - lo.y};
            // Back into the area, and how far the farthest one was out of it on each side
            const double l = std::max(area.x - lo.x, 0.), r = std::max(hi.x - far.x, 0.), t = std::max(area.y - lo.y, 0.), b = std::max(hi.y - far.y, 0.);
            left = std::max(left, l), right = std::max(right, r), up = std::max(up, t), down = std::max(down, b);
            moves[i].x += l - r, moves[i].y += t - b;
            longest = std::max({longest, std::abs(moves[i].x), std::abs(moves[i].y)});
        }
        if (std::max(pushed, longest) <= ENOUGH)
            break;
        // Smaller by a tenth of what would make all of it fit, and calmer steps the farther they go
        const double fits = std::max(area.w / (area.w + left + right), area.h / (down + area.h + up));
        scale *= (1 - fits) * GIVE + fits;
        const double calm = 1 / (1 + longest / CALM);
        for (size_t i = 0; i < windows.size(); i++)
            windows[i].middle.x += moves[i].x * calm, windows[i].middle.y += moves[i].y * calm;
    }
    return scale;
}

/// A window that sticks out of the area starts from inside of it. The Dock takes the place at the near edge, or in the
/// middle if the window is too large, and then adds the distance to it once more (0x100167990): a window that sticks out by
/// 20 points starts 20 points inside.
inline Rect inside(Rect w, const Rect& area) {
    if (w.x >= area.x && w.y >= area.y && w.x + w.w <= area.x + area.w && w.y + w.h <= area.y + area.h)
        return w;
    const auto along = [](double at, double size, double from, double length) {
        double to = at;
        if (size > length)
            to = std::round(length * .5 + from - size * .5);
        else if (from > at)
            to = from;
        else if (at + size > from + length)
            to = from + length - size;
        return to + (to - at);
    };
    return {along(w.x, w.w, area.x, area.w), along(w.y, w.h, area.y, area.h), w.w, w.h};
}

}
