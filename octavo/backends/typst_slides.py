# -*- coding: utf-8 -*-
"""Typst スライド（学会報告・授業スライド）バックエンド。TeX が要らない。

**パッケージを使わない素の Typst** で組む。体裁は templates/slides/typst-slides.typ に
あり、Octavo はその前にタイトルなどの値（`#let octavo = (…)`）を、後ろに本文を
書いて完結した1つの .typ にする。アニメーション（段階表示）は持たない。

原稿の書き方は Beamer と同じ:

    ---
    title: 発表の題
    author: 著者名
    institute: 所属
    date: 2026-09-01
    ---

    # 第1部            <- 節の扉（「#」と「##」の両方があるとき）

    ## スライドの題     <- ここが1枚のスライドになる

    - 箇条書き

見出しが1段しかなければ、その見出しが1枚ずつのスライドになる。
`::: notes`（発表者ノート）は PDF に出す場所がないので落とす。
"""
from __future__ import annotations

import re
from pathlib import Path

from .base import Ctx
from ..i18n import t, tag
from .latex import check_assets, check_cjk
from ..md import EMPTY_SECTION
from .typst import TypstBackend, crossref_rules, font_expr, typst_escape

FOOTNOTE_REF = re.compile(r'\[\^[^\]]+\]')
META_KEYS = ('title', 'subtitle', 'author', 'institute', 'date')


