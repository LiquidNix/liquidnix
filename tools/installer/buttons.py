"""The buttons of a title bar, drawn from the recipe that is described in ../analysis/window_buttons.py, which also checks it."""
from PIL import Image

COLOUR = {'close': (1, .3608, .3725), 'minimize': (.9804, .7843, 0), 'zoom': (.2039, .7804, .3490)}
INACTIVE = {'dark': .1373, 'light': .8627}
BAR = {'dark': 40 / 255, 'light': 1}
GLYPH = {'close': 'Close', 'minimize': 'Minimize', 'zoom': 'Zoom', 'fullscreen-enter': 'FullScreenEnter',
         'fullscreen-exit': 'FullScreenExit', 'close-unsaved': 'CloseUnsaved'}
BASE = {'fullscreen-enter': 'zoom', 'fullscreen-exit': 'zoom', 'close-unsaved': 'close'}


def coverage(scale, inner, outer, sub=16):
    """Share of each pixel between two radii around the centre of the 14 pt square."""
    n, step = 14 * scale, 1 / (scale * sub)
    out = []
    for y in range(n):
        for x in range(n):
            far = max(abs(x + .5 - n / 2), abs(y + .5 - n / 2)) / scale
            if far + 1 < inner / 2 ** .5:
                out.append(0.)
                continue
            hit = 0
            for j in range(sub):
                dy = (y * sub + j + .5) * step - 7
                for i in range(sub):
                    dx = (x * sub + i + .5) * step - 7
                    hit += inner * inner <= dx * dx + dy * dy < outer * outer
            out.append(hit / sub ** 2)
    return out


def shapes(scale, cache={}):
    if scale not in cache:
        sub = 16 if scale == 1 else 4
        cache[scale] = coverage(scale, 0, 7, sub), coverage(scale, 6.5, 7, sub)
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
            else:
                v = max(0, c * a - .65 * r * (1 - c))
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
