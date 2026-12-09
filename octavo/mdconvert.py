# -*- coding: utf-8 -*-
"""Markdown -> Typst with the Rust octavo (`octavo md2typst`), pandoc only for the citations.

The Rust converter writes the text pandoc's Typst writer would, and leaves a mark where each
citation and the reference list (`::: {#refs}`) go. The citations alone, each in its own paragraph
in the document's order, are then run through pandoc with the build's own arguments (citeproc or
japanese.lua, the CSL, citecache.lua), and the formatted text is put in at the marks. The result
of that pandoc run is kept beside the output, so a rebuild whose citations, .bib, CSL, filters and
front matter are unchanged runs no pandoc at all.

`run()` returns None whenever this path cannot give pandoc's text — no Rust octavo, an argument it
does not know, a document the converter refuses, a note-style CSL (citeproc moves citations into
footnotes there, which depends on where they stand) — and the caller runs pandoc on the whole
document as before. `OCTAVO_RUST=off` turns it off with the rest of the Rust octavo.
"""
from __future__ import annotations

import functools
import hashlib
import json
import re
import subprocess
from pathlib import Path

from . import md as mdlib
from . import pandocrun
from . import paths
from .i18n import t

PROBE = 'octavo md2typst 1'
CITE_PROBE = 'octavo cite-format 1'
# Kept-result key marker in place of pandoc's version when pandoc is absent (matches rust/src/build/mdconvert.rs).
RUST_CITESTEP_KEY = 'rust-citestep-1'
CITE_FILTERS = ('citecache.lua', 'japanese.lua', 'citeproc.lua')
_EXTS = {'raw_attribute', 'east_asian_line_breaks'}
_MARK = re.compile('([^]*)')
_SEP_MD = '\n\n```{=typst}\n// octavo-cite\n```\n\n'
_SEP_OUT = re.compile(r'^// octavo-cite[ \t]*\n?', re.M)
_LEAD = 'X '                          # keeps each citation off the start of a line
FORMAT = 1                            # of the kept result


