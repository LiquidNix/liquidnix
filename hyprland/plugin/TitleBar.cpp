#include "TitleBar.hpp"
#include "MissionControl.hpp"
#include "Text.hpp"
#include "Corner.hpp"
#include "DesktopTint.hpp"
#include "Gl.hpp"
#include "Minimize.hpp"

#include <hyprland/src/config/values/types/StringValue.hpp>
#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/desktop/rule/windowRule/WindowRuleApplicator.hpp>
#include <hyprland/src/desktop/rule/windowRule/WindowRuleEffectContainer.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/layout/LayoutManager.hpp>
#include <hyprland/src/layout/target/WindowTarget.hpp>
#include <hyprland/src/managers/fullscreen/FullscreenController.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/pointer/cursor/CursorShapeOverrideController.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <hyprland/src/render/decorations/DecorationPositioner.hpp>
#include <algorithm>
#include <array>
#include <filesystem>
#include <linux/input-event-codes.h>

// Hyprland's list of held buttons is private, and its releaseAllMouseButtons would also tell the window below about a button that it never saw
// go down. Naming a private member in an explicit instantiation is allowed.
auto& heldButtons(CInputManager& input);
template <auto LIST>
struct SHeldButtons {
    friend auto& heldButtons(CInputManager& input) { return input.*LIST; }
};
template struct SHeldButtons<&CInputManager::m_currentlyHeldButtons>;

namespace {
    // Points, from AppKit's layers on macOS 26.7.4.
    constexpr float HEIGHT = 32, RADIUS = 16, TOOLBAR_RADIUS = 26, BUTTON = 14, FIRST = 9, PITCH = 23, TOP = 9, TITLE_X = 82, TITLE_BASELINE = 21, TITLE_SIZE = 13;
    constexpr float REACH = 1.6F; // the continuous corner reaches 1.53 times its radius
    constexpr int   SLOT  = 128;  // room for a saved corner

    enum eButton { CLOSE, MINIMIZE, ZOOM, NONE };
    enum eState { IDLE, HOVER, PRESSED, INACTIVE, STATES };
    enum ePicture { P_CLOSE, P_MINIMIZE, P_ENTER, P_EXIT, P_ZOOM, PICTURES };
    constexpr const char* STATE_NAME[]   = {"idle", "hovered", "pressed", "inactive"};
    constexpr const char* PICTURE_NAME[] = {"close", "minimize", "fullscreen-enter", "fullscreen-exit", "zoom"};

    bool                                    g_dark = true, g_failed = false, g_option = false, g_arrow = false;
    Desktop::Rule::CWindowRuleEffectContainer::storageType g_noBar = 0, g_toolbar = 0;
    std::vector<CHyprSignalListener>        g_listeners;
    SP<Config::Values::CStringValue>        g_double;
    GLuint                                  g_program = 0, g_vao = 0, g_framebuffer = 0, g_save = 0;

    // Read from AppKit's own layers.
    using Rgba = std::array<float, 4>;
    struct Colours {
        Rgba bar, line, title;
    };
    Colours colours(bool active, bool dark, const std::array<float, 3>& tint) {
        if (!dark)
            return {{1, 1, 1, 1}, {.902F, .902F, .902F, 1}, {0, 0, 0, active ? .65F : .28F}};
        Rgba bar = {0, 0, 0, 1};
        for (int i = 0; i < 3; i++)
            bar[i] = .9F * .1176F + .1F * tint[i]; // the layer "desktop tint" has opacity .1
        const float add = active ? .4863F : .2549F; // plusL: the letters are added to the bar
        return {bar, {.1373F, .1373F, .1373F, 1}, {add, add, add, 0}};
    }
    // A button is a disc with a ring of .5 inside its edge, in the same colour at .65. The ring darkens what is below it (plusD), and in an inactive window
    // the disc is blended too: added in the dark appearance (plusL), darkening in the light one.
    constexpr std::array<std::array<float, 3>, 3> DISC = {{{1, .3608F, .3725F}, {.9804F, .7843F, 0}, {.2039F, .7804F, .349F}}};