class TypstSlidesBackend(TypstBackend):
    name = 'typst-slides'
    label = 'Typst slides'
    always_standalone = True
    is_slides = True
    session_tag = 'slides'
    makes_reference_sheet = True
    writes_pdfpc = True
    fixed_numbering = True
    select_mark = ('slides_select', 'on-slides', ('slides-only', 'only-slides', 'slide-only'))
    wants_abstract_file = False

    def pandoc_args(self, ctx: Ctx) -> list:
        # タイトルスライドとページの体裁は自前のテンプレートが持つので --standalone にしない
        return ['-t', self.writer(ctx), '--wrap=preserve',
                '--top-level-division=section']

    # -- 差し替え -----------------------------------------------------------
    figure_box = 'height: 1fr'      # 残りの高さいっぱい（台本は決め打ちの高さ）
    # 落とした `::: notes` の場所。台本（typst-notes）が、どのノートがスライドの何ページ目に
    # あったかをこれで引き、そのページの縮小画像の下にノートを置く
    notes_mark = '\n```{=typst}\n#metadata({i}) <octavo-note-at>\n```\n'

    def fmt_figure_note(self, part: str, kind: str, ctx: Ctx) -> str:
        if self.figure_box != 'height: 1fr':
            return super().fmt_figure_note(part, kind, ctx)
        if kind == 'tbl':
            # 表は縮めない（残りの高さを取ると、後ろの本文がスライドの下に押しやられる）
            raw = {'open': '#octavo-figure-group(size: 0.62em)[', 'middle': '][',
                   'close': ']'}[part]
        else:
            # スライドの図: 「使える高さ h を受け取る関数」として渡し、注の分を引いて収める
            raw = {'open': '#octavo-figure-group(size: 0.62em, h => [',
                   'middle': '])[', 'close': ']'}[part]
        return f'\n```{{=typst}}\n{raw}\n```\n'

    def fmt_figure(self, m: re.Match, label, ctx: Ctx, note: bool = False) -> str:
        """スライドの図は「枠に収まること」が最優先。残りの高さいっぱいに置く。

        キャプション（画像の alt）かラベルがあれば番号付きの図にする（プリントと
        同じ番号。原稿の @fig-… がこれを指す）。どちらもなければ画像だけ。
        """
        rel = ctx.figure_target(m.group('path'))
        # 題の脚注（`[^src]`）はスライドでは出さない（題は生の Typst の文字として組むため）
        cap = ' '.join(FOOTNOTE_REF.sub('', m.group('alt')).split())
        ctx.say(f'{tag("figure")} {label or cap[:30] or "-"} -> {rel}')
        tail = f' <{label}>' if label else ''
        if note and self.figure_box == 'height: 1fr':
            # 注つき: 高さ h は fmt_figure_note の open が渡す（注の分を引いた残り）
            if not cap and not label:
                return (f'\n```{{=typst}}\n#block(width: 100%, height: h, align(center + horizon,\n'
                        f'  image("{rel}", width: 100%, height: 100%, fit: "contain")))\n```\n')
            return ('\n```{=typst}\n#block(width: 100%, height: h, '
                    + fitted_figure(rel, cap, tail) + ')\n```\n')
        img = (f'block(width: 100%, {self.figure_box}, align(center + horizon,\n'
               f'  image("{rel}", width: 100%, height: 100%, fit: "contain")))')
        if not cap and not label:
            return f'\n```{{=typst}}\n#{img}\n```\n'
        if self.figure_box == 'height: 1fr':
            # キャプションつき: 残りの高さを箱で取り、キャプションの高さを測って引いた
            # 残りに画像を置く。図の中に 1fr の箱を入れると画像が残りを使い切り、
            # キャプションの分だけはみ出して、図ごと題のない次のページに送られる
            return ('\n```{=typst}\n#block(width: 100%, height: 1fr, '
                    + fitted_figure(rel, cap, tail) + ')\n```\n')
        return ('\n```{=typst}\n#figure(\n'
                f'  {img},\n  caption: [{typst_escape(cap)}],\n){tail}\n```\n')

    def prepare_source(self, ctx: Ctx, path, text: str) -> str:
        """前に見つけた「（続き）」の分け目を、組む前に入れておく（組んでから探し直さない）。"""
        from .. import prepare as prepmod
        cont = '（続き）' if ctx.lang == 'ja' else ' (cont.)'
        got = prepmod.rust_cuts('precut', {
            'typ': str(Path(path).resolve()), 'root': str(_root_path(self, ctx, path)),
            'cont': cont, 'text': text})
        if got is not None:                     # Rust の octavo（slidecuts.rs）。同じ結果
            ctx.precut = (set(got['used']), list(got['done']))
            return got['text']
        if not __import__('shutil').which('typst'):
            return text
        text, used, done = apply_remembered_cuts(path, self.root_arg(ctx), cont, text)
        ctx.precut = (used, done)
        return text

    def after_compile(self, ctx: Ctx, typ) -> None:
        """組んだあと、入りきらずに次のページへ送られた1枚を「題（続き）」の1枚に分けて
        組み直し、分けたこととまだ入りきらないものを知らせる。"""
        root = self.root_arg(ctx)
        cont = '（続き）' if ctx.lang == 'ja' else ' (cont.)'
        from .. import build
        from .. import prepare as prepmod
        pre = getattr(ctx, 'precut', None)
        # Rust の octavo があれば、組み込みの Typst で測って分ける（slidecuts.rs。同じ結果）
        got = prepmod.rust_cuts('cuts', {
            'typ': str(Path(typ).resolve()), 'root': str(_root_path(self, ctx, typ)),
            'cont': cont, 'pre': [sorted(pre[0]), list(pre[1])] if pre is not None else None,
            'compile_after': build.COMPILER is None})
        if got is not None:
            if got.get('written'):
                build.LAST_WRITE = __import__('time').monotonic()
            done = got['done']
            left = None if got['left'] is None else [tuple(x) for x in got['left']]
        else:
            done, left = continue_overflow(typ, root, cont, pre=pre,
                                           compile_after=build.COMPILER is None)
        for title in done:
            ctx.say(f'{tag("slides")} ' + t(
                'the slide "{title}" did not fit, so it goes on over a slide titled '
                '"{title}{cont}" (add a \\newslide to choose where it breaks)',
                title=title, cont=cont))
        if left is None:                        # 最後の形をまだ測っていない
            left = overflowing_slides(typ, root)
        for title, page, pages in left:
            if title:
                msg = t('the slide "{title}" (page {page}) did not fit and runs over {n} pages '
                        '— split it with \\newslide, or shorten it',
                        title=title, page=page, n=pages)
            else:
                msg = t('the untitled slide on page {page} did not fit and runs over {n} pages '
                        '— split it with \\newslide, or shorten it', page=page, n=pages)
            ctx.say(f'{tag("slides")} ' + msg)

    # -- 変換後 -------------------------------------------------------------
    def postprocess(self, typ: str, ctx: Ctx) -> str:
        body = super().postprocess(typ, ctx)
        levels = {heading_level(l) for l in body.split('\n')} - {None}
        if ctx.slide_level:
            # 講義ノートの回: 講義ノート全体で決めた段を、pandoc の出力の段に直す
            slide_level = max(1, ctx.slide_level + ctx.shift_headings)
        else:
            slide_level = 2 if {1, 2} <= levels else (min(levels) if levels else 1)
        if ctx.cfg['slides_section_slides']:
            body = body.replace(EMPTY_SECTION + '\n', '')      # 節の扉が出るので、題だけの1枚は要らない
        if slide_level >= 2:
            body = promote_sections_with_content(body, slide_level)
        # 図表・式の番号: 見出しが2段なら「#」の節ごと、講義の回のデッキならその回の
        # 番号（プリントと同じ「2.1」になる）、見出しが1段だけなら通し番号
        if ctx.crossref_section is not None:
            section = str(ctx.crossref_section)
        elif ctx.crossref_preset:
            # 区切りで分けた回のデッキ: 講義ノートの続きから「#」を数える
            section = 'auto'
        else:
            section = 'auto' if slide_level >= 2 else 'none'
        return (f'// octavo build --to {self.name} が作った。手で直さない。\n'
                + self.meta_block(ctx, slide_level) + '\n'
                + self.template(ctx).rstrip() + '\n\n'
                + crossref_rules(ctx, section) + '\n'
                + body
                # 最後のページの目印（台本がスライドのページ数を引く。見えないので
                # ページは増えない）
                + '\n\n#metadata(none) <octavo-deck-end>\n')

    def meta_block(self, ctx: Ctx, slide_level: int) -> str:
        cfg = ctx.cfg
        drop = set(cfg['anonymous_drop_meta'] or ()) if ctx.anonymous else set()
        sep = '、' if ctx.lang == 'ja' else ', '
        fields = []
        for k in META_KEYS:
            v = ctx.meta.get(k) if k not in drop else None
            if isinstance(v, (list, tuple)):
                v = sep.join(str(x) for x in v)
            fields.append(f'  {k}: ' + ('none' if v in (None, '') else
                                         f'[{_content_escape(str(v))}]'))
        num = cfg['slides_numbering']
        acc = cfg['slides_accent']
        fields += [f'  lang: "{ctx.lang}"',
                   f'  slide-level: {slide_level}',
                   f'  aspect: "{cfg["slides_aspect"]}"',
                   '  numbering: ' + (f'"{num}"' if num else 'none'),
                   '  section-slides: '
                   + ('true' if cfg['slides_section_slides'] else 'false'),
                   '  accent: ' + (f'rgb("{acc}")' if acc else 'none'),
                   '  running-header: '
                   + ('true' if cfg['slides_running_header'] else 'false'),
                   '  font: ' + font_expr(ctx.lang, 'sans', cfg['slides_font'])]
        return '#let octavo = (\n' + ',\n'.join(fields) + ',\n)\n'

    def template(self, ctx: Ctx) -> str:
        return ctx.template('slides/typst-slides.typ').read_text(encoding='utf-8')

    def check(self, typ: str, ctx: Ctx) -> None:
        check_assets(ctx, tables=[],
                     figures=re.findall(r'image\("[^"]*?/?([\w.-]+\.\w+)"', typ),
                     refs=re.findall(r'image\("([^"]+)"', typ))
        check_cjk(typ, ctx, '.typ',
                  t('the CJK font in slides_font must be installed '
                    '(check with: octavo doctor)'),
                  templates=[ctx.template('slides/typst-slides.typ'),
                             ctx.template('typst/crossref.typ')])
        m = re.search(r'slide-level: (\d)', typ)
        level = int(m.group(1)) if m else 1
        slides = sum(1 for l in typ.split('\n') if heading_level(l) == level)
        ctx.say(f'{tag("slides")} ' + t('{n} {n|slide|slides} (title and section slides not counted)',
                                         n=slides))


