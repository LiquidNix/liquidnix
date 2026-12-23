#include <functional>
#include <map>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include "Glass.hpp"
#include "Corner.hpp"
#include "Gl.hpp"
#include "RoundShadow.hpp"
#include "Shadow.hpp"

#include <algorithm>
#include <array>
#include <cmath>

namespace {
    const unsigned char CAPTURE[] = {
#embed "../../prototype/glass_gpu/capture.frag"
    };
    const unsigned char DOWNSAMPLE[] = {
#embed "../../prototype/glass_gpu/downsample.frag"
    };
    const unsigned char GLASS[] = {
#embed "../../prototype/glass_gpu/glass.frag"
    };
    // Puts the y-up result back into Hyprland's y-down framebuffer.
    const char PRESENT[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER R"(
uniform sampler2D uResult;
uniform ivec2 uOrigin;     // framebuffer pixel of the result's top left corner
uniform float uAlpha;
uniform int uClip;         // 1: a menu's window, a rounded rectangle. 2: one with an arrow, whose distances are in uField
uniform vec4 uPanel;       // x, y, w, h of the menu
uniform float uRadius, uHeight;
uniform sampler2D uField;
uniform vec4 uFieldRect;   // y up
out vec4 color;
void main() {
    ivec2 p = ivec2(gl_FragCoord.xy) - uOrigin;
    float cover = 1.;
    if (uClip == 1) cover = clamp(.5 - corner(gl_FragCoord.xy - uPanel.xy, uPanel.zw, uRadius), 0., 1.);
    if (uClip == 2) cover = clamp(.5 - texelFetch(uField, ivec2(vec2(gl_FragCoord.x, uHeight - gl_FragCoord.y) - uFieldRect.xy), 0).x, 0., 1.);
    color = texelFetch(uResult, ivec2(p.x, textureSize(uResult, 0).y - 1 - p.y), 0) * uAlpha * cover;
})";

    // Distance to an outline of lines, negative inside, and its outward normal: what SwiftUI draws into the picture of a CASDFElementLayer for a
    // menu with an arrow.
    const char    FIELD[] = R"(#version 320 es
precision highp float;
uniform vec2 uOrigin;
uniform vec2 uPoint[224];
uniform int uCount;
out vec4 color;
void main() {
    vec2 p = gl_FragCoord.xy + uOrigin, near = vec2(0);
    float best = 1e12; bool inside = false;
    for (int i = 0; i < uCount; i++) {
        vec2 a = uPoint[i], b = uPoint[i + 1 == uCount ? 0 : i + 1], e = b - a, q = p - a - e * clamp(dot(p - a, e) / max(dot(e, e), 1e-9), 0., 1.);
        float d = dot(q, q);
        if (d < best) { best = d; near = q; }
        if ((a.y > p.y) != (b.y > p.y) && p.x < e.x * (p.y - a.y) / e.y + a.x) inside = !inside;
    }
    float d = sqrt(best), s = inside ? -1. : 1.;
    color = vec4(d * s, near * s / max(d, 1e-6), 1);
})";

    // What the window server adds to a menu: its shadow and the lines outside and inside its edge. A plain menu has a corner radius and gets the
    // formulas of a window (Shadow.cpp). One with an arrow has a path, and Spotlight's window no radius: their
    // shadow is a real blur, and their lines come from the neighbours of each pixel (simple_rim in QuartzCore).
    const char MENU[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER MACOS_ROUND_SHADOW R"(
uniform vec4 uPanel;       // x, y, w, h without the arrow, y down
uniform float uRadius, uHeight, uArrowX, uAlpha;
uniform bool uDrawn, uPath, uSoft;
uniform sampler2D uField;
uniform vec4 uFieldRect;   // y up
uniform float uSigma, uOffset, uDensity, uRim, uLine, uCut[5], uReach, uScale;
uniform vec2 uPoint[224];  // of the outline, y up, clockwise from the lower left on the screen: only for the rows of the shadow
uniform int uCount;
out vec4 color;
float cdf(float z) {       // of the normal distribution. Abramowitz & Stegun 7.1.26
    float x = abs(z) * .70710678, t = 1. / (1. + .3275911 * x);
    float e = 1. - t * (.254829592 + t * (-.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * exp(-x * x);
    return .5 + .5 * sign(z) * e;
}
)" MACOS_WIDE_CORNER R"(
float cover(vec2 p) {
    if (!uDrawn && uPath) return clamp(.5 - glass(p - uPanel.xy, uPanel.zw, uRadius), 0., 1.);
    if (!uDrawn) return clamp(.5 - corner(p - uPanel.xy, uPanel.zw, uRadius), 0., 1.);
    ivec2 at = ivec2(vec2(p.x, uHeight - p.y) - uFieldRect.xy);
    if (any(lessThan(at, ivec2(0))) || any(greaterThanEqual(at, ivec2(uFieldRect.zw)))) return 0.;
    return clamp(.5 - texelFetch(uField, at, 0).x, 0., 1.);
}
float blurred(vec2 p) {    // the outline blurred, summed over its lines (Green's theorem): exact along x
    float sum = 0.;
    for (int i = 0; i < uCount; i++) {
        vec2 a = uPoint[i], b = uPoint[i + 1 == uCount ? 0 : i + 1];
        if (a.y == b.y || min(a.y, b.y) > p.y + 4. * uSigma || max(a.y, b.y) < p.y - 4. * uSigma) continue;
        int n = int(clamp(ceil(abs(b.y - a.y) * 2. / uSigma), 1., 24.));
        float from = max(min(a.y, b.y), p.y - 4. * uSigma), to = min(max(a.y, b.y), p.y + 4. * uSigma), last = cdf((from - p.y) / uSigma), part = 0.;
        for (int k = 0; k < n; k++) {
            float y0 = mix(from, to, float(k) / float(n)), y1 = mix(from, to, float(k + 1) / float(n)), now = cdf((y1 - p.y) / uSigma);
            part += (now - last) * cdf((mix(a.x, b.x, (.5 * (y0 + y1) - a.y) / (b.y - a.y)) - p.x) / uSigma);
            last = now;
        }
        sum += b.y > a.y ? part : -part;
    }
    return abs(sum);
}
void main() {
    vec2 p = gl_FragCoord.xy, up = vec2(p.x, uHeight - p.y);
    float c = cover(p), dark = 0., line = 0., edge = 0.;
    if (uPath) {
        for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
            float a = cover(p + vec2(i, j)), far = sqrt(float(i * i + j * j)) - 1.;
            edge = max(edge, a * (uSoft ? 2. * normal(2. * clamp(far, 0., 1.)) : 1.));
            line = max(line, 1. - a);
        }
        line *= c;
        if (c < 1.) dark = blurred(up + vec2(0, uOffset));
    } else {
        float d = corner(p - uPanel.xy, uPanel.zw, uRadius);
        edge = rim(d, 1., uSoft);
        line = clamp(d + 1.5, 0., 1.) * c;
        if (c < 1.) dark = min(uPanel.z, uPanel.w) > 2. * uReach ? roundShadow(p - uPanel.xy - vec2(0, uOffset), uPanel.zw, uCut, uReach, uScale) : blurred(up + vec2(0, uOffset));
    }
    dark = (1. - (1. - dark * uDensity) * (1. - edge * uRim)) * (1. - c);
    line *= uLine;
    color = vec4(vec3(line), line + dark * (1. - line)) * uAlpha;
})";
    // LocalDimmingView in ControlCenter (0x1001303ec): black at 0.1, 100 larger than the box at the top and right, 40 at the left and bottom,
    // `blur(radius: 50)`, which is a Gaussian with sigma 50.
    const char SHADE[] = R"(#version 320 es
precision highp float;
uniform vec4 uRect;        // left, top, right, bottom of the black area, y down
uniform float uSigma, uAlpha;
out vec4 color;
float cdf(float x) { return .5 + .5 * sign(x) * sqrt(1. - exp(-.6366 * x * x)); }  // normal distribution, within .003
void main() {
    vec2 p = gl_FragCoord.xy, a = (p - uRect.xy) / uSigma, b = (p - uRect.zw) / uSigma;
    color = vec4(0, 0, 0, .1 * uAlpha * (cdf(a.x) - cdf(b.x)) * (cdf(a.y) - cdf(b.y)));
}
)";

    // How much light each pixel loses. The corners of the dot are Core Animation's antialiasing, as captured.
    const char SUBTRACT[] = R"(#version 320 es
