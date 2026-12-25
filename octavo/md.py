# -*- coding: utf-8 -*-
"""出力形式に依存しない前処理。

ここに置くのは「LaTeX でも Typst でも Word でも同じようにやること」だけ。
出力構文（\\inputtable や #figure や ![](…)）の組み立ては backends/ 側。

英語の原稿（Table / Figure / Section, References, Abstract）と日本語の原稿
（表 / 図 / 節, 参考文献, 要旨・概要）の両方を既定で認識する。混在可。
"""
from __future__ import annotations

import os
import re
from pathlib import Path

from .i18n import t, tag

# ---------------------------------------------------------------- 語彙

ABSTRACT_HEADS = ('Abstract', '要旨', '概要', 'アブストラクト')
REFERENCES_HEADS = ('References', 'Bibliography', 'Works Cited',
                    '参考文献', '引用文献', '文献')

# ---------------------------------------------------------------- front matter

FRONT_MATTER = re.compile(r'\A---\s*\n(.*?)\n---\s*\n', re.S)


def split_front_matter(md: str) -> tuple[dict, str]:
    """先頭の YAML front matter を取り出す。

    PyYAML には依存しない。対応するのは論文のタイトル部分に要る範囲だけ:

        title: 論文のタイトル
        subtitle: 副題
        author:
          - 著者名
          - 共著者
        institute: 所属
        date: 2026-08-11
        keywords: [a, b]

    入れ子の辞書やブロックスカラー（`|`）は読まない。必要になったら
    octavo.toml の `meta` に書くこと。
    """
    m = FRONT_MATTER.match(md)
    if not m:
        return {}, md
    meta: dict = {}
    key = None
    for raw in m.group(1).split('\n'):
        if not raw.strip() or raw.lstrip().startswith('#'):
            continue
        if re.match(r'\s*-\s+', raw) and key:                    # リストの続き
            meta.setdefault(key, [])
            if not isinstance(meta[key], list):
                meta[key] = []
            meta[key].append(_unquote(re.sub(r'^\s*-\s+', '', raw)))
            continue
        km = re.match(r'([\w-]+)\s*:\s*(.*)$', raw)
        if not km:
            continue
        key, val = km.group(1), km.group(2).strip()
        if val == '':
            meta[key] = []                                       # 次行からリスト
        elif val.startswith('[') and val.endswith(']'):
            meta[key] = [_unquote(x) for x in val[1:-1].split(',') if x.strip()]
        else:
            meta[key] = _unquote(val)
    meta = {k: v for k, v in meta.items() if v != []}
    return meta, md[m.end():]


def _unquote(s: str) -> str:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in '"\'':
        return s[1:-1]
    return s


def nocite_block(md: str) -> str:
    """冒頭の `nocite:`（本文で引かずに書誌に載せる文献）を、本文に置く YAML ブロックにする。

    冒頭の front matter は Octavo が読んで取り除く（pandoc にはタイトル部分しか渡さない）ので、
    `nocite:` は書誌に届いていなかった。`nocite: "@a, @b"` の形で本文の末尾に置けば、pandoc が
    読む（YAML ブロックは文書のどこにあってもよい）。1行でも、`|` で続く行に書いてもよい。無ければ ''。
    """
    m = FRONT_MATTER.match(md)
    if not m:
        return ''
    lines = m.group(1).split('\n')
    for i, line in enumerate(lines):
        if re.match(r'nocite\s*:', line):
            text = line.split(':', 1)[1]
            for more in lines[i + 1:]:
                if more.strip() and not more[:1].isspace():
                    break
                text += ' ' + more
            keys = re.findall(r'@[\w*][\w:.#$%&+?<>~/-]*', text)
            if not keys:
                return ''
            return '\n\n---\nnocite: "' + ', '.join(k.rstrip('.,;:') for k in keys) + '"\n---\n'
    return ''


def to_yaml_block(meta: dict) -> str:
    """メタデータを pandoc に渡す YAML ブロックにする（standalone 出力用）。"""
    if not meta:
        return ''
    lines = ['---']
    for k, v in meta.items():
        if isinstance(v, (list, tuple)):
            lines.append(f'{k}:')
            lines += [f'  - {_yq(x)}' for x in v]
        elif isinstance(v, bool):
            lines.append(f'{k}: {"true" if v else "false"}')
        else:
            lines.append(f'{k}: {_yq(v)}')
    lines += ['---', '']
    return '\n'.join(lines)


def _yq(v) -> str:
    s = str(v)
    if s and (s[0] in '[{&*!|>%@`"\'#-' or ':' in s or '\n' in s):
        return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'
    return s


# ---------------------------------------------------------------- 本文の切り分け

def strip_title_block(md: str) -> str:
    """本文より前（タイトル・著者・草稿注記）を捨てる。

    本文の先頭は最初の見出し（要旨は先に切り離してある）。ただし `# 題` が
    **1つだけ**あって、その後に `##` の節が続くなら、それは題なので `##` から。
    見出しがなければ何もしない。
    """
    h1 = list(re.finditer(r'^#[ \t]+\S', md, re.M))
    sub = re.search(r'^#{2,3}[ \t]+\S', md, re.M)
    if len(h1) == 1 and sub and h1[0].start() < sub.start():
        return md[sub.start():]
    m = re.search(r'^#{1,3}[ \t]+\S', md, re.M)
    return md[m.start():] if m else md


def split_abstract(md: str) -> tuple[str, str]:
    """`## Abstract` / `## 要旨` 節を本文から切り離して別に返す。"""
    heads = '|'.join(re.escape(h) for h in ABSTRACT_HEADS)
    # 要旨の中身に見出しは入らない。空の要旨（見出しのすぐ後に次の節）で次の節の
    # 見出しまで飲み込むと、本文の節が1つ要旨へ移って番号がずれる
    heading = re.compile(r'^#{1,3} ', re.M)
    m = re.search(rf'^#{{1,3}} (?:{heads})\s*\n+(.+?)\n\s*\*(?:Word count|字数|文字数):.*?\*\s*\n',
                  md, re.S | re.M)
    if m and heading.search(m.group(1)):
        m = None
    if not m:
        m = re.search(rf'^#{{1,3}} (?:{heads})[ \t]*\n(.*?)(?=^---|^#{{1,3}} |\Z)', md, re.S | re.M)
    if not m:
        return '', md
    return m.group(1).strip(), md[:m.start()] + md[m.end():]


REFERENCES_LINE = re.compile(
    r'^(#{1,3}) (?:%s)\s*$' % '|'.join(re.escape(h) for h in REFERENCES_HEADS))
ANY_HEADING = re.compile(r'^(#{1,6})[ \t]')


