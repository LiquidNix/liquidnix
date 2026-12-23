#include "DesktopTint.hpp"
#include "Gl.hpp"
#include <GLES2/gl2ext.h>

#include <hyprland/src/config/ConfigValue.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/render/Texture.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <vector>

// Read in SkyLight (macOS 26.7.4): desktop_window_effects_update 0x7ff809601dfc draws the desktop's window in sRGB, scales it to 1/8 with one bilinear
// sample per pixel and adds it up (MPSImageIntegral). _DesktopEffectsGetAverageColor 0x7ff809604288 and Payload::average_color 0x7ff809601658 take the
// average below a window from that table, for each desktop it is on, weighted by area. The scale .125 and the .1 s between updates are set in
// CGXWindow::evaluate_tag_bit_change (0x7ff80955c4a0).
namespace {
    constexpr float SCALE = .125F;
    constexpr int   BITS  = 6;
    constexpr auto  WAIT  = std::chrono::milliseconds(100);
    using Clock = std::chrono::steady_clock;

    struct Table {
        PHLMONITORREF                      monitor;
        std::vector<std::array<float, 3>>  sums; // up to and with each pixel
        std::vector<uintptr_t>             drawn; // what it was made from
        int                                w = 0, h = 0;
        Clock::time_point                  last;
    };
    std::vector<Table>      g_desktops;
    std::function<void()>   g_changed;
    CHyprSignalListener     g_stage;
    GLuint                  g_programs[2] = {0, 0}, g_vao = 0, g_texture = 0, g_framebuffer = 0;
    bool                    g_failed = false;