precision highp float;
uniform vec4 uRect;
uniform float uAmount;
uniform int uRound;        // 1: a dot with one pixel a point. 2: with more, a circle
out vec4 color;
void main() {
    if (uRound == 2) { color = vec4(vec3(uAmount * clamp(.5 + (uRect.z - uRect.x) * .5 - distance(gl_FragCoord.xy, (uRect.xy + uRect.zw) * .5), 0., 1.)), 0); return; }
    bvec2 edge = bvec2(any(lessThan(abs(gl_FragCoord.x - uRect.xz), vec2(1))), any(lessThan(abs(gl_FragCoord.y - uRect.yw), vec2(1))));
    color = vec4(vec3(uAmount * (uRound == 0 ? 1. : all(edge) ? .419 : any(edge) ? .935 : 1.)), 0);
})";

    const char CHOSEN[] = "#version 320 es\nprecision highp float;\n" MACOS_CORNER R"(
uniform vec4 uRect;
uniform float uRadius, uAmount;
out vec4 color;
void main() { color = vec4(vec3(uAmount * clamp(.5 - corner(gl_FragCoord.xy - uRect.xy, uRect.zw, uRadius), 0., 1.)), 0); }
)";

    // The chosen row of a menu: layers over what is behind the menu's window, not over its glass. Drawn into the finished glass, so that both fade
    // as one window. y up, from the lower left of the copy.
    const char ROW[] = "#version 320 es\nprecision highp float;\n" R"(
uniform sampler2D uBehind;
uniform vec4 uRect;
uniform bool uOpen, uDark, uGrey;  // uOpen: the pointer is in this row's submenu
uniform vec3 uTint;           // of the wallpaper below
uniform vec3 uAccent;
uniform float uScale;
out vec4 color;
vec3 blurred(vec2 p) {      // Gaussian of 30 over the row alone, inputNormalizeEdges
    vec3 sum = vec3(0);
    float wy = 0., wx = 0., wide = 1800. * uScale * uScale, by = 3. * uScale;
    for (float y = 1.; y < uRect.w; y += by) wy += exp(-(y - p.y) * (y - p.y) / wide);
    for (float x = 1.; x < uRect.z; x += by) {
        float gx = exp(-(x - p.x) * (x - p.x) / wide);
        wx += gx;
        for (float y = 1.; y < uRect.w; y += by) sum += gx * exp(-(y - p.y) * (y - p.y) / wide) * texelFetch(uBehind, ivec2(uRect.xy + vec2(x, y)), 0).rgb;
    }
    return sum / (wx * wy);
}
void main() {
    vec2 p = gl_FragCoord.xy - uRect.xy;
    vec2 q = abs(p - uRect.zw * .5) - uRect.zw * .5 + 7. * uScale;     // radius 7, circular
    float cover = clamp(.5 - (min(max(q.x, q.y), 0.) + length(max(q, vec2(0))) - 7. * uScale), 0., 1.);
    vec3 b = blurred(p);
    vec3 grey = vec3(dot(b, vec3(.2126, .7152, .0722))), c;
    if (uGrey && !uOpen) {                                   // the accent "graphite" has no colour
        c = clamp(mix(grey, b, uDark ? 2.2 : 2.1), 0., 1.);
        c = uDark ? max(mix(c, vec3(.1569), .8), vec3(.14)) + .25 : min(mix(c, vec3(.9647), .84) - .25, vec3(.915));
    } else if (uOpen) {
        c = clamp(mix(grey, b, uDark ? 2.2 : 2.1), 0., 1.);
        c = uDark ? mix(c, vec3(.1569), .7) + .1 : mix(c, vec3(.9646, .9648, .9646), .72) - .1;
        c = uDark ? max(c, vec3(.14)) : min(c, vec3(.915));
        c = mix(c, uTint, .05);
    } else {
        vec3 accent = uAccent;
        c = (1. - 2. * accent) * grey * grey + 2. * accent * grey; // softLightBlendMode
        c = mix(c, accent, .75);
    }
    color = vec4(clamp(c, 0., 1.) * cover, cover);
})";

    // Tint of a menu's chosen row
    std::string          g_accent = "blue";
    std::array<float, 3> accentOf(const std::string& name, bool dark) {
        static const std::map<std::string, std::array<std::array<float, 3>, 2>> ALL = {
            {"blue", {{{0.03922F, 0.5098F, 1}, {0.0902F, 0.4824F, 0.898F}}}},
            {"purple", {{{0.63704F, 0.10863F, 0.65119F}, {0.79961F, 0.17872F, 0.79706F}}}},
            {"pink", {{{0.92172F, 0.31888F, 0.59918F}, {0.90136F, 0.29313F, 0.57044F}}}},
            {"red", {{{0.8663F, 0.12782F, 0.15545F}, {0.9347F, 0.25044F, 0.2678F}}}},
            {"orange", {{{0.96343F, 0.4426F, 0}, {0.95836F, 0.44973F, 0}}}},
            {"yellow", {{{0.94292F, 0.70589F, 0.0085145F}, {0.91605F, 0.68908F, 0.01638F}}}},
            {"green", {{{0.26293F, 0.68712F, 0.12949F}, {0.29619F, 0.69554F, 0.17601F}}}},
        };
        const auto it = ALL.find(name);
        return (it == ALL.end() ? ALL.at("blue") : it->second)[dark];
    }
    constexpr int MARGIN = 4; // of the distances around a menu with an arrow
    float      sat(float x) { return std::clamp(x, 0.F, 1.F); }
    float      ramp(float x, float a, float b) { return sat((x - a) / (b - a)); }

}

MacGlass::Inputs MacGlass::dockInputs(float s, bool dark) {
    static constexpr float DARK[15]  = {1.215, -.2862, -.0288, 0, .3, -.085, 1.0139, -.0289, 0, .3, -.0851, -.286, 1.2711, 0, .3};
    static constexpr float LIGHT[15] = {1.0193, -.608, -.0613, 0, .65, -.1807, .5921, -.0614, 0, .65, -.1808, -.6079, 1.1386, 0, .65};
    Inputs                 v;
    v.innerAmount       = -std::min(60.F, .42F * s);
    v.innerHeight       = std::min(20.F, .127F * s);
    v.refractionOpacity = .2F;
    v.blurRadius        = 2 + ramp(s, 48, 120);
    v.blurDistance[0]   = -.5F * s;
    v.faceWhite         = .9F;
    v.faceBlack         = dark ? .075F : .15F;
    v.faceSaturation    = dark ? 1.06F : 1.05F;
    v.faceFill          = dark ? Color4{0, 0, 0, .1F} : Color4{1, 1, 1, .1F};
    v.shadowAmount      = std::min(75.F, .625F * s);
    v.shadowHeight      = .4F * s;
    v.shadowOpacity     = dark ? .05F : .15F;
    v.shadowRadius      = 24;
    v.shadowSaturation  = 1.2F;
    v.shadowFill        = {0, 0, 0, .1F};
    v.sdrShadowOpacity  = .08F + .16F * ramp(s, 48, 160);
    std::copy_n(dark ? DARK : LIGHT, 15, v.rimMatrix);
    return v;
}

static float mix(float a, float b, float t) {
    return a + (b - a) * t;
}

