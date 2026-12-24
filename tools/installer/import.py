#!/usr/bin/env python3
"""Makes what LiquidNix shows out of Apple's own files, on this computer.

    import.py INSTALLER OUT [KIND …]    INSTALLER: InstallAssistant.pkg of macOS, or the https address of one. OUT: a new folder, outside the repository
    import.py --size INSTALLER          only says which macOS it is and how much would be read
    import.py --known                   the versions it knows: build and address, one per line

Nothing here runs as root and nothing is written outside OUT and ~/.cache/liquidnix. What is taken from the installer is in index/BUILD.json, with a SHA-256 for every file; an installer that isn't in there is refused.
A kind that fails is reported and left out: LiquidNix then shows its own pictures for it. At the end OUT/made.tsv has one line per kind: its name, how many files, and what went wrong.
Ends with 0 if all kinds are there, 3 if some are missing, 1 if there is nothing.
"""
import concurrent.futures as pool, json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))


def pattern(kinds):
    import wanted
    return '(?:' + '|'.join(x for k in kinds for x in wanted.KINDS[k]) + ')'


def stop(text): sys.exit(f'import: {text}')


def which(source):
    """The index that fits this installer: its size is the first sign, the checksums of the files are the proof."""
    if source.startswith('https://'):
        import remote
        size = remote.file(source).size
    elif os.path.isfile(source):
        if not os.access(source, os.R_OK): stop(f'{source} may not be read by this user')
        size = os.path.getsize(source)
    else: stop(f'there is no file {source}')
    known = [json.loads(p.read_text()) for p in sorted((HERE / 'index').glob('*.json'))]
    for k in known:
        if k['package'] == size: return k['build']
    stop(f"this isn't a macOS installer that LiquidNix knows. It knows the builds {', '.join(k['build'] for k in known)}, as InstallAssistant.pkg")


def use(tmp): os.environ['TMPDIR'] = tempfile.tempdir = tmp      # for the workers only: this program's own socket must outlive the folder


def one(kind, files, out):
    """Runs in a process of its own, so that a kind can't take the others with it."""
    import draw
    os.umask(0o022); (out / kind).mkdir(); began = time.time()
    try:
        draw.KINDS[kind](files, out / kind); n = sum(1 for p in (out / kind).rglob('*') if p.is_file())
        return kind, n, '' if n else 'nothing was made', time.time() - began
    except Exception as e:
        shutil.rmtree(out / kind); return kind, 0, f'{type(e).__name__}: {e}'.replace('\n', ' ').replace('\t', ' ')[:300], time.time() - began


def main():
    args = sys.argv[1:]
    if args == ['--known']:
        for p in sorted((HERE / 'index').glob('*.json')): d = json.loads(p.read_text()); print(d['build'], d.get('address', '-'), sep='\t')
        return 0
    if len(args) < 2: stop(__doc__.split('\n\n')[1])
    sizes = args[0] == '--size'; source = args[1] if sizes else args[0]
    build = which(source); index = str(HERE / 'index' / f'{build}.json'); fetch = [sys.executable, '-I', str(HERE / 'fetch.py'), source, index]
    import wanted, draw
    if sizes: print(f'macOS build {build}', flush=True); return subprocess.run([*fetch, '-', pattern(wanted.USUAL)]).returncode
    out = Path(args[1]).absolute(); kinds = args[2:] or wanted.USUAL
    if bad := set(kinds) - set(wanted.KINDS): stop(f"unknown: {', '.join(sorted(bad))}")
    if out.exists(): stop(f'{out} is already there')
    if (str(out) + '/').startswith(str(HERE.parent.parent) + '/') and (HERE.parent.parent / '.git').exists(): stop('OUT must be outside the repository')
    missing = [p for p in ('rsvg-convert', 'pdftocairo', 'ffmpeg', 'ffprobe') if not shutil.which(p)]
    if missing: stop(f"needs {', '.join(missing)}")
    cache = Path(os.environ.get('XDG_CACHE_HOME') or Path.home() / '.cache') / 'liquidnix'; cache.mkdir(parents=True, exist_ok=True)
    for place in {cache, out.parent}:
        if shutil.disk_usage(place).free < 2 << 30: stop(f'less than 2 GB are free at {place}')
    with tempfile.TemporaryDirectory(prefix='apple-', dir=cache) as tmp:
        files = Path(tmp) / 'files'; print(f'Taking files out of macOS {build}', flush=True)
        if subprocess.run([*fetch, str(files), pattern(kinds)]).returncode: print("import: not every file could be taken out", file=sys.stderr)
        if not files.is_dir(): return 1
        made = Path(tmp) / 'made'; made.mkdir(); done = []
        with pool.ProcessPoolExecutor(2, initializer=use, initargs=(tmp,)) as p:
            for f in pool.as_completed([p.submit(one, k, files, made) for k in sorted(kinds, key=lambda k: k not in ('icons', 'more-wallpapers'))]):   # the two long ones first, side by side
                try: done.append(f.result())
                except Exception as e: print(f'import: a kind was cut off: {e}', file=sys.stderr); continue
                kind, n, wrong, took = done[-1]; print(f'  {kind}: ' + (f'FAILED, {wrong}' if wrong else f'{n} files in {took:.0f} s'), flush=True)
        there = {d[0]: d for d in done}
        (made / 'made.tsv').write_text(''.join(f"{k}\t{there[k][1] if k in there else 0}\t{there[k][2] if k in there else 'cut off'}\n" for k in kinds)); (made / 'BUILD').write_text(build + '\n')
        good = [k for k in kinds if k in there and not there[k][2]]
        if not good: return 1
        half = out.with_name(out.name + '.half'); shutil.rmtree(half, ignore_errors=True); shutil.copytree(made, half, symlinks=True); half.rename(out)
    print(f'{len(good)} of {len(kinds)} kinds are in {out}'); return 0 if len(good) == len(kinds) else 3


if __name__ == '__main__': sys.exit(main())
