# Liquid Glass on the GPU

The glass of macOS 26 as GLSL ES 3.20 shaders for a compositor. The formulas and numbers were learned from QuartzCore's `glassBackground` filter (macOS 26.7.4); the shaders are our own,
and one pass does what takes the filter several.

The parts, by the numbers in the comments: §1 the blurred copies of what is behind, §2 the shape, §3 the glass itself, §4 the shadow, §5 its limits, §6 the rim, §8 several panels that melt together,
§9 the tint.

| File | Pass |
|---|---|
| `screen.vert` | One triangle that covers the viewport, for every pass |
| `capture.frag` | Average the screen behind the glass down to 1/4 (regular) or 1/2 (clear) |
| `downsample.frag` | Next level of the pyramid, 13 taps. Runs once per level |
| `glass.frag` | Glass, shadow, tint and rim, for one panel or a merged container |

The uniforms are computed on the CPU for each panel: `Inputs` in [`Glass.hpp`](../../hyprland/plugin/Glass.hpp).

## Result

Average error in levels (0 to 255) against captures of a Mac and of macOS in a virtual machine, on a GeForce RTX 4070 Ti:

| Captures | Average error per region |
|---|---|
| VM, plain, 75 | 0.08–0.14 |
| VM, merged and tinted, 17 | 0.05–0.46 |
| Mac, inactive window, 12 | up to 0.16 |
| Mac, active window, 8 | up to 0.78 |

A version for the CPU, which reads more like the filter, has the same errors to within 0.13. The programs that compare and measure stay with the captures and are not published.
On Mesa's software renderer the inactive Mac captures reach 0.25 instead of 0.16; the plain VM ones stay at
0.07–0.13. No other real GPU was tried.

GPU time per frame, active light glass, average of 500 frames. It leaves out the copy of the
screen that a compositor also has to make.

| Panel | Pyramid | Glass |
|---|---|---|
| Menu bar, 1920×30 | 9 µs | 13 µs |
| Dock, 800×80 | 28 µs | 13 µs |
| Sidebar, 220×900 | 39 µs | 18 µs |
| Large, 1200×700, regular | 48 µs | 48 µs |
| Large, 1200×700, clear | 13 µs | 33 µs |

## Using it in a compositor

- **Colour:** no sRGB textures or framebuffers. The target must hold what is behind the glass, and
  `uScreen` must be a copy of it, because the shader reads and writes the same area.
- **Orientation:** the shaders expect y-up. The capture grid starts at the bottom of the screen, so a
  y-down framebuffer has to be flipped, or the blur shifts by part of a texel.
- **Pyramid storage:** RGBA16F and RGBA8 both work. The average errors differ by at most 0.05 levels.
- **No panel in reach:** `shape()` returns `NONE` there. Take `fwidth` with 0 in its place and draw nothing, or
  false edges appear.
- **Spacing 0** needs one scissored draw per panel, after one for the shadow.
- **When to redraw:** when something changes behind the capture area (the panel grown by `marginWidth`, rounded out to
  whole texels) or behind the drawn shadow (up to 2·ShadowRadius plus its offset). For small glass the shadow
  reaches further than `marginWidth`.
- **What to redraw:** first repaint the scene behind the whole glass and shadow, then copy it to `uScreen`.
  Otherwise the glass from the last frame ends up in its own backdrop.

The plugin does all this in [`Glass.cpp`](../../hyprland/plugin/Glass.cpp). Not done: HDR.
At most 32 panels per container.
