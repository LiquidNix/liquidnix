"""Makes the pictures that LiquidNix uses out of files of macOS: one function per kind of wanted.py. Used by import.py.

Every function gets the folder with Apple's files (named as fetch.py names them) and the folder to write into. Where a number was read is said in the docs that are named.
Needs Pillow, rsvg-convert, pdftocairo, ffmpeg, and ./icon made from icon.c.
"""
import base64, concurrent.futures as pool, glob, io, os, plistlib, re, shutil, struct, subprocess, sys, tempfile
from pathlib import Path
from PIL import Image, ImageCms, ImageDraw, ImageFont
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import buttons, car, icons as recipe, symbols as sf

JOBS = max(1, min(6, (os.cpu_count() or 2) // 2))


def find(files, end):
    """The file whose path ends so."""
    all_ = [p for p in files.iterdir() if p.name.endswith(end.replace('/', '__'))]
    if not all_: raise FileNotFoundError(end)
    return min(all_, key=lambda p: len(p.name))


def many(work, items):
    with pool.ThreadPoolExecutor(JOBS) as p: return list(p.map(work, items))


def pdf(data, width, tmp):
    """The first page, `width` pixels wide."""
    f = Path(tempfile.mkstemp(dir=tmp)[1]); f.write_bytes(data)
    subprocess.run(['pdftocairo', '-png', '-transp', '-singlefile', '-scale-to-x', str(width), '-scale-to-y', '-1', str(f), str(f)], check=True)
    return Image.open(f'{f}.png').convert('RGBA')


# ---- copied as they are ----
def fonts(files, out):
    for n in 'SFNS.ttf', 'SFNSMono.ttf', 'ADTNumeric.ttc': shutil.copyfile(find(files, 'Library/Fonts/' + n), out / n)


def sounds(files, out):
    for n in 'Screen Capture.aif', 'Grab.aif', 'Volume Mount.aif', 'Volume Unmount.aif', 'volume.aiff', 'drag to trash.aif', 'poof item off dock.aif', 'empty trash.aif', 'move to trash.aif', 'media_handoff.caf', 'Invitation.aiff':
        shutil.copyfile(find(files, '/' + n), out / n)
    # What people choose as the alert sound
    for f in files.iterdir():
        if 'System__Library__Sounds__' in f.name: shutil.copyfile(f, out / f.name.split('__')[-1])


# ---- photographs ----
def heif(path, tmp):
    """Its pictures in sRGB, first the light one, then the dark one if there is one. Which is which is a property list in its metadata: "apple_desktop:apr", l and d are their numbers."""
    data = path.read_bytes(); order = [0]
    if m := re.search(rb'apple_desktop:apr\s*(?:=\s*["\']|>)\s*([A-Za-z0-9+/=\s]+)', data):
        kinds = plistlib.loads(base64.b64decode(m[1])); order = [kinds.get('l', 0), kinds.get('d', 1)]
    i = data.find(b'colrprof'); profile = None
    if i >= 0: n, = struct.unpack('>I', data[i - 4:i]); profile = ImageCms.ImageCmsProfile(io.BytesIO(data[i + 8:i - 4 + n]))
    # A large picture is a group of tiles, a small one a single stream
    groups = subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'stream_group=type', '-of', 'default=nw=1', str(path)], capture_output=True, text=True).stdout.count('Tile Grid')
    for number, k in enumerate(order):
        to = Path(tmp) / f'{path.name}.{number}.png'
        which = [f'0:g:{k}'] if groups > 0 else [f'0:v:{k}']
        graph = ['-filter_complex', f'[{which[0]}]null[v]', '-map', '[v]'] if groups else ['-map', which[0]]
        subprocess.run(['ffmpeg', '-v', 'error', '-threads', '2', '-y', '-i', str(path), *graph, '-frames:v', '1', '-pix_fmt', 'rgb24', '-compression_level', '1', str(to)], check=True)
        im = Image.open(to).convert('RGB'); to.unlink()
        shown = ImageCms.profileToProfile(im, profile, ImageCms.createProfile('sRGB'), outputMode='RGB') if profile else im
        if b'auxid:1' in data or b'aux:alpha' in data:      # transparency is a picture of its own, the second stream
            subprocess.run(['ffmpeg', '-v', 'error', '-y', '-i', str(path), '-map', '0:v:1', '-frames:v', '1', '-pix_fmt', 'gray', str(to)], check=True)
            alpha = Image.open(to).convert('L'); shown = shown.convert('RGBA'); shown.putalpha(alpha); to.unlink()
        yield shown


