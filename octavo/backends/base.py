# -*- coding: utf-8 -*-
"""バックエンドの共通土台。

新しい出力形式を足すときは Backend を継承して backends/__init__.py の
REGISTRY に登録する。**共通の前処理はここに書かない**（それは md.py と build.py）。
ここに来るのは「その形式でしか意味を持たない書き方」だけ。
"""
from __future__ import annotations

import os
import re
from dataclasses import dataclass, field
from pathlib import Path

from .. import bib as bibmod
from .. import crossref as xref
from ..i18n import t, tag
from .. import tmpl


def relpath(target: Path, start: Path) -> str:
    return Path(os.path.relpath(target, start)).as_posix()


# --------------------------------------------------------------------------
# プロファイル: 同じ原稿を「論文」「A4プリント」「スライド」のどれとして
# 組むか。目次・節番号・要旨の扱いと、条件付きブロックの取捨を決める。
# --------------------------------------------------------------------------
PROFILES = {
    'paper':   {'toc': False, 'number_sections': False, 'abstract': True,
                'standalone_fragmentable': False},
    'handout': {'toc': True,  'number_sections': True,  'abstract': False,
                'standalone_fragmentable': True},
    'slides':  {'toc': False, 'number_sections': False, 'abstract': False,
                'standalone_fragmentable': True},
    'poster':  {'toc': False, 'number_sections': False, 'abstract': False,
                'standalone_fragmentable': True},
}


