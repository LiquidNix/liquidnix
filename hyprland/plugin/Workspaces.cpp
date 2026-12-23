#include "Workspaces.hpp"
#include "BarPills.hpp"
#include "MenuBar.hpp"
#include <hyprland/src/state/MonitorState.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <map>
#include <numbers>

namespace {
    using Clock = std::chrono::steady_clock;

    struct Spring {
        double response, damping, value = 0, to = 0, speed = 0;
        void   step(double dt) {
            const double w = 2 * std::numbers::pi / response;
            for (int n = std::max(1, (int)std::ceil(dt / .0005)), i = 0; i < n; i++) {
                speed += (w * w * (to - value) - 2 * damping * w * speed) * dt / n;
                value += speed * dt / n;
            }
        }
        bool moving(double least) const { return std::abs(to - value) > least || std::abs(speed) > least * 10; }
        void put(double v) { value = to = v, speed = 0; }
    };
    struct Bar {
        WP<CWLSurfaceResource> surface;
        Spring                 x{.5, .85}, w{.5, .85}, held{.25, .75};
        Clock::time_point      then;
        bool                   moving = false;
    };
    std::vector<Bar>            g_bars;
    std::map<std::string, CBox> g_marks; // of our own bar, by display
}

std::string Workspaces::mark(const std::string& name, const CBox& box) {
    if (box.w < 1)
        g_marks.erase(name);
    else
        g_marks[name] = box;
    for (const auto& m : State::monitorState()->monitors())
        if (const auto layer = m->m_name == name ? MenuBar::layer(m) : nullptr)
            g_pHyprRenderer->damageBox(CBox{m->m_position, {m->m_size.x, layer->m_geometry.h}});
    return "ok";
}

std::optional<Workspaces::Highlight> Workspaces::at(const SP<CWLSurfaceResource>& surface, const PHLMONITOR& monitor, bool own) {
    std::erase_if(g_bars, [](const Bar& b) { return !b.surface; });
    const auto known = own ? g_marks.find(monitor->m_name) : g_marks.end();
    const auto mark  = !own ? BarPills::active(surface) : known == g_marks.end() ? CBox{} : known->second;
    auto       it   = std::ranges::find_if(g_bars, [&](const Bar& b) { return b.surface == surface; });
    if (mark.w < 1) { // no workspace of this bar
        if (it != g_bars.end())
            g_bars.erase(it);
        return {};
    }
    const auto now = Clock::now();
    if (it == g_bars.end()) {
        it = g_bars.insert(g_bars.end(), Bar{.surface = surface, .then = now});
        it->x.put(mark.x + mark.w / 2), it->w.put(mark.w);
    }
    Bar&         b  = *it;
    const double dt = b.moving ? std::chrono::duration<double>(now - b.then).count() : 0; // it starts now
    b.then          = now;
    b.x.to = mark.x + mark.w / 2, b.w.to = mark.w;
    const bool away = std::abs(b.x.to - b.x.value) > 2; // let go when it is there
    b.held.to       = away;
    b.x.step(dt), b.w.step(dt), b.held.step(dt);
    const bool moving = b.moving = b.x.moving(.05) || b.w.moving(.05) || b.held.moving(.002);
    if (!moving)
        b.x.put(b.x.to), b.w.put(b.w.to), b.held.put(0);
    const double grown = 1 + .25 * b.held.value, w = b.w.value * grown, h = mark.h * grown;
    const CBox   box{b.x.value - w / 2, mark.y + mark.h / 2 - h / 2, w, h};
    if (moving) // the next frame
        g_pHyprRenderer->damageBox(CBox{monitor->m_position, {monitor->m_size.x, surface->m_current.size.y}});
    static const char* PATH = getenv("LIQUIDNIX_TEST_WORKSPACES");
    static FILE*       file = PATH ? fopen(PATH, "a") : nullptr;
    if (file && moving)
        fprintf(file, "%.4f %.3f %.3f %.4f %.1f\n", std::chrono::duration<double>(now.time_since_epoch()).count(), b.x.value, w, b.held.value, b.x.to), fflush(file);
    return Highlight{box, (float)std::clamp(b.held.value, 0., 1.)};
}

void Workspaces::clear() { g_bars.clear(), g_marks.clear(); }
