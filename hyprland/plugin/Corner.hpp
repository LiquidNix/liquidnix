#pragma once
// GLSL: signed distance to a window with the continuous corners of macOS, in pixels.
#define MACOS_CORNER R"(
float corner(vec2 p, vec2 size, float r) {   // p from the top left
    vec2 h = size * .5, q = abs(p - h) - h;
    float reach = min(1.528665 * r, min(h.x, h.y));
    if (reach <= 0.) return max(q.x, q.y);
    vec2 u = max(vec2(0), q / reach + 1.);
    float hi = max(u.x, u.y), len = length(u), t = hi > 0. ? min(u.x, u.y) / hi : 0.;
    float c = (((3.15601 - .926054 * t) * t - 3.64122) * t + 1.26803) * t + .268531;
    return min(max(q.x, q.y) + reach, 0.) + reach * (len - 1. / (1. - t * t * min(len, 1.) * c));
}
)"
// The same for a shape whose sides may be too short for that: its ends become circular. uWide, from wide(), says how much for each side.
#define MACOS_WIDE_CORNER R"(
uniform vec2 uWide;        // the glass's own corner function, as in glass.frag
float glass(vec2 p, vec2 size, float r) {
    const float K = 1.528665;
    float R = K * r, w = max(uWide.x, uWide.y);
    vec2 h = size * .5, q = abs(p - h) - h, e = q + mix(R, r, w), u = max(vec2(0), (q + R) / R);
    float hi = max(u.x, u.y), t = hi == 0. ? 0. : min(u.x, u.y) / hi, len = length(u), g = u.y > u.x ? 1. : -1.;
    float c = (((3.15601 - .926054 * t) * t - 3.64122) * t + 1.26803) * t + .268531;
    float s1 = len + 1. - 1. / (1. - t * t * min(len, 1.) * c), s2 = .654165 * length(max(vec2(0), K * u - .528665)) + .345835;
    return min(max(e.x, e.y), 0.) + R * (mix(mix(s1, s2, uWide.x), mix(s1, s2, uWide.y), clamp(.5 - g + g * t, 0., 1.)) - 1.);
}
)"