def user_pictures(files, out):
    def one(p):
        with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
            group, name = p.stem.split('User Pictures__')[1].split('__'); next(heif(p, tmp)).save(out / f'{group}-{name}.png')
    many(one, [p for p in files.iterdir() if '__User Pictures__' in p.name])


def desktop(files, out, names):
    def one(p):
        name = p.stem.split('__')[-1]
        with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
            for n, im in zip(names.get(name) or [name, f'{name} (dark)'], heif(p, tmp)): im.save(out / f'{n}.jpg', quality=92)
    with pool.ThreadPoolExecutor(2) as p: list(p.map(one, [p for p in files.iterdir() if p.suffix == '.heic' and ('NeptuneOne' if names else '__Desktop Pictures__') in p.name]))   # 110 MB of pixels each


def wallpapers(files, out):
    shutil.copyfile(find(files, 'DefaultAerial.jpg'), out / 'Tahoe.jpg'); desktop(files, out, {'TahoeLight': ['Tahoe Light'], 'TahoeDark': ['Tahoe Light (dark)']})


def more_wallpapers(files, out): desktop(files, out, {})


# ---- window buttons ----
def window_buttons(files, out):
    with tempfile.TemporaryDirectory() as tmp:
        for r in car.Car(find(files, 'DesignLibrary.framework/Versions/A/Resources/Assets.car')).renditions():
            if r.facet and r.facet.startswith('WindowControls/') and r.layout == 9:
                pdf(r.data[r.data.find(b'%PDF'):], 448, tmp).save(f"{tmp}/glyph-{r.facet.split('/')[1]}.png")
        for name in buttons.GLYPH:
            for state in 'idle', 'hovered', 'pressed', 'inactive', 'disabled':
                for look in 'light', 'dark':
                    for scale in 1, 8: buttons.straight(buttons.button(Path(tmp), name, state, look, scale), scale).save(out / f'{name}-{state}-{look}@{scale}x.png')