    const char FRAME[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER R"(
uniform int uWhat;          // 0 title bar, 1 title, 2 button, 3 outline
uniform vec4 uWindow;       // x, y, w, h in px, y down, with the title bar
uniform vec4 uRect;         // of the title or button
uniform vec4 uColor, uLine;
uniform vec3 uBack;         // the bar below a button
uniform vec2 uBlend;        // of a button's disc and ring: 0 covers, 1 plusL, -1 plusD
uniform float uRadius, uBar, uAlpha, uScale;
uniform ivec4 uCell;        // of the button in the atlas
uniform vec2 uPatch;        // origin of the corner
uniform ivec2 uSlot;        // of the corner in the saved picture
uniform sampler2D uPicture;
out vec4 color;
void main() {
    vec2 p = gl_FragCoord.xy;
    if (uWhat == 0) {
        color = p.y - uWindow.y > uBar - uScale && uLine.a > 0. ? uLine : uColor;
        color = vec4(color.rgb * color.a, color.a) * uAlpha;
    } else if (uWhat == 1) {
        vec4 t = texelFetch(uPicture, ivec2(p - uRect.xy), 0);
        color = uColor * t.a * uAlpha;
    } else if (uWhat == 2) {
        vec2 q = (p - uRect.xy) / uRect.zw;
        if (uCell.z > 0) {
            if (any(lessThan(q, vec2(0.))) || any(greaterThan(q, vec2(1.)))) discard;
            vec2 uv = (vec2(uCell.xy) + q * vec2(uCell.zw)) / vec2(textureSize(uPicture, 0));
            color = texture(uPicture, uv) * uAlpha;
        } else {
            float r = uRect.z * .5, d = r - distance(p, uRect.xy + r);
            // QuartzCore's own softening of an edge: sat(.5 - d / fwidth(d)), wider where the edge is slanted, which is what looks round
            float f = max(fwidth(d), 1e-4);
            float disc = clamp(d / f + .5, 0., 1.), ring = .65 * (clamp((d - .25 * uScale) / f + .5, 0., 1.) - clamp((d - .75 * uScale) / f + .5, 0., 1.));
            vec3 c = uBlend.x == 0. ? mix(uBack, uColor.rgb, disc) : uBlend.x > 0. ? uBack + disc * uColor.rgb : uBack - disc * (1. - uColor.rgb);
            c += uBlend.y > 0. ? ring * uColor.rgb : ring * (uColor.rgb - 1.);
            color = vec4(clamp(c, 0., 1.), 1) * uAlpha;
        }
    } else {                    // the window, and outside its outline what was there before
        ivec2 i = ivec2(p - uPatch) + uSlot;
        vec4 before = texelFetch(uPicture, i, 0), after = texelFetch(uPicture, i + ivec2(textureSize(uPicture, 0).x / 2, 0), 0);
        color = mix(before, after, clamp(.5 - corner(p - uWindow.xy, uWindow.zw, uRadius), 0., 1.));
    }
})";

    std::string picturePath(int picture, int state, bool dark, int size) {
        return applePath("window-buttons/" + std::string(PICTURE_NAME[picture]) + "-" + STATE_NAME[state] + "-" +
            (dark ? "dark" : "light") + "@" + std::to_string(size) + "x.png");
    }

    // All buttons in one texture: exactly as macOS draws them on a 1x screen, or 8 times as large with smaller versions for all others.
    struct Atlas {
        int    size, cell, margin; // cells of `cell` with the picture `margin` inside
        GLuint texture = 0;
        bool   dark = false, complete = false;

