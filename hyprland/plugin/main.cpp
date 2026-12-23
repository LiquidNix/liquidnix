// Hyprland plugin: macOS glass behind layer surfaces and the macOS window shadow. See ../README.md.
#include <span>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include "FirstPicture.hpp"
#include "KeepTop.hpp"
#include "AppMenus.hpp"
#include "BarPills.hpp"
#include "DesktopTint.hpp"
#include "Glass.hpp"
#include "Animations.hpp"
#include "BarReveal.hpp"
#include "MetaKeys.hpp"
#include "Shortcuts.hpp"
#include "TrayClicks.hpp"
#include "Workspaces.hpp"
#include "MenuBar.hpp"
#include "Minimize.hpp"
#include "MissionControl.hpp"
#include "Shadow.hpp"
#include "Spaces.hpp"
#include "TitleBar.hpp"

#include <hyprland/src/config/values/types/BoolValue.hpp>
#include <hyprland/src/config/values/types/StringValue.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>

#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/pass/PassElement.hpp>
#include <cstdio>
#include <cstdlib>

static HANDLE                              g_handle = nullptr;
static std::unique_ptr<MacGlass::Renderer> g_glass;
static SP<Config::Values::CBoolValue>      g_dark, g_shadow, g_titlebars, g_transparent;
static SP<Config::Values::CStringValue>    g_accent;
static PHLWINDOWREF                        g_focused;
static std::vector<CHyprSignalListener>    g_listeners;

// The numbers are the clients' (shell/src/overlay.rs).
// Shade: the dark area behind Control Center. Arrow: belongs to the panel before it. Tile: no glass, but the place of a minimised window in the Dock.
// Label: a Dock label with its point, whose middle takes the place of the radius. Subtract: a dot or the divider of the light Dock.
// Menu: regular glass in a window of its own, with a window's shadow. Bezel: the Dock's glass with a radius of its own (app switcher). Chosen: the selection in it.
// Title: no glass, the pill behind an open title of the menu bar.
// Row: the chosen row of the menu before it. RowOpen: the same while the pointer is in its submenu. Notice: a notification. Melt: the fields before it are one glass, and melt into each other from its radius on.
enum eRecipe { RECIPE_DOCK, RECIPE_REGULAR, RECIPE_CONTROL_CENTER, RECIPE_SHADE, RECIPE_ARROW, RECIPE_TILE, RECIPE_LABEL, RECIPE_SUBTRACT, RECIPE_MENU, RECIPE_FIELD, RECIPE_BEZEL, RECIPE_CHOSEN, RECIPE_NOTICE, RECIPE_MELT, RECIPE_ROW, RECIPE_ROW_OPEN, RECIPE_TITLE, RECIPE_KNOB, RECIPE_COUNT };

class CMacGlassElement : public IPassElement {
  public:
    CMacGlassElement(MacGlass::Panel panel, int recipe) : m_panel(std::move(panel)), m_recipe(recipe), m_shade(recipe == RECIPE_SHADE) {}

