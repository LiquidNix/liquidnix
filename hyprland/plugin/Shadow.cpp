#include <hyprland/src/plugins/PluginAPI.hpp>
#include "Shadow.hpp"
#include "TitleBar.hpp"
#include "Corner.hpp"
#include "RoundShadow.hpp"
#include "Gl.hpp"

#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/desktop/rule/windowRule/WindowRuleApplicator.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/pass/RectPassElement.hpp>
#include <hyprland/src/render/decorations/DecorationPositioner.hpp>
#include <algorithm>

namespace {
    constexpr int REACH = 80; // 4 sigma of the largest shadow
    bool          g_dark = true, g_failed = false, g_frame = false, g_leftOut = false;
    PHLWINDOWREF  g_tinted;
    GLuint        g_program = 0;

    // The rim is UberShader::sdf_rim of QuartzCore. The shadow of a window that is large enough is roundShadow. For a small one macOS blurs a picture
    // of the shape; here the Gaussian is integrated over the window row by row, as it is for Hyprland's own corners.
    const char SHADOW[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER MACOS_ROUND_SHADOW R"(
uniform float uCorner;      // radius of a real macOS corner, 0 for Hyprland's own shape
uniform vec4 uWindow;      // x, y, w, h in px, y down
uniform float uRadius, uPower, uSigma, uOffset, uDensity, uRim, uLine, uAlpha;
uniform float uCut[5], uReach, uScale, uPixel;   // roundShadow; width of the rim in px
uniform bool uInside, uSoft;
out vec4 color;
float cdf(float z) {       // of the normal distribution. Abramowitz & Stegun 7.1.26
    float x = abs(z) * .70710678, t = 1. / (1. + .3275911 * x);
    float e = 1. - t * (.254829592 + t * (-.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * exp(-x * x);
    return .5 + .5 * sign(z) * e;
}
float inset(float y) {     // of the rounded corner in the row at y
    if (uCorner > 0.) {
        float reach = min(1.528665 * uCorner, min(uWindow.z, uWindow.w) * .5), from = 0., to = reach;
        for (int i = 0; i < 8 && min(y, uWindow.w - y) < reach; i++) {
            float x = .5 * (from + to);
            if (corner(vec2(x, y), uWindow.zw, uCorner) > 0.) from = x; else to = x;
        }
        return min(y, uWindow.w - y) < reach ? .5 * (from + to) : 0.;
    }
    float v = uRadius - min(y, uWindow.w - y);
    return v > 0. ? uRadius - pow(max(0., pow(uRadius, uPower) - pow(v, uPower)), 1. / uPower) : 0.;
}
void main() {
    vec2 p = gl_FragCoord.xy - uWindow.xy, h = uWindow.zw * .5, q = abs(p - h) - h + uRadius;
    float d = max(q.x, q.y) - uRadius, a = 0.;
    if (uCorner > 0.)
        d = corner(p, uWindow.zw, uCorner);
    else if (min(q.x, q.y) > 0.) {   // the corner is Hyprland's superellipse; divided by the gradient this is a distance in px
        float n = pow(pow(q.x, uPower) + pow(q.y, uPower), 1. / uPower);
        d = (n - uRadius) / length(pow(q / n, vec2(uPower - 1.)));
    }
    if (uInside) {
        color = vec4(uLine * uAlpha * clamp(d + 1.5, 0., 1.) * clamp(.5 - d, 0., 1.));
        return;
    }
    if (uCorner > 0. && min(uWindow.z, uWindow.w) > 2. * uReach) {
        a = roundShadow(p - vec2(0, uOffset), uWindow.zw, uCut, uReach, uScale);
    } else {
        const int N = 40;
        float from = max(0., p.y - uOffset - 4. * uSigma), to = min(uWindow.w, p.y - uOffset + 4. * uSigma), last = cdf((from - p.y + uOffset) / uSigma);
        for (int i = 0; i < N && to > from; i++) {
            float y0 = mix(from, to, float(i) / float(N)), y1 = mix(from, to, float(i + 1) / float(N)), c = cdf((y1 - p.y + uOffset) / uSigma), e = inset(.5 * (y0 + y1));
            a += (c - last) * (cdf((p.x - e) / uSigma) - cdf((p.x - uWindow.z + e) / uSigma));
            last = c;
        }
    }
    a *= uDensity;
    a = (1. - (1. - a) * (1. - uRim * rim(d, uPixel, uSoft))) * clamp(d + .5, 0., 1.);      // nothing under the window
    color = vec4(0, 0, 0, a * uAlpha);
})";

    struct Data {
        CBox             box; // monitor-local px
        float            radius = 0, power = 2, scale = 1, alpha = 1, corner = 16;
        bool             inside = false, frame = false;
        MacShadow::Style style;
    };

    class CMacShadowElement : public IPassElement {
      public:
        CMacShadowElement(const Data& data) : m_data(data) {}

        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            const auto monitor = ctx.m_data.pMonitor.lock();
            if (!monitor)
                return {};
            const Gl::StateGuard state;
            CBox box = m_data.box; // moved while a window is drawn into a picture of its own
            ctx.m_data.renderModif.applyToBox(box);
            paint(m_data, box, ctx.m_data.fbSize.x > 0 ? ctx.m_data.fbSize : monitor->m_transformedSize, ctx.m_data.damage);
            return {};
        }
        // Into the framebuffer that is bound.
        static void paint(const Data& m_data, const CBox& box, const Vector2D& size, const CRegion& damage) {
            if (g_failed)
                return;
            if (!g_program) {
                try {
                    g_program = Gl::compile(SHADOW, sizeof(SHADOW) - 1);
                    glGenVertexArrays(1, &g_vao);
                } catch (const std::exception& e) {
                    g_failed = true;
                    Log::logger->log(Log::ERR, "[liquidnix] shadow {}", e.what());
                    return;
                }
            }
            glUseProgram(g_program);
            glBindVertexArray(g_vao);
            glViewport(0, 0, size.x, size.y);
            const auto  at = [](const char* n) { return glGetUniformLocation(g_program, n); };
            const auto& s  = m_data.style;
            glUniform4f(at("uWindow"), box.x, box.y, box.w, box.h);
            glUniform1f(at("uRadius"), m_data.radius);
            glUniform1f(at("uPower"), m_data.power);
            glUniform1f(at("uCorner"), m_data.frame ? std::min<float>(m_data.corner * m_data.scale, std::min(box.w, box.h) / 2) : 0);
            glUniform1f(at("uLine"), s.line);
            glUniform1i(at("uInside"), m_data.inside);
            glUniform1f(at("uSigma"), s.sigma * m_data.scale);
            glUniform1f(at("uOffset"), s.offset * m_data.scale);
            glUniform1f(at("uDensity"), s.density);
            glUniform1f(at("uRim"), s.rim);
            glUniform1i(at("uSoft"), s.soft);
            glUniform1f(at("uPixel"), 1); // SkyLight: (RimRadius - 1) / scale, so one pixel of any display
            const auto round = RoundShadow::shape(m_data.corner * m_data.scale, s.sigma * m_data.scale);
            glUniform1fv(at("uCut"), 5, round.cut.data());
            glUniform1f(at("uReach"), round.reach);
            glUniform1f(at("uScale"), round.scale);
            glUniform1f(at("uAlpha"), m_data.alpha);
            glEnable(GL_BLEND);
            glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            glEnable(GL_SCISSOR_TEST);
            const auto region = damage.copy().intersect(reach(m_data, box));
            for (const auto& r : region.getRects()) {
                glScissor(r.x1, r.y1, r.x2 - r.x1, r.y2 - r.y1);
                Gl::triangle();
            }
        }
        bool             needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool             needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        const char*      passName() override { return "CMacShadowElement"; }
        ePassElementType type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return reach(m_data, m_data.box).scale(1.F / m_data.scale); }

        static void release() {
            glDeleteProgram(g_program);
            glDeleteVertexArrays(1, &g_vao);
            g_program = g_vao = 0;
        }

      private:
        static CBox   reach(const Data& m_data, const CBox& box) { return m_data.inside ? box : box.copy().expand((REACH + m_data.style.offset) * m_data.scale); }
        Data          m_data;
        static GLuint g_vao;
    };
    GLuint CMacShadowElement::g_vao = 0;