        void   load() {
            if (texture && dark == g_dark)
                return;
            if (!texture)
                glGenTextures(1, &texture);
            dark           = g_dark;
            complete       = true;
            const int w    = cell * STATES, h = cell * PICTURES;
            auto*     all  = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
            auto*     c    = cairo_create(all);
            for (int p = 0; p < PICTURES; p++)
                for (int s = 0; s < STATES; s++) {
                    auto* image = cairo_image_surface_create_from_png(picturePath(p, s, dark, size).c_str());
                    if (cairo_surface_status(image) == CAIRO_STATUS_SUCCESS && cairo_image_surface_get_width(image) == BUTTON * size) {
                        cairo_set_source_surface(c, image, s * cell + margin, p * cell + margin);
                        cairo_paint(c);
                    } else
                        complete = false;
                    cairo_surface_destroy(image);
                }
            cairo_destroy(c);
            cairo_surface_flush(all);
            glBindTexture(GL_TEXTURE_2D, texture);
            glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, cairo_image_surface_get_data(all));
            cairo_surface_destroy(all);
            if (size > 1)
                glGenerateMipmap(GL_TEXTURE_2D);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_SWIZZLE_R, GL_BLUE); // cairo keeps blue first
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_SWIZZLE_B, GL_RED);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, size > 1 ? GL_LINEAR_MIPMAP_LINEAR : GL_NEAREST);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, size > 1 ? GL_LINEAR : GL_NEAREST);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        }
    };
    Atlas g_atlas[2] = {{1, 14, 0}, {8, 128, 8}};

    bool ready() {
        if (g_program || g_failed)
            return !g_failed;
        try {
            g_program = Gl::compile(FRAME, sizeof(FRAME) - 1);
        } catch (const std::exception& e) {
            g_failed = true;
            Log::logger->log(Log::ERR, "[liquidnix] title bar {}", e.what());
            return false;
        }
        glGenVertexArrays(1, &g_vao);
        glGenFramebuffers(1, &g_framebuffer);
        glGenTextures(1, &g_save);
        glBindTexture(GL_TEXTURE_2D, g_save);
        glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA16F, 8 * SLOT, SLOT); // before | after
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
        return true;
    }

    enum eStage { SAVE, BAR, OUTLINE };
    struct Data {
        eStage                 stage;
        CBox                   box; // with the title bar, monitor-local px
        CBox                   global; // the same in points on all monitors
        float                  scale = 1, alpha = 1, bar = 0, radius = RADIUS;
        bool                   active = false, floating = false, option = false;
        std::array<eState, 3>  buttons;
        std::string            title;
        std::shared_ptr<Text>  picture;
    };

    class CMacFrameElement : public IPassElement {
      public:
        CMacFrameElement(Data&& data) : m_data(std::move(data)) {}

        std::vector<UP<IPassElement>> draw(Render::CRenderContext& ctx) override {
            const auto monitor = ctx.m_data.pMonitor.lock();
            if (!monitor)
                return {};
            const Gl::StateGuard state;
            if (!ready())
                return {};
            Text::clean();
            // While a window is transformed it is drawn into a picture of its own, which begins somewhere else.
            CBox box = m_data.box;
            ctx.m_data.renderModif.applyToBox(box);
            const auto  size = ctx.m_data.fbSize.x > 0 ? ctx.m_data.fbSize : monitor->m_transformedSize;
            const float s = m_data.scale, r = std::min<float>({m_data.radius * s, (float)box.w / 2, (float)box.h / 2});
            const int   patch = std::min<int>({(int)std::ceil(m_data.radius * REACH * s), SLOT, (int)box.w / 2, (int)box.h / 2});
            if (m_data.stage == SAVE) {
                copy(state, box, patch, 0);
                return {};
            }
            if (m_data.stage == OUTLINE)
                copy(state, box, patch, 4 * SLOT);

            glUseProgram(g_program);
            glBindVertexArray(g_vao);
            glViewport(0, 0, size.x, size.y);
            const auto at = [](const char* n) { return glGetUniformLocation(g_program, n); };
            const auto f4 = [&](const char* n, const std::array<float, 4>& v) { glUniform4fv(at(n), 1, v.data()); };
            glUniform4f(at("uWindow"), box.x, box.y, box.w, box.h);
            glUniform1f(at("uRadius"), r);
            glUniform1f(at("uBar"), m_data.bar * s);
            glUniform1f(at("uScale"), s);
            glUniform1f(at("uAlpha"), m_data.alpha);
            glUniform1i(at("uPicture"), 0);
            glActiveTexture(GL_TEXTURE0);
            glEnable(GL_SCISSOR_TEST);
            CRegion damage = ctx.m_data.damage.copy();
            const auto fill = [&](const CBox& where) {
                for (const auto& d : damage.copy().intersect(where).getRects()) {
                    glScissor(d.x1, d.y1, d.x2 - d.x1, d.y2 - d.y1);
                    Gl::triangle();
                }
            };
            if (m_data.stage == OUTLINE) {
                glBindTexture(GL_TEXTURE_2D, g_save);
                glUniform1i(at("uWhat"), 3);
                for (int i = 0; i < 4; i++) {
                    const CBox where = place(box, patch, i);
                    glUniform2f(at("uPatch"), where.x, where.y);
                    glUniform2i(at("uSlot"), i * SLOT, 0);
                    fill(where);
                }
                return {};
            }

            const Colours c = colours(m_data.active, g_dark, g_dark ? DesktopTint::below(m_data.global) : std::array<float, 3>{});
            glEnable(GL_BLEND);
            glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            f4("uColor", c.bar);
            f4("uLine", c.line);
            glUniform1i(at("uWhat"), 0);
            fill({box.x, box.y, box.w, m_data.bar * s});

            auto& atlas = g_atlas[s != 1];
            atlas.load();
            glBindTexture(GL_TEXTURE_2D, atlas.texture);
            glUniform1i(at("uWhat"), 2);
            glUniform3f(at("uBack"), c.bar[0], c.bar[1], c.bar[2]);
            for (int i = 0; i < 3; i++) {
                // With a scale like 1.25 its middle goes to a whole or a half pixel, or the two sides would not look the same
                const auto snap  = [s](double from) { return std::round((from + BUTTON * s / 2) * 2) / 2 - BUTTON * s / 2; };
                const CBox where = {snap(box.x + (FIRST + i * PITCH) * s), snap(box.y + TOP * s), BUTTON * s, BUTTON * s};
                const int  row   = i == ZOOM ? (m_data.option ? P_ZOOM : m_data.floating ? P_ENTER : P_EXIT) : i;
                const int  inner = BUTTON * atlas.size;
                glUniform4f(at("uRect"), where.x, where.y, where.w, where.h);
                // Apple's pictures, where they are, for the symbols. An inactive button has none, and takes on the colour of the bar.
                // Without a symbol the disc is computed here, at every scale as CoreAnimation would.
                const bool still = m_data.buttons[i] == INACTIVE, plain = still || m_data.buttons[i] == IDLE;
                glUniform4i(at("uCell"), m_data.buttons[i] * atlas.cell + atlas.margin, row * atlas.cell + atlas.margin, atlas.complete && !plain ? inner : 0, inner);
                const float grey = g_dark ? .1373F : .8627F;
                f4("uColor", still ? Rgba{grey, grey, grey, 1} : Rgba{DISC[i][0], DISC[i][1], DISC[i][2], 1});
                glUniform2f(at("uBlend"), !still ? 0 : g_dark ? 1 : -1, still && g_dark ? 1 : -1);
                if (where.x + where.w < box.x + box.w)
                    fill({std::floor(where.x) - 1, std::floor(where.y) - 1, std::ceil(where.w) + 3, std::ceil(where.h) + 3}); // whole pixels: a part of one would be cut off
            }

            if (const int space = box.w - (TITLE_X + 10) * s; space > 8 && !m_data.title.empty()) {
                m_data.picture->update(m_data.title, space, 700, TITLE_SIZE * s, g_dark ? 1 : 0, PANGO_ELLIPSIZE_END, s);
                glBindTexture(GL_TEXTURE_2D, m_data.picture->texture);
                const CBox where = {std::round(box.x + TITLE_X * s), std::round(box.y + TITLE_BASELINE * s) - m_data.picture->baseline, (double)m_data.picture->w, (double)m_data.picture->h};
                glUniform4f(at("uRect"), where.x, where.y, where.w, where.h);
                f4("uColor", c.title);
                glUniform1i(at("uWhat"), 1);
                fill(where);
            }
            return {};
        }
        bool                needsLiveBlur(Render::CRenderContext&) override { return false; }
        bool                needsPrecomputeBlur(Render::CRenderContext&) override { return false; }
        const char*         passName() override { return "CMacFrameElement"; }
        ePassElementType    type() override { return EK_CUSTOM; }
        std::optional<CBox> boundingBox(Render::CRenderContext&) override { return m_data.box.copy().scale(1.F / m_data.scale); }
        // Hyprland leaves out what is behind an opaque window, but behind the corners it is needed.
        bool                disableSimplification(Render::CRenderContext&) override { return true; }

      private:
        static CBox place(const CBox& box, int patch, int i) {
            return {box.x + (i % 2 ? box.w - patch : 0), box.y + (i / 2 ? box.h - patch : 0), (double)patch, (double)patch};
        }
        static void copy(const Gl::StateGuard& state, const CBox& box, int patch, int column) {
            glBindFramebuffer(GL_READ_FRAMEBUFFER, state.drawFramebuffer());
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, g_framebuffer);
            glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, g_save, 0);
            for (int i = 0; i < 4; i++) {
                const CBox from = place(box, patch, i);
                glBlitFramebuffer(from.x, from.y, from.x + patch, from.y + patch, column + i * SLOT, 0, column + i * SLOT + patch, patch, GL_COLOR_BUFFER_BIT, GL_NEAREST);
            }
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, state.drawFramebuffer());
        }
        Data m_data;
    };

    void act(const Config::Actions::ActionResult& result) {
        if (!result)
            Log::logger->log(Log::WARN, "[liquidnix] title bar: {}", result.error().message);
    }

    bool wantsFrame(const PHLWINDOW& w) { return w && w->mapped() && !w->backend().traits().overrideRedirect && w->m_ruleApplicator->decorate().valueOrDefault(); }
    bool hasToolbar(const PHLWINDOW& w) { return w && (w->metadata().appID() == "liquidnix-settings" || w->metadata().appID() == "liquidnix-welcome" || w->metadata().appID() == "liquidnix-finder" || w->m_ruleApplicator->m_otherProps.props.contains(g_toolbar)); }
    bool wantsBar(const PHLWINDOW& w) { return wantsFrame(w) && !hasToolbar(w) && w->metadata().appID() != "liquidnix-ask" && w->metadata().appID() != "liquidnix-about" && !w->m_ruleApplicator->m_otherProps.props.contains(g_noBar); }

    // What a drawn window needs in this order: SAVE before it, BAR, the window itself, OUTLINE after it.
    class CMacFrame : public IHyprWindowDecoration {
      public:
        CMacFrame(PHLWINDOW window, eStage stage) : IHyprWindowDecoration(window), m_window(window), m_stage(stage) {}

        SDecorationPositioningInfo getPositioningInfo() override {
            SDecorationPositioningInfo info;
            if (m_stage == BAR && TitleBar::height(m_window.lock()) > 0) {
                info.policy         = DECORATION_POSITION_STICKY;
                info.edges          = DECORATION_EDGE_TOP;
                info.priority       = 10000;
                info.reserved       = true;
                info.desiredExtents.topLeft = Vector2D{0., (double)HEIGHT};
            } else
                info.policy = DECORATION_POSITION_ABSOLUTE;
            return info;
        }
        void             onPositioningReply(const SDecorationPositioningReply&) override {}
        eDecorationType  getDecorationType() override { return DECORATION_CUSTOM; }
        eDecorationLayer getDecorationLayer() override { return m_stage == SAVE ? DECORATION_LAYER_UNDER : DECORATION_LAYER_OVER; }
        uint64_t         getDecorationFlags() override { return m_stage == BAR ? DECORATION_ALLOWS_MOUSE_INPUT | DECORATION_PART_OF_MAIN_WINDOW : DECORATION_NON_SOLID; }
        std::string      getDisplayName() override { return m_stage == SAVE ? "macframe behind" : m_stage == BAR ? "macframe bar" : "macframe outline"; }
        void             updateWindow(PHLWINDOW w) override {
            if (m_stage != BAR || !w)
                return;
            const float now = TitleBar::height(w);
            if (now != m_height || w->metadata().title() != m_title)
                damageEntire();
            if (now != m_height) {
                m_height = now;
                g_pDecorationPositioner->repositionDeco(this);
            }
            m_title = w->metadata().title();
        }
        void damageEntire() override {
            if (const auto w = m_window.lock())
                g_pHyprRenderer->damageBox(outer(w));
        }
        static CBox outer(const PHLWINDOW& w) {
            CBox        box = w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
            const float bar = TitleBar::height(w);
            box.y -= bar, box.h += bar;
            return box;
        }

        void draw(Render::CRenderContext& ctx, PHLMONITOR monitor, float const& a, const Render::SWindowRenderPresentation& presentation) override {
            const auto w = m_window.lock();
            if (!wantsFrame(w) || !monitor || Fullscreen::controller()->isFullscreen(w, Fullscreen::FSMODE_FULLSCREEN) || (m_stage == BAR && TitleBar::height(w) <= 0))
                return;
            Data d;
            d.stage = m_stage;
            d.box   = outer(w).translate(presentation.workspaceOffset + presentation.floatingOffset - monitor->m_position).scale(monitor->m_scale).round();
            if (d.box.w < 1 || d.box.h < 1)
                return;
            d.global   = outer(w).translate(presentation.workspaceOffset + presentation.floatingOffset);
            d.scale    = monitor->m_scale;
            d.alpha    = a;
            d.bar      = TitleBar::height(w);
            d.radius   = TitleBar::radius(w);
            d.active   = Desktop::focusState()->window() == w;
            d.floating = w->isFloating();
            d.option   = g_option;
            d.title    = w->metadata().title();
            d.picture  = m_picture;
            for (int i = 0; i < 3; i++)
                d.buttons[i] = m_pressed == i ? (m_over == i ? PRESSED : HOVER) : m_hover ? HOVER : d.active ? IDLE : INACTIVE;
            Render::IHyprRenderer::addPassElement(ctx, makeUnique<CMacFrameElement>(std::move(d)));
        }

        // Mouse, from the listeners in init() and Hyprland's own search for the decoration below the pointer.
        Vector2D local(const Vector2D& p) const {
            const auto w = m_window.lock();
            return w ? p - outer(w).pos() : Vector2D{-1, -1};
        }
        static eButton button(const Vector2D& p) {
            for (int i = 0; i < 3; i++)
                if (p.distance(Vector2D{FIRST + i * PITCH + BUTTON / 2, TOP + BUTTON / 2}) <= BUTTON / 2 + .5)
                    return (eButton)i;
            return NONE;
        }
        static bool group(const Vector2D& p) { return p.x >= FIRST && p.x < FIRST + 2 * PITCH + BUTTON && p.y >= TOP && p.y < TOP + BUTTON; }

        void        moved(const Vector2D& p) {
            if (m_held && !m_dragging && p.distance(m_heldAt) >= 3) { // only now: a click must not take a window out of its zoom or tile
                if (const auto w = m_window.lock()) {
                    m_dragging = true;
                    if (w->isFloating() && !Fullscreen::controller()->isFullscreen(w)) // nothing of the way is lost
                        g_layoutManager->moveTarget(p - m_heldAt, w->layoutTarget());
                    g_layoutManager->beginDragTarget(w->layoutTarget(), MBIND_MOVE);
                }
            }
            const bool    hover = group(local(p));
            const eButton over  = button(local(p));
            if (hover == m_hover && over == m_over)
                return;
            m_hover = hover, m_over = over;
            damageEntire();
        }
        bool onInputOnDeco(const eInputType type, const Vector2D&, std::any data = {}) override {
            const auto w = m_window.lock();
            if (!w || m_stage != BAR)
                return false;
            if (type != INPUT_TYPE_BUTTON)
                return false;
            const auto e = std::any_cast<const IPointer::SButtonEvent>(&data);
            if (!e || e->button != BTN_LEFT || e->state != WL_POINTER_BUTTON_STATE_PRESSED)
                return false;
            const auto at = g_pInputManager->getMouseCoordsInternal();
            const auto p = local(at);
            s_down       = m_window;
            m_pressed    = button(p);
            m_over       = m_pressed;
            if (m_pressed != NONE) {
                damageEntire();
                return true;
            }
            const auto now = Time::steadyNow();
            if (now - m_lastPress < std::chrono::milliseconds(500) && p.distance(m_lastPlace) < 4) { // a double click zooms, as in macOS
                m_lastPress = {};
                if (g_double->value() == "minimize")
                    Minimize::minimize(w);
                else if (g_double->value() != "none")
                    act(Config::Actions::fullscreenWindow(Fullscreen::FSMODE_MAXIMIZED, false, w));
                return true;
            }
            m_lastPress = now, m_lastPlace = p;
            m_held = true, m_heldAt = at;
            if (Desktop::focusState()->window() != w)
                act(Config::Actions::focus(w));
            act(Config::Actions::alterZOrder("top", w));
            return true;
        }
        void released(const Vector2D& at) {
            const auto w = m_window.lock();
            if (m_dragging)
                g_layoutManager->endDragTarget();
            const bool dragged = m_dragging;
            m_dragging = m_held = false;
            const auto pressed = m_pressed;
            m_pressed          = NONE;
            damageEntire();
            if (w && dragged && w->isFloating())
                keepReachable(w);
            if (!w || pressed == NONE || button(local(at)) != pressed)
                return;
            m_hover = false; // the window goes away from under the pointer
            if (pressed == CLOSE)
                act(Config::Actions::closeWindow(w));
            else if (pressed == MINIMIZE)
                Minimize::minimize(w);
            else if (g_option) // as on macOS: zoom instead
                act(Config::Actions::fullscreenWindow(Fullscreen::FSMODE_MAXIMIZED, false, w));
            else
                toggleTiled(w);
        }

        // A window that leaves its tile gets the frame it had before, as in macOS. One that never had any: a part of the screen.
        void toggleTiled(const PHLWINDOW& w) {
            const auto monitor = w->m_monitor.lock();
            if (!monitor)
                return;
            const bool floating = w->isFloating();
            if (floating)
                m_windowed = w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_GOAL).translate(-monitor->m_position);
            act(Config::Actions::floatWindow(Config::Actions::TOGGLE_ACTION_TOGGLE, w));
            if (floating || !w->isFloating())
                return;
            const CBox  room = monitor->logicalBoxMinusReserved();
            const float bar  = TitleBar::height(w);
            if (m_windowed.w > 0)
                place(w, m_windowed.copy().translate(monitor->m_position));
            else {
                const Vector2D size = (Vector2D{room.w * .6, (room.h - bar) * .7}).round();
                place(w, {room.x + std::round((room.w - size.x) / 2), room.y + bar + std::round((room.h - bar - size.y) / 2), size.x, size.y});
            }
        }
        // A title bar never stays above the work area, where nothing could take hold of it.
        void keepReachable(const PHLWINDOW& w) {
            const auto monitor = w->m_monitor.lock();
            CBox       box     = w->geometricBox(Desktop::View::IGeometric::GEOMETRIC_GOAL);
            if (!monitor || box.y >= monitor->logicalBoxMinusReserved().y + TitleBar::height(w))
                return;
            box.y = monitor->logicalBoxMinusReserved().y + TitleBar::height(w);
            place(w, box);
        }
        static void place(const PHLWINDOW& w, const CBox& box) { g_layoutManager->setTargetGeom(box, w->layoutTarget()); }

        static CMacFrame* barOf(const PHLWINDOW& w) {
            if (w)
                for (const auto& d : w->presentation().decorations())
                    if (d->getDisplayName() == "macframe bar")
                        return static_cast<CMacFrame*>(d.get());
            return nullptr;
        }
        static PHLWINDOWREF s_under, s_down;

      private:
        PHLWINDOWREF           m_window;
        eStage                 m_stage;
        std::shared_ptr<Text>  m_picture = std::make_shared<Text>();
        std::string            m_title;
        CBox                   m_windowed; // its last frame outside of a tile, relative to the monitor
        float                  m_height  = -1;
        bool                   m_hover = false, m_held = false, m_dragging = false;
        eButton                m_over = NONE, m_pressed = NONE;
        Time::steady_tp        m_lastPress;
        Vector2D               m_lastPlace, m_heldAt;
    };
    PHLWINDOWREF CMacFrame::s_under, CMacFrame::s_down;

    // The arrow over a title bar: the app below would keep its own cursor.
    void setArrow(bool arrow) {
        if (arrow == g_arrow)
            return;
        g_arrow = arrow;
        if (arrow)
            Pointer::Cursor::overrideController->setOverride("left_ptr", Pointer::Cursor::CURSOR_OVERRIDE_UNKNOWN);
        else
            Pointer::Cursor::overrideController->unsetOverride(Pointer::Cursor::CURSOR_OVERRIDE_UNKNOWN);
    }

    // The window with a title bar below the mouse, unless a panel or the Dock covers it.  Layer levels: 3 overlay, 2 top.
    PHLWINDOW windowBelow(const Vector2D& mouse) {
        if (MissionControl::open())
            return nullptr;
        const auto hit     = Desktop::viewState()->hitTest();
        const auto monitor = State::monitorState()->query().vec(mouse).run();
        if (!monitor)
            return nullptr;
        for (const auto level : {3, 2}) {
            Vector2D at;
            PHLLS    layer;
            if (hit.layerSurfaceAt(mouse, &monitor->m_layerSurfaceLayers[level], &at, &layer))
                return nullptr;
        }
        return hit.windowAt(mouse, Desktop::View::RESERVED_EXTENTS | Desktop::View::INPUT_EXTENTS | Desktop::View::ALLOW_FLOATING);
    }

    std::vector<IHyprWindowDecoration*> find(const PHLWINDOW& window) {
        std::vector<IHyprWindowDecoration*> found;
        if (window)
            for (const auto& d : window->presentation().decorations())
                if (d->getDisplayName().starts_with("macframe "))
                    found.push_back(d.get());
        return found;
    }
}