def _root_path(backend, ctx: Ctx, typ) -> Path:
    """Typst's --root (root_arg, relative to the deck's folder) as an absolute path."""
    return (Path(typ).resolve().parent / backend.root_arg(ctx)).resolve()


def fitted_figure(rel: str, cap: str, tail: str) -> str:
    """箱の残りの高さいっぱいの図（キャプションつき）。Typst の式。

    キャプションの高さは決め打ちにせず、同じキャプションの図（中身の高さ 0）をその幅で
    組んだ高さを測って引く。1行のキャプションに何行分も空けると、その分図が小さくなる。
    """
    c = typst_escape(cap)
    return ('layout(size => {\n'
            f'  let used = measure(figure(box(width: 100%, height: 0pt), caption: [{c}]),\n'
            '                     width: size.width).height\n'
            f'  [#figure(image("{rel}", width: 100%, height: size.height - used, fit: "contain"),\n'
            f'           caption: [{c}]){tail}]\n'
            '})')


def promote_sections_with_content(typ: str, slide_level: int = 2) -> str:
    """1枚より上の段の見出しの直後に本文があるなら、節の扉ではなく題のある1枚にする。

    中身のない節には、原稿の段階で見えない印を置いてある（md.mark_empty_sections）ので、題だけの1枚になる。
    `# 今日の狙い` の下にいきなり箇条書きがある原稿や、citeproc が足す
    「参考文献」の見出しがこれに当たる。扉にすると中身が題のない次の
    ページに流れてしまう。
    """
    lines = typ.split('\n')
    for i, line in enumerate(lines):
        lv = heading_level(line)
        if lv is None or lv >= slide_level:
            continue
        j = i + 1
        while j < len(lines) and (not lines[j].strip()
                                  or re.fullmatch(r'<[^<>\s]+>', lines[j].strip())):
            j += 1
        if j < len(lines) and heading_level(lines[j]) is None:
            promoted = ('=' * (slide_level - lv) + line if line.startswith('=')
                        else line.replace(f'#heading(level: {lv}',
                                          f'#heading(level: {slide_level}', 1))
            # 「#」は節としては数える（図表・事例の番号が節ごとに振り直され、講義ノートと
            # そろう）。番号を振らない見出し（citeproc の「参考文献」）と、「##」より深い
            # 見出しは数えない（番号が節ごとなのは「#」だけ）
            step = ('' if 'numbering: none' in line or lv != 1
                    else '#[#metadata(none) <octavo-section-step>]\n')
            # 走りヘッダには節として出す（1枚にしても、その下の1枚の左上は
            # この見出しのまま。でないと1つ上の段の題が出てしまう）
            m = re.match(r'=+ (.*?)(?:\s*<[^<>\s]+>)?\s*$', line)
            mark = (f'#metadata([{m.group(1)}]) <octavo-header-section>\n'
                    if m and m.group(1) else '')
            lines[i] = step + mark + promoted
    return '\n'.join(lines)


