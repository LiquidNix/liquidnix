#include "Animations.hpp"
#include "Genie.hpp"
#include "Gl.hpp"
#include "RoundShadow.hpp"
#include "Shadow.hpp"

#include <hyprland/src/animation/AnimationManager.hpp>
#include <hyprland/src/config/ConfigValue.hpp>
#include <hyprland/src/config/values/types/FloatValue.hpp>
#include <hyprland/src/config/values/types/BoolValue.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/desktop/view/window/WindowEffectsController.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/managers/fullscreen/FullscreenController.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/render/OpenGL.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/decorations/DecorationPositioner.hpp>
#include <hyprland/src/render/transformer/TransformerList.hpp>
#include <fstream>
#include <map>
#include <set>

namespace {
    using Animations::Side;
    using Hyprutils::Animation::SAnimationPropertyConfig;
    using Seconds = std::chrono::duration<double>;
    constexpr double GENIE = .5, SCALE = .2, OPEN = .5, CLOSE = .25, CLOSE_SPRING = .3;
    constexpr double FULL = .5, CROSS = FULL / 2; // the Dock's number (0x10021b685, 0x10021bd16), and AppKit's half of it (7ff80754c519)
    FILE*            g_trace = nullptr; // for test/fullscreen.sh and test/flight.sh
    constexpr double WAIT = .1; // for the Dock's tile to appear
    constexpr int    MARGIN = 100; // of a shadow

    SP<Config::Values::CBoolValue>   g_genie;
    SP<Config::Values::CFloatValue>  g_still;
    std::vector<CHyprSignalListener> g_listeners;
    bool                             g_dark = true, g_failed = false;
    GLuint                           g_program = 0, g_vao = 0;

    // The picture is stretched over rows of (y, left, right, v). The shadow is the one of the bent shape, added up row by row.
    // For a Dock at a side everything is turned, as in the Dock's own function (0x10004f00c): y goes towards the Dock, and x down the screen.
    const char SHADER[] = "#version 320 es\nprecision highp float;\n" MACOS_ROUND_SHADOW R"(uniform sampler2D uPicture;
uniform vec4 uRows[66];        // y, left, right, v. All but the last are evenly spaced; between them everything is linear
uniform int uCount;
uniform float uSigma, uOffset, uDensity, uRim, uPixel, uAlpha, uFrom;   // uFrom: nothing above this y
uniform bool uSmall, uSoft;
uniform int uSide;             // of the Dock: below, left, right
out vec4 color;
vec3 row(float y) {            // left, right, v
    int last = uCount - 1, even = last > 1 ? last - 1 : last;
    if (last > 64 && y > uRows[64].x)
        return mix(uRows[64].yzw, uRows[65].yzw, (y - uRows[64].x) / max(uRows[65].x - uRows[64].x, 1e-3));
    even = last > 64 ? 64 : last;
    float at = clamp((y - uRows[0].x) / max(uRows[even].x - uRows[0].x, 1e-3), 0., 1.) * float(even);
    int i = min(int(at), even - 1);
    return mix(uRows[i].yzw, uRows[i + 1].yzw, at - float(i));
}
float cdf(float z) {           // of the normal distribution. Abramowitz & Stegun 7.1.26
    float x = abs(z) * .70710678, t = 1. / (1. + .3275911 * x);
    float e = 1. - t * (.254829592 + t * (-.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * exp(-x * x);
    return .5 + .5 * sign(z) * e;
}
void main() {
    vec2 p = uSide == 0 ? gl_FragCoord.xy : uSide == 1 ? vec2(gl_FragCoord.y, -gl_FragCoord.x) : gl_FragCoord.yx;
    vec2 o = uSide == 0 ? vec2(0., uOffset) : vec2(uOffset, 0.);   // the shadow is lower on the screen in any case
    float top = uRows[0].x, bottom = uRows[uCount - 1].x;
    vec3 r = row(p.y), up = row(p.y - .5), down = row(p.y + .5);
    // Distance to the edge: sideways, corrected for its slope
    float left = (r.x - p.x) / length(vec2(1., down.x - up.x)), right = (p.x - r.y) / length(vec2(1., down.y - up.y));
    float d = max(max(left, right), max(top - p.y, p.y - bottom)), inside = clamp(.5 - d, 0., 1.);
    vec4 c = vec4(0);
    if (inside > 0.) {
        vec2 at = vec2((p.x - r.x) / max(r.y - r.x, 1e-3), r.z);
        if (uSide > 0) at = vec2(uSide == 1 ? 1. - at.y : at.y, at.x);
        c = (uSmall ? texture(uPicture, at) : textureLod(uPicture, at, 0.)) * inside;
    }
    float a = 0.;
    if (uDensity > 0. && uSigma > 0.) {
        const int N = 32;
        float y0 = max(top, p.y - o.y - 4. * uSigma), y1 = min(bottom, p.y - o.y + 4. * uSigma), last = cdf((y0 - p.y + o.y) / uSigma);
        for (int i = 0; i < N && y1 > y0; i++) {
            float b = mix(y0, y1, float(i + 1) / float(N)), now = cdf((b - p.y + o.y) / uSigma);
            vec3 e = row(mix(y0, y1, (float(i) + .5) / float(N)));
            a += (now - last) * (cdf((p.x - o.x - e.x) / uSigma) - cdf((p.x - o.x - e.y) / uSigma));
            last = now;
        }
        a = 1. - (1. - a * uDensity) * (1. - uRim * rim(max(d, .5), uPixel, uSoft));
        // Not under the window, but in its cut corners
        vec2 corner = min(vec2(p.x - r.x, p.y - top), vec2(r.y - p.x, bottom - p.y));
        if (d < 0. && max(corner.x, corner.y) > 16.) a = 0.;
        else if (d < 0. && c.a > .5) a = 0.;
    }
    color = (c + vec4(0, 0, 0, a * (1. - c.a))) * uAlpha * clamp(p.y - uFrom + .5, 0., 1.);
})";

    struct Picture {
        GLuint texture = 0;
        CBox   window; // the window with its title bar, global points
        ~Picture() {
            if (auto gl = g_pHyprRenderer ? g_pHyprRenderer->glBackend() : WP<Render::GL::CHyprOpenGLImpl>{})
                gl->makeEGLCurrent();
            glDeleteTextures(1, &texture);
        }
    };

    CBox boxOf(const PHLWINDOW& w, Desktop::View::IGeometric::eGeometricValueType type = Desktop::View::IGeometric::GEOMETRIC_CURRENT) {
        CBox box = w->geometricBox(type);
        const auto now = w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT), with = g_pDecorationPositioner->getBoxWithIncludedDecos(w);
        box.x += with.x - now.x, box.y += with.y - now.y, box.w += with.w - now.w, box.h += with.h - now.h;
        return box.round();
    }

