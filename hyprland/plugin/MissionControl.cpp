// The windows themselves stay where they are: only their pictures move, so apps never notice. A window's picture goes from where it is seen
// now to where it belongs, whatever happened before. That is what Core Animation does with the Dock's implicit animations, and why Mission
// Control can be turned around at any moment.
#include "MissionControl.hpp"
#include "Corner.hpp"
#include "Gl.hpp"
#include "Spread.hpp"
#include "Text.hpp"

#include <hyprland/src/config/ConfigValue.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/desktop/view/window/WindowEffectsController.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/fullscreen/FullscreenController.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/decorations/DecorationPositioner.hpp>
#include <hyprland/src/render/transformer/TransformerList.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <hyprland/src/workspace/HLWorkspace.hpp>
#include <linux/input-event-codes.h>
#include <map>

namespace {
    using Clock = std::chrono::steady_clock;

    constexpr double DURATION = .25;                                    // -[WVExpose animationDuration]
    constexpr double SIDES = 20, BAR = 40, BELOW_BAR = 40, BOTTOM = 20; // of the area for the windows (0x100227ebc); BAR: the Spaces bar

    // The window below the mouse gets a ring (0x1001fa0a4, 0x1001fa15f) and its name (0x100199ae0, 0x10019eaba, ECTooltipLayer)
    constexpr float RING = 5, GAP = 1.5F, RADIUS = 16;
    constexpr std::array<float, 3> RING_COLOR = {.23208F, .59994F, .98872F}; // CGColorCreateGenericRGB(48, 131, 251), converted by macOS to sRGB
    constexpr float NAME_SIZE = 14, NAME_ASCENT = 13.535F, NAME_LINE = 17, NAME_HEIGHT = 26, NAME_RADIUS = 13, NAME_SIDES = 26, NAME_WIDTH = 600, NAME_EDGE = 30, NAME_INK = .85F;

    struct Place { // of one window; global points
        PHLWINDOWREF        window;
        CBox                from;
        std::optional<CBox> to; // none: where the window really is
        Clock::time_point   start;
    };

    bool                             g_open = false, g_dirty = false, g_moving = false, g_overLayer = false, g_pressed = false;
    std::vector<Place>               g_places;
    std::map<MONITORID, std::array<float, 3>> g_docks; // how thick its Dock is: below, left, right
    std::vector<CHyprSignalListener> g_listeners;
    FILE*                            g_trace = nullptr;
    PHLWINDOWREF                     g_hover; // the one below the mouse. Only a move of the mouse chooses it, and only once the windows are there
    std::shared_ptr<Text>            g_name = std::make_shared<Text>();
    GLuint                           g_program = 0, g_vao = 0;
    bool                             g_failed = false;

    const char HOVER[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER R"(
uniform vec4 uRect;         // of the ring's outer edge, or of the text; px, y down
uniform float uWidth, uRadius;
uniform vec4 uColor;
uniform sampler2D uText;
out vec4 color;
void main() {
    vec2 p = gl_FragCoord.xy - uRect.xy;
    float a = uWidth > 0. ? clamp(.5 - corner(p, uRect.zw, uRadius), 0., 1.) - clamp(.5 - corner(p - uWidth, uRect.zw - 2. * uWidth, uRadius - uWidth), 0., 1.)
                          : texelFetch(uText, ivec2(p), 0).a;
    color = vec4(uColor.rgb, 1) * uColor.a * max(a, 0.);
})";

