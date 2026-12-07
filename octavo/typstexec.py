# -*- coding: utf-8 -*-
"""Typst for the build: the Rust octavo (Typst built in) when there is one, else the `typst` command.

Every `typst compile` and every reading of page marks goes through here, so a system with the Rust
octavo (inside the wheel or the VS Code extension) needs no Typst command. The Rust octavo gives the
same PDF and the same messages as `typst compile`. In the preview the resident one
(`build.COMPILER.rust`) is asked; elsewhere one is started on first use and kept until the end of
the process (one layout serves the compile, the marks and the page cuts).
"""
from __future__ import annotations

import atexit
import os
import shutil
import subprocess
import threading
from pathlib import Path

_lock = threading.Lock()
_own = None                 # the RustTypst started here (not the preview's)
_tried = None               # the OCTAVO_RUST it was looked for under (None: not yet)


def resident():
    """The Rust octavo's typst-server to ask, or None."""
    from . import build
    rust = getattr(build.COMPILER, 'rust', None)
    if rust is not None:
        return rust
    global _own, _tried
    with _lock:
        wanted = os.environ.get('OCTAVO_RUST', '')
        if _tried != wanted:
            if _own is not None:
                _own.stop()
            _tried = wanted
            from .preview_server import RustTypst
            _own = RustTypst.find()
            if _own is not None:
                atexit.register(_own.stop)
        if _own is not None and not _own.alive():
            _own = None
        return _own


def reset() -> None:
    """Forget the started one (tests; a changed OCTAVO_RUST)."""
    global _own, _tried
    with _lock:
        if _own is not None:
            _own.stop()
        _own, _tried = None, None


def available() -> bool:
    """Can Typst be run here at all (the Rust octavo or the command)?"""
    return resident() is not None or shutil.which('typst') is not None


def _request(cmd: list, cwd: Path) -> dict | None:
    """`typst compile [--root R] [--input k=v] [--pages S] [--format png --ppi N] in [out]` as a
    typst-server request; None for anything else (another subcommand, an option it does not know)."""
    if len(cmd) < 3 or Path(cmd[0]).stem != 'typst' or cmd[1] != 'compile':
        return None
    cwd = Path(cwd).resolve()
    root, inputs, files, pages, fmt, ppi = cwd, {}, [], None, None, None
    args = list(cmd[2:])
    i = 0
    while i < len(args):
        a = args[i]
        val = args[i + 1] if i + 1 < len(args) else None
        if a in ('--root', '--input', '--pages', '--format', '--ppi') and val is None:
            return None
        if a == '--root':
            root = (cwd / val).resolve()
        elif a == '--input':
            k, _, v = val.partition('=')
            inputs[k] = v
        elif a == '--pages':
            pages = val
        elif a == '--format':
            fmt = val
        elif a == '--ppi':
            ppi = float(val)
        elif a.startswith('-'):
            return None
        else:
            files.append(a)
            i += 1
            continue
        i += 2
    if not files or len(files) > 2:
        return None
    main = (cwd / files[0]).resolve()
    out = (cwd / files[1]).resolve() if len(files) == 2 else main.with_suffix(
        '.png' if fmt == 'png' else '.pdf')
    if fmt not in (None, 'pdf', 'png') or (fmt == 'png') != (out.suffix.lower() == '.png'):
        return None
    req = {'root': str(root), 'main': str(main), 'pdf': str(out), 'inputs': inputs,
           'cwd': str(cwd)}
    if ppi is not None:
        req['ppi'] = ppi
    if pages is not None:
        ranges = []
        for part in pages.split(','):
            a, _, b = part.partition('-')
            try:
                ranges.append((int(a), int(b or a)))
            except ValueError:
                return None
        req['pdf'] = None
        req['exports'] = [{'pdf': str(out), 'ranges': ranges}]
    return req


def run(cmd: list, cwd) -> tuple:
    """Run a `typst compile …` command: (exit code, output) as the command would give them."""
    req = _request(cmd, Path(cwd))
    rust = resident() if req is not None else None
    if rust is not None:
        try:
            got = rust.ask(req)
        except OSError:
            got = None
        if got is not None:
            return (0 if got.get('ok') else 1), got.get('output', '')
    exe = shutil.which(cmd[0]) or shutil.which('typst')
    if exe is None:
        from .i18n import t
        return 127, t('Typst is needed here (octavo setup installs it)')
    r = subprocess.run([exe, *cmd[1:]], cwd=str(cwd), capture_output=True, text=True,
                       encoding='utf-8', errors='replace')
    return r.returncode, r.stdout + r.stderr


def run_many(cmds: list, cwd) -> list:
    """Several `typst compile` runs (page cuts of one document): with the Rust octavo the document is
    laid out once and every cut taken from it. [(code, output)] in order."""
    rust = resident()
    reqs = [_request(c, Path(cwd)) for c in cmds]
    if rust is not None and reqs and all(r is not None for r in reqs):
        out = []
        for r in reqs:
            try:
                got = rust.ask(r)
            except OSError:
                got = None
            if got is None:
                break
            out.append(((0 if got.get('ok') else 1), got.get('output', '')))
        else:
            return out
    return [run(c, cwd) for c in cmds]


def marks(typ: Path, root: str, labels: list, exports=(), pdf: bool = False) -> dict | None:
    """Lay typ out and read its marks: the answer of typst-server ({ok, output, marks: {label:
    [{value, page}]}}), or None without the Rust octavo (the caller runs `typst eval`).
    exports: (from, to, pdf) cuts taken from the same layout; pdf: write the .pdf beside it too."""
    rust = resident()
    if rust is None:
        return None
    typ = Path(typ)
    req = _request(['typst', 'compile', '--root', str(root), typ.name], typ.parent)
    if not pdf:
        req['pdf'] = None
    req['marks'] = list(labels)
    req['exports'] = [{'from': a, 'to': b, 'pdf': str(Path(p).resolve())} for a, b, p in exports]
    try:
        return rust.ask(req)
    except OSError:
        return None