@functools.lru_cache(maxsize=None)
def binary() -> str | None:
    """The first Rust octavo that has `md2typst --marks`."""
    for exe in paths.rust_octavos():
        try:
            r = subprocess.run([str(exe), 'md2typst', '--probe'], capture_output=True, text=True,
                               encoding='utf-8', timeout=10, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() == PROBE:
            return str(exe)
    return None


@functools.lru_cache(maxsize=None)
def cite_binary() -> str | None:
    """The first Rust octavo that has `cite-format`."""
    for exe in paths.rust_octavos():
        try:
            r = subprocess.run([str(exe), 'cite-format', '--probe'], capture_output=True, text=True,
                               encoding='utf-8', timeout=10, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() == CITE_PROBE:
            return str(exe)
    return None


def _cite_format(doc: str, args: list, cwd: Path) -> str | None:
    """Format citations with the Rust octavo (`octavo cite-format`), or None if absent / refused."""
    exe = cite_binary()
    if exe is None:
        return None
    try:
        r = subprocess.run([exe, 'cite-format', str(cwd), '--'] + [str(a) for a in args],
                           input=doc, capture_output=True, text=True, encoding='utf-8')
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout if r.returncode == 0 else None


def _cite_version_key() -> str:
    try:
        return pandocrun.version_str()
    except pandocrun.PandocError:
        if cite_binary() is not None:
            return RUST_CITESTEP_KEY
        raise


def _parse(args: list):
    """(Rust options, writer, citation args?) or None if an argument is one this path lacks."""
    opts, writer, cites = [], None, False
    i = 0
    while i < len(args):
        a = str(args[i])
        nxt = str(args[i + 1]) if i + 1 < len(args) else None
        if a == '-f' and nxt:
            base, *exts = nxt.split('+')
            if base != 'markdown' or not set(exts) <= _EXTS or 'raw_attribute' not in exts:
                return None
            if 'east_asian_line_breaks' in exts:
                opts.append('--east-asian')
            i += 2
        elif a in ('-t', '--to') and nxt:
            if nxt not in ('typst', 'typst-citations'):
                return None
            writer = nxt
            i += 2
        elif a in ('--wrap=preserve', '--top-level-division=section'):
            i += 1
        elif a.startswith('--shift-heading-level-by='):
            opts.append(a)
            i += 1
        elif a == '--resource-path' and nxt is not None:
            i += 2
        elif a in ('--bibliography', '--csl', '-M') and nxt is not None:
            cites = cites or a != '-M'
            i += 2
        elif a == '--lua-filter' and nxt is not None:
            if Path(nxt).name not in CITE_FILTERS:
                return None
            cites = True
            i += 2
        elif a == '--citeproc':
            cites = True
            i += 1
        else:
            return None
    if writer is None:
        return None
    return opts, writer, cites


def _value(args: list, name: str) -> list:
    return [str(args[i + 1]) for i, a in enumerate(args[:-1]) if a == name]


def _note_style(args: list, cwd: Path) -> bool:
    for c in _value(args, '--csl'):
        try:
            head = (Path(cwd) / c).read_text(encoding='utf-8', errors='replace')[:4000]
        except OSError:
            return True              # cannot tell: leave it to pandoc
        if re.search(r'<style\b[^>]*\bclass="note"', head):
            return True
    return False


def _convert(exe: str, md: str, opts: list, marks: bool):
    r = subprocess.run([exe, 'md2typst'] + (['--marks'] if marks else []) + opts, input=md,
                       capture_output=True, text=True, encoding='utf-8')
    if r.returncode != 0:
        return None
    return json.loads(r.stdout) if marks else r.stdout


def _digest(parts: list) -> str:
    h = hashlib.sha1()
    for p in parts:
        h.update(p if isinstance(p, bytes) else str(p).encode('utf-8'))
        h.update(b'\0')
    return h.hexdigest()


def _formatted(md: str, marked: dict, args: list, cwd: Path, store: Path | None):
    """[citation text …, the rest] from pandoc, kept in `store` for the same input."""
    m = mdlib.FRONT_MATTER.match(md)
    doc = (md[:m.end()] if m else '') + '\n'
    for block in marked.get('meta', []):
        doc += block + '\n\n'
    for c in marked['cites']:
        doc += _LEAD + c + _SEP_MD
    if marked['refs']:
        doc += '::: {#refs}\n:::\n'
    files = []
    for name in ('--bibliography', '--csl', '--lua-filter'):
        for p in _value(args, name):
            try:
                files.append((Path(cwd) / p).read_bytes())
            except OSError:
                files.append(b'')
    key = _digest([FORMAT, _cite_version_key(), doc, json.dumps([str(a) for a in args])]
                  + files)
    if store is not None:
        try:
            kept = json.loads(Path(store).read_text(encoding='utf-8'))
            if kept.get('key') == key:
                return kept['pieces']
        except (OSError, ValueError, KeyError):
            pass
    out = _cite_format(doc, args, cwd)
    if out is None:
        pandocrun.require(3, 1, why=t('needed to write {what}', what='Typst'))
        out = pandocrun.run(doc, args, cwd=cwd)
    pieces = _SEP_OUT.split(out)
    if len(pieces) != len(marked['cites']) + 1:
        return None
    cites = []
    for p in pieces[:-1]:
        p = p.strip('\n')
        if not p.startswith(_LEAD) or '\n\n' in p:
            return None
        cites.append(p[len(_LEAD):])
    got = cites + [pieces[-1].strip('\n')]
    if store is not None:
        try:
            Path(store).write_text(json.dumps({'key': key, 'pieces': got}, ensure_ascii=False),
                                   encoding='utf-8')
        except OSError:
            pass
    return got


def run(md: str, args: list, cwd: Path, store: Path | None = None) -> str | None:
    """pandoc's Typst text for `md` with `args`, or None (then run pandoc as before)."""
    parsed = _parse(args)
    if parsed is None:
        return None
    opts, writer, cites = parsed
    exe = binary()
    if exe is None:
        return None
    marked = _convert(exe, md, opts, marks=True)
    if marked is None:
        return None
    if not cites:
        # no citation processing: pandoc writes a citation as written (the Rust plain path), or,
        # with the citations extension on, as #cite, which the converter does not write
        if not marked['cites'] and not marked['refs']:
            return _put(marked['typst'], [''])
        if writer != 'typst-citations':
            return None
        return _convert(exe, md, opts, marks=False)
    if writer != 'typst-citations' or _note_style(args, cwd):
        return None
    nocite = bool(re.search(r'^nocite\s*:', md, re.M)) or any(
        v.startswith('nocite=') for v in _value(args, '-M'))
    if not marked['cites'] and not marked['refs'] and not nocite:
        return _put(marked['typst'], [''])
    pieces = _formatted(md, marked, args, cwd, store)
    if pieces is None:
        return None
    return _put(marked['typst'], pieces)


def _put(text: str, pieces: list) -> str:
    """The marks replaced: citation n by pieces[n], the reference list (`refs`, or `end`, where
    citeproc adds one at the end of the text) by the last piece."""
    rest = pieces[-1]
    if not rest:
        # nothing added at the end: the text as the converter wrote it without the mark
        text = re.sub('\n*\ue000end\ue001\n*\\Z', '\n', text)

    def put(m):
        k = m.group(1)
        return rest if k in ('refs', 'end') else pieces[int(k)]
    return _MARK.sub(put, text)