MacGlass::Inputs MacGlass::regularInputs(float s, bool dark, bool medium) {
    static constexpr float DARK[15]  = {2.6492, -1.1803, -.1189, 0, .15, -.3507, 1.8199, -.1192, 0, .15, -.3509, -1.1799, 2.8809, 0, .15};
    static constexpr float LIGHT[15] = {1.2024, -1.0014, -.101, 0, .9, -.2976, .4987, -.1011, 0, .9, -.2977, -1.0012, 1.3989, 0, .9};
    const bool             small = s <= 64 && !medium;
    const float            grow = ramp(s, 48, 160), body = ramp(s, 64, 160), ink = dark ? 0 : 1;
    Inputs                 v;
    v.step              = 4;
    v.innerAmount       = -std::min(60.F, .8F * s);
    v.innerHeight       = std::min(20.F, .25F * s);
    v.outerAmount       = .2F * s;
    v.outerHeight       = .125F * s;
    v.refractionOpacity = .3F;
    v.blurRadius        = mix(4.F / 3, 4, grow);
    v.blurDistance[0]   = -.5F * s;
    v.shadowAmount      = std::min(75.F, .625F * s);
    v.shadowHeight      = .4F * s;
    v.shadowOpacity     = mix(dark ? .4F : .5F, .25F, grow);
    v.shadowRadius      = 24;
    v.shadowWhite       = dark ? .5F : 1;
    v.shadowSaturation  = dark ? 1 : 1.8F;
    v.shadowFill        = dark ? Color4{} : Color4{0, 0, 0, small ? .05F : .12F};
    v.sdrShadowOpacity  = mix(.08F, .24F, grow);
    v.outputMaximum     = 6.44278F + 7.2F * std::log(200 * v.shadowOpacity - 1);
    v.marginWidth       = small ? .2F * s : std::max(.35F * s, v.shadowAmount + 8);
    v.faceWhite         = small ? (dark ? .45F : 1.03F) : (dark ? .6F : 1.03F);
    v.faceBlack         = small ? (dark ? .1F : .85F) : (dark ? .2F : .5F);
    v.faceFill          = {ink, ink, ink, small ? .25F : .4F};
    v.clamp             = dark ? 1 : 1.069608F;
    v.rimSpread         = mix(1.5707963F, 2.7925268F, ramp(s, 166, 201.3F));
    v.bleedAmount = v.bleedHeight = .35F * s;
    v.bleedDarken                 = !dark;
    v.bleedWhite                  = dark ? .5F : 1;
    v.bleedBlack                  = dark ? 0 : .9F;
    v.bleedSaturation             = dark ? 1 : 1.2F;
    if (!small) {
        v.ovalization      = .5F;
        v.shadowBlurRadius = 40;
        v.shadowVibrancy   = body;
        v.bleedOpacity     = (dark ? .8F : .5F) * body;
        v.bleedBlurRadius  = std::min(160.F, .7F * s);
    }
    std::copy_n(dark ? DARK : LIGHT, 15, v.rimMatrix);
    return v;
}

MacGlass::Inputs MacGlass::controlCenterInputs(float s) {
    static constexpr float RIM[15] = {1.2055, -.8226, -.0829, 0, .9, -.2445, .6275, -.083, 0, .9, -.2446, -.8224, 1.367, 0, .9};
    Inputs                 v;
    v.marginWidth = v.outerAmount = .0714F * s;
    v.outerHeight                 = .0357F * s;
    v.innerAmount                 = -80;
    v.innerHeight                 = std::min(25.F, .3125F * s);
    v.refractionOpacity           = .1525F;
    v.blurRadius                  = 4;
    v.blurOpacity[1]              = .1F;
    v.blurDistance[0]             = -100;
    v.faceWhite                   = .8F;
    v.faceBlack                   = .125F;
    v.faceSaturation              = 1.3F;
    v.shadowAmount                = std::min(75.F, .625F * s);
    v.shadowHeight                = .4F * s;
    v.shadowSaturation            = 1.2F;
    v.shadowFill                  = {0, 0, 0, .1F};
    v.sdrShadowOpacity            = mix(.08F, .24F, ramp(s, 48, 160));
    v.curvature                   = 1;
    std::copy_n(RIM, 15, v.rimMatrix);
    return v;
}

MacGlass::Inputs MacGlass::noticeInputs(float s, bool dark) {
    Inputs v = regularInputs(s, dark);
    v.shadowVibrancy = 1; // Material._GlassVariant.notificationCenter
    return v;
}

// LiftPortalView's glass while it is held (DesignLibrary), for AppKit's and SwiftUI's sliders and switches alike.
MacGlass::Inputs MacGlass::knobInputs(float s) {
    static constexpr float KNOB_KEY[15]  = {2.0173, -1.2875, -.1298, 0, -.6, -.2588, .7526, -.0879, 0, -.0822, -.1914, -.6436, 1.135, 0, .2};
    static constexpr float KNOB_FILL[15] = {1.2874, -.7153, -.0721, 0, .75, -.2126, .7848, -.0722, 0, .75, -.2127, -.7151, 1.4278, 0, .75};
    Inputs v;
    v.step             = 1;
    v.innerAmount      = -.5F * s;
    v.innerHeight      = .18F * s;
    v.blurRadius       = 2;
    v.blurOpacity[0]   = 0;
    v.blurOpacity[1]   = .25F;
    v.blurOpacity[2]   = .6F;
    v.blurOpacity[3]   = .8F;
    v.blurDistance[0]  = -10;
    v.blurDistance[1]  = 0;
    v.faceBlack        = .1F;
    v.shadowAmount     = .25F * s;
    v.shadowOpacity    = .18F;
    v.shadowRadius     = 8;
    v.shadowOffsetY    = 7;
    v.shadowFill       = {.3375F, .445147F, .5625F, 1};
    v.sdrShadowOpacity = .08F;
    v.outputMaximum    = 10.6804F;
    v.curvature        = 1;
    v.fringe           = s / 19;
    v.fringeAngle      = -.2617994F;
    v.fringeStart      = -.2F * s;
    v.fillSpread       = 3.4906585F;
    v.fillAmount       = .25F;
    std::copy_n(KNOB_KEY, 15, v.rimMatrix);
    std::copy_n(KNOB_FILL, 15, v.fillMatrix);
    return v;
}

MacGlass::Inputs MacGlass::labelInputs(float s, bool dark) {
    Inputs v = regularInputs(s, dark, true); // its size class is minimum(medium)
    v.innerHeight = 5;
    v.ovalization = 0;
    return v;
}

MacGlass::Inputs MacGlass::menuInputs(float s, bool dark, bool arrow) {
    Inputs v = regularInputs(s, dark);
    if (arrow)
        v.innerHeight = 5, v.ovalization = 0;
    return v;
}

MacGlass::Panel MacGlass::scaled(Panel p, float s) {
    const auto snap = [s, free = p.free](float& at, float& size) {
        if (free) {
            at *= s, size *= s;
            return;
        }
        const float from = std::round(at * s);
        size = std::round((at + size) * s) - from, at = from;
    };
    const float x = p.x, y = p.y;
    snap(p.x, p.w), snap(p.y, p.h);
    p.scale = s, p.radius *= s, p.spacing *= s;
    p.arrowX = p.arrowSide == Side::Bottom ? p.x + (p.arrowX - x) * s : p.y + (p.arrowX - y) * s;
    for (auto& e : p.shapes)
        snap(e.x, e.w), snap(e.y, e.h), e.radius *= s;
    for (auto& e : p.rows)
        snap(e.x, e.w), snap(e.y, e.h);
    Inputs& in = p.inputs;
    for (float* v : {&in.marginWidth, &in.innerAmount, &in.innerHeight, &in.outerAmount, &in.outerHeight, &in.blurRadius, &in.outputMaximum, &in.shadowAmount, &in.shadowHeight,
                     &in.shadowRadius, &in.shadowOffsetY, &in.shadowBlurRadius, &in.bleedAmount, &in.bleedHeight, &in.bleedBlurRadius,
                     &in.fringe, &in.fringeStart})
        *v *= s;
    for (float& v : in.blurDistance)
        v *= s;
    in.refraction0 = -s, in.refraction1 = 1 - s; // a ramp of one pixel
    return p;
}

GLint MacGlass::Renderer::Program::at(const char* name) {
    auto it = locations.find(name);
    if (it == locations.end())
        it = locations.emplace(name, glGetUniformLocation(id, name)).first;
    return it->second;
}

void MacGlass::Renderer::init() {
    glGenVertexArrays(1, &m_vao);
    glGenFramebuffers(1, &m_fbo);
    glGenFramebuffers(1, &m_readFbo);
    glGenFramebuffers(1, &m_readFbo);
    m_capture.id    = Gl::compile((const char*)CAPTURE, sizeof(CAPTURE));
    m_downsample.id = Gl::compile((const char*)DOWNSAMPLE, sizeof(DOWNSAMPLE));
    m_glass.id      = Gl::compile((const char*)GLASS, sizeof(GLASS));
    m_present.id    = Gl::compile(PRESENT, sizeof(PRESENT) - 1);
    m_shade.id      = Gl::compile(SHADE, sizeof(SHADE) - 1);
    m_subtract.id   = Gl::compile(SUBTRACT, sizeof(SUBTRACT) - 1);
    m_chosen.id     = Gl::compile(CHOSEN, sizeof(CHOSEN) - 1);
    m_field.id      = Gl::compile(FIELD, sizeof(FIELD) - 1);
    m_menu.id       = Gl::compile(MENU, sizeof(MENU) - 1);
    m_row.id        = Gl::compile(ROW, sizeof(ROW) - 1);
    m_ready         = true;
}

