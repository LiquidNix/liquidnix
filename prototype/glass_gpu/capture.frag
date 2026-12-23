#version 320 es
// Level 0 of the backdrop pyramid: every texel is the plain average of a step x step block of screen
// pixels.
precision highp float;
uniform sampler2D uScreen;      // what is behind the glass, gamma-encoded, y-up
uniform ivec2 uOrigin;          // texel coordinate of this target's lower left texel on the screen grid
uniform ivec4 uCapture;         // captured texels x0, y0, x1, y1; the border around them repeats the edge
uniform int uStep;              // 1 / backdrop scale: 4 regular, 2 clear
out vec4 color;
void main() {
    ivec2 t = clamp(ivec2(gl_FragCoord.xy) + uOrigin, uCapture.xy, uCapture.zw - 1), last = textureSize(uScreen, 0) - 1;
    vec3 sum = vec3(0);
    for (int j = 0; j < uStep; j++) for (int i = 0; i < uStep; i++)
        sum += texelFetch(uScreen, clamp(t * uStep + ivec2(i, j), ivec2(0), last), 0).rgb;
    color = vec4(sum / float(uStep * uStep), 1);
}