def _placeholder_only(lines: list) -> bool:
    """参考文献節の中身が「置き場所の印」だけか（空行・HTML コメント・括弧書きの一文）。"""
    text = re.sub(r'<!--.*?-->', '', '\n'.join(lines), flags=re.S)
    rest = [ln.strip() for ln in text.split('\n') if ln.strip()]
    return not rest or (len(rest) == 1 and rest[0][:1] in '(（' and rest[0][-1:] in ')）')


def drop_references(md: str) -> str:
    """参考文献節を落とす（書誌は .bib から組み、pandoc が末尾に置く）。

    落とすのは置き場所の印としての節だけ。**本文を消さない**ために:
    - 文書の最後の節で、見出しの段が上のほう（いちばん浅い段か、その1つ下）なら、
      そこから最後までを落とす（論文の末尾の `## References`）
    - 後ろに続き（同じ段か上の段の見出し）があるなら、中身が空か印の一文・コメントだけの
      ときに限って、その節だけを空行にする（行の数は保つ。回の行範囲がずれない）
    - それ以外（講義ノートの各回の「### 参考文献」の読書案内など）は本文として残す
    """
    lines = md.split('\n')
    heads = []                       # (行, 段, 参考文献の見出しか)
    fence = False
    for i, ln in enumerate(lines):
        if FENCE_LINE.match(ln):
            fence = not fence
            continue
        if fence:
            continue
        m = ANY_HEADING.match(ln)
        if m:
            heads.append((i, len(m.group(1)), bool(REFERENCES_LINE.match(ln))))
    others = [lvl for _, lvl, ref in heads if not ref]
    top = min(others) if others else 1
    for k, (i, lvl, ref) in enumerate(heads):
        if not ref:
            continue
        end = next((j for j, l2, _ in heads[k + 1:] if l2 <= lvl), None)
        if end is None:
            if lvl <= top + 1:
                return '\n'.join(lines[:i]) + ('\n' if i else '')
            continue
        if _placeholder_only(lines[i + 1:end]):
            for j in range(i, end):
                lines[j] = ''
    return '\n'.join(lines)


# ---------------------------------------------------------------- 回ごとに分ける
# 講義ノート1本（`#` が1回分）から、回ごとに別々のスライドを組むための部品。

SECTION_HEADING = re.compile(r'^#[ 　]+(?P<title>.*?)[ 　]*(?:\{(?P<attr>[^}]*)\})?[ 　]*$')
FENCE_LINE = re.compile(r'^\s*(```|~~~)')


SESSION_OPEN = re.compile(r'^:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.session(?:\s[^}]*)?)\}\s*$')
# 1行で書く区切り: `\session{題} {#id date="…" subtitle="…" author="…" institute="…"}`。
# 題も属性も省ける（`\session{}`）。div の区切りと同じことができる
SESSION_LINE = re.compile(r'^\s*\\session\{(?P<title>[^}]*)\}\s*(?:\{(?P<attr>[^}]*)\})?\s*$')


def session_attrs(attr: str) -> dict:
    """区切りの属性（id・title・subtitle・date・author・institute）。"""
    from . import crossref as xref
    out = {}
    m = re.search(r'(?:^|\s)#([\w.:-]+)', attr)
    if m:
        out['id'] = m.group(1)
    for k in ('title', 'subtitle', 'date', 'author', 'institute'):
        v = xref.attr_value(attr, k)
        if v is not None:
            out[k] = v
    return out


def _marker_lines(lines: list) -> list:
    """[(開きの行, 閉じの行 or None, 属性)]。コードブロックの中は見ない。

    区切りは中身を持たない div（`::: {.session …}` のすぐ後に `:::`）。中身を
    書いた場合は、閉じの行だけを落として中身はその回の頭に残す。
    """
    out = []
    fence = None
    i = 0
    while i < len(lines):
        line = lines[i]
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            i += 1
            continue
        one = None if fence else SESSION_LINE.match(line)
        if one:
            a = session_attrs(one.group('attr') or '')
            if one.group('title').strip():
                a['title'] = one.group('title').strip()
            out.append((i, None, a))
            i += 1
            continue
        m = None if fence else SESSION_OPEN.match(line)
        if m:
            depth, close = 1, None
            for j in range(i + 1, len(lines)):
                if DIV_CLOSE.match(lines[j]):
                    depth -= 1
                    if depth == 0:
                        close = j
                        break
                elif DIV_OPEN.match(lines[j]):
                    depth += 1
            out.append((i, close, session_attrs(m.group('attr'))))
        i += 1
    return out


def has_session_markers(md: str) -> bool:
    return bool(_marker_lines(md.split('\n')))


def _sections(body: str) -> tuple[str, list, list]:
    """(最初の区切りより前, [(印, 題, 中身, 属性)], [区切りの行番号]) に分ける。

    区切りは `::: {.session #id title="…"}` + `:::`。原稿に1つもなければ、
    `#` 見出しが回の区切りになる（見出しの題が回の題）。

    コードブロックの中は見ない。印は区切り（または見出し）に `#id` があればその id、
    なければ出てきた順の2桁（'01'）。回を途中に挿し込むと番号がずれて出力の
    ファイル名も変わるので、名前を固定したい回には id を付ける。

    3つ目の行番号（`drop_references(body)` の中での0始まり）は section_spans
    のためだけにある。**区切りの拾い方を2箇所に書かない**ための持ち回りで、
    回ごとのスライドと「カーソルのある回」は必ず同じ答えになる。
    """
    lines = drop_references(body).split('\n')
    markers = _marker_lines(lines)
    head: list = []
    parts: list = []
    at: list = []
    if markers:
        skip = {c for _, c, _ in markers if c is not None}
        starts = {o: a for o, _, a in markers}
        for i, line in enumerate(lines):
            if i in starts:
                a = starts[i]
                key = a.get('id') or f'{len(parts) + 1:02d}'
                parts.append([key, a.get('title'), [], a])
                at.append(i)
            elif i in skip:
                continue
            elif parts:
                parts[-1][2].append(line)
            else:
                head.append(line)
        out = []
        for key, title, text, a in parts:
            text = '\n'.join(text)
            if title is None:
                h = re.search(r'^#{1,6}[ 　]+(.*?)[ 　]*(?:\{[^}]*\})?[ 　]*$', text, re.M)
                title = h.group(1) if h else key
            out.append((key, title, text, a))
        return '\n'.join(head), out, at
    fence = None
    for i, line in enumerate(lines):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
        m = None if fence or f else SECTION_HEADING.match(line)
        if m:
            ident = re.search(r'#([\w.:-]+)', m.group('attr') or '')
            key = ident.group(1) if ident else f'{len(parts) + 1:02d}'
            # スライドの題を別に決めてあれば（{slide-title="…"}）、それが回の題
            from . import crossref as xref
            title = xref.attr_value(m.group('attr') or '', 'slide-title') or m.group('title')
            parts.append([key, title, [], None])
            at.append(i)
        elif parts:
            parts[-1][2].append(line)
        else:
            head.append(line)
    return '\n'.join(head), [(k, t, '\n'.join(b), a) for k, t, b, a in parts], at