    std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
        const auto monitor = ctx.m_data.pMonitor.lock();
        if (!g_glass || !monitor)
            return {};
        const int  w = monitor->m_transformedSize.x, h = monitor->m_transformedSize.y;
        const auto panel = MacGlass::scaled(m_panel, monitor->m_scale);
        const auto error = m_recipe == RECIPE_CHOSEN ? g_glass->chosen(panel, w, h) : m_recipe == RECIPE_SUBTRACT ? g_glass->subtract(panel, w, h) : m_shade ? g_glass->shade(panel, w, h) : g_glass->draw(panel, w, h);
        if (error) {
            Log::logger->log(Log::ERR, "[liquidnix] glass {}", *error);
            HyprlandAPI::addNotification(g_handle, "[liquidnix] " + *error, CHyprColor{1.0, 0.3, 0.3, 1.0}, 8000);
        }
        return {};
    }
    bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
    bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
    // Outside the damaged area the framebuffer still holds the last frame, glass included. Reading that would feed the
    // glass into its own backdrop, so frames with glass are drawn completely.
    bool                requiresFullDamage(Render::CRenderContext&) override { return true; }
    bool                disableSimplification(Render::CRenderContext&) override { return true; }
    bool                undiscardable(Render::CRenderContext&) override { return true; }
    const char*         passName() override { return "CMacGlassElement"; }
    ePassElementType    type() override { return EK_CUSTOM; }
    std::optional<CBox> boundingBox(Render::CRenderContext&) override {
        const float REACH = m_shade ? 320 : 64; // shadow: 2 * 24 + 8, and the antialiased edge
        return CBox{m_panel.x - REACH, m_panel.y - REACH, m_panel.w + 2 * REACH, m_panel.h + 2 * REACH};
    }

  private:
    MacGlass::Panel m_panel; // in points
    int             m_recipe;
    bool            m_shade;
};

static float dockRadius(float height) { // bar height -> tile size -> radius, as the Dock has them
    const float tile = height > 62 ? height - 16 : height - 12;
    return tile > 127 ? 48 : tile > 63 ? 28 : tile > 47 ? 22 : tile > 31 ? 15 : 12;
}

using Panels = std::vector<std::pair<MacGlass::Panel, int>>;

static void addPanel(Render::CRenderContext& ctx, MacGlass::Panel p, int recipe) {
    const float deep = p.arrow == MacGlass::Arrow::Drawn ? MacGlass::MENU_ARROW : 0;
    const float s = p.arrowSide == MacGlass::Side::Bottom ? std::min(p.w, p.h + deep) : std::min(p.w + deep, p.h);
    const bool  dark = g_dark->value();
    p.window = recipe == RECIPE_MENU ? MacGlass::Window::Round : recipe == RECIPE_FIELD ? MacGlass::Window::Path : MacGlass::Window::None, p.dark = dark;
    p.inputs = recipe == RECIPE_MENU ? MacGlass::menuInputs(s, dark, p.arrow == MacGlass::Arrow::Drawn) : recipe == RECIPE_REGULAR || recipe == RECIPE_FIELD ? MacGlass::regularInputs(s, dark) : recipe == RECIPE_LABEL ? MacGlass::labelInputs(s, dark) : recipe == RECIPE_CONTROL_CENTER ? MacGlass::controlCenterInputs(s) : recipe == RECIPE_NOTICE ? MacGlass::noticeInputs(s, dark) : MacGlass::dockInputs(recipe == RECIPE_BEZEL ? p.h : std::min(p.w, p.h), dark); // a Dock at a side is as thick
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacGlassElement>(p, recipe));
}

// NotificationCenter's list is a _GlassEffectContainer with smoothness 0 (0x1001556e7). The shadow has the inputs of the largest shape.
static void addContainer(Render::CRenderContext& ctx, std::span<const std::pair<MacGlass::Panel, int>> panels) {
    MacGlass::Panel all = panels.front().first;
    float           x = all.x + all.w, y = all.y + all.h, area = 0;
    for (const auto& [p, _] : panels) {
        if (p.w * p.h > area)
            area = p.w * p.h, all.inputs = MacGlass::noticeInputs(std::min(p.w, p.h), g_dark->value());
        all.x = std::min(all.x, p.x), all.y = std::min(all.y, p.y), x = std::max(x, p.x + p.w), y = std::max(y, p.y + p.h);
        all.shapes.emplace_back(p.x, p.y, p.w, p.h, p.radius, p.alpha);
    }
    all.w = x - all.x, all.h = y - all.y, all.alpha = 1, all.part = MacGlass::Panel::Part::Shadow, all.dark = g_dark->value();
    Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacGlassElement>(all, RECIPE_NOTICE));
    for (auto [p, recipe] : panels) {
        p.part = MacGlass::Panel::Part::Face;
        addPanel(ctx, p, recipe);
    }
}

