# -*- coding: utf-8 -*-
"""Speaker notes beside a deck's PDF, for presenter programs: `build/slides/<name>.pdfpc`.

The format is pdfpc's own (its JSON schema, format 2): `{"pdfpcFormat": 2, "disableMarkdown":
false, "pages": [{"idx", "label", "overlay", "note"}]}`. `idx` counts the PDF's pages from 0; Octavo's
decks have no page labels and no step-by-step slides, so `label` is the page number and `overlay` 0.
Only pages with a note are listed. The schema allows no other key.

The note's text is the manuscript's `::: notes`, still Markdown, with what only Octavo understands
turned into plain words (`readable`). A presenter program may save its own edits in the same file, so
a file changed since Octavo wrote it is never replaced: the digest of what was written is kept in
`.<name>.octavo-pdfpc`.
"""
from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

from . import crossref as xref
from . import md as mdlib
from . import values as valmod
from .i18n import t, tag

# 囲みの印（filter_divs に渡し、`::: notes` の中身だけを抜き出すのに使う）
OPEN, CLOSE = '\ue0f0', '\ue0f1'
KEY = r'\w[\w:.#$%&+?<>~/-]*'
RAW_BLOCK = re.compile(r'^[ \t]*```+[ \t]*\{=[^}\n]*\}[ \t]*\n(?:.*\n)*?[ \t]*```+[ \t]*$', re.M)
RAW_INLINE = re.compile(r'`[^`\n]*`\{=[^}\n]*\}')
CITE_GROUP = re.compile(r'\[([^\[\]\n]*@[^\[\]\n]*)\]')
CITE_ONE = re.compile(rf'^(.*?)(-?)@({KEY})(.*)$')
CITE_BARE = re.compile(rf'(^|[^\w.@\\-])@({KEY})(?: \[([^\[\]@\n]+)\])?', re.M)
POSCITE = re.compile(r'\\poscite\{([^}\n]*)\}')
IMAGE = re.compile(r'!\[([^\]\n]*)\]\([^)\n]*\)(?:\{[^}\n]*\})?')
SPAN = re.compile(r'\[([^\[\]\n]*)\]\{[^}\n]*\}')
HEADING_ATTR = re.compile(r'^([ \t]*#{1,6} .*?)[ \t]*\{[^}\n]*\}[ \t]*$', re.M)
EQ_LABEL = re.compile(r'\$\$[ \t]*\{#[^}\n]*\}')
FOOTNOTE_DEF = re.compile(r'^\[\^[^\]]+\]:')
FOOTNOTE_REF = re.compile(r'\[\^[^\]\n]+\]')
DROP_LINE = re.compile(r'^(?::{3,}.*|\\(?:newslide|newpage|clearpage)\b.*)$')


# ---------------------------------------------------------------- メモの文

def raw_notes(body: str, keep: set) -> list:
    """`::: notes` の中身を、スライドに置く目印（filter_divs の notes_mark）と同じ順に。"""
    if ':::' not in body:
        return []
    out, cur, depth = [], [], 0
    for line in mdlib.filter_divs(body, keep, keep_notes=True, notes_wrap=(OPEN, CLOSE)).split('\n'):
        bare = line.strip()
        if bare == OPEN:
            depth += 1
            if depth == 1:
                cur = []
        elif bare == CLOSE and depth:
            depth -= 1
            if depth == 0:
                out.append('\n'.join(cur))
        elif depth:
            cur.append(line)
    return out


def cite_names(entries: dict, keys, lang: str) -> dict:
    """{キー: [著者, 所有格の著者, 年]}。CSL の細部までは真似ない（メモに出す読みやすい形）。"""
    from . import bib as bibmod
    return {k: [bibmod.narrative_authors(entries[k], lang), bibmod.possessive(entries[k], lang),
                bibmod.year(entries[k])] for k in sorted(keys) if k in entries}


def _key(key: str) -> tuple:
    """キーと、キーの後ろに付いてきた句読点。"""
    bare = key.rstrip('.,;:')
    return bare, key[len(bare):]