    const char HEAD[] = "#version 320 es\n#extension GL_OES_EGL_image_external_essl3 : enable\nprecision highp float;\n";
    const char BODY[] = R"(
uniform vec4 uBox;     // of the wallpaper, in pixels of the small picture
uniform bool uOpaque;
out vec4 color;
void main() {
    vec2 at = (gl_FragCoord.xy - uBox.xy) / uBox.zw;
    if (any(lessThan(at, vec2(0))) || any(greaterThan(at, vec2(1)))) discard;
    color = texture(uPicture, at);
    if (uOpaque) color.a = 1.;
})";

    std::vector<PHLLS> wallpapers(const PHLMONITOR& monitor) {
        std::vector<PHLLS> out;
        for (const auto& ref : monitor->m_layerSurfaceLayers[ZWLR_LAYER_SHELL_V1_LAYER_BACKGROUND])
            if (const auto l = ref.lock(); l && l->mapped() && l->m_layerSurface && l->m_layerSurface->m_surface.lock())
                if (const auto t = l->m_layerSurface->m_surface->m_current.texture; t && t->m_texID)
                    out.push_back(l);
        return out;
    }

    // How often a surface has got a new picture.
    struct Surface {
        WP<CWLSurfaceResource> surface;
        uintptr_t              count = 0;
        CHyprSignalListener    commit;
    };
    std::vector<std::unique_ptr<Surface>> g_surfaces;
    uintptr_t commits(const SP<CWLSurfaceResource>& surface) {
        std::erase_if(g_surfaces, [](const auto& s) { return !s->surface; });
        for (const auto& s : g_surfaces)
            if (s->surface == surface)
                return s->count;
        auto& s    = g_surfaces.emplace_back(std::make_unique<Surface>());
        s->surface = surface;
        s->commit  = surface->m_events.commit.listen([s = s.get()] { s->count++; });
        return 0;
    }

    void update(Table& d, const PHLMONITOR& monitor) {
        static const CConfigValue<Config::INTEGER> BACKGROUND("misc:background_color");
        const auto                                 now  = Clock::now();
        const auto                                 size = monitor->logicalBox();
        const auto                                 list = wallpapers(monitor);
        std::vector<uintptr_t>                     from = {(uintptr_t)*BACKGROUND, (uintptr_t)size.w, (uintptr_t)size.h};
        for (const auto& l : list)
            from.insert(from.end(), {(uintptr_t)l.get(), (uintptr_t)l->m_layerSurface->m_surface->m_current.texture.get(), commits(l->m_layerSurface->m_surface.lock())});
        if (from == d.drawn || g_failed || (!d.sums.empty() && now - d.last < WAIT))
            return;
        Gl::StateGuard state;
        try {
            if (!g_vao) {
                const std::string flat = std::string(HEAD) + "uniform sampler2D uPicture;" + BODY, external = std::string(HEAD) + "uniform samplerExternalOES uPicture;" + BODY;
                g_programs[0] = Gl::compile(flat.data(), flat.size());
                g_programs[1] = Gl::compile(external.data(), external.size());
                glGenVertexArrays(1, &g_vao);
                glGenTextures(1, &g_texture);
                glGenFramebuffers(1, &g_framebuffer);
            }
        } catch (const std::exception& e) {
            g_failed = true;
            Log::logger->log(Log::ERR, "[liquidnix] desktop tint {}", e.what());
            return;
        }
        d.w = std::max(1., std::ceil(size.w * SCALE)), d.h = std::max(1., std::ceil(size.h * SCALE));
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, g_texture);
        glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, d.w, d.h, 0, GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
        glBindFramebuffer(GL_FRAMEBUFFER, g_framebuffer);
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, g_texture, 0);
        glViewport(0, 0, d.w, d.h);
        const uint32_t grey = *BACKGROUND;
        glClearColor((grey >> 16 & 255) / 255.F, (grey >> 8 & 255) / 255.F, (grey & 255) / 255.F, 1);
        glClear(GL_COLOR_BUFFER_BIT);
        glEnable(GL_BLEND);
        glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
        glBindVertexArray(g_vao);
        for (const auto& l : list) {
            const auto   texture  = l->m_layerSurface->m_surface->m_current.texture;
            const bool   external = texture->m_type == Render::TEXTURE_EXTERNAL;
            const GLenum target   = external ? GL_TEXTURE_EXTERNAL_OES : GL_TEXTURE_2D;
            const auto   box      = l->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT).translate(-size.pos()).scale(SCALE);
            const GLuint program  = g_programs[external];
            GLint        filter = GL_LINEAR, before = 0;
            glGetIntegerv(external ? GL_TEXTURE_BINDING_EXTERNAL_OES : GL_TEXTURE_BINDING_2D, &before);
            glUseProgram(program);
            glBindTexture(target, texture->m_texID);
            glGetTexParameteriv(target, GL_TEXTURE_MIN_FILTER, &filter);
            glTexParameteri(target, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            glUniform1i(glGetUniformLocation(program, "uPicture"), 0);
            glUniform1i(glGetUniformLocation(program, "uOpaque"), texture->m_type == Render::TEXTURE_RGBX);
            glUniform4f(glGetUniformLocation(program, "uBox"), box.x, box.y, box.w, box.h);
            Gl::triangle();
            glTexParameteri(target, GL_TEXTURE_MIN_FILTER, filter);
            glBindTexture(target, before);
        }
        std::vector<unsigned char> pixels(4UL * d.w * d.h);
        GLint                      buffer = 0, alignment = 4, row = 0;
        glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &buffer);
        glGetIntegerv(GL_PACK_ALIGNMENT, &alignment);
        glGetIntegerv(GL_PACK_ROW_LENGTH, &row);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        glPixelStorei(GL_PACK_ALIGNMENT, 4);
        glPixelStorei(GL_PACK_ROW_LENGTH, 0);
        glReadPixels(0, 0, d.w, d.h, GL_RGBA, GL_UNSIGNED_BYTE, pixels.data());
        glPixelStorei(GL_PACK_ROW_LENGTH, row);
        glPixelStorei(GL_PACK_ALIGNMENT, alignment);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, buffer);
        d.sums.assign((size_t)d.w * d.h, {});
        for (int y = 0; y < d.h; y++) {
            std::array<float, 3> line = {};
            for (int x = 0; x < d.w; x++)
                for (int c = 0; c < 3; c++) {
                    line[c] += pixels[4 * (y * d.w + x) + c] / 255.F;
                    d.sums[y * d.w + x][c] = line[c] + (y ? d.sums[(y - 1) * d.w + x][c] : 0);
                }
        }
        d.drawn = std::move(from);
        d.last  = now;
    }

    Table& of(const PHLMONITOR& monitor) {
        std::erase_if(g_desktops, [](const auto& d) { return !d.monitor; });
        const auto it = std::ranges::find_if(g_desktops, [&](const auto& d) { return d.monitor == monitor; });
        return it != g_desktops.end() ? *it : g_desktops.emplace_back(Table{.monitor = monitor});
    }
}