def heading_level(line: str) -> int | None:
    """pandoc の Typst 出力の見出しの深さ。見出しでなければ None。

    ふつうは `== 題`。番号を振らない見出し（citeproc の「参考文献」など）は
    `#heading(level: 1, numbering: none)[…]` で出てくる。
    """
    m = re.match(r'(=+) ', line) or re.match(r'#heading\(level: (\d+)', line)
    if not m:
        return None
    return len(m.group(1)) if m.group(1).startswith('=') else int(m.group(1))


def _content_escape(s: str) -> str:
    """`[…]` の中に置く文字列。角括弧も閉じないように逃がす。"""
    return typst_escape(s).replace('[', '\\[').replace(']', '\\]')


def plain_text(content) -> str:
    """`typst eval` が JSON にした content から、文字だけを取り出す。"""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return ''.join(plain_text(c) for c in content)
    if isinstance(content, dict):
        if content.get('func') == 'space':
            return ' '
        if 'text' in content and isinstance(content['text'], str):
            return content['text']
        return ''.join(plain_text(content[k]) for k in ('body', 'children', 'child')
                       if k in content)
    return ''


def overflowing_slides(typ, root: str) -> list:
    """[(題, 始まりのページ, ページ数)]。1枚の始まりの目印（<octavo-slide-start>）のページを並べ、
    次の始まり（最後ならデッキの終わりの目印 <octavo-deck-end>）まで2ページ以上ある
    ものを返す。読めなければ空。"""
    import json
    from .. import extract
    res = extract.resident_marks(typ, root, ['octavo-slide-start', 'octavo-deck-end'])
    if res is not None:
        got = {'starts': [{'page': m['page'], 'title': m['value']}
                          for m in res.get('octavo-slide-start') or []],
               'last': [m['page'] for m in res.get('octavo-deck-end') or []]}
    else:
        expr = ('(starts: query(<octavo-slide-start>).map(it => (page: it.location().page(), '
                'title: it.value)), last: query(<octavo-deck-end>).map(it => it.location().page()))')
        try:
            got = json.loads(extract._run(['typst', 'eval', expr, '--in', typ.name,
                                           '--root', root], typ.parent) or '{}')
        except Exception:                                    # 古い typst（eval がない）など
            return []
    starts = got.get('starts') or []
    ends = got.get('last') or []
    last = ends[-1] if ends else 0        # 終わりの目印がなければ最後の1枚は見ない
    out = []
    for i, s in enumerate(starts):
        end = starts[i + 1]['page'] - 1 if i + 1 < len(starts) else last
        if end > s['page']:
            out.append((plain_text(s.get('title')).strip(), s['page'], end - s['page'] + 1))
    return out