def section_spans(md: str) -> list:
    """[(印, 題, 開始行, 終了行)] — **1始まりの、原稿そのものの行番号**。

    VS Code 拡張が「カーソルのある回」を出すために使う（`octavo documents
    --json`）。front matter の分だけずらしてあるので、エディタの行番号と
    そのまま突き合わせられる。末尾の参考文献節はどの回にも入らない。
    """
    _, body = split_front_matter(md)
    offset = md[:len(md) - len(body)].count('\n')
    _, parts, at = _sections(body)
    kept = drop_references(body).split('\n')
    if len(kept) > 1 and kept[-1] == '':
        kept.pop()          # 末尾の改行が作る空要素。参考文献節の行に食い込む
    last = len(kept) - 1
    out = []
    for i, (key, title, _text, _a) in enumerate(parts):
        end = at[i + 1] - 1 if i + 1 < len(at) else last
        out.append((key, title, offset + at[i] + 1, offset + end + 1))
    return out


def section_keys(md: str) -> list:
    """[(印, 題)] — 原稿を回に分けたときの各回。"""
    _, body = split_front_matter(md)
    return [(k, t) for k, t, _, _ in _sections(body)[1]]


def section_part(md: str, key: str) -> str | None:
    """1回分だけの原稿を返す。なければ None。

    タイトル部分は、区切りに書いた title / subtitle / date / author / institute が
    優先。書いていなければ、題 = 回の最初の見出し（`#` で分ける原稿ならその `#`）、
    副題 = 原稿全体の題、日付などは原稿の front matter のまま。題にした見出しが
    回の頭にあれば落とす（残すとタイトルスライドのすぐ後に同じ題のスライドが出る）。
    最初の区切りより前（ノート全体の前置き）はどの回にも入れない。
    """
    meta, body = split_front_matter(md)
    for k, title, text, a in _sections(body)[1]:
        if k != key:
            continue
        marked = a is not None
        a = a or {}
        whole = meta.get('title')
        meta = {**meta, 'title': title}
        meta.pop('subtitle', None)
        if a.get('subtitle'):
            meta['subtitle'] = a['subtitle']
        elif whole:
            meta['subtitle'] = whole
        for f in ('date', 'author', 'institute'):
            if a.get(f):
                meta[f] = a[f]
        text = text.lstrip('\n')
        if marked and not a.get('title'):
            # 題にした見出しが回の頭にあれば落とす
            text = re.sub(r'\A#{1,6}[ 　]+.*\n?', '', text, count=1)
        return to_yaml_block(meta) + text.lstrip('\n')
    return None


def session_start_sections(md: str, key: str) -> tuple[int, bool]:
    """回のデッキの節番号を講義ノート全体とそろえるための (前の節の数, 回に `#` があるか)。

    区切りより前にある番号付きの `#` 見出しを数える。`#` で分ける原稿では、回そのものが
    `#` なので (その回の順番, False)。
    """
    meta, body = split_front_matter(md)
    _, parts, at = _sections(body)
    keys = [p[0] for p in parts]
    if key not in keys:
        return 0, False
    idx = keys.index(key)
    if parts[idx][3] is None:
        return idx + 1, False
    lines = drop_references(body).split('\n')
    fence, before = None, 0
    for line in lines[:at[idx]]:
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            continue
        m = None if fence else SECTION_HEADING.match(line)
        if m and not re.search(r'(?:^|\s)(?:\.unnumbered|-)(?:\s|$)', m.group('attr') or ''):
            before += 1
    # 題を取った `#` 見出しを落とした回は、その `#` がこの回の節
    a = parts[idx][3]
    first = next((l for l in parts[idx][2].split('\n') if l.strip()), '')
    m = SECTION_HEADING.match(first)
    if not a.get('title') and m and not re.search(
            r'(?:^|\s)(?:\.unnumbered|-)(?:\s|$)', m.group('attr') or ''):
        before += 1
    part = section_part(md, key) or ''
    _, ptext = split_front_matter(part)
    own = any(SECTION_HEADING.match(l) for l in ptext.split('\n') if not FENCE_LINE.match(l))
    return before, own


SLIDE_MARK = re.compile(r'^:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.slide(?:\s[^}]*)?)\}\s*$')
ANY_HEADING = re.compile(r'^(?P<hash>#{1,6})[ 　]+(?P<title>.*?)[ 　]*(?:\{(?P<attr>[^}]*)\})?[ 　]*$')


def heading_levels(md: str) -> set:
    """原稿に出てくる見出しの段（コードブロックの中は数えない）。"""
    levels, fence = set(), None
    for line in md.split('\n'):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            continue
        h = None if fence else ANY_HEADING.match(line)
        if h:
            levels.add(len(h.group('hash')))
    return levels


def deck_slide_level(md: str) -> int:
    """講義ノートでないデッキの、1枚になる見出しの段（Markdown の `#` の数）。
    いちばん浅い段とその1つ下があれば下の段、なければいちばん浅い段。"""
    levels = heading_levels(md)
    top = min(levels) if levels else 1
    return top + 1 if (top + 1 in levels or not levels) else top


def deeper_headings_to_slides(md: str, level: int) -> str:
    """1枚の段より深い見出しを、1枚の段に上げる（slide_deeper_headings: 'slide'）。

    そうすると、深い見出しも1枚ずつのスライドになる。属性（`{#sec-x}` など）は残し、
    コードブロックの中は見ない。
    """
    out, fence = [], None
    for line in md.split('\n'):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
        m = None if fence or f else re.match(r'^(#{1,6})([ 　].*)$', line)
        if m and len(m.group(1)) > level:
            line = '#' * level + m.group(2)
        out.append(line)
    return '\n'.join(out)


def lecture_slide_level(md: str) -> int:
    """講義ノート全体から決める、スライド1枚の見出しの段（Markdown の `#` の数）。

    いちばん浅い段（ふつう `#`）は回か大きな区切りなので除き、残りのいちばん浅い段と
    その1つ下があれば下の段、なければ残りのいちばん浅い段。`#` 回・`##` 節・`###` 1枚
    なら `###`、`#`・`##` だけなら `##`。回ごとのスライドはこれを使うので、回の区切り
    （`::: {.session}`）を書いても、区切りに題を付けても、1枚の段は変わらない。
    """
    levels = heading_levels(md)
    if not levels:
        return 2
    rest = levels - {min(levels)}
    if not rest:
        return min(levels)
    top = min(rest)
    return top + 1 if top + 1 in levels else top