// The client marks its glass with subsurfaces: each one is a panel, with the size and place of the glass. They change together
// with the client's own picture, so the glass can't lag behind an animation. The size of a marker's buffer, which is never
// seen, says what glass it is: width - 1 = radius in quarter points, height - 1 = recipe. Taller buffers are pictures. The Dock's radius
// follows from its thickness.
static void findLayerGlass(Panels& all, const PHLMONITOR& monitor, const PHLLS& layer) {
    const auto root = layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
    if (!root || !layer->mapped() || !layer->alphaNonZero() || layer->isHiddenByFullscreen(monitor))
        return;
    const auto  origin = layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position;
    const float alpha  = layer->alpha()[Desktop::View::LS_ALPHA_FADE]->value();
    Panels      panels;
    using Animations::Side;
    const auto  space = root->m_current.size;
    const Side  side  = space.x >= space.y ? Side::Bottom : origin.x + space.x / 2 < monitor->m_size.x / 2 ? Side::Left : Side::Right; // of the Dock
    root->breadthfirst(
        [&](SP<CWLSurfaceResource> surface, const Vector2D& offset, void*) {
            const auto size = surface->m_current.size;
            const auto marker = surface->m_current.bufferSize;
            const int  recipe = marker.y - 1;
            if (surface == root || !surface->m_mapped || size.x < 1 || size.y < 1 || recipe < 0 || recipe >= RECIPE_COUNT || recipe == RECIPE_KNOB)
                return;
            if (recipe == RECIPE_TILE)
                return Animations::tile(monitor, marker.x - 1, CBox{origin + offset, size}, side);
            if (recipe == RECIPE_ARROW) {
                if (panels.empty() || panels.back().second != RECIPE_MENU)
                    return;
                auto& p = panels.back().first;
                p.arrow = MacGlass::Arrow::Drawn, p.arrowX = origin.x + offset.x + size.x / 2;
                if (size.y > size.x) // beside the menu
                    p.arrowSide = origin.x + offset.x < p.x ? MacGlass::Side::Left : MacGlass::Side::Right, p.arrowX = origin.y + offset.y + size.y / 2;
                return;
            }
            if (recipe == RECIPE_ROW || recipe == RECIPE_ROW_OPEN) {
                const CBox box = {origin.x + offset.x, origin.y + offset.y, size.x, size.y};
                if (!panels.empty() && panels.back().second == RECIPE_MENU)
                    panels.back().first.rows.emplace_back(box.x, box.y, box.w, box.h, recipe == RECIPE_ROW_OPEN,
                        recipe == RECIPE_ROW_OPEN ? DesktopTint::below(box.copy().translate(monitor->m_position)) : std::array<float, 3>{});
                return;
            }
            if (recipe == RECIPE_MELT) {
                MacGlass::Panel all;
                float           x = 0, y = 0;
                size_t          from = panels.size();
                while (from > 0 && panels[from - 1].second == RECIPE_FIELD)
                    from--;
                for (size_t i = from; i < panels.size(); i++) {
                    const auto& p = panels[i].first;
                    if (i == from)
                        all = p, x = p.x + p.w, y = p.y + p.h;
                    all.x = std::min(all.x, p.x), all.y = std::min(all.y, p.y), x = std::max(x, p.x + p.w), y = std::max(y, p.y + p.h);
                    all.shapes.emplace_back(p.x, p.y, p.w, p.h, p.radius, p.alpha);
                }
                if (panels.size() < from + 2)
                    return;
                all.w = x - all.x, all.h = y - all.y, all.spacing = (float)(marker.x - 1) / 4;
                panels.resize(from);
                panels.emplace_back(all, RECIPE_FIELD);
                return;
            }
            MacGlass::Panel p;
            p.x = origin.x + offset.x, p.y = origin.y + offset.y, p.w = size.x, p.h = size.y;
            p.radius = std::min({recipe == RECIPE_DOCK ? dockRadius(std::min(p.w, p.h)) : (float)(marker.x - 1) / 4, p.w / 2, p.h / 2});
            if (recipe == RECIPE_DOCK)
                MissionControl::dock(monitor, side == Side::Bottom ? p.h : 0, side == Side::Left ? p.w : 0, side == Side::Right ? p.w : 0);
            p.alpha  = alpha * (surface->m_current.viewport.hasSource ? surface->m_current.viewport.source.w : 1); // Marker::fade
            if (recipe == RECIPE_LABEL && marker.x == 1)
                p.radius = 13; // beside a Dock at a side: without a point
            else if (recipe == RECIPE_LABEL)
                p.radius = 13, p.arrow = MacGlass::Arrow::Joined, p.arrowX = p.x + (float)(marker.x - 1) / 4;
            panels.emplace_back(p, recipe);
        },
        nullptr);
    all.insert(all.end(), panels.begin(), panels.end());
}