@dataclass
class Ctx:
    """1回の変換で持ち回す状態。"""
    cfg: object
    backend: 'Backend'
    out_dir: Path
    profile: str = 'paper'
    doc_name: str = 'body'
    appendix: bool = False
    meta: dict = field(default_factory=dict)
    entries: dict = field(default_factory=dict)      # .bib の中身（poscite 用）
    values: dict = field(default_factory=dict)       # 分析が出した数値（{{…}} 用）
    csl: Path | None = None
    report: list = field(default_factory=list)
    shift_headings: int = -1
    anonymous: bool = False                         # 匿名審査用に組むか
    counts: dict = field(default_factory=dict)      # 論文の1ページ目に出す分量（article.typ）
    appendix_apart: bool = False                    # 論文の付録を別の PDF に組むか
    has_inline_appendix: bool = False               # 原稿の中に `{.appendix}` の見出しがあるか
    # 相互参照: ラベル -> crossref.Item（この原稿と、付録／ほかの回の分も）。
    # local は、この出力の中で組版側が参照を張れるラベル（論文なら本文と付録）
    crossrefs: dict = field(default_factory=dict)
    crossref_local: set = field(default_factory=set)
    crossref_section: int | None = None             # 講義の回ごとのデッキの節番号
    # 回ごとのデッキが自分の `#` を持つとき、講義ノートでその回より前にある `#` の数
    # （デッキの節の数え始め。講義ノートと同じ番号にする）
    crossref_preset: int = 0
    # 回の区切り（`::: {.session}`）が原稿にあるか
    has_sessions: bool = False
    # 事例・論点などのブロックの中身（再掲・一覧用）: ラベル -> (クラス, 題, 本文)
    theorem_blocks: dict = field(default_factory=dict)
    math_macros: list = field(default_factory=list)  # 数式のマクロの定義（本文と付録から）
    # 講義ノートの回ごとのスライドで、1枚になる見出しの段（Markdown の `#` の数）。
    # None ならその出力の見出しから決める
    slide_level: int | None = None
    document: object = None                         # 組んでいる文書（config.Document）
    build_opts: dict = field(default_factory=dict)  # offline / citations / anonymous
    # ポスター: 紙の大きさ（mm）、マスの格子（列, 行）、行の高さの比（Backend.prepare が入れる）
    # 番号を決め打ちにするもの（ラベル -> 番号）。講義のデッキをプリントの番号に合わせる
    fixed_numbers: dict = field(default_factory=dict)
    # スライドの `::: notes` の文（置いた順。pdfpc.py が PDF の隣の .pdfpc に書く）
    speaker_notes: list = field(default_factory=list)
    poster_paper: tuple = (841, 1189)
    poster_grid: tuple = (2, 3)
    poster_rows: list = field(default_factory=lambda: [1, 1, 1])
    compile_error: str = ''                         # compile() の下ごしらえで失敗したとき

    # -- 素性 ---------------------------------------------------------------
    @property
    def standalone(self) -> bool:
        """完結した文書を出すか（main.tex / main.typ を使わないか）。"""
        if self.backend.always_standalone:
            return True
        return self.profile != 'paper'

    def profile_opt(self, key: str):
        """profile の既定を config が上書きできる。"""
        if key == 'number_sections':
            return self._number_sections()
        override = self.cfg.get(key, None)
        if override is not None and key == 'toc':
            return override
        doc = self.document
        if doc is not None and getattr(doc, 'derived', False) and self.profile == 'handout':
            # docs/<名前>/ の文書を組み込みの体裁で組むとき: 回でできている文書（講義
            # ノート）は目次あり・要旨は切り離さない。そうでない文書（ワーキングペーパー
            # など）は目次なし・要旨は本文の頭に
            if key == 'toc':
                return bool(doc.sessions)
            if key == 'abstract':
                return not doc.sessions
        return PROFILES[self.profile][key]

    def _number_sections(self) -> bool:
        """節番号を pandoc に振らせるか。

        LaTeX と Typst は組版側が勝手に振るので pandoc に頼まない。Word は
        誰も振らないので、論文・プリントでは pandoc に文字として入れてもらう
        （そうしないと「第2節」という言及の相手が消える）。スライドには振らない。
        """
        if self.backend.is_slides:
            return False
        override = self.cfg.get('number_sections')
        if override is not None:
            return override
        if not self.backend.numbers_itself:
            return False           # 番号は Markdown 段階で入れてある
        return PROFILES[self.profile]['number_sections']

    @property
    def keep_classes(self) -> set:
        """条件付きブロック（`::: {.slides-only}` 等）で「残す」印の集合。

        **出力形式で決める。**同じ講義ノートから A4 プリントとスライドの両方を
        作るとき、profile は 'handout' のまま動かないので、profile では
        出し分けられないため。

            beamer/typst-slides  slides (slide), screen, <形式名>
            typst-slides-handout slides (slide), <形式名>（配布用。screen は無い）
            latex/typst/docx     print, doc, <形式名>, <profile>
        """
        return keep_for(self.backend, self.profile, self.anonymous)

    @property
    def lang(self) -> str:
        return self.meta.get('lang_short') or self.cfg['lang']

    # -- パス ---------------------------------------------------------------
    def rel(self, p: Path) -> str:
        return relpath(p, self.out_dir)

    def figure_target(self, path: str) -> str:
        """原稿の図のパス（out_dir からの相対に直したもの）を、この形式の拡張子に。

        figure_dir（assets/figures/）の中の図だけ付け替える（ov_figure も Typst で描いた図も
        .pdf と .png の両方を書く。Typst・LaTeX は .pdf、Word は .png）。URL や、手で置いた
        figures/ の写真など、figure_dir の外の図はそのまま。
        """
        bare = path[1:-1] if path.startswith('<') else path
        if '://' in bare or bare.startswith(('data:', '#')):
            return path
        p = (self.out_dir / bare).resolve()
        if p.parent != Path(self.cfg['figure_dir']).resolve():
            return path
        target = p.with_suffix(self.backend.figure_ext(self.cfg))
        # 原稿の言語の版（ov_figure(p, "trend.en") が書く trend.en.pdf / .png）があればそれ。
        # 同じ図を日英の原稿で使い、図の中の文字だけ言語を変えるため
        own = target.with_name(f'{target.stem}.{self.lang}{target.suffix}')
        return self.rel(own if own.is_file() else target)

    def table_path(self, name: str, ext: str | None = None) -> Path:
        return self.cfg['table_dir'] / f'{name}{ext or self.backend.table_ext}'

    def numbering_mode(self) -> str:
        from ..config import numbering
        if not self.cfg['crossref_numbering'] and self.backend.is_slides \
                and not self.cfg['slides_numbering']:
            # 節の見出しに番号を出さないスライドで「図4.1」と出ても、4 が何か聞き手に分からない。
            # プリントも作る文書は、プリントの番号に合わせる（そちらは節ごと）
            from ..build import fixes_numbers
            if self.document is None or not fixes_numbers(self.document, self.backend):
                return 'document'
        return numbering(self.cfg['crossref_numbering'], self.profile)

    @property
    def first_section(self) -> int:
        """最初の節の番号（first_section）。論文は main.* が番号を持つので常に 1。"""
        return 1 if self.profile == 'paper' else int(self.cfg['first_section'])

    @property
    def section_start(self) -> int:
        """この出力で最初の `#` に振る番号（回ごとのデッキなら講義ノート全体での番号）。"""
        return self.crossref_preset + self.first_section

    @property
    def section_before(self) -> int | None:
        """最初の `#` より前の本文が属する節の番号（回ごとのデッキ）。なければ None。"""
        if self.crossref_section is not None:
            return self.crossref_section
        if self.crossref_preset:
            return self.crossref_preset + self.first_section - 1
        return None

    @property
    def envs(self) -> dict:
        """事例・論点などのブロック（crossref.theorem_envs）。"""
        return xref.theorem_envs(self.cfg, self.lang)

    @property
    def appendix_sections_break(self) -> bool:
        """回の区切りのある講義ノートの付録。本文は回ごとに改ページするが、付録には回がないので、
        章（`#`）ごとに新しいページから始める（`pagebreak: none` なら改ページしない）。"""
        return self.is_handout and self.has_sessions and self.cfg['pagebreak'] == 'session'

    @property
    def is_handout(self) -> bool:
        """完結した文書で、スライドでないもの（講義ノートの A4 プリント）。"""
        return self.standalone and not self.backend.is_slides and self.backend.handout_layout

    def template(self, rel: str) -> Path:
        """ひな型の実際のパス。プロジェクト・ユーザーの上書きがあればそちら（tmpl.py）。"""
        return tmpl.find(rel, self.cfg.root)

    def say(self, s: str) -> None:
        self.report.append(s)


