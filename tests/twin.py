"""What the Rust octavo must do, kept as records (tests/golden/) of what the Python version did.

The comparison tests run the Rust octavo and hold what is seen from outside (output, exit codes, files)
against a record. While the Python version is there:

    OCTAVO_TWIN=live python3 tests/test_octavo.py …     runs the Python version beside it, as the records
                                                       were made, compares the two directly, and holds the
                                                       records against them, so that an old record shows
    OCTAVO_TWIN=record python3 tests/test_octavo.py …   does the same and writes the records anew

A record is text, one file per test, so that a change of behaviour shows as a change of the record. Long
texts are files of their own in tests/golden/long/, named by what is in them, so that each is kept once.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import os
import re
import struct
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
GOLDEN = HERE / 'golden'
ROOT = HERE.parent
MODE = os.environ.get('OCTAVO_TWIN', '')
# the records are Linux's (`sudo apt install …`, the words of a refused connection): elsewhere the Python version itself
HOLDS = sys.platform.startswith('linux')
if not HOLDS and not MODE:
    MODE = 'live'
LIVE = MODE in ('live', 'record')

# the words of a PDF, and what stands for them where there is no pdftotext (as on the public CI)
PDF = 'PDF: '
NO_WORDS = 'a PDF'

_loaded: dict = {}
_written: dict = {}


def _masks(places) -> list:
    """(what differs from run to run, what stands for it), the longest first."""
    sys.path.insert(0, str(ROOT))
    import octavo
    pairs = [(str(p), name) for p, name in places]
    pairs += [(str(ROOT), '<repo>'), (sys.executable, '<python>'), (octavo.__version__, '<version>'),
              (datetime.date.today().isoformat(), '<today>')]
    # the folder of temporary folders goes last, and once: `/tmp/tmpabc` holds its name twice
    pairs.sort(key=lambda x: -len(x[0]))
    tmp = str(Path(tempfile.gettempdir()).resolve())
    return pairs + [(tmp + sep + 'tmp', '<tmp>' + sep + 'tmp') for sep in {'/', os.sep}]


def plain(x, masks) -> object:
    """x as JSON holds it, with what changes from run to run masked."""
    if isinstance(x, str):
        for a, b in masks:
            x = x.replace(a, b)
        x = re.sub(r'<tmp>[/\\]tmp\w{8}', '<a folder>', x)
        # a clone that has fetched the usual style has it in a file; without a network it is pandoc's own
        return re.sub(r"chicago-author-date\.csl(?= |\"|\n|$)|pandoc's default \(chicago-author-date\)|"
                      r'pandoc 既定 \(chicago-author-date\)', '<the usual style>', x)
    if isinstance(x, bytes):
        if x.startswith(b'\x89PNG\r\n\x1a\n') and len(x) > 24:       # drawn alike, not to the last bit, everywhere
            return 'PNG %d x %d' % struct.unpack('>II', x[16:24])
        try:
            return plain(x.decode('utf-8'), masks)
        except UnicodeDecodeError:
            return 'sha256 ' + hashlib.sha256(x).hexdigest()
    if isinstance(x, dict):
        return {str(plain(k if isinstance(k, str) else repr(k), masks)): plain(v, masks) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [plain(v, masks) for v in x]
    if isinstance(x, Path):
        return plain(str(x), masks)
    return x if x is None or isinstance(x, (bool, int, float)) else repr(x)


LONG = 1500


def _apart(x) -> object:
    """x with its long texts put in files of their own."""
    if isinstance(x, str) and len(x) > LONG:
        name = hashlib.sha256(x.encode('utf-8')).hexdigest()[:20] + '.txt'
        (GOLDEN / 'long').mkdir(parents=True, exist_ok=True)
        (GOLDEN / 'long' / name).write_bytes(x.encode('utf-8'))
        return {'long': name}
    if isinstance(x, dict):
        return {k: _apart(v) for k, v in x.items()}
    return [_apart(v) for v in x] if isinstance(x, list) else x


def _whole(x) -> object:
    if isinstance(x, dict):
        if list(x) == ['long']:
            return (GOLDEN / 'long' / x['long']).read_bytes().decode('utf-8')
        return {k: _whole(v) for k, v in x.items()}
    return [_whole(v) for v in x] if isinstance(x, list) else x


def words(text: str) -> str:
    return text if text == NO_WORDS else PDF + text


def _met(got, want) -> object:
    """want, without the words of a PDF where this machine could not read them."""
    if got == NO_WORDS and isinstance(want, str) and want.startswith(PDF):
        return got
    if isinstance(want, dict) and isinstance(got, dict):
        return {k: _met(got.get(k), v) for k, v in want.items()}
    if isinstance(want, list) and isinstance(got, list):
        return [_met(g, w) for g, w in zip(got, want)] + want[len(got):]
    return want


def _file(case) -> Path:
    return GOLDEN / type(case).__name__ / f'{case._testMethodName.removeprefix("test_")}.json'


def check(case, got, live, places=()) -> object:
    """`got`: what the Rust octavo did. `live()`: what the Python version does, called only with OCTAVO_TWIN.
    `places`: (folder, name) pairs to be masked. Returns what was expected, as it was seen or recorded."""
    n = case.__dict__.setdefault('_twin_count', 0)
    case._twin_count += 1
    masks, path = _masks(places), _file(case)
    if LIVE:
        want = live()
        case.assertEqual(got, want)
        if MODE == 'record':
            rows = _written.setdefault(path, [])
            rows.append(_apart(plain(want, masks)))
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(rows, ensure_ascii=False, indent=1, sort_keys=True) + '\n', encoding='utf-8')
        if MODE == 'record' or not HOLDS:
            return want
    if path not in _loaded:
        if not path.is_file():
            case.fail(f'no record {path.relative_to(ROOT)}: OCTAVO_TWIN=record makes it')
        _loaded[path] = json.loads(path.read_text(encoding='utf-8'))
    rows = _loaded[path]
    case.assertLess(n, len(rows), f'{path.name} has no record {n}')
    want = _whole(rows[n])
    case.maxDiff = None
    # through JSON: the order of keys and the kind of a list do not matter
    seen = json.loads(json.dumps(plain(got, masks), sort_keys=True))
    case.assertEqual(seen, _met(seen, want))
    return got