std::array<float, 3> DesktopTint::below(const CBox& box) {
    std::array<float, 3> sum  = {};
    double               area = 0;
    for (const auto& monitor : State::monitorState()->monitors()) {
        const auto screen = monitor->logicalBox();
        const auto part   = box.intersection(screen).translate(-screen.pos());
        if (part.w <= 0 || part.h <= 0)
            continue;
        auto& d = of(monitor);
        update(d, monitor);
        if (d.sums.empty())
            continue;
        // As in average_color: whole pixels are added, but the sum is divided by the exact size. Away from the left edge that leaves one column out.
        const auto  w = (float)(part.w * SCALE), h = (float)(part.h * SCALE);
        const long  x0 = part.x * SCALE, y0 = part.y * SCALE, x1 = std::min<long>(x0 + (long)w - 1, d.w - 1), y1 = std::min<long>(y0 + (long)h - 1, d.h - 1);
        const auto  at = [&](long x, long y, int c) { return x < 0 || y < 0 ? 0.F : d.sums[y * d.w + x][c]; };
        const float share = part.w * part.h;
        for (int c = 0; c < 3; c++) {
            const long  left = x0 == 0 ? -1 : x0;
            const float v    = std::clamp((at(x1, y1, c) + at(left, y0 - 1, c) - at(x1, y0 - 1, c) - at(left, y1, c)) / (w * h), 0.F, 1.F);
            sum[c] += share * std::min(std::floor(v * (1 << BITS)), (1 << BITS) - 1.F) / ((1 << BITS) - 1.F);
        }
        area += share;
    }
    for (auto& v : sum)
        v = area > 0 ? v / area : 0;
    return sum;
}

std::array<float, 3> DesktopTint::blurred(const PHLMONITOR& monitor, const CBox& bar, float x, float saturation, float sigma) {
    auto& d = of(monitor);
    update(d, monitor);
    std::array<float, 3> sum = {};
    if (d.sums.empty())
        return sum;
    const int x0 = std::max<int>(0, bar.x * SCALE), y0 = std::max<int>(0, bar.y * SCALE), x1 = std::min<int>(d.w, std::ceil((bar.x + bar.w) * SCALE)),
              y1 = std::min<int>(d.h, std::ceil((bar.y + bar.h) * SCALE));
    const auto at = [&](int i, int j, int c) { return i < 0 || j < 0 ? 0.F : d.sums[j * d.w + i][c]; };
    double     total = 0;
    for (int j = y0; j < y1; j++) // the blur is far wider than the strip is high, so every row counts the same, the last one as far as it is in the strip
        for (int i = x0; i < x1; i++) {
            const float far = (i + .5F) / SCALE - x, share = std::min<float>(1, (bar.y + bar.h) * SCALE - j) * std::exp(-far * far / (2 * sigma * sigma));
            float       p[3], grey = 0;
            for (int c = 0; c < 3; c++) {
                p[c] = at(i, j, c) - at(i - 1, j, c) - at(i, j - 1, c) + at(i - 1, j - 1, c);
                grey += p[c] * std::array{.2126F, .7152F, .0722F}[c]; // _CAColorMatrixMakeSaturation 0x7ff80d22b0a1
            }
            for (int c = 0; c < 3; c++)
                sum[c] += share * std::clamp(grey + saturation * (p[c] - grey), 0.F, 1.F);
            total += share;
        }
    for (auto& v : sum)
        v = total > 0 ? v / total : 0;
    return sum;
}

bool DesktopTint::dark(const std::array<float, 3>& colour) {    // luminance_for_color 0x7ff809601a0a; .334 in _DesktopEffectsDesktopHasDarkBackgroundInRect
    const auto linear = [](double v) { return v <= .04045 ? v / 12.92 : std::pow((v + .055) / 1.055, 2.4); };
    return .2126 * linear(colour[0]) + .7152 * linear(colour[1]) + .0722 * linear(colour[2]) < .334;
}

void DesktopTint::init(std::function<void()> changed) {
    g_changed = std::move(changed);
    g_stage   = Event::bus()->m_events.render.stage.listen([](const Event::SRenderStageEvent& e) {
        if (e.stage != RENDER_PRE_WINDOWS || !g_changed)
            return;
        for (auto& d : g_desktops)
            if (const auto monitor = d.monitor.lock()) {
                const auto before = d.last;
                update(d, monitor);
                if (d.last != before)
                    g_changed();
            }
    });
}

void DesktopTint::release() {
    g_stage   = {};
    g_changed = {};
    g_desktops.clear();
    g_surfaces.clear();
    glDeleteProgram(g_programs[0]);
    glDeleteProgram(g_programs[1]);
    glDeleteVertexArrays(1, &g_vao);
    glDeleteTextures(1, &g_texture);
    glDeleteFramebuffers(1, &g_framebuffer);
    g_programs[0] = g_programs[1] = g_vao = g_texture = g_framebuffer = 0;
}
