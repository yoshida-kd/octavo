# -*- coding: utf-8 -*-
"""直した区切りだけを pandoc に通す（プレビューの常駐で、保存してから映るまでを短くする）。

原稿（pandoc に渡す直前の Markdown）を一番上の段の見出しで区切る。1回目は全体を、区切りの
あいだに目印（raw の Typst のコメント）を入れて pandoc に通し、区切りごとの出力を覚える。
次からは、中身の変わった区切りだけを単独で通し、ほかは覚えた出力を使う。

全体で通したときと同じ出力になるように:
  - 見出しの自動の名前（同じ題が2つあると -1 が付く）と、見出しの題で張るリンクのために、ほかの
    区切りの見出しも一緒に渡す（その出力は捨てる）
  - 引用は、前に全体で通したときの結果（citecache.lua が書いたもの）から citefill.lua が埋める。
    区切りの中の引用の並びが変わったら、全体を通し直す（書誌・「同上」・見分けの a/b が変わりうる）
  - 区切りをまたぐ脚注・リンクの定義、setext の見出し、番号付きの例 `(@)`、引用以外の
    フィルターがあれば区切らない（いつも全体）
変わった区切りが多いとき、前の結果が無いときも全体を通す。
"""
from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

from . import pandocrun

MARK = '// octavo-chunk'
_MARK_MD = '\n\n```{=typst}\n' + MARK + '\n```\n\n'
_MARK_OUT = re.compile(r'^' + re.escape(MARK) + r'[ \t]*\n?', re.M)
MAX_CHANGED = 2
CITE_FILTERS = ('citecache.lua', 'japanese.lua', 'citeproc.lua')
_FENCE = re.compile(r'^(`{3,}|~{3,})')
_DIV = re.compile(r'^:{3,}')
_ATX = re.compile(r'^(#{1,6})(?:\s|$)')
_FN_REF = re.compile(r'\[\^([^\]\s]+)\](?!:)')
_FN_DEF = re.compile(r'^\[\^([^\]\s]+)\]:', re.M)
_LINK_DEF = re.compile(r'^ {0,3}\[[^\]^][^\]]*\]:', re.M)
_SETEXT = re.compile(r'^(=+|-+)[ \t]*$')
_CITE = re.compile(r'\[[^\[\]]*@[^\[\]]*\]|(?<![\w\[])-?@[\w][\w:.#$%&\-+?<>~/]*')


def _lines_outside_code(md: str):
    """(行番号, 行, コードの中か, fenced div の深さ) を順に。"""
    fence = None
    depth = 0
    for i, line in enumerate(md.split('\n')):
        m = _FENCE.match(line)
        if fence:
            yield i, line, True, depth
            if m and line.startswith(fence) and not line[len(fence):].strip():
                fence = None
            continue
        if m:
            fence = m.group(1)
            yield i, line, True, depth
            continue
        if _DIV.match(line):
            rest = line.lstrip(':').strip()
            depth = depth + 1 if rest else max(0, depth - 1)
        yield i, line, False, depth


def split(md: str):
    """(頭, [区切り]) か、区切れないなら None。頭は front matter など最初の見出しより前。"""
    lines = md.split('\n')
    level = None
    heads = []
    prev = ''
    fm_end = -1                      # front matter（--- から --- か ... まで）は見ない
    if lines and lines[0].strip() == '---':
        for j in range(1, len(lines)):
            if lines[j].strip() in ('---', '...'):
                fm_end = j
                break
    for i, line, code, depth in _lines_outside_code(md):
        if i <= fm_end:
            continue
        if code:
            prev = ''
            continue
        # setext の見出し（題の下に === / ---）があれば区切らない
        if _SETEXT.match(line) and prev.strip() \
                and not prev.lstrip().startswith(('-', '*', '+', '|', '>', '#', ':')):
            return None
        m = _ATX.match(line)
        if m and depth == 0:
            n = len(m.group(1))
            if level is None or n < level:
                level, heads = n, [i]
            elif n == level:
                heads.append(i)
        prev = line
    if level is None or len(heads) < 2 or '(@' in md:
        return None
    # front matter の中の「# 」を見出しと取り違えない（最初の見出しより前は頭）
    starts = heads
    head = '\n'.join(lines[:starts[0]])
    chunks = ['\n'.join(lines[a:b]) for a, b in zip(starts, starts[1:] + [len(lines)])]
    if _LINK_DEF.search(md):
        return None
    defs = {}
    for k, c in enumerate(chunks):
        for d in _FN_DEF.findall(c):
            defs[d] = k
    for k, c in enumerate(chunks):
        for r in _FN_REF.findall(c):
            if defs.get(r, k) != k:
                return None
    return head, chunks


def headings(text: str) -> list:
    """コードの外の ATX の見出しの行（深さを問わない）。"""
    return [line for _, line, code, _ in _lines_outside_code(text) if not code and _ATX.match(line)]