    class CMacShadow : public IHyprWindowDecoration {
      public:
        CMacShadow(PHLWINDOW window, bool inside) : IHyprWindowDecoration(window), m_window(window), m_inside(inside) {}

        SDecorationPositioningInfo getPositioningInfo() override {
            SDecorationPositioningInfo info;
            info.policy         = DECORATION_POSITION_ABSOLUTE;
            info.edges          = DECORATION_EDGE_TOP | DECORATION_EDGE_BOTTOM | DECORATION_EDGE_LEFT | DECORATION_EDGE_RIGHT;
            if (!m_inside)
                info.desiredExtents = {{REACH, REACH}, {REACH, REACH + 18}};
            return info;
        }
        void             onPositioningReply(const SDecorationPositioningReply&) override {}
        eDecorationType  getDecorationType() override { return DECORATION_CUSTOM; }
        eDecorationLayer getDecorationLayer() override { return m_inside ? DECORATION_LAYER_OVER : DECORATION_LAYER_BOTTOM; }
        uint64_t         getDecorationFlags() override { return DECORATION_NON_SOLID; }
        std::string      getDisplayName() override { return m_inside ? "macOS edge line" : "macOS shadow"; }
        void             updateWindow(PHLWINDOW) override {}
        void             damageEntire() override {
            if (const auto w = m_window.lock())
                g_pHyprRenderer->damageBox(w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT).expand(REACH + 18));
        }