# ---------------------------------------------------------------- はみ出した1枚を分ける
# 1枚に入りきらない中身は、Typst が題のないページに送る。組み上がった .typ の、その1枚の
# 中のブロックの頭に目印を置いて組み直せば、どこでページが変わったかが分かるので、
# そこに `\newslide` と同じ「題（続き）」の見出しを入れて組み直す。はみ出していない
# スライドには何もしない（見た目は変わらない）。

MEASURE_MARK = '#metadata("{g}:{k}")<octavo-at>'
LIST_ITEM = re.compile(r'^([-+/] |\d+\. )')


def _depth_change(line: str) -> int:
    """その行で括弧がいくつ開いたまま残るか（エスケープと文字列の中は数えない）。

    ただし `\\(` は開きとして数える: pandoc は本文の `(` だけをエスケープし、対の `)` はそのまま
    書く（`\\(Un)principled`）。数えないと閉じすぎて、箱の中を箱の外と取り違える。"""
    s = re.sub(r'\\\(', '(', line)
    s = re.sub(r'\\.', '', s)
    s = re.sub(r'"(?:[^"\\]|\\.)*"', '', s)
    return sum(s.count(c) for c in '([{') - sum(s.count(c) for c in ')]}')


def _slide_heading(line: str, level: int):
    """1枚の題の見出しなら、その題（Typst のマークアップのまま）。でなければ None。"""
    m = re.match(r'^(=+) (.*?)\s*$', line)
    if m and len(m.group(1)) == level:
        return m.group(2)
    m = re.match(r'^#heading\(level: (\d+)[^)]*\)\[(.*)\]\s*$', line)
    if m and int(m.group(1)) == level:
        return m.group(2)
    return None


def _boundary(line: str, level: int) -> bool:
    """1枚の区切りになる行（見出し・題のない1枚）。"""
    if line.startswith('#octavo-untitled-slide()'):
        return True
    m = re.match(r'^(=+) ', line) or re.match(r'^#heading\(level: (\d+)', line)
    if not m:
        return False
    n = len(m.group(1)) if m.group(1).startswith('=') else int(m.group(1))
    return n <= level


