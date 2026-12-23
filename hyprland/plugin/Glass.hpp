#pragma once
// Draws the macOS glass (prototype/glass_gpu) into the framebuffer that is bound now.
// The shaders are the tested ones in prototype/glass_gpu/, unchanged. Panels and inputs are in points until scaled() makes them pixels.
#include <array>
#include <GLES3/gl32.h>
#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

namespace MacGlass {
    struct Color4 {
        float r = 0, g = 0, b = 0, a = 0; // straight alpha
    };

    // Inputs of glassBackground. The names are Apple's without "input".
    struct Inputs {
        int   step        = 2; // 1 / backdrop scale: pixels at every display scale
        float marginWidth = 0;
        float innerAmount = 0, innerHeight = 0, outerAmount = 0, outerHeight = 0;
        float refraction0 = -1, refraction1 = 0, refractionOpacity = 0;
        float blurRadius = 0, blurOpacity[4] = {1, .5, .5, 1}, blurDistance[4] = {0, -1, 0, 0};
        float  outputMaximum = 1e9, ovalization = 0;
        float  faceWhite = 1, faceBlack = 0, faceSaturation = 1;
        Color4 faceFill;
        float  shadowAmount = 0, shadowHeight = 0, shadowOpacity = 0, shadowRadius = 0, shadowOffsetY = 8, shadowWhite = 1, shadowSaturation = 1;
        float  shadowBlurRadius = 0, shadowVibrancy = 0;
        float  bleedAmount = 0, bleedHeight = 0, bleedBlurRadius = 0, bleedOpacity = 0;
        float  bleedWhite = 1, bleedBlack = 0, bleedSaturation = 1;
        bool   bleedDarken = false;
        Color4 shadowFill;
        float  sdrShadowOpacity = 0;
        float  holdingWhite = .97, clamp = 1;
        float  rimMatrix[15] = {1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0};
        float  curvature = .7, rimSpread = 1.570796;
        // glassForeground, only in the knob of a held control: the colours part at its edge. The two lights at the edge then have a matrix each.
        float  fringe = 0, fringeAngle = 0, fringeStart = 0;
        float  fillSpread = 1.570796, fillAmount = .5;
        float  fillMatrix[15] = {1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0};
    };

    // The Dock's own recipe, as the Dock sets it up. `height` is the bar's height in points.
    Inputs dockInputs(float height, bool dark);
    // NSGlassEffectView's regular glass in an active window: menus and panels.
    // `medium`: with the tone of large glass even if it is small.
    Inputs regularInputs(float shortSide, bool dark, bool medium = false);
    // Control Center's modules, as its program sets them up. The same in both appearances.
    Inputs controlCenterInputs(float shortSide);

    // The Dock's label (DesignLibrary's cartouchePopover): regular glass with a thinner edge.
    Inputs labelInputs(float shortSide, bool dark);
    Inputs noticeInputs(float shortSide, bool dark);
    // The knob of a slider or switch while the mouse holds it. The same in both appearances.
    Inputs knobInputs(float shortSide);

    // A menu: regular glass in a window that cuts off the glass's own shadow and has one of the window server. With an arrow, the glass is one shape
    // of any outline, which has a thinner edge, as a label has. The short side is then that of the whole shape.
    Inputs menuInputs(float shortSide, bool dark, bool arrow);

    // The point below a panel. Drawn: a menu's, part of its outline. Joined: a Dock label's, a second shape that melts into the first.
    enum class Arrow { None, Drawn, Joined };
    enum class Side { Bottom, Left, Right }; // where a menu has it: a Dock may be at any of them
    constexpr float MENU_ARROW  = 9.873262295; // depth of a menu's arrow
    constexpr float LABEL_ARROW = 8; // space for the point at the bottom of a label's panel

    // The window that glass is in, when it is no larger than the glass: it cuts off the glass's own shadow, and the window server adds the shadow and
    // edge lines of a menu. Round: a window with a corner radius. Path: one without, whose lines follow its picture.
    enum class Window { None, Round, Path };