MacGlass::Renderer::~Renderer() {
    for (auto* p : {&m_capture, &m_downsample, &m_glass, &m_present, &m_shade, &m_subtract, &m_chosen, &m_field, &m_menu, &m_row})
        glDeleteProgram(p->id);
    for (auto& set : m_textures)
        for (auto* t : {&set.screen, &set.base, &set.pyramid, &set.out, &set.over})
            glDeleteTextures(1, &t->id);
    glDeleteTextures(1, &m_outline.id);
    glDeleteFramebuffers(1, &m_fbo);
    glDeleteFramebuffers(1, &m_readFbo);
    glDeleteTextures(1, &m_shared.id);
    glDeleteFramebuffers(1, &m_readFbo);
    glDeleteVertexArrays(1, &m_vao);
}

// The set for this size, or the one that was not needed for the longest time.
MacGlass::Renderer::Textures& MacGlass::Renderer::textures(int w, int h, int pw, int ph, int levels) {
    constexpr size_t MOST = 24;
    auto             it   = std::ranges::find_if(m_textures, [&](const auto& t) { return t.w == w && t.h == h && t.pw == pw && t.ph == ph && t.levels == levels; });
    if (it == m_textures.end()) {
        // A panel that changes its size takes over its own set of the last frame or an older one.
        it = std::ranges::min_element(m_textures, {}, &Textures::used);
        if (m_textures.size() < MOST && (it == m_textures.end() || m_draws - it->used < MOST))
            it = m_textures.insert(m_textures.end(), Textures{});
    }
    it->w = w, it->h = h, it->pw = pw, it->ph = ph, it->levels = levels, it->used = ++m_draws;
    return *it;
}

// Reallocates only when the size changes. Leaves the texture bound on the active unit.
void MacGlass::Renderer::ensure(Texture& t, int w, int h, int levels, GLenum format, GLenum minFilter) {
    if (t.id && t.w == w && t.h == h && t.levels == levels && t.format == format) {
        glBindTexture(GL_TEXTURE_2D, t.id);
        return;
    }
    glDeleteTextures(1, &t.id);
    glGenTextures(1, &t.id);
    glBindTexture(GL_TEXTURE_2D, t.id);
    glTexStorage2D(GL_TEXTURE_2D, levels, format, w, h);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, minFilter);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, minFilter == GL_NEAREST ? GL_NEAREST : GL_LINEAR);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    t.w = w, t.h = h, t.levels = levels, t.format = format;
}

void MacGlass::Renderer::target(const Texture& t, int level) {
    glBindFramebuffer(GL_FRAMEBUFFER, m_fbo);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, t.id, level);
    glViewport(0, 0, std::max(1, t.w >> level), std::max(1, t.h >> level));
}

void MacGlass::Renderer::halve(const Texture& source, int level) {
    glActiveTexture(GL_TEXTURE3);
    glBindTexture(GL_TEXTURE_2D, source.id);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_BASE_LEVEL, level);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, level);
    Gl::triangle();
}

bool MacGlass::Renderer::ready(std::optional<std::string>& error) {
    try {
        if (!m_ready)
            init();
        return true;
    } catch (const std::exception& e) {
        m_failed = true;
        error    = e.what();
        return false;
    }
}

// How far a side of the glass is from being a capsule's.
float MacGlass::wide(float size, float radius) { return radius > 0 ? sat(2.89156F - 1.44578F * size / (1.528665F * radius)) : 1; }

// glass() in MENU: the distance of a point, counted from the lower left corner.
static float glassDistance(float w, float h, float r, float px, float py) {
    const float K = 1.528665F, R = K * r, a = MacGlass::wide(w, r), b = MacGlass::wide(h, r);
    const float qx = std::abs(px - w / 2) - w / 2, qy = std::abs(py - h / 2) - h / 2, in = std::lerp(R, r, std::max(a, b));
    const float ux = std::max(0.F, (qx + R) / R), uy = std::max(0.F, (qy + R) / R), hi = std::max(ux, uy), t = hi > 0 ? std::min(ux, uy) / hi : 0;
    const float len = std::hypot(ux, uy), g = uy > ux ? 1 : -1, c = (((3.15601F - .926054F * t) * t - 3.64122F) * t + 1.26803F) * t + .268531F;
    const float s1 = len + 1 - 1 / (1 - t * t * std::min(len, 1.F) * c), s2 = .654165F * std::hypot(std::max(0.F, K * ux - .528665F), std::max(0.F, K * uy - .528665F)) + .345835F;
    return std::min(std::max(qx, qy) + in, 0.F) + R * (std::lerp(std::lerp(s1, s2, a), std::lerp(s1, s2, b), sat(.5F - g + g * t)) - 1);
}

using Point = std::array<float, 2>;
// A corner of that shape at 0, 0 as points, from the left side to the lower side.
static std::vector<Point> glassCorner(float w, float h, float r, int steps) {
    const float        reach = std::min({1.528665F * r, w / 2, h / 2});
    std::vector<Point> corner;
    for (int i = 0; i <= steps; i++) {
        const float angle = M_PI_2 * i / steps, dx = std::cos(angle), dy = std::sin(angle);
        float       near = 0, far = std::min(dx > 0 ? reach / dx : 1e9F, dy > 1e-6F ? reach / dy : 1e9F); // to the box around the glass
        for (int k = 0; k < 20; k++) {
            const float middle = (near + far) / 2;
            (glassDistance(w, h, r, reach - dx * middle, reach - dy * middle) < 0 ? near : far) = middle;
        }
        corner.push_back({reach - dx * near, reach - dy * near});
    }
    return corner;
}

// The same outline as points. x, y: its lower left corner. Points up.
static std::vector<float> glassOutline(const MacGlass::Panel& panel, float x, float y, int steps) {
    const float w = panel.w, h = panel.h, r = panel.radius;
    const auto  corner = glassCorner(w, h, r, steps);
    std::vector<float> flat;
    const auto         add = [&](float px, float py) { flat.push_back(x + px), flat.push_back(y + py); };
    for (const auto& c : corner)
        add(c[0], c[1]);
    for (auto c = corner.rbegin(); c != corner.rend(); ++c)
        add(w - (*c)[0], (*c)[1]);
    for (const auto& c : corner)
        add(w - c[0], h - c[1]);
    for (auto c = corner.rbegin(); c != corner.rend(); ++c)
        add((*c)[0], h - (*c)[1]);
    return flat;
}

