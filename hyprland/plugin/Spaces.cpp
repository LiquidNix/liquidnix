// macOS has two slides. The next or previous Space (Control and an arrow) comes with a step that runs once per refresh of the
// display, so a faster display really does slide differently. A certain Space (by number, or because an app in it was activated)
// comes with a cosine of 0.25 s. Hyprland starts the slide and draws it; the positions are set here.
#include "Spaces.hpp"
#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/state/WorkspaceState.hpp>
#include <hyprland/src/workspace/HLWorkspace.hpp>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <map>
#include <numbers>

using Hyprutils::Animation::SAnimationPropertyConfig;

namespace {
    using Clock = std::chrono::steady_clock;

    constexpr double DAMP = .695, PULL = 2, JUMP = .25, STOP_SPEED = .01;

    // All of a display's workspaces lie on one strip; `at` is where the display is on it.
    struct Strip {
        std::map<Workspace::CHLWorkspace*, Vector2D> places;
        Vector2D                                     from, to, at; // of the display
        double                                       x = 0, v = 0; // 0 at `from`, 1 at `to`; v per second
        double                                       step = 1. / 60;
        bool                                         jump = false, moving = false;
        Clock::time_point                            start, last, asked;

        void advance() {
            const auto now = Clock::now();
            if (!moving || now - asked < std::chrono::microseconds(500)) // the other workspace, in the same frame
                return;
            asked = now;
            const auto since = [now](Clock::time_point t) { return std::chrono::duration<double>(now - t).count(); };
            double     shown;
            if (jump) {
                const double t = std::min(1., since(start) / JUMP);
                shown = .5 - .5 * std::cos(std::numbers::pi * t), moving = t < 1;
            } else {
                for (long n = since(last) / step; n > 0 && moving; n--) {
                    last += std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double>(step));
                    next(x, v);
                    moving = x < 1 && !(std::abs(v) < STOP_SPEED && 1 - x < 1 / from.distance(to));
                }
                // Frames don't fall exactly on the steps. Between two of them the line is within half a point of the curve.
                double x1 = x, v1 = v;
                next(x1, v1);
                shown = std::min(1., x + (x1 - x) * std::clamp(since(last) / step, 0., 1.));
            }
            at = moving ? from + (to - from) * shown : to;
        }
        void next(double& x, double& v) const {
            v = DAMP * v + PULL * (1 - x);
            x += v * step;
        }
    };

    std::map<MONITORID, Strip>       g_strips;
    SP<SAnimationPropertyConfig>     g_config; // only keeps Hyprland's clock running: the strip decides when it is over
    std::vector<CHyprSignalListener> g_listeners;
    CFunctionHook*                   g_hook = nullptr;
    bool                             g_relative = false, g_hooked = false;
    FILE*                            g_trace = nullptr;

    using Change = Config::Actions::ActionResult (*)(const std::string&);
    Config::Actions::ActionResult change(const std::string& name) { // "+1", "r-1", "e+1", "m+1": the next or the previous one
        const auto sign = name.find_first_of("+-");
        g_relative = sign == 0 || (sign == 1 && std::string_view{"rem"}.contains(name[0]));
        auto result = ((Change)g_hook->m_original)(name);
        g_relative = false;
        return result;
    }

    void stop(const PHLWORKSPACE& w) {
        w->m_renderOffset->setUpdateCallback(nullptr);
        if (w->m_renderOffset->isBeingAnimated())
            w->m_renderOffset->warp();
    }

    void follow(const PHLWORKSPACE& w, MONITORID monitor) {
        w->m_renderOffset->setConfig(g_config);
        w->m_renderOffset->setUpdateCallback([ref = PHLWORKSPACEREF{w}, monitor](auto) {
            const auto w = ref.lock();
            const auto s = g_strips.find(monitor);
            if (!w || s == g_strips.end())
                return;
            auto& strip = s->second;
            auto& o = *w->m_renderOffset;
            if (o.value() == o.goal()) // Hyprland has ended it, or animations are off
                return;
            strip.advance();
            o.value() = strip.moving ? strip.places[w.get()] - strip.at : o.goal();
            if (g_trace && w->visible())
                fprintf(g_trace, "%d %.6f %.4f %.4f\n", (int)strip.jump, std::chrono::duration<double>(Clock::now() - strip.start).count(), o.value().x, o.value().y), fflush(g_trace);
        });
    }

    void onActive(const PHLWORKSPACE& in) {
        const auto monitor = in ? in->m_monitor.lock() : nullptr;
        if (!monitor || !in->m_renderOffset->isBeingAnimated())
            return;
        const Vector2D way = in->m_renderOffset->begun(); // a whole display and the gap, unless a gesture is ending
        if (std::abs(way.x) < monitor->m_size.x && std::abs(way.y) < monitor->m_size.y)
            return;
        PHLWORKSPACE out;
        for (const auto& w : State::workspaceState()->workspacesCopy())
            if (w && w != in && w->m_monitor == monitor && w->m_renderOffset->isBeingAnimated() && (w->m_renderOffset->goal() + way).size() < 1)
                out = w;
        auto&      strip = g_strips[monitor->m_id];
        const bool going = strip.moving && Clock::now() - strip.asked < std::chrono::milliseconds(100) && out && strip.places.contains(out.get());
        if (!going)
            strip = {};
        const Vector2D here = going ? strip.places[out.get()] : Vector2D{}, speed = going && !strip.jump ? (strip.to - strip.from) * strip.v : Vector2D{};
        if (out)
            strip.places[out.get()] = here;
        strip.places[in.get()] = strip.to = here + way;
        strip.from = strip.at;
        const Vector2D d = strip.to - strip.from;
        const double   length = d.size();
        strip.x = 0, strip.v = length > 1 ? (speed.x * d.x + speed.y * d.y) / (length * length) : 0;
        strip.jump   = g_hooked && !g_relative;
        strip.step   = 1. / (monitor->m_refreshRate > 1 ? monitor->m_refreshRate : 60);
        strip.moving = true;
        strip.start = strip.last = Clock::now();
        strip.asked = {};
        follow(in, monitor->m_id);
        if (out)
            follow(out, monitor->m_id);
        in->m_renderOffset->value() = strip.places[in.get()] - strip.at;
    }
}