def _cites(text: str, names: dict, ja: bool) -> str:
    left, right = ('（', '）') if ja else (' (', ')')

    def poss(m):
        n = names.get(m.group(1))
        return f'{n[1]}{left}{n[2]}{right}' if n else m.group(0)

    def group(m):
        parts = []
        for part in m.group(1).split(';'):
            one = CITE_ONE.match(part.strip())
            if not one:
                return m.group(0)
            key, rest = _key(one.group(3))
            if key not in names:
                return m.group(0)
            who, _, year = names[key]
            parts.append(one.group(1) + (year if one.group(2) else f'{who} {year}')
                         + rest + one.group(4))
        return ('（' if ja else '(') + '; '.join(parts) + right

    def bare(m):
        key, rest = _key(m.group(2))
        if key not in names:
            return m.group(0)
        who, _, year = names[key]
        if m.group(3) is not None and not rest:
            return f'{m.group(1)}{who}{left}{year}, {m.group(3)}{right}'
        tail = f' [{m.group(3)}]' if m.group(3) is not None else ''
        return f'{m.group(1)}{who}{left}{year}{right}{rest}{tail}'

    return CITE_BARE.sub(bare, CITE_GROUP.sub(group, POSCITE.sub(poss, text)))


def readable(note: str, known: dict, names: dict, lang: str, kinds=None) -> str:
    """1つのメモを、Octavo を知らない画面でも読める Markdown に。箇条書き・強調・数式・リンクは残し、
    参照は番号の文字に、引用は著者と年に、図はキャプションに直す。囲み・属性・脚注・生の Typst は外す。"""
    lines = note.split('\n')
    # 箇条書きの中にあったメモは字下げされている。そろって外す
    ind = min((len(l) - len(l.lstrip()) for l in lines if l.strip()), default=0)
    text = mdlib.strip_comments('\n'.join(l[ind:] for l in lines))
    text = RAW_INLINE.sub('', RAW_BLOCK.sub('', text))
    text, kept = valmod.mask_code(text)
    text = xref.replace_references(text, known, lambda it, short: xref.text_of(it, lang, short),
                                   kinds=kinds)
    out, in_def = [], False
    for line in text.split('\n'):
        if FOOTNOTE_DEF.match(line):
            in_def = True
            continue
        if in_def and line.startswith((' ', '\t')):
            continue
        in_def = False
        if not DROP_LINE.match(line.strip()):
            out.append(line.rstrip())
    text = FOOTNOTE_REF.sub('', '\n'.join(out))
    text = _cites(text, names, lang == 'ja')
    text = SPAN.sub(r'\1', IMAGE.sub(r'\1', text))
    text = EQ_LABEL.sub('$$', HEADING_ATTR.sub(r'\1', text))
    return valmod.unmask_code(re.sub(r'\n{3,}', '\n\n', text).strip(), kept)


# ---------------------------------------------------------------- ファイル

def document(notes: list, marks: list) -> str | None:
    """.pdfpc の中身。marks は [(メモの通し番号, PDF のページ（1から）)]。メモがなければ None。"""
    pages: dict = {}
    for i, page in sorted(marks):
        if 0 <= i < len(notes) and notes[i]:
            pages.setdefault(page, []).append(notes[i])
    if not pages:
        return None
    return json.dumps({'pdfpcFormat': 2, 'disableMarkdown': False,
                       'pages': [{'idx': p - 1, 'label': str(p), 'overlay': 0,
                                  'note': '\n\n'.join(pages[p])} for p in sorted(pages)]},
                      ensure_ascii=False, indent=2) + '\n'


def _record(path: Path) -> Path:
    return path.with_name(f'.{path.stem}.octavo-pdfpc')


def _digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def is_ours(path: Path) -> bool:
    """Octavo が書いたままか（発表の画面などで変えられていないか）。"""
    try:
        return _record(path).read_text(encoding='utf-8').strip() == _digest(path.read_bytes())
    except (OSError, UnicodeDecodeError):
        return False


def remove(path: Path) -> bool:
    """Octavo が書いたままの .pdfpc を、記録と一緒に消す。変えられたものは残す。"""
    if not is_ours(path):
        return False
    path.unlink()
    _record(path).unlink(missing_ok=True)
    return True


def write(pdf: Path, notes: list, marks: list, shown=str) -> str | None:
    """デッキの PDF の隣の .pdfpc を書く（メモがなければ、前に書いたものを消す）。報告の1行を返す。"""
    path = pdf.with_suffix('.pdfpc')
    text = document(notes, marks)
    if text is None:
        remove(path)
        return None
    data = text.encode('utf-8')
    if path.exists() and path.read_bytes() != data and not is_ours(path):
        return f'{tag("notes")} ' + t(
            '{path} was changed after Octavo wrote it, so it is left as it is (delete it and build '
            'again to get the notes of the manuscript)', path=shown(path))
    if not path.exists() or path.read_bytes() != data:
        path.write_bytes(data)
    _record(path).write_text(_digest(data) + '\n', encoding='utf-8')
    return f'{tag("notes")} ' + t('speaker notes for presenter programs: {path}', path=shown(path))