// The knob of a slider or switch while it is held: the only glass above its client's picture, because the Mac's takes in the control below it. Its
// marker has whole points, and what is missing to its edges in quarters: 2 bits each for x, y, width and height, from the lowest.
static void addKnobs(Render::CRenderContext& ctx, const SP<CWLSurfaceResource>& root, const Vector2D& origin, float alpha) {
    root->breadthfirst(
        [&](SP<CWLSurfaceResource> surface, const Vector2D& offset, void*) {
            const auto size = surface->m_current.size;
            const auto marker = surface->m_current.bufferSize;
            if (surface == root || !surface->m_mapped || size.x < 1 || size.y < 1 || (int)marker.y - 1 != RECIPE_KNOB)
                return;
            const int       more = marker.x - 1;
            const auto      part = [more](int i) { return (float)(more >> 2 * i & 3) / 4; };
            MacGlass::Panel p;
            p.x = origin.x + offset.x + part(0), p.y = origin.y + offset.y + part(1), p.w = size.x + part(2), p.h = size.y + part(3);
            p.radius = std::min(p.w, p.h) / 2;
            p.alpha  = alpha * (surface->m_current.viewport.hasSource ? surface->m_current.viewport.source.w : 1); // Marker::fade
            p.inputs = MacGlass::knobInputs(std::min(p.w, p.h));
            Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacGlassElement>(p, RECIPE_KNOB));
        },
        nullptr);
}

static void addLayerKnobs(Render::CRenderContext& ctx, const PHLMONITOR& monitor) {
    for (const int level : {2 /* top */, 3 /* overlay */})
        for (const auto& ref : monitor->m_layerSurfaceLayers[level]) {
            const auto layer = ref.lock();
            const auto root  = layer && layer->m_namespace.starts_with("liquidnix-") && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
            if (root && layer->mapped() && layer->alphaNonZero() && !layer->isHiddenByFullscreen(monitor))
                addKnobs(ctx, root, layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position, layer->alpha()[Desktop::View::LS_ALPHA_FADE]->value());
        }
}

static void addWindowKnobs(Render::CRenderContext& ctx, const PHLMONITOR& monitor, const PHLWINDOW& window) {
    const auto root = window && window->metadata().appID().starts_with("liquidnix-") && window->wlSurface() ? window->wlSurface()->resource() : nullptr;
    if (root)
        addKnobs(ctx, root, window->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position, 1);
}