        void draw(Render::CRenderContext& ctx, PHLMONITOR monitor, float const& a, const Render::SWindowRenderPresentation& presentation) override {
            const auto w = m_window.lock();
            if (w && monitor && m_inside && g_tinted == w) {
                // screencapture, 100045aa7: AppleHighlightColor at a half, or its own blue. A rectangle at the window's place in the pile, so windows in front cover it.
                CRectPassElement::SRectData data;
                data.box   = g_pDecorationPositioner->getBoxWithIncludedDecos(w).translate(presentation.workspaceOffset + presentation.floatingOffset - monitor->m_position).scale(monitor->m_scale).round();
                data.color = CHyprColor(.5294F, .7255F, .9059F, .5F);
                Render::IHyprRenderer::addPassElement(ctx, makeUnique<CRectPassElement>(data));
            }
            if (!w || !monitor || a <= 0 || !w->m_ruleApplicator->decorate().valueOrDefault() || w->m_ruleApplicator->noShadow().valueOrDefault())
                return;
            if (g_leftOut && !m_inside)
                return;
            Data d;
            d.box = g_pDecorationPositioner->getBoxWithIncludedDecos(w);
            d.box.translate(presentation.workspaceOffset + presentation.floatingOffset - monitor->m_position).scale(monitor->m_scale).round();
            if (d.box.w < 1 || d.box.h < 1)
                return;
            d.scale  = monitor->m_scale;
            d.radius = std::min<float>(w->presentation().rounding() * d.scale, std::min(d.box.w, d.box.h) / 2);
            d.power  = w->presentation().roundingPower();
            d.alpha  = a;
            d.frame  = g_frame;
            d.corner = TitleBar::radius(w);
            d.inside = m_inside;
            d.style  = MacShadow::style(Desktop::focusState()->window() == w, g_dark);
            Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacShadowElement>(d));
        }

      private:
        PHLWINDOWREF m_window;
        bool         m_inside;
    };

    std::vector<CMacShadow*> find(const PHLWINDOW& window) {
        std::vector<CMacShadow*> found;
        if (window)
            for (const auto& d : window->presentation().decorations())
                if (d->getDisplayName().starts_with("macOS "))
                    found.push_back(static_cast<CMacShadow*>(d.get()));
        return found;
    }
}

// SkyLight's shadow of a titled window. It halves the opacity of a soft rim (0x7ff809319010).
MacShadow::Style MacShadow::style(bool active, bool dark) {
    if (dark)
        return active ? Style{.7, 20, 18, .95, .2, false} : Style{.45, 12, 8, .85, .18, false};
    return active ? Style{.4, 20, 18, .5 * .6, .1, true} : Style{.25, 12, 8, .5 * .55, .1, true};
}

MacShadow::Style MacShadow::menuStyle(bool dark) {
    return dark ? Style{.3, 8, 4, .85, .2, false} : Style{.25, 8, 4, .5 * .55, .1, true};
}

void MacShadow::attach(HANDLE handle, PHLWINDOW window) {
    if (window && find(window).empty())
        for (const bool inside : {false, true})
            HyprlandAPI::addWindowDecoration(handle, window, makeShared<CMacShadow>(window, inside));
}

void MacShadow::detachAll(HANDLE handle) {
    for (const auto& w : Desktop::windowState()->windows())
        for (auto* d : find(w)) {
            d->damageEntire();
            HyprlandAPI::removeWindowDecoration(handle, d);
        }
}

void MacShadow::damage(PHLWINDOW window) {
    for (auto* d : find(window))
        d->damageEntire();
}

void MacShadow::setDark(bool dark) {
    if (g_dark == dark)
        return;
    g_dark = dark;
    for (const auto& w : Desktop::windowState()->windows())
        damage(w);
}
void MacShadow::leaveOut(bool on) { g_leftOut = on; }

void MacShadow::tint(const PHLWINDOW& window) {
    const auto old = g_tinted.lock();
    if (old == window)
        return;
    g_tinted = window;
    for (const auto& w : {old, window})
        damage(w);
}

std::vector<uint8_t> MacShadow::picture(const PHLWINDOW& w, const CBox& box, const Vector2D& size, float scale) {
    std::vector<uint8_t> pixels((size_t)size.x * (size_t)size.y * 4);
    const Gl::StateGuard state;
    GLuint               texture = 0, fb = 0;
    glGenTextures(1, &texture);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, size.x, size.y);
    glGenFramebuffers(1, &fb);
    glBindFramebuffer(GL_FRAMEBUFFER, fb);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
    glClearColor(0, 0, 0, 0);
    glClear(GL_COLOR_BUFFER_BIT);
    Data d;
    d.box    = box;
    d.scale  = scale;
    d.radius = std::min<float>(w->presentation().rounding() * scale, std::min(box.w, box.h) / 2);
    d.power  = w->presentation().roundingPower();
    d.frame  = g_frame;
    d.corner = TitleBar::radius(w);
    d.style  = style(Desktop::focusState()->window() == w, g_dark);
    CMacShadowElement::paint(d, box, size, CRegion{0, 0, size.x, size.y});
    glPixelStorei(GL_PACK_ALIGNMENT, 4);
    glReadPixels(0, 0, size.x, size.y, GL_RGBA, GL_UNSIGNED_BYTE, pixels.data());
    glDeleteFramebuffers(1, &fb);
    glDeleteTextures(1, &texture);
    return pixels;
}

void MacShadow::setFrame(bool frame) { g_frame = frame; }
void MacShadow::release() { CMacShadowElement::release(); }