void Spaces::init(HANDLE handle) {
    g_config = makeShared<SAnimationPropertyConfig>();
    g_config->internalBezier = "default", g_config->internalSpeed = 100, g_config->internalEnabled = 1;
    g_config->pValues = g_config;
    if (const char* path = getenv("LIQUIDNIX_TEST_SPACES"))
        g_trace = fopen(path, "a");
    for (const auto& f : HyprlandAPI::findFunctionsByName(handle, "changeWorkspace"))
        if (f.demangled.starts_with("Config::Actions::changeWorkspace(std::"))
            g_hook = HyprlandAPI::createFunctionHook(handle, f.address, (void*)change);
    g_hooked = g_hook && g_hook->hook();
    if (!g_hooked)
        Log::logger->log(Log::WARN, "[liquidnix] can't tell the next workspace from a certain one: both use the slide of the next one");
    g_listeners.push_back(Event::bus()->m_events.workspace.active.listen([](PHLWORKSPACE w) { onActive(w); }));
}

void Spaces::release(HANDLE handle) {
    g_listeners.clear();
    if (g_hook)
        HyprlandAPI::removeFunctionHook(handle, g_hook);
    g_hook = nullptr, g_hooked = false;
    for (const auto& w : State::workspaceState()->workspacesCopy())
        if (w)
            stop(w); // the callbacks go away with the plugin
    g_strips.clear();
    g_config.reset();
    if (g_trace)
        fclose(g_trace);
    g_trace = nullptr;
}