    class CMacHoverElement : public IPassElement { // the ring, or without a width the name
      public:
        CMacHoverElement(CBox box, float width, float radius, double scale) : m_box(box), m_width(width), m_radius(radius), m_scale(scale) {}

        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            const Gl::StateGuard state;
            if (!g_program && !g_failed) {
                try {
                    g_program = Gl::compile(HOVER, sizeof(HOVER) - 1);
                    glGenVertexArrays(1, &g_vao);
                } catch (const std::exception& e) {
                    g_failed = true;
                    Log::logger->log(Log::ERR, "[liquidnix] mission control {}", e.what());
                }
            }
            if (g_failed)
                return {};
            glUseProgram(g_program);
            glBindVertexArray(g_vao);
            const auto size = ctx.m_data.fbSize.x > 0 ? ctx.m_data.fbSize : ctx.m_data.pMonitor->m_transformedSize;
            glViewport(0, 0, size.x, size.y);
            const auto at = [](const char* n) { return glGetUniformLocation(g_program, n); };
            glUniform4f(at("uRect"), m_box.x, m_box.y, m_box.w, m_box.h);
            glUniform1f(at("uWidth"), m_width);
            glUniform1f(at("uRadius"), m_radius);
            glUniform1i(at("uText"), 0);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, g_name->texture);
            m_width > 0 ? glUniform4f(at("uColor"), RING_COLOR[0], RING_COLOR[1], RING_COLOR[2], 1) : glUniform4f(at("uColor"), 0, 0, 0, NAME_INK);
            glEnable(GL_BLEND);
            glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            glEnable(GL_SCISSOR_TEST);
            for (const auto& r : ctx.m_data.damage.copy().intersect(reach()).getRects()) {
                glScissor(r.x1, r.y1, r.x2 - r.x1, r.y2 - r.y1);
                Gl::triangle();
            }
            return {};
        }
        bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        const char*         passName() override { return "CMacHoverElement"; }
        ePassElementType    type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return reach().scale(1. / m_scale); }

      private:
        CBox reach() const { return m_width > 0 ? CBox{std::floor(m_box.x) - 1, std::floor(m_box.y) - 1, std::ceil(m_box.w) + 3, std::ceil(m_box.h) + 3} : m_box; }
        CBox   m_box; // monitor-local px
        float  m_width, m_radius;
        double m_scale;
    };

    // kCAMediaTimingFunctionEaseInEaseOut: the Bézier curve through (.42, 0) and (.58, 1)
    double ease(double x) {
        if (x <= 0 || x >= 1)
            return std::clamp(x, 0., 1.);
        double t = x;
        for (int i = 0; i < 8; i++) {
            const double u = 1 - t, at = 3 * u * u * t * .42 + 3 * u * t * t * .58 + t * t * t, slope = 3 * u * u * .42 + 6 * u * t * .16 + 3 * t * t * .42;
            t -= (at - x) / slope;
        }
        return t * t * (3 - 2 * t);
    }

    CBox real(const PHLWINDOW& w, Desktop::View::IGeometric::eGeometricValueType type = Desktop::View::IGeometric::GEOMETRIC_CURRENT) { // with its title bar
        CBox       box = w->geometricBox(type);
        const auto now = w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT), with = g_pDecorationPositioner->getBoxWithIncludedDecos(w);
        return {box.x + with.x - now.x, box.y + with.y - now.y, box.w + with.w - now.w, box.h + with.h - now.h};
    }

    bool animated() {
        static const CConfigValue<Config::BOOL> ON("animations:enabled");
        return *ON;
    }

    bool moving(const Place& p) { return animated() && Clock::now() - p.start < std::chrono::duration<double>(DURATION); }

    CBox seen(const Place& p, const PHLWINDOW& w) {
        const CBox to = p.to ? *p.to : real(w);
        if (!moving(p))
            return to;
        const double e   = ease(std::chrono::duration<double>(Clock::now() - p.start).count() / DURATION);
        const auto   mix = [e](double a, double b) { return a + (b - a) * e; };
        return {mix(p.from.x, to.x), mix(p.from.y, to.y), mix(p.from.w, to.w), mix(p.from.h, to.h)};
    }

    Place* placeOf(const PHLWINDOW& w) {
        const auto it = std::ranges::find_if(g_places, [&](const Place& p) { return p.window == w; });
        return it == g_places.end() ? nullptr : &*it;
    }

    bool pinned(const PHLWINDOW& w) { return (w->m_state & Desktop::View::WINDOW_STATE_PINNED) != Desktop::View::WINDOW_STATE_NONE; }

    // Hyprland draws the window into a picture; this says where that goes.
    class CSpread : public Render::IWindowTransformer {
      public:
        CSpread(const PHLWINDOW& window) : m_window(window) {}

        Render::SWindowTransformBuffer transform(Render::CRenderContext&, const Render::SWindowTransformBuffer& in, const Render::SWindowTransformContext& context) override {
            const auto w       = m_window.lock();
            const auto monitor = context.monitor.lock();
            const auto place   = w ? placeOf(w) : nullptr;
            if (!place || !monitor || context.renderingSnapshot)
                return in;
            const Vector2D slide = w->m_workspace && !pinned(w) ? w->m_workspace->m_renderOffset->value() : Vector2D{}; // between two spaces
            const CBox     box = real(w), at = seen(*place, w);
            const double   s = monitor->m_scale, sx = at.w / std::max(1., box.w), sy = at.h / std::max(1., box.h);
            const auto     origin = (box.pos() + slide - monitor->m_position) * s, target = (at.pos() + slide - monitor->m_position) * s;
            auto           out = in;
            out.box = CBox{target.x + (in.box.x - origin.x) * sx, target.y + (in.box.y - origin.y) * sy, in.box.w * sx, in.box.h * sy};
            return out;
        }
        void stop() { m_done = true; }
        int  priority() const override { return 1; } // after the opening of a window
        bool active() const override { return !m_done; }
        bool allocatesOutputBuffer() const override { return false; }
        CBox transformedExtents(const CBox& box) const override { return box.copy().expand(FAR); }
        CBox transformBoxForDamage(const CBox& box) const override { return box.copy().expand(FAR); }
        CBox sourceBoxForOutput(const CBox&, const CBox& input) const override { return input; }

      private:
        static constexpr double FAR = 8192;
        PHLWINDOWREF            m_window;
        bool                    m_done = false;
    };

    bool belongs(const PHLWINDOW& w, const PHLMONITOR& m) {
        if (!w || !w->mapped() || w->isHidden() || !w->m_workspace || w->m_monitor != m || w->backend().traits().overrideRedirect)
            return false;
        if (const auto top = m->m_activeWorkspace; Fullscreen::controller()->isFullscreen(w) == false && w->m_workspace == top)
            for (const auto& other : Desktop::windowState()->windows())
                if (other && other->mapped() && other->m_workspace == top && Fullscreen::controller()->isFullscreen(other))
                    return false; // a full-screen window is alone on its space
        return pinned(w) || w->m_workspace == m->m_activeWorkspace || (m->m_activeSpecialWorkspace && w->m_workspace == m->m_activeSpecialWorkspace);
    }

    // From the front to the back: the order the Dock hands them to its layout in
    std::vector<PHLWINDOW> stacked(const PHLMONITOR& m) {
        std::vector<PHLWINDOW> all;
        for (const bool floating : {true, false})
            for (const auto& w : std::vector(Desktop::windowState()->windows()) | std::views::reverse)
                if (belongs(w, m) && w->isFloating() == floating)
                    all.push_back(w);
        return all;
    }

    void redraw() {
        for (const auto& m : State::monitorState()->monitors())
            g_pHyprRenderer->damageMonitor(m);
    }

    void move(Place& p, const PHLWINDOW& w, std::optional<CBox> to) {
        p.from = seen(p, w), p.to = to, p.start = Clock::now();
        g_moving = true;
    }

    void arrange() {
        g_dirty = false, g_hover.reset(); // the ring goes when the windows move
        for (const auto& m : State::monitorState()->monitors()) {
            const auto   dock = g_docks.find(m->m_id);
            const auto [below, left, right] = dock == g_docks.end() ? std::array<float, 3>{} : dock->second;
            const Spread::Rect area{m->m_position.x + SIDES + left, m->m_position.y + BAR + BELOW_BAR, m->m_size.x - 2 * SIDES - left - right, m->m_size.y - BAR - BELOW_BAR - BOTTOM - below};
            const auto                all = stacked(m);
            std::vector<Spread::Rect> rects;
            for (const auto& w : all) {
                const auto box = real(w, Desktop::View::IGeometric::GEOMETRIC_GOAL);
                rects.push_back(Spread::inside({box.x, box.y, box.w, box.h}, area));
            }
            Spread::solve(rects, area);
            for (size_t i = 0; i < all.size(); i++) {
                const auto& w  = all[i];
                const CBox  to = {std::round(rects[i].x), std::round(rects[i].y), std::round(rects[i].w), std::round(rects[i].h)}; // each by itself, as measured
                if (auto* p = placeOf(w)) {
                    if (!p->to || p->to->pos().distance(to.pos()) > .01 || p->to->size().distance(to.size()) > .01)
                        move(*p, w, to);
                    continue;
                }
                const bool here = g_moving || !w->m_workspace->m_renderOffset->isBeingAnimated(); // a space that slides in is ready
                g_places.push_back({w, here ? real(w) : to, to, Clock::now()});
                w->effects().transformers()->emplace<CSpread>(w);
                g_moving = true;
            }
        }
        redraw();
    }

    void drop(Place& p) {
        if (const auto w = p.window.lock()) {
            if (auto* t = w->effects().transformers()->get<CSpread>())
                t->stop();
            w->effects().transformers()->removeInactive();
        }
    }

    void hover(const PHLWINDOW& w) {
        if (g_hover != w)
            g_hover = w, redraw();
    }

    void set(bool on, const PHLWINDOW& chosen = nullptr) {
        if (g_open == on)
            return;
        g_open = on, g_pressed = g_overLayer = false;
        hover(nullptr);
        if (on) {
            arrange();
            g_pSeatManager->setPointerFocus(nullptr, {});
            g_pSeatManager->setKeyboardFocus(nullptr);
            g_pHyprRenderer->setCursorFromName("left_ptr", true);
        } else {
            for (auto& p : g_places)
                if (const auto w = p.window.lock())
                    move(p, w, {});
            const auto w = chosen ? chosen : Desktop::focusState()->window();
            if (w && w->mapped()) { // not the "focus" action: that takes the pointer along. The keyboard was taken away above
                Desktop::focusState()->fullWindowFocus(w, Desktop::FOCUS_REASON_CLICK);
                g_pSeatManager->setKeyboardFocus(w->wlSurface() ? w->wlSurface()->resource() : nullptr);
                Desktop::windowState()->raise(w);
            }
            g_pInputManager->refocusPointer();
        }
        IPC::Socket2::sock()->postEvent({"liquidnix", on ? "mission-control on" : "mission-control off"});
        redraw();
    }

    PHLWINDOW windowAt(const Vector2D& p) {
        const auto m = State::monitorState()->query().vec(p).run();
        if (m)
            for (const auto& w : stacked(m))
                if (const auto* place = placeOf(w); place && seen(*place, w).containsPoint(p))
                    return w;
        return nullptr;
    }

    bool layerAt(const Vector2D& p) { // the Dock, a bar, a panel
        const auto m = State::monitorState()->query().vec(p).run();
        if (!m)
            return false;
        for (const int level : {3, 2})
            for (const auto& ref : m->m_layerSurfaceLayers[level]) {
                const auto layer = ref.lock();
                const auto root  = layer && layer->mapped() && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
                if (root && root->at(p - layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT), true).first)
                    return true;
            }
        return false;
    }

    void onMove(Event::SCallbackInfo& info) {
        if (!g_open)
            return;
        const auto mouse = g_pInputManager->getMouseCoordsInternal();
        const bool over  = layerAt(mouse);
        if (std::ranges::none_of(g_places, moving))
            hover(over ? nullptr : windowAt(mouse));
        if (!over) {
            if (g_overLayer)
                g_pSeatManager->setPointerFocus(nullptr, {});
            g_pHyprRenderer->setCursorFromName("left_ptr");
            info.cancelled = true;
        }
        g_overLayer = over;
    }

    void onButton(const IPointer::SButtonEvent& e, Event::SCallbackInfo& info) {
        if (!g_open) {
            if (g_pressed && e.state == WL_POINTER_BUTTON_STATE_RELEASED)
                g_pressed = false, info.cancelled = true;
            return;
        }
        const auto mouse = g_pInputManager->getMouseCoordsInternal();
        const bool down  = e.state == WL_POINTER_BUTTON_STATE_PRESSED;
        if (down ? layerAt(mouse) : !g_pressed)
            return;
        info.cancelled = true, g_pressed = down;
        if (!down && e.button == BTN_LEFT)
            set(false, windowAt(mouse)); // beside the windows: back to how it was
    }

    bool layerHasKeyboard() { // Spotlight, for example
        const auto focus = g_pSeatManager->m_state.keyboardFocus.lock();
        for (const auto& m : State::monitorState()->monitors())
            for (const auto& level : m->m_layerSurfaceLayers)
                for (const auto& ref : level)
                    if (const auto layer = ref.lock(); focus && layer && layer->m_layerSurface && layer->m_layerSurface->m_surface == focus)
                        return true;
        return false;
    }

    void onKey(const IKeyboard::SKeyEvent& e, Event::SCallbackInfo& info) {
        static bool escape = false; // its release belongs to nobody
        if (g_open && !layerHasKeyboard())
            g_pSeatManager->setKeyboardFocus(nullptr); // a keyboard that was just plugged in gives it back to the window
        else if (!escape)
            return;
        if (e.keycode != KEY_ESC)
            return;
        info.cancelled = true;
        escape = e.state == WL_KEYBOARD_KEY_STATE_PRESSED;
        if (escape)
            set(false);
    }
}