    struct Panel {
        float x = 0, y = 0, w = 0, h = 0, radius = 0; // from the top left of the output
        float scale = 1; // pixels a point, once these are pixels
        bool  free  = false; // moves between pixels, so its edges aren't put on them
        Inputs inputs;
        float  alpha = 1;
        Arrow  arrow  = Arrow::None;
        float  arrowX = 0; // its middle, from the left of the output, or from the top at a side
        Side   arrowSide = Side::Bottom;
        Window window = Window::None;
        bool   dark   = true;
        // Glass of one SwiftUI container that doesn't melt together: all shapes read what was there before the first of them, and have one shadow.
        // First a panel around all of them that draws the shadow, then each one without.
        enum class Part { Whole, Shadow, Face } part = Part::Whole;
        struct Shape { float x, y, w, h, radius, alpha; };
        std::vector<Shape> shapes; // of the shadow. With Part::Whole: of one glass, which melt into each other from this distance on
        float              spacing = 0;
        // Of a menu. open: the pointer is in its submenu. The tint is the wallpaper's (DesktopTint).
        struct Row { float x, y, w, h; bool open; std::array<float, 3> tint; };
        std::vector<Row> rows;
    };

    // The panel in pixels, with its edges where Hyprland puts those of a client's picture. As AppKit does it on a display with two pixels a point
    // 1 and 2 are the Mac's; 1.25 and 1.5, which macOS doesn't have, follow the same rules.
    Panel scaled(Panel panel, float scale);

    // For MACOS_WIDE_CORNER (Corner.hpp): 0 for a side with room for the whole continuous corner, 1 for one that gets a circle.
    float wide(float size, float radius);

    class Renderer {
      public:
        ~Renderer(); // needs a current GL context
        // Builds the programs, which takes a quarter of a second: when the plugin is loaded and not when the first menu opens. Needs the context.
        std::optional<std::string> prepare() {
            std::optional<std::string> error;
            ready(error);
            return error;
        }
        // Returns an error once if something can't work, and does nothing from then on.
        std::optional<std::string> draw(const Panel& panel, int outputWidth, int outputHeight);
        // The dark area behind all of Control Center's modules, which lie in this rectangle.
        std::optional<std::string> shade(const Panel& panel, int outputWidth, int outputHeight);

        // The selection in the app switcher: a grey that is added to the glass (dark) or takes light away (light).
        std::optional<std::string> chosen(const Panel& panel, int outputWidth, int outputHeight);

        // Takes light away, as CAPlusD does with the dots (a square) and the divider (1 point wide) of the light Dock.
        std::optional<std::string> subtract(const Panel& panel, int outputWidth, int outputHeight);

      private:
        struct Program {
            GLuint                                 id = 0;
            std::unordered_map<std::string, GLint> locations;
            GLint                                  at(const char* name);
        };
        struct Texture {
            GLuint id = 0;
            int    w = 0, h = 0, levels = 0;
            GLenum format = 0;
        };

        // The textures of one size of panel. Panels of different sizes in the same frame each keep their own.
        struct Textures {
            int      w = 0, h = 0, pw = 0, ph = 0, levels = 0;
            Texture  screen, base, pyramid, out, over;
            uint64_t used = 0;
        };

        void    init();
        bool    ready(std::optional<std::string>& error);
        Textures& textures(int w, int h, int pw, int ph, int levels);
        void    ensure(Texture& t, int w, int h, int levels, GLenum format, GLenum minFilter);
        void    target(const Texture& t, int level);
        void    halve(const Texture& source, int level);
        void    outline(const Panel& panel, float x, float y);
        void    menuWindow(const Panel& panel, int W, int H, float ox, float oy);

        bool    m_ready = false, m_failed = false;
        Texture m_shared; // the output before the first shape of a container
        GLuint  m_vao = 0, m_fbo = 0, m_readFbo = 0;
        Program m_capture, m_downsample, m_glass, m_present, m_shade, m_subtract, m_chosen, m_field, m_menu, m_row;
        Texture m_outline; // distance and normal of a menu with an arrow
        std::vector<Textures> m_textures;
        uint64_t              m_draws = 0;
    };
    void setAccent(const std::string& name);
}