NO_TITLE = re.compile(r'(?:^|\s)\.no-title(?:\s|$)')
# `\newslide` / `\newslide{題}` / `\newslide{}`（題のない1枚）を1行で
NEWSLIDE = re.compile(r'^\s*\\newslide(?:\{(?P<title>[^}]*)\})?\s*$')
# `\newpage`（`\clearpage` も同じ意味に受ける）を1行で
NEWPAGE = re.compile(r'^\s*\\(?:newpage|clearpage)\s*$')
UNTITLED_SLIDE = '```{=typst}\n#octavo-untitled-slide()\n```'


def one_line_mark(line: str) -> bool:
    """1行で書く記法（`\\newslide` `\\newpage` `\\session{…}`）の行か。

    どれも組む前に、前後に空行のある形に置き換わる（スライド以外では空行になる）。
    """
    return bool(NEWSLIDE.match(line) or NEWPAGE.match(line) or SESSION_LINE.match(line))


def slide_marks(md: str, slides: bool, lang: str = 'ja', level: int | None = None) -> str:
    """スライドの区切りと題を原稿で決める書き方を、出力に合わせて直す。

        ::: {.slide title="題"}     ここから新しいスライド（title を省くと直前の題に「（続き）」）
        :::
        ## 見出し {.same-slide}      この見出しでは新しいスライドにしない（前のスライドに続ける）
        ## 長い見出し {slide-title="短い題"}   スライドでだけ題を差し替える
        ### 図だけのスライド {.no-title}   スライドでは題を出さない（図に高さを回す）

    1行で書く形もある（同じ意味）:

        \newslide          新しい1枚。題は直前の題に「（続き）」
        \newslide{題}      新しい1枚、題はそれ
        \newslide{}        題のない1枚

    スライド（slides=True）では、区切りを1枚分の見出しに、`.same-slide` の見出しを
    太字の段落に、`slide-title` を見出しの題にする。それ以外の出力では、区切りを落とし、
    見出しはそのまま（属性は pandoc が無視する）。
    """
    from . import crossref as xref
    lines = md.split('\n')
    # スライド1枚になる見出しの段（typst-slides の決め方と同じ）: いちばん浅い段と
    # その1つ下があれば下の段、なければいちばん浅い段。講義の回は `#` が題になって
    # いるので、`##` 節・`###` スライドなら `###`、`##` だけなら `##`。
    # 講義ノートの回ごとのスライドは、講義ノート全体から決めた段（level）を使う
    depth = level or deck_slide_level(md)
    cont = '（続き）' if lang == 'ja' else ' (cont.)'
    out, last_title, fence = [], '', None
    i = 0
    while i < len(lines):
        line = lines[i]
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            out.append(line)
            i += 1
            continue
        if fence:
            out.append(line)
            i += 1
            continue
        n = NEWSLIDE.match(line)
        if n:
            if slides and n.group('title') is not None and not n.group('title').strip():
                out += ['', UNTITLED_SLIDE, '']
            elif slides and not (n.group('title') or '').strip() and not last_title:
                out += ['', UNTITLED_SLIDE, '']      # 続ける題がない
            elif slides:
                title = (n.group('title') or '').strip() or (last_title + cont).strip()
                out += ['', '#' * depth + ' ' + title + ' {.unnumbered}', '']
            else:
                out.append('')      # 区切りは残す（直後の `:::` が囲みとして読まれるように）
            i += 1
            continue
        m = SLIDE_MARK.match(line)
        if m:
            # 中身のない div。閉じの `:::` まで飛ばす
            j = i + 1
            while j < len(lines) and not lines[j].strip():
                j += 1
            end = j if j < len(lines) and DIV_CLOSE.match(lines[j]) else i
            if slides and (NO_TITLE.search(m.group('attr') or '')
                           or not (xref.attr_value(m.group('attr'), 'title') or last_title)):
                out += ['', UNTITLED_SLIDE, '']
            elif slides:
                title = xref.attr_value(m.group('attr'), 'title') or (last_title + cont).strip()
                out += ['', '#' * depth + ' ' + title + ' {.unnumbered}', '']
            i = end + 1
            continue
        h = ANY_HEADING.match(line)
        if h and slides and h.group('attr'):
            attr = h.group('attr')
            if re.search(r'(?:^|\s)\.same-slide(?:\s|$)', attr):
                out.append('**' + h.group('title') + '**')
                i += 1
                continue
            if len(h.group('hash')) == depth and NO_TITLE.search(attr):
                # 新しいスライドにするが題は出さない（左上の節名は残る）。（続き）の題は引き継ぐ
                last_title = h.group('title')
                out += ['', UNTITLED_SLIDE, '']
                i += 1
                continue
            short = xref.attr_value(attr, 'slide-title')
            if short:
                line = f"{h.group('hash')} {short} {{{attr}}}"
                h = ANY_HEADING.match(line)
        # 「（続き）」の元になる題: 1枚の段の見出しと、それより浅い見出し（すぐ下に
        # 中身があれば、それ自体が1枚の題になる）。`####` などは1枚の中の小見出し
        if h and len(h.group('hash')) <= depth:
            last_title = h.group('title')
        out.append(line)
        i += 1
    return '\n'.join(out)


# 中身のない節の下に置く、見えない印（Typst のスライドだけ。typst_slides.promote_sections_with_content が読む）
EMPTY_SECTION = '#metadata(none) <octavo-empty-section>'


def mark_empty_sections(md: str, depth: int) -> str:
    """原稿で中身が空の節（1枚の段 depth より浅い見出しの下に、本文も見出しもない）に印を置く。

    節は、下に1枚の見出しか本文があって初めてスライドになる。見出しだけを並べた書きかけの原稿では、
    何も言わずに消えてしまうので、題だけの1枚にする。**囲みを落とす前に**呼ぶ: 中身が
    `.pdf-only` などで落ちた節はわざと省いたものなので、印を置かない。
    """
    lines = md.split('\n')
    out, fence = [], None
    for i, line in enumerate(lines):
        out.append(line)
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            continue
        h = None if fence else ANY_HEADING.match(line)
        if not h or len(h.group('hash')) >= depth:
            continue
        j = i + 1
        while j < len(lines) and (not lines[j].strip() or re.fullmatch(r'\s*<!--(?:(?!-->).)*-->\s*', lines[j])):
            j += 1
        after = ANY_HEADING.match(lines[j]) if j < len(lines) else None
        if j == len(lines) or SESSION_LINE.match(lines[j]) or (after and len(after.group('hash')) <= len(h.group('hash'))):
            out += ['', '```{=typst}', EMPTY_SECTION, '```', '']
    return '\n'.join(out)


SETEXT_UNDER = re.compile(r'^\s*(?:-+|=+)\s*$')


