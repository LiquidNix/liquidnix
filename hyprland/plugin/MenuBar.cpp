#include "MenuBar.hpp"
#include "BarPills.hpp"
#include "BarReveal.hpp"
#include "Corner.hpp"
#include "DesktopTint.hpp"
#include "Gl.hpp"
#include "Glass.hpp"

#include <hyprland/src/debug/log/Logger.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/pass/PassElement.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <algorithm>
#include <cmath>
#include <format>
#include <map>
#include <optional>

// All numbers are from SkyLight (macOS 26.7.4).
namespace {
    // Underbelly::Underbelly 0x7ff80951c54a: a window on top of the wallpaper, floor((1 - .915) H) high. Its gradient goes from nothing at .085 H below the top
    // of the display to everything at .005 H, with the timing cubic-bezier(.42, 0, .58, 1).
    constexpr float LOW = .915F, HIGH = .995F;
    // Its luminanceCurveMap for light text, composited with plusD, and for dark text with plusL (adjust_for_light_text 0x7ff80951d004).
    constexpr float LIGHT_TEXT[4] = {1.5446F, 1, .762864F, .69F}, DARK_TEXT[4] = {.45F, .4F, 0, 0};
    // BlurrySelectionPill::new_pill 0x7ff80951d104 and update 0x7ff809519be6: a copy of the wallpaper behind the bar, more colourful and blurred, below black that
    // darkens or white that lightens it; then CoreUI's pressed menu title, a plusL or plusD.
    constexpr float BLUR = 360;

    struct Bar {
        CBox box; // in the monitor
        bool light = true;
        bool operator==(const Bar& o) const { return box == o.box && light == o.light; }
    };
    struct Known {
        PHLMONITORREF monitor;
        Bar           bar;
    };
    std::map<std::string, Known> g_bars;
    bool                         g_failed = false;
    GLuint                       g_under = 0, g_pill = 0, g_vao = 0, g_copy = 0, g_framebuffer = 0;
    int                          g_width = 0, g_height = 0;

    // luminanceCurveMap: QuartzCore 0x7ff80d23a954 and 0x7ff80d23d586. A cubic Bezier over the luminance, without its colour (inputAmount 1).
    const char UNDER[] = R"(#version 320 es
precision highp float;
uniform sampler2D uBehind;
uniform vec4 uCurve;
uniform vec2 uRange;       // y of nothing, y of everything
uniform float uLight;
out vec4 color;
float ease(float x) {      // cubic-bezier(.41999, 0, .57999, 1)
    float t = x;
    for (int i = 0; i < 6; i++) {
        float u = 1. - t;
        t -= (3. * u * u * t * .41999 + 3. * u * t * t * .57999 + t * t * t - x) / (3. * u * u * .41999 + 6. * u * t * .16 + 3. * t * t * .42001);
    }
    return t * t * (3. - 2. * t);
}
void main() {
    vec3 c = texelFetch(uBehind, ivec2(gl_FragCoord.xy), 0).rgb;
    float x = dot(c, vec3(.2125, .7154, .0721)), a = ease(clamp((gl_FragCoord.y - uRange.x) / (uRange.y - uRange.x), 0., 1.));
    vec4 v = uCurve;
    float f = clamp((((v.w - v.x + 3. * (v.y - v.z)) * x + 3. * (v.x - 2. * v.y + v.z)) * x + 3. * (v.y - v.x)) * x + v.x, 0., 1.);
    color = vec4(clamp(c + (f - uLight) * a, 0., 1.), 1);
})";

    const char PILL[] = "#version 320 es\nprecision highp float;\n" MACOS_WIDE_CORNER R"(