def slide_groups(lines: list, level: int, start: int) -> list:
    """[(題の行, 題, [ブロックの頭の行])]。題のある1枚ごとに、括弧の外のブロックの頭。"""
    groups, cur, depth, prev_blank = [], None, 0, True
    for i in range(start, len(lines)):
        line = lines[i]
        if depth == 0 and _boundary(line, level):
            title = _slide_heading(line, level)
            cur = (i, title, []) if title is not None else None
            if cur:
                groups.append(cur)
            prev_blank = True
            depth += _depth_change(line)
            continue
        if cur is not None and depth == 0 and line.strip() and not line.startswith('<') \
                and (prev_blank or LIST_ITEM.match(line) or line.startswith('#')) \
                and not line.startswith('#metadata'):
            cur[2].append(i)
        depth = max(0, depth + _depth_change(line))
        prev_blank = not line.strip() or (line.startswith('<') and line.rstrip().endswith('>'))
    return groups


def _with_marks(lines: list, groups: list) -> str:
    out = list(lines)
    for g, (_, _, heads) in enumerate(groups):
        for k, i in enumerate(heads):
            mark = MEASURE_MARK.format(g=g, k=k)
            m = LIST_ITEM.match(out[i])
            out[i] = (m.group(1) + mark + out[i][m.end():]) if m else mark + out[i]
    return '\n'.join(out)


def _measure(typ, root: str, text: str) -> dict:
    """目印を置いた .typ のページ {(群, 番号): ページ}。読めなければ空。"""
    import json
    from .. import extract
    tmp = typ.with_name(typ.stem + '.octavo-measure.typ')
    tmp.write_text(text, encoding='utf-8')
    try:
        res = extract.resident_marks(tmp, root, ['octavo-at'])
        if res is not None:
            got = [{'v': m['value'], 'p': m['page']} for m in res.get('octavo-at') or []]
        else:
            out = extract._run(['typst', 'eval',
                                'query(<octavo-at>).map(it => (v: it.value, p: it.location().page()))',
                                '--in', tmp.name, '--root', root], typ.parent)
            got = json.loads(out or '[]')
    except Exception:
        return {}
    finally:
        tmp.unlink(missing_ok=True)
    pages = {}
    for it in got:
        g, k = str(it['v']).split(':')
        pages[(int(g), int(k))] = it['p']
    return pages


def _group_spans(lines: list, groups: list, end: int) -> list:
    """各1枚の (始まりの行, 終わりの次の行)。終わり = 次の1枚の題の行（最後なら本文の終わり）。"""
    out = []
    for g, (i, _, _) in enumerate(groups):
        out.append((i, groups[g + 1][0] if g + 1 < len(groups) else end))
    return out


_FILE_REF = re.compile(r'"([^"\n]+\.(?:png|jpe?g|gif|svg|webp|pdf|typ|csv|json|yaml|toml|txt|bib))"')


# 分け目の選び方の版。分け目は「何番目の候補か」で覚えるので、候補の選び方を変えたら上げる
# （前の版で覚えた分け目は使わず、探し直す）
CUT_RULES = '2'


def _cut_key(head: str, chunk: list, base, root: str) -> str:
    """1枚の分け目を覚えておくときの鍵: 前置き（体裁・設定）・その1枚の中身・その中で
    読むファイルの大きさと時刻。どれかが変われば、覚えた分け目は使わない。"""
    import hashlib
    import os
    h = hashlib.sha256()
    h.update(CUT_RULES.encode('utf-8') + b'\0')
    h.update(head.encode('utf-8'))
    h.update(b'\0')
    text = '\n'.join(chunk)
    h.update(text.encode('utf-8'))
    for ref in sorted(set(_FILE_REF.findall(text))):
        # root is Typst's --root as given, relative to the deck's folder
        p = (base / root / ref.lstrip('/')) if ref.startswith('/') else (base / ref)
        try:
            st = os.stat(p)
            h.update(f'\0{ref}\0{st.st_size}\0{st.st_mtime_ns}'.encode('utf-8'))
        except OSError:
            h.update(f'\0{ref}\0-'.encode('utf-8'))
    return h.hexdigest()