// Waybar can't make subsurfaces: its glass is found in its picture (BarPills.hpp).
static void findBarGlass(Panels& all, const PHLMONITOR& monitor, const PHLLS& layer) {
    const auto root = layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
    if (!root || !layer->mapped() || !layer->alphaNonZero() || layer->isHiddenByFullscreen(monitor))
        return;
    const auto origin = layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT) - monitor->m_position;
    const bool own = layer->m_namespace == MenuBar::OWN;
    const auto pills = own ? std::vector<BarPills::Pill>{} : BarPills::find(root);
    if (const auto h = Workspaces::at(root, monitor, own)) {
        const float     fade = layer->alpha()[Desktop::View::LS_ALPHA_FADE]->value();
        MacGlass::Panel p;
        p.x = std::round(origin.x) + h->box.x, p.y = std::round(origin.y) + h->box.y, p.w = h->box.w, p.h = h->box.h;
        p.radius = std::min(p.w, p.h) / 2;
        p.alpha  = fade * h->glass;
        p.free   = h->glass > 0;
        if (h->glass > .004F)
            all.emplace_back(p, RECIPE_REGULAR);
        p.alpha = fade * (1 - h->glass);
        if (h->glass < .996F)
            all.emplace_back(p, RECIPE_TITLE);
    }
    for (const auto& pill : pills) {
        if (pill.bar)
            continue;
        MacGlass::Panel p;
        p.x = std::round(origin.x) + pill.x, p.y = std::round(origin.y) + pill.y, p.w = pill.w, p.h = pill.h;
        p.radius = pill.radius;
        p.alpha  = layer->alpha()[Desktop::View::LS_ALPHA_FADE]->value();
        all.emplace_back(p, RECIPE_REGULAR);
    }
}

// `hyprctl eval` changes values without a reload event. The Dock draws some things differently on light glass.
static void tellLook() {
    MacGlass::setAccent(g_accent->value());
    static bool dark = true, glass = true;
    if (g_dark->value() != dark || g_transparent->value() != glass)
        dark = g_dark->value(), glass = g_transparent->value(), IPC::Socket2::sock()->postEvent({"liquidnix", "look"});
}

static bool plain(const PHLMONITOR& monitor) { return g_transparent->value() && monitor->m_transform == WL_OUTPUT_TRANSFORM_NORMAL && !monitor->inHDR(); }