// The outline of a menu in lines: the glass's own corners, and an arrow of straight sides between a round tip and round feet. Those four numbers describe the
// arrow of CoreUI's CUICreateMenuPath to a hundredth of a point. x, y: the lower left corner. Points up.
static std::vector<float> menuOutline(const MacGlass::Panel& panel, float x, float y, bool arrow, int steps) {
    using MacGlass::Side;
    constexpr float HALF = 14.39F, FOOT = 7.8F, TIP = 5.46F, STEEP = .88168F; // half its width, the radii, and the angle of the sides
    // An arrow at a side is made below, and turned at the end.
    const auto  side = arrow ? panel.arrowSide : Side::Bottom;
    const bool  turned = side != Side::Bottom;
    const float u = panel.scale, w = (turned ? panel.h : panel.w) / u, h = (turned ? panel.w : panel.h) / u, deep = arrow ? MacGlass::MENU_ARROW : 0; // in points
    const float middle = (!turned ? panel.arrowX - panel.x : side == Side::Left ? panel.arrowX - panel.y : panel.y + panel.h - panel.arrowX) / u;
    const auto  corner = glassCorner(w, h, panel.radius / u, 3 * steps);
    // From the side of the menu to the arrow, which is `at` away from it. y down from the edge with the arrow, which macOS calls the top
    const auto toArrow = [&](float at) {
        std::vector<Point> half;
        const Point        side = {at - HALF + FOOT * std::sin(STEEP), -FOOT * (1 - std::cos(STEEP))}; // here its straight side begins
        if (!arrow || at >= corner.back()[0] + HALF) {
            half = corner;
            for (int i = 0; arrow && i <= steps; i++)
                half.push_back({at - HALF + FOOT * std::sin(STEEP * i / steps), -FOOT * (1 - std::cos(STEEP * i / steps))});
            return half;
        }
        // No room for the foot: the corner is left where it is almost level, and one curve leads from there into the arrow's side. How far its two handles
        // reach is known for arrows at 14 and 27, and taken as linear between them.
        const float share = (at - 14) / 13, out = std::lerp(-6.06F, 3.22F, share), in = std::lerp(4.F, 4.09F, share), level = .305F;
        for (const auto& c : corner)
            if (c[0] <= .4131F * corner.back()[0])
                half.push_back(c);
        const Point a = half.back(), b = {a[0] + out * std::cos(level), a[1] - out * std::sin(level)}, c = {side[0] - in * std::cos(STEEP), side[1] + in * std::sin(STEEP)};
        for (int i = 1; i <= steps; i++) {
            const float t = i / (float)steps;
            Point       p;
            for (int k = 0; k < 2; k++)
                p[k] = std::lerp(std::lerp(std::lerp(a[k], b[k], t), std::lerp(b[k], c[k], t), t), std::lerp(std::lerp(b[k], c[k], t), std::lerp(c[k], side[k], t), t), t);
            half.push_back(p);
        }
        return half;
    };
    auto points = toArrow(middle);
    for (int i = -steps; arrow && i <= steps; i++)
        points.push_back({middle + TIP * std::sin(STEEP * i / steps), TIP - deep - TIP * std::cos(STEEP * i / steps)});
    const auto right = toArrow(w - middle);
    for (auto p = right.rbegin(); p != right.rend(); ++p)
        points.push_back({w - (*p)[0], (*p)[1]});
    for (const auto& c : corner)
        points.push_back({w - c[0], h - c[1]});
    for (auto c = corner.rbegin(); c != corner.rend(); ++c)
        points.push_back({(*c)[0], h - (*c)[1]});
    std::vector<float> flat;
    for (const auto& p : points)
        if (side == Side::Bottom)
            flat.push_back(x + p[0] * u), flat.push_back(y + (deep + p[1]) * u);
        else if (side == Side::Left)
            flat.push_back(x + (deep + p[1]) * u), flat.push_back(y + (w - p[0]) * u);
        else
            flat.push_back(x + (h - p[1]) * u), flat.push_back(y + p[0] * u);
    return flat;
}

// The outline of shapes that melt into each other (shape() in glass.frag), for the blur of their shadow: found on a grid, because it can be in several
// pieces. All are one line for the shader; the way to a piece and back adds nothing to its sum. Points up. H: of the output.
static std::vector<float> meltedOutline(const MacGlass::Panel& panel, int H) {
    using Point = std::array<float, 2>;
    const float     STEP = 4 * panel.scale;
    constexpr int   MOST = 224; // uPoint
    const float     x0 = panel.x - STEP, y0 = H - panel.y - panel.h - STEP;
    const int       nx = (int)std::ceil(panel.w / STEP) + 3, ny = (int)std::ceil(panel.h / STEP) + 3;
    const auto      distance = [&](float x, float y) {
        float d = 1e4F, nX = 0, nY = 0;
        bool  first = true;
        for (const auto& s : panel.shapes) {
            const float px = x - s.x, py = y - (H - s.y - s.h);
            const auto  at = [&](float dx, float dy) { return glassDistance(s.w, s.h, s.radius, px + dx, py + dy); };
            const float e = at(0, 0), mx = at(.5F, 0) - at(-.5F, 0), my = at(0, .5F) - at(0, -.5F);
            if (first) {
                d = e, nX = mx, nY = my, first = false;
                continue;
            }
            const float k = sat(.5F - .5F * (mx * nX + my * nY)) * panel.spacing, t = k > 0 ? sat(.5F * (d - e) / k + .5F) : d >= e;
            d = std::lerp(d, e, t) - k * t * (1 - t), nX = std::lerp(nX, mx, t), nY = std::lerp(nY, my, t);
        }
        return d;
    };
    std::vector<float> value(nx * ny);
    for (int j = 0; j < ny; j++)
        for (int i = 0; i < nx; i++)
            value[j * nx + i] = distance(x0 + i * STEP, y0 + j * STEP);
    // Marching squares with the inside on the left. A side of a cell: 2 * its lower left point, + 1 if it goes up.
    std::map<int, int> next;
    const auto         point = [&](int side) {
        const int   a = side / 2, b = a + (side % 2 ? nx : 1), i = a % nx, j = a / nx;
        const float t = value[a] / (value[a] - value[b]);
        return side % 2 ? Point{x0 + i * STEP, y0 + (j + t) * STEP} : Point{x0 + (i + t) * STEP, y0 + j * STEP};
    };
    for (int j = 0; j + 1 < ny; j++)
        for (int i = 0; i + 1 < nx; i++) {
            const int a = j * nx + i, B = 2 * a, L = 2 * a + 1, R = 2 * (a + 1) + 1, T = 2 * (a + nx);
            switch ((value[a] < 0) | (value[a + 1] < 0) << 1 | (value[a + nx + 1] < 0) << 2 | (value[a + nx] < 0) << 3) {
                case 1: next[B] = L; break;
                case 2: next[R] = B; break;
                case 3: next[R] = L; break;
                case 4: next[T] = R; break;
                case 5: next[B] = L, next[T] = R; break;
                case 6: next[T] = B; break;
                case 7: next[T] = L; break;
                case 8: next[L] = T; break;
                case 9: next[B] = T; break;
                case 10: next[R] = B, next[L] = T; break;
                case 11: next[R] = T; break;
                case 12: next[L] = R; break;
                case 13: next[B] = R; break;
                case 14: next[L] = B; break;
                default: break;
            }
        }
    std::vector<std::vector<Point>> pieces;
    while (!next.empty()) {
        auto& piece = pieces.emplace_back();
        for (int side = next.begin()->first;;) {
            const auto found = next.find(side);
            if (found == next.end())
                break;
            piece.push_back(point(side));
            side = found->second;
            next.erase(found);
        }
    }
    for (float loose = .1F * panel.scale;; loose *= 1.5F) { // leaves out points that are this close to the line without them
        std::vector<float> flat;
        Point              start{};
        for (const auto& piece : pieces) {
            std::vector<Point>                    kept;
            std::function<void(size_t, size_t)> split = [&](size_t a, size_t b) {
                const auto  p = piece[a], q = piece[b % piece.size()];
                const float dx = q[0] - p[0], dy = q[1] - p[1], len = std::hypot(dx, dy);
                float       worst = 0;
                size_t      where = 0;
                for (size_t i = a + 1; i < b; i++) {
                    const float ex = piece[i][0] - p[0], ey = piece[i][1] - p[1], off = len > 1e-3F ? std::abs(ex * dy - ey * dx) / len : std::hypot(ex, ey);
                    if (off > worst)
                        worst = off, where = i;
                }
                if (worst <= loose)
                    return kept.push_back(p);
                split(a, where), split(where, b);
            };
            split(0, piece.size());
            if (flat.empty())
                start = kept[0];
            else
                flat.insert(flat.end(), {start[0], start[1]});
            for (const auto& p : kept)
                flat.insert(flat.end(), {p[0], p[1]});
            flat.insert(flat.end(), {kept[0][0], kept[0][1]});
        }
        if (flat.size() <= 2 * MOST)
            return flat;
    }
}

// Leaves the texture on unit 3.
void MacGlass::Renderer::outline(const Panel& panel, float x, float y) {
    const auto points = menuOutline(panel, x, y, true, 12);
    glActiveTexture(GL_TEXTURE3);
    const bool below = panel.arrowSide == Side::Bottom;
    const float deep = MENU_ARROW * panel.scale;
    ensure(m_outline, std::ceil(panel.w + (below ? 0 : deep)) + 2 * MARGIN, std::ceil(panel.h + (below ? deep : 0)) + 2 * MARGIN, 1, GL_RGBA16F, GL_LINEAR);
    glUseProgram(m_field.id);
    glUniform2f(m_field.at("uOrigin"), std::floor(x) - MARGIN, std::floor(y) - MARGIN);
    glUniform2fv(m_field.at("uPoint"), points.size() / 2, points.data());
    glUniform1i(m_field.at("uCount"), points.size() / 2);
    target(m_outline, 0);
    Gl::triangle();
}