uniform vec4 uRect;
uniform vec3 uColor[5];    // of the blurred wallpaper, from the left to the right edge
uniform float uRadius, uAlpha;
out vec4 color;
void main() {
    vec2 p = gl_FragCoord.xy - uRect.xy;
    float at = clamp(p.x / uRect.z, 0., 1.) * 4.;
    int i = min(int(at), 3);
    color = vec4(mix(uColor[i], uColor[i + 1], at - float(i)), 1) * clamp(.5 - glass(p, uRect.zw, uRadius), 0., 1.) * uAlpha;
})";

    bool ready() {
        if (g_failed || g_vao)
            return !g_failed;
        try {
            g_under = Gl::compile(UNDER, sizeof(UNDER) - 1);
            g_pill  = Gl::compile(PILL, sizeof(PILL) - 1);
            glGenVertexArrays(1, &g_vao);
            glGenTextures(1, &g_copy);
            glGenFramebuffers(1, &g_framebuffer);
        } catch (const std::exception& e) {
            g_failed = true;
            Log::logger->log(Log::ERR, "[liquidnix] menu bar {}", e.what());
        }
        return !g_failed;
    }

    std::optional<CBox> find(const PHLMONITOR& monitor, bool full) {
        if (const auto layer = MenuBar::layer(monitor); layer && layer->m_namespace == MenuBar::OWN) {
            if (!full && (!layer->alphaNonZero() || layer->isHiddenByFullscreen(monitor)))
                return {};
            return CBox{layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position, {layer->m_geometry.w, MenuBar::height(layer)}};
        }
        for (const int level : {2 /* top */, 1 /* bottom */, 3 /* overlay, for BarReveal */})
            for (const auto& ref : monitor->m_layerSurfaceLayers[level]) {
                const auto layer = ref.lock();
                const auto root  = layer && layer->m_namespace == "waybar" && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
                if (!root || !layer->mapped() || (!full && (!layer->alphaNonZero() || layer->isHiddenByFullscreen(monitor))))
                    continue;
                for (const auto& p : BarPills::find(root))
                    if (p.bar)
                        return CBox{layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position + Vector2D(p.x, p.y), {p.w, p.h}};
            }
        return {};
    }

    void damage(const PHLMONITOR& monitor) {
        g_pHyprRenderer->damageBox(CBox{monitor->m_position, {monitor->m_size.x, std::floor((1 - LOW) * monitor->m_size.y)}});
    }

    class CUnderbelly : public IPassElement {
      public:
        CUnderbelly(const Vector2D& size, float scale, bool light) : m_size(size), m_scale(scale), m_w(std::round(size.x * scale)), m_light(light) {}
        // Each pixel only needs what is below itself, so this works inside the damage, where the wallpaper has just been drawn.
        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            const auto monitor = ctx.m_data.pMonitor.lock();
            if (!monitor)
                return {};
            Gl::StateGuard state;
            if (!ready())
                return {};
            const int high = std::round(std::floor((1 - LOW) * m_size.y) * m_scale);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, g_copy);
            if (g_width != m_w || g_height != high) {
                glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, g_width = m_w, g_height = high, 0, GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            }
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, g_framebuffer);
            glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, g_copy, 0);
            glBindFramebuffer(GL_READ_FRAMEBUFFER, state.drawFramebuffer());
            glBlitFramebuffer(0, 0, m_w, high, 0, 0, m_w, high, GL_COLOR_BUFFER_BIT, GL_NEAREST);
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, state.drawFramebuffer());
            glUseProgram(g_under);
            glUniform1i(glGetUniformLocation(g_under, "uBehind"), 0);
            glUniform4fv(glGetUniformLocation(g_under, "uCurve"), 1, m_light ? LIGHT_TEXT : DARK_TEXT);
            glUniform2f(glGetUniformLocation(g_under, "uRange"), high, high - (HIGH - LOW) * m_size.y * m_scale);
            glUniform1f(glGetUniformLocation(g_under, "uLight"), m_light);
            glBindVertexArray(g_vao);
            glViewport(0, 0, monitor->m_transformedSize.x, monitor->m_transformedSize.y);
            glEnable(GL_SCISSOR_TEST);
            ctx.m_data.damage.copy().intersect(CBox{0, 0, (double)m_w, (double)high}).forEachRect([](const auto& r) {
                glScissor(r.x1, r.y1, r.x2 - r.x1, r.y2 - r.y1);
                Gl::triangle();
            });
            return {};
        }
        bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        bool                undiscardable(Render::CRenderContext&) override { return false; }
        const char*         passName() override { return "CMacMenuBarElement"; }
        ePassElementType    type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return CBox{0, 0, m_size.x, std::floor((1 - LOW) * m_size.y)}; }

      private:
        Vector2D m_size; // of the display in points
        float    m_scale;
        int      m_w;
        bool     m_light;
    };

    class CPill : public IPassElement {
      public:
        CPill(CBox box, float radius, float alpha, float scale, std::array<std::array<float, 3>, 5> colours) : m_box(box), m_radius(radius), m_alpha(alpha), m_scale(scale), m_colours(colours) {}
        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            const auto monitor = ctx.m_data.pMonitor.lock();
            if (!monitor)
                return {};
            Gl::StateGuard state;
            if (!ready())
                return {};
            glUseProgram(g_pill);
            glUniform4f(glGetUniformLocation(g_pill, "uRect"), m_box.x, m_box.y, m_box.w, m_box.h);
            glUniform3fv(glGetUniformLocation(g_pill, "uColor"), 5, m_colours[0].data());
            glUniform1f(glGetUniformLocation(g_pill, "uRadius"), m_radius);
            glUniform2f(glGetUniformLocation(g_pill, "uWide"), MacGlass::wide(m_box.w, m_radius), MacGlass::wide(m_box.h, m_radius));
            glUniform1f(glGetUniformLocation(g_pill, "uAlpha"), m_alpha);
            glBindVertexArray(g_vao);
            glViewport(0, 0, monitor->m_transformedSize.x, monitor->m_transformedSize.y);
            glEnable(GL_BLEND);
            glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            glEnable(GL_SCISSOR_TEST);
            ctx.m_data.damage.copy().intersect(m_box).forEachRect([](const auto& r) {
                glScissor(r.x1, r.y1, r.x2 - r.x1, r.y2 - r.y1);
                Gl::triangle();
            });
            return {};
        }
        bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        const char*         passName() override { return "CMacMenuBarElement"; }
        ePassElementType    type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return m_box.copy().scale(1. / m_scale); }

      private:
        CBox                                m_box; // pixels
        float                               m_radius, m_alpha, m_scale;
        std::array<std::array<float, 3>, 5> m_colours;
    };
}

