// Draws one layered macOS icon from the description icons.py writes. Every step is one of Apple's IconRendering.
// gcc -O3 -ffast-math -o icon icon.c $(pkg-config --cflags --libs librsvg-2.0) -lm      icon < job
// The parts that are RenderBox's (tile, edges, blur, blending) were read there. What is still a guess is marked NOT READ.
#include <librsvg/rsvg.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
// Colours are sRGB as encoded, not cut to 0..1: Display P3 ones go beyond. RenderBox blends in that (color mode 14, working space 0x11).
typedef struct { float c[4]; } px;       // premultiplied
static int N; static float U, X0, T;      // pixels, pixels per unit of the canvas, the tile's first pixel, its size in pixels
#define ALL(i) for (int i = 0; i < N * N; i++)
static px* blank(void) { return calloc(N * N, sizeof(px)); }
static float sat(float x) { return x < 0 ? 0 : x > 1 ? 1 : x; }
static float mixf(float a, float b, float t) { return a + (b - a) * t; }
static int cls(void) { return T >= 128 ? 0 : T >= 60 ? 1 : T >= 25 ? 2 : 3; } // display, large, medium, small
#define BY(a, b, c, d) ((float[]){a, b, c, d}[cls()])

static float channel(int m, float s, float d) {
    switch (m) {
        case 1: return s * d;
        case 2: return s + d - s * d;
        case 3: return d <= .5f ? 2 * s * d : 1 - 2 * (1 - s) * (1 - d);
        case 4: return fminf(s, d);
        case 5: return fmaxf(s, d);
        case 8: { float g = d <= .25f ? ((16 * d - 12) * d + 4) * d : sqrtf(d); return s <= .5f ? d - (1 - 2 * s) * d * (1 - d) : d + (2 * s - 1) * (g - d); }
        case 9: return s <= .5f ? 2 * s * d : 1 - 2 * (1 - s) * (1 - d);
    }
    return s;
}
static void put(px* d, px s, int m, float a) {
    for (int k = 0; k < 4; k++) s.c[k] *= a;
    float sa = s.c[3], da = d->c[3], ra = sa + da - sa * da;
    if (m == 27) { for (int k = 0; k < 4; k++) d->c[k] = fminf(1, s.c[k] + d->c[k]); return; }
    if (m == 26) { ra = fminf(1, sa + da); for (int k = 0; k < 3; k++) d->c[k] = fmaxf(0, ra - (da - d->c[k]) - (sa - s.c[k])); d->c[3] = ra; return; }
    for (int k = 0; k < 3; k++) {
        if (!m) { d->c[k] = s.c[k] + d->c[k] * (1 - sa); continue; }
        float S = sa > 0 ? s.c[k] / sa : 0, D = da > 0 ? d->c[k] / da : 0;
        d->c[k] = s.c[k] * (1 - da) + d->c[k] * (1 - sa) + sa * da * channel(m, S, D);
    }
    d->c[3] = ra;
}
static void blur(px* p, float sigma) { // RenderBox takes a radius as the standard deviation (NarrowBlurKernel::construct: exp(-i*i / 2r*r))
    if (sigma < .05f) return;
    int r = ceilf(3 * sigma); float *k = malloc((2 * r + 1) * sizeof *k), *row = malloc(N * sizeof(px)), sum = 0; px* t = blank();
    for (int i = -r; i <= r; i++) sum += k[i + r] = expf(-.5f * i * i / (sigma * sigma));
    for (int i = 0; i <= 2 * r; i++) k[i] /= sum;
    for (int pass = 0; pass < 2; pass++) { // whole rows at a time, then turned over its diagonal; twice, so it ends as it was
        for (int y = 0; y < N; y++) {
            float* o = row; memset(o, 0, N * sizeof(px));
            for (int i = -r; i <= r; i++) if (y + i >= 0 && y + i < N) { const float *a = p[(y + i) * N].c, w = k[i + r]; for (int j = 0; j < 4 * N; j++) o[j] += w * a[j]; }
            for (int x = 0; x < N; x++) memcpy(&t[x * N + y], o + 4 * x, sizeof(px));
        }
        memcpy(p, t, N * N * sizeof *p);
    }
    free(row);
    free(k); free(t);
}