def _cut(lines: list, at: int, level: int, base: str, cont: str) -> list:
    cand = list(lines)
    cand[at:at] = ['', f'#heading(level: {level}, numbering: none)[{base}{cont}]', '']
    return cand


def _apply_cuts(lines: list, level: int, start: int, cont: str, cuts: dict, key_of) -> tuple:
    """覚えておいた分け目を入れる。(行, 使った鍵の集まり, 分けた題の並び)。分けてできた
    続きの1枚にも、覚えた分け目があれば続けて入れる。"""
    used, done = set(), []
    for _ in range(200):
        groups = slide_groups(lines, level, start)
        spans = _group_spans(lines, groups, len(lines))
        hit = None
        for g, (i, title, heads) in enumerate(groups):
            key = key_of(lines[spans[g][0]:spans[g][1]])
            k = cuts.get(key)
            if key in used or not isinstance(k, int) or not 1 <= k < len(heads):
                continue
            hit = (key, title, heads[k])
            break
        if hit is None:
            break
        key, title, at = hit
        used.add(key)
        base = title[:-len(cont)] if title.endswith(cont) else title
        lines = _cut(lines, at, level, base, cont)
        if _plain_title(base) not in done:
            done.append(_plain_title(base))
    return lines, used, done


def continue_overflow(typ, root: str, cont: str, rounds: int = 30, pre=None,
                      compile_after: bool = True) -> tuple:
    """入りきらない題のある1枚を「題（続き）」の1枚に分けて組み直す。
    (分けた題の並び, 組み終わりの形でまだ入りきらない1枚 [(題, ページ, ページ数)]
    — 測っていなければ None)。

    分け目の候補は、題のページより後に始まる最初のブロックの前。その前のブロックが
    途中でページをまたいでいる（入れ子の項目だけが次のページに出たなど）と、分けても
    元の1枚がはみ出したままなので、実際に組んで確かめ、はみ出すなら分け目を1つずつ
    前に動かす。続きの1枚がまた入りきらなければ、次の回でそれを分ける。.typ と PDF を
    書き換える。どのブロックの前で分けても入りきらない1枚（長い段落1つだけなど）は
    分けずに残す（知らせるのは呼ぶ側）。

    分け目を探すには何度も組み直すので、見つけた分け目は 1枚の中身ごとに
    `<名前>.octavo-cuts.json` に覚えておき、次に組むときは同じ中身の1枚にそのまま入れる
    （プレビューで保存するたびに同じ分け目を探し直さない）。入れたあとも確かめるので、
    新しくはみ出した1枚はいつもどおり分ける。pre は組む前に入れた分 (使った鍵, 分けた題)
    （prepare_source）。compile_after が偽なら、書き換えた .typ を組み直さない（typst watch が組む）。
    """
    import json
    from .. import typstexec
    if not typstexec.available():
        return [], None
    text = typ.read_text(encoding='utf-8')
    parsed = _parse_deck(typ, root, text)
    if parsed is None:
        return [], None
    level, start, cuts, key_of = parsed
    memo = _memo_path(typ)
    if pre is not None:                 # 組む前に入れてある（prepare_source）
        used, done = set(pre[0]), list(pre[1])
        changed = False
    else:
        lines, used, done = _apply_cuts(text.split('\n'), level, start, cont, cuts, key_of)
        changed = bool(used)
        text = '\n'.join(lines)
    keep = {k: cuts[k] for k in used if k in cuts}
    given_up = set()
    left = None
    for _ in range(rounds):
        now = overflowing_slides_text(typ, root, text)       # いまの text の形で
        left = now
        over = {page for t_, page, _n in now if t_} - given_up
        if not over:
            break
        left = None
        lines = text.split('\n')
        groups = slide_groups(lines, level, start)
        pages = _measure(typ, root, _with_marks(lines, groups))
        if not pages:
            break
        spans = _group_spans(lines, groups, len(lines))
        # はみ出している1枚（始まりのページで見分ける）のうち、最初のもの。前に
        # 「どこで分けても入りきらない」と分かった中身の1枚は探し直さない
        target = None
        for g, (_, title, heads) in enumerate(groups):
            if len(heads) >= 2 and pages.get((g, 0)) in over:
                key = key_of(lines[spans[g][0]:spans[g][1]])
                if cuts.get(key) == 0:
                    keep[key] = 0
                    given_up.add(pages[(g, 0)])
                    continue
                target = (g, title, heads)
                break
        if target is None:
            left = now                          # text は測ったときのまま
            break
        g, title, heads = target
        p0 = pages[(g, 0)]
        later = [k for k in range(1, len(heads)) if pages.get((g, k), p0) > p0]
        k = later[0] if later else len(heads) - 1
        base = title[:-len(cont)] if title.endswith(cont) else title
        cut = None
        while k >= 1:
            cand_text = '\n'.join(_cut(lines, heads[k], level, base, cont))
            still = {page for _t, page, _n in overflowing_slides_text(typ, root, cand_text)}
            if p0 not in still:
                cut = cand_text
                break
            k -= 1
        span = spans[g]
        if cut is None:
            given_up.add(p0)                 # どこで分けても入りきらない
            keep[key_of(lines[span[0]:span[1]])] = 0
            continue
        keep[key_of(lines[span[0]:span[1]])] = k
        text = cut
        changed = True
        if _plain_title(base) not in done:
            done.append(_plain_title(base))
    try:
        if keep:
            memo.write_text(json.dumps(keep, indent=0, sort_keys=True), encoding='utf-8')
        else:
            memo.unlink(missing_ok=True)
    except OSError:
        pass
    if changed:
        from ..build import put_text
        put_text(typ, text)             # 1回で置き換える（常駐の typst watch に書きかけを読ませない）
        if compile_after:               # プレビューの常駐なら、typst watch が組み直す
            from .. import typstexec
            typstexec.run(['typst', 'compile', '--root', root, typ.name], typ.parent)
    return done, left