    // Everything the window shows now, without its shadow.
    SP<Picture> take(const PHLWINDOW& w) {
        const auto monitor = w->m_monitor.lock();
        if (!monitor)
            return nullptr;
        g_pHyprRenderer->glBackend()->makeEGLCurrent();
        MacShadow::leaveOut(true); // it would be in the corners
        const auto fb = g_pHyprRenderer->makeSnapshotFB(w);
        MacShadow::leaveOut(false);
        if (!fb || !fb->getTexture())
            return nullptr;
        auto p    = makeShared<Picture>();
        p->window = boxOf(w);
        const CBox  px = p->window.copy().translate(-monitor->m_position).scale(monitor->m_scale).round();
        const Gl::StateGuard state;
        GLuint               read = 0;
        glGenFramebuffers(1, &read);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, read);
        glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, fb->getTexture()->m_texID, 0);
        glGenTextures(1, &p->texture);
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, p->texture);
        const int levels = 1 + std::log2(std::max({px.w, px.h, 1.}));
        glTexStorage2D(GL_TEXTURE_2D, levels, GL_RGBA8, std::max(1., px.w), std::max(1., px.h));
        GLuint draw = 0; // a blit, because the snapshot may have another format
        glGenFramebuffers(1, &draw);
        glBindFramebuffer(GL_DRAW_FRAMEBUFFER, draw);
        glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, p->texture, 0);
        glClearColor(0, 0, 0, 0);
        glClear(GL_COLOR_BUFFER_BIT);
        const auto part = px.intersection({0, 0, fb->m_size.x, fb->m_size.y}); // windows can stick out of the screen
        if (!part.empty())
            glBlitFramebuffer(part.x, part.y, part.x + part.w, part.y + part.h, part.x - px.x, part.y - px.y, part.x - px.x + part.w, part.y - px.y + part.h, GL_COLOR_BUFFER_BIT, GL_NEAREST);
        glGenerateMipmap(GL_TEXTURE_2D);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR_MIPMAP_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        glDeleteFramebuffers(1, &read);
        glDeleteFramebuffers(1, &draw);
        return p;
    }

    struct Data {
        SP<Picture>             picture;
        std::vector<Genie::Row> rows; // monitor-local px, turned by `flat`
        Side                    side = Side::Bottom;
        float                   sigma = 0, offset = 0, density = 0, rim = 0, alpha = 1, from = -1e6;
        bool                    soft = false;
        bool                    small = false;
        double                  scale = 1;
    };

    class CMacPictureElement : public IPassElement {
      public:
        CMacPictureElement(Data&& data) : m_data(std::move(data)) {}

        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            if (g_failed || m_data.rows.size() < 2)
                return {};
            const Gl::StateGuard state;
            if (!g_program) {
                try {
                    g_program = Gl::compile(SHADER, sizeof(SHADER) - 1);
                    glGenVertexArrays(1, &g_vao);
                } catch (const std::exception& e) {
                    g_failed = true;
                    Log::logger->log(Log::ERR, "[liquidnix] animation {}", e.what());
                    return {};
                }
            }
            glUseProgram(g_program);
            glBindVertexArray(g_vao);
            const auto  size = ctx.m_data.fbSize.x > 0 ? ctx.m_data.fbSize : ctx.m_data.pMonitor->m_transformedSize;
            glViewport(0, 0, size.x, size.y);
            const auto         at = [](const char* n) { return glGetUniformLocation(g_program, n); };
            std::vector<float> rows;
            for (const auto& r : m_data.rows)
                rows.insert(rows.end(), {(float)r.y, (float)r.left, (float)r.right, (float)r.v});
            glUniform4fv(at("uRows"), m_data.rows.size(), rows.data());
            glUniform1i(at("uCount"), m_data.rows.size());
            glUniform1f(at("uSigma"), m_data.sigma);
            glUniform1f(at("uOffset"), m_data.offset);
            glUniform1f(at("uDensity"), m_data.density);
            glUniform1f(at("uRim"), m_data.rim);
            glUniform1i(at("uSoft"), m_data.soft);
            glUniform1f(at("uPixel"), 1);
            glUniform1f(at("uAlpha"), m_data.alpha);
            glUniform1f(at("uFrom"), m_data.from);
            glUniform1i(at("uSmall"), m_data.small);
            glUniform1i(at("uSide"), (int)m_data.side);
            glUniform1i(at("uPicture"), 0);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, m_data.picture->texture);
            glEnable(GL_BLEND);
            glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            glEnable(GL_SCISSOR_TEST);
            const auto region = ctx.m_data.damage.copy().intersect(bounds());
            for (const auto& r : region.getRects()) {
                glScissor(r.x1, r.y1, r.x2 - r.x1, r.y2 - r.y1);
                Gl::triangle();
            }
            return {};
        }
        bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        const char*         passName() override { return "CMacPictureElement"; }
        ePassElementType    type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return bounds().scale(1. / m_data.scale); }

      private:
        CBox bounds() const {
            double l = 1e9, r = -1e9;
            for (const auto& row : m_data.rows)
                l = std::min(l, row.left), r = std::max(r, row.right);
            const double y = m_data.rows.front().y, h = m_data.rows.back().y - y;
            return (m_data.side == Side::Bottom ? CBox{l, y, r - l, h} : m_data.side == Side::Left ? CBox{-y - h, l, h, r - l} : CBox{y, l, h, r - l}).expand(m_data.density > 0 ? 4 * m_data.sigma + m_data.offset : 1).round();
        }
        Data m_data;
    };

    // CASpringAnimation with mass 1, from 0 to 1.
    double spring(double t, double stiffness, double damping, double velocity) {
        if (t <= 0)
            return 0;
        const double w = std::sqrt(stiffness), z = damping / 2 / w;
        if (z > .9999)
            return 1 - std::exp(-w * t) * (1 + (w - velocity) * t);
        const double d = w * std::sqrt(1 - z * z);
        return 1 - std::exp(-z * w * t) * (std::cos(d * t) + (z * w - velocity) / d * std::sin(d * t));
    }

    double closing(double t) { return spring(t * CLOSE_SPRING / CLOSE, 1202.38, 69.3508, 13); }

    // AppKit gives larger windows less bounce.
    double opening(double t, const Vector2D& window, const Vector2D& screen) {
        const double r = std::max(window.x, window.y) / std::min(screen.x, screen.y);
        const double z = .65 + .1 * std::clamp((r - .284722) / .715278, 0., 1.), w = 2 * M_PI / .3;
        const double settling = (7.2534 - std::log(std::sqrt(1 - z * z))) / (z * w); // fits both durations that were read, .509096 and .488014
        return spring(t * settling / OPEN, w * w, 2 * z * w, 11.5);
    }

    // The window is drawn by Hyprland into a picture, which is shown a little smaller or larger.
    class COpening : public Render::IWindowTransformer {
      public:
        COpening(const PHLWINDOW& window) : m_window(window), m_made(Time::steadyNow()) {}

        Render::SWindowTransformBuffer transform(Render::CRenderContext& ctx, const Render::SWindowTransformBuffer& in, const Render::SWindowTransformContext& context) override {
            const auto w = m_window.lock();
            if (!w || m_done || context.renderingSnapshot)
                return in;
            const auto monitor = context.monitor.lock();
            const auto now     = ctx.effectTime();
            if (!m_started)
                m_started = now;
            const double t = g_still->value() >= 0 ? g_still->value() * OPEN : Seconds(now - *m_started).count();
            const auto   window = boxOf(w);
            m_scale = .98 + .02 * opening(t, window.size(), monitor ? monitor->m_size : window.size());
            const CBox px = window.copy().translate(monitor ? -monitor->m_position : Vector2D{}).scale(monitor ? monitor->m_scale : 1);
            const auto c  = px.middle();
            auto       out = in;
            out.box = CBox{c.x + (in.box.x - c.x) * m_scale, c.y + (in.box.y - c.y) * m_scale, in.box.w * m_scale, in.box.h * m_scale};
            m_done  = t >= OPEN;
            return m_done ? in : out;
        }
        void stop() { m_done = true; }
        int  priority() const override { return 0; }
        bool active() const override { return !m_done && Seconds(Time::steadyNow() - m_made).count() < (g_still->value() >= 0 ? 1e6 : 2 * OPEN); }
        bool allocatesOutputBuffer() const override { return false; }
        CBox transformedExtents(const CBox& box) const override { return box.copy().expand(std::max(box.w, box.h) * .01 + 1); }
        CBox transformBoxForDamage(const CBox& box) const override { return transformedExtents(box); }
        CBox sourceBoxForOutput(const CBox&, const CBox& input) const override { return input; }

      private:
        PHLWINDOWREF                   m_window;
        Time::steady_tp                m_made;
        std::optional<Time::steady_tp> m_started;
        double                         m_scale = 1;
        bool                           m_done  = false;
    };

    enum eKind { MINIMIZE, RESTORE, CLOSING, CROSSING }; // CROSSING: how it looked before, over the window that becomes or was a full screen

    struct Ghost {
        eKind                          kind;
        SP<Picture>                    picture;
        CBox                           window; // global points
        int                            id = 0;
        MacShadow::Style               style;
        PHLWINDOWREF                   real; // one that comes back is hidden until its picture arrives
        Time::steady_tp                made = Time::steadyNow();
        std::optional<Time::steady_tp> started;
        double                         p = 0; // 0 window, 1 in the Dock or gone
        double                         before = 0; // p at the start
        bool                           done = false;
    };
    struct Tile {
        CBox         box; // global points
        PHLMONITORREF monitor;
        Side         side = Side::Bottom;
        bool         seen = false;
    };
    std::vector<Ghost>         g_ghosts;
    std::map<int, SP<Picture>> g_pictures; // of the windows in the Dock
    std::map<int, Tile>        g_tiles;
    std::set<int>              g_gone;     // no longer minimised: the picture stays until the tile has closed

    bool animated() {
        static const CConfigValue<Config::BOOL> ON("animations:enabled");
        return *ON;
    }

    // Where the picture is in a tile: in its middle, as wide as the tile still is while it grows. The longer side is 120 of the
    // tile's 128, also for small windows (-[DOCKMinimizedWindowTile _iconRect], 0x10004df70).
    CBox thumbnail(const Tile& t, const CBox& window) {
        const auto&  tile = t.box;
        const bool   below = t.side == Side::Bottom;
        const double full = below ? tile.h : tile.w, scale = full * 120 / 128 / std::max(window.w, window.h), grown = full > 0 ? (below ? tile.w : tile.h) / full : 0;
        const double w = window.w * scale * (below ? grown : 1), h = window.h * scale * (below ? 1 : grown);
        return {tile.x + tile.w / 2 - w / 2, tile.y + tile.h / 2 - h / 2, w, h};
    }

    Side sideOf(const Ghost& g) {
        const auto t = g_tiles.find(g.id);
        return g.kind < CLOSING && t != g_tiles.end() ? t->second.side : Side::Bottom;
    }

    CBox target(const Ghost& g) {
        if (const auto t = g_tiles.find(g.id); t != g_tiles.end())
            return thumbnail(t->second, g.picture->window);
        // No Dock: into the middle of the lower edge
        const auto m = Desktop::focusState()->monitor();
        const auto s = m ? CBox{m->m_position, m->m_size} : g.window;
        return {s.x + s.w / 2 - 30, s.y + s.h - 40, 60, 40};
    }

    Genie::Rect rect(const CBox& b) { return {b.x, b.y, b.w, b.h}; }
    // As if the Dock were at the bottom.
    Genie::Rect flat(Side side, const CBox& b) { return side == Side::Bottom ? rect(b) : side == Side::Left ? Genie::Rect{b.y, -b.x - b.w, b.h, b.w} : Genie::Rect{b.y, b.x, b.h, b.w}; }

    double duration(eKind kind) { return kind == CLOSING ? CLOSE : kind == CROSSING ? CROSS : g_genie->value() ? GENIE : SCALE; }

    void advance(Ghost& g, const Time::steady_tp& now) {
        if (g.kind < CLOSING && !g_tiles.contains(g.id) && !g.started && Seconds(now - g.made).count() < WAIT)
            return;
        if (!g.started)
            g.started = now;
        const double t = Seconds(now - *g.started).count() / duration(g.kind);
        g.p = g.kind == RESTORE ? g.before - t : g.before + t;
        if (g_still->value() >= 0)
            g.p = g_still->value();
        else
            g.done = g.kind == RESTORE ? g.p <= 0 : g.p >= 1;
        g.p = std::clamp(g.p, 0., 1.);
        if (g_trace && g.kind < CLOSING)
            fprintf(g_trace, "%s %.4f %.4f %d\n", g.kind == RESTORE ? "restore" : "minimise", Seconds(now - g.made).count(), g.p, g_tiles.contains(g.id)), fflush(g_trace);
    }

    CBox reach(const Ghost& g) {
        CBox box = g.window;
        if (const auto w = g.real.lock(); g.kind == CROSSING && w)
            box = boxOf(w);
        if (g.kind < CLOSING) {
            const CBox   to = target(g);
            const double x = std::min(box.x, to.x), y = std::min(box.y, to.y);
            box = {x, y, std::max(box.x + box.w, to.x + to.w) - x, std::max(box.y + box.h, to.y + to.h) - y};
        }
        return box.expand(MARGIN);
    }

    void hide(const PHLWINDOW& w, bool on) {
        if (w)
            w->alpha()[Desktop::View::WINDOW_ALPHA_LAYOUT]->setValueAndWarp(on ? 0.F : 1.F);
    }

    void finish(Ghost& g) {
        if (g.kind == RESTORE)
            hide(g.real.lock(), false);
        g_pHyprRenderer->damageBox(reach(g));
    }

    void add(Ghost&& g) {
        if (g.picture)
            g_pHyprRenderer->damageBox(reach(g)), g_ghosts.push_back(std::move(g));
    }

    void addPicture(Render::CRenderContext& ctx, const PHLMONITOR& monitor, Data&& d) { // rows in global points
        d.scale = monitor->m_scale;
        const auto   at = flat(d.side, CBox{monitor->m_position, {}});
        for (auto& r : d.rows)
            r.y = (r.y - at.y) * d.scale, r.left = (r.left - at.x) * d.scale, r.right = (r.right - at.x) * d.scale;
        d.from = (d.from - at.y) * d.scale, d.sigma *= d.scale, d.offset *= d.scale;
        Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacPictureElement>(std::move(d)));
    }

    // Where the Bezier curve with x = 0, 0, 1, 1 is at x = p; its y = 0, 1, 1, 1 is then 1 - (1 - s)^3.
    double at(double p) {
        double low = 0, high = 1;
        for (int i = 0; i < 30; i++) {
            const double s = (low + high) / 2;
            (s * s * (3 - 2 * s) < p ? low : high) = s;
        }
        return low;
    }

    // Full screen and zoom have their own times. Afterwards the window gets the animation back that it had.
    struct Timed {
        PHLWINDOWREF                 window;
        WP<SAnimationPropertyConfig> before;
        SP<SAnimationPropertyConfig> now;
        Time::steady_tp              start = Time::steadyNow();
    };
    std::vector<Timed> g_timed;
    CFunctionHook*     g_mode = nullptr;

    void time(const PHLWINDOW& w, const char* curve, const Vector2D& a, const Vector2D& b, double seconds) {
        if (!Animation::mgr()->bezierExists(curve)) // a new configuration drops them
            Animation::mgr()->addBezierWithName(curve, a, b);
        auto config = makeShared<SAnimationPropertyConfig>();
        config->internalBezier = curve, config->internalSpeed = seconds * 10, config->internalEnabled = 1;
        config->pValues = config;
        auto old = std::ranges::find_if(g_timed, [&](const Timed& t) { return t.window == w; });
        if (old == g_timed.end())
            old = g_timed.insert(old, Timed{.window = w, .before = w->positionAnimation()->getConfig()});
        old->now = config, old->start = Time::steadyNow();
        w->positionAnimation()->setConfig(config), w->sizeAnimation()->setConfig(config);
    }
    void untime(bool all) {
        std::erase_if(g_timed, [all](const Timed& t) {
            const auto w = t.window.lock();
            if (w && g_trace) {
                const auto &p = w->positionAnimation(), &s = w->sizeAnimation();
                fprintf(g_trace, "%s %.6f %.4f %.4f %.4f %.4f %.4f %.4f\n", t.now->internalBezier.c_str(), Seconds(Time::steadyNow() - t.start).count(), p->begun().y, p->value().y, p->goal().y,
                        s->begun().x, s->value().x, s->goal().x), fflush(g_trace);
            }
            if (w && !all && (w->positionAnimation()->isBeingAnimated() || w->sizeAnimation()->isBeingAnimated()))
                return false;
            if (const auto before = t.before.lock(); w && before)
                w->positionAnimation()->setConfig(before), w->sizeAnimation()->setConfig(before);
            return true;
        });
    }

    bool visible(const PHLWINDOW& w) { return w && w->mapped() && w->m_workspace && w->m_workspace->visible(); }

    using SetMode = void (*)(void*, PHLWINDOW, Fullscreen::eFullscreenMode, bool, Fullscreen::eFullscreenMutationContext);
    void setMode(void* self, PHLWINDOW w, Fullscreen::eFullscreenMode mode, bool layout, Fullscreen::eFullscreenMutationContext context) {
        const auto original = (SetMode)g_mode->m_original;
        const auto before   = Fullscreen::controller()->getFullscreenModes(w).internal;
        const bool full     = before == Fullscreen::FSMODE_FULLSCREEN || mode == Fullscreen::FSMODE_FULLSCREEN;
        if (before == mode || !animated() || !visible(w))
            return original(self, w, mode, layout, context);
        Ghost g{.kind = CROSSING, .window = boxOf(w), .real = w};
        if (full)
            g.picture = take(w);
        original(self, w, mode, layout, context);
        const Vector2D from = w->positionAnimation()->value(), to = w->positionAnimation()->goal(), size = w->sizeAnimation()->value(), goal = w->sizeAnimation()->goal();
        const double   d = std::max({std::abs(from.x - to.x), std::abs(from.y - to.y), std::abs(size.x - goal.x), std::abs(size.y - goal.y)});
        if (d < 1)
            return;
        std::erase_if(g_ghosts, [&](const Ghost& o) { return o.kind == CROSSING && o.real == w; });
        if (full)
            time(w, "liquidnix-full", {.25, 0.}, {0., 1.}, FULL), add(std::move(g));
        else // -[NSWindow animationResizeTime:]. The curve is within .0003 of the cosine
            time(w, "liquidnix-cosine", {.3645, 0.}, {.6355, 1.}, std::min(.35, std::log(1 + d / 100) * 181 / 750));
    }
}

