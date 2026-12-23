#include "FirstPicture.hpp"

#include <aquamarine/buffer/Buffer.hpp>
#include <aquamarine/output/Output.hpp>
#include <drm_fourcc.h>
#include <hyprgraphics/image/Image.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/helpers/AnimatedVariable.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/plugins/HookSystem.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/Texture.hpp>
#include <hyprland/src/render/pass/TexPassElement.hpp>
#include <algorithm>
#include <chrono>
#include <cstring>
#include <filesystem>
#include <map>

// Hyprland switches a screen on with an empty picture, and then shows a plain colour until the wallpaper's program has started. Measured in a virtual
// machine: 0.25 s and 0.8 s.
namespace {
    using Clock = std::chrono::steady_clock;
    constexpr auto OVERLAP = std::chrono::seconds(1);  // the program's surface is there before its picture is
    constexpr auto LONGEST = std::chrono::seconds(10); // there may be no such program

    struct Screen {
        cairo_surface_t*                 picture = nullptr; // as large as the screen
        SP<Render::ITexture>             texture;
        std::optional<Clock::time_point> covered;
    };
    std::map<std::string, Screen>                   g_screens;
    UP<Hyprgraphics::CImage>                        g_image;
    Clock::time_point                               g_start;
    CFunctionHook*                                  g_hook = nullptr;
    CHyprSignalListener                             g_calm;
    bool                                            g_on   = false;

    using Attach = void (*)(Monitor::CMonitorState*);

    // The same part of it that awww shows: the middle, as large as covers the screen.
    cairo_surface_t* picture(const std::string& name, const Vector2D& size) {
        auto&     s = g_screens[name];
        const int w = size.x, h = size.y;
        if (s.picture && cairo_image_surface_get_width(s.picture) == w && cairo_image_surface_get_height(s.picture) == h)
            return s.picture;
        if (s.picture)
            cairo_surface_destroy(s.picture), s.picture = nullptr, s.texture.reset();
        if (w <= 0 || h <= 0)
            return nullptr;
        const auto   from = g_image->cairoSurface()->cairo();
        const double fw = cairo_image_surface_get_width(from), fh = cairo_image_surface_get_height(from), k = std::max(w / fw, h / fh);
        s.picture     = cairo_image_surface_create(CAIRO_FORMAT_RGB24, w, h);
        cairo_t* c    = cairo_create(s.picture);
        cairo_translate(c, (w - fw * k) / 2, (h - fh * k) / 2);
        cairo_scale(c, k, k);
        cairo_set_source_surface(c, from, 0, 0);
        cairo_pattern_set_filter(cairo_get_source(c), CAIRO_FILTER_GOOD);
        cairo_pattern_set_extend(cairo_get_source(c), CAIRO_EXTEND_PAD);
        cairo_paint(c);
        cairo_destroy(c);
        cairo_surface_flush(s.picture);
        return s.picture;
    }

    // Hyprland attaches an empty buffer here, for the commit that switches the screen on.
    void attach(Monitor::CMonitorState* self) {
        Monitor::CMonitor* m      = *reinterpret_cast<Monitor::CMonitor**>(self); // m_owner, its only member, is private
        const bool had   = m && m->m_output && m->m_output->state->state().buffer;
        ((Attach)g_hook->m_original)(self);
        if (!g_on || !m || had || !m->m_output || Clock::now() - g_start > LONGEST || m->m_transform != WL_OUTPUT_TRANSFORM_NORMAL)
            return;
        const auto buffer = m->m_output->state->state().buffer;
        const auto format = m->m_output->state->state().drmFormat;
        if (!buffer || (format != DRM_FORMAT_XRGB8888 && format != DRM_FORMAT_ARGB8888))
            return;
        const auto p = picture(m->m_output->name, buffer->size); // the monitor's own name and size aren't set yet
        if (!p)
            return;
        // GBM's buffers can be written although their caps() says 0 (Aquamarine 0.16.0)
        const auto [data, fourcc, size] = buffer->beginDataPtr(0);
        const size_t from = cairo_image_surface_get_stride(p), h = buffer->size.y, to = h ? size / h : 0, row = size_t(buffer->size.x) * 4;
        if (data && to >= row)
            for (size_t y = 0; y < h; y++)
                memcpy(data + y * to, cairo_image_surface_get_data(p) + y * from, row);
        if (!data)
            return Log::logger->log(Log::WARN, "[liquidnix] first picture: this buffer can't be written");
        buffer->endDataPtr();
        Log::logger->log(Log::INFO, "[liquidnix] first picture: the wallpaper");
    }