PHLLS MenuBar::layer(const PHLMONITOR& monitor) {
    for (const std::string name : {OWN, "waybar"})
        for (const int level : {2 /* top */, 3 /* overlay, for BarReveal */})
            for (const auto& ref : monitor->m_layerSurfaceLayers[level])
                if (const auto l = ref.lock(); l && l->m_namespace == name && l->mapped() && l->m_layerSurface && (name == OWN || l->m_geometry.y < monitor->m_position.y + 1))
                    return l;
    return nullptr;
}

double MenuBar::height(const PHLLS& layer) {
    const int zone = layer->m_namespace == OWN && layer->m_layerSurface ? layer->m_layerSurface->m_current.exclusive : 0;
    return zone > 0 ? zone : layer->m_geometry.h;
}

void MenuBar::backdrop(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    const auto it  = g_bars.find(monitor->m_name);
    // Over a full-screen window the bar is black (BarReveal), so its text is light, and already so when it comes.
    const bool full = BarReveal::full(monitor);
    auto       box  = find(monitor, full);
    if (full && box)
        box->y = 0; // while it slides
    if (!box) {
        if (it != g_bars.end() && it->second.monitor == monitor) {
            g_bars.erase(it);
            damage(monitor);
        }
        return;
    }
    const Bar now = {*box, full || DesktopTint::dark(DesktopTint::below(box->copy().translate(monitor->m_position)))};
    if (it == g_bars.end() || it->second.monitor != monitor || it->second.bar != now) {
        g_bars[monitor->m_name] = {monitor, now};
        damage(monitor);
        IPC::Socket2::sock()->postEvent({"liquidnix", "ink"});
    }
    if (!full)
        Render::IHyprRenderer::addPassElement(ctx, makeUnique<CUnderbelly>(monitor->m_size.floor(), monitor->m_scale, now.light));
}

