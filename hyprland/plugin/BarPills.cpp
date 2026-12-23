#include "BarPills.hpp"
#include "Gl.hpp"
#include <hyprland/src/render/Texture.hpp>
#include <algorithm>
#include <chrono>
#include <cmath>

using Clock = std::chrono::steady_clock;

struct SBar {
    WP<CWLSurfaceResource>      surface;
    CHyprSignalListener         commit;
    bool                        changed = true;
    int                         empty   = 0; // times in a row without glass
    Clock::time_point           last;
    std::vector<BarPills::Pill> pills;
    std::vector<std::pair<int, int>> tray;
    CBox                             active;
};
static std::vector<std::unique_ptr<SBar>> g_bars;
static GLuint                             g_framebuffer = 0;

std::vector<BarPills::Pill> BarPills::search(const std::vector<unsigned char>& pixels, int W, int H) {
    std::vector<Pill>          pills;
    std::vector<unsigned char> left(W * H);
    for (int i = 0; i < W * H; i++)
        left[i] = pixels[4 * i + 3] == 1;
    std::vector<int> todo;
    for (int start = 0; start < W * H; start++) {
        if (!left[start])
            continue;
        int x0 = W, x1 = -1, y0 = H, y1 = -1, count = 0, topLeft = W;
        todo    = {start};
        left[start] = 0;
        while (!todo.empty()) {
            const int i = todo.back(), x = i % W, y = i / W;
            todo.pop_back();
            count++;
            if (y < y0 || (y == y0 && x < topLeft))
                topLeft = x;
            x0 = std::min(x0, x), x1 = std::max(x1, x), y0 = std::min(y0, y), y1 = std::max(y1, y);
            for (const int n : {x > 0 ? i - 1 : -1, x < W - 1 ? i + 1 : -1, y > 0 ? i - W : -1, y < H - 1 ? i + W : -1})
                if (n >= 0 && left[n])
                    left[n] = 0, todo.push_back(n);
        }
        const int  w = x1 - x0 + 1, h = y1 - y0 + 1;
        const bool inside = std::ranges::any_of(pills, [&](const Pill& p) { return x0 >= p.x && x1 < p.x + p.w && y0 >= p.y && y1 < p.y + p.h; });
        if (w < 16 || h < 16 || count * 6 < w * h || inside)
            continue;
        // On a circle of radius r the topmost row of pixels begins r - sqrt(r - 1/4) from the side.
        const float inset = topLeft - x0, most = std::min(w, h) / 2.F;
        float       radius = 0;
        while (radius < most && radius - std::sqrt(std::max(0.F, radius - .25F)) < inset - .5F)
            radius += .5F;
        // The bytes are as the client sent them: BGRA, from GTK.
        pills.push_back({x0, y0, w, h, radius > most - 2.5F ? most : radius, !pixels[4 * start + 1] && pixels[4 * start] + pixels[4 * start + 2] == 1});
    }
    return pills;
}

static std::vector<unsigned char> read(const SP<CWLSurfaceResource>& surface, int& W, int& H) {
    const auto texture = surface->m_current.texture;
    if (!texture || !texture->m_texID || texture->m_type != Render::TEXTURE_RGBA)
        return {};
    W = texture->m_size.x, H = texture->m_size.y;
    if (W < 1 || H < 1 || W > 16384 || H > 512)
        return {};
    std::vector<unsigned char> pixels;
    Gl::StateGuard             state;
    if (!g_framebuffer)
        glGenFramebuffers(1, &g_framebuffer);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, g_framebuffer);
    glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture->m_texID, 0);
    if (glCheckFramebufferStatus(GL_READ_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE) {
        GLint buffer = 0, alignment = 4, row = 0;
        glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &buffer);
        glGetIntegerv(GL_PACK_ALIGNMENT, &alignment);
        glGetIntegerv(GL_PACK_ROW_LENGTH, &row);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        glPixelStorei(GL_PACK_ALIGNMENT, 4);
        glPixelStorei(GL_PACK_ROW_LENGTH, 0);
        pixels.resize(4UL * W * H);
        glReadPixels(0, 0, W, H, GL_RGBA, GL_UNSIGNED_BYTE, pixels.data());
        glPixelStorei(GL_PACK_ROW_LENGTH, row);
        glPixelStorei(GL_PACK_ALIGNMENT, alignment);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, buffer);
    }
    glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, 0, 0);
    // GTK draws with 2 pixels a point on every scaled display. Each point becomes its most opaque pixel, so that everything here counts in points.
    const int n = std::max(1, surface->m_current.scale);
    if (n > 1 && !pixels.empty()) {
        const int                  w = W / n, h = H / n;
        std::vector<unsigned char> small(4UL * w * h);
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++) {
                const unsigned char* best = &pixels[4UL * (y * n * W + x * n)];
                for (int i = 1; i < n * n; i++)
                    if (const auto* p = &pixels[4UL * ((y * n + i / n) * W + x * n + i % n)]; p[3] > best[3])
                        best = p;
                std::copy_n(best, 4, &small[4UL * (y * w + x)]);
            }
        pixels = std::move(small), W = w, H = h;
    }
    return pixels;
}