# 確定した文章のロックの印（octavo lock。Rust の locks.rs）。1行に印だけ
LOCK_LINE = re.compile(r'^[ \t]*<!--[ \t]*lock(?:[ \t]+(?:section|document))?[ \t]*'
                       r'(?::[ \t]*[A-Za-z0-9]*[ \t]*)?-->[ \t]*$', re.I | re.A)


def blank_locks(text: str) -> str:
    """ロックの印の行を空行に（印が残ると、図と注が離れたり、空のスライドができたりする）。"""
    if '<!--' not in text:
        return text
    return '\n'.join('' if LOCK_LINE.match(ln) else ln for ln in text.split('\n'))


def keep_atx_headings(md: str) -> str:
    """`#` の見出しのすぐ下が `-` や `=` だけの行なら、あいだに空行を入れる。

    pandoc はその行を見出しの下線（Setext 形式）と読み、`### 題` を「### 題」という
    文字の `##` 見出しにしてしまう。書きかけの節に置いた空の箇条書き（`- `）でよく
    起こるが、書いた人にはまず見えない。空行を入れれば、`-` は空の項目、`---` は
    区切り線として読まれる。コードの中は見ない。
    """
    out, fence, prev_heading = [], None, False
    for line in md.split('\n'):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            prev_heading = False
        elif not fence:
            if LOCK_LINE.match(line):
                out.append('')                       # blank_locks と同じ
                prev_heading = False
                continue
            if prev_heading and SETEXT_UNDER.match(line):
                out.append('')
            prev_heading = bool(re.match(r'#{1,6}[ \t]', line))
        out.append(line)
    return '\n'.join(out)


def page_breaks(md: str, repl: str) -> str:
    """1行だけの `\\newpage`（`\\clearpage`）を、その出力の改ページ（repl）にする。

    pandoc は生の TeX を LaTeX 以外では黙って捨てるので、Typst や Word では改ページが
    消えてしまう。それを出力ごとの書き方に直す。コードの中は書き換えない。
    """
    out, fence = [], None
    for line in md.split('\n'):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
        elif not fence and NEWPAGE.match(line):
            out += ['', repl, ''] if repl else ['']
            continue
        out.append(line)
    return '\n'.join(out)


def replace_session_markers(md: str, fmt) -> str:
    """区切りの div を fmt(属性) の返す文字列にする（A4 プリントの改ページと目印）。"""
    lines = md.split('\n')
    marks = _marker_lines(lines)
    if not marks:
        return md
    opens = {o: a for o, _, a in marks}
    closes = {c for _, c, _ in marks if c is not None}
    out = []
    n = 0
    for i, line in enumerate(lines):
        if i in opens:
            n += 1
            a = dict(opens[i])
            a.setdefault('id', f'{n:02d}')
            out.append(fmt(a))
        elif i not in closes:
            out.append(line)
    return '\n'.join(out)


def tidy_headings(md: str) -> str:
    """論文・プリントの本文から、組版に要らない行を落とす（水平線と作業用の注記）。

    見出しの番号は原稿に書かない（組版が振る）。参照は `{#sec-…}` のラベルで。
    """
    md = re.sub(r'^\s*---\s*$', '', md, flags=re.M)                       # 水平線
    md = re.sub(r'^\*\((?:In the )?(?:LaTeX|Typst|Word|Beamer).*?\)\*\s*$', '',
                md, flags=re.M | re.I)                                    # 作業用の注記
    md = re.sub(r'\n{3,}', '\n\n', md)
    return md.strip() + '\n'


# ---------------------------------------------------------------- 表・図

# 画像リンク: `![alt](path)` / `![alt](path "title")` / `![alt](<path>)`
IMAGE_LINK = re.compile(r'(!\[(?:[^\[\]]|\[[^\[\]]*\])*\]\()\s*(<[^>]*>|[^)\s]+)((?:\s+"[^"]*")?\s*\))')

_SCHEME = re.compile(r'^[A-Za-z][A-Za-z0-9+.-]*://')
_WINDRIVE = re.compile(r'^[A-Za-z]:[\\/]')


def _is_external(target: str) -> bool:
    """書き換えてはいけない指し先か（URL・絶対パス・データ URI）。"""
    return (target.startswith(('/', '#', 'data:'))
            or _SCHEME.match(target) is not None
            or _WINDRIVE.match(target) is not None)


def rebase_links(md: str, src_dir: Path, out_dir: Path) -> str:
    """図のパスを「原稿から見た相対」から「出力先から見た相対」に直す。

    原稿は図を**原稿から見た相対パス**で書く（`slides/x.md` なら `../assets/figures/…`、
    `papers/<名前>/paper.md` なら `../../assets/figures/…`）。エディタのプレビューに
    図が出るようにするためで、これは原稿の側の正しい書き方。

    ところが出力は `build/slides/` や `build/pdf/<名前>/` に置かれ、
    原稿と階層の深さが同じとはかぎらない。そのままコピーすると、同じ `../assets/figures/…`
    が `build/assets/figures/…` を指してしまい、typst compile が file not found で
    止まる（原稿は正しいのに組版だけ落ちる）。

    そこで原稿のパスをいったん実体に解決し、出力先から見た相対に振り直す。
    URL・絶対パス・データ URI はそのまま通す。
    """
    src_dir, out_dir = Path(src_dir).resolve(), Path(out_dir).resolve()
    if src_dir == out_dir:
        return md

    # コードブロック・インラインコードの中は書き換えない。原稿が「図はこう書く」と
    # 見本を載せていることがあり、そこを出力先からの相対に直すと読者に誤った内容を見せる
    # （`{{…}}` で同じことをやって直した経緯がある）。
    from . import values as valmod
    md, kept = valmod.mask_code(md)

    def one(m: 're.Match') -> str:
        target = m.group(2)
        bare = target[1:-1] if target.startswith('<') else target
        if not bare or _is_external(bare):
            return m.group(0)
        rel = Path(os.path.relpath((src_dir / bare).resolve(), out_dir)).as_posix()
        return m.group(1) + (f'<{rel}>' if target.startswith('<') else rel) + m.group(3)

    return valmod.unmask_code(IMAGE_LINK.sub(one, md), kept)


# ---------------------------------------------------------------- 条件付きブロック

DIV_OPEN = re.compile(r'^(:{3,})\s*(?:\{([^}]*)\}|([A-Za-z][\w.-]*))\s*$')
DIV_CLOSE = re.compile(r'^:{3,}\s*$')

# 「この用途のときだけ出す」印。`.slides-only` でも `.only-slides` でもよい。
ONLY = re.compile(r'^(?:only-(.+)|(.+)-only)$')
NOT = re.compile(r'^(?:no|not)-(.+)$')
# 形は `no-…` だが出し分けの印ではないもの（題のないスライド、手入力の数値の検査から外す）
NOT_CONDITIONS = {'no-title', 'no-lint'}