void MenuBar::pill(Render::CRenderContext& ctx, const PHLMONITOR& monitor, const MacGlass::Panel& box) {
    const auto it    = g_bars.find(monitor->m_name);
    const bool light = it == g_bars.end() || it->second.bar.light;
    const auto bar   = it == g_bars.end() ? CBox{0, 0, monitor->m_size.x, 30} : it->second.bar.box;
    const auto px    = MacGlass::scaled(box, monitor->m_scale);
    std::array<std::array<float, 3>, 5> colours;
    for (int i = 0; i < 5; i++) {
        colours[i] = DesktopTint::blurred(monitor, bar, box.x + box.w * i / 4, light ? 1.25F : 1.5F, BLUR);
        for (int c = 0; c < 3; c++) {
            float& v = colours[i][c];
            v = light ? v * (1 - .18F) + .149F : v * (1 - .35F) + .35F + (c ? .9F : .898F) - 1;
            v = std::clamp(v, 0.F, 1.F);
        }
    }
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CPill>(CBox{px.x, px.y, px.w, px.h}, px.radius, px.alpha, px.scale, colours));
}

std::string MenuBar::inks() {
    std::string all;
    for (const auto& [name, b] : g_bars)
        if (b.monitor)
            all += std::format("{} {}\n", name, b.bar.light ? "light" : "dark");
    return all;
}

template <typename F>
static std::string withBar(const std::string& name, F&& then) {
    for (const auto& monitor : State::monitorState()->monitors())
        for (const int level : {2, 3})
            for (const auto& ref : monitor->m_layerSurfaceLayers[level]) {
                const auto layer = ref.lock();
                const auto root  = layer && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
                if (monitor->m_name != name || !root || !layer->mapped() || layer->m_namespace != "waybar")
                    continue;
                g_pHyprRenderer->glBackend()->makeEGLCurrent();
                return then(root, layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position);
            }
    return "";
}

std::string MenuBar::item(const std::string& name, int x, int gap) {
    return withBar(name, [&](const SP<CWLSurfaceResource>& root, const Vector2D& at) {
        const auto found = BarPills::item(root, x - (int)at.x, gap);
        return found ? std::format("{} {} {} {}", (int)at.x + found->first, found->second, (int)at.y, (int)root->m_current.size.y) : "";
    });
}

std::string MenuBar::items(const std::string& name, int gap) {
    return withBar(name, [&](const SP<CWLSurfaceResource>& root, const Vector2D& at) {
        std::string all;
        for (const auto& [from, width] : BarPills::items(root, gap))
            all += std::format("{} {}\n", (int)at.x + from, width);
        return all;
    });
}

void MenuBar::release() {
    g_pHyprRenderer->context().m_pass.removeAllOfType("CMacMenuBarElement");
    for (const auto& [_, b] : g_bars)
        if (const auto m = b.monitor.lock())
            damage(m);
    g_bars.clear();
    glDeleteProgram(g_under);
    glDeleteProgram(g_pill);
    glDeleteVertexArrays(1, &g_vao);
    glDeleteTextures(1, &g_copy);
    glDeleteFramebuffers(1, &g_framebuffer);
    g_under = g_pill = g_vao = g_copy = g_framebuffer = 0;
    g_width = g_height = 0;
}