std::vector<std::pair<int, int>> BarPills::items(const SP<CWLSurfaceResource>& surface, int gap) {
    int                              W = 0, H = 0;
    const auto                       pixels = read(surface, W, H);
    std::vector<std::pair<int, int>> all;
    if (pixels.empty())
        return all;
    for (int i = 0; i < W; i++) {
        bool drawn = false;
        for (int y = 0; y < H && !drawn; y++)
            drawn = pixels[4UL * (y * W + i) + 3] > 8; // not the marks
        if (!drawn)
            continue;
        if (all.empty() || i - (all.back().first + all.back().second - 1) > gap)
            all.emplace_back(i, 1);
        all.back().second = i + 1 - all.back().first;
    }
    return all;
}

std::optional<std::pair<int, int>> BarPills::item(const SP<CWLSurfaceResource>& surface, int x, int gap) {
    std::optional<std::pair<int, int>> best;
    int                                least = gap;
    for (const auto& [from, width] : items(surface, gap))
        if (const int away = std::max({from - x, x - (from + width - 1), 0}); away < least)
            least = away, best = {from, width};
    return best;
}

static SBar& barOf(const SP<CWLSurfaceResource>& surface) {
    auto it = std::ranges::find_if(g_bars, [&](const auto& b) { return b->surface == surface; });
    if (it == g_bars.end()) {
        auto bar     = std::make_unique<SBar>();
        bar->surface = surface;
        bar->commit  = surface->m_events.commit.listen([b = bar.get()] { b->changed = true; });
        g_bars.push_back(std::move(bar));
        it = std::prev(g_bars.end());
    }
    return **it;
}

// The mark may lie on a bar's own: green and no blue, nearly transparent. Neither text nor symbols have that.
static std::vector<std::pair<int, int>> marked(const std::vector<unsigned char>& pixels, int W, int H) {
    std::vector<std::pair<int, int>> all;
    for (int x = 0; x < W; x++) {
        int rows = 0;
        for (int y = 0; y < H; y++) {
            const auto* p = &pixels[4UL * (y * W + x)]; // BGRA
            rows += p[3] >= 1 && p[3] <= 3 && p[1] >= 1 && p[0] == 0;
        }
        if (rows < 4)
            continue;
        if (all.empty() || all.back().first + all.back().second != x)
            all.emplace_back(x, 0);
        all.back().second++;
    }
    return all;
}

// The mark of the active workspace: blue and no green. The soft edges of letters can have single pixels like that anywhere in the bar, so only the widest
// block of columns with several of them counts.
static CBox blue(const std::vector<unsigned char>& pixels, int W, int H) {
    const auto is = [&](int x, int y) {
        const auto* p = &pixels[4UL * (y * W + x)]; // BGRA
        return p[3] >= 1 && p[3] <= 3 && p[0] >= 1 && p[1] == 0;
    };
    int from = 0, width = 0;
    for (int x = 0, start = 0; x < W; x++) {
        int rows = 0;
        for (int y = 0; y < H; y++)
            rows += is(x, y);
        if (rows < 4)
            start = x + 1;
        else if (x + 1 - start > width)
            from = start, width = x + 1 - start;
    }
    if (width < 8)
        return {};
    const auto some = [&](int x) { // its round ends have fewer
        for (int y = 0; y < H; y++)
            if (x >= 0 && x < W && is(x, y))
                return true;
        return false;
    };
    for (int n = 0; n < 2 && some(from - 1); n++)
        from--, width++;
    for (int n = 0; n < 2 && some(from + width); n++)
        width++;
    int y0 = H, y1 = -1;
    for (int y = 0; y < H; y++) {
        int columns = 0;
        for (int x = from; x < from + width; x++)
            columns += is(x, y);
        if (columns >= 4)
            y0 = std::min(y0, y), y1 = y;
    }
    return y1 < 0 ? CBox{} : CBox{(double)from, (double)y0, (double)width, y1 + 1. - y0};
}

CBox BarPills::active(const SP<CWLSurfaceResource>& surface) { return barOf(surface).active; }

const std::vector<std::pair<int, int>>& BarPills::tray(const SP<CWLSurfaceResource>& surface) {
    return barOf(surface).tray; // as of the last frame
}

const std::vector<BarPills::Pill>& BarPills::find(const SP<CWLSurfaceResource>& surface) {
    std::erase_if(g_bars, [](const auto& b) { return !b->surface; });
    SBar& bar = barOf(surface);
    // Reading a picture back takes time, so a bar without glass is only looked at every two seconds.
    const auto now = Clock::now();
    if (!bar.changed || (bar.empty >= 3 && now - bar.last < std::chrono::seconds(2)))
        return bar.pills;
    int        W = 0, H = 0;
    const auto pixels = read(surface, W, H);
    if (pixels.empty())
        return bar.pills;
    bar.pills   = search(pixels, W, H);
    bar.tray    = marked(pixels, W, H);
    bar.active  = blue(pixels, W, H);
    bar.changed = false;
    bar.last    = now;
    bar.empty   = bar.pills.empty() ? bar.empty + 1 : 0;
    return bar.pills;
}

void BarPills::clear() {
    g_bars.clear();
    if (g_framebuffer)
        glDeleteFramebuffers(1, &g_framebuffer);
    g_framebuffer = 0;
}