def cite_strings(text: str) -> list:
    return [m.group(0) for m in _CITE.finditer(text)]


def _digest(text: str) -> str:
    return hashlib.sha1(text.encode('utf-8')).hexdigest()


def _args_without_cites(args: list, fill: Path | None) -> list:
    out, skip = [], False
    for i, a in enumerate(args):
        if skip:
            skip = False
            continue
        if a == '--lua-filter' and i + 1 < len(args) and Path(args[i + 1]).name in CITE_FILTERS:
            skip = True
            continue
        out.append(a)
    if fill is not None:
        out = ['--lua-filter', str(fill)] + out
    return out


def usable(args: list) -> bool:
    """区切って通せる引数か（引用以外のフィルターや、使い回しのない citeproc がない）。"""
    to = [args[i + 1] for i, a in enumerate(args[:-1]) if a in ('-t', '--to')]
    if not to or not to[-1].startswith('typst'):
        return False                 # 目印は Typst のコメント
    for i, a in enumerate(args):
        if a in ('--citeproc', '-C', '--filter', '-F') or a.startswith('--filter='):
            return False
        if a == '--lua-filter' and Path(args[i + 1]).name not in CITE_FILTERS:
            return False
        if a.startswith('--lua-filter='):
            return False
    return True


def _cite_cache(args: list) -> str | None:
    for a in args:
        if a.startswith('octavo-cite-cache='):
            return a.split('=', 1)[1]
    return None


def run(md: str, args: list, cwd: Path, store: Path, fill: Path) -> str:
    """pandocrun.run と同じ出力を、変わった区切りだけ通して作る。"""
    parts = split(md) if usable(args) else None
    if parts is None:
        return pandocrun.run(md, args, cwd=cwd)
    head, chunks = parts
    key = _digest(json.dumps([args, head, len(chunks)], ensure_ascii=False))
    try:
        old = json.loads(Path(store).read_text(encoding='utf-8'))
    except (OSError, ValueError):
        old = None
    if old and old.get('key') == key and len(old.get('chunks', [])) == len(chunks):
        changed = [k for k, c in enumerate(chunks) if old['chunks'][k]['md'] != _digest(c)]
        if len(changed) <= MAX_CHANGED:
            got = _incremental(head, chunks, changed, old, args, cwd, fill)
            if got is not None:
                _save(store, key, chunks, old['outer'], got)
                return _join(old['outer'], got)
    return _whole(md, head, chunks, args, cwd, store, key)


def _join(outer: list, outs: list) -> str:
    return outer[0] + ''.join(outs) + outer[1]


def _save(store: Path, key: str, chunks: list, outer: list, outs: list) -> None:
    data = {'key': key, 'outer': outer,
            'chunks': [{'md': _digest(c), 'out': o, 'cites': cite_strings(c)}
                       for c, o in zip(chunks, outs)]}
    tmp = Path(store).with_name(Path(store).name + '.tmp')
    try:
        tmp.write_text(json.dumps(data, ensure_ascii=False), encoding='utf-8')
        tmp.replace(store)
    except OSError:
        pass


def _whole(md, head, chunks, args, cwd, store, key) -> str:
    marked = head + _MARK_MD + _MARK_MD.join(chunks) + _MARK_MD
    out = pandocrun.run(marked, args, cwd=cwd)
    pieces = _MARK_OUT.split(out)
    if len(pieces) != len(chunks) + 2:
        # 目印が思った数だけ出なかった（起きないはず）: 区切らずに通す
        Path(store).unlink(missing_ok=True)
        return pandocrun.run(md, args, cwd=cwd)
    outer = [pieces[0], pieces[-1]]
    outs = pieces[1:-1]
    _save(store, key, chunks, outer, outs)
    return _join(outer, outs)


def _incremental(head, chunks, changed, old, args, cwd, fill):
    outs = [c['out'] for c in old['chunks']]
    for k in changed:
        c = chunks[k]
        cites = cite_strings(c)
        if cites != old['chunks'][k].get('cites'):
            return None                 # 引用の並びが変わった: 全体で引用を組み直す
        if cites and not _cite_cache(args):
            return None
        before = [h for x in chunks[:k] for h in headings(x)]
        after = [h for x in chunks[k + 1:] for h in headings(x)]
        text = (head + '\n\n' + '\n\n'.join(before) + _MARK_MD + c + _MARK_MD
                + '\n\n'.join(after) + '\n')
        try:
            out = pandocrun.run(text, _args_without_cites(args, fill if cites else None),
                                cwd=cwd, quiet=True)
        except pandocrun.PandocError:
            return None
        pieces = _MARK_OUT.split(out)
        if len(pieces) != 3:
            return None
        outs[k] = pieces[1]
    return outs