void Animations::minimize(const PHLWINDOW& w, int id) {
    Ghost g{.kind = MINIMIZE, .window = boxOf(w), .id = id, .style = MacShadow::style(true, g_dark), .real = w};
    for (auto& old : g_ghosts) // on its way back: turns around
        if (old.real == w && old.kind == RESTORE)
            g.picture = old.picture, g.before = old.p, old.done = true, finish(old);
    if (!g.picture)
        g.picture = take(w);
    g_pictures[id] = g.picture;
    std::erase_if(g_ghosts, [](const Ghost& o) { return o.done; });
    if (animated() && visible(w))
        add(std::move(g));
}

void Animations::restore(const PHLWINDOW& w, int id) {
    const auto picture = g_pictures.find(id);
    if (picture == g_pictures.end())
        return;
    Ghost g{.kind = RESTORE, .picture = picture->second, .window = boxOf(w, Desktop::View::IGeometric::GEOMETRIC_GOAL), .id = id, .style = MacShadow::style(true, g_dark), .real = w, .p = 1, .before = 1};
    for (auto& old : g_ghosts)
        if (old.real == w && old.kind == MINIMIZE)
            g.p = g.before = old.p, old.done = true, finish(old);
    std::erase_if(g_ghosts, [](const Ghost& o) { return o.done; });
    forget(id);
    if (!animated() || !visible(w))
        return;
    hide(w, true);
    add(std::move(g));
}