void MacGlass::Renderer::menuWindow(const Panel& panel, int W, int H, float x, float y) {
    const bool melted = !panel.shapes.empty(), drawn = panel.arrow == Arrow::Drawn;
    const float u = panel.scale;
    auto        style = MacShadow::menuStyle(panel.dark);
    style.sigma *= u, style.offset *= u; // its lines are one pixel on any display (Shadow.cpp)
    const auto round = RoundShadow::shape(panel.radius, style.sigma);
    const bool path   = !drawn && panel.window == Window::Path;
    const auto points = melted ? meltedOutline(panel, H) : path ? glassOutline(panel, x, y, 24) : menuOutline(panel, x, y, drawn, 4);
    auto&      g      = m_menu;
    const float reach = 4 * style.sigma + style.offset + (drawn ? MENU_ARROW * u : 0);
    glUseProgram(g.id);
    glUniform4f(g.at("uPanel"), panel.x, panel.y, panel.w, panel.h);
    glUniform1f(g.at("uRadius"), panel.radius);
    glUniform1f(g.at("uHeight"), H);
    glUniform1f(g.at("uAlpha"), panel.alpha);
    glUniform1i(g.at("uDrawn"), drawn || melted);
    glUniform1i(g.at("uPath"), drawn || path);
    glUniform2f(g.at("uWide"), MacGlass::wide(panel.w, panel.radius), MacGlass::wide(panel.h, panel.radius));
    glUniform1i(g.at("uSoft"), style.soft);
    glUniform1i(g.at("uField"), 3);
    glUniform4f(g.at("uFieldRect"), std::floor(x) - MARGIN, std::floor(y) - MARGIN, m_outline.w, m_outline.h);
    glUniform1f(g.at("uSigma"), style.sigma);
    glUniform1f(g.at("uOffset"), style.offset);
    glUniform1f(g.at("uDensity"), style.density);
    glUniform1f(g.at("uRim"), style.rim);
    glUniform1f(g.at("uLine"), style.line);
    glUniform1fv(g.at("uCut"), 5, round.cut.data());
    glUniform1f(g.at("uReach"), round.reach);
    glUniform1f(g.at("uScale"), round.scale);
    glUniform2fv(g.at("uPoint"), points.size() / 2, points.data());
    glUniform1i(g.at("uCount"), points.size() / 2);
    glScissor(std::floor(panel.x - reach), std::floor(panel.y - reach), std::ceil(panel.w + 2 * reach), std::ceil(panel.h + 2 * reach));
    Gl::triangle();
}

std::optional<std::string> MacGlass::Renderer::shade(const Panel& panel, int W, int H) {
    const float x = panel.x, y = panel.y, w = panel.w, h = panel.h, u = panel.scale;
    std::optional<std::string> error;
    if (m_failed || w < 1 || h < 1)
        return error;
    Gl::StateGuard state;
    if (!ready(error))
        return error;
    const float REACH = (40 + 4 * 50) * u;
    glBindVertexArray(m_vao);
    glUseProgram(m_shade.id);
    glUniform4f(m_shade.at("uRect"), x - 40 * u, y - 100 * u, x + w + 100 * u, y + h + 40 * u);
    glUniform1f(m_shade.at("uSigma"), 50 * u);
    glUniform1f(m_shade.at("uAlpha"), panel.alpha);
    glViewport(0, 0, W, H);
    const int left = std::max(0.F, x - REACH);
    glEnable(GL_SCISSOR_TEST);
    glScissor(left, 0, W - left, std::min((float)H, y + h + REACH)); // the framebuffer's y points down
    glEnable(GL_BLEND);
    glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
    Gl::triangle();
    return error;
}

std::optional<std::string> MacGlass::Renderer::subtract(const Panel& panel, int W, int H) {
    const float x = panel.x, y = panel.y, w = panel.w, h = panel.h;
    const bool  dot = w > 1.5F * panel.scale;
    std::optional<std::string> error;
    if (m_failed)
        return error;
    Gl::StateGuard state;
    if (!ready(error))
        return error;
    // Greys of the light Dock (0x10014f4aa): .501961 for the dot, .776471 for the divider. CAPlusD adds the colour and takes 1 away.
    glBindVertexArray(m_vao);
    glUseProgram(m_subtract.id);
    glUniform4f(m_subtract.at("uRect"), x, y, x + w, y + h);
    glUniform1f(m_subtract.at("uAmount"), (dot ? 1 - .501961F : 1 - .776471F) * panel.alpha);
    glUniform1i(m_subtract.at("uRound"), !dot ? 0 : panel.scale == 1 ? 1 : 2);
    glViewport(0, 0, W, H);
    glEnable(GL_SCISSOR_TEST);
    glScissor(x, y, w, h);
    glEnable(GL_BLEND);
    glBlendEquation(GL_FUNC_REVERSE_SUBTRACT);
    glBlendFunc(GL_ONE, GL_ONE);
    Gl::triangle();
    glBlendEquation(GL_FUNC_ADD);
    return error;
}

std::optional<std::string> MacGlass::Renderer::chosen(const Panel& panel, int W, int H) {
    std::optional<std::string> error;
    if (m_failed || panel.w < 1 || panel.h < 1 || panel.alpha <= 0)
        return error;
    Gl::StateGuard state;
    if (!ready(error))
        return error;
    // The Dock's material control 2 (0x10014f4aa): .254902 with plusL in the dark appearance, .776471 with plusD in the light one.
    glBindVertexArray(m_vao);
    glUseProgram(m_chosen.id);
    glUniform4f(m_chosen.at("uRect"), panel.x, panel.y, panel.w, panel.h);
    glUniform1f(m_chosen.at("uRadius"), panel.radius);
    glUniform1f(m_chosen.at("uAmount"), (panel.dark ? .254902F : 1 - .776471F) * panel.alpha);
    glViewport(0, 0, W, H);
    glEnable(GL_SCISSOR_TEST);
    glScissor(panel.x, panel.y, std::ceil(panel.w), std::ceil(panel.h));
    glEnable(GL_BLEND);
    glBlendEquation(panel.dark ? GL_FUNC_ADD : GL_FUNC_REVERSE_SUBTRACT);
    glBlendFunc(GL_ONE, GL_ONE);
    Gl::triangle();
    glBlendEquation(GL_FUNC_ADD);
    return error;
}