class Backend:
    # -- 素性 ---------------------------------------------------------------
    name = 'base'
    label = 'base'                  # 表示名（英語で書き、表示時に t() を通す）
    pandoc_to = 'plain'
    ext = '.txt'
    table_ext = '.txt'
    default_figure_ext = '.png'
    min_pandoc = (2, 8)
    binary = False                # pandoc に直接ファイルを書かせるか
    always_standalone = False     # profile によらず完結した文書を出すか
    # 図表・式・節の番号を組版側が振るか（LaTeX/Typst は振る）。振らない形式（Word）は
    # Octavo が数えて、見出し・キャプション・式・参照に文字で入れる
    numbers_itself = True
    wants_abstract_file = False   # 要旨を別ファイルに書き出すか
    tidy_headings = True
    is_slides = False             # スライドか（条件付きブロックの 'slides' 印を持つ）
    keeps_notes = False           # `::: notes`（発表者ノート）を残すか
    notes_wrap: tuple | None = None   # 残すとき、div の代わりに囲むもの
    # main.tex / main.typ が匿名審査に対応しているかを見分ける目印（表示用）。
    anonymous_guard = ''
    # 手で書く体裁ファイルの名前（main.* 方式の形式だけ持つ）。**正本は原稿の隣**
    # （papers/<名前>/main.typ）に置き、組版のたびに out_dir へコピーする。build/ の中に
    # 手で書くファイルを置くと、生成物として消したときに体裁ごと消える。
    main_name = ''

    # -- 図の拡張子（config の figure_ext で上書きできる）-------------------
    def figure_ext(self, cfg) -> str:
        return cfg['figure_ext'].get(self.name) or self.default_figure_ext

    # -- pandoc ------------------------------------------------------------
    def input_extras(self) -> tuple:
        return ()

    def pandoc_args(self, ctx: Ctx) -> list:
        return ['-t', self.pandoc_to, '--wrap=preserve']

    # スライドが落とす `::: notes` の場所に置く目印（md.filter_divs の notes_mark）
    notes_mark: str | None = None

    def final_markdown(self, body: str, ctx: Ctx) -> str:
        """pandoc に渡す直前の本文。既定はそのまま。"""
        return body

    # -- 差し替え（Markdown 段階）---------------------------------------
    def fmt_figure(self, m: re.Match, label: str | None, ctx: Ctx, note: bool = False) -> str:
        """段落に1つだけの画像（crossref.IMAGE）。既定は画像リンクのまま pandoc に
        図にさせる（ラベルもキャプションの書式もそのまま渡る）。拡張子を形式に
        合わせ、幅の指定がなければ figure_width を足す。"""
        attr = (m.group('attr') or '').strip()
        if 'width=' not in attr:
            w = int(float(ctx.cfg['figure_width']) * 100)
            attr = f'{attr} width={w}%'.strip()
        path = ctx.figure_target(m.group('path'))
        ctx.say(f'{tag("figure")} {label or m.group("alt")[:30] or "-"} -> {path}')
        return f'![{m.group("alt")}]({path}{m.group("title") or ""}){{{attr}}}'

    def fmt_figure_note(self, part: str, kind: str, ctx: Ctx) -> str:
        """図・表の直後の `::: {.figure-note}` を図表と1つにまとめる。part は 'open'
        （図表の前に置く）| 'middle'（注の開きの行）| 'close'（注の閉じの行）。
        既定（Word）は小さい字の段落の書式（Figure Note）を当てるだけ。"""
        return {'open': '', 'middle': '::: {custom-style="Figure Note"}', 'close': ':::'}[part]

    def fmt_external_table(self, name: str, caption: str, label: str, ctx: Ctx) -> str:
        """分析が書いた表（か、手で作った tables/<名前>.csv から作った表）（tables/<名前>）を差し込む。既定は Markdown 版（.md）を
        本文の表として入れ、キャプションを付ける（Word はこれ）。"""
        p = ctx.table_path(name, '.md')     # Word など、.typ も .tex も読めない形式
        if not p.is_file():
            ctx.say(f'{tag("table")} ' + missing_table(ctx, p, name))
            return f'**[{name}.md ?]**\n\n: {caption} {{#{label}}}'
        ctx.say(f'{tag("table")} {label} -> {ctx.cfg.rel(p)}')
        return p.read_text(encoding='utf-8').strip() + f'\n\n: {caption} {{#{label}}}'

    def fmt_ref(self, item: 'xref.Item', short: bool, ctx: Ctx) -> str:
        """本文の `@fig-…`。既定は番号を文字で書く（組版側が番号を振らない形式）。"""
        return xref.text_of(item, ctx.lang, short)

    # スライドのうち、投影するもの（`.screen-only` を残す）。配布用のスライドは False
    on_screen = True
    # slides_bibliography が sheet / both のとき、参考文献だけの A4 の PDF を作るか（投影するスライド）
    makes_reference_sheet = False
    # 発表者のメモを PDF の隣の .pdfpc に書くか（投影するスライド）
    writes_pdfpc = False

    def includes_appendix(self, layout: str) -> bool:
        """体裁のファイル（main.*）が付録を実際に読み込んでいるか（コメント行は数えない）。

        読み込んでいれば本文と付録は1つの文書なので、互いの参照を組版側が張れる。
        そうでなければ（Word は本文と付録が別のファイル）番号を文字で書く。"""
        return False

    def splits_appendix(self, layout: str) -> bool:
        """体裁のファイルが、本文と付録を別々の PDF に組める作りか（Typst の article.typ）。"""
        return False

    def compiled_pdf(self, ctx: Ctx, path: Path) -> Path:
        """path を組んだときにできる PDF。"""
        return path.with_suffix('.pdf')

    def crossref_files(self, ctx: Ctx) -> list:
        """main.* 方式のとき out_dir に書く、番号と参照の体裁のファイル [(名前, 中身)]。"""
        return []

    def fmt_poscite(self, key: str, ctx: Ctx) -> str:
        """所有格引用。CSL に一本化しているので、著者名は .bib から自前で作り、
        年（と括弧・リンク）は citeproc の `[-@key]` に出させる。"""
        e = ctx.entries.get(key)
        lang = ctx.cfg['poscite_lang'] or ctx.lang
        if not e:
            ctx.say(f'{tag("warning")} ' + t('\\poscite{{{key}}}: no such key in the .bib', key=key))
            return f'[-@{key}]'
        who = bibmod.possessive(e, lang)
        return f'{who}[-@{key}]' if lang == 'ja' else f'{who} [-@{key}]'

    # -- 変換後 ------------------------------------------------------------
    def postprocess(self, text: str, ctx: Ctx) -> str:
        return re.sub(r'\n{3,}', '\n\n', text).strip() + '\n'

    # -- 回の区切り・事例などのブロック（Markdown 段階）--------------------------
    def fmt_session(self, attrs: dict, ctx: Ctx) -> str:
        """回の区切り（`::: {.session …}`）。既定は何も出さない。"""
        return ''

    def fmt_appendix_section(self, key: str, title: str, ctx: Ctx) -> str:
        """付録の章（`#`）の直前に入れるもの。key は切り出すときの印（{#id} か A, B, …）。"""
        return ''

    def fmt_appendix_start(self, ctx: Ctx) -> str:
        """`# 題 {.appendix}` の直前に入れるもの（ここから付録）。"""
        return ''

    places_bibliography = False    # 書誌の見出しと置き場所を本文に自分で書くか（ポスターのマス）
    handout_layout = True          # 単独で組むとき A4 ハンドアウトの体裁を使うか（ポスターは自前）
    # 「印の所だけ」を選べる出力: (設定の鍵, 印のクラス, 一緒に残すその出力向けの囲み)
    select_mark: tuple | None = None
    fixed_numbering = False        # プリントも作る文書なら、番号をプリントに合わせるか（Typst のデッキ）

    def prepare(self, ctx: Ctx) -> None:
        """前処理の前に1度呼ぶ（設定から形式ごとの値を読む）。既定は何もしない。"""

    def after_compile(self, ctx: Ctx, path: Path) -> None:
        """組版が通ったあとに1度呼ぶ（組んだものを調べて知らせる）。既定は何もしない。"""

    def prepare_source(self, ctx: Ctx, path: Path, text: str) -> str:
        """変換した中身を path に書く直前に1度呼ぶ。既定はそのまま。"""
        return text

    def watch_output(self, ctx: Ctx, path: Path) -> Path:
        """プレビューの常駐（typst watch）が書く PDF。組んだあとで PDF を書き換える形式
        （付録を別の PDF に分ける A4 プリント）は別の名前にする。既定は組んだ PDF と同じ。"""
        return self.compiled_pdf(ctx, path)

    def fmt_pagebreak(self, ctx: Ctx) -> str:
        """原稿の `\\newpage`。既定（Word）は改ページの段落。スライドは何もしない。"""
        if self.is_slides:
            return ''
        return '```{=openxml}\n<w:p><w:r><w:br w:type="page"/></w:r></w:p>\n```'

    def fmt_references_start(self, ctx: Ctx) -> str:
        """Octavo が書き足す「参考文献」の見出しの前に置くもの。既定はなし。"""
        return ''

    def fmt_theorem(self, env, item, title: str, body: str, ctx: Ctx) -> str:
        """事例・論点などのブロック。既定（Word）は番号を文字で書いた太字の頭を付け、
        ラベルを div の id にする（pandoc がブックマークにし、参照がそこへ飛ぶ）。
        段落のスタイルは Theorem（reference.docx で見た目を決められる）。"""
        head = env.word if item is None else xref.text_of(item, ctx.lang)
        ident = f'#{item.label} ' if item is not None and item.label else ''
        return (f'::: {{{ident}custom-style="Theorem"}}\n'
                + bold_head(head, title, body, ctx.lang) + '\n:::')

    def fmt_restate(self, env, item, title: str, body: str, ctx: Ctx,
                    short: bool = False) -> str:
        """再掲・一覧の1項目。既定（Word）は番号を文字で書く。"""
        head = xref.text_of(item, ctx.lang) if item is not None else env.word
        if short:
            tt = f'　{title}' if ctx.lang == 'ja' else f' {title}'
            return f'**{head}**{tt if title else ""}\n'
        return ('::: {custom-style="Theorem"}\n'
                + bold_head(head, title, body, ctx.lang) + '\n:::')

    def check(self, text: str, ctx: Ctx) -> None:
        pass

    def uses_anonymous_guard(self, text: str) -> bool:
        """main.tex / main.typ が匿名審査の切り替えを**実際に使っているか**。

        宣言（`\\newif\\ifanonymous`）やコメント行は数えない。数えると、
        雛型をそのまま使っているだけで「対応済み」と誤判定してしまう。
        """
        return False

    # -- main.tex / main.typ に渡すフラグ -----------------------------------
    def flags(self, ctx: Ctx) -> tuple | None:
        """(ファイル名, 中身) を返す。`main.tex` を持つ形式だけ実装する。

        タイトル部分は `main.tex` / `main.typ` が持っていて Octavo は触らない。だから
        匿名審査の切り替えは**フラグを1つ渡して向こうに判断させる**。
        `\\input{flags}` / `#import "flags.typ"` を書いておけば、
        `octavo build --anonymous` のたびに中身が入れ替わる。
        """
        return None

    # -- 投稿用にまとめ直す（octavo bundle）-----------------------------------
    def flatten_assets(self, text: str) -> tuple:
        """外部ファイルへの参照を**ファイル名だけ**にする。

        投稿システムは階層を持てないことが多いので、`../../assets/figures/fig1.pdf`
        のような相対パスを `fig1.pdf` に直し、参照しているパスの一覧を返す。
        呼び出し側（bundle.py）はそれを1つの場所に集める。

        (書き換えた本文, 参照していた相対パスの一覧) を返す。既定は何もしない。
        """
        return text, []

    # 出力名に入れる印。講義ノートの回ごとの出力は <文書>-<印>-<回>（slides / notes）、
    # 1本の文書は <文書><name_suffix>（台本だけ `-notes`）。同じ講義ノートから出る
    # A4 の配布資料（<文書>-<回>.pdf）・スライド・台本が同じ名前にならないように
    session_tag = ''
    name_suffix = ''

    def file_stem(self, name: str, part: str | None = None) -> str:
        """出力ファイルの名前（拡張子なし）。`part` は講義ノートの回の印。"""
        if part and self.session_tag and name.endswith('-' + part):
            return f'{name[:-len(part) - 1]}-{self.session_tag}-{part}'
        return name + self.name_suffix

    def out_name(self, ctx: Ctx) -> str:
        if ctx.standalone:
            return self.file_stem(ctx.doc_name, getattr(ctx.document, 'part', None)) + self.ext
        return ('appendix' if ctx.appendix else 'body') + self.ext

    def compile(self, ctx: Ctx, path: Path) -> list | None:
        return None

    def compile_main(self, ctx: Ctx) -> Path | None:
        """main.* 方式（paper profile）で `--compile` したとき組版するファイル。

        None なら組版しない。LaTeX は投稿先ごとに回し方（bibtex の有無など）が
        違うので main.tex 側に任せるが、`typst compile main.typ` は1通りしかない。
        """
        return None

    def next_step(self, ctx: Ctx) -> str:
        return ''

    def build_hint(self, ctx: Ctx) -> str:
        """組版しなかったビルドのあとに見せる「次は」。既定は next_step。"""
        return self.next_step(ctx)