bool MissionControl::open() { return g_open; }

std::string MissionControl::command(const std::string& word) {
    if (word == "places") { // for tests: address and place
        std::string all;
        for (const auto& p : g_places)
            if (const auto w = p.window.lock()) {
                const auto b = seen(p, w);
                all += std::format("{:#x} {:.3f} {:.3f} {:.3f} {:.3f}\n", (uintptr_t)w.get(), b.x, b.y, b.w, b.h);
            }
        return all;
    }
    if (!word.empty() && word != "on" && word != "off")
        return "usage: hyprctl liquidnix mission-control [on|off]";
    set(word.empty() ? !g_open : word == "on");
    return "ok";
}

void MissionControl::dock(const PHLMONITOR& monitor, float below, float left, float right) {
    auto&            known = g_docks[monitor->m_id];
    const std::array now{below, left, right};
    if (known != now)
        known = now, g_dirty = g_open;
}

void MissionControl::ring(Render::CRenderContext& ctx, const PHLMONITOR& m, const PHLWINDOW& w) {
    const auto* place = g_open && w && g_hover == w ? placeOf(w) : nullptr;
    if (!place || w->m_monitor != m)
        return;
    const auto  at    = seen(*place, w);
    const float scale = m->m_scale, r = RADIUS * at.w / std::max(1., real(w).w) + RING + GAP;
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacHoverElement>(at.copy().translate(-m->m_position).expand(RING + GAP).scale(scale), RING * scale, r * scale, scale));
}