void Animations::forget(int id) {
    if (g_tiles.contains(id))
        g_gone.insert(id);
    else
        g_pictures.erase(id);
}

Vector2D Animations::size(int id) {
    const auto picture = g_pictures.find(id);
    return picture == g_pictures.end() || !picture->second ? Vector2D{} : picture->second->window.size();
}

void Animations::tile(const PHLMONITOR& monitor, int id, const CBox& box, Side side) {
    g_tiles[id] = {box.copy().translate(monitor->m_position), monitor, side, true};
}

void Animations::draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    for (auto it = g_tiles.begin(); it != g_tiles.end();) // tiles the Dock no longer shows
        if (it->second.monitor == monitor && !std::exchange(it->second.seen, false)) {
            if (g_gone.erase(it->first))
                g_pictures.erase(it->first);
            it = g_tiles.erase(it);
        } else
            ++it;
    for (auto& g : g_ghosts) {
        advance(g, ctx.effectTime());
        Data d{.picture = g.picture, .sigma = g.style.sigma, .offset = g.style.offset, .density = g.style.density, .rim = g.style.rim, .soft = g.style.soft};
        if (g.kind == CLOSING) {
            const double s = closing(g.p * CLOSE), scale = 1 - .02 * s;
            const auto   c = g.window.middle();
            d.rows  = Genie::straight({c.x - g.window.w / 2 * scale, c.y - g.window.h / 2 * scale, g.window.w * scale, g.window.h * scale});
            d.alpha = std::clamp(1 - s, 0., 1.);
        } else if (g.kind == CROSSING) {
            const auto w = g.real.lock();
            if (!w || !visible(w))
                continue;
            d.rows  = Genie::straight(rect(boxOf(w)));
            d.alpha = std::pow(1 - at(g.p), 3); // AppKit fades the new picture in over the old one with the control points (0, 1) and (1, 1)
            d.sigma = d.offset = d.density = d.rim = 0;
        } else {
            const auto to = target(g);
            double     small = 1; // of the shadow
            if (g_genie->value()) {
                d.side = sideOf(g);
                d.rows = Genie::shape(g.p, flat(d.side, g.window), flat(d.side, to));
                small  = 1 - (1 - to.w / g.window.w) * g.p * g.p;
            } else {
                const double e = Genie::ease(g.p);
                const auto   mix = [e](double a, double b) { return a + (b - a) * e; };
                d.rows = Genie::straight({mix(g.window.x, to.x), mix(g.window.y, to.y), mix(g.window.w, to.w), mix(g.window.h, to.h)});
                small  = mix(1, to.w / g.window.w);
            }
            d.sigma *= small, d.offset *= small;
        }
        addPicture(ctx, monitor, std::move(d));
    }
}