static void onStage(const Event::SRenderStageEvent& e) {
    if (e.stage == RENDER_PRE)
    {
        tellLook();
        MacShadow::setDark(g_dark->value());
        TitleBar::setDark(g_dark->value());
        if (e.monitor)
            MissionControl::frame(e.monitor), BarReveal::frame(e.monitor);
    }
    if (e.stage == RENDER_POST && e.monitor)
        Animations::next(e.monitor), MissionControl::next(e.monitor), BarReveal::next(e.monitor);
    if (e.stage == RENDER_PRE_WINDOW && e.context && e.monitor)
        MissionControl::ring(e.context->get(), e.monitor, e.context->get().m_data.currentWindow.lock());
    if (e.stage == RENDER_POST_WINDOW && e.context && e.monitor && plain(e.monitor))
        addWindowKnobs(e.context->get(), e.monitor, e.context->get().m_data.currentWindow.lock());
    if (e.stage == RENDER_LAST_MOMENT && e.context && e.monitor && plain(e.monitor))
        addLayerKnobs(e.context->get(), e.monitor);
    if (e.stage == RENDER_POST_WALLPAPER && e.context && e.monitor)
        FirstPicture::draw(e.context->get(), e.monitor);
    if (e.stage == RENDER_POST_WALLPAPER && e.context && e.monitor && plain(e.monitor))
        MenuBar::backdrop(e.context->get(), e.monitor);
    if (e.stage != RENDER_POST_WINDOWS || !e.context || !e.monitor)
        return;
    auto& ctx = e.context->get();
    Panels panels;
    if (!plain(e.monitor)) { // turned or in HDR, the recipe is for sRGB values: the shell draws solid backgrounds. Minimised windows do work
        for (const auto& ref : e.monitor->m_layerSurfaceLayers[2 /* top */])
            if (const auto layer = ref.lock(); layer && layer->m_namespace == "liquidnix-dock")
                findLayerGlass(panels, e.monitor, layer);
        Animations::draw(ctx, e.monitor);
        Animations::drawTiles(ctx, e.monitor);
        return;
    }
    BarReveal::draw(ctx, e.monitor);
    for (const int level : {2 /* top */, 3 /* overlay */})
        for (const auto& ref : e.monitor->m_layerSurfaceLayers[level])
            if (const auto layer = ref.lock(); layer && layer->m_namespace.starts_with("liquidnix-") && layer->m_namespace != MenuBar::OWN)
                findLayerGlass(panels, e.monitor, layer);
            else if (layer && (layer->m_namespace == "waybar" || layer->m_namespace == MenuBar::OWN))
                findBarGlass(panels, e.monitor, layer);
    Animations::draw(ctx, e.monitor);
    MissionControl::title(ctx, e.monitor, [&](const MacGlass::Panel& p) { Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacGlassElement>(p, RECIPE_REGULAR)); });
    for (size_t i = 0; i < panels.size(); i++) {
        const auto& [panel, recipe] = panels[i];
        if (recipe == RECIPE_TITLE) {
            MenuBar::pill(ctx, e.monitor, panel);
            continue;
        }
        if (recipe != RECIPE_NOTICE) {
            addPanel(ctx, panel, recipe);
            continue;
        }
        const size_t from = i;
        while (i + 1 < panels.size() && panels[i + 1].second == RECIPE_NOTICE)
            i++;
        addContainer(ctx, std::span(panels).subspan(from, i + 1 - from));
    }
    Animations::drawTiles(ctx, e.monitor);
    static const char* TEST = getenv("LIQUIDNIX_TEST_PANEL"); // x,y,w,h,radius,recipe;...: for test/compare_glass.py. An arrow's x is its middle
    int                recipe = 0, used = 0;
    MacGlass::Panel    p;
    Panels             tests;
    for (const char* t = TEST; t && sscanf(t, "%f,%f,%f,%f,%f,%d%n", &p.x, &p.y, &p.w, &p.h, &p.radius, &recipe, &used) == 6; t += used + (t[used] == ';'))
        if (recipe == RECIPE_ARROW && !tests.empty())
            tests.back().first.arrow = MacGlass::Arrow::Drawn, tests.back().first.arrowX = p.x;
        else
            tests.emplace_back(p, recipe);
    for (const auto& [panel, kind] : tests)
        addPanel(ctx, panel, kind);
}

static bool g_applied = false; // whether title bars were on in applyConfig

static void applyConfig() {
    g_applied = g_titlebars->value();
    MacShadow::detachAll(g_handle);
    TitleBar::detachAll(g_handle);
    // The frame first: the line inside its edge is drawn over it.
    MacShadow::setFrame(g_titlebars->value());
    if (g_titlebars->value())
        for (const auto& w : Desktop::windowState()->windows())
            TitleBar::attach(g_handle, w);
    if (g_shadow->value())
        for (const auto& w : Desktop::windowState()->windows())
            if (w && w->mapped())
                MacShadow::attach(g_handle, w);
    for (const auto& w : Desktop::windowState()->windows())
        MacShadow::damage(w);
}