def is_condition(c: str) -> bool:
    """出し分けの印か（`.slides-only` / `.no-slides` など）。"""
    return c not in NOT_CONDITIONS and bool(ONLY.match(c) or NOT.match(c))


def _classes(attr: str | None, bare: str | None) -> list:
    if bare:
        return [bare]
    if not attr:
        return []
    out = []
    for tok in attr.split():
        if tok.startswith('.'):
            out.append(tok[1:])
        elif '=' not in tok and not tok.startswith('#'):
            out.append(tok)
    return out


def _wanted(cond: list, keep: set) -> bool:
    want = True
    for c in cond:
        mo = ONLY.match(c)
        if mo:
            want = want and ((mo.group(1) or mo.group(2)) in keep)
        mn = NOT.match(c)
        if mn:
            want = want and (mn.group(1) not in keep)
    return want


# 行内の出し分け `[文面]{.handout-only}`。中に `[@key]` のような角括弧が1段あってもよい。
# 画像（`![…]`）とリンク（`[…](…)`）は対象にならない（`{` が直後に来ない）
SPAN = re.compile(r'(?<![!\]\\])\[((?:[^\[\]\n]|\[[^\[\]\n]*\])*)\]\{([^{}\n]*)\}')


def select_marked(md: str, mark: str, keep_also: tuple = ()) -> str:
    """印（`.on-slides` など）の付いた所だけを残す（`slides_select: marked` のスライド）。

    残すもの:
      * `::: {.on-slides}` の囲みの中身（囲みの行は外す）
      * 見出しに `{.on-slides}` を付けた節（次の同じか上の段の見出しの手前まで）
      * 行の中の `[…]{.on-slides}`（その文言だけを1つの段落にする）
      * keep_also のクラスの囲み（`.slides-only` など、その出力のための囲み）と `::: notes`
      * 脚注の定義、回の区切り
      * 残した中身の上にある見出し（スライドの題と構成が原稿のままになる）
    コードブロックの中の見出しや囲みは数えない。
    """
    lines = md.split('\n')
    n = len(lines)
    keep = [False] * n
    quiet = set()                                # 残すが、上の見出しを残す理由にはしない行
    code = [False] * n
    fence = None
    for i, line in enumerate(lines):
        f = FENCE_LINE.match(line)
        if f:
            code[i] = True
            fence = None if fence == f.group(1) else (fence or f.group(1))
        elif fence:
            code[i] = True

    def classes(attr: str) -> set:
        return set(re.findall(r'(?:^|\s)\.([\w-]+)', attr or ''))

    def heading(i):
        if code[i]:
            return None
        m = ANY_HEADING.match(lines[i])
        return m if m else None

    def close_of(i):
        depth = 1
        for j in range(i + 1, n):
            if code[j]:
                continue
            if DIV_CLOSE.match(lines[j]):
                depth -= 1
                if depth == 0:
                    return j
            elif DIV_OPEN.match(lines[j]):
                depth += 1
        return n - 1

    spans = re.compile(r'\[([^\[\]]*)\]\{[^}]*\.' + re.escape(mark) + r'(?:\s[^}]*)?\}')
    extra = {}                                   # 行の中の印から作る段落
    i = 0
    while i < n:
        if code[i]:
            keep[i] = keep[i] or False
            i += 1
            continue
        line = lines[i]
        h = heading(i)
        if h and mark in classes(h.group('attr')):
            level = len(h.group('hash'))
            j = i + 1
            while j < n and not ((hh := heading(j)) and len(hh.group('hash')) <= level):
                j += 1
            for k in range(i, j):
                keep[k] = True
            i = j
            continue
        d = DIV_OPEN.match(line)
        if d:
            cls = classes(d.group(2)) | ({d.group(3)} if d.group(3) else set())
            end = close_of(i)
            if mark in cls:
                for k in range(i + 1, end):
                    keep[k] = True
                i = end + 1
                continue
            if 'notes' in cls or cls & set(keep_also):
                for k in range(i, end + 1):
                    keep[k] = True
                i = end + 1
                continue
        if re.match(r'^\[\^[^\]]+\]:', line):
            keep[i] = True
            quiet.add(i)
            j = i + 1
            while j < n and (not lines[j].strip() or lines[j][:1] in ' \t'):
                keep[j] = bool(lines[j].strip())
                quiet.add(j)
                j += 1
            i = j
            continue
        if SESSION_OPEN.match(line) or SESSION_LINE.match(line):
            end = close_of(i) if SESSION_OPEN.match(line) else i
            for k in range(i, end + 1):
                keep[k] = True
                quiet.add(k)
            i = end + 1
            continue
        found = spans.findall(line)
        if found:
            extra[i] = ' '.join(x.strip() for x in found if x.strip())
        i += 1

    # 残した中身の上にある見出しを残す
    stack = []                                   # [(段, 行)]
    for i in range(n):
        h = heading(i)
        if h:
            level = len(h.group('hash'))
            while stack and stack[-1][0] >= level:
                stack.pop()
            stack.append((level, i))
            continue
        if (keep[i] and lines[i].strip() and i not in quiet) or i in extra:
            for _, k in stack:
                keep[k] = True

    out = []

    def blank():
        if out and out[-1].strip():
            out.append('')

    for i in range(n):
        if keep[i]:
            if (i > 0 and not keep[i - 1]) or heading(i):
                blank()
            if not lines[i].strip() and not code[i] and out and not out[-1].strip():
                continue                         # 空行を重ねない（コードの中はそのまま）
            out.append(lines[i])
            if heading(i):
                blank()
        elif i in extra:
            blank()
            out += [extra[i], '']
    return '\n'.join(out).strip('\n') + '\n'


def filter_spans(md: str, keep: set) -> str:
    """行内の条件付きの文面を、残すなら中身だけに、残さないなら消す。

    ほかの属性（`#id` や別のクラス）が付いていれば、条件の印だけ外して span のまま残す。
    """
    def one(m):
        toks = m.group(2).split()
        cls = [x[1:] for x in toks if x.startswith('.')]
        cond = [c for c in cls if is_condition(c)]
        if not cond:
            return m.group(0)
        if not _wanted(cond, keep):
            return ''
        rest = [x for x in toks if not (x.startswith('.') and x[1:] in cond)]
        return f'[{m.group(1)}]{{{" ".join(rest)}}}' if rest else m.group(1)
    return SPAN.sub(one, md)