# ---- symbols: docs/apple-files.md ----
SYMBOLS = '''wifi wifi|wifi-off wifi.slash|bluetooth bluetooth|moon moon.fill|sun-min sun.min.fill|sun sun.max.fill|speaker-muted speaker.slash.fill|speaker-0 speaker.fill|speaker-1 speaker.wave.1.fill
speaker-2 speaker.wave.2.fill|speaker-3 speaker.wave.3.fill|play play.fill|pause pause.fill|next forward.fill|previous backward.fill|contrast circle.lefthalf.filled|night nightshift|capture camera.viewfinder
search magnifyingglass|note music.note|cross xmark|warning exclamationmark.triangle|output airplay.audio|logo apple.logo|control-center switch.2|check checkmark|chevron chevron.right|window macwindow|bell bell.fill
battery battery.100percent|power power|go arrow.forward.circle|lock lock.fill|mic microphone.fill|mic-muted microphone.slash.fill|cpu cpu|memory memorychip|display display|thermometer thermometer.medium
gear gearshape.fill|photo photo|palette paintpalette|clipboard document.on.clipboard|keyboard keyboard|coffee cup.and.saucer.fill|coffee-off cup.and.saucer|updates arrow.down.circle|bar menubar.rectangle
apps square.grid.2x2|ethernet cable.connector|headphones headphones|tray tray|bluetooth-off bluetooth.slash|dark-mode appearance.darkmode|airdrop airdrop|airdrop-off airdrop.slash|browse-apps appstore
browse-files folder|browse-actions app.2.stack.3d|browse-clipboard document.on.clipboard'''
# Over the title of a page of the first start. OnBoardingKit's come out at 95 x 95 (globe) and 120 x 77 (keyboard), which is the large outline at 63 points
FIRST = 'first-globe globe|first-command command|first-sparkles sparkles|first-download square.and.arrow.down'
WEIGHTS = {'': ('regular', 2), '-medium': ('medium', 2), '-semibold': ('semibold', 2), '-large': ('regular', 3), '-medium-large': ('medium', 3)}
# In menus: 13 points at the small size, "m": medium. The last number is the value of a symbol that fills up
MENU = '''check checkmark bold|minus minus bold|chevron chevron.right bold|window macwindow regular|key-command command semibold|key-shift shift semibold|key-option option semibold|key-control control semibold
key-delete delete.left semibold|key-forward-delete delete.right semibold|key-return return semibold|key-escape escape semibold|key-left arrowtriangle.left.fill semibold|key-right arrowtriangle.right.fill semibold
key-up arrowtriangle.up.fill semibold|key-down arrowtriangle.down.fill semibold|key-tab arrow.right.to.line.compact semibold|key-page-up arrow.up semibold|key-page-down arrow.down semibold
chevron-up chevron.up semibold|chevron-down chevron.down semibold|row-lock lock.fill regular m|row-more ellipsis.circle regular m|row-info info.circle regular m|row-badge circlebadge.fill regular m
row-check checkmark bold m|row-warning exclamationmark.triangle.fill regular m|row-wifi-1 wifi regular m .33|row-wifi-2 wifi regular m .67|row-wifi-3 wifi regular m 1|row-plus plus regular m
row-minus minus regular m|row-play play.circle regular m
fi-clock clock regular m|fi-folder-badge-person-crop folder.badge.person.crop regular m|fi-appstore appstore regular m|fi-menubar-dock-rectangle menubar.dock.rectangle regular m|fi-document document regular m|fi-arrow-down-circle arrow.down.circle regular m|fi-house house regular m|fi-internaldrive internaldrive regular m|fi-externaldrive externaldrive regular m|fi-desktopcomputer desktopcomputer regular m|fi-opticaldisc opticaldisc regular m|fi-trash trash regular m|fi-photo photo regular m|fi-music-note music.note regular m|fi-film film regular m|fi-folder folder regular m|fi-network network regular m
fi-chevron-backward chevron.backward regular m|fi-chevron-forward chevron.forward regular m|fi-square-grid-2x2 square.grid.2x2 regular m|fi-list-bullet list.bullet regular m|fi-rectangle-split-3x1 rectangle.split.3x1 regular m|fi-squares-below-rectangle squares.below.rectangle regular m|fi-square-grid-3x1-below-line-grid-1x2 square.grid.3x1.below.line.grid.1x2 regular m|fi-square-and-arrow-up square.and.arrow.up regular m|fi-tag tag regular m|fi-ellipsis ellipsis regular m|fi-magnifyingglass magnifyingglass regular m|fi-eject-fill eject.fill regular m|fi-circle-fill circle.fill regular m|fi-xmark-circle-fill xmark.circle.fill regular m'''
# The menu bar: name, symbol, points, width of its place (- : as wide as the symbol), value, "two" for primary and tertiary.
BAR = '''wifi-0 wifi 15 22 0 two|wifi-1 wifi 15 22 .32 two|wifi-2 wifi 15 22 .66 two|wifi-3 wifi 15 22 1 two|wifi-off wifi.slash 15 22 - two|wifi-problem wifi.exclamationmark 15 22 - two|ethernet ethernet 15 22 - two
hotspot personalhotspot 15 22 - two|sound-muted speaker.slash.fill 14 22|sound-1 speaker.wave.3.fill 14 22 .01|sound-2 speaker.wave.3.fill 14 22 .34|sound-3 speaker.wave.3.fill 14 22 1|headphones headphones 14 22
control-center switch.2 14 26|mic microphone.fill 14 -|mic-muted microphone.slash.fill 14 -|brightness sun.max.fill 14 -|awake cup.and.saucer.fill 14 -|awake-off cup.and.saucer 14 -|cpu cpu 14 -|memory memorychip 14 -
temperature thermometer.medium 14 -|display display 14 -|clipboard document.on.clipboard 14 -|updates arrow.down.circle 14 -|keys keyboard 14 -|wallpaper photo 14 -|theme paintpalette 14 -|bars menubar.rectangle 14 -
hyde gearshape.fill 14 -|screen inset.filled.rectangle.badge.record 14 23|search magnifyingglass 13 -'''
rows = lambda s: [x.split() for x in s.replace('\n', '|').split('|')]


