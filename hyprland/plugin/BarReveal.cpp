#include "BarReveal.hpp"
#include "BarPills.hpp"
#include "MenuBar.hpp"

#include <hyprland/src/desktop/state/LayerState.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopTimer.hpp>
#include <hyprland/src/managers/fullscreen/FullscreenController.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/pass/RectPassElement.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <map>

using Clock = std::chrono::steady_clock;

// All numbers are from AppKit's NSMenuBarPresentationInstance and SkyLight (macOS 26.7.4).
namespace {
    // The pointer has to be in a strip 8 high whose middle is the edge of the display (0x7ff8081709c0, …c8), and then the bar stays while the pointer is less than
    // 10 below it (0x7ff807f3b5f5).
    constexpr float EDGE = 4, BELOW = 10;
    // -_setShowHideTimer 0x7ff807f3a9d9: 0.05 s, from the last movement. Away from the bar the time gets shorter with the distance, and from 100 on there is none.
    constexpr float WAIT = .05F, WAIT_MORE = .25F, FAR = 100;
    // -_transitionDuration: 0.15 s for the whole way, less for a part of it. Linear: managed_menu_space_set_menu_bar_reveal.
    constexpr float WHOLE = .15F;

    struct Bar {
        PHLLSREF            layer;
        Vector2D            home, put;
        SP<CEventLoopTimer> timer;
        bool                raised = false, to = false, waiting = false, again = false;
        float               from = 0, reveal = 0;
        Clock::time_point   since;
    };
    std::map<MONITORID, Bar>         g_bars;
    std::vector<CHyprSignalListener> g_listeners;
    int                              g_held    = 0; // mouse buttons
    Vector2D                         g_pointer = {-1e6, -1e6};

    void trace(const char* what, float a, float b = 0) { // for test/bar_reveal.sh
        static const char* PATH = getenv("LIQUIDNIX_TEST_BAR");
        static FILE*       file = PATH ? fopen(PATH, "a") : nullptr;
        if (file)
            fprintf(file, "%.4f %s %g %g\n", std::chrono::duration<double>(Clock::now().time_since_epoch()).count(), what, a, b), fflush(file);
    }

    // Hyprland draws and hits layers above a full-screen window only on the overlay level: a flag for the top level exists, but with an opaque window on
    // the whole monitor nothing else is drawn then. In front of the others there, so that menus stay above the bar.
    void level(const PHLMONITOR& monitor, const PHLLS& layer, uint32_t to) {
        auto& from = monitor->m_layerSurfaceLayers[layer->m_layer];
        std::erase_if(from, [&](const auto& l) { return l == layer; });
        auto& list = monitor->m_layerSurfaceLayers[to];
        list.insert(list.begin(), layer);
        layer->m_layer = to;
    }

    // The client's commits put a layer back to m_geometry, and the mouse looks there.
    void put(const PHLLS& layer, const Vector2D& at) {
        layer->m_geometry.x = at.x, layer->m_geometry.y = at.y;
        layer->m_position = at;
        layer->positionAnimation()->setValueAndWarp(at);
    }

    void damage(const PHLMONITOR& monitor, const PHLLS& layer) {
        g_pHyprRenderer->damageBox(CBox{monitor->m_position, {monitor->m_size.x, MenuBar::height(layer)}});
    }

    void lower(const PHLMONITOR& monitor, Bar& bar, bool covered) {
        if (const auto layer = bar.layer.lock(); layer && bar.raised) {
            put(layer, bar.home);
            if (layer->m_layer == 3)
                level(monitor, layer, 2);
            layer->alpha()[Desktop::View::LS_ALPHA_FADE]->setValueAndWarp(covered ? 0.F : 1.F);
            damage(monitor, layer);
        }
        bar.raised = bar.to = false, bar.again = true;
        bar.reveal = 0;
        monitor->recheckSolitary();
        g_pInputManager->simulateMouseMovement(); // what is below the pointer has changed
    }

    void go(const PHLMONITOR& monitor, Bar& bar, bool to) {
        const auto layer = bar.raised ? bar.layer.lock() : MenuBar::layer(monitor);
        if (!layer || bar.to == to)
            return;
        if (!bar.raised) {
            bar.layer = layer, bar.home = bar.put = layer->m_geometry.pos(), bar.raised = true;
            level(monitor, layer, 3);
            bar.put.y -= MenuBar::height(layer);
            put(layer, bar.put);
            layer->alpha()[Desktop::View::LS_ALPHA_FADE]->setValueAndWarp(1);
            monitor->recheckSolitary();
        }
        trace("go", to);
        bar.to = to, bar.from = bar.reveal, bar.since = Clock::now();
        damage(monitor, layer);
    }

    // -_isAutoShowHideAllowed 0x7ff807f3b0b8: not while a button is held or a menu is open.
    bool allowed(const PHLMONITOR& monitor) {
        if (g_held > 0 || g_pSeatManager->m_seatGrab)
            return false;
        return std::ranges::none_of(monitor->m_layerSurfaceLayers[3], [](const auto& l) { return l && l->mapped() && l->m_namespace == "liquidnix-panel"; });
    }