// The tile: RenderBox's distance to a square with continuous corners (shader primitive_distance, kind 4). R is 1.275 times the corner radius (visit_rounded_rect), and the radius 0.26 of the side.
static float corner(void) { return 1.275f * 266.24f / 1024 * T; }
static float tile(float x, float y, float R) {
    float c = X0 + T / 2, i = T / 2 - R, qx = fabsf(x - c) - i, qy = fabsf(y - c) - i, ux = fmaxf(qx, 0), uy = fmaxf(qy, 0), l = hypotf(ux, uy), lo = fminf(ux, uy);
    float w = .361f * lo + .639f * (fmaxf(ux, uy) + .25f * fmaxf(R - l, 0)), t = w != 0 ? lo / w : 0;
    return fminf(fmaxf(qx, qy), 0) + l + R * t * t * t * (t * (t * -.53841f + 1.34603f) - .89735f) - R;
}
// How RenderBox softens an edge at distance d: over the change of d from one pixel to the next, as a smoothstep (primitive_shape).
static float soft(float d, float fw) { float a = sat(.5f - d / fmaxf(fw, 1e-6f)); return a * a * (3 - 2 * a); }
static float tileWidth(float x, float y, float R) { return fabsf(tile(x + .5f, y, R) - tile(x - .5f, y, R)) + fabsf(tile(x, y + .5f, R) - tile(x, y - .5f, R)); }
static float shape(int x, int y) { return soft(tile(x + .5f, y + .5f, corner()), tileWidth(x + .5f, y + .5f, corner())); }
#define EACH for (int y = 0; y < N; y++) for (int x = 0; x < N; x++)

static px* load(const char* kind, const char* path, float x, float y, float w, float h, int size) {
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, size, size); cairo_t* c = cairo_create(s); float u = T / 1024 * size / N, o = X0 * size / N;
    if (!strcmp(kind, "svg")) {
        GError* e = 0; RsvgHandle* r = rsvg_handle_new_from_file(path, &e); if (!r) { fprintf(stderr, "%s\n", e->message); exit(1); }
        RsvgRectangle v = {o + x * u, o + y * u, w * u, h * u}; if (!rsvg_handle_render_document(r, c, &v, &e)) { fprintf(stderr, "%s\n", e->message); exit(1); } g_object_unref(r);
    } else {
        cairo_surface_t* i = cairo_image_surface_create_from_png(path); if (cairo_surface_status(i)) { fprintf(stderr, "%s: not a picture\n", path); exit(1); }
        cairo_translate(c, o + x * u, o + y * u); cairo_scale(c, w * u / cairo_image_surface_get_width(i), h * u / cairo_image_surface_get_height(i));
        cairo_set_source_surface(c, i, 0, 0); cairo_pattern_set_filter(cairo_get_source(c), CAIRO_FILTER_BEST); cairo_paint(c); cairo_surface_destroy(i);
    }
    cairo_surface_flush(s); unsigned char* d = cairo_image_surface_get_data(s); int st = cairo_image_surface_get_stride(s); px* o_ = calloc(size * size, sizeof(px));
    for (int j = 0; j < size; j++) for (int i = 0; i < size; i++) {
        unsigned v = *(unsigned*)(d + j * st + 4 * i); float a = (v >> 24) / 255.f; if (!a) continue;
        for (int k = 0; k < 3; k++) o_[j * size + i].c[k] = (v >> (16 - 8 * k) & 255) / 255.f;
        o_[j * size + i].c[3] = a;
    }
    cairo_destroy(c); cairo_surface_destroy(s); return o_;
}

static void extent(const char* path, float w, float* top, float* high) { // of what a drawing draws, in units of the canvas
    RsvgHandle* r = rsvg_handle_new_from_file(path, 0); RsvgRectangle v = {0, *top, w, *high}, ink; if (!r) return;
    if (rsvg_handle_get_geometry_for_layer(r, 0, &v, &ink, 0, 0)) { *top = ink.y; *high = ink.height; }
    g_object_unref(r);
}