def missing_table(ctx: Ctx, path: Path, name: str) -> str:
    """表のファイルがないときの一言（分析の表か、手で作る表か）。"""
    csv = ctx.cfg.rel(Path(ctx.cfg['table_src_dir']) / f'{name}.csv')
    return t('{path} is missing (octavo analysis run, or write {csv} and octavo build)',
             path=ctx.cfg.rel(path), csv=csv)


def bold_head(head: str, title: str, body: str, lang: str) -> str:
    """「**論点2.1**（題）　本文」— 最初の段落の頭に見出し語を付ける。"""
    tt = (f'（{title}）' if lang == 'ja' else f' ({title}).') if title else ''
    lead = f'**{head}**{tt}' + ('　' if lang == 'ja' else ' ')
    lines = body.split('\n')
    for i, ln in enumerate(lines):
        if ln.strip():
            if re.match(r'\s*(?:[-*+]|\d+[.)]|#|\||>|```|~~~|\$\$|:::)', ln):
                # 箇条書き・表・コードなどで始まるなら、頭は独立した段落に
                return lead.rstrip() + '\n\n' + body
            lines[i] = lead + ln.lstrip()
            return '\n'.join(lines)
    return lead.rstrip()


def keep_for(backend, profile: str, anonymous: bool = False) -> set:
    """`Ctx.keep_classes` の中身（`octavo documents --json` の `hidden` も使う）。"""
    b = backend.name
    # `slide` は `slides` の打ち間違いが多いので、同じ意味に受ける（`.slide-only`）
    keep = ({'slides', 'slide', b} | ({'screen'} if backend.on_screen else set())
            if backend.is_slides else {'print', 'doc', b, profile})
    # 出力の名前でも出し分けられる（`.pdf-only` `.word-only` `.script-only`）
    from ..config import OUTPUT_OF
    if b in OUTPUT_OF:
        keep.add(OUTPUT_OF[b])
    if anonymous:
        # `::: {.no-anonymous}` で囲んだ謝辞・自己紹介がこれで落ちる。
        # 新しい機構ではなく、既にある条件付きブロックに印を1つ足すだけ。
        keep.add('anonymous')
    return keep
