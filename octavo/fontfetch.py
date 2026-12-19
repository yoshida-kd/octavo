"""The fonts the layouts name first (`backends/typst.py::FONTS`: Inter, BIZ UDGothic, BIZ UDMincho),
fetched into the user's cache by the Rust octavo when the system lacks them, so a PDF is set the
same everywhere without installing anything.

The Rust octavo keeps the pinned list and does the fetching (`octavo font-cache [--get]`, one JSON
line); its Typst reads the folder by itself. This module only asks it before a build, and shows the
folder to a `typst` command run from here (`TYPST_FONT_PATHS`).
"""
import json
import os
import subprocess
import sys
from pathlib import Path

from .i18n import t

# the Rust octavo's fontget::SET: a new set gets a new folder
SET = '1'
OFF = ('off', '0', 'no', 'false')


def fonts_dir() -> Path:
    """`<cache>/octavo/fonts/<SET>`, where the Rust octavo puts them (as `paths.csl_cache_dir`)."""
    base = os.environ.get('XDG_CACHE_HOME') or (Path.home() / '.cache')
    return Path(base) / 'octavo' / 'fonts' / SET


def export() -> None:
    """Add the folder to TYPST_FONT_PATHS, for a `typst` command started from this process."""
    d = fonts_dir()
    if not d.is_dir():
        return
    have = os.environ.get('TYPST_FONT_PATHS', '')
    if str(d) in have.split(os.pathsep):
        return
    os.environ['TYPST_FONT_PATHS'] = os.pathsep.join(p for p in (have, str(d)) if p)


def _ask(exe: str, *args: str, timeout: int) -> dict | None:
    try:
        r = subprocess.run([exe, 'font-cache', *args], capture_output=True, text=True,
                           encoding='utf-8', timeout=timeout, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError):
        return None
    try:
        got = json.loads(r.stdout.strip().splitlines()[-1]) if r.returncode == 0 else None
    except (ValueError, IndexError):
        return None
    return got if isinstance(got, dict) else None


def ensure(offline: bool = False, quiet: bool = False) -> None:
    """Before typesetting: fetch the layouts' fonts the system lacks (once; later builds find them).

    Nothing without a Rust octavo that knows `font-cache` (setup installs the fonts then), offline,
    or with OCTAVO_FONTS_FETCH=off. A failure is a warning: Typst falls back to another font.
    """
    if offline or os.environ.get('OCTAVO_FONTS_FETCH', '').strip().lower() in OFF:
        return
    from . import prepare
    exe = prepare.binary()
    if exe is None:
        return
    state = _ask(exe, timeout=30)
    if not state or not state.get('missing'):
        return
    names = ', '.join(state['missing'])
    if not quiet:
        print(t('fetching the fonts the layouts use ({names}); only this once', names=names),
              file=sys.stderr, flush=True)
    got = _ask(exe, '--get', timeout=600)
    if got and not got.get('error') and not got.get('missing'):
        export()
        return
    why = (got or {}).get('error') or t('no answer')
    print(t('the fonts {names} could not be fetched ({why}); a fallback font is used, so the '
            'pages may break differently', names=names, why=why), file=sys.stderr, flush=True)