// Distance to the edge of a shape, inside positive, from its coverage drawn Z times as large.
#define Z 4
static void line1(float* f, int n, float* d, int* v, float* z) {
    int k = 0; v[0] = 0; z[0] = -1e20f; z[1] = 1e20f;
    for (int q = 1; q < n; q++) { float s; while ((s = ((f[q] + (float)q * q) - (f[v[k]] + (float)v[k] * v[k])) / (2 * q - 2 * v[k])) <= z[k]) k--; k++; v[k] = q; z[k] = s; z[k + 1] = 1e20f; }
    k = 0; for (int q = 0; q < n; q++) { while (z[k + 1] < q) k++; d[q] = (float)(q - v[k]) * (q - v[k]) + f[v[k]]; }
}
static float* edt(const px* p, int inside, int M) {
    float *g = malloc(M * M * sizeof *g), *f = malloc(M * sizeof *f), *d = malloc(M * sizeof *d), *z = malloc((M + 1) * sizeof *z); int* v = malloc(M * sizeof *v);
    for (int i = 0; i < M * M; i++) g[i] = (p[i].c[3] >= .5f) == inside ? 1e12f : 0;
    for (int x = 0; x < M; x++) { for (int y = 0; y < M; y++) f[y] = g[y * M + x]; line1(f, M, d, v, z); for (int y = 0; y < M; y++) g[y * M + x] = d[y]; }
    for (int y = 0; y < M; y++) { line1(g + y * M, M, d, v, z); memcpy(g + y * M, d, M * sizeof *d); }
    free(f); free(d); free(z); free(v); return g;
}
typedef struct { float d, nx, ny; } field;
static field* distance(const px* big) {
    int M = N * Z; float *in = edt(big, 1, M), *out = edt(big, 0, M); field* f = calloc(N * N, sizeof *f); float range = .2f * T;
    for (int i = 0; i < M * M; i++) in[i] = (in[i] > 0 ? fmaxf(0, sqrtf(fminf(in[i], 1e10f)) - .5f) : -fmaxf(0, sqrtf(fminf(out[i], 1e10f)) - .5f)) / Z;
    EACH { float s = 0; for (int j = 0; j < Z * Z; j++) s += in[(y * Z + j / Z) * M + x * Z + j % Z]; f[y * N + x].d = fminf(range, fmaxf(-range, s / (Z * Z))); }
    EACH { int l = y * N + (x ? x - 1 : 0), r = y * N + (x < N - 1 ? x + 1 : x), t = (y ? y - 1 : 0) * N + x, b = (y < N - 1 ? y + 1 : y) * N + x; float gx = f[l].d - f[r].d, gy = f[t].d - f[b].d, n = hypotf(gx, gy); if (n > 1e-6f) f[y * N + x].nx = gx / n, f[y * N + x].ny = gy / n; } // outwards
    free(in); free(out); return f;
}

static float LX = -.70710678f, LY = -.70710678f; // from the upper left; y down
static float light(float c, float spread, float bias) { float k = cosf(spread), f = sat((c - k) / fmaxf(1 - k, 1e-6f)); return f / fmaxf(1 + (1 - f) * (1 / bias - 2), 1e-6f); }
static void shine(px* to, const field* f, float dist, float inset, float op, float spread, float bias, float curvature) { // glassHighlight, blend mode 27
    if (op <= 0) return;
    ALL(i) { float d = f[i].d - inset, w = .833f, a = sat((dist - d) / w + .5f) * sat(d / w + .5f); if (a <= 0) continue;
        float v = op * a * mixf(1, 1 - sat(d / dist), curvature) * light(f[i].nx * LX + f[i].ny * LY, spread, bias); put(&to[i], (px){{v, v, v, v}}, 27, 1); }
}
static void edge(px* to, float dist, float op, float bright, float spread, float sx, float sy, int mode, float bias) { // the light on the tile: a line along its edge
    float c = X0 + T / 2;
    EACH { float d = -tile(x + .5f, y + .5f, corner()), a = 1 - sat(d / dist); if (a <= 0 || d < -2) continue; // rendering mode 2 is a straight ramp over its argument; the tile cuts the outer end
        float ux = x + .5f - c, uy = y + .5f - c, l = hypotf(ux, uy), v = op * a * light(l > 0 ? (ux * sx + uy * sy) / l : 0, spread, bias); put(&to[y * N + x], (px){{v * bright, v * bright, v * bright, v}}, mode, 1); }
}