APICALL EXPORT std::string PLUGIN_API_VERSION() { return HYPRLAND_API_VERSION; }

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    g_handle = handle;
    if (std::string{__hyprland_api_get_hash()} != __hyprland_api_get_client_hash())
        throw std::runtime_error("[liquidnix] built for another Hyprland version: run make again");
    g_dark   = makeShared<Config::Values::CBoolValue>("plugin:liquidnix:dark", "Dark appearance for glass and shadows", true);
    g_shadow = makeShared<Config::Values::CBoolValue>("plugin:liquidnix:shadow", "Draw the macOS window shadow", true);
    HyprlandAPI::addConfigValueV2(g_handle, g_dark);
    g_titlebars = makeShared<Config::Values::CBoolValue>("plugin:liquidnix:titlebars", "Title bars with the three buttons, and macOS window corners", false);
    HyprlandAPI::addConfigValueV2(g_handle, g_shadow);
    g_transparent = makeShared<Config::Values::CBoolValue>("plugin:liquidnix:glass", "Glass; off: the shell draws solid backgrounds", true);
    HyprlandAPI::addConfigValueV2(g_handle, g_transparent);
    g_accent = makeShared<Config::Values::CStringValue>("plugin:liquidnix:accent", "Accent colour: blue, purple, pink, red, orange, yellow, green or graphite", "blue");
    HyprlandAPI::addConfigValueV2(g_handle, g_accent);
    HyprlandAPI::addConfigValueV2(g_handle, g_titlebars);
    FirstPicture::init(g_handle);
    TitleBar::init(g_handle);
    Animations::init(g_handle);
    Minimize::init(g_handle);
    Spaces::init(g_handle);
    MissionControl::init(g_handle);
    BarReveal::init(g_handle);
    TrayClicks::init();
    MetaKeys::init(g_handle);
    KeepTop::init(g_handle);

    g_glass   = std::make_unique<MacGlass::Renderer>();
    if (const auto gl = g_pHyprRenderer->glBackend()) {
        gl->makeEGLCurrent();
        if (const auto error = g_glass->prepare())
            Log::logger->log(Log::ERR, "[liquidnix] glass error: {}", *error);
    }
    auto& bus = Event::bus()->m_events;
    g_listeners.push_back(bus.render.stage.listen([](const Event::SRenderStageEvent& e) { onStage(e); }));
    g_listeners.push_back(bus.window.open.listen([](PHLWINDOW w) {
        if (g_titlebars->value())
            TitleBar::attach(g_handle, w);
        if (g_shadow->value())
            MacShadow::attach(g_handle, w);
    }));
    g_listeners.push_back(bus.window.active.listen([](PHLWINDOW w, Desktop::eFocusReason why) {
        // Whoever gets the keyboard comes to the front, as on the Mac: Hyprland leaves a floating window behind those that cover it.
        // Not when the pointer only passes over it.
        if (g_titlebars->value() && w && w->mapped() && w->isFloating() && w != g_focused.lock() && !(why & Desktop::FOCUS_REASON_FFM))
            Desktop::windowState()->raise(w);
        MacShadow::damage(g_focused.lock());
        TitleBar::damage(g_focused.lock());
        g_focused = w;
        MacShadow::damage(w);
        TitleBar::damage(w);
    }));
    g_listeners.push_back(bus.config.reloaded.listen([] { applyConfig(); }));
    g_listeners.push_back(bus.tick.listen([] { // `hyprctl eval`, as above
        tellLook();
        if (g_titlebars->value() != g_applied)
            applyConfig();
    }));
    applyConfig();
    HyprlandAPI::reloadConfig(); // so that plugin values in the config are read
    Log::logger->log(Log::INFO, "[liquidnix] loaded");
    return {"liquidnix", "macOS glass and window shadows", "n-popescu", "0.1"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    g_listeners.clear();
    FirstPicture::release(g_handle);
    KeepTop::release(g_handle);
    MissionControl::release();
    Spaces::release(g_handle);
    Minimize::release(g_handle);
    Animations::release(g_handle);
    MacShadow::detachAll(g_handle);
    TitleBar::detachAll(g_handle);
    auto& pass = g_pHyprRenderer->context().m_pass;
    pass.removeAllOfType("CMacGlassElement");
    pass.removeAllOfType("CMacShadowElement");
    pass.removeAllOfType("CMacFrameElement");
    if (auto gl = g_pHyprRenderer->glBackend())
        gl->makeEGLCurrent();
    g_glass.reset();
    BarReveal::release();
    TrayClicks::release();
    Shortcuts::release();
    MetaKeys::release(g_handle);
    Workspaces::clear();
    BarPills::clear();
    MenuBar::release();
    AppMenus::release();
    MacShadow::release();
    TitleBar::release(g_handle);
}