    void look(const PHLMONITOR& monitor) {
        auto& bar  = g_bars[monitor->m_id];
        const auto stop = [&] { bar.waiting = false; if (bar.timer) bar.timer->updateTimeout(std::nullopt); };
        if (!BarReveal::full(monitor) || !allowed(monitor))
            return stop();
        const auto layer = MenuBar::layer(monitor);
        if (!layer)
            return stop();
        const auto  p      = g_pointer - monitor->m_position;
        const float height = MenuBar::height(layer), x = std::max({0., -p.x, p.x - monitor->m_size.x + 1});
        float       wait   = WAIT;
        if (bar.to) {
            const float away = std::hypot(x, std::max({0., p.y - (height + BELOW), -EDGE - p.y}));
            if (x <= 0 && p.y < height + BELOW && p.y >= -EDGE)
                return stop();
            wait = away <= FAR ? WAIT + WAIT_MORE * std::pow((FAR - away) / FAR, 4.F) : 0;
        } else if (x > 0 || p.y >= EDGE || p.y < -EDGE)
            return stop();
        if (!bar.timer) {
            bar.timer = makeShared<CEventLoopTimer>(std::nullopt, [id = monitor->m_id](SP<CEventLoopTimer>, void*) {
                const auto m  = State::monitorState()->query().id(id).run();
                const auto it = g_bars.find(id);
                if (!m || it == g_bars.end() || !it->second.waiting)
                    return;
                it->second.waiting = false;
                if (BarReveal::full(m) && allowed(m))
                    go(m, it->second, !it->second.to);
            }, nullptr);
            g_pEventLoopManager->addTimer(bar.timer);
        }
        bar.waiting = true;
        trace(bar.to ? "hide" : "show", wait);
        bar.timer->updateTimeout(std::chrono::duration_cast<Time::steady_dur>(std::chrono::duration<float>(wait)));
    }

    void lookAll() {
        for (const auto& m : State::monitorState()->monitors())
            look(m);
    }
}

bool BarReveal::full(const PHLMONITOR& monitor) {
    const auto& c = Fullscreen::controller();
    return c->hasFullscreen(monitor) && c->getFullscreenModes(monitor).internal == Fullscreen::FSMODE_FULLSCREEN;
}

void BarReveal::init(HANDLE) {
    auto& bus = Event::bus()->m_events;
    g_listeners.push_back(bus.input.mouse.move.listen([](const Vector2D& p, Event::SCallbackInfo&) {
        if (p == g_pointer)
            return; // Hyprland looks again without a movement
        g_pointer = p;
        lookAll();
    }));
    // After a menu or a held button the pointer may already be away.
    g_listeners.push_back(bus.input.mouse.button.listen([](const IPointer::SButtonEvent& e, Event::SCallbackInfo&) {
        g_held = std::max(0, g_held + (e.state == WL_POINTER_BUTTON_STATE_PRESSED ? 1 : -1));
        g_pEventLoopManager->doLater([] { if (!g_listeners.empty()) lookAll(); });
    }));
    g_listeners.push_back(bus.layer.closed.listen([](PHLLS) { g_pEventLoopManager->doLater([] { if (!g_listeners.empty()) lookAll(); }); }));
}

void BarReveal::frame(const PHLMONITOR& monitor) {
    const auto it = g_bars.find(monitor->m_id);
    if (it == g_bars.end() || !it->second.raised)
        return;
    Bar&       bar   = it->second;
    const auto layer = bar.layer.lock();
    if (!layer || !layer->mapped() || !full(monitor))
        return lower(monitor, bar, false);
    if (layer->m_geometry.pos() != bar.put)
        bar.home = layer->m_geometry.pos(); // Hyprland arranged the layers again
    const float way = std::abs((bar.to ? 1.F : 0.F) - bar.from), t = std::chrono::duration<float>(Clock::now() - bar.since).count();
    const bool  end = t >= way * WHOLE;
    bar.reveal      = end ? bar.to : bar.from + (bar.to ? 1 : -1) * t / WHOLE;
    if (end && !bar.to)
        return lower(monitor, bar, true);
    // reposition_one_menu_bar 0x7ff8094bbccd, with whole points. The title bar of the window, which slides along on macOS, is not here.
    const Vector2D at = {bar.home.x, bar.home.y - std::round((1 - bar.reveal) * MenuBar::height(layer))};
    if (at != layer->m_geometry.pos()) {
        bar.put = at;
        put(layer, at);
        trace("at", bar.reveal, at.y - bar.home.y);
        damage(monitor, layer);
        bar.again = true; // and once more, at the end
        if (end)
            g_pInputManager->simulateMouseMovement();
    }
    if (!end)
        bar.again = true;
}

// Hyprland forgets a frame that is asked for in RENDER_PRE. Over a window that draws nothing itself the bar then stayed away.
void BarReveal::next(const PHLMONITOR& monitor) {
    if (const auto it = g_bars.find(monitor->m_id); it != g_bars.end() && std::exchange(it->second.again, false))
        g_pHyprRenderer->damageBox(CBox{monitor->m_position, {monitor->m_size.x, 40.}}); // the bar is 30 high or a little more
}

void BarReveal::draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    const auto it    = g_bars.find(monitor->m_id);
    const auto layer = it == g_bars.end() || !it->second.raised ? nullptr : it->second.layer.lock();
    const auto root  = layer && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
    if (!root || (layer->m_namespace != MenuBar::OWN && BarPills::find(root).empty()))
        return; // another theme has its own background
    // In the Space of a full-screen window SolariumMenuBarContext::update_layers (0x7ff80951a5f4) shows only the layer with configure_layers()::kColorMenubarBackstop: black.
    CRectPassElement::SRectData data;
    data.box   = CBox{layer->m_geometry.pos() - monitor->m_position, {monitor->m_size.x, MenuBar::height(layer)}}.scale(monitor->m_scale).round();
    data.color = CHyprColor(0, 0, 0, 1);
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CRectPassElement>(data));
}

void BarReveal::release() {
    g_listeners.clear();
    for (auto& [id, bar] : g_bars) {
        if (bar.timer)
            g_pEventLoopManager->removeTimer(bar.timer);
        if (const auto m = State::monitorState()->query().id(id).run(); m && bar.raised)
            lower(m, bar, full(m));
    }
    g_bars.clear();
}
