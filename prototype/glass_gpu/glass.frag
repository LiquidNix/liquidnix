#version 320 es
// Liquid Glass as macOS 26.7.4 draws it: glass, shadow, tint and rim in one pass, and a second for the knob of a held control.
// The formulas are those of its glassBackground filter, written for one pass. The numbers (§) name its parts, as in README.md. Uniforms: Inputs in
// hyprland/plugin/Glass.hpp, by similar names.
// Coordinates are screen px at 1x, y-up. Colours are gamma-encoded. Never sample or blend as sRGB.
precision highp float;
precision highp int;

uniform sampler2D uScreen;      // what is behind the glass, at full resolution
uniform sampler2D uPyramid;     // the blurred copies, LINEAR_MIPMAP_LINEAR, CLAMP_TO_EDGE
uniform vec4 uPyramidRect;      // x, y, w, h of the pyramid on screen
uniform float uPyramidScale;    // radius to texels
uniform float uPyramidTop;      // last level
uniform float uMipSlope;        // 1. Only for comparing with captures from a GPU that blends mips more steeply

const int MAX = 32;
uniform int uCount;             // panels, in union order
uniform vec4 uEl[MAX];          // centre x, y, half w, half h
uniform vec3 uCorner[MAX];      // radius, and per axis sat(2.89156 - 1.44578 * size / (1.528665 * radius))
uniform uint uTurned;           // panels turned by 45 degrees: the point of a Dock label. 0 without
uniform float uFar[MAX];        // added to the distance of a panel: a shadow that is not there yet
uniform bool uCut;              // only the glass, with its coverage as alpha, to be laid over something else than uScreen
uniform bool uMeasure;           // draws no glass: distance and normal of the panels, for what else follows their outline
uniform uint uOnly;             // panels this draw sees: all of them, or one bit when spacing is 0
uniform vec4 uBox;              // x0, y0, x1, y1 that glass may cover: around all panels, or the one panel
uniform bool uDrawn;            // the shape is any outline: a menu with an arrow. uField has its distance and normal, one texel per px
uniform sampler2D uField;
uniform vec4 uFieldRect;        // x, y, w, h of uField on screen
uniform float uSpacing, uOvalization, uGlassReach, uRimReach;
uniform bool uShadowOutside;

uniform float uBlurRadius, uRefractionOpacity, uFaceOpacity, uBleedOpacity, uBleedRadius;
uniform vec4 uBlurOpacity, uBlurDistance;
uniform vec2 uInner, uOuter, uRefractionDistance, uBleedBevel, uBleedDistance;     // bevels are amount, height
uniform bool uBleedDarken;
uniform vec3 uFace, uBleed, uShadowTone;                   // white, black, saturation
uniform vec4 uFaceFill, uBleedFill, uShadowFill;           // premultiplied
uniform float uShadowOpacity, uShadowRadius, uShadowBlur, uShadowVibrancy;
uniform vec2 uShadowOffset;
uniform vec3 uShadowBevel;                                 // amount, height, distance offset
uniform vec3 uHolding;                                     // white (1 = off), distance 0, distance 1
uniform float uClamp;
uniform bool uClampHue;
uniform float uRimOpacity, uCurvature;
uniform vec4 uRim[2];                                      // key and fill: height, angle, spread, amount
uniform mat3 uRimMatrix; uniform vec3 uRimBias;
uniform vec4 uFringe;                                      // §10: amount, cosine and sine of its angle, where it starts. 0 without
uniform vec2 uFringeAspect;                                // width / height of the glass, and the other way round
uniform mat3 uFillMatrix; uniform vec3 uFillBias;          // the second rim's, when each has its own
uniform int uTints;
uniform uint uTintEl[MAX];                                 // the panel each tint belongs to, as a bit
uniform mat3 uTintMatrix[MAX]; uniform vec4 uTintBias[MAX];  // rgb bias, tint alpha
out vec4 color;