    void stop() {
        g_on = false;
        for (auto& [name, s] : g_screens)
            if (s.picture)
                cairo_surface_destroy(s.picture);
        g_screens.clear();
        g_image.reset();
    }
}

void FirstPicture::init(HANDLE handle) {
    if (!getenv("LIQUIDNIX_SESSION"))
        return;
    const char* state = getenv("XDG_STATE_HOME");
    const char* home   = getenv("HOME");
    std::error_code e;
    std::filesystem::path path = (state && *state ? std::filesystem::path(state) : std::filesystem::path(home ? home : "/") / ".local/state") / "liquidnix/wallpaper"; // a link that the shell keeps (wallpaper.rs)
    if (!std::filesystem::exists(path, e))
        path = "/usr/share/liquidnix/wallpaper";
    if (!std::filesystem::exists(path, e))
        return;
    g_image = makeUnique<Hyprgraphics::CImage>(std::filesystem::canonical(path, e).string());
    if (!g_image->success())
        return Log::logger->log(Log::ERR, "[liquidnix] first picture: {}", g_image->getError()), g_image.reset();
    g_start = Clock::now();
    g_on    = true;
    // Hyprland draws a new monitor's first pictures from twice their size, also with the animation "monitorAdded" switched off. The wallpaper must not jump.
    g_calm = Event::bus()->m_events.render.preChecks.listen([](PHLMONITOR m) {
        if (g_on && m && m->m_zoomAnimProgress && m->m_zoomAnimProgress->value() != 1.F)
            m->m_zoomAnimProgress->setValueAndWarp(1.F);
    });
    for (const auto& f : HyprlandAPI::findFunctionsByName(handle, "ensureBufferPresent"))
        if (f.demangled.contains("CMonitorState")) {
            g_hook = HyprlandAPI::createFunctionHook(handle, f.address, (void*)attach);
            g_hook->hook();
            break;
        }
}

void FirstPicture::draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    if (!g_on)
        return;
    const auto now = Clock::now();
    auto&      s   = g_screens[monitor->m_name];
    for (const auto& ref : monitor->m_layerSurfaceLayers[ZWLR_LAYER_SHELL_V1_LAYER_BACKGROUND])
        if (const auto l = ref.lock(); l && l->mapped() && !s.covered)
            s.covered = now;
    if (now - g_start > LONGEST || std::ranges::all_of(g_screens, [&](const auto& x) { return x.second.covered && now - *x.second.covered > OVERLAP; })) {
        stop();
        g_pHyprRenderer->damageMonitor(monitor);
        return;
    }
    if (const auto p = s.texture ? nullptr : picture(monitor->m_name, monitor->m_transformedSize))
        s.texture = g_pHyprRenderer->createTexture(p);
    if (!s.texture || (s.covered && now - *s.covered > OVERLAP))
        return;
    CTexPassElement::SRenderData data;
    data.tex = s.texture;
    data.box = {{}, monitor->m_transformedSize};
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CTexPassElement>(std::move(data)));
}

void FirstPicture::release(HANDLE handle) {
    if (g_hook)
        HyprlandAPI::removeFunctionHook(handle, g_hook), g_hook = nullptr;
    g_calm.reset();
    stop();
}