float TitleBar::height(const PHLWINDOW& w) {
    return wantsBar(w) && !Fullscreen::controller()->isFullscreen(w, Fullscreen::FSMODE_FULLSCREEN) ? HEIGHT : 0;
}

void TitleBar::attach(HANDLE handle, PHLWINDOW window) {
    if (wantsFrame(window) && find(window).empty())
        for (const auto stage : {SAVE, BAR, OUTLINE})
            HyprlandAPI::addWindowDecoration(handle, window, makeShared<CMacFrame>(window, stage));
}

void TitleBar::detachAll(HANDLE handle) {
    for (const auto& w : Desktop::windowState()->windows())
        for (auto* d : find(w)) {
            d->damageEntire();
            HyprlandAPI::removeWindowDecoration(handle, d);
        }
}

void TitleBar::damage(PHLWINDOW window) {
    if (auto* bar = CMacFrame::barOf(window))
        bar->damageEntire();
}

void TitleBar::setDark(bool dark) {
    if (g_dark == dark)
        return;
    g_dark = dark;
    for (const auto& w : Desktop::windowState()->windows())
        damage(w);
}

float TitleBar::radius(const PHLWINDOW& window) { return hasToolbar(window) ? TOOLBAR_RADIUS : RADIUS; }

void TitleBar::init(HANDLE handle) {
    DesktopTint::init([] {
        if (g_dark)
            for (const auto& w : Desktop::windowState()->windows())
                damage(w);
    });
    g_noBar   = Desktop::Rule::windowEffects()->registerEffect("liquidnix:no_titlebar");
    g_toolbar = Desktop::Rule::windowEffects()->registerEffect("liquidnix:toolbar");
    g_double  = makeShared<Config::Values::CStringValue>("plugin:liquidnix:double_click", "What a double click on a title bar does: zoom, minimize or none", "zoom");
    HyprlandAPI::addConfigValueV2(handle, g_double);
    auto& bus = Event::bus()->m_events;
    g_listeners.push_back(bus.input.mouse.move.listen([](const Vector2D& p, Event::SCallbackInfo&) {
        const auto mouse = g_pInputManager->getMouseCoordsInternal();
        if (auto* down = CMacFrame::barOf(CMacFrame::s_down.lock())) {
            down->moved(mouse); // a held button keeps the mouse
            return;
        }
        const auto window = windowBelow(mouse);
        if (CMacFrame::s_under != window)
            if (auto* left = CMacFrame::barOf(CMacFrame::s_under.lock()))
                left->moved({-1e6, -1e6});
        CMacFrame::s_under = window;
        bool over = false;
        if (auto* bar = CMacFrame::barOf(window)) {
            bar->moved(mouse);
            over = bar->local(mouse).y >= 0 && bar->local(mouse).y < TitleBar::height(window);
        }
        setArrow(over);
    }));
    g_listeners.push_back(bus.input.keyboard.key.listen([](const IKeyboard::SKeyEvent& e, Event::SCallbackInfo&) {
        if (e.keycode != KEY_LEFTALT && e.keycode != KEY_RIGHTALT)
            return;
        g_option = e.state == WL_KEYBOARD_KEY_STATE_PRESSED;
        damage(CMacFrame::s_under.lock());
    }));
    g_listeners.push_back(bus.input.mouse.button.listen([](const IPointer::SButtonEvent& e, Event::SCallbackInfo& info) {
        if (e.button != BTN_LEFT || e.state != WL_POINTER_BUTTON_STATE_RELEASED)
            return;
        const auto down   = CMacFrame::s_down.lock();
        CMacFrame::s_down = {};
        if (auto* bar = CMacFrame::barOf(down)) {
            info.cancelled = true;
            // Hyprland noted the press before it asked the bar. While it believes that a button is held, focus doesn't follow the mouse.
            std::erase_if(heldButtons(*g_pInputManager), [](const auto& held) { return held.button == BTN_LEFT; });
            bar->released(g_pInputManager->getMouseCoordsInternal());
        }
    }));
}

void TitleBar::release(HANDLE) {
    setArrow(false);
    g_listeners.clear();
    DesktopTint::release();
    Desktop::Rule::windowEffects()->unregisterEffect(g_noBar);
    Desktop::Rule::windowEffects()->unregisterEffect(g_toolbar);
    Text::clean();
    glDeleteProgram(g_program);
    glDeleteVertexArrays(1, &g_vao);
    glDeleteFramebuffers(1, &g_framebuffer);
    glDeleteTextures(1, &g_save);
    for (auto& a : g_atlas) {
        glDeleteTextures(1, &a.texture);
        a.texture = 0;
    }
    g_program = g_vao = g_framebuffer = g_save = 0;
}
