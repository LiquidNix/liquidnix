#version 320 es
// Next level of the pyramid: 13 bilinear taps, offsets in source texels.
precision highp float;
uniform sampler2D uSource;      // restrict it to the previous level with BASE_LEVEL and MAX_LEVEL
out vec4 color;
const float A = 1.960085, B = 3.920676;
void main() {
    vec2 px = 1. / vec2(textureSize(uSource, 0)), c = 2. * gl_FragCoord.xy;
    #define T(x, y) textureLod(uSource, (c + vec2(x, y)) * px, 0.)
    color = .105497 * T(0, 0)
          + .090186 * (T(0, -A) + T(-A, 0) + T(0, A) + T(A, 0))
          + .077098 * (T(-A, A) + T(-A, -A) + T(A, -A) + T(A, A))
          + .056341 * (T(0, -B) + T(-B, 0) + T(0, B) + T(B, 0));
}