void Animations::drawTiles(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    for (const auto& [id, tile] : g_tiles) {
        const auto picture = g_pictures.find(id);
        if (tile.monitor != monitor || picture == g_pictures.end() || !picture->second)
            continue;
        const auto box = thumbnail(tile, picture->second->window);
        double     share = 1;
        for (const auto& g : g_ghosts)
            if (g.id == id && g.kind < CLOSING)
                share = g_genie->value() ? Genie::uncovered(g.p, flat(tile.side, g.window), flat(tile.side, target(g))) : g.p >= 1;
        const auto turned = flat(tile.side, box);
        if (share > 0 && box.w >= 1 && box.h >= 1)
            addPicture(ctx, monitor, {.picture = picture->second, .rows = Genie::straight(turned), .side = tile.side, .from = (float)(turned.y + turned.h * (1 - share)), .small = true});
    }
}

void Animations::next(const PHLMONITOR& monitor) {
    for (auto& g : g_ghosts) {
        if (g.done)
            finish(g);
        else if (g_still->value() < 0)
            g_pHyprRenderer->damageBox(reach(g));
    }
    std::erase_if(g_ghosts, [](const Ghost& g) { return g.done; });
    untime(false);
    if (g_still->value() < 0)
        for (const auto& w : Desktop::windowState()->windows())
            if (const auto* o = w->effects().transformers()->get<COpening>(); o && o->active() && visible(w))
                g_pHyprRenderer->damageBox(boxOf(w).expand(MARGIN));
}