const float K = 1.528665;
float sat(float x) { return clamp(x, 0., 1.); }
float ramp(float x, float a, float b) { return a == b ? step(a, x) : sat((x - a) / (b - a)); }
float bevel(float d, vec2 b) { float t = b.y != 0. ? sat(-d / b.y) : 1.; return b.x * (1. - sqrt(sat((2. - t) * t))); }
vec3 ycc(vec3 c, vec3 m, vec4 fill) {
    float y = dot(c, vec3(.2126, .7152, .0722));
    return ((m.x - m.y) * y + m.y + m.z * (c - y)) * (1. - fill.a) + fill.rgb;
}
vec3 blur(vec2 p, float r) {                               // §1
    float lod = clamp(log2(r < 2. ? r * .5 + 1. : r), 0., uPyramidTop);
    if (uMipSlope != 1.) lod = floor(lod) + sat((fract(lod) - .5) * uMipSlope + .5);
    return textureLod(uPyramid, (p - uPyramidRect.xy) / uPyramidRect.zw, lod).rgb;
}
// §10: what is there already, moved outwards and split into its colours. uScreen is then the picture of the glass, LINEAR
vec3 fringe(vec2 p, vec2 n) {
    vec2 m = vec2(n.x * uFringe.y - n.y * uFringe.z, n.x * uFringe.z + n.y * uFringe.y);
    vec2 v = m.yx * uFringeAspect * uFringe.x, size = vec2(textureSize(uScreen, 0)); // x and y change places: so does the filter
    vec3 o = vec3(0);
    for (int i = 0; i < 3; i++) { float t = 1. - float(i) / 3.; o.rg += vec2(t, 1. - t) * textureLod(uScreen, clamp(p + t * v, uBox.xy + .5, uBox.zw - .5) / size, 0.).rg; }
    for (int i = 0; i < 4; i++) { float t = float(i) / 3.; o.gb += vec2(1. - t, t) * textureLod(uScreen, clamp(p - t * v, uBox.xy + .5, uBox.zw - .5) / size, 0.).gb; }
    return o * vec3(.5, 1. / 3., .5);
}
float blurRadius(float d) {                                // §3
    vec3 r = vec3(ramp(d, uBlurDistance.x, uBlurDistance.y), ramp(d, uBlurDistance.y, uBlurDistance.z), ramp(d, uBlurDistance.z, uBlurDistance.w));
    return uPyramidScale * uBlurRadius * (uBlurOpacity.x - dot(uBlurOpacity.xyz - uBlurOpacity.yzw, r));
}

