#pragma once
#include <algorithm>
#include <array>
#include <cmath>

// The shadow of a rounded rectangle as CoreAnimation draws it (CA::OGL::emit_shadow_round_rect in QuartzCore, macOS 26.7.4, 0x7ff80d361107), for continuous
// corners. How much a corner takes away depends on radius / blur alone. The five curves below are that function, sampled here at 25 places between a corner
// that is far larger than the blur (the first column) and none (the last one). Between them the shadow differs from the original by a tenth of a step of 255.
namespace RoundShadow {
    struct Shape {
        std::array<float, 5> cut;   // how far the corner is cut, and how much sharper it gets on the diagonal
        float                reach; // px from the edge to where the corner no longer matters
        float                scale;
    };

    inline Shape shape(float radius, float blur) {
        constexpr int          LAST = 24;
        static constexpr float CURVES[5][LAST + 1] = {
         {0.01803F, 0.01869F, 0.02056F, 0.02199F, 0.02299F, 0.02475F, 0.02631F, 0.02784F, 0.02872F, 0.02946F, 0.02992F, 0.02994F, 0.02959F,
          0.02906F, 0.0285F, 0.02799F, 0.02753F, 0.02705F, 0.02647F, 0.0257F, 0.02465F, 0.02324F, 0.02142F, 0.01914F, 0.01639F},
         {0.11726F, 0.11717F, 0.1168F, 0.11646F, 0.1152F, 0.11448F, 0.11313F, 0.11149F, 0.11014F, 0.10967F, 0.10961F, 0.10968F, 0.10995F,
          0.11058F, 0.11163F, 0.11301F, 0.11451F, 0.11589F, 0.1169F, 0.11729F, 0.11688F, 0.11553F, 0.11312F, 0.1096F, 0.10495F},
         {0.12003F, 0.12299F, 0.13037F, 0.13572F, 0.13871F, 0.14436F, 0.14926F, 0.15414F, 0.15821F, 0.16238F, 0.16591F, 0.16832F, 0.16983F,
          0.17085F, 0.17162F, 0.17208F, 0.17198F, 0.17094F, 0.16858F, 0.16452F, 0.15849F, 0.15025F, 0.13969F, 0.12674F, 0.11139F},
         {0.12712F, 0.12821F, 0.13298F, 0.13736F, 0.14135F, 0.1459F, 0.15021F, 0.15449F, 0.15859F, 0.16305F, 0.1674F, 0.17132F, 0.17483F,
          0.17799F, 0.18073F, 0.18282F, 0.18394F, 0.18373F, 0.18189F, 0.17815F, 0.17234F, 0.16436F, 0.15415F, 0.14174F, 0.12718F},
         {0.0126F, 0.08543F, 0.12829F, 0.14758F, 0.16749F, 0.17597F, 0.18065F, 0.18252F, 0.18273F, 0.18101F, 0.17814F, 0.17468F, 0.17053F,
          0.16528F, 0.15852F, 0.15002F, 0.13972F, 0.12773F, 0.11425F, 0.09953F, 0.08384F, 0.06746F, 0.05061F, 0.03351F, 0.01636F}};
        const float at = LAST / (1 + radius / blur / 4);
        const int   k  = std::clamp((int)at, 0, LAST - 1);
        const float t  = at - k;
        Shape       s;
        for (int i = 0; i < 5; i++) { // a smooth curve through the samples; beyond both ends it goes on straight
            const auto& c = CURVES[i];
            const float a = c[k], b = c[k + 1], before = k ? c[k - 1] : 2 * a - b, after = k + 2 <= LAST ? c[k + 2] : 2 * b - a;
            const float in = (b - before) / 2, out = (after - a) / 2, smooth = t * t * (3 - 2 * t);
            s.cut[i] = std::lerp(a, b, smooth) + t * (1 - t) * ((1 - t) * in - t * out);
        }
        s.reach = 1.528665F * radius + 2.8F * blur;
        s.scale = s.reach / std::max(std::sqrt(2.F) * blur, .5F);
        return s;
    }
}

// GLSL. rim: the line around a window at d px outside its edge, px wide: UberShader::sdf_rim.
// roundShadow: how dark it is at p (px from the top left of a rectangle that is larger than twice the reach), from 0 to 1.
#define MACOS_ROUND_SHADOW R"(
float normal(float t) {    // CoreAnimation's polynomial for a blurred edge: 1 at -2, .5 at 0, 0 at 2
    t = clamp(t, -2., 2.);
    float s = t * t;
    return .5 + t * (-.560546 + s * (.168213 + s * (-.0344543 + s * .00295448)));
}
float rim(float d, float px, bool soft) {
    float c = clamp(d + .5, 0., 1.) * clamp(px - d + .5, 0., 1.);
    return soft ? c * 2. * normal(2. * clamp((d - .25) / px, 0., 1.)) : c;
}
float roundShadow(vec2 p, vec2 size, float cut[5], float reach, float scale) {
    vec2 h = size * .5, u = max(vec2(0), (abs(p - h) - h) / reach + 1.);
    float r = length(u), hi = max(u.x, u.y), t = hi > 0. ? min(u.x, u.y) / hi : 0.;
    // Along the corner from its side, 0, to the diagonal, 1: a Bezier of seven values, of which the first two are 0
    float v[7] = float[7](0., 0., cut[0], cut[1], cut[2], cut[3], cut[3]);
    for (int n = 6; n > 0; n--)
        for (int i = 0; i < n; i++)
            v[i] = mix(v[i], v[i + 1], t);
    float c = v[0];
    return normal((r - 1. - r * c) * scale * (1. + cut[4] * t * t * (3. - 2. * t)));
}
)"