void MissionControl::title(Render::CRenderContext& ctx, const PHLMONITOR& m, const std::function<void(const MacGlass::Panel&)>& glass) {
    const auto  w     = g_hover.lock();
    const auto* place = g_open && w && w->m_monitor == m ? placeOf(w) : nullptr;
    const auto  text  = w ? (w->metadata().title().empty() ? w->metadata().appID() : w->metadata().title()) : "";
    if (!place || text.empty())
        return;
    const float s = m->m_scale;
    {
        const Gl::StateGuard state;
        g_name->update(text, (NAME_WIDTH - NAME_SIDES) * s, 510, NAME_SIZE * s, 1, PANGO_ELLIPSIZE_MIDDLE, s);
    }
    const auto      middle = seen(*place, w).translate(-m->m_position).middle();
    const float     width = std::min(std::max(std::ceil(g_name->natural / s), 12.F) + NAME_SIDES, NAME_WIDTH);
    MacGlass::Panel p;
    p.w = width, p.h = NAME_HEIGHT, p.radius = NAME_RADIUS, p.dark = false; // light in both appearances
    p.x      = std::floor(std::clamp(middle.x - width / 2., (double)NAME_EDGE, m->m_size.x - NAME_EDGE - width));
    p.y      = std::floor(middle.y - NAME_HEIGHT / 2);
    p.inputs = MacGlass::regularInputs(NAME_HEIGHT, false, true); // DesignLibrary's size "minimum", as the Dock's label
    glass(p);
    // On whole pixels: the text is a picture with as many of them as it is large.
    const double line = p.y + std::round(NAME_HEIGHT - (std::floor((NAME_HEIGHT - NAME_LINE) / 2) + 1) - NAME_LINE + NAME_ASCENT);
    const double room = std::round((width - NAME_SIDES) * s) + 2, inside = std::min<double>(g_name->w, room);
    const double left = s == 1 ? p.x + std::floor((width - (inside - 2)) / 2) : std::round((p.x + width / 2) * s - (inside - 2) / 2);
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacHoverElement>(CBox{left, std::round(line * s) - g_name->baseline, inside, (double)g_name->h}, 0, 0, s));
}