// §2: distance to one panel, negative inside, and its outward normal
float panel(vec2 q, vec2 h, vec3 corner, out vec2 n) {
    float r = corner.x, R = K * r; vec2 w = corner.yz, p = abs(q);
    vec2 e = p - h + mix(R, r, max(w.x, w.y)), u = max(vec2(0), (p - h + R) / R);
    float hi = max(u.x, u.y), t = hi == 0. ? 0. : min(u.x, u.y) / hi, len = length(u);
    float c = (((3.15601 - .926054 * t) * t - 3.64122) * t + 1.26803) * t + .268531;
    float s1 = len + 1. - 1. / (1. - t * t * sat(len) * c);
    float s2 = .654165 * length(max(vec2(0), K * u - .528665)) + .345835;
    float g = u.y > u.x ? 1. : -1.;
    vec2 m = max(vec2(0), e); float l = length(m);
    n = (l > 0. ? m / l : e.x > e.y ? vec2(1, 0) : vec2(0, 1)) * vec2(q.x < 0. ? -1. : 1., q.y < 0. ? -1. : 1.);
    vec2 o = vec2(q.x, q.y * h.x / h.y); l = length(o);
    if (uOvalization > 0. && l > 0.) n = normalize(mix(n, o / l, uOvalization));
    return min(max(e.x, e.y), 0.) + R * (mix(mix(s1, s2, w.x), mix(s1, s2, w.y), sat(.5 - g + g * t)) - 1.);
}
// §8: all panels of a container
// Returns NONE where no panel is in reach. Apple's distance texture is 0 there, with a coverage of 0, and that
// 0 is what fwidth sees: with a large number instead, false edges appear next to it.
const float NONE = 10000.;
float shape(vec2 p, uint only, float reach, out vec2 n) {
    float d = NONE; bool first = true; n = vec2(0);
    if (uDrawn) {
        vec2 t = (p - uFieldRect.xy) / uFieldRect.zw;
        if (any(lessThan(t, vec2(0))) || any(greaterThan(t, vec2(1)))) return NONE;
        vec3 f = textureLod(uField, t, 0.).xyz;
        n = f.yz;
        return f.x;
    }
    for (int i = 0; i < uCount; i++) {
        vec2 q = p - uEl[i].xy, m;
        if ((only >> i & 1u) == 0u || uCount > 1 && uSpacing > 0. && any(greaterThan(abs(q), uEl[i].zw + reach))) continue;
        const mat2 TURN = mat2(.70710678, -.70710678, .70710678, .70710678);
        bool turned = (uTurned >> i & 1u) != 0u;
        float e = panel(turned ? TURN * q : q, uEl[i].zw, uCorner[i], m) + uFar[i];
        if (turned) m = m * TURN;
        if (first) { d = e; n = m; first = false; continue; }
        float k = sat(.5 - .5 * dot(m, n)) * uSpacing, h = k > 0. ? sat(.5 * (d - e) / k + .5) : step(e, d);
        d = mix(d, e, h) - k * h * (1. - h); n = mix(n, m, h);
    }
    return d;
}
// §6: one light at the edge. Height, angle, spread, amount
float rimLight(vec4 r, float rd, vec2 rn, float rw) {
    float t = sat(rd / r.x), cs = cos(r.z);
    float f = sat(rd / rw + .5) * mix(t < 1. ? 1. : 0., 1. - t, uCurvature) * sat((r.x - rd) / rw + .5)
            * sat((dot(vec2(sin(r.y), cos(r.y)), rn) - cs) / max(1. - cs, 1e-6));
    return f / max((1. - f) * (1. / r.w - 2.) + 1., 1e-6);
}
// §9: 1 - bezier(0.60938, 0.00663, 0.47124, 0.99115), over 10 px
float tintFade(float d) {
    float x = d / 10., lo = 0., hi = 1.; if (x <= 0.) return 1.; if (x >= 1.) return 0.;
    #define BEZIER(t, a, b) (3. * (1. - t) * (1. - t) * t * a + 3. * (1. - t) * t * t * b + t * t * t)
    for (int i = 0; i < 14; i++) { float t = .5 * (lo + hi); if (BEZIER(t, .60938, .47124) < x) lo = t; else hi = t; }
    return 1. - BEZIER(lo, .00663, .99115);
}