def symbols(files, out):
    known = {}
    for b in 'CoreGlyphs', 'CoreGlyphsPrivate':
        for n, s in sf.outlines(car.Car(find(files, f'{b}.bundle/Contents/Resources/Assets.car'))).items(): known.setdefault(n, s)
    jobs = []
    table = ['name\twidth_pt\theight_pt\tsymbol\tcatalogue']
    for name, symbol in rows(SYMBOLS):
        for end, (weight, size) in WEIGHTS.items():
            g = sf.blend(known[symbol], weight, size); w, h, x, y = sf.box(g, 20); jobs.append((sf.svg(g, 8 * 20 / 13, w * 8, h * 8, x * 8, y * 8), f'{name}{end}'))
            if not end: table.append(f'{name}\t{w}\t{h}\t{symbol}\t-')
    for name, symbol, weight, *more in rows(MENU):
        g = sf.blend(known[symbol], weight, 2 if more else 1); w, h, x, y = sf.box(g, 13); k = 160 / 13
        jobs.append((sf.svg(g, k, round(w * k), round(h * k), x * k, y * k, value=float(more[1]) if len(more) > 1 else None, set_=known[symbol]), f'{name}-menu'))
    for name, symbol in rows(FIRST):
        g = sf.blend(known[symbol], 'regular', 3); w, h, x, y = sf.box(g, 63); jobs.append((sf.svg(g, 4 * 63 / 13, round(w * 4), round(h * 4), x * 4, y * 4), name))
    bar = ['name\tframe\twidth\tsymbol\tsize\tvalue\tpeak']
    for name, symbol, points, width, *more in rows(BAR):
        points = float(points); leveled = 'two' in more or (name != 'search' and sf.levels(known[symbol])); g = sf.blend(known[symbol], 'medium', 2, 'hierarchical' if leveled else 'monochrome'); w, h, x, y = sf.box(g, points); value = more[0] if more else '-'
        frame = float(w if width == '-' else width); room = 4; k = points / 13; base = g[4] * k
        if name == 'search': high, top = h, y       # AppKit's: the picture alone
        else: high, top = 22, 16 - base             # the text's baseline is 16 below the top
        jobs.append((sf.svg(g, 8 * k, round((frame + 2 * room) * 8), high * 8, (room + (frame - w) / 2 + x) * 8, top * 8, value=None if value == '-' else float(value), set_=known[symbol], two='two' in more), f'item-{name}'))
        bar.append(f'{name}\t{frame}\t{frame + 2 * room}\t{symbol}\t{points}\t{value}\t1')
    many(lambda j: sf.draw(j[0], str(out / f'{j[1]}.png')), jobs)
    (out / 'symbols.tsv').write_text('\n'.join(table) + '\n'); (out / 'bar.tsv').write_text('\n'.join(bar) + '\n')
    # The battery's parts are PDFs of Control Center, in the middle of their places
    places = {'outline': (23, 12), 'cap': (2, 14), 'bolt': (11, 14), 'bolt-mask': (11, 14), 'plug': (11, 14), 'plug-mask': (11, 14), 'alert': (11, 14), 'missing': (11, 14)}
    with tempfile.TemporaryDirectory() as tmp:
        for r in car.Car(find(files, 'ControlCenter.app/Contents/Resources/Assets.car')).renditions():
            if r.layout != 9 or not (r.facet or '').startswith('battery-') or r.facet[8:] not in places: continue
            data = r.data[r.data.find(b'%PDF'):]; w, h = places[r.facet[8:]]; pw = float(re.search(rb'/MediaBox ?\[\s*\S+\s+\S+\s+(\S+)', data)[1])
            im = pdf(data, round(pw * 8), tmp); all_ = Image.new('L', (w * 8, h * 8)); all_.paste(im.getchannel('A'), ((w * 8 - im.width) // 2, (h * 8 - im.height) // 2)); white(all_).save(out / f'{r.facet}.png')
    # The bar's logo is the letter U+F8FF of the font at 20 points, on a place 14 wide and 30 high. AppKit centres the height of capitals, rounds down and adds 1
    font = ImageFont.truetype(str(find(files, 'Library/Fonts/SFNS.ttf')), 160)
    axes = font.get_variation_axes(); want = {'Optical Size': 20, 'Weight': 400}
    font.set_variation_by_axes([want.get(a['name'].decode() if isinstance(a['name'], bytes) else a['name'], a['default']) for a in axes])
    letter = Image.new('L', (14 * 8, 30 * 8)); ImageDraw.Draw(letter).text((0, 240 - 8 * (int((30 - .7046 * 20) / 2) + 1)), '\uf8ff', font=font, fill=255, anchor='ls'); white(letter).save(out / 'logo-letter.png')


def white(alpha):
    im = Image.new('RGBA', alpha.size, (255, 255, 255, 0)); im.putalpha(alpha); return im


# ---- icons ----
def icns(path, side):
    """The picture of an .icns that is nearest above `side`, made as large as that."""
    with Image.open(path) as im:
        sizes = sorted((w * s, (w, h, s)) for w, h, s in im.info['sizes']); im = im.icns.getimage(next((s for w, s in sizes if w >= side), sizes[-1][1])); im.load()
    return im.convert('RGBA').resize((side, side), Image.LANCZOS)


CORE = 'CoreTypes.bundle/Contents/Resources/Assets.car'


def finished(catalogue, name, side):
    r = min((r for r in catalogue.renditions() if r.facet == name and r.w >= side and r.layout in (12, 1003)), key=lambda r: r.w); w, h, p = car.picture(r)
    im = Image.frombytes('RGBA', (w, h), p); return im if w == side else im.resize((side, side), Image.LANCZOS)


def folder(catalogue, side):
    all_ = Image.new('RGBA', (side, side))
    for part in 'BackFlap', 'FrontFlap': all_.alpha_composite(finished(catalogue, f'FolderComponent_{part}/image_512', side))
    return all_


THEME = '''[Icon Theme]
Name={}
Comment=The icons of macOS, made on this computer from Apple's files
Inherits=Adwaita,hicolor
Directories=512x512/apps,512x512/places,512x512/mimetypes
''' + ''.join(f'\n[512x512/{d}]\nSize=512\nMinSize=16\nMaxSize=1024\nType=Scalable\nContext={c}\n' for d, c in (('apps', 'Applications'), ('places', 'Places'), ('mimetypes', 'MimeTypes')))


def icons(files, out):
    names = [l.rstrip('\n').split(' = ') for l in open(HERE / 'names.txt') if ' = ' in l and l[0] != '#']
    plain = {'Trash Empty': 'TrashIcon', 'Trash Full': 'FullTrashIcon'}; core = car.Car(find(files, CORE))     # the document is drawn by IconServices, which is still to be read
    jobs = []
    for look, theme, title in ('light', 'macos', 'macOS'), ('dark', 'macos-dark', 'macOS Dark'):
        base = out / theme; (base / 'original').mkdir(parents=True)
        for d in 'apps', 'places', 'mimetypes': (base / '512x512' / d).mkdir(parents=True)
        (base / 'index.theme').write_text(THEME.format(title))
        for p in files.iterdir():
            if (m := re.search(r'__([^_]+)\.app__Contents__Info\.plist$', p.name)): jobs.append((p, m[1], look, base / 'original'))
        for name, file in plain.items(): icns(find(files, f'CoreTypes.bundle/Contents/Resources/{file}.icns'), 512).save(base / 'original' / f'{name}.png')
        folder(core, 512).save(base / 'original/Generic Folder.png'); finished(core, 'GenericApplicationIcon', 512).save(base / 'original/Generic Application.png')
        jobs_names = [(base, n, r) for n, r in names]
        for b, name, rest in jobs_names:
            context, links = rest.split(':')
            for l in links.split(): os.symlink(f'../../original/{name}.png', b / '512x512' / context / f'{l}.png')
    with pool.ProcessPoolExecutor(JOBS) as p: missing = [m for m in p.map(app_icon, jobs) if m]
    if missing: print('no icon:', ', '.join(sorted(set(missing))))
    for theme in 'macos', 'macos-dark':     # nothing that leads nowhere
        for l in (out / theme / '512x512').rglob('*.png'):
            if not l.exists(): l.unlink()


def app_icon(job):
    plist, name, look, to = job; info = plistlib.loads(plist.read_bytes()); of = lambda end: Path(str(plist)[:-len('Info.plist')] + 'Resources__' + end); to = to / f'{name}.png'
    icon = info.get('CFBundleIconName'); catalogue = of('Assets.car')
    if icon and catalogue.exists():
        try:
            with tempfile.TemporaryDirectory() as tmp:
                subprocess.run([os.environ.get('ICON', str(HERE / 'icon'))], input=recipe.describe(str(catalogue), icon, str(to), 512, look, tmp), text=True, check=True)
            return
        except (SystemExit, NotImplementedError, KeyError, ValueError, IndexError, subprocess.CalledProcessError): to.unlink(missing_ok=True)
    file = of(re.sub(r'(\.icns)?$', '.icns', info.get('CFBundleIconFile') or icon or 'AppIcon', count=1))
    if not file.exists(): return name
    icns(file, 512).save(to)


# ---- dialogs and the pointer of a screenshot ----
def dialogs(files, out):
    def fit(im, side, name):
        k = side / max(im.size)
        for n, end in (1, ''), (2, '@2x'):
            w, h = round(im.width * k * n), round(im.height * k * n); all_ = Image.new('RGBA', (side * n, side * n)); all_.paste(im.resize((w, h), Image.LANCZOS), ((side * n - w) // 2, (side * n - h) // 2)); all_.save(out / f'{name}{end}.png')
    for r in car.Car(find(files, 'CoreWLANKit.framework/Versions/A/Resources/Assets.car')).renditions():
        if r.facet == 'WiFi_64' and r.key.get('scale') == 2: w, h, p = car.picture(r); fit(Image.frombytes('RGBA', (w, h), p), 64, 'wifi')
    fit(Image.open(find(files, '/BluetoothIcon.png')).convert('RGBA'), 64, 'bluetooth')
    fit(icns(find(files, '/Removable.icns'), 128), 64, 'disk'); fit(finished(car.Car(find(files, CORE)), 'AlertCautionIcon', 256), 16, 'caution')
    for name, file in ('imac', 'imac-2021-blue'), ('macbookpro', 'macbookpro-16-2021-space-gray'):
        for side, end in (256, ''), (512, '@2x'): icns(find(files, f'/com.apple.{file}.icns'), side).save(out / f'{name}{end}.png')
    for file, name in ('LogOut', 'log-out'), ('Restart', 'restart'), ('ShutDown', 'shut-down'):
        im = Image.open(find(files, f'/{file}.tiff'))
        for i in range(im.n_frames): im.seek(i); im.convert('RGBA').save(out / f"{name}{'@2x' if im.width == 112 else ''}.png")


def capture(files, out):
    data = find(files, 'usr/sbin/screencapture').read_bytes()
    for m in re.finditer(rb'\x89PNG\r\n\x1a\n.*?IEND....', data, re.S):
        if name := {(32, 32): 'cross.png', (64, 64): 'cross@2x.png'}.get(struct.unpack('>II', m[0][16:24])): (out / name).write_bytes(m[0])
    with tempfile.TemporaryDirectory() as tmp:
        for n, end in (1, ''), (2, '@2x'): pdf(find(files, 'screenshotwindow/cursor.pdf').read_bytes(), 28 * n, tmp).save(out / f'screenshotwindow{end}.png')


# The coloured icons of the sidebar and of rows, as IconFoundation makes them (docs/icons.md, "A symbol on a tile"): name, symbol, colour of the tile, and the symbol's place in 20 points.
# Spotlight's is an icon of its own on the Mac. This one is made like the others
TILES = '''appearance appearance.darkmode black 2 2 16 16|dock menubar.dock.rectangle black 2.5 4 15 12|bar switch.2 gray 3 3 14 13.5|lock lock.dots.fill black 3 2.5 14 15
mouse magicmouse.fill gray 5.5 2 9 16|trackpad rectangle.and.hand.point.up.left.fill gray 3 2.5 17 15.5|keyboard keyboard.fill gray 1.5 4.5 17 11|wallpaper apple.photos cyan 1.5 1.5 17 17
sound speaker.wave.3.fill pink 1.5 4 17 12|notifications bell.badge.fill red 3 1.5 14 16|accessibility accessibility blue 2 2 16 16|displays sun.max.fill blue 2 2 16 16
general gear gray 1.5 1.5 17 17|about desktopcomputer gray 2.5 3.5 15 13|wifi wifi blue 1.5 4 17 12|bluetooth bluetooth blue 5 2.5 9.5 15
network network blue 2 2 16 16|focus moon.fill indigo 3.5 3 13.5 13.5|users person.2.fill blue 1.5 4 18 12.5|printers printer.fill gray 1.5 3 17 15
updates gear.badge gray 2 1 16 17|storage externaldrive.fill gray 2 4 16 12|login list.bullet gray 3 4.5 14 10.5|language globe blue 2.5 2.5 15 15
date calendar.badge.clock blue 3 3.5 16.5 14.5|battery battery.100percent green 2 6 17 8|energy bolt.fill green 5 2 10 15.5|ethernet ethernet gray 1.5 5 17 10
vpn network.connected.to.line.below blue 3.5 1.5 13 17|user-group person.2.fill gray 1.5 4 18 12.5|firewall firewall.fill orange 4 3 12 14.5|spotlight magnifyingglass blue 2.5 2.5 15 15'''
TILE_COLOURS = {'gray': ((.5569, .5569, .5765), (.5961, .5961, .6157)), 'blue': ((0, .5333, 1), (0, .5686, 1)), 'black': ((0, 0, 0), (0, 0, 0)), 'red': ((1, .2196, .2353), (1, .2588, .2706)), 'pink': ((1, .1765, .3333), (1, .2157, .3725)),
    'green': ((.2039, .7804, .3490), (.1882, .8196, .3451)), 'orange': ((1, .5529, .1569), (1, .5725, .1882)), 'indigo': ((.3804, .3333, .9608), (.4275, .4863, 1)), 'cyan': ((0, .7529, .9098), (.2353, .8275, .9961))}
def tile(outline, colour, place, look, size, out):
    """The stack that -[IFSymbol _iconStackForGraphicSymbolDescriptor:] hands to the renderer: a colour, and the symbol in one group of glass."""
    f = lambda *v: ' '.join('%g' % x for x in v); k = 1024 / 20; points = 13.0617; own = (*TILE_COLOURS[colour][look == 'dark'], 1)
    w, h, x, y = sf.box(outline, points); picture = sf.svg(outline, k * points / 13, round(w * k), round(h * k), x * k, y * k).encode()
    first, a, second, b = recipe.automatic(own); white = (1, 1, 1, 1)
    # Dark icons: the dark tile, and the symbol takes the colour. Black has none to give
    if look == 'dark': back, ink = ((.192,) * 3 + (1,), (.078,) * 3 + (1,), 0, 1), (white, white, 0, 1) if colour == 'black' else (first, second, a, b)
    else: back, ink = (first, second, a, b), (white, white, 0, 1)
    with tempfile.TemporaryDirectory() as tmp:
        Path(tmp, '0').write_bytes(picture); Path(tmp, '0.shape').write_bytes(recipe.shape(picture))
        job = '\n'.join([str(out), f'{size} {recipe.INSET:g} {int(look == "dark")} 0', f'bg {f(*back[0], *back[1], .1 + .8 * back[2], .1 + .8 * back[3])}', 'group 1 0 0 1 .1 3 .2 0 1',
            f'svg {tmp}/0 {f((place[0] + place[2] / 2 - w / 2) * k, (place[1] + place[3] / 2 - h / 2) * k, w * k, h * k)} 0 1 1 1', f(*ink[0], *ink[1], 0, ink[2], 0, ink[3]), 'end', ''])
        subprocess.run([os.environ.get('ICON', str(HERE / 'icon'))], input=job, text=True, check=True)
def tiles(files, out):
    known = {}
    for b in 'CoreGlyphs', 'CoreGlyphsPrivate':
        for n, s in sf.outlines(car.Car(find(files, f'{b}.bundle/Contents/Resources/Assets.car'))).items(): known.setdefault(n, s)
    (out / 'dark').mkdir(exist_ok=True); jobs = []
    for name, symbol, colour, *place in rows(TILES):
        g = sf.blend(known[symbol], 'regular', 2)
        for look, to in ('light', out), ('dark', out / 'dark'):
            jobs += [(g, colour, [float(p) for p in place], look, 40, to / f'{name}@2x.png'), (g, colour, [float(p) for p in place], look, 20, to / f'{name}.png')]
    many(lambda j: tile(*j), jobs)


# ---- the settings window ----
def settings(files, out):
    tiles(files, out)
    def take(bundle, names, looks):
        c = car.Car(find(files, f'{bundle}/Contents/Resources/Assets.car')); all_ = [r for r in c.renditions() if r.facet in names and r.key.get('direction', 0) != 4 and r.key.get('gamut', 0) == 0]
        for name in names:
            for scale, end in (1, ''), (2, '@2x'):
                here = [r for r in all_ if r.facet == name and r.key.get('scale') == scale]
                for look in looks:
                    r = next((r for r in here if look == 'Dark' and r.look.endswith('DarkAqua')), None) or next((r for r in here if not r.look.endswith('DarkAqua')), None)
                    if r: w, h, p = car.picture(r); Image.frombytes('RGBA', (w, h), p).save(out / f'{name}{look}{end}.png')
    take('Appearance.appex', ['AppearanceLight', 'AppearanceDark', 'AppearanceLightNoColor', 'AppearanceDarkNoColor', 'selectionColor_mask', 'accentDot', 'GlassClear', 'GlassTinted'], [''])
    take('DisplaysExt.appex', ['Resolution1', 'Resolution2', 'Resolution3', 'Resolution4', 'Resolution5', 'Hover', 'Selected', 'GenericDisplay', 'DisplayImage'], ['Light', 'Dark'])
    take('Setup Assistant.app', ['appearance_composited_light', 'appearance_composited_dark'], [''])


KINDS = {'fonts': fonts, 'window-buttons': window_buttons, 'symbols': symbols, 'sounds': sounds, 'user-pictures': user_pictures, 'dialogs': dialogs, 'capture': capture, 'icons': icons, 'settings': settings, 'wallpapers': wallpapers, 'more-wallpapers': more_wallpapers}