void MissionControl::frame(const PHLMONITOR&) {
    if (g_dirty && g_open)
        arrange();
}

void MissionControl::next(const PHLMONITOR& monitor) {
    if (g_places.empty())
        return;
    const bool still = std::ranges::none_of(g_places, moving);
    if (g_trace)
        for (const auto& p : g_places)
            if (const auto w = p.window.lock(); w && w->m_monitor == monitor) {
                const auto b = seen(p, w);
                fprintf(g_trace, "%.6f %#lx %.4f %.4f %.4f %.4f\n", std::chrono::duration<double>(Clock::now() - p.start).count(), (uintptr_t)w.get(), b.x, b.y, b.w, b.h), fflush(g_trace);
            }
    if (!still || std::exchange(g_moving, !still)) // and once more, at the end
        g_pHyprRenderer->damageMonitor(monitor);
    std::erase_if(g_places, [&](Place& p) {
        const bool over = p.window.expired() || (!g_open && !moving(p));
        if (over)
            drop(p);
        return over;
    });
}

void MissionControl::init(HANDLE) {
    if (const char* path = getenv("LIQUIDNIX_TEST_SPREAD"))
        g_trace = fopen(path, "a");
    auto&      bus   = Event::bus()->m_events;
    const auto dirty = [] {
        if (g_open)
            g_dirty = true, redraw();
    };
    g_listeners.push_back(bus.input.mouse.move.listen([](const Vector2D&, Event::SCallbackInfo& info) { onMove(info); }));
    g_listeners.push_back(bus.input.mouse.button.listen([](const IPointer::SButtonEvent& e, Event::SCallbackInfo& info) { onButton(e, info); }));
    g_listeners.push_back(bus.input.mouse.axis.listen([](const IPointer::SAxisEvent&, Event::SCallbackInfo& info) {
        if (g_open && !g_overLayer)
            info.cancelled = true;
    }));
    g_listeners.push_back(bus.input.keyboard.key.listen([](const IKeyboard::SKeyEvent& e, Event::SCallbackInfo& info) { onKey(e, info); }));
    g_listeners.push_back(bus.window.open.listen([dirty](PHLWINDOW) { dirty(); }));
    g_listeners.push_back(bus.window.close.listen([dirty](PHLWINDOW w) {
        if (auto* p = w ? placeOf(w) : nullptr)
            drop(*p), std::erase_if(g_places, [&](const Place& o) { return &o == p; });
        dirty();
    }));
    g_listeners.push_back(bus.window.moveToWorkspace.listen([dirty](PHLWINDOW, PHLWORKSPACE) { dirty(); }));
    g_listeners.push_back(bus.window.fullscreen.listen([dirty](PHLWINDOW) { dirty(); }));
    g_listeners.push_back(bus.window.floating.listen([dirty](PHLWINDOW) { dirty(); }));
    g_listeners.push_back(bus.workspace.active.listen([dirty](PHLWORKSPACE) { dirty(); }));
    // An app that is activated, for example from the Dock, ends Mission Control
    g_listeners.push_back(bus.window.active.listen([](PHLWINDOW w, Desktop::eFocusReason why) {
        if (g_open && w && (why & (Desktop::FOCUS_REASON_DISPATCH_FOCUSWINDOW | Desktop::FOCUS_REASON_OTHER | Desktop::FOCUS_REASON_SWITCH_TO_WINDOW_HARD)))
            set(false, w);
    }));
}

void MissionControl::release() {
    g_listeners.clear();
    g_open = false;
    for (auto& p : g_places)
        drop(p);
    g_places.clear(), g_docks.clear(), g_hover.reset();
    g_pHyprRenderer->context().m_pass.removeAllOfType("CMacHoverElement");
    if (auto gl = g_pHyprRenderer->glBackend())
        gl->makeEGLCurrent();
    glDeleteProgram(g_program);
    glDeleteVertexArrays(1, &g_vao);
    glDeleteTextures(1, &g_name->texture);
    g_program = g_vao = g_name->texture = 0;
    if (g_trace)
        fclose(g_trace);
    g_trace = nullptr;
    redraw();
}
