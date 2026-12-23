#pragma once
#include <GLES3/gl32.h>
#include <algorithm>
#include <cstdlib>
#include "Apple.hpp"
#include <filesystem>
#include <fontconfig/fontconfig.h>
#include <pango/pangocairo.h>
#include <string>
#include <vector>

// Apple's font, if its file is on this computer; "" otherwise.
inline const std::string& appleFont() {
    static const std::string family = [] {
        const auto      path = applePath("fonts/SFNS.ttf");
        std::error_code none;
        return std::filesystem::is_regular_file(path, none) && FcConfigAppFontAddFile(nullptr, (const FcChar8*)path.c_str()) ? ".SF NS" : "";
    }();
    return family;
}

// A line of text as a mask, made again when something about it changes.
struct Text {
    std::string text;
    int         width = 0, w = 0, h = 0, baseline = 0, natural = 0; // px; natural: the width it wants
    int         weight = 0;
    float       size = 0, ink = 0, scale = 1;
    GLuint      texture = 0;

    // `space`: the most it may be wide, in px. `bold`: 400 to 700. `px`: its size, `dense` pixels a point. `light`: 0 for black ink to 1 for white, which CoreGraphics draws thicker.
    void update(const std::string& t, int space, int bold, float px, float light, PangoEllipsizeMode cut, float dense = 1) {
        if (texture && t == text && space == width && px == size && bold == weight && light == ink && dense == scale)
            return;
        text = t, width = space, size = px, weight = bold, ink = light, scale = dense;
        const bool apple = !appleFont().empty();
        // How much CoreGraphics adds, by how light the ink is: measured on macOS 26.7.4
        const double thicker = std::min(.6, px * (light >= .953 ? .032 : light >= .797 ? .027 : light >= .64 ? .022 : light >= .39 ? .017 : .012));
        // At 72 dots per inch a point is a pixel, and the font spaces its letters for the right size.
        static auto* fonts = [] {
            auto* map = pango_cairo_font_map_new();
            pango_cairo_font_map_set_resolution(PANGO_CAIRO_FONT_MAP(map), 72);
            return map;
        }();
        auto draw = [&](cairo_t* c) {
            auto* context = pango_font_map_create_context(fonts);
            auto* options = cairo_font_options_create();
            cairo_font_options_set_hint_style(options, CAIRO_HINT_STYLE_NONE);
            cairo_font_options_set_hint_metrics(options, CAIRO_HINT_METRICS_OFF);
            cairo_font_options_set_antialias(options, CAIRO_ANTIALIAS_GRAY);
            pango_cairo_context_set_font_options(context, options);
            cairo_font_options_destroy(options);
            pango_context_set_round_glyph_positions(context, false);
            auto* layout = pango_layout_new(context);
            g_object_unref(context);
            auto* about  = pango_font_description_from_string(apple ? appleFont().c_str() : "SF Pro Text,Inter,Adwaita Sans,Cantarell,sans-serif");
            pango_font_description_set_weight(about, bold == 700 ? PANGO_WEIGHT_BOLD : bold == 590 ? PANGO_WEIGHT_SEMIBOLD : bold == 510 ? PANGO_WEIGHT_MEDIUM : PANGO_WEIGHT_NORMAL);
            if (apple)
                pango_font_description_set_variations(about, ("wght=" + std::to_string(bold) + ",opsz=" + std::to_string(std::clamp((int)std::round(px / dense), 17, 96))).c_str());
            pango_font_description_set_absolute_size(about, px * PANGO_SCALE);
            pango_layout_set_font_description(layout, about);
            pango_layout_set_text(layout, t.c_str(), t.size());
            pango_layout_set_single_paragraph_mode(layout, true);
            pango_layout_get_pixel_size(layout, &natural, nullptr);
            pango_layout_set_width(layout, std::max(1, space) * PANGO_SCALE);
            pango_layout_set_ellipsize(layout, cut);
            pango_layout_get_pixel_size(layout, &w, &h);
            const double line = pango_layout_get_baseline(layout) / (double)PANGO_SCALE;
            baseline = std::ceil(line); // on a whole pixel, as on macOS
            h = std::max(h, 1) + 1;
            cairo_move_to(c, 0, baseline - line);
            if (apple) {
                pango_cairo_layout_path(c, layout);
                cairo_set_line_width(c, thicker);
                cairo_set_line_join(c, CAIRO_LINE_JOIN_ROUND);
                cairo_fill_preserve(c);
                cairo_stroke(c);
            } else
                pango_cairo_show_layout(c, layout);
            pango_font_description_free(about);
            g_object_unref(layout);
        };
        auto* small = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 1, 1);
        auto* c     = cairo_create(small);
        draw(c);
        cairo_destroy(c);
        cairo_surface_destroy(small);
        w = std::max(1, w + 2), h = std::max(1, h);
        const int iw = w, ih = h;
        auto* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
        c             = cairo_create(surface);
        draw(c);
        w = iw, h = ih;
        cairo_destroy(c);
        cairo_surface_flush(surface);
        if (!texture)
            glGenTextures(1, &texture);
        glBindTexture(GL_TEXTURE_2D, texture);
        glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, cairo_image_surface_get_data(surface));
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
        cairo_surface_destroy(surface);
    }
    // Textures can only go while the GL context is current: they wait in a list.
    inline static std::vector<GLuint> old;
    static void                       clean() {
        glDeleteTextures(old.size(), old.data());
        old.clear();
    }
    ~Text() {
        if (texture)
            old.push_back(texture);
    }
};
