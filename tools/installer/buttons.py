"""The buttons of a title bar, drawn from the recipe that is described in ../analysis/window_buttons.py, which also checks it."""
from PIL import Image

COLOUR = {'close': (1, .3608, .3725), 'minimize': (.9804, .7843, 0), 'zoom': (.2039, .7804, .3490)}
INACTIVE = {'dark': .1373, 'light': .8627}
BAR = {'dark': 40 / 255, 'light': 1}
GLYPH = {'close': 'Close', 'minimize': 'Minimize', 'zoom': 'Zoom', 'fullscreen-enter': 'FullScreenEnter',
         'fullscreen-exit': 'FullScreenExit', 'close-unsaved': 'CloseUnsaved'}
BASE = {'fullscreen-enter': 'zoom', 'fullscreen-exit': 'zoom', 'close-unsaved': 'close'}


def coverage(scale, inner, outer):
    """Share of each pixel between two radii around the centre of the 14 pt square, as QuartzCore softens an edge: sat(.5 - d / fwidth(d)),
    where fwidth is the difference between neighbours in a block of 2 x 2 pixels. Checked against the pixels of a Mac."""
    n = 14 * scale
    far = [[((x + .5 - n / 2) ** 2 + (y + .5 - n / 2) ** 2) ** .5 for x in range(n)] for y in range(n)]
    out = []
    for y in range(n):
        for x in range(n):
            x0, y0 = x & ~1, y & ~1
            wide = max(abs(far[y][x0 + 1] - far[y][x0]) + abs(far[y0 + 1][x] - far[y0][x]), 1e-6)
            of = lambda r: min(max(.5 - (far[y][x] - r * scale) / wide, 0), 1) if r else 0
            out.append(of(outer) - of(inner))
    return out


def shapes(scale, cache={}):
    if scale not in cache:
        # The ring is a layer .25 inside the button with a border of .5
        cache[scale] = coverage(scale, 0, 7), coverage(scale, 6.25, 6.75)
    return cache[scale]


def glyph(folder, name, scale):
    im = Image.open(folder / f'glyph-{name}.png').convert('RGBA').getchannel('A')
    return [v / 255 for v in im.resize((14 * scale, 14 * scale), Image.BOX).tobytes()]


def button(folder, name, state, appearance, scale):
    """Premultiplied RGBA per pixel; inactive buttons come out as they look on the title bar."""
    disc, ring = shapes(scale)
    grey = state in ('inactive', 'disabled')
    colour = (INACTIVE[appearance],) * 3 if grey else COLOUR[BASE.get(name, name)]
    mark = None
    if state in ('hovered', 'pressed') or name == 'close-unsaved':
        mark = glyph(folder, GLYPH[name], scale)
    out = []
    for i, (a, r) in enumerate(zip(disc, ring)):
        px = []
        for c in colour:
            if grey:                                    # solved over the bar, then stored with the disc's coverage as alpha
                d, light = BAR[appearance], appearance == 'dark'
                v = min(1, d + c * a) if light else max(0, d - a * (1 - c))
                v = min(1, v + .65 * r * c) if light else max(0, v - .65 * r * (1 - c))
                v = v - d * (1 - a)
            else:                                       # the ring darkens the bar below it too, where the edge is soft
                v = max(0, BAR[appearance] * (1 - a) + c * a - .65 * r * (1 - c)) - BAR[appearance] * (1 - a)
            if state == 'pressed':
                v *= 1 - .1706 * a
            if mark:
                white = grey and appearance == 'dark'
                m = mark[i] * (.55 if white else .5)
                v = v * (1 - m) + (m if white else 0)
            px.append(min(max(v, 0), a))
        out.append((*px, a))
    return out


def straight(pixels, scale):
    im = Image.new('RGBA', (14 * scale, 14 * scale))
    im.putdata([(*(round(255 * v / p[3]) if p[3] else 0 for v in p[:3]), round(255 * p[3])) for p in pixels])
    return im