void main() {
    vec2 p = gl_FragCoord.xy, n, rn;
    float d = shape(p, uOnly, uGlassReach, n), fw = max(fwidth(d == NONE ? 0. : d), 1e-4);
    float rd = shape(p, uOnly, uRimReach, rn), rl = max(length(rn), 1e-6);
    bool rim = rd != NONE; rd = rim ? -rd / rl : 0.; rn /= rl;
    float rw = max(fwidth(rd), 1e-4);                      // derivatives first: they need uniform control flow
    if (uMeasure) { color = vec4(d, n, 1); return; }
    bool inside = p.x >= uBox.x && p.x < uBox.z && p.y > uBox.y && p.y <= uBox.w;
    float cov = inside && d != NONE ? sat(.5 - d / fw) : 0.;
    vec4 c = vec4(0);
    if (uFringe.x != 0.) {                                 // §10, after the glass itself and before its rim
        vec3 o = texelFetch(uScreen, ivec2(p), 0).rgb;
        if (cov > 0.) o = mix(o, fringe(p, n), cov * ramp(d, uFringe.w, 0.));
        if (rim && rd >= -5.)
            for (int i = 0; i < 2; i++) { float e = sat(rimLight(uRim[i], rd, rn, rw)); o = mix(o, clamp((i == 0 ? uRimMatrix : uFillMatrix) * o + (i == 0 ? uRimBias : uFillBias), -.75, 1.), e); }
        color = vec4(o, 1); return;
    }
    if (cov > 0.) {                                        // §3
        float m = bevel(d, uInner); vec3 g = blur(p + m * n, blurRadius(d + m));
        if (uRefractionOpacity > 0.) { m = bevel(d, uOuter);
            g = mix(g, blur(p + m * n, blurRadius(d + m)), ramp(d, uRefractionDistance.x, uRefractionDistance.y) * uRefractionOpacity); }
        g = mix(g, ycc(g, uFace, uFaceFill), uFaceOpacity);
        if (uBleedOpacity > 0.) {
            float v = sat(dot(g, vec3(.2125, .7154, .0721))); v = uBleedDarken ? v : 1. - v;
            float w = v * v * ramp(d, uBleedDistance.x, uBleedDistance.y);
            g = mix(g, ycc(blur(p + bevel(d, uBleedBevel) * n, uPyramidScale * uBleedRadius), uBleed, uBleedFill), w * w * min(1., uBleedOpacity)); }
        c = vec4(g, 1) * cov;
    }
    if (!uShadowOutside && !inside) { n = vec2(0); d = 0.; }
    if (cov < 1. && uShadowOpacity > 0. && uShadowRadius > 0.) {   // §4
        vec2 unused; float z = sat(shape(p - uShadowOffset, uOnly, uGlassReach, unused) / uShadowRadius * .25 + .5) * 4. - 2., z2 = z * z;
        float a = min(1., uShadowOpacity) * ((((.00295448 * z2 - .0344543) * z2 + .168213) * z2 - .560546) * z + .5);
        vec3 zero = ycc(vec3(0), uShadowTone, uShadowFill);
        vec3 b = ycc(blur(p + bevel(d + uShadowBevel.z, uShadowBevel.xy) * n, uPyramidScale * uShadowBlur), uShadowTone, uShadowFill);
        c += a * (1. - cov) * vec4((b - zero) * uShadowVibrancy + zero, mix(uShadowFill.a, 1., uShadowVibrancy));
    }
    if (uCut && cov > 0.) c /= cov;
    c.rgb *= mix(1., uHolding.x, d < uHolding.y ? 1. : 1. - ramp(d, uHolding.y, uHolding.z));      // §5
    if (uClamp > 0. && c.a > 0.) { vec3 u = c.rgb / c.a; float hi = max(u.r, max(u.g, u.b));
        c.rgb = uClampHue ? c.rgb * (hi > uClamp ? uClamp / hi : 1.) : clamp(u, -.75, uClamp) * c.a; }
    vec3 o = clamp(c.rgb + (1. - c.a) * texelFetch(uScreen, ivec2(p), 0).rgb, 0., 1.);

    if (uTints > 0 && cov > 0.) {                          // §9
        vec4 g = vec4(0); float clip = d > 1. ? 0. : sat(.5 - d / min(fw, 1.));
        for (int i = 0; i < uTints; i++) { if ((uTintEl[i] & uOnly) == 0u) continue;
            vec2 unused; float a = uTintBias[i].a * tintFade(shape(p, uTintEl[i], uGlassReach, unused));
            g = g * (1. - a) + vec4(uTintMatrix[i] * o + uTintBias[i].rgb, 1) * a; }
        o = o * (1. - g.a * clip) + g.rgb * clip;
    }
    if (uRimOpacity > 0. && rim && rd >= -5.) {                 // §6
        float e = 0.;
        for (int i = 0; i < 2; i++) e += rimLight(uRim[i], rd, rn, rw);
        o = mix(o, clamp(uRimMatrix * o + uRimBias, -.75, 1.), sat(e * uRimOpacity));
    }
    color = vec4(o, 1) * (uCut ? cov : 1.);
}