def filter_divs(md: str, keep: set, keep_notes: bool = False,
                report: list | None = None,
                notes_wrap: tuple | None = None, notes_mark: str | None = None) -> str:
    """用途に合わない条件付きブロックを落とす。

        ::: {.slides-only}   スライドのときだけ
        ::: {.handout-only}  A4 プリントのときだけ
        ::: {.no-slides}     スライド以外
        ::: notes            発表者ノート（残すのは beamer と typst-notes）

    `notes_mark` を渡すと、落とす `::: notes` の場所に、その書式で目印を置く（`{i}` は
    ノートの通し番号）。スライドの PDF の何ページ目にどのノートがあったかを、台本が
    スライドの縮小画像の下にノートを並べるときに引く。

    `notes_wrap` を渡すと、`::: notes` の囲みをそのまま残さずに (開き, 閉じ)
    で囲み直す。beamer は pandoc に div のまま渡すと `\note{}` になるが、
    Typst の台本（typst-notes）はそうならないので、生の Typst で
    `#octavo-note[ … ]` に包むために使う。中身は素の Markdown のままなので、
    箇条書きも強調も引用もふつうに組める。

    印の付いていない div（`::: {.warning}` など）はそのまま通す。
    条件付き div は、残す場合も囲みを外して中身だけにする（LaTeX 側に
    未知の環境を渡さないため）。
    """
    from . import values as valmod
    md, kept = valmod.mask_code(md)       # コードの中の見本の `:::` は囲みではない
    md = filter_spans(md, keep)
    out: list = []
    stack: list = []          # [(kind, drop, indent)] kind: 'plain' | 'cond' | 'notes'
    dropped = 0
    note_no = 0

    def dropping() -> bool:
        return any(d for _, d, _ in stack)

    for line in md.split('\n'):
        # 箇条書きの中の囲みは字下げされている（項目の本文の桁）。字下げを外して見る
        bare = line.strip()
        indent = line[:len(line) - len(line.lstrip())]
        opening = DIV_OPEN.match(bare) and not DIV_CLOSE.match(bare)
        if opening:
            m = DIV_OPEN.match(bare)
            cls = _classes(m.group(2), m.group(3))
            if dropping():
                stack.append(('plain', False, indent))
                continue
            if 'notes' in cls or 'speaker-notes' in cls:
                if keep_notes and notes_wrap:
                    stack.append(('notes', False, indent))
                    out.append(indent + notes_wrap[0])
                elif keep_notes:
                    stack.append(('plain', False, indent))
                    out.append(line)
                else:
                    stack.append(('cond', True, indent))
                    if notes_mark:
                        mark = notes_mark.replace('{i}', str(note_no))
                        out.append(indent + mark.replace('\n', '\n' + indent))
                    else:
                        dropped += 1
                note_no += 1
                continue
            cond = [c for c in cls if is_condition(c)]
            if cond:
                want = _wanted(cond, keep)
                stack.append(('cond', not want, indent))
                dropped += (not want)
                continue                                  # 囲みは常に外す
            stack.append(('plain', False, indent))
            out.append(line)
            continue

        if DIV_CLOSE.match(bare) and stack:
            kind, drop, ind = stack.pop()
            if drop or dropping() or kind == 'cond':
                continue
            if kind == 'notes' and notes_wrap:
                out.append(ind + notes_wrap[1])
                continue
            out.append(line)
            continue

        if dropping():
            continue
        out.append(line)

    if dropped and report is not None:
        report.append(f'{tag("conditional")} ' + t('dropped {n} {n|block that does|blocks that do} '
                                                    'not belong in this output', n=dropped))
    return valmod.unmask_code('\n'.join(out), kept)


def hidden_spans(md: str, keep: set, keep_notes: bool = False) -> list:
    """[(開始行, 終了行)] — `filter_divs` が落とす囲みの、**1始まりの、原稿そのものの行番号**
    （開きと閉じの行を含む。入れ子は外側だけ）。

    VS Code のプレビューが、表示中の PDF に載らない所にカーソルがあるとき、その文で
    PDF を探さないために使う（`octavo documents --json` の `hidden`）。
    """
    from . import values as valmod
    lines = md.split('\n')
    code = [False] * len(lines)
    for m in valmod.PLAIN_FENCE.finditer(md):
        if m.group('info').strip().startswith('{='):
            continue                       # mask_code と同じく、生の囲みは伏せない
        first = md.count('\n', 0, m.start())
        last = first + m.group(0).count('\n')
        for i in range(first, min(last + 1, len(lines))):
            code[i] = True
    out: list = []
    stack: list = []          # [(落とすか, 開きの行)]
    for i, line in enumerate(lines, 1):
        if code[i - 1]:
            continue
        bare = line.strip()
        if DIV_OPEN.match(bare) and not DIV_CLOSE.match(bare):
            m = DIV_OPEN.match(bare)
            cls = _classes(m.group(2), m.group(3))
            if any(d for d, _ in stack):
                stack.append((False, i))
            elif 'notes' in cls or 'speaker-notes' in cls:
                stack.append((not keep_notes, i))
            else:
                cond = [c for c in cls if is_condition(c)]
                stack.append((bool(cond) and not _wanted(cond, keep), i))
            continue
        if DIV_CLOSE.match(bare) and stack:
            drop, start = stack.pop()
            if drop:
                out.append((start, i))
    for drop, start in stack:
        if drop:
            out.append((start, len(lines)))   # 閉じのない囲みは終わりまで落ちる
    return sorted(out)


# ---------------------------------------------------------------- \poscite

POSCITE = re.compile(r'\\poscite\{([\w:.#$%&+?<>~/-]+)\}')


def replace_poscite(md: str, formatter) -> str:
    """所有格引用 `\\poscite{key}`（"Smith and Taylor's (2003)"）を展開する。"""
    return POSCITE.sub(lambda m: formatter(m.group(1)), md)


# `[-@key]`（著者名を省く引用）の `-` は前に来てよい。語の中の `-@` は引用ではない
CITE_KEY = re.compile(r'(?:(?<![\w.@-])|(?<=[\[;\s]-))@([\w][\w:.#$%&+?<>~/-]*)')
# `@{…}` で囲んだキー（Pandoc の書き方。キーに書けない文字を含むとき。Priorwork の DOI の印など）
BRACED_KEY = re.compile(r'(?:(?<![\w.@-])|(?<=[\[;\s]-))@\{([^}\n]+)\}')


def cited_keys(md: str, kinds=None) -> set:
    """本文が引いている citation key を集める（参考文献節より前だけ）。

    kinds は相互参照のラベルの頭（crossref.kinds_of）。省くと同梱の既定。
    """
    from . import crossref as xref
    kinds = tuple(kinds or xref.kinds_of())
    body = drop_references(md)
    # コードブロック（```{=typst} の `#import "@preview/…"` なども）を先に消す。
    # インラインコードを先に消すと、``` の最初の `` が空のインラインコードとして
    # 食われ、ブロックが丸ごと残る
    body = re.sub(r'^```.*?^```', '', body, flags=re.S | re.M)
    body = re.sub(r'`[^`\n]*`', '', body)          # インラインコード内は無視
    keys = set(CITE_KEY.findall(body)) | set(POSCITE.findall(body)) | set(BRACED_KEY.findall(body))
    # `@fig-…` などは相互参照で、引用ではない（crossref.py）
    return {k.rstrip('.,;:') for k in keys
            if not any(k.startswith(x + '-') for x in kinds)}