std::string Animations::picture(const PHLWINDOW& w, const std::string& file, bool shadow) {
    const auto monitor = w->m_monitor.lock();
    const auto window  = take(w);
    if (!monitor || !window)
        return "no picture";
    int W = 0, H = 0;
    std::vector<uint8_t> pixels, dark;
    {
        const Gl::StateGuard state;
        GLuint               fb = 0;
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, window->texture);
        glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH, &W);
        glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, GL_TEXTURE_HEIGHT, &H);
        glGenFramebuffers(1, &fb);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, fb);
        glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, window->texture, 0);
        pixels.resize((size_t)W * H * 4);
        glPixelStorei(GL_PACK_ALIGNMENT, 4);
        glReadPixels(0, 0, W, H, GL_RGBA, GL_UNSIGNED_BYTE, pixels.data());
        glDeleteFramebuffers(1, &fb);
    }
    // CoreAnimation's shadow ends at 2.8 times its blur (RoundShadow.hpp)
    const auto  style = MacShadow::style(Desktop::focusState()->window() == w, g_dark);
    const float s     = monitor->m_scale;
    const int   side  = shadow ? std::ceil(2.8F * style.sigma * s) : 0, down = shadow ? std::round(style.offset * s) : 0;
    const int   fullW = W + 2 * side, fullH = H + 2 * side;
    if (shadow)
        dark = MacShadow::picture(w, CBox{(double)side, (double)(side - down), (double)W, (double)H}, {(double)fullW, (double)fullH}, s);
    else
        dark.resize((size_t)fullW * fullH * 4);
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++) {
            const uint8_t* from = &pixels[((size_t)y * W + x) * 4];
            uint8_t*       to   = &dark[((size_t)(y + side - down) * fullW + x + side) * 4];
            for (int i = 0; i < 4; i++)
                to[i] = std::min(255, from[i] + (to[i] * (255 - from[3]) + 127) / 255);
        }
    std::ofstream out(file, std::ios::binary | std::ios::trunc);
    out << fullW << ' ' << fullH << '\n';
    out.write((const char*)dark.data(), dark.size());
    out.close();
    return out ? "ok" : "can't write " + file;
}