typedef struct { char kind[8], path[700]; float x, y, w, h, op, fill[14]; int blend, light, filled; } item;
int main(void) {
    char out[700], word[32]; float inset; int dark, white; if (scanf("%699[^\n] %d %f %d %d", out, &N, &inset, &dark, &white) != 5) return 2;
    X0 = inset * N; T = N - 2 * X0; U = T / 1024;
    px* pic = blank(); float bg[10], *open_ = malloc(N * N * sizeof(float)); ALL(i) open_[i] = 1;
    if (scanf(" bg %f %f %f %f %f %f %f %f %f %f", bg, bg + 1, bg + 2, bg + 3, bg + 4, bg + 5, bg + 6, bg + 7, bg + 8, bg + 9) != 10) return 2;
    EACH { float t = sat(((y + .5f - X0) / T - bg[8]) / fmaxf(bg[9] - bg[8], 1e-6f)); px c; for (int k = 0; k < 4; k++) c.c[k] = mixf(bg[k], bg[4 + k], t); for (int k = 0; k < 3; k++) c.c[k] *= c.c[3]; pic[y * N + x] = c; }
    while (scanf(" %31s", word) == 1 && !strcmp(word, "group")) {
        float op, strength, trans, shop; int mode, spec, style, by, n, M = N * Z;
        if (scanf("%f %d %f %d %f %d %f %d %d", &op, &mode, &strength, &spec, &trans, &style, &shop, &by, &n) != 9) return 2;
        px *own = blank(), *all = calloc(M * M, sizeof(px)); field* f = 0; float y0 = 1e9f, y1 = -1e9f; // from the top to the bottom of the shapes that take light (92a3d0, 94c0c5)
        for (int i = 0; i < n; i++) {
            item t; if (scanf(" %7s %699s %f %f %f %f %d %f %d %d", t.kind, t.path, &t.x, &t.y, &t.w, &t.h, &t.blend, &t.op, &t.light, &t.filled) != 10) return 2;
            for (int k = 0; k < 12; k++) if (t.filled && scanf("%f", &t.fill[k]) != 1) return 2;
            if (t.op <= 0) continue;
            char plain[710]; snprintf(plain, sizeof plain, "%s%s", t.path, strcmp(t.kind, "svg") ? "" : ".shape"); // all white, see shape() in icons.py
            px* p = load(t.kind, t.filled ? plain : t.path, t.x, t.y, t.w, t.h, N);
            if (t.filled) EACH { float ax = t.fill[10] - t.fill[8], ay = t.fill[11] - t.fill[9], l = ax * ax + ay * ay, s = l > 0 ? sat((((x + .5f - X0) / T - t.fill[8]) * ax + ((y + .5f - X0) / T - t.fill[9]) * ay) / l) : 0; px* q = &p[y * N + x];
                float a = q->c[3] * mixf(t.fill[3], t.fill[7], s); for (int k = 0; k < 3; k++) q->c[k] = a * mixf(t.fill[k], t.fill[4 + k], s); q->c[3] = a; }
            ALL(j) put(&own[j], p[j], t.blend, t.op);
            if (t.light) {
                px* big = load(t.kind, plain, t.x, t.y, t.w, t.h, M);
                float top = t.y, high = t.h; if (!strcmp(t.kind, "svg")) extent(plain, t.w, &top, &high);
                if (high > 0) { y0 = fminf(y0, X0 + top * U); y1 = fmaxf(y1, X0 + (top + high) * U); } // boundingRect: the whole box, also beyond the canvas (Layer::compute_bounds_)
                if (by) { field* g = distance(big); if (!f) f = g; else { ALL(j) if (g[j].d > -1) f[j] = g[j]; free(g); } }
                else for (int j = 0; j < M * M; j++) put(&all[j], big[j], 0, 1);
                free(big);
            }
            free(p);
        }
        if (!f) f = distance(all);
        if (y1 <= y0) y0 = X0, y1 = X0 + T;
        if (style != 0 && shop > 0) { // the shapes' shadow, plus darker
            px* s = blank(); int ox = lroundf(16 * U), oy = ox;
            EACH if (x >= ox && y >= oy) { px q = own[(y - oy) * N + x - ox]; if (style == 3) q.c[0] = q.c[1] = q.c[2] = 0; s[y * N + x] = q; }
            blur(s, (.35f * 64 * U)); ALL(i) put(&pic[i], s[i], 26, shop * op * (style == 3 ? .1f : .5f)); free(s);
        }
        if (strength > 0) { px* b = malloc(N * N * sizeof *b); memcpy(b, pic, N * N * sizeof *b); blur(b, (fminf(strength, 2) * 64 * U)); ALL(i) { float a = sat((f[i].d + 1) / .833f + .5f); a = a * a * (3 - 2 * a); for (int k = 0; k < 4; k++) pic[i].c[k] = mixf(pic[i].c[k], b[i].c[k], a); } free(b); }
        EACH { int i = y * N + x; float m = 1; if (trans > 0 && spec) { float s = sat((y + .5f - y0) / (y1 - y0)), in = sat(f[i].d / (25.8f * U)), lo = 1 - trans, clo = 1 - .39f * trans, cup = 1 - .8f * trans, v = sat(mixf(mixf(cup, clo, s), mixf(1, lo, s), in)); m = v * v * (3 - 2 * v); m = mixf(1, m, sat(in / .833f * 25.8f * U + .5f)); } put(&pic[i], own[i], mode, m * op); }
        ALL(i) open_[i] *= 1 - sat(own[i].c[3] * op); // what the outline still shows
        if (spec) {
            ALL(i) { float d = f[i].d, g = d / (42.38f * U); if (d <= -.5f) continue; g = expf(-.5f * g * g) * sat(d / .833f + .5f); float v = .03f * op * g; put(&pic[i], (px){{v, v, v, v}}, 27, 1); } // bias 0.5: the fraction is g itself
            float so = white ? BY(.04f, .04f, .03f, 0) : BY(.08f, .05f, .05f, .03f), dy = white ? BY(.2f, .2f, .15f, .1f) : BY(.3f, .18f, .2f, .2f), di = white ? BY(12, 7, 9, 9) : BY(12, 12, 10, 10), in = white ? BY(6, 8, 10, 12) : BY(6, 0, 2, 3), least = white ? BY(1, 1, 0, 0) : BY(1, 0, 0, 0), cu = BY(.8f, 0, 0, 0);
            in = fmaxf(in * U, least); shine(pic, f, di * U, in, so * op, M_PI, 1, cu); shine(pic, f, di * U, in, dy * op, 1.8849556f, .5f, cu);
        }
        free(own); free(all); free(f);
    }
    float de = BY(22, 22, 30, 39) * U, cb = 1.1f;
    edge(pic, de, dark ? BY(.05f, .05f, .04f, .03f) : BY(.08f, .08f, .06f, .04f), 1, M_PI, LX, LY, 27, 1);
    edge(pic, de, dark ? BY(.4f, .4f, .3f, .2f) : BY(.6f, .6f, .5f, .4f), cb, 1.3613568f, LX, LY, 0, .5f); edge(pic, de, dark ? BY(.25f, .25f, .2f, .15f) : BY(.4f, .4f, .3f, .25f), cb, 1.134464f, -LX, -LY, 0, .5f);
    // The outline (94ceb0): white on tiles darker than .2. The dark one on tiles brighter than .99 is left out next to a tile's shadow (allowDespiteShadow = false), and ours has one.
    { float L = 0, w = BY(1.3333333f, 1, .6666667f, .6666667f); for (int e = 0; e < 8; e += 4) L += (.2126f * bg[e] + .7152f * bg[e + 1] + .0722f * bg[e + 2]) / 2; // NOT READ: how a gradient's two colours make one brightness; a point is a pixel
      if (L < .2f) EACH { float d = -tile(x + .5f, y + .5f, corner()), a = soft(d - w, tileWidth(x + .5f, y + .5f, corner())) * open_[y * N + x] * .15f; put(&pic[y * N + x], (px){{a, a, a, a}}, 0, 1); } }
    EACH { float a = shape(x, y); for (int k = 0; k < 4; k++) pic[y * N + x].c[k] *= a; }
    // The tile's shadow. RenderBox doesn't blur it but draws the tile again with wider corners and a soft edge (Primitive::make_shadow and set_globals, shader mode 2: two smoothsteps).
    { float dn = BY(10, 15, 25, 25) * U, g = BY(20, 25, 40, 50) * U, R = sqrtf(corner() * corner() + 4 * g * g); EACH { float a = sat(.5f - .169557f / g * tile(x + .5f, y + .5f - dn, R)); a = a * a * (3 - 2 * a); a = a * a * (3 - 2 * a);
        px b = {{0, 0, 0, a * BY(.25f, .25f, .25f, .35f)}}; put(&b, pic[y * N + x], 0, 1); pic[y * N + x] = b; } }
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, N, N); unsigned char* d = cairo_image_surface_get_data(s); int st = cairo_image_surface_get_stride(s);
    EACH { px q = pic[y * N + x]; float a = sat(q.c[3]); unsigned v = (unsigned)lroundf(a * 255) << 24; for (int k = 0; k < 3; k++) v |= (unsigned)lroundf(fminf(a, fmaxf(0, q.c[k])) * 255) << (16 - 8 * k); *(unsigned*)(d + y * st + 4 * x) = v; }
    cairo_surface_mark_dirty(s); return cairo_surface_write_to_png(s, out) != CAIRO_STATUS_SUCCESS;
}