def cited_by_section(md: str, kinds=None) -> list:
    """[(見出し, その節が引いているキー)] を原稿の順に。節はいちばん浅い段の見出しで切る。

    最初の見出しより前に引用があれば、見出しを None にして先頭に置く。見出しの {#ラベル} などは
    落とす。全部の節のキーを合わせると cited_keys() と同じになる（参考文献節は数えない）。
    """
    _, body = split_front_matter(md)
    lines = drop_references(body).split('\n')
    heads, fence = [], None
    for i, line in enumerate(lines):
        f = FENCE_LINE.match(line)
        if f:
            fence = None if fence == f.group(1) else (fence or f.group(1))
            continue
        h = None if fence else ANY_HEADING.match(line)
        if h:
            heads.append((i, len(h.group('hash')), h.group('title').strip().rstrip('#').strip()))
    top = min((lvl for _, lvl, _ in heads), default=1)
    cuts = [(i, title) for i, lvl, title in heads if lvl == top]
    out = []
    first = cuts[0][0] if cuts else len(lines)
    before = cited_keys('\n'.join(lines[:first]), kinds)
    if before:
        out.append((None, before))
    for n, (i, title) in enumerate(cuts):
        end = cuts[n + 1][0] if n + 1 < len(cuts) else len(lines)
        out.append((title, cited_keys('\n'.join(lines[i + 1:end]), kinds)))
    return out


# ---------------------------------------------------------------- 検査

CJK = re.compile(r'[\u3000-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uff00-\uffef]')


def has_cjk(text: str) -> bool:
    return bool(CJK.search(text))


def cjk_lines(text: str) -> list:
    return [' '.join(l.split())[:70] for l in text.split('\n') if CJK.search(l)]


# ---------------------------------------------------------------- 数式のマクロ
# `\newcommand{\E}{\mathbb{E}}` のような1行の定義。pandoc（latex_macros）が数式の
# 中で展開するので、どの形式でも効く。ただし論文の要旨・付録・講義の回ごとの
# デッキは別々に pandoc に通すので、定義を集めてそれぞれの頭に付け直す
# （そうしないと、定義が本文の頭にあれば要旨で、要旨の前にあれば本文で効かない）。
MACRO_LINE = re.compile(r'^\\(?:newcommand|renewcommand|providecommand|'
                        r'DeclareMathOperator\*?)(?![A-Za-z]).*$')


MACRO_NOTE = re.compile(r'\s*(?<!\\)%.*$')


def _macro_lines(md: str):
    """コードブロックの外にある定義の行を (行番号, 行) で。"""
    fence = None
    for i, line in enumerate(md.split('\n')):
        m = FENCE_LINE.match(line)
        if m:
            fence = None if fence == m.group(1) else (fence or m.group(1))
            continue
        if fence is None and MACRO_LINE.match(line.strip()):
            # 後ろの `% 注釈` は外す（残すと、その文字が本文に出る）
            yield i, MACRO_NOTE.sub('', line.strip())


def math_macros(*texts: str) -> list:
    """原稿（と付録）にある数式のマクロの定義。同じ行は1回だけ、書いた順に。"""
    return list(dict.fromkeys(line for md in texts for _, line in _macro_lines(md)))


def drop_math_macros(md: str) -> str:
    """定義の行を抜く（付け直すので二重にしない。pandoc は再定義を警告して無視する）。"""
    drop = {i for i, _ in _macro_lines(md)}
    if not drop:
        return md
    return '\n'.join(l for i, l in enumerate(md.split('\n')) if i not in drop)


def drop_output_macros(text: str, macros: list) -> str:
    """pandoc の LaTeX 出力に素通りした定義の行を抜く。

    数式の中は pandoc がもう展開している。本文・要旨・付録のそれぞれに付け直した
    定義を残すと、main.tex が全部を読んだところで同じ名前の二重定義になる。
    """
    if not macros:
        return text
    want = set(macros)
    return '\n'.join(l for l in text.split('\n') if l.strip() not in want)


COMMENT = re.compile(r'<!--.*?-->', re.S)


def strip_comments(md: str) -> str:
    """HTML コメントを落とす。

    コメントは組版に届かないので、投稿規定の分量に数えてはいけない
    （`octavo new` のひな型は説明をコメントで書く）。コードブロックの中に
    書かれたコメントまで落ちるが、分量は目安なので許容する。
    """
    return COMMENT.sub('', md)


def drop_footnotes(md: str) -> str:
    """脚注を落とす（本文だけの分量を数えるため）。`[^1]: …`（続きの字下げした行も）、
    `^[…]`（その場の脚注）、本文の `[^1]`。"""
    out, skip = [], False
    for line in md.split('\n'):
        if re.match(r'\[\^[^\]\s]+\]:', line):
            skip = True
            continue
        if skip and (line.startswith(('    ', '\t')) or not line.strip()):
            if line.strip():
                continue
            skip = False
        else:
            skip = False
        out.append(line)
    md = '\n'.join(out)
    md = re.sub(r'\^\[(?:[^\[\]]|\[[^\[\]]*\])*\]', '', md)
    return re.sub(r'\[\^[^\]\s]+\]', '', md)


def _prose(md: str) -> str:
    """分量を数える対象だけにする。コメント、`{#fig-…}` などの属性、リンク先
    （図のファイル名・URL）は組まれた本文に出ないので数えない（リンクの文字は残す）。"""
    md = strip_comments(md)
    md = re.sub(r'\{[#.][^}\n]*\}', '', md)
    md = re.sub(r'(!?\[[^\]\n]*\])\([^)\n]*\)', r'\1', md)
    return re.sub(r'!?\[([^\]\n]*)\]', r'\1', md)


def word_count(md: str) -> tuple[int, int]:
    """語数（表を除く / 含む）。日本語混じりでは目安。"""
    md = _prose(md)

    def wc(t: str) -> int:
        return len(re.sub(r'[*_>#`]', ' ', t).split())
    excl = wc('\n'.join(l for l in md.split('\n') if not l.strip().startswith('|')))
    return excl, wc(md)


def char_count(md: str) -> int:
    """日本語論文向け: 空白・改行・Markdown 記号を除いた文字数。"""
    return len(re.sub(r'[\s*_>#`|]', '', _prose(md)))


def read(path: Path) -> str:
    return path.read_text(encoding='utf-8')