void Animations::init(HANDLE handle) {
    g_genie = makeShared<Config::Values::CBoolValue>("plugin:liquidnix:genie", "Windows are minimised with the genie effect; off: the scale effect", true);
    g_still = makeShared<Config::Values::CFloatValue>("plugin:liquidnix:animation_still", "For tests: every animation stays at this progress, 0 to 1", -1.F);
    HyprlandAPI::addConfigValueV2(handle, g_genie);
    HyprlandAPI::addConfigValueV2(handle, g_still);
    for (const auto& f : HyprlandAPI::findFunctionsByName(handle, "setWindowFullscreenModeInternal"))
        if (f.demangled.starts_with("Fullscreen::CFullscreenController::"))
            g_mode = HyprlandAPI::createFunctionHook(handle, f.address, (void*)setMode);
    if (const char* path = getenv("LIQUIDNIX_TEST_FULL"))
        g_trace = fopen(path, "a");
    if (!g_mode || !g_mode->hook())
        Log::logger->log(Log::WARN, "[liquidnix] full screen and zoom keep Hyprland's own animation");
    auto& bus = Event::bus()->m_events;
    g_listeners.push_back(bus.window.open.listen([](PHLWINDOW w) {
        if (animated() && w && !w->backend().traits().overrideRedirect)
            w->effects().transformers()->emplace<COpening>(w);
    }));
    g_listeners.push_back(bus.window.close.listen([](PHLWINDOW w) {
        if (animated() && visible(w) && !w->backend().traits().overrideRedirect)
            add({.kind = CLOSING, .picture = take(w), .window = boxOf(w), .style = MacShadow::style(Desktop::focusState()->window() == w, g_dark)});
    }));
}

void Animations::release(HANDLE handle) {
    if (g_mode)
        HyprlandAPI::removeFunctionHook(handle, g_mode);
    g_mode = nullptr;
    g_listeners.clear();
    untime(true);
    if (g_trace)
        fclose(g_trace);
    g_trace = nullptr;
    for (auto& g : g_ghosts)
        finish(g);
    g_ghosts.clear();
    g_tiles.clear();
    g_pictures.clear();
    for (const auto& w : Desktop::windowState()->windows()) { // their code goes away with the plugin
        if (auto* o = w->effects().transformers()->get<COpening>())
            o->stop();
        w->effects().transformers()->removeInactive();
    }
    g_pHyprRenderer->context().m_pass.removeAllOfType("CMacPictureElement");
    if (auto gl = g_pHyprRenderer->glBackend())
        gl->makeEGLCurrent();
    glDeleteProgram(g_program);
    glDeleteVertexArrays(1, &g_vao);
    g_program = g_vao = 0;
}