std::optional<std::string> MacGlass::Renderer::draw(const Panel& panel, int W, int H) {
    std::optional<std::string> error;
    if (m_failed || panel.w < 1 || panel.h < 1 || panel.alpha <= 0)
        return error;
    Gl::StateGuard state;
    if (!ready(error))
        return error;

    // Below, y points up from the bottom of the output, as in the shaders and on macOS.
    const Inputs& in    = panel.inputs;
    const bool    drawn = panel.arrow == Arrow::Drawn;
    const bool    below = panel.arrowSide == Side::Bottom;
    const float   u     = panel.scale;
    const float   deep  = drawn && below ? MENU_ARROW * u : 0, aside = drawn && !below ? MENU_ARROW * u : 0; // the glass of a menu goes into its arrow
    const float   wide  = panel.w + aside;
    const float   s     = 1.F / in.step, X = panel.x - (panel.arrowSide == Side::Left ? aside : 0), Y = H - panel.y - panel.h - deep, mg = in.marginWidth;
    const float   bleedBlur = in.bleedOpacity > 0 ? in.bleedBlurRadius / 2 : 0, shadowBlur = in.shadowOpacity > 0 ? in.shadowBlurRadius / 2 : 0;
    const float   k     = 1.6F * s, rmax = std::max({in.blurRadius, bleedBlur, shadowBlur});
    const int     cap[] = {(int)std::floor((X - mg) * s), (int)std::floor((Y - mg) * s), (int)std::ceil((X + wide + mg) * s), (int)std::ceil((Y + panel.h + deep + mg) * s)};

    // Size of the pyramid. No recipe here has a smallest radius that would drop a level, except plain glass.
    const bool  plain = in.shadowOpacity <= 0 && in.bleedOpacity <= 0 && in.blurOpacity[0] == 1 && in.blurOpacity[2] == 1 && in.blurOpacity[3] == 1;
    const float rmin  = plain ? in.blurRadius : 0;
    int         n     = rmax > 0 ? (int)std::max(1.F, std::max(0.F, std::ceil(std::log2(k * rmax)))) + 1 : 1;
    n                 = std::min({7, n, (int)std::floor(std::log2((float)std::max(1, std::min(cap[2] - cap[0], cap[3] - cap[1])))) + 1});
    const int   align = 1 << n;
    const float grow  = 2.8F * rmax * s;
    const int   bx = std::floor((cap[0] - grow) / align) * align, by = std::floor((cap[1] - grow) / align) * align;
    const int   bw = (int)std::ceil((cap[2] + grow) / align) * align - bx, bh = (int)std::ceil((cap[3] + grow) / align) * align - by;
    const int   first   = std::min(n - 1, rmin > 0 ? (int)std::max(0.F, std::floor(std::log2(k * rmin))) : 0);
    const bool  dropped = first > 0;
    const int   levels  = dropped ? n - 1 : n;

    // The part of the screen the shaders read or write. Its origin is on a texel, so the grid stays Apple's.
    const bool  face = panel.part == Panel::Part::Face, shadow = panel.part == Panel::Part::Shadow, melted = !shadow && !panel.shapes.empty();
    const float reach = 2 + (!face && in.shadowOpacity > 0 ? 2 * in.shadowRadius + std::abs(in.shadowOffsetY) : 0);
    const int   ox    = std::clamp((int)std::floor(std::min(X - reach, (float)cap[0] * in.step) * s) * in.step, 0, W);
    const int   oy    = std::clamp((int)std::floor(std::min(Y - reach, (float)cap[1] * in.step) * s) * in.step, 0, H);
    const int   ex    = std::clamp((int)std::ceil(std::max(X + wide + reach, (float)cap[2] * in.step)), 0, W);
    const int   ey    = std::clamp((int)std::ceil(std::max(Y + panel.h + deep + reach, (float)cap[3] * in.step)), 0, H);
    const int   lw = ex - ox, lh = ey - oy;
    if (lw < 1 || lh < 1)
        return std::nullopt;

    auto& [tw, th, tpw, tph, tlevels, m_screen, m_base, m_pyramid, m_out, m_over, used] = textures(lw, lh, bw, bh, n);

    // Copy what is behind the glass, turning it upright.
    glActiveTexture(GL_TEXTURE0);
    if (shadow) {
        ensure(m_shared, W, H, 1, GL_RGBA8, GL_NEAREST);
        glBindFramebuffer(GL_DRAW_FRAMEBUFFER, m_fbo);
        glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, m_shared.id, 0);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, state.drawFramebuffer());
        glBlitFramebuffer(0, 0, W, H, 0, 0, W, H, GL_COLOR_BUFFER_BIT, GL_NEAREST);
    }
    ensure(m_screen, lw, lh, 1, GL_RGBA8, GL_NEAREST);
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, m_fbo);
    glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, m_screen.id, 0);
    if (face && m_shared.w == W && m_shared.h == H) {
        glBindFramebuffer(GL_READ_FRAMEBUFFER, m_readFbo);
        glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, m_shared.id, 0);
    } else
        glBindFramebuffer(GL_READ_FRAMEBUFFER, state.drawFramebuffer());
    glBlitFramebuffer(ox, H - ey, ex, H - oy, 0, lh, lw, 0, GL_COLOR_BUFFER_BIT, GL_NEAREST);

    glBindVertexArray(m_vao);
    glActiveTexture(GL_TEXTURE1);
    ensure(m_pyramid, dropped ? (bw + 1) / 2 : bw, dropped ? (bh + 1) / 2 : bh, levels, GL_RGBA16F, GL_LINEAR_MIPMAP_LINEAR);
    if (dropped) {
        glActiveTexture(GL_TEXTURE2);
        ensure(m_base, bw, bh, 1, GL_RGBA16F, GL_LINEAR);
    }

    // The shaders count from the lower left corner of the copy.
    const int dx = ox / in.step, dy = oy / in.step;
    glUseProgram(m_capture.id);
    glUniform1i(m_capture.at("uScreen"), 0);
    glUniform2i(m_capture.at("uOrigin"), bx - dx, by - dy);
    glUniform4i(m_capture.at("uCapture"), cap[0] - dx, cap[1] - dy, cap[2] - dx, cap[3] - dy);
    glUniform1i(m_capture.at("uStep"), in.step);
    target(dropped ? m_base : m_pyramid, 0);
    Gl::triangle();
    glUseProgram(m_downsample.id);
    glUniform1i(m_downsample.at("uSource"), 3);
    if (dropped) {
        target(m_pyramid, 0);
        halve(m_base, 0);
    }
    for (int i = 1; i < levels; i++) {
        target(m_pyramid, i);
        halve(m_pyramid, i - 1);
    }
    glBindTexture(GL_TEXTURE_2D, m_pyramid.id);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_BASE_LEVEL, 0);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, levels - 1);

    if (drawn)
        outline(panel, X, Y);
    glUseProgram(m_glass.id);
    auto& g  = m_glass;
    auto  f1 = [&](const char* u, float a) { glUniform1f(g.at(u), a); };
    auto  f2 = [&](const char* u, float a, float b) { glUniform2f(g.at(u), a, b); };
    auto  f3 = [&](const char* u, float a, float b, float c) { glUniform3f(g.at(u), a, b, c); };
    auto  f4 = [&](const char* u, float a, float b, float c, float d) { glUniform4f(g.at(u), a, b, c, d); };
    auto  i1 = [&](const char* u, int a) { glUniform1i(g.at(u), a); };
    auto  fill = [&](const char* u, const Color4& c, float add) { f4(u, c.r * c.a, c.g * c.a, c.b * c.a, sat(c.a + add)); };
    const float x = X - ox, y = Y - oy;
    i1("uScreen", 0);
    i1("uPyramid", 1);
    f4("uPyramidRect", (bx - dx) * in.step, (by - dy) * in.step, bw * in.step, bh * in.step);
    f1("uPyramidScale", dropped ? k / 2 : k);
    f1("uPyramidTop", levels - 1);
    f1("uMipSlope", 1);
    // A label's glass is two shapes in one layer that melt into each other over 25 pt (Dock, 0x1002ac4ce): the body, and a turned
    // square of 16 with its middle 4 inside the body's lower edge.
    const bool  label = panel.arrow == Arrow::Joined;
    const float room  = label ? LABEL_ARROW * u : 0;
    i1("uCount", label ? 2 : 1);
    glUniform1ui(g.at("uTurned"), label ? 2U : 0U);
    f4("uEl[0]", x + panel.w / 2, y + (panel.h + room) / 2, panel.w / 2, (panel.h - room) / 2);
    f4("uEl[1]", x + panel.arrowX - panel.x, y + room + 4 * u, 8 * u, 8 * u);
    f3("uCorner[1]", 2.5F * u, 0, 0);
    f3("uCorner[0]", panel.radius, MacGlass::wide(panel.w, panel.radius), MacGlass::wide(panel.h - room, panel.radius));
    float far[32] = {};
    const int   count  = std::min<int>(32, panel.shapes.size());
    const auto  shapes = [&](float left, float low) { // counted from there
        i1("uCount", count);
        for (int i = 0; i < count; i++) {
            const auto& e = panel.shapes[i];
            const auto  n = "[" + std::to_string(i) + "]";
            f4(("uEl" + n).c_str(), e.x - left + e.w / 2, H - e.y - e.h / 2 - low, e.w / 2, e.h / 2);
            f3(("uCorner" + n).c_str(), e.radius, MacGlass::wide(e.w, e.radius), MacGlass::wide(e.h, e.radius));
        }
    };
    if (count)
        shapes(ox, oy);
    for (int i = 0; shadow && i < count; i++)
        far[i] = (1 - panel.shapes[i].alpha) * 2 * in.shadowRadius;
    glUniform1fv(g.at("uFar"), 32, far);
    i1("uCut", face);
    glUniform1ui(g.at("uOnly"), ~0U);
    if (shadow)
        f4("uBox", 0, 0, 0, 0);
    else
        f4("uBox", x, y, x + wide, y + panel.h + deep);
    i1("uDrawn", drawn);
    i1("uField", 3);
    if (drawn)
        f4("uFieldRect", std::floor(X) - MARGIN - ox, std::floor(Y) - MARGIN - oy, m_outline.w, m_outline.h);
    f1("uSpacing", label ? 25 * u : panel.spacing);
    f1("uOvalization", in.ovalization);
    f1("uGlassReach", in.outputMaximum + panel.spacing);
    f1("uRimReach", u + panel.spacing);
    i1("uShadowOutside", 0);
    f1("uBlurRadius", in.blurRadius);
    f4("uBlurOpacity", in.blurOpacity[0], in.blurOpacity[1], in.blurOpacity[2], in.blurOpacity[3]);
    f4("uBlurDistance", in.blurDistance[0], in.blurDistance[1], in.blurDistance[2], in.blurDistance[3]);
    f2("uInner", in.innerAmount, in.innerHeight);
    f2("uOuter", in.outerAmount, in.outerHeight);
    f2("uRefractionDistance", in.refraction0, in.refraction1);
    f1("uRefractionOpacity", in.refractionOpacity);
    f1("uFaceOpacity", 1);
    f3("uFace", in.faceWhite, in.faceBlack, in.faceSaturation);
    fill("uFaceFill", in.faceFill, 0);
    f1("uBleedOpacity", in.bleedOpacity);
    f1("uBleedRadius", in.bleedBlurRadius / 2);
    i1("uBleedDarken", in.bleedDarken);
    f2("uBleedBevel", in.bleedAmount, in.bleedHeight);
    f2("uBleedDistance", u, 0);
    f3("uBleed", in.bleedWhite, in.bleedBlack, in.bleedSaturation);
    f4("uBleedFill", 0, 0, 0, 0);
    f1("uShadowOpacity", panel.window != Window::None || face ? 0 : in.shadowOpacity); // the window ends at the glass
    f1("uShadowRadius", in.shadowRadius);
    f1("uShadowBlur", in.shadowBlurRadius / 2);
    f1("uShadowVibrancy", in.shadowVibrancy);
    f2("uShadowOffset", 0, -in.shadowOffsetY);
    f3("uShadowBevel", in.shadowAmount, in.shadowHeight, 0);
    f3("uShadowTone", in.shadowWhite, 0, in.shadowSaturation);
    fill("uShadowFill", in.shadowFill, in.sdrShadowOpacity);
    f3("uHolding", in.holdingWhite, -2, -1); // pixels at every scale
    f1("uClamp", in.clamp);
    i1("uClampHue", 0);
    f1("uRimOpacity", !shadow && in.fringe == 0);
    f4("uFringe", 0, 1, 0, 0);
    f1("uCurvature", in.curvature);
    f4("uRim[0]", u, -.7853982F, in.rimSpread, .5);
    f4("uRim[1]", u, 2.356194F, in.rimSpread, .5);
    float matrix[9];
    for (int r = 0; r < 3; r++)
        for (int c = 0; c < 3; c++)
            matrix[c * 3 + r] = in.rimMatrix[r * 5 + c];
    glUniformMatrix3fv(g.at("uRimMatrix"), 1, GL_FALSE, matrix);
    f3("uRimBias", in.rimMatrix[3] + in.rimMatrix[4], in.rimMatrix[8] + in.rimMatrix[9], in.rimMatrix[13] + in.rimMatrix[14]);
    i1("uTints", 0);
    i1("uMeasure", 0);
    if (melted) { // for the edge of their window
        glActiveTexture(GL_TEXTURE3);
        ensure(m_outline, std::ceil(panel.w) + 2 * MARGIN, std::ceil(panel.h) + 2 * MARGIN, 1, GL_RGBA16F, GL_LINEAR);
        target(m_outline, 0);
        shapes(X - MARGIN, std::floor(Y) - MARGIN);
        i1("uMeasure", 1);
        Gl::triangle();
        shapes(ox, oy);
        i1("uMeasure", 0);
    }

    glActiveTexture(GL_TEXTURE2);
    ensure(m_out, lw, lh, 1, GL_RGBA8, GL_NEAREST);
    target(m_out, 0);
    Gl::triangle();

    if (in.fringe != 0) { // reads the picture of the glass that has just been drawn
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, m_out.id);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        f4("uFringe", in.fringe, std::cos(in.fringeAngle), std::sin(in.fringeAngle), in.fringeStart);
        f2("uFringeAspect", panel.w / panel.h, panel.h / panel.w);
        f4("uRim[1]", u, 2.356194F, in.fillSpread, in.fillAmount);
        for (int r = 0; r < 3; r++)
            for (int c = 0; c < 3; c++)
                matrix[c * 3 + r] = in.fillMatrix[r * 5 + c];
        glUniformMatrix3fv(g.at("uFillMatrix"), 1, GL_FALSE, matrix);
        f3("uFillBias", in.fillMatrix[3] + in.fillMatrix[4], in.fillMatrix[8] + in.fillMatrix[9], in.fillMatrix[13] + in.fillMatrix[14]);
        glActiveTexture(GL_TEXTURE2);
        ensure(m_over, lw, lh, 1, GL_RGBA8, GL_NEAREST);
        target(m_over, 0);
        Gl::triangle();
        glBindTexture(GL_TEXTURE_2D, m_over.id);
    }

    if (!panel.rows.empty()) {
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, m_screen.id);
        glUseProgram(m_row.id);
        glUniform1i(m_row.at("uBehind"), 0);
        glUniform1f(m_row.at("uScale"), u);
        glUniform1i(m_row.at("uDark"), panel.dark);
        glUniform1i(m_row.at("uGrey"), g_accent == "graphite");
        const auto accent = accentOf(g_accent, panel.dark);
        glUniform3f(m_row.at("uAccent"), accent[0], accent[1], accent[2]);
        glEnable(GL_BLEND);
        glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
        for (const auto& r : panel.rows) {
            glUniform4f(m_row.at("uRect"), r.x - ox, H - r.y - r.h - oy, r.w, r.h);
            glUniform1i(m_row.at("uOpen"), r.open);
            glUniform3f(m_row.at("uTint"), r.tint[0], r.tint[1], r.tint[2]);
            glEnable(GL_SCISSOR_TEST);
            glScissor(r.x - ox, H - r.y - r.h - oy, r.w, r.h);
            Gl::triangle();
        }
        glDisable(GL_SCISSOR_TEST);
        glActiveTexture(GL_TEXTURE2);
    }

    // Back to Hyprland's framebuffer, only where glass or shadow can be.
    glUseProgram(m_present.id);
    glBindFramebuffer(GL_FRAMEBUFFER, state.drawFramebuffer());
    glViewport(0, 0, W, H);
    glUniform1i(m_present.at("uResult"), 2);
    glUniform2i(m_present.at("uOrigin"), ox, H - ey);
    glUniform1f(m_present.at("uAlpha"), panel.alpha);
    const int sx = std::max(ox, (int)std::floor(X - reach)), sy = std::max(oy, (int)std::floor(Y - reach));
    const int tx = std::min(ex, (int)std::ceil(X + wide + reach)), ty = std::min(ey, (int)std::ceil(Y + panel.h + deep + reach));
    glEnable(GL_SCISSOR_TEST);
    glScissor(sx, H - ty, tx - sx, ty - sy);
    glEnable(GL_BLEND);
    glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
    glUniform1i(m_present.at("uClip"), panel.window == Window::None ? 0 : drawn || melted ? 2 : 1);
    glUniform4f(m_present.at("uPanel"), panel.x, panel.y, panel.w, panel.h);
    glUniform1f(m_present.at("uRadius"), panel.radius);
    glUniform1f(m_present.at("uHeight"), H);
    glUniform1i(m_present.at("uField"), 3);
    glUniform4f(m_present.at("uFieldRect"), std::floor(X) - MARGIN, std::floor(Y) - MARGIN, m_outline.w, m_outline.h);
    Gl::triangle();
    if (panel.window != Window::None)
        menuWindow(panel, W, H, X, Y);
    return error;
}

void MacGlass::setAccent(const std::string& name) { g_accent = name; }