def _memo_path(typ):
    return typ.with_name(typ.stem + '.octavo-cuts.json')


def _parse_deck(typ, root: str, text: str):
    """(1枚の段, 本文の始まりの行, 覚えた分け目, 鍵を作る関数)。デッキでなければ None。"""
    import json
    m = re.search(r'slide-level: (\d+)', text)
    body = text.rfind('#show: octavo-crossref-rules')
    if not m or body < 0:
        return None
    level = int(m.group(1))
    start = text.count('\n', 0, body) + 1
    head = '\n'.join(text.split('\n')[:start])
    try:
        cuts = json.loads(_memo_path(typ).read_text(encoding='utf-8'))
        cuts = cuts if isinstance(cuts, dict) else {}
    except (OSError, ValueError):
        cuts = {}

    def key_of(chunk):
        return _cut_key(head, chunk, typ.parent, root)

    return level, start, cuts, key_of


def apply_remembered_cuts(typ, root: str, cont: str, text: str) -> tuple:
    """まだ書いていないデッキの中身 text に、覚えた分け目を入れる。(中身, 使った鍵, 分けた題)。"""
    parsed = _parse_deck(typ, root, text)
    if parsed is None:
        return text, set(), []
    level, start, cuts, key_of = parsed
    if not cuts:
        return text, set(), []
    lines, used, done = _apply_cuts(text.split('\n'), level, start, cont, cuts, key_of)
    return '\n'.join(lines), used, done


def _plain_title(markup: str) -> str:
    """Typst のマークアップの題から、目で読む文字だけ（知らせる文に使う）。"""
    s = re.sub(r'\\(.)', r'\1', markup)
    return re.sub(r'#[a-z-]+\([^)]*\)', '', s).strip()


def overflowing_slides_text(typ, root: str, text: str) -> list:
    """overflowing_slides を、まだ書き出していない .typ の中身で。"""
    tmp = typ.with_name(typ.stem + '.octavo-measure.typ')
    tmp.write_text(text, encoding='utf-8')
    try:
        return overflowing_slides(tmp, root)
    finally:
        tmp.unlink(missing_ok=True)
