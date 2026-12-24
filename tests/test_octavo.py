# -*- coding: utf-8 -*-
"""octavo の単体テスト。

    python3 -m unittest discover -s tests -v
    あるいは  python3 tests/test_octavo.py

pandoc が要るテストは、なければ自動で飛ばす。CSL 引用（pandoc 2.11 以上）が
ない環境でも通るように、変換のテストは --no-citations 相当で実行する。
"""
from __future__ import annotations

import ast
import argparse
import contextlib
import difflib
import gzip
import hashlib
import importlib.util
import io
import json
import os
import platform
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
import tomllib
import time
import unittest
import unittest.mock
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 開発者自身の ~/.config/octavo/templates（ひな型の上書き）をテストに効かせない。
# 上書きを見るテストは、それぞれ XDG_CONFIG_HOME を自分の一時フォルダに向ける。
os.environ['XDG_CONFIG_HOME'] = tempfile.mkdtemp(prefix='octavo-test-config-')
# データのハッシュ値の控えなどを、開発者自身の ~/.cache/octavo に書かない
os.environ['XDG_CACHE_HOME'] = tempfile.mkdtemp(prefix='octavo-test-cache-')
# Priorwork・Refolio と共通の設定ファイル（~/.config/refolio/env）も、開発者自身のものを読まない
os.environ['REFOLIO_CONFIG'] = str(Path(tempfile.mkdtemp(prefix='octavo-test-shared-')) / 'env')
# 組むたびにフォントを取りに行かない（取得そのものは FontFetch が偽の octavo で確かめる）
os.environ['OCTAVO_FONTS_FETCH'] = 'off'
sys.path.insert(0, str(ROOT))

import octavo                                                        # noqa: E402
from octavo import (analysis, audit, bib, build, bundle, check, theorems, translate,      # noqa: E402
                      config, crossref, csl, dataset, doctor, envsetup, lint, md,
                      pandocrun, paths, review, scaffold, selftest, syntax, tmpl, values)
from octavo import backends as be                                    # noqa: E402
from octavo.backends.base import Ctx                                 # noqa: E402


def ded(s: str) -> str:
    return textwrap.dedent(s).lstrip('\n')


def make_project(dest: Path, docs=(('paper', 'paper'),), lang: str = 'ja',
                 example: bool = True, analysis: bool = True, legacy: bool = True,
                 **kw) -> Path:
    """octavo init のあと octavo new で分析と原稿を足す（テストで使うプロジェクト）。

    既定では見本（分析・仮の値・仮の図表・書誌・原稿の例・論文の付録）で作る。
    `init --example` と同じ中身だが、見本の論文（example-paper）は足さない
    （文書の数や名前を見るテストがあるため）。example=False なら骨組みだけ、
    analysis=False なら分析も足さない（init の既定と同じ）。

    legacy=True（既定）は前からの置き場所（papers/<名前>/paper.md・slides/・lectures/）の
    プロジェクト: 設定から docs/*/ の行を抜いてから足す。多くのテストがこの形で書いて
    あり、前からのプロジェクトが同じに動くことの確かめにもなっている。
    legacy=False は今の init のまま（docs/<名前>/<名前>.md）。
    """
    scaffold.init(dest, lang=lang, quiet=True, **kw)
    cfg = dest / 'octavo.toml'
    if legacy:
        text = cfg.read_text(encoding='utf-8')
        text = text.replace('[documents.docs]\nsrc = "docs/*/"\n', '')
        # 前からのプロジェクトは書誌がルートの literature.bib
        text = text.replace('bib_file = "literature/literature.bib"', 'bib_file = "literature.bib"')
        cfg.write_text(text, encoding='utf-8')
        if (dest / 'literature/literature.bib').is_file():
            (dest / 'literature/literature.bib').replace(dest / 'literature.bib')
            (dest / 'literature').rmdir()
    if analysis:
        scaffold.new(cfg, 'analysis', 'analysis', quiet=True, example=example)
    for kind, name in docs:
        scaffold.new(cfg, kind, name, quiet=True, example=example,
                     appendix=example and kind == 'paper')
    return dest


def add_config(path: Path, **values) -> Path:
    """octavo.toml の最上位に値を足す（表より前に書く。TOML の決まり）。"""
    from octavo import tomlio
    lines = ''.join(f'{k} = {tomlio.value(v)}\n' for k, v in values.items())
    path.write_text(lines + path.read_text(encoding='utf-8'), encoding='utf-8')
    return path


def write_config(folder: Path, text: str, encoding: str = 'utf-8') -> Path:
    """`CONFIG = {…}`（Python の値の書き方）を octavo.toml にして書く。テストを短く書くため。"""
    from octavo import tomlio
    values = ast.literal_eval(text.split('=', 1)[1].strip())
    path = Path(folder) / 'octavo.toml'
    path.write_text(tomlio.dumps(values), encoding=encoding)
    return path


ALL_KINDS = (('paper', 'paper'), ('slides', 'slides'), ('lecture', '講義'))

# テストで使う架空の著者名。ひな型は '著者名' という placeholder しか持たないので、
# 名前の突き合わせを試すところはここから取る。
AUTHOR = '佐藤 花子'


def contextlib_redirect():
    """わざと失敗させるときのエラー表示を黙らせる。"""
    import contextlib
    import io
    return contextlib.redirect_stderr(io.StringIO())
PAPER_MD = 'papers/paper/paper.md'

HAVE_PANDOC = shutil.which('pandoc') is not None
HAVE_QUARTO = shutil.which('quarto') is not None
HAVE_R = shutil.which('Rscript') is not None


# =====================================================================
class FrontMatter(unittest.TestCase):
    def test_scalars_and_lists(self):
        meta, body = md.split_front_matter(ded('''
            ---
            title: "論文の題: 副題つき"
            author:
              - 佐藤 花子
              - 共著 太郎
            date: 2026-08-11
            keywords: [a, b, c]
            ---

            本文。
        '''))
        self.assertEqual(meta['title'], '論文の題: 副題つき')
        self.assertEqual(meta['author'], ['佐藤 花子', '共著 太郎'])
        self.assertEqual(meta['keywords'], ['a', 'b', 'c'])
        self.assertEqual(body.strip(), '本文。')

    def test_no_front_matter(self):
        meta, body = md.split_front_matter('# 見出し\n')
        self.assertEqual(meta, {})
        self.assertEqual(body, '# 見出し\n')

    def test_yaml_block_quotes_when_needed(self):
        out = md.to_yaml_block({'title': 'A: B', 'author': ['x', 'y']})
        self.assertIn('title: "A: B"', out)
        self.assertIn('  - x', out)
        self.assertTrue(out.startswith('---'))


# =====================================================================
class Structure(unittest.TestCase):
    def test_split_abstract_with_wordcount(self):
        ab, rest = md.split_abstract(ded('''
            ## Abstract

            要旨の中身。

            *Word count: 120 words*

            ## 1. はじめに
        '''))
        self.assertEqual(ab, '要旨の中身。')
        self.assertNotIn('要旨の中身', rest)
        self.assertIn('はじめに', rest)

    def test_split_abstract_japanese_heading(self):
        ab, rest = md.split_abstract('## 要旨\n\n本文の要旨。\n\n## 1. はじめに\n')
        self.assertEqual(ab, '本文の要旨。')

    def test_an_empty_abstract_does_not_swallow_the_next_section(self):
        # 書き始めの原稿（見出しだけ）。次の節が要旨に移ると本文の番号がずれる
        text = '## Abstract\n\n## はじめに {#sec-intro}\n\n## 分析 {#sec-analysis}\n'
        ab, rest = md.split_abstract(text)
        self.assertEqual(ab, '')
        self.assertEqual(rest, '## はじめに {#sec-intro}\n\n## 分析 {#sec-analysis}\n')
        # 字数の行がずっと後ろにあっても、見出しをまたいで取らない
        ab, rest = md.split_abstract('## Abstract\n\n## はじめに\n\n本文\n\n*Word count: 10*\n')
        self.assertEqual(ab, '')
        self.assertIn('## はじめに', rest)

    def test_drop_references(self):
        out = md.drop_references('本文\n\n## 参考文献\n\n山田 2020\n')
        self.assertNotIn('山田 2020', out)
        self.assertIn('本文', out)

    def test_drop_references_only_at_heading(self):
        # 本文中に「参考文献」という語が出てきても落とさない
        out = md.drop_references('参考文献の整理について論じる。\n')
        self.assertIn('論じる', out)

    def test_strip_title_block(self):
        # `# 題` が1つだけで、あとに `##` の節が続くなら、それは題
        out = md.strip_title_block('# 題\n\n著者\n\n## はじめに\n\n本文\n')
        self.assertTrue(out.startswith('## はじめに'))

    def test_strip_title_block_keeps_top_level_sections(self):
        # `#` を節に使う原稿（`#` が2つ以上）は最初の見出しから
        src = '前置き\n\n# はじめに\n\n## 用語\n\n# 分析\n'
        self.assertTrue(md.strip_title_block(src).startswith('# はじめに'))

    def test_tidy_drops_rules_and_notes_but_not_headings(self):
        out = md.tidy_headings('## 分析 {#sec-analysis}\n\n---\n\n*(Typst では…)*\n\n本文\n')
        self.assertIn('## 分析 {#sec-analysis}', out)
        self.assertNotIn('---', out)
        self.assertNotIn('Typst では', out)


# =====================================================================
class ConditionalDivs(unittest.TestCase):
    def test_hidden_spans_are_the_source_lines_filter_divs_drops(self):
        # The preview does not search the PDF for text these lines hold (it is not there)
        src = ded('''
            ---
            title: x
            ---
            共通。

            ::: {.slides-only}
            スライド。
            ::: {.no-slides}
            中の囲みは外側と一緒に。
            :::
            :::

            ```
            ::: {.slides-only}
            コードの中は囲みではない。
            ```

            ::: notes
            ノート。
            :::

            - 項目
              ::: {.pdf-only}
              字下げされた囲み。
              :::

            ::: {.handout-only}
            閉じない。''')
        handout = {'print', 'doc', 'typst', 'handout', 'pdf'}
        self.assertEqual(md.hidden_spans(src, handout), [(6, 11), (18, 20)])
        self.assertEqual(md.hidden_spans(src, handout, keep_notes=True), [(6, 11)])
        print_only = {'print', 'doc', 'latex', 'paper', 'tex'}      # handout-only, never closed
        self.assertEqual(md.hidden_spans(src, print_only)[-1], (27, 28))
        deck = {'slides', 'slide', 'typst-slides', 'screen'}
        self.assertEqual(md.hidden_spans(src, deck), [(8, 10), (18, 20), (23, 25), (27, 28)])
        # the lines that remain are what filter_divs keeps
        kept = md.filter_divs(src, handout)
        for a, b in md.hidden_spans(src, handout):
            for line in src.split('\n')[a - 1:b]:
                if line.strip() and not line.strip().startswith(':::'):
                    self.assertNotIn(line.strip(), kept)

    SRC = ded('''
        共通の文。

        ::: {.slides-only}
        スライド専用。
        :::

        ::: {.handout-only}
        プリント専用。
        :::

        ::: {.no-web}
        ウェブ以外。
        :::

        ::: {.warning}
        ふつうの div。
        :::

        ::: notes
        発表者ノート。
        :::
    ''')

    def test_slides(self):
        out = md.filter_divs(self.SRC, {'slides', 'screen', 'beamer'}, keep_notes=True)
        self.assertIn('スライド専用', out)
        self.assertNotIn('プリント専用', out)
        self.assertIn('ウェブ以外', out)
        self.assertIn('発表者ノート', out)
        self.assertIn('::: notes', out)
        self.assertIn('::: {.warning}', out)          # 印のない div は囲みも残す
        self.assertNotIn('slides-only', out)          # 条件付きの囲みは外す

    def test_print(self):
        out = md.filter_divs(self.SRC, {'print', 'doc', 'latex', 'handout'})
        self.assertNotIn('スライド専用', out)
        self.assertIn('プリント専用', out)
        self.assertIn('ウェブ以外', out)
        self.assertNotIn('発表者ノート', out)

    def test_only_prefix_spelling(self):
        out = md.filter_divs('::: {.only-slides}\nX\n:::\n', {'slides'})
        self.assertIn('X', out)
        out = md.filter_divs('::: {.only-slides}\nX\n:::\n', {'print'})
        self.assertNotIn('X', out)

    def test_nested(self):
        src = ded('''
            ::: {.handout-only}
            外。
            ::: {.warning}
            中。
            :::
            :::
            後ろ。
        ''')
        out = md.filter_divs(src, {'slides'})
        self.assertNotIn('外。', out)
        self.assertNotIn('中。', out)
        self.assertIn('後ろ。', out)
        out = md.filter_divs(src, {'handout'})
        self.assertIn('外。', out)
        self.assertIn('中。', out)
        self.assertIn('::: {.warning}', out)


# =====================================================================
class TheoremBlocks(unittest.TestCase):
    """事例・論点などのブロック: 番号・参照・再掲・一覧。pandoc は呼ばない。"""

    SRC = ded("""
        # ガイダンス

        本文では @question-why と [-@case-civil] を指す。

        ::: nb
        私語は禁止する。
        :::

        # 公務員とは

        ::: {.case #case-civil}
        公務員は少ない。
        :::

        ::: {.question #question-why title="なぜか"}
        なぜ政府か。
        :::

        ::: {.list-of .question}
        :::
        """)

    def test_blocks_share_a_counter_and_reset_per_section(self):
        items = {it.label: it for it in crossref.number(self.SRC).items if it.label}
        self.assertEqual(items['case-civil'].number, '2.1')
        self.assertEqual(items['question-why'].number, '2.2')
        self.assertEqual(items['question-why'].word, '論点')
        self.assertEqual(items['question-why'].title, 'なぜか')

    def test_the_list_is_not_counted_as_a_block(self):
        kinds = [it.kind for it in crossref.number(self.SRC).items]
        self.assertEqual(kinds.count('question'), 1)

    def test_first_section_zero(self):
        items = {it.label or it.number: it for it in crossref.number(self.SRC, start=0).items}
        self.assertEqual(items['case-civil'].number, '1.1')
        secs = [it.number for it in crossref.number(self.SRC, start=0).items if it.kind == 'sec']
        self.assertEqual(secs, ['0', '1'])

    def test_references_to_blocks_are_not_citations(self):
        self.assertEqual(md.cited_keys(self.SRC), set())

    def test_config_adds_and_renames_kinds(self):
        cfg = {'lang': 'ja', 'theorem_envs': {'case': '事例その', 'claim': {
            'name': {'ja': '主張', 'en': 'Claim'}, 'counter': 'case'}, 'hint': {
            'name': 'ヒント', 'numbered': False}}}
        envs = crossref.theorem_envs(cfg)
        self.assertEqual(envs['case'].word, '事例その')
        self.assertEqual(envs['claim'].counter, 'case')
        self.assertIsNone(envs['hint'].counter)
        self.assertIn('claim', crossref.kinds_of(envs))
        self.assertNotIn('hint', crossref.kinds_of(envs))

    def test_restate_and_list_are_expanded_from_the_whole_document(self):
        envs = crossref.theorem_envs({'lang': 'ja', 'theorem_envs': {}})
        blocks = theorems.collect([(self.SRC, False)], envs, 'section')
        self.assertEqual([b.label for b in blocks], [None, 'case-civil', 'question-why'])
        out = theorems.expand('::: {.restate #question-why}\n:::\n', blocks, envs)
        self.assertIn('octavo-restated n=2', out)
        self.assertIn('なぜ政府か。', out)
        report = []
        theorems.expand('::: {.restate #question-nothing}\n:::\n', blocks, envs, report)
        self.assertIn('question-nothing', report[0])

    def test_labels_inside_a_copy_are_dropped(self):
        envs = crossref.theorem_envs({'lang': 'ja', 'theorem_envs': {}})
        src = '# A\n\n::: {.case #case-x}\n![図](a.png){#fig-a}\n:::\n\n::: {.restate #case-x}\n:::\n'
        out = theorems.expand(src, theorems.collect([(src, False)], envs, 'section'), envs)
        self.assertEqual(out.count('#fig-a'), 1)


class TheoremBlocksBuilt(unittest.TestCase):
    """組んだ出力（Typst の A4 プリント・LaTeX・Word）。"""

    BODY = ded("""
        ---
        title: 講義
        first_section: 0
        ---

        # ガイダンス

        @question-why を見る。

        ::: {.session #first title="第1回" date="2026-10-08"}
        :::

        # 公務員とは

        ::: {.question #question-why title="なぜか"}
        なぜ政府か。
        :::

        ::: nb
        注意の本文。
        :::

        # 論点集 {.appendix}

        ::: {.restate #question-why}
        :::
        """)

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('lecture', 'notes'),), example=False, analysis=False)
        (self.d / 'p/lectures/notes.md').write_text(self.BODY, encoding='utf-8')
        self.cfg = config.load(self.d / 'p/octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def out(self, target: str, doc: str = 'notes') -> str:
        r = build.build_one(self.cfg, self.cfg.document(doc), target,
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        return r.outputs[0].read_text(encoding='utf-8') if target != 'docx' else ''

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_typst_handout(self):
        typ = self.out('typst')
        self.assertIn('first-section: 0', typ)
        self.assertIn('#octavo-theorem("case", [論点], lang: "ja", title: [なぜか])[', typ)
        self.assertIn('] <question-why>', typ)
        self.assertIn('numbered: false', typ)                  # 注意
        self.assertIn('#octavo-session("first", title: "第1回")', typ)
        self.assertIn('#show: octavo-appendix', typ)
        self.assertIn('#octavo-restate(word: [論点], lang: "ja", target: <question-why>, '
                      'number: "1.1"', typ)
        # 区切りがあるので `#` ごとの改ページはしない（区切りで必ず改ページ）
        self.assertIn('pagebreak: none', typ)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_latex_handout(self):
        tex = self.out('latex')
        self.assertIn('\\begin{question}[なぜか]\\label{question-why}', tex)
        self.assertIn('\\newtheorem{question}[case]{論点}', tex)
        self.assertIn('\\setcounter{section}{-1}', tex)
        self.assertIn('\\appendix', tex)
        self.assertIn('論点\\ref{question-why}', tex)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_it_compiles_and_the_numbers_come_out(self):
        r = build.build_one(self.cfg, self.cfg.document('notes'), 'typst',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(r.compiled), '-'], capture_output=True,
                                  text=True, encoding='utf-8').stdout
            self.assertIn('論点 1.1', text)                    # 参照と、ブロックの頭
            self.assertIn('ガイダンス', text)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_the_session_deck_keeps_the_handout_numbers(self):
        r = build.build_one(self.cfg, self.cfg.document('notes-first'), 'typst-slides',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(r.compiled), '-'], capture_output=True,
                                  text=True, encoding='utf-8').stdout
            self.assertIn('論点 1.1', text)
            self.assertIn('2026 年 10 月 8 日', text)            # 区切りの date

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_session_outputs_name_what_they_are(self):
        """回ごとのスライド・台本は <文書>-slides-<回> / <文書>-notes-<回>（配布資料は <文書>-<回>）。"""
        out = self.cfg.out_dir('typst-slides', self.cfg.document('notes'))
        out.mkdir(parents=True, exist_ok=True)
        legacy = out / 'notes-first.pdf'                         # 前の版の名前
        legacy.write_bytes(b'old')
        r = build.build_one(self.cfg, self.cfg.document('notes-first'), 'typst-slides',
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertEqual(r.outputs[0].name, 'notes-slides-first.typ')
        self.assertFalse(legacy.exists())
        self.assertEqual(be.get('typst-notes').file_stem('notes-first', 'first'),
                         'notes-notes-first')
        self.assertEqual(be.get('typst-notes').file_stem('deck'), 'deck-notes')
        self.assertEqual(be.get('typst-slides').file_stem('deck'), 'deck')
        stale = out / 'notes-slides-gone.pdf'
        stale.write_bytes(b'old')
        gone = build.clear_old_sessions(self.cfg, self.cfg.document('notes'), 'typst-slides',
                                        ['notes-first'])
        self.assertEqual(gone, ['notes-slides-gone.pdf'])
        self.assertTrue((out / 'notes-slides-first.typ').exists())

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_the_appendix_heading_on_a_deck_has_no_number_unless_slides_are_numbered(self):
        """番号を振らないスライドで、付録の見出しが「0.1」になっていた。"""
        def deck():
            r = build.build_one(self.cfg, self.cfg.document('notes-first'), 'typst-slides',
                                citations=False, offline=True, do_compile=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            return r
        typ = deck().outputs[0].read_text(encoding='utf-8')
        self.assertIn('#show: octavo-appendix.with(heading-numbering: none, page-numbers: false)', typ)
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(deck().compiled), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('論点集', text)
            self.assertNotIn('0.1', text)
        self.cfg._v['slides_numbering'] = '1.1'
        typ = deck().outputs[0].read_text(encoding='utf-8')
        self.assertIn('#show: octavo-appendix.with(page-numbers: false)\n', typ)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_extract_cuts_one_pdf_per_session(self):
        from octavo import extract
        r = extract.run(self.cfg, 'notes', offline=True)
        self.assertEqual([k for k, _ in r['made']], ['first'])
        table = json.loads(r['table'].read_text(encoding='utf-8'))
        s = table['sessions'][0]
        self.assertEqual(s['key'], 'first')
        self.assertGreater(s['first'], table['body'] - 1)
        # 印字のページ番号は全体のまま（表紙・目次の後の本文が 1 から）
        self.assertEqual(s['shown_first'], str(s['first'] - table['body'] + 1))
        self.assertTrue(r['made'][0][1].is_file())
        self.assertEqual(r['made'][0][1].name, 'notes-first.pdf')
        with self.assertRaises(extract.ExtractError):
            extract.run(self.cfg, 'notes', sessions=['nope'], offline=True)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_extract_json_has_what_the_extension_reads(self):
        # extension.ts の octavo.extract が読むのは ok / error / made[].pdf
        from octavo import cli
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = cli.main(['extract', 'notes', '--json', '--offline',
                             '-c', str(self.d / 'p/octavo.toml')])
        res = json.loads(buf.getvalue().strip().split('\n')[-1])
        self.assertEqual(code, 0)
        self.assertTrue(res['ok'])
        self.assertTrue(Path(res['made'][0]['pdf']).is_file())
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = cli.main(['extract', 'notes', '--json', '--offline', '-s', 'nope',
                             '-c', str(self.d / 'p/octavo.toml')])
        res = json.loads(buf.getvalue().strip().split('\n')[-1])
        self.assertFalse(res['ok'])
        self.assertIn('nope', res['error'])

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_word_writes_the_numbers(self):
        self.out('docx')
        docx = self.cfg.out_dir('docx', self.cfg.document('notes')) / 'notes.docx'
        text = subprocess.run(['pandoc', str(docx), '-t', 'plain'], capture_output=True,
                              text=True).stdout
        self.assertIn('論点1.1（なぜか）', text)
        self.assertIn('付録A', text)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_theorem_envs_in_the_config_does_not_crash_the_build(self):
        # 表示用の tag() をローカル変数が隠して、theorem_envs を書くと build が落ちていた
        cp = add_config(self.d / 'p/octavo.toml', theorem_envs={'case': '事例', 'nb': '注意'})
        self.cfg = config.load(cp)
        self.assertIn('\\begin{question}', self.out('latex'))
        self.assertIn('#octavo-theorem', self.out('typst'))

    def test_a_paper_body_imports_the_block_functions(self):
        from octavo.backends.typst import TypstBackend
        b = TypstBackend()
        ctx = Ctx(cfg=self.cfg, backend=b, out_dir=self.d, profile='paper')
        out = b.postprocess('#octavo-theorem("case", [事例])[x]\n', ctx)
        self.assertTrue(out.startswith('#import "crossref.typ": octavo-theorem'))


class SessionMarkers(unittest.TestCase):
    """回の区切り（`::: {.session}`）。"""

    SRC = ded("""
        ---
        title: 講義
        date: 2026-04-01
        ---

        前置き

        # ガイダンス

        ::: {.session #first title="第1回" subtitle="副" date="2026-10-08"}
        :::

        # 公務員とは

        ## 小節

        ::: {.session}
        :::

        # 政策と政府

        本文

        ```
        ::: {.session #fake}
        :::
        ```
        """)

    def test_markers_decide_the_sessions(self):
        self.assertEqual(md.section_keys(self.SRC), [('first', '第1回'), ('02', '政策と政府')])

    def test_the_marker_fills_the_title_slide(self):
        meta, body = md.split_front_matter(md.section_part(self.SRC, 'first'))
        self.assertEqual((meta['title'], meta['subtitle'], meta['date']), ('第1回', '副', '2026-10-08'))
        self.assertIn('# 公務員とは', body)                  # 題は区切りなので見出しは残る

    def test_without_a_title_the_first_heading_is_used_and_dropped(self):
        meta, body = md.split_front_matter(md.section_part(self.SRC, '02'))
        self.assertEqual((meta['title'], meta['subtitle']), ('政策と政府', '講義'))
        self.assertNotIn('# 政策と政府', body)
        self.assertIn('::: {.session #fake}', body)           # コードの中は区切りではない

    def test_section_numbers_before_a_session(self):
        # first: 前に `#` が1つ（ガイダンス）、回の中に自分の `#` がある
        self.assertEqual(md.session_start_sections(self.SRC, 'first'), (1, True))
        # 02: 題にした `#`（政策と政府）がこの回の節
        self.assertEqual(md.session_start_sections(self.SRC, '02'), (3, False))

    def test_heading_sessions_still_work_without_markers(self):
        src = '# 第1回\n\n本文\n\n# 第2回 {#second}\n\n本文\n'
        self.assertEqual(md.section_keys(src), [('01', '第1回'), ('second', '第2回')])
        self.assertEqual(md.session_start_sections(src, 'second'), (2, False))

    def test_spans_follow_the_markers(self):
        spans = md.section_spans(self.SRC)
        self.assertEqual([k for k, *_ in spans], ['first', '02'])
        lines = self.SRC.split('\n')
        self.assertTrue(lines[spans[0][2] - 1].startswith('::: {.session #first'))


class SlideMarks(unittest.TestCase):
    """スライドの区切りと題（`::: {.slide}`・`{.same-slide}`・`{slide-title=…}`）。"""

    SRC = ded("""
        # 公務員とは

        ## 定員の推移 {#sec-teiin slide-title="定員"}

        前半。

        ::: {.slide}
        :::

        後半。

        ## 細目 {.same-slide}

        細目の本文。

        ::: {.slide title="比べる"}
        :::

        ```
        ::: {.slide}
        :::
        ```
        """)

    def test_on_slides(self):
        out = md.slide_marks(self.SRC, True, 'ja')
        self.assertIn('## 定員 {#sec-teiin slide-title="定員"}', out)   # ラベルはそのまま
        self.assertIn('## 定員（続き） {.unnumbered}', out)
        self.assertIn('**細目**', out)
        self.assertIn('## 比べる {.unnumbered}', out)
        self.assertIn('```\n::: {.slide}\n:::\n```', out)               # コードの中は見ない

    def test_elsewhere_only_the_markers_go(self):
        out = md.slide_marks(self.SRC, False, 'ja')
        self.assertIn('## 定員の推移 {#sec-teiin slide-title="定員"}', out)
        self.assertIn('## 細目 {.same-slide}', out)
        self.assertNotIn('比べる', out)
        self.assertEqual(out.count('::: {.slide}'), 1)                   # コードの中の1つだけ

    def test_english_continuation(self):
        out = md.slide_marks('## Results\n\nA.\n\n::: {.slide}\n:::\n\nB.\n', True, 'en')
        self.assertIn('## Results (cont.) {.unnumbered}', out)

    def test_with_sections_and_slides_the_slide_is_the_deeper_one(self):
        """回のスライドで `##` 節・`###` スライドのとき、区切りは `###` の1枚になる
        （`##` の節になっていた）。`##` だけなら `##`。"""
        src = '## 節\n\n### 1枚目\n\n前半。\n\n::: {.slide}\n:::\n\n後半。\n\n#### 細目\n'
        out = md.slide_marks(src, True, 'ja')
        self.assertIn('### 1枚目（続き） {.unnumbered}', out)
        out = md.slide_marks('## 1枚目\n\nA.\n\n::: {.slide}\n:::\n', True, 'ja')
        self.assertIn('## 1枚目（続き） {.unnumbered}', out)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_deck_that_cites_nothing_has_no_references_slide(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d / 'p', docs=(('lecture', 'notes'),), example=False, analysis=False)
            (d / 'p/lectures/notes.md').write_text(ded("""
                # 第1回 {#one}

                ## 節

                ### 1枚目

                本文。
                """), encoding='utf-8')
            cfg = config.load(d / 'p/octavo.toml')
            r = build.build_one(cfg, cfg.document('notes-one'), 'typst-slides', offline=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            typ = r.outputs[0].read_text(encoding='utf-8')
            self.assertNotIn('{#refs}', typ)
            self.assertNotIn('参考文献', typ.split('#let octavo')[0] + typ.split('\n= ', 1)[-1])
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_a_session_takes_its_slide_title(self):
        src = '# 第1回 とても長い題 {#first slide-title="第1回"}\n\n本文\n'
        self.assertEqual(md.section_keys(src), [('first', '第1回')])


class DisplayDate(unittest.TestCase):
    def test_formats(self):
        self.assertEqual(build.display_date('2026-10-08', None, 'ja'), '2026年10月8日')
        self.assertEqual(build.display_date('2026-10-08', None, 'en'), 'October 8, 2026')
        self.assertEqual(build.display_date('2026-10-08', '%Y/%m/%d', 'ja'), '2026/10/08')
        self.assertEqual(build.display_date('2026年度前期', None, 'ja'), '2026年度前期')
        import datetime
        self.assertEqual(build.display_date('today', '%Y-%m-%d', 'ja'),
                         datetime.date.today().isoformat())


@unittest.skipIf(os.name == 'nt', 'the fake octavo is a shell script')
class FontFetch(unittest.TestCase):
    """Before a build the Rust octavo is asked which of the layouts' fonts are missing, and fetches them."""

    def fake(self, d: Path, missing: str, error: str = 'null') -> Path:
        exe = d / 'octavo'
        exe.write_text('#!/bin/sh\n'
                       f'echo "$@" >> {d}/calls\n'
                       'if [ "$2" = "--get" ]; then\n'
                       f'  echo \'{{"dir":"x","missing":[],"got":{missing},"error":{error}}}\'\n'
                       'else\n'
                       f'  echo \'{{"dir":"x","missing":{missing},"got":[],"error":null}}\'\n'
                       'fi\n', encoding='utf-8')
        exe.chmod(0o755)
        return exe

    def run_ensure(self, exe: Path, **kw) -> str:
        from octavo import fontfetch
        err = io.StringIO()
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_FONTS_FETCH': '', 'OCTAVO_LANG': 'en'}), \
                unittest.mock.patch('octavo.prepare.binary', return_value=str(exe)), \
                contextlib.redirect_stderr(err):
            fontfetch.ensure(**kw)
        return err.getvalue()

    def test_missing_fonts_are_fetched_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            err = self.run_ensure(self.fake(d, '["BIZ UDGothic"]'))
            self.assertEqual((d / 'calls').read_text().split('\n')[:2], ['font-cache', 'font-cache --get'])
            self.assertIn('BIZ UDGothic', err)
            self.assertNotIn('could not', err)

    def test_nothing_is_fetched_when_nothing_is_missing_or_offline(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            self.assertEqual(self.run_ensure(self.fake(d, '[]')), '')
            self.assertEqual((d / 'calls').read_text(), 'font-cache\n')
            self.run_ensure(self.fake(d, '["Inter"]'), offline=True)
            self.assertEqual((d / 'calls').read_text(), 'font-cache\n')

    def test_a_failed_fetch_is_a_warning(self):
        with tempfile.TemporaryDirectory() as tmp:
            err = self.run_ensure(self.fake(Path(tmp), '["Inter"]', error='"offline"'))
            self.assertIn('could not be fetched (offline)', err)

    def test_the_folder_is_where_the_rust_octavo_keeps_it(self):
        from octavo import fontfetch
        src = (ROOT / 'rust' / 'src' / 'fontget.rs').read_text(encoding='utf-8')
        self.assertIn(f'const SET: &str = "{fontfetch.SET}";', src)
        with unittest.mock.patch.dict(os.environ, {'XDG_CACHE_HOME': '/c'}):
            self.assertEqual(fontfetch.fonts_dir().as_posix(), f'/c/octavo/fonts/{fontfetch.SET}')


class ListIndents(unittest.TestCase):
    def test_shallow_and_mixed(self):
        src = '- a\n  - b\n    - c\n- d\n    - e\n\n1. one\n  - two\n   - three\n'
        self.assertEqual([(l, k) for l, k, _ in lint.list_indents(src)],
                         [(5, 'mixed'), (8, 'shallow')])

    def test_code_and_front_matter_are_skipped(self):
        src = '---\ntitle: x\n---\n\n```\n1. a\n  - b\n```\n'
        self.assertEqual(lint.list_indents(src), [])

    def test_consistent_four_spaces_is_fine(self):
        self.assertEqual(lint.list_indents('- a\n    - b\n        - c\n'), [])

    def test_a_full_width_space_in_the_indent_is_reported(self):
        # 全角の空白は字下げにならず、行が上の項目の続きになる（中身のない項目も）
        src = '- 親\n\u3000- \n\u3000- 子\n\u3000\u30001. 番号\n\u3000段落の字下げはそのまま\n  - 半角\n'
        self.assertEqual([(l, k) for l, k, _ in lint.list_indents(src)],
                         [(2, 'fullwidth'), (3, 'fullwidth'), (4, 'fullwidth')])


class AnalysisHeader(unittest.TestCase):
    def test_the_qmd_header_takes_the_author_from_meta(self):
        d = Path(tempfile.mkdtemp())
        try:
            scaffold.init(d / 'p', lang='ja', quiet=True)
            cp = d / 'p/octavo.toml'
            text = cp.read_text(encoding='utf-8').replace(
                'author = "著者名"\n', 'author = "著者名"\naffiliation = "所属"\nemail = "a@example.org"\n')
            cp.write_text(text, encoding='utf-8')
            scaffold.new(cp, 'analysis', 'model', quiet=True)
            qmd = (d / 'p/analysis/model.qmd').read_text(encoding='utf-8')
            self.assertIn('title: "model"', qmd)
            self.assertIn('  - name: "著者名"\n    affiliation: "所属"\n    email: "a@example.org"', qmd)
            self.assertIn('date-modified: today', qmd)
            self.assertIn('embed-resources: true', qmd)
            self.assertIn('lang: ja', qmd)
            self.assertNotIn('@@', qmd)
        finally:
            shutil.rmtree(d, ignore_errors=True)


# =====================================================================
class RebaseLinks(unittest.TestCase):
    """図のパスを「原稿から見た相対」から「出力先から見た相対」へ。

    原稿は `![](../assets/figures/x.png)` とエディタで見える形で書く。出力は
    build/ の下で階層が違うので、そのままコピーすると組版が file not found で
    落ちる。キャプション付きの図は fmt_figure が名前から作り直すので
    無事だったが、**キャプションのない図だけが素通りして落ちていた。**
    """

    def rebase(self, text: str, src: str, out: str) -> str:
        return md.rebase_links(text, Path('/p') / src, Path('/p') / out)

    def test_slides_and_papers_gain_a_level(self):
        self.assertEqual(
            self.rebase('![](../assets/figures/a.png)', 'slides', 'build/typst-slides'),
            '![](../../assets/figures/a.png)')
        self.assertEqual(
            self.rebase('![図](../../assets/figures/a.png "説明")',
                        'papers/x', 'build/typst/x'),
            '![図](../../../assets/figures/a.png "説明")')

    def test_angle_bracket_form(self):
        self.assertEqual(
            self.rebase('![](<../assets/figures/b.png>)', 'slides', 'build/typst-slides'),
            '![](<../../assets/figures/b.png>)')

    def test_external_targets_are_left_alone(self):
        for target in ('https://example.com/a.png', '/abs/a.png',
                       'data:image/png;base64,AAAA'):
            src = f'![]({target})'
            self.assertEqual(self.rebase(src, 'slides', 'build/typst-slides'), src)

    def test_plain_links_are_not_images(self):
        src = '[リンク](../notes/a.md)'
        self.assertEqual(self.rebase(src, 'slides', 'build/typst-slides'), src)

    def test_code_is_left_alone(self):
        # 原稿が「図はこう書く」と見本を載せることがある。そこを書き換えると
        # 読者に誤った内容を見せる（{{…}} で同じことをやって直した）
        src = ded("""
            ```markdown
            ![](../assets/figures/a.png)
            ```

            インラインは `![](../assets/figures/a.png)` と書く。
        """)
        self.assertEqual(self.rebase(src, 'slides', 'build/typst-slides'), src)

    def test_same_directory_is_untouched(self):
        src = '![](assets/figures/a.png)'
        self.assertEqual(self.rebase(src, 'x', 'x'), src)


class Citations(unittest.TestCase):
    def test_cited_keys(self):
        keys = md.cited_keys('@a2020 と [@b2019; @c-2018] と \\poscite{d2017}。\n'
                             'メールは foo@example.com。\n')
        self.assertLessEqual({'a2020', 'b2019', 'c-2018', 'd2017'}, keys)
        self.assertNotIn('example.com', keys)

    def test_cited_keys_skips_references_section(self):
        keys = md.cited_keys('@a2020\n\n## 参考文献\n\n@zzz9999\n')
        self.assertIn('a2020', keys)
        self.assertNotIn('zzz9999', keys)

    def test_poscite_expansion(self):
        out = md.replace_poscite('\\poscite{x}の議論', lambda k: f'[{k}]')
        self.assertEqual(out, '[x]の議論')


class MissingCitations(unittest.TestCase):
    from octavo.backends.typst import unlink_missing_citations as fix

    def test_csl_links_to_missing_entries_are_unwrapped(self):
        typ = ('A (#link(<ref-gone>)[#strong[gone?]]) and '
               'Yamada (#link(<ref-there>)[2021]) and #link(<ref-x_y>)[x\\]y [b]].')
        out, gone = MissingCitations.fix(typ, {'there': {}})
        self.assertEqual(out, 'A (#strong[gone?]) and Yamada (#link(<ref-there>)[2021]) '
                              'and x\\]y [b].')
        self.assertEqual(gone, ['gone', 'x_y'])

    def test_keys_pandoc_writes_as_label_strings(self):
        # DOI の `/` のように <…> に書けない文字を含むキー（Priorwork の印 @PRIORWORK:<DOI>）
        typ = ('\\(#link(label("ref-PRIORWORK:10.1093/jopart/muy069"))'
               '[#strong[PRIORWORK:10.1093/jopart/muy069?]]) and '
               '#link(label("ref-a/b"))[2020] and #link(label("ref-q\\"x"))[#strong[q?]].')
        out, gone = MissingCitations.fix(typ, {'a/b': {}})
        self.assertEqual(out, '\\(#strong[PRIORWORK:10.1093/jopart/muy069?]) and '
                              '#link(label("ref-a/b"))[2020] and #strong[q?].')
        self.assertEqual(gone, ['PRIORWORK:10.1093/jopart/muy069', 'q"x'])
        out, gone = MissingCitations.fix(
            '#cite(label("PRIORWORK:10.1/x"), form: "prose") and #cite(label("a/b")).',
            {'a/b': {}}, native=True)
        self.assertEqual(out, '#strong("PRIORWORK:10.1/x?") and #cite(label("a/b")).')

    def test_nothing_changes_when_all_are_there(self):
        typ = 'A #link(<ref-a>)[2020] and @fig-x in raw Typst and #cite(<b>).'
        self.assertEqual(MissingCitations.fix(typ, {'a': {}}), (typ, []))

    def test_native_citations(self):
        typ = ('@k1 and #cite(<k2>, form: "prose") and @k3[p.~4] and @there. '
               'See @lab, <lab> and @gone.')
        out, gone = MissingCitations.fix(typ, {'there': {}}, native=True)
        self.assertEqual(out, '#strong("k1?") and #strong("k2?") and #strong("k3?") (p.~4) and '
                              '@there. See @lab, <lab> and #strong("gone?").')
        self.assertEqual(gone, ['k2', 'k1', 'k3', 'gone'])


# =====================================================================
BIB = ded('''
    @article{smith2003,
      author = {Smith, Alice and Taylor, Bob},
      title = {An Example Article},
      journaltitle = {JPART},
      date = {2003},
      pages = {441--468},
      langid = {english},
    }

    @book{exampleorg2011,
      author = {{Example Organization}},
      title = {Report},
      publisher = {Example Organization},
      date = {2011},
      file = {/home/x/zotero/storage/ABC/report.pdf},
      abstract = {長い要約が入っている},
    }

    @article{yamada2020,
      author = {山田 太郎 and 田中 花子},
      title = {日本語の論文},
      journaltitle = {見本学会誌},
      date = {2020},
      langid = {japanese},
    }

    @article{noyear,
      author = {Someone, A.},
      title = {No Year},
      journaltitle = {J},
    }
''')


class BibTeX(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.p = self.dir / 'lit.bib'
        self.p.write_text(BIB, encoding='utf-8')
        self.e = bib.parse(self.p)

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def test_parse(self):
        self.assertEqual(len(self.e), 4)
        self.assertEqual(self.e['smith2003']['type'], 'article')
        self.assertEqual(self.e['smith2003']['pages'], '441--468')

    def test_surnames(self):
        self.assertEqual(bib.surnames(self.e['smith2003']), ['Smith', 'Taylor'])
        self.assertEqual(bib.surnames(self.e['exampleorg2011']), ['Example Organization'])
        self.assertEqual(bib.surnames(self.e['yamada2020']), ['山田', '田中'])

    def test_possessive(self):
        self.assertEqual(bib.possessive(self.e['smith2003'], 'en'),
                         "Smith and Taylor's")
        self.assertEqual(bib.possessive(self.e['yamada2020'], 'ja'), '山田・田中')

    def test_year(self):
        self.assertEqual(bib.year(self.e['smith2003']), '2003')
        self.assertEqual(bib.year(self.e['noyear']), 'n.d.')

    def test_problems(self):
        bad, ok = bib.problems(self.e, set(self.e))
        kinds = {(k, w) for k, w, _ in bad}
        self.assertIn(('noyear', 'no year (shows as [n.d.])'), kinds)
        self.assertIn(('yamada2020', 'no page range or DOI'), kinds)

    def test_a_japanese_name_without_a_comma_is_reported(self):
        """「山田 太郎」は BibTeX では太郎が姓。「山田, 太郎」と書くよう知らせる。"""
        e = {'a': {'type': 'article', 'author': '山田 太郎 and 田中 花子', 'date': '2020',
                   'pages': '1--2', 'journaltitle': 'J', 'langid': 'japanese'},
             'b': {'type': 'article', 'author': '山田, 太郎 and {日本学会}', 'date': '2020',
                   'pages': '1--2', 'journaltitle': 'J', 'langid': 'japanese'}}
        bad, _ = bib.problems(e, {'a', 'b'})
        hits = [(k, d) for k, w, d in bad if w.startswith('Japanese name without a comma')]
        self.assertEqual(hits, [('a', '山田 太郎 -> 山田, 太郎')])

    def test_accepted_silences(self):
        acc = {('noyear', '年がない（[n.d.] と出る）'): '刊行年不明の資料'}
        bad, ok = bib.problems(self.e, set(self.e), acc)
        self.assertTrue(any(k == 'noyear' for k, _, _ in ok))
        self.assertFalse(any(k == 'noyear' and w.startswith('no year')
                             for k, w, _ in bad))

    def test_accepted_matches_either_language(self):
        """指摘は英語が元だが、日本語の表示を書き写した bib_accepted も効く。"""
        for issue in ('no page range or DOI', 'ページも DOI もない'):
            bad, ok = bib.problems(self.e, set(self.e), {('yamada2020', issue): '紀要'})
            self.assertIn('yamada2020', {k for k, _, _ in ok}, issue)
            self.assertEqual(bib.accepted_reason({('yamada2020', issue): '紀要'},
                                                 'yamada2020', 'no page range or DOI'), '紀要')

    def test_accepted_as_octavo_toml_writes_it(self):
        from octavo import tomlio
        for line, others in (('yamada2020 = { "no page range or DOI" = "紀要" }', True),
                             ('yamada2020 = { "ページも DOI もない" = "紀要" }', True), ('yamada2020 = "紀要"', False)):
            acc = tomlio.loads('[bib_accepted]\n' + line + '\n')['bib_accepted']
            bad, ok = bib.problems(self.e, set(self.e), acc)
            self.assertIn(('yamada2020', 'no page range or DOI'), {(k, w) for k, w, _ in ok}, line)
            self.assertEqual(any(k == 'yamada2020' for k, _, _ in bad), others, line)
            self.assertEqual(bib.accepted_reason(acc, 'yamada2020', 'no page range or DOI'), '紀要')
            self.assertIsNone(bib.accepted_reason(acc, 'noyear', 'no page range or DOI'))

    def test_the_older_settings_keep_every_comment(self):
        from octavo import tomlio
        old = ded("""
            CONFIG = {
                # about documents
                'documents': {
                    # about papers
                    'papers': {
                        'src': 'papers/*/paper.md',  # where
                        'targets': [
                            'typst',  # first
                            # in a list
                        ],
                    },  # after papers
                    # at the end of documents
                },

                # a loose note
                # 'figure_dir': 'figs',   # a sample

                # ---- analysis
                'analysis': [
                    # shared data
                    {'src': 'analysis/a.qmd', 'manual': True},  # slow
                    # the second
                    {'src': 'analysis/b.qmd'},
                ],
                'lang': 'ja',
                # last
            }
        """)
        cfg, doc = tomlio.from_python(old)
        self.assertEqual(tomlio.loads(doc), cfg)
        for c in ('about documents', 'about papers', 'where', 'first', 'in a list', 'after papers',
                  'at the end of documents', 'a loose note', 'a sample', '---- analysis', 'shared data',
                  'slow', 'the second', 'last'):
            self.assertEqual(len(re.findall('# ' + re.escape(c) + '$', doc, re.M)), 1, c + '\n' + doc)
        self.assertIn('# shared data\n[[analysis]]  # slow\nsrc = "analysis/a.qmd"', doc)
        self.assertIn('# the second\n[[analysis]]\nsrc = "analysis/b.qmd"', doc)
        # 見本の行は、# を外しても上の表の中に入らない所（最初の表より前）に
        self.assertLess(doc.index('figure_dir = "figs"'), doc.index('\n[documents.papers]'))

    def test_accepted_moves_from_the_older_settings(self):
        from octavo import configmove
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'octavo.config.py').write_text(
            "CONFIG = {'bib_accepted': {('a1', 'no publisher'): 'x', ('a1', 'no author'): 'y'}}\n", encoding='utf-8')
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(configmove.run(d), 0)
        self.assertEqual(config.load(d / 'octavo.toml')['bib_accepted'],
                         {'a1': {'no publisher': 'x', 'no author': 'y'}})

    def test_clean_drops_noise_only(self):
        out = self.dir / 'clean.bib'
        n, p = bib.clean(self.p, out)
        t = p.read_text(encoding='utf-8')
        self.assertNotIn('file =', t)
        self.assertNotIn('abstract =', t)
        self.assertIn('title = {Report}', t)
        self.assertEqual(len(bib.parse(p)), 4)
        self.assertEqual(self.p.read_text(encoding='utf-8'), BIB)   # 元は無傷

    def test_duplicates(self):
        p2 = self.dir / 'dup.bib'
        p2.write_text(BIB + ded('''
            @article{smith2003a,
              author = {Smith, Alice},
              title = {An Example Article},
              date = {2003},
            }
        '''), encoding='utf-8')
        self.assertTrue(bib.duplicates(bib.parse(p2)))


# =====================================================================
class CSL(unittest.TestCase):
    def test_aliases(self):
        self.assertEqual(csl.style_id('apsa'),
                         'american-political-science-association')
        self.assertEqual(csl.style_id('APA'), 'apa')
        self.assertEqual(csl.style_id('some-journal.csl'), 'some-journal')

    def test_find_local_prefers_project(self):
        d = Path(tempfile.mkdtemp())
        try:
            (d / 'csl').mkdir()
            f = d / 'csl' / 'apa.csl'
            f.write_text('<style><title>APA</title></style>', encoding='utf-8')
            self.assertEqual(csl.find_local('apa', d), f.resolve())
            self.assertEqual(csl.title_of(f), 'APA')
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_chicago_falls_back_to_pandoc_default(self):
        # キャッシュは空のものに差し替える。setup.sh は chicago-author-date を
        # 取っておくので、実機の csl/ を見るとこのテストは環境次第で落ちる
        d = Path(tempfile.mkdtemp())
        try:
            with unittest.mock.patch.object(csl, 'CACHE_DIR', d / 'cache'):
                self.assertIsNone(csl.resolve('chicago-author-date', d,
                                              allow_download=False))
        finally:
            shutil.rmtree(d, ignore_errors=True)


# =====================================================================
class ConfigAndDocuments(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def write(self, body: str) -> config.Config:
        write_config(self.d, 'CONFIG = ' + body, encoding='utf-8')
        return config.load(self.d / 'octavo.toml')

    def test_defaults_and_paths(self):
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        cfg = self.write("{'lang': 'ja'}")
        self.assertEqual(cfg['latex_documentclass'], 'ltjsarticle')
        self.assertEqual(cfg['csl_locale'], 'ja-JP')
        self.assertEqual(cfg['reference_section_title'], '参考文献')
        self.assertTrue(Path(cfg['bib_file']).is_absolute())
        self.assertEqual(Path(cfg['bib_file']).name, 'literature.bib')

    def test_english_defaults(self):
        cfg = self.write("{'lang': 'en'}")
        self.assertEqual(cfg['latex_documentclass'], 'article')
        self.assertEqual(cfg['reference_section_title'], 'References')

    def test_documents_autodetected(self):
        for n in ('draft.md', 'slides.md', 'handout.md'):
            (self.d / n).write_text('# x\n', encoding='utf-8')
        cfg = self.write('{}')
        self.assertEqual(set(cfg.documents), {'paper', 'slides', 'handout'})
        self.assertEqual(cfg.documents['slides'].profile, 'slides')
        self.assertEqual(cfg.documents['handout'].targets, ('typst',))

    def test_documents_explicit(self):
        (self.d / 'a.md').write_text('# x\n', encoding='utf-8')
        cfg = self.write("{'documents': {'講義': {'src': 'a.md', "
                         "'profile': 'handout', 'targets': ['latex', 'beamer']}}}")
        d = cfg.document('講義')
        self.assertEqual(d.targets, ('latex', 'beamer'))
        self.assertEqual(Path(d.src).name, 'a.md')

    def test_documents_glob(self):
        (self.d / 'lectures').mkdir()
        for n in ('lecture01', 'lecture02', 'lecture03'):
            (self.d / 'lectures' / f'{n}.md').write_text('# x\n', encoding='utf-8')
        cfg = self.write("{'documents': {'講義*': {'src': 'lectures/*.md', "
                         "'profile': 'handout', 'targets': ['latex', 'beamer']}}}")
        self.assertEqual(sorted(cfg.documents),
                         ['講義lecture01', '講義lecture02', '講義lecture03'])
        self.assertEqual(cfg.documents['講義lecture02'].profile, 'handout')
        self.assertEqual(cfg.documents['講義lecture02'].targets, ('latex', 'beamer'))

    def test_glob_name_is_what_the_star_matched(self):
        """論文はフォルダ単位（papers/<名前>/paper.md）なので、名前はファイル名ではなくフォルダ名。"""
        for n in ('mypaper', 'another'):
            (self.d / 'papers' / n).mkdir(parents=True)
            (self.d / 'papers' / n / 'paper.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'papers' / 'mypaper' / 'appendix.md').write_text('# A\n', encoding='utf-8')
        cfg = self.write("{'documents': {'papers': {'src': 'papers/*/paper.md', "
                         "'appendix': 'papers/*/appendix.md', 'profile': 'paper'}}}")
        self.assertEqual(sorted(cfg.documents), ['another', 'mypaper'])
        self.assertEqual(cfg.rel(cfg.document('mypaper').appendix), 'papers/mypaper/appendix.md')
        self.assertIsNone(cfg.document('another').appendix)      # ない付録は結ばない
        self.assertEqual([cfg.rel(p) for _, p, _ in cfg.sources()],
                         ['papers/another/paper.md', 'papers/mypaper/paper.md',
                          'papers/mypaper/appendix.md'])

    def test_a_glob_with_no_manuscript_yet_is_quiet(self):
        import contextlib
        import io
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            cfg = self.write("{'documents': {'slides': {'src': 'slides/*.md', "
                             "'profile': 'slides'}}}")
        self.assertEqual(cfg.documents, {})
        self.assertEqual(err.getvalue(), '')

    def test_same_name_from_two_globs_exits(self):
        for sub in ('slides', 'lectures'):
            (self.d / sub).mkdir()
            (self.d / sub / 'x.md').write_text('# x\n', encoding='utf-8')
        with self.assertRaises(SystemExit):
            self.write("{'documents': {"
                       "'slides': {'src': 'slides/*.md', 'profile': 'slides'},"
                       "'lectures': {'src': 'lectures/*.md', 'profile': 'handout'}}}")

    def test_each_paper_gets_its_own_out_dir(self):
        """main.typ / body.typ は名前が決まっているので、論文が2本あるとぶつかる。"""
        for n in ('a', 'b'):
            (self.d / f'{n}.md').write_text('# x\n', encoding='utf-8')
        cfg = self.write("{'documents': {'a': {'src': 'a.md', 'profile': 'paper'}, "
                         "'b': {'src': 'b.md', 'profile': 'slides'}}}")
        a, b = cfg.document('a'), cfg.document('b')
        self.assertEqual(cfg.out_dir('typst', a), cfg.out_dir('typst') / 'a')
        self.assertEqual(cfg.out_dir('latex', a), cfg.out_dir('latex') / 'a')
        # 完結した文書はファイル名が文書名なので、形式ごとの1フォルダでよい
        self.assertEqual(cfg.out_dir('docx', a), cfg.out_dir('docx'))
        self.assertEqual(cfg.out_dir('typst-slides', b), cfg.out_dir('typst-slides'))

    def test_split_sessions_are_documents_by_name(self):
        (self.d / 'lectures').mkdir()
        (self.d / 'lectures' / 'n.md').write_text(
            '# A\n\n## x\n\n# B {#bee}\n\n## y\n\n# C\n', encoding='utf-8')
        cfg = self.write("{'documents': {'lectures': {'src': 'lectures/*.md', "
                         "'profile': 'handout', 'targets': ['typst', 'typst-slides'], "
                         "'split_slides': True}}}")
        doc = cfg.document('n')
        self.assertEqual([p.name for p in cfg.parts(doc)], ['n-01', 'n-bee', 'n-03'])
        part = cfg.document('n-bee')
        self.assertEqual((part.part, part.src, part.targets), ('bee', doc.src, doc.targets))
        self.assertEqual(set(cfg.documents), {'n'})       # 回は documents に並べない
        with self.assertRaises(SystemExit):
            cfg.document('n-02')                          # 2回目は {#bee} の名前

    def test_out_dirs_merge_with_defaults(self):
        cfg = self.write("{'out_dirs': {'latex': 'tex'}}")
        self.assertEqual(Path(cfg.out_dir('latex')).name, 'tex')
        self.assertEqual(Path(cfg.out_dir('docx')).name, 'word')

    def test_bad_profile_exits(self):
        (self.d / 'a.md').write_text('x', encoding='utf-8')
        with self.assertRaises(SystemExit):
            self.write("{'documents': {'x': {'src': 'a.md', 'profile': 'nope'}}}")

    def test_bad_lang_exits(self):
        with self.assertRaises(SystemExit):
            self.write("{'lang': 'fr'}")


# =====================================================================
class CheckbibReport(unittest.TestCase):
    """`collect()` は octavo checkbib と VS Code 拡張の両方が読む唯一のロジック。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'draft.md').write_text(
            '# t\n\n@smith2003 と @missingkey1234 を引く。\n', encoding='utf-8')
        (self.d / 'literature.bib').write_text(BIB, encoding='utf-8')
        write_config(self.d, 
            "CONFIG = {'draft': 'draft.md', 'bib_file': 'literature.bib'}",
            encoding='utf-8')
        self.cfg = config.load(self.d / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_collect_shape(self):
        r = check.collect(self.cfg)
        self.assertEqual(r.entry_count, 4)
        self.assertIn('smith2003', r.entries)
        self.assertEqual(r.entries['smith2003']['year'], '2003')
        self.assertIn('missingkey1234', r.missing)
        self.assertNotIn('smith2003', r.missing)
        self.assertEqual(r.problem_count, len(r.missing) + len(r.problems))

    def test_to_json_roundtrips(self):
        r = check.collect(self.cfg)
        data = json.loads(json.dumps(r.to_json(), ensure_ascii=False))
        self.assertEqual(data['missing'], r.missing)
        self.assertEqual(set(data['entries']), set(r.entries))

    def test_run_json_exit_code_reflects_missing(self):
        self.assertEqual(check.run_json(self.cfg), 1)
        (self.d / 'draft.md').write_text('@smith2003\n', encoding='utf-8')
        cfg2 = config.load(self.d / 'octavo.toml')
        self.assertEqual(check.run_json(cfg2), 0)


# =====================================================================
class RustConfigTables(unittest.TestCase):
    def test_the_rust_octavo_reads_settings_with_the_same_tables(self):
        # rust/src/config/tables.json is written from config.rust_tables(); rewrite it after a change:
        # python3 -c "import json,octavo.config as c; open('rust/src/config/tables.json','w').write(
        #   json.dumps(c.rust_tables(), ensure_ascii=False, indent=1) + '\\n')"
        from octavo import config
        path = ROOT / 'rust' / 'src' / 'config' / 'tables.json'
        self.assertEqual(json.loads(path.read_text(encoding='utf-8')),
                         json.loads(json.dumps(config.rust_tables())))


class RustArguments(unittest.TestCase):
    """The command line in the Rust octavo (rust/src/argparse.rs): the same table, help, messages and
    reading as the Python CLI's argparse."""

    def test_the_table_is_pythons(self):
        # after a change: python3 tools/rust-compare/write_args.py
        from octavo import cli
        path = ROOT / 'rust' / 'src' / 'args.json'
        self.assertEqual(json.loads(path.read_text(encoding='utf-8')), json.loads(json.dumps(cli.argument_tables())))

    # argparse words its messages and lays out the help differently from 3.13 on; the Rust octavo keeps 3.12's
    @unittest.skipUnless(shutil.which('cargo') and sys.version_info[:2] == (3, 12), 'cargo と Python 3.12 が要る')
    def test_help_messages_and_reading(self):
        from octavo import cli
        exe = str(RustBinary.binary())
        env = {k: v for k, v in os.environ.items() if k not in ('OCTAVO_LANG', 'COLUMNS')}

        def python(argv, add):
            out, err = io.StringIO(), io.StringIO()
            with unittest.mock.patch.dict(os.environ, add), contextlib.redirect_stdout(out), \
                    contextlib.redirect_stderr(err):
                try:
                    return {'run': vars(cli.make_parser().parse_args(argv))}
                except SystemExit as e:
                    return {'print': out.getvalue()} if e.code == 0 else {'wrong': err.getvalue()}

        def same(argv, **add):
            add = {'OCTAVO_LANG': 'en', 'COLUMNS': '80', **add}
            r = subprocess.run([exe, 'args-dump', *argv], capture_output=True, text=True, encoding='utf-8',
                               env={**env, **add})
            got = json.loads(r.stdout)
            if 'run' in got:
                got = python(got['run'], add)
            self.assertEqual(got, python(argv, add), (argv, add))

        table = cli.argument_tables()['commands']
        for c in [[], *([c['name']] for c in table)]:
            for add in ({}, {'OCTAVO_LANG': 'ja'}, {'COLUMNS': '43'}, {'OCTAVO_LANG': 'ja', 'COLUMNS': '133'}):
                same([*c, '--help'], **add)
            same([*c, '--nonsense'])
        rnd = random.Random(1)
        odd = ['x', 'a b', '-5', '', '--', '-', '1_000', '-x y', 'v=1', '日本', '-cdir', '-tpdf', '-vh', '--=', 'show', 'ja']
        for _ in range(600):
            c = rnd.choice(table)
            argv = [c['name']]
            for _ in range(rnd.randint(0, 6)):
                a = rnd.choice(c['arguments'])
                v = rnd.choice((a['choices'] or []) + odd)
                if a['options'] and rnd.random() < .8:
                    o = rnd.choice(a['options'])
                    if o.startswith('--') and rnd.random() < .25:
                        o = o[:rnd.randint(3, len(o))]
                    argv += [o] if a['nargs'] == 0 else rnd.choice([[o + '=' + v], [o, v], [o, v], [o]])
                else:
                    argv.append(v)
            same(argv)


class RustKnownHashes(unittest.TestCase):
    def test_the_rust_octavo_knows_every_shipped_helper_and_rules_version(self):
        # `migrate --json` in Rust tells shipped versions from edited ones with a copy of these
        # hashes (rust/src/cli_json_known.rs): add a hash there whenever one is added here
        from octavo import helpers, rules_known

        def walk(x):
            if isinstance(x, str):
                if re.fullmatch('[0-9a-f]{64}', x):
                    yield x
            elif isinstance(x, dict):
                for v in x.values():
                    yield from walk(v)
            elif isinstance(x, (list, tuple, set, frozenset)):
                for v in x:
                    yield from walk(v)
        python = set(walk(helpers.KNOWN)) | set(walk(rules_known.KNOWN))
        rust = set(re.findall(r'"([0-9a-f]{64})"', (ROOT / 'rust' / 'src' / 'cli_json_known.rs')
                              .read_text(encoding='utf-8')))
        self.assertEqual(rust, python)


class RustCp932Table(unittest.TestCase):
    """The Rust octavo's copy of the Shift_JIS (cp932) two-byte characters is Python's.
    To write it again: gzip.compress(RustCp932Table.table(), mtime=0)."""

    @staticmethod
    def table() -> bytes:
        out = b''
        for lead in (*range(0x81, 0xA0), *range(0xE0, 0xFD)):
            for trail in (*range(0x40, 0x7F), *range(0x80, 0xFD)):
                try:
                    c = bytes([lead, trail]).decode('cp932')
                except UnicodeDecodeError:
                    c = '\0'
                out += ord(c).to_bytes(2, 'little')
        return out

    def test_the_same_characters(self):
        kept = gzip.decompress((ROOT / 'rust' / 'src' / 'cp932.bin.gz').read_bytes())
        self.assertEqual(kept, self.table())


class RustJapaneseMessages(unittest.TestCase):
    def test_the_rust_octavos_japanese_messages_are_pythons(self):
        # the Rust octavo prints Japanese from a copy of lang_ja.py's table (how it is written again:
        # rust/src/cli_json.rs, JA_MESSAGES)
        from octavo import lang_ja
        copy = json.loads((ROOT / 'rust' / 'src' / 'messages_ja.json').read_text(encoding='utf-8'))
        self.assertEqual(copy, lang_ja.MESSAGES)


class RustPlaceholderFigure(unittest.TestCase):
    def test_the_rust_octavo_writes_the_same_placeholder_figure(self):
        # rust/src/placeholder_trend.png is what scaffold.write_placeholder_png writes (Rust has no
        # zlib); compare the chunks with the image data decompressed (zlib builds may differ)
        import struct
        import zlib
        from octavo import scaffold

        def chunks(data):
            out, i = [], 8
            while i < len(data):
                n = struct.unpack('>I', data[i:i + 4])[0]
                tag, body = data[i + 4:i + 8], data[i + 8:i + 8 + n]
                out.append((tag, zlib.decompress(body) if tag == b'IDAT' else body))
                i += 12 + n
            return out
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        made = scaffold.write_placeholder_png(d / 'trend.png').read_bytes()
        shipped = (ROOT / 'rust' / 'src' / 'placeholder_trend.png').read_bytes()
        self.assertEqual(chunks(shipped), chunks(made))


class Registry(unittest.TestCase):
    def test_all_backends_present(self):
        self.assertEqual(set(be.ALL),
                         {'latex', 'typst', 'beamer', 'typst-slides', 'typst-slides-handout',
                          'typst-notes', 'typst-poster', 'docx'})

    def test_resolve_targets(self):
        self.assertEqual(be.resolve_targets('latex,docx', 'paper'), ['latex', 'docx'])
        self.assertEqual(be.resolve_targets('print', 'paper'), ['typst', 'docx'])
        self.assertEqual(be.resolve_targets(None, 'slides'), ['typst-slides'])
        self.assertEqual(be.resolve_targets(None, 'paper'), ['typst'])
        self.assertEqual(len(be.resolve_targets('all', 'paper')), len(be.ALL))

    def test_unknown_target_exits(self):
        with self.assertRaises(SystemExit):
            be.resolve_targets('epub', 'paper')
        with self.assertRaises(SystemExit):
            be.resolve_targets('html', 'paper')
        with self.assertRaises(SystemExit):
            be.resolve_targets('revealjs', 'paper')

    def test_doctor_knows_what_every_backend_needs(self):
        """doctor.NEEDS にない形式は「出せるか」を一度も見てもらえない。

        バックエンドを足したときに**黙って**漏れる（doctor は何も言わない）ので、
        表そのものを突き合わせる。TEX_TARGETS も、TeX が要る形式だけが
        入っていること。
        """
        from octavo import doctor
        self.assertEqual(set(be.ALL) - set(doctor.NEEDS), set(),
                         'doctor.NEEDS にない形式がある')
        self.assertEqual(set(doctor.NEEDS) - set(be.ALL), set(),
                         'doctor.NEEDS に不明な形式がある')
        self.assertEqual(set(doctor.TEX_TARGETS), {'latex', 'beamer'})

    def test_every_backend_has_an_out_dir(self):
        from octavo import config as configmod
        self.assertEqual(set(be.ALL) - set(configmod.DEFAULTS['out_dirs']), set())
        self.assertEqual(set(configmod.BACKENDS), set(be.ALL))

    def test_the_vscode_target_list_is_in_sync(self):
        """拡張の「変換する…」の一覧は手で合わせる決まり（自動生成ではない）。"""
        src = (ROOT / 'vscode-extension' / 'src' / 'extension.ts').read_text(encoding='utf-8')
        listed = set(re.findall(r"\{ id: '([\w-]+)'", src))
        self.assertEqual(listed, set(be.OUTPUTS))
        self.assertEqual(set(be.OUTPUTS.values()), set(be.ALL))      # どの形式も出力の名前を持つ

    def test_figure_ext_defaults(self):
        cfg = {'figure_ext': {}}
        self.assertEqual(be.get('latex').figure_ext(cfg), '.pdf')
        self.assertEqual(be.get('docx').figure_ext(cfg), '.png')
        self.assertEqual(be.get('latex').figure_ext({'figure_ext': {'latex': '.png'}}),
                         '.png')


# =====================================================================
class Packaging(unittest.TestCase):
    """clone して使っても pip で入れても、同梱物が見つかること。

    wheel では `templates/` と `config.example*.toml` が
    `octavo/` の下に取り込まれる（pyproject.toml の force-include）。
    ルート直下に同梱物を足したら、そこにも足すこと——
    `test_every_bundled_resource_is_in_the_wheel` がそれを見張る。
    """

    def pyproject(self) -> dict:
        with open(ROOT / 'pyproject.toml', 'rb') as fh:
            return tomllib.load(fh)

    def test_repo_layout_is_found(self):
        self.assertTrue((paths.templates_dir() / 'analysis/common/analysis/octavo.R').exists())
        self.assertTrue(paths.example_config().exists())
        self.assertTrue(paths.example_config('ja').name.endswith('.ja.toml'))
        self.assertIsNotNone(paths.setup_script())

    def test_installed_layout_falls_back_into_the_package(self):
        """repo 直下になければパッケージの中を見る（pip で入れたとき）。"""
        with tempfile.TemporaryDirectory() as tmp:
            with unittest.mock.patch.object(paths, 'REPO', Path(tmp)):
                self.assertEqual(paths.templates_dir(),
                                 paths.PKG / 'templates')
                self.assertEqual(paths.example_config(),
                                 paths.PKG / 'config.example.toml')
                self.assertIsNone(paths.setup_script())

    def test_csl_cache_is_writable_wherever_it_lands(self):
        """site-packages には書けないので、pip で入れたらキャッシュ領域へ。"""
        self.assertEqual(paths.csl_cache_dir(), paths.REPO / 'csl')
        with tempfile.TemporaryDirectory() as tmp:
            with unittest.mock.patch.object(paths, 'REPO', Path(tmp)), \
                 unittest.mock.patch.dict(os.environ,
                                          {'XDG_CACHE_HOME': tmp + '/c'}):
                self.assertEqual(paths.csl_cache_dir(),
                                 Path(tmp) / 'c' / 'octavo' / 'csl')

    def test_console_script_and_version(self):
        proj = self.pyproject()['project']
        self.assertEqual(proj['scripts'], {'octavo': 'octavo.cli:main'})
        import octavo
        self.assertEqual(self.pyproject()['tool']['hatch']['version']['path'],
                         'octavo/__init__.py')
        self.assertTrue(octavo.__version__)

    def test_no_runtime_dependencies(self):
        """標準ライブラリだけで動かす（最初に決めた制約）。"""
        self.assertEqual(self.pyproject()['project']['dependencies'], [])

    def test_every_bundled_resource_is_in_the_wheel(self):
        inc = (self.pyproject()['tool']['hatch']['build']['targets']
               ['wheel']['force-include'])
        for src, dest in inc.items():
            self.assertTrue((ROOT / src).exists(), f'{src} がない')
            self.assertTrue(dest.startswith('octavo/'),
                            f'{dest} はパッケージの外')
        for name in ('templates', 'config.example.toml', 'config.example.ja.toml'):
            self.assertIn(name, inc, f'{name} が wheel に入らない')


# =====================================================================
class DocSettings(unittest.TestCase):
    """文書ごとの設定: 原稿の冒頭（front matter）に書けば、その文書だけプロジェクトの
    設定より優先する（CSL・投稿規定の上限・スライドの体裁・出力形式）。"""

    def setUp(self):
        from octavo import confedit
        self.ce = confedit
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mine'), ('slides', 'deck')),
                                 example=False)
        self.cfgp = self.root / 'octavo.toml'
        self.paper = self.root / 'papers/mine/paper.md'
        self.deck = self.root / 'slides/deck.md'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self):
        return config.load(self.cfgp)

    def test_the_front_matter_is_read_with_types(self):
        text = ('---\ntitle: T\ncsl: apa\nword_limit: 8,000\ntargets: [typst, docx]\n'
                'slides_section_slides: true\ntypst_slides_accent: none\n---\n\nbody\n')
        got = config.doc_settings(self.paper, text=text)
        self.assertEqual(got, {'csl': 'apa', 'word_limit': 8000, 'targets': ('typst', 'docx'),
                               'slides_section_slides': True,
                               'slides_accent': None})
        self.assertNotIn('title', got)                    # タイトル部分のものは設定ではない
        for bad in ('word_limit: many', 'targets: [html]', 'slides_section_slides: maybe'):
            with self.assertRaises(SystemExit):
                config.doc_settings(self.paper, text=f'---\n{bad}\n---\n')

    def test_a_document_overrides_the_project_and_only_itself(self):
        self.ce.set_value(self.cfgp, 'word_limit', '10000')
        self.ce.set_doc_value(self.cfg(), self.cfg().document('mine'), 'word_limit', '8000')
        self.ce.set_doc_value(self.cfg(), self.cfg().document('mine'), 'csl', 'apa')
        self.ce.set_doc_value(self.cfg(), self.cfg().document('mine'), 'targets', 'typst,docx')
        cfg = self.cfg()
        mine = cfg.for_document(cfg.document('mine'))
        self.assertEqual((mine['word_limit'], mine['csl']), (8000, 'apa'))
        self.assertEqual(mine.doc_explicit, {'word_limit', 'csl', 'outputs'})
        self.assertEqual(cfg['word_limit'], 10000)                     # プロジェクトはそのまま
        self.assertEqual(cfg.for_document(cfg.document('deck'))['csl'], cfg['csl'])
        self.assertEqual(cfg.document('mine').targets, ('typst', 'docx'))
        self.assertEqual(cfg.document('mine').config_targets, ('typst',))
        # 冒頭の他の行はそのまま、上限は論文ごとに見る
        head = self.paper.read_text(encoding='utf-8').split('---')[1]
        self.assertIn('title:', head)
        self.assertIn('outputs: [pdf, word]', head)
        limits = {lab: lim for lab, _, lim, _ in audit.length_problems(cfg)}
        self.assertIn(8000, limits.values())
        # 消せばプロジェクトの値に戻る
        self.ce.set_doc_value(cfg, cfg.document('mine'), 'word_limit', None)
        cfg = self.cfg()
        self.assertEqual(cfg.for_document(cfg.document('mine'))['word_limit'], 10000)

    def test_what_can_be_set_depends_on_the_kind(self):
        cfg = self.cfg()
        paper = {r['key'] for r in self.ce.show(cfg, cfg.document('mine'))}
        deck = {r['key'] for r in self.ce.show(cfg, cfg.document('deck'))}
        self.assertIn('word_limit', paper)
        self.assertNotIn('slides_aspect', paper)
        self.assertIn('slides_aspect', deck)
        self.assertNotIn('word_limit', deck)
        self.assertTrue({'csl', 'outputs'} <= paper & deck)
        with self.assertRaises(self.ce.EditError):
            self.ce.set_doc_value(cfg, cfg.document('deck'), 'word_limit', '5')
        with self.assertRaises(self.ce.EditError):
            self.ce.set_doc_value(cfg, cfg.document('deck'), 'slides_aspect', '5-4')
        with self.assertRaises(self.ce.EditError):
            self.ce.set_value(self.cfgp, 'targets', 'typst')             # 文書ごとだけ
        # CSL はよく使うものを選べ、ほかの名前も書ける
        row = next(r for r in self.ce.show(cfg) if r['key'] == 'csl')
        self.assertEqual(row['kind'], 'suggest')
        self.assertIn('apa', row['choices'])

    def test_a_manuscript_without_front_matter_gets_one(self):
        self.deck.write_text('## Only a slide\n', encoding='utf-8')
        cfg = self.cfg()
        self.ce.set_doc_value(cfg, cfg.document('deck'), 'slides_aspect', '4-3')
        self.assertEqual(self.deck.read_text(encoding='utf-8'),
                         '---\nslides_aspect: 4-3\n---\n\n## Only a slide\n')
        # 次の行へ続く値は触らずに断る
        self.deck.write_text('---\ntargets:\n  - typst-slides\n---\n', encoding='utf-8')
        with self.assertRaises(self.ce.EditError):
            self.ce.set_doc_value(self.cfg(), self.cfg().document('deck'), 'targets', 'docx')

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc がない')
    def test_the_build_uses_the_document_settings(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        cfg = self.cfg()
        self.ce.set_doc_value(cfg, cfg.document('deck'), 'slides_aspect', '4-3')
        cfg = self.cfg()
        r = build.build_one(cfg, cfg.document('deck'), 'typst-slides',
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (cfg.out_dir('typst-slides') / 'deck.typ').read_text(encoding='utf-8')
        self.assertIn('aspect: "4-3"', typ)
        self.assertTrue(any('slides_aspect: 4-3' in line for line in r.report), r.report)


class ZoteroCollectionSetting(unittest.TestCase):
    """`zotero_collection`: `octavo bib pull` が .bib を取ってくるコレクションを設定に持つ（毎回打たない）。
    Priorwork（先行研究のサーベイ）は、原稿がこのプロジェクトにあれば同じ値を読む。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p')
        self.path = self.d / 'p' / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def pull(self, *extra):
        from octavo import cli
        got = {}

        def fake_pull(dest, collection=None, fmt='biblatex', backup=True, source='auto'):
            got['collection'] = collection
            return 0, 'test'
        with unittest.mock.patch('octavo.zotero.pull', fake_pull), \
                unittest.mock.patch('octavo.check.run', lambda *a, **k: 0), \
                contextlib.redirect_stdout(io.StringIO()):
            cli.main(['bib', 'pull', '-c', str(self.path), *extra])
        return got['collection']

    def test_pull_uses_the_collection_in_the_config(self):
        from octavo import confedit
        self.assertIsNone(config.load(self.path)['zotero_collection'])
        self.assertIsNone(self.pull())                                  # 無ければライブラリ全体
        confedit.set_value(self.path, 'zotero_collection', 'Make or buy')
        self.assertIn('\nzotero_collection = "Make or buy"\n', self.path.read_text(encoding='utf-8'))
        self.assertEqual(config.load(self.path)['zotero_collection'], 'Make or buy')
        self.assertEqual(self.pull(), 'Make or buy')
        self.assertEqual(self.pull('--collection', 'Other'), 'Other')   # 指定すればそちら
        # いくつも（1つのテーマのサーベイを、いくつもの論文で使う）: 並びか ; 区切り
        confedit.set_value(self.path, 'zotero_collection', 'Make or buy; Surveys / Outsourcing')
        self.assertEqual(config.load(self.path)['zotero_collection'], ['Make or buy', 'Surveys / Outsourcing'])
        confedit.set_value(self.path, 'zotero_collection', '["A / B", "C"]')
        self.assertEqual(self.pull(), ['A / B', 'C'])

    RAW = [  # ローカル API が返す形（親子は parentCollection）
        {'key': 'P', 'data': {'name': 'Make or buy', 'parentCollection': False}, 'meta': {'numItems': 2}},
        {'key': 'T', 'data': {'name': 'Theory', 'parentCollection': 'P'}, 'meta': {'numItems': 1}},
        {'key': 'M', 'data': {'name': 'Methods', 'parentCollection': 'P'}, 'meta': {'numItems': 0}},
        {'key': 'Q', 'data': {'name': 'Another', 'parentCollection': False}, 'meta': {'numItems': 0}},
        {'key': 'Q2', 'data': {'name': 'Theory', 'parentCollection': 'Q'}, 'meta': {'numItems': 0}},
    ]

    def test_collections_form_a_tree(self):
        from octavo import zotero
        cols = zotero.tree(self.RAW)
        self.assertEqual([(c['path'], c['depth']) for c in cols], [
            ('Another', 0), ('Another / Theory', 1),
            ('Make or buy', 0), ('Make or buy / Methods', 1), ('Make or buy / Theory', 1)])
        self.assertEqual(zotero.resolve('make or buy/theory', cols)['key'], 'T')
        with self.assertRaises(zotero.ZoteroError):            # 同じ名前が2つ: パスで指定してもらう
            zotero.resolve('Theory', cols)
        self.assertEqual([c['key'] for c in zotero.subtree('P', cols)], ['P', 'M', 'T'])
        # ごみ箱に入れたコレクション（とその下）は無いものとする
        raw = [*self.RAW, {'key': 'X', 'data': {'name': 'Old', 'parentCollection': 'P', 'deleted': True}},
               {'key': 'X1', 'data': {'name': 'Older', 'parentCollection': 'X'}}]
        self.assertEqual([c['key'] for c in zotero.subtree('P', zotero.tree(raw))], ['P', 'M', 'T'])

    def test_pull_takes_the_subcollections_too(self):
        from octavo import zotero
        bibs = {'P': '@article{a2020,\n title={A}}\n', 'T': '@article{b2021,\n title={B}}\n@article{a2020,\n title={A}}\n',
                'M': ''}
        with unittest.mock.patch.object(zotero, 'alive', lambda: '127.0.0.1'), \
                unittest.mock.patch.object(zotero, 'api_collections', lambda host: self.RAW), \
                unittest.mock.patch.object(zotero, 'bbt_available', lambda host: False), \
                unittest.mock.patch.object(zotero, 'api_collection_bib', lambda host, key, fmt='biblatex': bibs[key]):
            text, src = zotero.fetch('Make or buy')
        self.assertEqual(re.findall(r'@article\{(\w+)', text), ['a2020', 'b2021'])
        self.assertIn('Make or buy', src)

    def test_several_collections_are_merged(self):
        from octavo import zotero
        bibs = {'P': '@article{a2020,\n title={A}}\n', 'T': '@article{b2021,\n title={B}}\n', 'M': '',
                'Q': '@article{c2022,\n title={C}}\n@article{a2020,\n title={A}}\n', 'Q2': ''}
        with unittest.mock.patch.object(zotero, 'alive', lambda: '127.0.0.1'), \
                unittest.mock.patch.object(zotero, 'api_collections', lambda host: self.RAW), \
                unittest.mock.patch.object(zotero, 'bbt_available', lambda host: False), \
                unittest.mock.patch.object(zotero, 'api_collection_bib', lambda host, key, fmt='biblatex': bibs[key]):
            text, _ = zotero.fetch(['Make or buy / Theory', 'Another'])
        self.assertEqual(re.findall(r'@article\{(\w+)', text), ['c2022', 'a2020', 'b2021'])

    def test_the_web_api_when_zotero_is_not_here(self):
        from octavo import zotero
        items = [{'key': 'I1', 'biblatex': '@article{smith_title_2020,\n title={A}}',
                  'data': {'extra': 'Citation Key: smith2020'}},
                 {'key': 'I2', 'biblatex': '@book{doe_book_2019,\n title={B}}', 'data': {'citationKey': 'doe2019'}},
                 {'key': 'I3', 'biblatex': '@article{roe_x_2018,\n title={C}}', 'data': {}},
                 {'key': 'N1', 'data': {'itemType': 'note'}}]
        calls = []

        def web_get(path, params):
            calls.append(path)
            if path == '/collections':
                return json.dumps(self.RAW), len(self.RAW)
            return (json.dumps(items), len(items)) if path == '/collections/T/items/top' else ('[]', 0)
        with unittest.mock.patch.object(zotero, 'alive', lambda: None), \
                unittest.mock.patch.object(zotero, 'credentials', lambda: ('k', '42')), \
                unittest.mock.patch.object(zotero, '_web_get', web_get):
            text, src = zotero.fetch('Make or buy')
            self.assertEqual([c['path'] for c in zotero.collections()][:2], ['Another', 'Another / Theory'])
        self.assertEqual(re.findall(r'@\w+\{(\w+)', text), ['smith2020', 'doe2019', 'roe_x_2018'])
        self.assertIn('1', src)                                       # 固定したキーの無い文献の数
        self.assertIn('/collections/M/items/top', calls)             # 下のコレクションも
        with unittest.mock.patch.object(zotero, 'alive', lambda: None), \
                unittest.mock.patch.object(zotero, 'credentials', lambda: ('', '')):
            with self.assertRaises(zotero.ZoteroError):
                zotero.fetch('Make or buy')

    def test_better_bibtex_failing_does_not_switch_to_other_keys(self):
        """Better BibTeX が答えなければ止める（内蔵の API に落とすと、キーが変わって引用が切れる）。
        空のコレクションは失敗ではない。"""
        from octavo import zotero

        def bbt(urls, timeout=30):
            if 'Methods' in urls[0]:
                return '', urls[0]                                       # 空のコレクション
            if 'Theory' in urls[0]:
                raise zotero.ZoteroError('timed out')
            return '@article{a2020,\n title={A}}\n', urls[0]
        with unittest.mock.patch.object(zotero, 'alive', lambda: '127.0.0.1'), \
                unittest.mock.patch.object(zotero, 'api_collections', lambda host: self.RAW), \
                unittest.mock.patch.object(zotero, 'bbt_available', lambda host: True), \
                unittest.mock.patch.object(zotero, '_try', bbt), \
                unittest.mock.patch.object(zotero, 'api_collection_bib',
                                           lambda *a, **k: self.fail('fell back to the local API')), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            with self.assertRaises(zotero.ZoteroError) as e:
                zotero.fetch('Make or buy')
            self.assertIn('Better BibTeX', str(e.exception))
            text, src = zotero.fetch('Make or buy / Methods')
        self.assertEqual(text, '')
        self.assertIn('Better BibTeX', src)

    def test_the_local_api_reads_every_page_with_pinned_keys(self):
        """件数の見出しで最後のページまで（添付やメモでページが短くても止めない）。キーは固定したもの。"""
        from octavo import zotero
        pages = {0: [{'key': f'K{i}', 'data': {'citationKey': f'pin{i}'},
                      'biblatex': f'@article{{zot{i},\n title={{T}}}}'} for i in range(60)],
                 60: [{'key': 'K60', 'data': {}, 'biblatex': '@book{zot60,\n title={B}}'}]}
        seen = []

        def get_full(url, timeout=30, retries=1):
            start = int(re.search(r'start=(\d+)', url).group(1))
            seen.append(url)
            return json.dumps(pages.get(start, [])), {'Total-Results': '61'}
        with unittest.mock.patch.object(zotero, '_get_full', get_full):
            text = zotero.api_collection_bib('127.0.0.1', 'P')
        self.assertEqual(len(seen), 2)
        self.assertTrue(all('/items/top?' in u and 'include=data,biblatex' in u for u in seen))
        keys = re.findall(r'@\w+\{(\w+)', text)
        self.assertEqual(keys[:2] + keys[-1:], ['pin0', 'pin1', 'zot60'])
        self.assertEqual(len(keys), 61)

    def test_a_busy_zotero_is_tried_again(self):
        from octavo import zotero
        import urllib.error
        import urllib.request
        calls, waits = [], []

        class Busy(urllib.error.HTTPError):
            def __init__(self):
                super().__init__('u', 429, 'Too Many Requests', {'Retry-After': '1'}, None)

        class Answer(io.BytesIO):
            headers = {'Total-Results': '0'}
            def __enter__(self):
                return self
            def __exit__(self, *a):
                return False

        def urlopen(req, timeout=30):
            calls.append(1)
            if len(calls) < 3:
                raise Busy()
            return Answer(b'[]')
        with unittest.mock.patch('urllib.request.urlopen', urlopen), \
                unittest.mock.patch('time.sleep', waits.append):
            self.assertEqual(zotero._open(urllib.request.Request('http://x'), 5)[0], '[]')
        self.assertEqual((len(calls), waits), (3, [1.0, 1.0]))
        calls.clear()

        def refused(req, timeout=30):
            calls.append(1)
            raise urllib.error.HTTPError('u', 403, 'Forbidden', {}, None)
        with unittest.mock.patch('urllib.request.urlopen', refused), \
                self.assertRaises(urllib.error.HTTPError):
            zotero._open(urllib.request.Request('http://x'), 5)
        self.assertEqual(len(calls), 1)                                 # 断られたらやり直さない

    def test_an_empty_answer_does_not_empty_the_bib(self):
        from octavo import zotero
        bib = self.d / 'refs.bib'
        bib.write_text('@article{a2020,\n title={A}}\n', encoding='utf-8')
        with unittest.mock.patch.object(zotero, 'fetch', lambda *a, **k: ('', 'test')):
            with self.assertRaises(zotero.ZoteroError):
                zotero.pull(bib)
        self.assertIn('a2020', bib.read_text(encoding='utf-8'))
        self.assertEqual(zotero.count_entries('@comment{x}\n@article{a,\n t={x@y.z}}\n@book{b,\n t={B}}\n'), 2)

    def test_login_keeps_the_key_out_of_the_project(self):
        from octavo import zotero
        home = self.d / 'home'
        shared = self.d / 'shared' / 'env'
        with unittest.mock.patch.object(Path, 'home', lambda: home), \
                unittest.mock.patch.dict(os.environ, {'ZOTERO_API_KEY': '', 'ZOTERO_USER_ID': '',
                                                      'REFOLIO_CONFIG': str(shared)}):
            # 前の版が書いた ~/.config/octavo/zotero.env は、共通の設定ファイルに無いときの予備
            old = zotero.credentials_path()
            old.parent.mkdir(parents=True)
            old.write_text('ZOTERO_API_KEY=old\nZOTERO_USER_ID=7\n', encoding='utf-8')
            self.assertEqual(zotero.credentials(), ('old', '7'))
            self.assertEqual(zotero.credential_sources(), {'ZOTERO_API_KEY': 'old', 'ZOTERO_USER_ID': 'old'})
            # login は共通の設定ファイルの2行だけを書く（ほかの行とコメントは残す）
            shared.parent.mkdir()
            shared.write_text('# mine\nOPENALEX_MAILTO=a@example.org\nZOTERO_API_KEY=x\n', encoding='utf-8')
            if os.name != 'nt':
                shared.chmod(0o600)
            path = zotero.save_credentials(' secret ', '42')
            self.assertEqual(zotero.credentials(), ('secret', '42'))
            self.assertEqual(zotero.credential_sources()['ZOTERO_API_KEY'], 'file')
            with unittest.mock.patch.dict(os.environ, {'ZOTERO_API_KEY': 'env'}):
                self.assertEqual(zotero.credentials(), ('env', '42'))
        self.assertEqual(path, shared)
        self.assertEqual(shared.read_text(encoding='utf-8'),
                         '# mine\nOPENALEX_MAILTO=a@example.org\nZOTERO_API_KEY=secret\nZOTERO_USER_ID=42\n')
        self.assertEqual(old.read_text(encoding='utf-8'), 'ZOTERO_API_KEY=old\nZOTERO_USER_ID=7\n')
        fresh = self.d / 'fresh' / 'env'
        from octavo import sharedenv
        sharedenv.write({'ZOTERO_USER_ID': '1'}, fresh)
        if os.name != 'nt':
            self.assertEqual(fresh.stat().st_mode & 0o777, 0o600)

    def test_collections_as_json(self):
        from octavo import cli
        out = io.StringIO()
        cols = [{'key': 'A', 'name': 'A', 'parent': '', 'path': 'A', 'depth': 0, 'items': 1}]
        with unittest.mock.patch('octavo.zotero.collections', lambda source='auto': cols), contextlib.redirect_stdout(out):
            cli.main(['bib', 'collections', '--json'])
        self.assertEqual(json.loads(out.getvalue()), {'ok': True, 'collections': cols})


class Translations(unittest.TestCase):
    """言語違いの原稿 docs/<名前>/<名前>.<言語>.md: 同じ文書の版として登録し、節ごとの対応を見張る。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False)
        self.cfgp = self.root / 'octavo.toml'
        self.main = self.root / 'docs/pp/pp.md'

    def add(self, lang='en'):
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(scaffold.new(self.cfgp, 'paper', 'pp', lang=lang, example=True), 0)
        return config.load(self.cfgp)

    def test_new_with_another_language_adds_the_version_beside_it(self):
        cfg = self.add('en')
        other = self.root / 'docs/pp/pp.en.md'
        self.assertTrue(other.is_file())
        self.assertTrue((self.root / 'docs/pp/appendix.en.md').is_file())     # 主の原稿に付録がある
        self.assertIn('lang: en', other.read_text(encoding='utf-8'))
        doc = cfg.documents['pp.en']
        self.assertEqual((doc.translation_of, doc.lang), ('pp', 'en'))
        self.assertEqual(doc.appendix, (self.root / 'docs/pp/appendix.en.md').resolve())
        self.assertEqual(cfg.for_document(doc)['lang'], 'en')
        self.assertEqual(cfg.for_document(doc)['reference_section_title'], 'References')
        self.assertEqual(cfg.for_document(cfg.documents['pp'])['lang'], 'ja')
        self.assertEqual(cfg.out_dir('typst', doc), cfg.out_dir('typst') / 'pp.en')

    def test_the_main_manuscript_can_be_english(self):
        root = make_project(self.d / 'q', docs=(('paper', 'pp'),), lang='en', legacy=False)
        with contextlib.redirect_stdout(io.StringIO()):
            scaffold.new(root / 'octavo.toml', 'paper', 'pp', lang='ja')
        cfg = config.load(root / 'octavo.toml')
        self.assertEqual(cfg.documents['pp.ja'].translation_of, 'pp')
        self.assertEqual(cfg.for_document(cfg.documents['pp.ja'])['reference_section_title'], '参考文献')

    def test_outputs_are_inherited_and_the_language_settings_are_not(self):
        text = re.sub(r'(?m)^outputs:.*\n', '', self.main.read_text(encoding='utf-8'))
        self.main.write_text(text.replace('---\n', '---\noutputs: [pdf, word]\nchar_limit: 20000\n', 1),
                             encoding='utf-8')
        cfg = self.add('en')
        doc = cfg.documents['pp.en']
        self.assertEqual(doc.outputs, ('pdf', 'word'))
        view = cfg.for_document(doc)
        self.assertIsNone(view['char_limit'])

    def test_sections_match_by_label_then_by_order(self):
        from octavo import translation as tr
        ja = '---\ntitle: 題\n---\n\n# はじめに {#sec-intro}\n\n文。\n\n## 背景\n\nA\n\n## 問い\n\nB\n'
        en = '---\ntitle: Title\n---\n\n# Introduction {#sec-intro}\n\nText.\n\n## Background\n\nA\n\n## Question\n\nB\n'
        a = [s.key for s in tr.sections(ja)]
        self.assertEqual(a, ['_front', 'sec-intro', 'sec-intro/h2.1', 'sec-intro/h2.2'])
        self.assertEqual(a, [s.key for s in tr.sections(en)])
        self.assertEqual([s.key for s in tr.sections('# A\n\nx\n', 'appendix')], ['appendix:h1.1'])

    def test_status_mark_and_a_later_change(self):
        from octavo import translation as tr
        cfg = self.add('en')
        main, other = tr.find_pair(cfg, 'pp')
        self.assertEqual(tr.find_pair(cfg, 'pp.en'), (main, other))
        rows = tr.status(cfg, main, other)
        self.assertTrue(rows)
        self.assertTrue(all(r.state == tr.UNSYNCED for r in rows))
        done = tr.mark(cfg, main, other)
        self.assertEqual(len(done), len(rows))
        self.assertTrue((self.root / 'docs/pp/translation.json').is_file())
        self.assertTrue(all(r.state == tr.SYNCED for r in tr.status(cfg, main, other)))
        text = self.main.read_text(encoding='utf-8')
        i = text.index('{#sec-intro}')
        j = text.index('\n', i)
        self.main.write_text(text[:j + 1] + '\n加えた文。[@newkey] と {{n_new}} と @fig-new。\n' + text[j + 1:],
                             encoding='utf-8')
        rows = {r.key: r for r in tr.status(cfg, main, other)}
        self.assertEqual(rows['sec-intro'].state, tr.MAIN_CHANGED)
        self.assertEqual(rows['sec-intro'].differs['cites'], (['newkey'], []))
        self.assertEqual(rows['sec-intro'].differs['values'], (['n_new'], []))
        self.assertEqual(rows['sec-intro'].differs['refs'], (['fig-new'], []))
        self.assertEqual(rows['sec-analysis'].state, tr.SYNCED)
        found = tr.collect(cfg)
        self.assertTrue(any('sec-intro' in line for _, line in found))
        text = tr.material(cfg, main, other, 'sec-intro')
        self.assertIn('加えた文', text)
        self.assertIn('--mark sec-intro', text)
        tr.mark(cfg, main, other, ['sec-intro'])
        self.assertEqual({r.key: r for r in tr.status(cfg, main, other)}['sec-intro'].state, tr.SYNCED)
        with self.assertRaises(SystemExit):
            tr.mark(cfg, main, other, ['sec-nowhere'])

    def test_a_section_in_one_manuscript_only(self):
        from octavo import translation as tr
        cfg = self.add('en')
        other = self.root / 'docs/pp/pp.en.md'
        other.write_text(other.read_text(encoding='utf-8') + '\n# Extra {#sec-extra-en}\n\nMore.\n',
                         encoding='utf-8')
        rows = {r.key: r for r in tr.status(cfg, *tr.find_pair(cfg, 'pp'))}
        self.assertEqual(rows['sec-extra-en'].state, tr.ONLY_OTHER)

    def test_the_cli_and_its_json(self):
        from octavo import cli
        self.add('en')
        out = io.StringIO()
        with contextlib.redirect_stdout(out), unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            self.assertEqual(cli.main(['translation', 'pp.en', '--json', '-c', str(self.cfgp)]), 0)
        got = json.loads(out.getvalue())
        self.assertEqual((got['main'], got['other'], got['lang']), ('pp', 'pp.en', 'en'))
        ts = (ROOT / 'vscode-extension/src/translation.ts').read_text(encoding='utf-8')
        fields = PreviewContract.fields(self, 'TranslationReport', ROOT / 'vscode-extension/src/translation.ts')
        self.assertLessEqual(fields, set(got))
        sec = got['sections'][0]
        self.assertLessEqual(PreviewContract.fields(self, 'TranslationSection',
                                                    ROOT / 'vscode-extension/src/translation.ts')
                             - {'main_only', 'other_only'}, set(sec))
        self.assertTrue(all(set(v) == {'main_only', 'other_only'} for s in got['sections']
                            for v in s['differs'].values()))
        side = next(s['main'] for s in got['sections'] if s['main'])
        self.assertLessEqual(PreviewContract.fields(self, 'TranslationSide',
                                                    ROOT / 'vscode-extension/src/translation.ts'), set(side))
        self.assertIn("'translation'", ts)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['documents', '--json', '-c', str(self.cfgp)])
        docs = {d['name']: d for d in json.loads(out.getvalue())['documents']}
        self.assertEqual((docs['pp.en']['translation_of'], docs['pp.en']['lang']), ('pp', 'en'))
        self.assertIsNone(docs['pp']['translation_of'])

    def test_a_figure_in_the_manuscripts_language_is_used(self):
        from octavo.backends.base import Ctx
        cfg = self.add('en')
        fig = Path(cfg['figure_dir'])
        (fig / 'trend.en.pdf').write_bytes(b'%PDF-1.4\n')
        doc = cfg.documents['pp.en']
        view = cfg.for_document(doc)
        from octavo import backends as be
        ctx = Ctx(cfg=view, backend=be.get('typst'), doc_name=doc.name, out_dir=view.out_dir('typst', doc),
                  meta={'lang_short': 'en'})
        rel = os.path.relpath(fig / 'trend.png', ctx.out_dir)
        self.assertTrue(ctx.figure_target(rel).endswith('trend.en.pdf'))
        ctx_ja = Ctx(cfg=view, backend=be.get('typst'), doc_name='pp', out_dir=ctx.out_dir, meta={'lang_short': 'ja'})
        self.assertTrue(ctx_ja.figure_target(rel).endswith('trend.pdf'))

    def test_zotero_sections_leave_out_the_other_language(self):
        from octavo import cli
        cfg = self.add('en')
        self.assertEqual(cli.main_lang(cfg), 'ja')
        paths = [p for p, _ in cli.tidy_sections(cfg)]
        self.assertTrue(paths)
        self.assertTrue(all(len(p) == 1 for p in paths))       # 文書は1つと数える（pp.en を数えない）

    @unittest.skipUnless(shutil.which('pandoc') and shutil.which('typst'), 'pandoc / typst がない')
    def test_both_languages_build(self):
        from octavo import build
        cfg = self.add('en')
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            build.run(cfg, ['pp', 'pp.en'], citations=False, offline=True, do_compile=True)
        self.assertTrue((Path(cfg.out_dir('typst')) / 'pp.pdf').is_file())
        self.assertTrue((Path(cfg.out_dir('typst')) / 'pp.en.pdf').is_file())


class AITasks(unittest.TestCase):
    """octavo ai: 決まった頼みごとを OpenAI 互換の口に渡し、答えをファイルに書く。原稿は書き換えない。"""

    def setUp(self):
        import http.server
        import threading
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False)
        self.seen = []
        seen = self.seen

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def reply(self, body):
                data = json.dumps(body).encode()
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                self.reply({'data': [{'id': 'fake'}]})

            def do_POST(self):
                req = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                seen.append((self.path, dict(self.headers), req))
                c = req['messages'][1]['content']
                self.reply({'choices': [{'message': {'content': 'image' if isinstance(c, list) else 'text'}}]})

        self.server = http.server.HTTPServer(('127.0.0.1', 0), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        env = unittest.mock.patch.dict(os.environ, {
            'OCTAVO_AI_URL': f'http://127.0.0.1:{self.server.server_port}/v1', 'OCTAVO_AI_MODEL': 'fake',
            'OCTAVO_LANG': 'en', 'XDG_CONFIG_HOME': str(self.d / 'conf')})
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop('OCTAVO_AI_KEY', None)
        from octavo import ai
        self.ai = ai
        # 開発者の PATH にある refolio は使わない（使うテストは偽物を置く）
        no_refolio = unittest.mock.patch.object(ai, 'refolio', lambda: None)
        no_refolio.start()
        self.addCleanup(no_refolio.stop)
        self.cfg = config.load(self.root / 'octavo.toml')

    def run_task(self, task, path, **kw):
        job = self.ai.prepare(self.cfg, self.ai.tasks(self.root)[task], path, **kw)
        self.ai.run(self.cfg, job, self.ai.endpoint(self.cfg))
        return job

    def test_proofreading_and_revising_take_the_writing_rules(self):
        rules = self.root / 'notes/writing/mine/rules/style.md'
        rules.parent.mkdir(parents=True)
        rules.write_text('## Short\nRule: Keep it short.\nFlag: xyz\n\n## Whole\nScope: document\n'
                         'Stage: revise\nRule: The conclusion answers the question.\n', encoding='utf-8')
        src = self.root / 'docs/pp/pp.md'
        self.run_task('proofread', src)
        sent = self.seen[-1][2]['messages'][1]['content']
        self.assertTrue(sent.startswith('# Rules to check'))
        self.assertIn('<!-- rule: mine/style#short -->', sent)
        self.assertNotIn('Flag:', sent)
        self.assertIn('The conclusion answers', sent)
        n = len(self.seen)
        job = self.run_task('revise', src)
        self.assertEqual(len(self.seen) - n, 2)                  # 文と段落の回、原稿全体の回
        self.assertEqual(job.output.read_text(encoding='utf-8').count('=== pass '), 2)
        self.assertNotIn('Keep it short', self.seen[-1][2]['messages'][1]['content'])

    def test_the_bundled_tasks_and_one_added_by_the_project(self):
        self.assertLessEqual({'proofread', 'summarize', 'ocr'}, set(self.ai.tasks(self.root)))
        (self.root / 'templates/ai').mkdir(parents=True)
        (self.root / 'templates/ai/tone.md').write_text(
            '---\ntitle: Tone\ninput: [text]\noutput: notes/ai/{name}.tone.md\n---\nCheck the tone.\n', encoding='utf-8')
        got = self.ai.tasks(self.root)['tone']
        self.assertEqual((got.title, got.inputs, got.prompt, got.layer), ('Tone', ('text',), 'Check the tone.', 'project'))

    def test_a_section_is_sent_and_the_answer_written_beside_nothing_it_owns(self):
        src = self.root / 'docs/pp/pp.md'
        before = src.read_text(encoding='utf-8')
        job = self.run_task('proofread', src, section='sec-intro')
        self.assertEqual(job.output, (self.root / 'notes/ai/pp.sec-intro.proofread.md').resolve())
        text = job.output.read_text(encoding='utf-8')
        self.assertTrue(text.startswith(self.ai.MARK))
        self.assertIn('text', text)
        path, headers, req = self.seen[-1]
        self.assertEqual(path, '/v1/chat/completions')
        self.assertEqual(req['model'], 'fake')
        self.assertIn('{#sec-intro}', req['messages'][1]['content'])
        self.assertNotIn('{#sec-analysis}', req['messages'][1]['content'])
        self.assertNotIn('Authorization', headers)
        self.assertEqual(src.read_text(encoding='utf-8'), before)
        self.run_task('proofread', src, section='sec-intro')            # 自分の書いたものは書き直す
        with self.assertRaises(self.ai.AIError):
            self.ai.prepare(self.cfg, self.ai.tasks()['proofread'], src, section='sec-nowhere')

    def test_it_never_writes_over_a_manuscript_or_a_file_of_yours(self):
        src = self.root / 'docs/pp/pp.md'
        task = self.ai.tasks()['proofread']
        with self.assertRaises(self.ai.AIError):
            self.ai.prepare(self.cfg, task, src, out=self.root / 'docs/pp/appendix.md')
        mine = self.root / 'notes/ai/pp.proofread.md'
        mine.parent.mkdir(parents=True)
        mine.write_text('my own notes\n', encoding='utf-8')
        with self.assertRaises(self.ai.AIError):
            self.ai.prepare(self.cfg, task, src)
        self.assertEqual(self.ai.prepare(self.cfg, task, src, force=True).output, mine.resolve())

    def test_lines_only(self):
        src = self.root / 'docs/pp/pp.md'
        job = self.ai.prepare(self.cfg, self.ai.tasks()['proofread'], src, lines=(2, 3))
        self.assertEqual(job.text, '\n'.join(src.read_text(encoding='utf-8').split('\n')[1:3]))

    def test_an_image_goes_as_an_image_and_private_files_stay_on_this_machine(self):
        img = self.root / 'refs/private/scan.png'
        img.parent.mkdir(parents=True)
        shutil.copy(self.root / 'assets/figures/trend.png', img)
        job = self.run_task('ocr', img)
        self.assertEqual(job.output, img.with_suffix('.md').resolve())
        content = self.seen[-1][2]['messages'][1]['content']
        self.assertTrue(content[0]['image_url']['url'].startswith('data:image/png;base64,'))
        far = self.ai.Endpoint('https://api.example.org/v1', 'm', 10)
        self.assertFalse(far.local)
        with self.assertRaises(self.ai.AIError):
            self.ai.run(self.cfg, self.ai.prepare(self.cfg, self.ai.tasks()['ocr'], img, force=True), far)
        self.assertTrue(self.ai.Endpoint('http://gpu.lab:8000/v1', 'm', 10, allow=('gpu.lab',)).local)
        self.assertTrue(self.ai.Endpoint('http://localhost:11434/v1', 'm', 10).local)
        self.assertTrue(self.ai.Endpoint('http://[::1]:8000/v1', 'm', 10).local)
        with self.assertRaises(self.ai.AIError):           # 画像を取らない仕事
            self.ai.prepare(self.cfg, self.ai.tasks()['proofread'], img)

    def test_the_key_comes_only_from_the_environment(self):
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_AI_KEY': 'k-123'}):
            self.run_task('proofread', self.root / 'docs/pp/pp.md', force=True)
        self.assertEqual(self.seen[-1][1].get('Authorization'), 'Bearer k-123')

    def test_check_and_the_cli(self):
        from octavo import cli
        got = self.ai.check(self.cfg)
        self.assertEqual((got['ok'], got['models'], got['local'], got['error']), (True, ['fake'], True, None))
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_AI_MODEL': 'other'}):
            self.assertIn('other', self.ai.check(self.cfg)['error'])
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            rc = cli.main(['ai', 'run', 'summarize', str(self.root / 'docs/pp/pp.md'), '--json',
                           '-c', str(self.root / 'octavo.toml')])
        self.assertEqual(rc, 0)
        got = json.loads(out.getvalue())
        self.assertTrue(got['ok'])
        self.assertTrue(Path(got['output']).name, 'pp.summary.md')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['ai', 'list', '--json', '-c', str(self.root / 'octavo.toml')])
        names = {x['name'] for x in json.loads(out.getvalue())['tasks']}
        self.assertIn('ocr', names)
        ts = ROOT / 'vscode-extension/src/ai.ts'
        self.assertLessEqual(PreviewContract.fields(self, 'AITask', ts),
                             set(json.loads(out.getvalue())['tasks'][0]))
        self.assertLessEqual(PreviewContract.fields(self, 'AIRunReport', ts), set(got))

    def test_no_ai_set(self):
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''}):
            with self.assertRaises(self.ai.AIError):
                self.ai.endpoint(self.cfg)
            self.assertFalse(self.ai.check(self.cfg)['ok'])

    def test_a_bad_address_in_the_config_is_refused(self):
        p = add_config(self.root / 'octavo.toml', ai_url='localhost:11434')
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            config.load(p)

    @unittest.skipUnless(shutil.which('pdftoppm') and shutil.which('typst'), 'pdftoppm / typst がない')
    def test_the_pages_of_a_pdf_go_one_by_one(self):
        pdf = self.d / 'two.pdf'
        typ = self.d / 'two.typ'
        typ.write_text('One\n#pagebreak()\nTwo\n', encoding='utf-8')
        subprocess.run(['typst', 'compile', str(typ), str(pdf)], check=True, capture_output=True)
        job = self.run_task('ocr', pdf, out=self.d / 'two.md')
        text = job.output.read_text(encoding='utf-8')
        self.assertIn('=== page 1 ===', text)
        self.assertIn('=== page 2 ===', text)


    # ---- 文字層の無い PDF は refolio text に任せる（Refolio は無くても動く）

    FAKE_REFOLIO = textwrap.dedent("""\
        import json, os, sys
        with open(os.environ['FAKE_LOG'], 'a', encoding='utf-8') as fh:
            fh.write(json.dumps(sys.argv[1:] + ['timeout=' + os.environ.get('REFOLIO_AI_TIMEOUT', '')]) + '\\n')
        mode = os.environ.get('FAKE_MODE', 'ok')
        if mode == 'old':
            sys.stderr.write("refolio: error: argument cmd: invalid choice: 'text'\\n")
            sys.exit(2)
        if mode == 'error':
            print(json.dumps({'event': 'error', 'message': 'pages 2 have no text layer'}))
            sys.exit(1)
        print(json.dumps({'event': 'progress', 'done': 1, 'total': 2, 'stage': 'ndlocr'}))
        print(json.dumps({'event': 'result', 'src': sys.argv[2], 'pages': 2,
                          'engines': {'1': 'layer', '2': 'ndlocr'}, 'out': None,
                          'text': '=== page 1 ===\\n\\nFirst\\n\\n=== page 2 ===\\n\\nSecond\\n'}, ensure_ascii=False))
        """)

    def fake_refolio(self, mode='ok'):
        script = self.d / 'fake_refolio.py'
        script.write_text(self.FAKE_REFOLIO, encoding='utf-8')
        log = self.d / 'refolio.log'
        for patch in (unittest.mock.patch.object(self.ai, 'refolio', lambda: 'refolio'),
                      unittest.mock.patch.object(self.ai, '_refolio_cmd', lambda: [sys.executable, str(script)]),
                      unittest.mock.patch.dict(os.environ, {'FAKE_LOG': str(log), 'FAKE_MODE': mode})):
            patch.start()
            self.addCleanup(patch.stop)
        return lambda: [json.loads(x) for x in log.read_text(encoding='utf-8').splitlines()] if log.exists() else []

    def scan(self, where='refs/scan.pdf'):
        pdf = self.root / where
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')        # pdftotext は読めない = 文字層が無い
        return pdf

    def test_transcribing_a_pdf_goes_to_refolio_with_the_local_ai_octavo_chose(self):
        calls = self.fake_refolio()
        job = self.run_task('ocr', self.scan(), out=self.d / 'scan.md')
        args = calls()[-1]
        url = f'http://127.0.0.1:{self.server.server_port}/v1'
        self.assertEqual(args[:5], ['text', str(self.root / 'refs/scan.pdf'), '--json', '--engine', 'auto'])
        self.assertEqual(args[5:], ['--ai-url', url, '--ai-model', 'fake', '--ai-allow', '', 'timeout=600'])
        text = job.output.read_text(encoding='utf-8')
        self.assertIn('| refolio (layer 1, ndlocr 1) |', text.splitlines()[0])
        self.assertIn('=== page 1 ===\n\nFirst', text)
        self.assertIn('=== page 2 ===\n\nSecond', text)
        self.assertEqual(self.seen, [])                          # Octavo 自身は何も送っていない

    def test_a_private_pdf_and_an_ai_elsewhere_use_ndlocr_only(self):
        calls = self.fake_refolio()
        pdf = self.scan('refs/private/scan.pdf')
        far = self.ai.Endpoint('https://api.example.org/v1', 'm', 10)
        job = self.ai.prepare(self.cfg, self.ai.tasks()['ocr'], pdf)
        self.ai.run(self.cfg, job, far)
        self.assertEqual(calls()[-1][3:], ['--engine', 'ndlocr', 'timeout='])  # 送り先を渡さない
        # 非公開でなければ、手元でない口には今までの道（Octavo がその口に送る）
        job = self.ai.prepare(self.cfg, self.ai.tasks()['ocr'], self.scan(), force=True)
        self.assertIsNone(self.ai._refolio_engine(job, far))
        # 口がどこにも無くても、文字起こしは refolio だけで済む（refolio は送り先を自分で確かめる）
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''}):
            self.ai.run(self.cfg, self.ai.prepare(self.cfg, self.ai.tasks()['ocr'], self.scan(), force=True), None)
        self.assertEqual(calls()[-1][3:], ['--engine', 'auto', 'timeout='])

    def test_a_scanned_pdf_is_read_by_refolio_before_a_summary(self):
        calls = self.fake_refolio()
        job = self.ai.prepare(self.cfg, self.ai.tasks()['summarize'], self.scan())
        self.assertTrue(job.scan)
        self.ai.run(self.cfg, job, self.ai.endpoint(self.cfg))
        self.assertEqual(calls()[-1][4], 'auto')
        self.assertIn('First', self.seen[-1][2]['messages'][1]['content'])   # 文字にしたものを AI へ
        self.assertIn('| fake |', job.output.read_text(encoding='utf-8').splitlines()[0])

    def test_without_refolio_or_with_an_old_one(self):
        with self.assertRaises(self.ai.AIError):                 # refolio が無い: 今までどおりの案内
            self.ai.prepare(self.cfg, self.ai.tasks()['summarize'], self.scan())
        self.fake_refolio('old')
        job = self.ai.prepare(self.cfg, self.ai.tasks()['summarize'], self.scan())
        with self.assertRaisesRegex(self.ai.AIError, '0.1.6'):
            self.ai.run(self.cfg, job, self.ai.endpoint(self.cfg))

    def test_an_error_from_refolio_is_reported(self):
        self.fake_refolio('error')
        job = self.ai.prepare(self.cfg, self.ai.tasks()['ocr'], self.scan(), out=self.d / 'x.md')
        with self.assertRaisesRegex(self.ai.AIError, 'no text layer'):
            self.ai.run(self.cfg, job, self.ai.endpoint(self.cfg))
        self.assertFalse((self.d / 'x.md').exists())


class SharedSettings(unittest.TestCase):
    """Priorwork・Refolio と共通の設定ファイル（~/.config/refolio/env）。三つのツールが同じ規則で読む。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.file = self.d / 'env'
        env = unittest.mock.patch.dict(os.environ, {'REFOLIO_CONFIG': str(self.file), 'OCTAVO_LANG': 'en',
                                                    'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''})
        env.start()
        self.addCleanup(env.stop)
        from octavo import sharedenv
        self.s = sharedenv

    def write(self, text):
        self.file.write_text(text, encoding='utf-8')
        if os.name != 'nt':
            self.file.chmod(0o600)

    def test_the_format(self):
        # Refolio・Priorwork のテストと同じ例: コメント・引用符・空の値・知らないキー・後の行が勝つ
        got = self.s.parse('# a comment\nAI_URL="http://localhost:11434/v1"\nAI_MODEL=\'gemma\'\n'
                           'EMPTY=\n  SPACED = x y  \nnot a line\nexport X=1\nUNKNOWN_KEY=kept\nAI_MODEL=later\n')
        self.assertEqual(got, {'AI_URL': 'http://localhost:11434/v1', 'AI_MODEL': 'later', 'EMPTY': '',
                               'SPACED': 'x y', 'UNKNOWN_KEY': 'kept'})
        self.file.write_bytes('﻿AI_URL=http://x\n'.encode('utf-8'))
        self.assertEqual(self.s.load(), {'AI_URL': 'http://x'})

    def test_where_the_file_is(self):
        self.assertEqual(self.s.path(), self.file)
        with unittest.mock.patch.dict(os.environ, {'REFOLIO_CONFIG': '', 'XDG_CONFIG_HOME': str(self.d / 'xdg')}):
            want = (self.d / 'xdg' if sys.platform.startswith('linux') else Path.home() / '.config')
            self.assertEqual(self.s.path(), want / 'refolio' / 'env')

    @unittest.skipIf(os.name == 'nt', 'POSIX の権限')
    def test_a_file_others_can_read_is_warned_about(self):
        self.write('AI_URL=http://localhost:1/v1\n')
        self.file.chmod(0o644)
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.s.load()
            self.s.load()
        self.assertEqual(err.getvalue().count('can be read by other users'), 1)   # 警告は1度だけ

    def test_ai_settings_come_after_the_environment_and_the_project(self):
        from octavo import ai
        root = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False)
        self.write('AI_URL=http://localhost:9/v1\nAI_MODEL=shared\nAI_TIMEOUT=30\nAI_ALLOW=gpu.lab, other\n'
                   'OCTAVO_AI_KEY=from-file\nAI_KEY=from-file\n')
        cfg = config.load(root / 'octavo.toml')
        with unittest.mock.patch.dict(os.environ, {'AI_URL': 'http://bare-env/v1', 'OCTAVO_AI_KEY': ''}):
            ep = ai.endpoint(cfg)
        self.assertEqual((ep.url, ep.model, ep.timeout, ep.allow, ep.key),
                         ('http://localhost:9/v1', 'shared', 30, ('gpu.lab', 'other'), None))
        self.assertEqual({k: v[1] for k, v in ai.settings(cfg).items()},
                         {'url': 'file', 'model': 'file', 'timeout': 'file', 'allow': 'file'})
        p = add_config(root / 'octavo.toml', ai_url='http://lab:8000/v1', ai_allow=['lab'], ai_timeout=99)
        cfg = config.load(p)
        ep = ai.endpoint(cfg)
        # プロジェクトが勝つ。手元とみなすホストは足し合わせない
        self.assertEqual((ep.url, ep.model, ep.timeout, ep.allow), ('http://lab:8000/v1', 'shared', 99, ('lab',)))
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_AI_URL': 'http://localhost:1/v1'}):
            self.assertEqual(ai.endpoint(cfg).url, 'http://localhost:1/v1')

    def test_doctor_says_where_settings_come_from_without_the_values(self):
        from octavo import doctor
        self.write('ZOTERO_API_KEY=secret-value\nAI_URL=http://localhost:9/v1\n')
        with unittest.mock.patch.dict(os.environ, {'ZOTERO_API_KEY': '', 'ZOTERO_USER_ID': '5'}):
            got = doctor.shared_settings()
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                doctor.shared_settings_report()
        self.assertEqual(got['zotero'], {'ZOTERO_API_KEY': 'file', 'ZOTERO_USER_ID': 'env'})
        self.assertEqual((got['exists'], got['ai']['AI_URL'], got['ai']['AI_MODEL']), (True, True, False))
        self.assertNotIn('secret-value', json.dumps(got) + out.getvalue())
        self.assertIn('ZOTERO_API_KEY: the shared file', out.getvalue())

class BibRekey(unittest.TestCase):
    """`octavo bib rekey FILE`: Zotero の側で付け替えた citation key（Priorwork の zotero-keys.json）に、
    原稿・付録・翻訳・notes/ の引用を合わせる。コードの中と、ほかのキーの一部は直さない。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', legacy=False)
        self.cfgp = self.root / 'octavo.toml'
        self.record = self.d / 'zotero-keys.json'
        self.record.write_text(json.dumps({'renamed': [
            {'key': 'A1', 'title': 'x', 'old': 'smith2009a', 'new': 'smith2009', 'at': '2026-12-21'},
            {'key': 'B2', 'title': 'y', 'old': 'lee2010b', 'new': 'lee2010', 'at': '2026-12-21'},
        ]}), encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *extra):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = cli.main(['bib', 'rekey', *extra, '-c', str(self.cfgp)])
        return code, out.getvalue()

    def test_rewrite_forms(self):
        from octavo import rekey
        m = {'smith2009a': 'smith2009'}
        text = ('As @smith2009a shows [-@smith2009a, p. 3; @other2001]. End @smith2009a.\n'
                'Braced @{smith2009a}, \\poscite{smith2009a}, not @smith2009ab nor @smith2009a.b '
                'nor mail@smith2009a nor `@smith2009a`.\n\n```\n@smith2009a\n```\n')
        got, n = rekey.rewrite(text, m)
        self.assertEqual(n, 5)
        self.assertEqual(got, text.replace('@smith2009a shows', '@smith2009 shows')
                         .replace('[-@smith2009a,', '[-@smith2009,').replace('End @smith2009a.', 'End @smith2009.')
                         .replace('@{smith2009a}', '@{smith2009}').replace('poscite{smith2009a}', 'poscite{smith2009}'))

    def test_record_is_followed_in_order(self):
        from octavo import rekey
        p = self.d / 'r.json'
        p.write_text(json.dumps({'renamed': [{'old': 'a', 'new': 'b'}, {'old': 'b', 'new': 'c'},
                                             {'old': 'x', 'new': 'y'}, {'old': 'y', 'new': 'x'}]}), encoding='utf-8')
        # 履歴をたどる: a も途中の b も c に。戻した y は x に（すでに y に直した原稿が戻る）
        self.assertEqual(rekey.read_map(p), {'a': 'c', 'b': 'c', 'y': 'x'})
        # Priorwork の --undo（逆向きの行を後ろに足す。undo は目印）: 直した原稿も直す前の原稿も同じに
        p.write_text(json.dumps({'renamed': [
            {'old': 'smith2009a', 'new': 'smith2009'},
            {'old': 'smith2009', 'new': 'smith2009a', 'undo': True}]}), encoding='utf-8')
        m = rekey.read_map(p)
        self.assertEqual(m, {'smith2009': 'smith2009a'})
        self.assertEqual(rekey.rewrite('[@smith2009] [@smith2009a]', m)[0], '[@smith2009a] [@smith2009a]')
        p.write_text(json.dumps({'k2001a': 'k2001'}), encoding='utf-8')
        self.assertEqual(rekey.read_map(p), {'k2001a': 'k2001'})

    def test_command_rewrites_manuscripts_and_notes(self):
        doc = next((self.root / 'docs').glob('*/*.md'))
        doc.write_text(doc.read_text(encoding='utf-8') + '\nSee @smith2009a and [@lee2010b].\n', encoding='utf-8')
        (self.root / 'notes').mkdir(exist_ok=True)
        note = self.root / 'notes' / 'n.md'
        note.write_text('memo @lee2010b\r\n', encoding='utf-8', newline='')
        before = doc.read_text(encoding='utf-8')
        code, out = self.run_cli(str(self.record), '--dry-run')
        self.assertEqual(code, 0, out)
        self.assertEqual(doc.read_text(encoding='utf-8'), before)  # 何も書かない
        code, out = self.run_cli(str(self.record))
        self.assertEqual(code, 0, out)
        self.assertIn('See @smith2009 and [@lee2010].', doc.read_text(encoding='utf-8'))
        self.assertEqual(note.read_bytes(), b'memo @lee2010\r\n')  # 改行はそのまま
        self.assertIn('octavo bib pull', out)                      # 新しいキーが .bib にまだ無い

    def test_bib_entries_only_with_the_flag(self):
        cfg = config.load(self.cfgp)
        bib = Path(cfg['bib_file'])
        bib.write_text('@article{smith2009a,\n  title={A}\n}\n\n@book{lee2010b,\n  title={B}\n}\n'
                       '@book{lee2010,\n  title={C}\n}\n', encoding='utf-8')
        self.run_cli(str(self.record))
        self.assertIn('@article{smith2009a,', bib.read_text(encoding='utf-8'))
        code, out = self.run_cli(str(self.record), '--bib')
        text = bib.read_text(encoding='utf-8')
        self.assertIn('@article{smith2009,', text)
        self.assertIn('@book{lee2010b,', text)                     # lee2010 がもうあるので直さない
        self.assertIn('lee2010b', out)

    def test_needs_a_file(self):
        code, out = self.run_cli()
        self.assertEqual(code, 2)


class ZoteroTidy(unittest.TestCase):
    """`octavo bib tidy`: メインのコレクションを原稿の節ごとに仕分け、引いていない文献は「非引用文献」へ。
    既定は計画だけ、`zotero_write: True` のときだけ `--apply` で書き換える。書き換えは文献の collections と、
    仕分けのコレクション（作る・Octavo が作って空になったものを消す）だけ。"""

    COLS = [{'key': 'M', 'data': {'name': 'Paper', 'parentCollection': False}},
            {'key': 'MS', 'data': {'name': 'Theory', 'parentCollection': 'M'}},
            {'key': 'S', 'data': {'name': 'Survey', 'parentCollection': False}}]

    @staticmethod
    def item(key, cite, cols, pinned=True):
        data = {'key': key, 'version': 7, 'collections': cols, 'title': f'Title {cite}'}
        if pinned:
            data['citationKey'] = cite
        return {'key': key, 'version': 7, 'data': data, 'biblatex': f'@article{{{cite},\n title={{T}}}}'}

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('paper', 'mypaper'),), example=False)
        self.root = self.d / 'p'
        src = next(self.root.glob('papers/*/paper.md'))
        src.write_text(src.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}\n', '# はじめに {#sec-intro}\n\nAs @kept and @wanted [-@nowhere] say, unlike @ghost.\n'),
            encoding='utf-8')
        self.items = {'M': [self.item('A', 'kept', ['M']), self.item('B', 'stale', ['M', 'S']),
                            self.item('C', 'loose', ['M'], pinned=False)],
                      'MS': [self.item('D', 'kept2', ['MS'])],
                      'S': [self.item('B', 'stale', ['M', 'S']), self.item('E', 'wanted', ['S'])]}
        # ライブラリ全体（/items/top）: 関連のコレクションに無い文献も
        self.items['top'] = [*self.items['M'], *self.items['MS'], *self.items['S'],
                             self.item('F', 'nowhere', [])]
        self.cols = [dict(c) for c in self.COLS]
        self.patches = []
        self.created = []
        self.removed = []
        self.reads = []
        self.deleted = []
        # ライブラリの写し（~/.cache/octavo/）は、この試しのフォルダに
        cache = unittest.mock.patch.dict(os.environ, {'XDG_CACHE_HOME': str(self.d / 'cache')})
        cache.start()
        self.addCleanup(cache.stop)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def web_get(self, path, params):
        self.reads.append((path, params.get('since')))
        if path == '/deleted':
            return json.dumps({'items': self.deleted}), 0
        if path == '/items/top' and params.get('since'):
            got = [it for it in self.items['top'] if it['version'] > params['since']]
            return json.dumps(got), len(got)
        if path == '/collections':
            return json.dumps(self.cols), len(self.cols)
        if path == '/items':                       # キーを固定していない文献の書き出しのキー
            want = params['itemKey'].split(',')
            got = list({it['key']: it for it in self.items['top'] if it['key'] in want}.values())
            return json.dumps(got), len(got)
        got = self.items.get(path.split('/')[2], [])
        return json.dumps(got), len(got)

    def create(self, name, parent):
        self.created.append((name, parent))
        return f'N{len(self.created)}'

    def mocks(self):
        from octavo import zotero
        return [unittest.mock.patch.object(zotero, 'credentials', lambda: ('k', '42')),
                unittest.mock.patch.object(zotero, '_web_get', self.web_get),
                unittest.mock.patch.object(zotero, '_web_patch',
                                           lambda item, version, data: self.patches.append((item, version, data))),
                unittest.mock.patch.object(zotero, '_web_create_collection', self.create),
                unittest.mock.patch.object(zotero, '_web_delete_collection',
                                           lambda key, version: self.removed.append((key, version)))]

    def run_cli(self, *extra, write=None):
        from octavo import cli, confedit, zotero
        cfgp = self.root / 'octavo.toml'
        confedit.set_value(cfgp, 'zotero_collection', 'Paper')
        confedit.set_value(cfgp, 'zotero_linked', 'Survey')
        if write is not None:
            confedit.set_value(cfgp, 'zotero_write', str(write))
        out = io.StringIO()
        with contextlib.ExitStack() as stack:
            for m in self.mocks():
                stack.enter_context(m)
            stack.enter_context(contextlib.redirect_stdout(out))
            stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
            code = cli.main(['bib', 'tidy', '--json', '-c', str(cfgp), *extra])
        del zotero, confedit
        return code, json.loads(out.getvalue().strip().splitlines()[-1])

    def record_path(self):
        from octavo import cli
        return cli.tidy_record_path(config.load(self.root / 'octavo.toml'))

    def record(self):
        return json.loads(self.record_path().read_text(encoding='utf-8'))

    def test_collection_names_follow_the_main_manuscript(self):
        """非引用文献 / Not cited は主の原稿（設定で最初の文書）の言語。プロジェクトの lang ではない。"""
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'pp'),), lang='en', legacy=False)
        src = root / 'docs/pp/pp.md'
        src.write_text(src.read_text(encoding='utf-8').replace('---\n', '---\nlang: ja\n', 1),
                       encoding='utf-8')
        cfg = config.load(root / 'octavo.toml')
        self.assertEqual(cfg['lang'], 'en')
        self.assertEqual(cli.main_lang(cfg), 'ja')

    def test_the_plan(self):
        code, got = self.run_cli()
        self.assertEqual(code, 0)
        self.assertEqual(got['main'], 'Paper')
        # 引いている文献は、引いている節へ（# Abstract が 01 なので、はじめには 02）
        intro = 'Paper / 02 はじめに'
        self.assertEqual([(x['key'], x['from'], x['where'], x['to']) for x in got['add']],
                         [('wanted', 'Survey', 'linked', [intro])])
        self.assertEqual([(x['key'], x['to']) for x in got['sort']], [('kept', [intro])])
        # 引いていない文献はメインから外さず「非引用文献」へ（下のコレクションも見る）
        self.assertEqual([(x['key'], x['to']) for x in got['uncited']],
                         [('kept2', ['Paper / 非引用文献']), ('stale', ['Paper / 非引用文献'])])
        self.assertNotIn('remove', got)
        self.assertEqual([x['key'] for x in got['unpinned']], ['loose'])         # 固定していないキーは動かさない
        self.assertEqual(got['not_found'], ['ghost', 'nowhere'])                 # ライブラリ全体は読まない
        self.assertEqual(got['create'], [intro, 'Paper / 非引用文献'])
        self.assertEqual(got['delete'], [])
        self.assertNotIn(('/items/top', None), self.reads)
        self.assertEqual((self.patches, self.created), ([], []))

    def test_the_whole_library_when_asked(self):
        code, got = self.run_cli('--library')
        self.assertEqual(code, 0)
        self.assertEqual([(x['key'], x['where']) for x in got['add']], [('nowhere', 'library'), ('wanted', 'linked')])
        self.assertEqual(got['not_found'], ['ghost'])
        self.assertIn(('/items/top', None), self.reads)

    def test_collections_are_read_once_then_only_what_changed(self):
        """初めてのコレクションはまるごと、そのあとはライブラリの中で変わった文献と消えた文献だけを読む。"""
        from octavo import zotero
        with unittest.mock.patch.object(zotero, 'credentials', lambda: ('k', '42')), \
                unittest.mock.patch.object(zotero, '_web_get', self.web_get):
            first = zotero.tidy_plan('Paper', 'Survey', ['kept', 'wanted'])
            self.assertEqual([x['key'] for x in first['add']], ['wanted'])
            self.assertIn(('/collections/S/items/top', None), self.reads)
            # Zotero 側で: E を消し、G（引いている）を Survey に足した
            self.items['top'] = [it for it in self.items['top'] if it['key'] != 'E']
            g = self.item('G', 'newone', ['S'])
            g['version'] = g['data']['version'] = 9
            self.items['top'].append(g)
            self.deleted = ['E']
            self.reads.clear()
            second = zotero.tidy_plan('Paper', 'Survey', ['kept', 'wanted', 'newone'])
        self.assertEqual(sorted(self.reads), [('/collections', None), ('/deleted', 7), ('/items/top', 7)])
        self.assertEqual([x['key'] for x in second['add']], ['newone'])
        self.assertEqual(second['not_found'], ['wanted'])

    def test_priorwork_marks_are_found_by_doi_and_near_keys_suggested(self):
        """原稿の @PRIORWORK:<DOI> は、関連のコレクションの同じ DOI の文献として足す計画に入る。
        見つからないキーに末尾だけ違うキーが Zotero にあれば、候補として出す。"""
        src = next(self.root.glob('papers/*/paper.md'))
        src.write_text(src.read_text(encoding='utf-8').replace(
            'unlike @ghost.', 'unlike @ghost and @PRIORWORK:10.1093/jopart/muy069 and @hofstede1990.'),
            encoding='utf-8')
        h = self.item('H', 'lee2019', ['S'])
        h['data']['DOI'] = 'https://doi.org/10.1093/JOPART/muy069'
        j = self.item('J', 'hofstede1990a', ['S'])
        self.items['S'] += [h, j]
        code, got = self.run_cli()
        self.assertEqual(code, 0, got)
        added = {x['key']: x for x in got['add']}
        self.assertEqual(added['lee2019'].get('mark'), 'PRIORWORK:10.1093/jopart/muy069')
        self.assertEqual(added['lee2019']['to'], ['Paper / 02 はじめに'])
        self.assertNotIn('PRIORWORK:10.1093/jopart/muy069', got['not_found'])
        self.assertIn('hofstede1990', got['not_found'])
        self.assertEqual(got['near'], {'hofstede1990': 'hofstede1990a'})
        # 印で選んでも、その文献を書き換えられる
        code, got = self.run_cli('--apply', write=True)
        self.assertIn('lee2019', got['done'])

    def test_apply_needs_zotero_write(self):
        code, got = self.run_cli('--apply')
        self.assertEqual(code, 1)
        self.assertIn('zotero_write', got['error'])
        self.assertEqual(self.patches, [])

    def test_apply_changes_only_the_collections(self):
        code, got = self.run_cli('--apply', '--library', write=True)
        self.assertEqual(code, 0, got)
        self.assertEqual(sorted(got['done']), ['kept', 'kept2', 'nowhere', 'stale', 'wanted'])
        self.assertEqual(self.created, [('02 はじめに', 'M'), ('非引用文献', 'M')])
        intro, uncited = 'N1', 'N2'
        self.assertIn(('F', 7, {'collections': [intro]}), self.patches)
        self.assertIn(('E', 7, {'collections': ['S', intro]}), self.patches)    # 調査にも残る
        self.assertIn(('A', 7, {'collections': [intro]}), self.patches)         # メインの直下から節へ
        self.assertIn(('B', 7, {'collections': ['S', uncited]}), self.patches)
        self.assertIn(('D', 7, {'collections': ['MS', uncited]}), self.patches)  # 自分で作った所属は残す
        self.assertTrue(all(set(d) == {'collections'} for _, _, d in self.patches))
        self.assertEqual(self.record()['made'], {'N1': 'Paper / 02 はじめに', 'N2': 'Paper / 非引用文献'})
        self.assertEqual(got['created'], ['Paper / 02 はじめに', 'Paper / 非引用文献'])

    def test_an_entry_cited_in_two_sections_goes_in_both(self):
        src = next(self.root.glob('papers/*/paper.md'))
        src.write_text(src.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}\n', '# 前の節\n\nAgain @kept.\n\n# はじめに {#sec-intro}\n'), encoding='utf-8')
        code, got = self.run_cli()
        self.assertEqual([(x['key'], x['to']) for x in got['sort']],
                         [('kept', ['Paper / 02 前の節', 'Paper / 03 はじめに'])])

    def test_settled_entries_are_left_alone_and_cited_ones_come_back(self):
        self.cols += [{'key': 'I', 'data': {'name': '02 はじめに', 'parentCollection': 'M'}},
                      {'key': 'U', 'data': {'name': '非引用文献', 'parentCollection': 'M'}}]
        self.items['M'] = [self.item('A', 'kept', ['U']), self.item('B', 'stale', ['U', 'S']),
                           self.item('E', 'wanted', ['I', 'S'])]
        self.items['MS'] = []
        for k in ('U', 'I'):
            self.items[k] = [it for it in self.items['M'] if k in it['data']['collections']]
        self.items['S'] = [self.items['M'][1], self.items['M'][2]]
        self.items['top'] = [*self.items['M'], *self.items['S']]
        code, got = self.run_cli()
        self.assertEqual([(x['key'], x['to']) for x in got['sort']], [('kept', ['Paper / 02 はじめに'])])
        self.assertEqual((got['add'], got['uncited'], got['create']), ([], [], []))

    def test_empty_collections_octavo_made_are_deleted(self):
        """見出しを変えると、前の題のコレクションが空になる。Octavo が作ったものだけを消す。"""
        self.cols += [{'key': 'OLD', 'version': 3, 'data': {'name': '02 前の題', 'parentCollection': 'M'}},
                      {'key': 'MINE', 'version': 4, 'data': {'name': '自分の', 'parentCollection': 'M'}}]
        self.items['OLD'] = [self.item('A', 'kept', ['OLD'])]
        self.items['M'] = [self.items['OLD'][0]]
        self.items['MS'] = []
        self.items['top'] = [self.items['OLD'][0], *self.items['S']]
        self.record_path().write_text(json.dumps({'made': {'OLD': 'Paper / 02 前の題', 'GONE': 'Paper / x'}}), encoding='utf-8')
        code, got = self.run_cli()
        self.assertEqual(got['delete'], ['Paper / 02 前の題'])                    # MINE は消さない
        code, got = self.run_cli('--apply', '--keys', 'kept', write=True)
        self.assertEqual(self.removed, [])                                       # 絞ったときは消さない
        self.patches.clear(), self.created.clear()
        code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 0, got)
        self.assertEqual(self.removed, [('OLD', 3)])
        self.assertEqual(got['deleted'], ['Paper / 02 前の題'])
        self.assertNotIn('OLD', self.record()['made'])
        self.assertNotIn('GONE', self.record()['made'])                          # もう無いものは忘れる

    def test_several_manuscripts_get_one_collection_each(self):
        from octavo import crossref as xref, zotero
        docs = [('a', xref.printed_sections('# One\n\n@x\n\n# Two\n\n# Three\n\n@y @x\n'), False),
                ('a', xref.printed_sections('# Extra\n\n@z\n', appendix=True), True),
                ('b', xref.printed_sections('Before @w.\n\n# Intro\n\n@x\n'), False)]
        self.assertEqual(zotero.section_paths(docs, 'en'),
                         [(('a', '01 One'), {'x'}), (('a', '03 Three'), {'x', 'y'}),
                          (('a', 'A1 Extra'), {'z'}), (('b', '00 Opening'), {'w'}),
                          (('b', '01 Intro'), {'x'})])
        self.assertEqual(zotero.section_paths(docs[:1], 'ja'),
                         [(('01 One',), {'x'}), (('03 Three',), {'x', 'y'})])

    def test_sections_are_numbered_as_in_the_handout(self):
        """番号はプリントの章番号: スライドだけの見出しは数えず（引用は前の章へ）、first_section に従い、
        `{.appendix}` から後ろは A1, A2, …。00 の章があれば、冒頭は「0 冒頭」で前に並ぶ。"""
        from octavo import crossref as xref, zotero
        src = ('Before @w.\n\n# Guidance\n\n@g\n\n# Hiring\n\n@h\n\n'
               '::: {.slides-only}\n# Reaction papers\n\n@r\n:::\n\n# Promotion\n\n@p\n\n'
               '# Notes {.appendix}\n\n@n\n')
        keep = {'print', 'doc', 'typst', 'pdf', 'handout'}
        got = xref.printed_sections(src, keep=keep, start=0)
        self.assertEqual([(n, t) for n, t, _ in got],
                         [(None, None), ('0', 'Guidance'), ('1', 'Hiring'), ('2', 'Promotion'), ('A1', 'Notes')])
        self.assertEqual(sorted(got[2][2]), ['h', 'r'])                          # スライドの節の引用は前の章へ
        self.assertEqual([p for p, _ in zotero.section_paths([('a', got, False)], 'en')],
                         [('0 Opening',), ('00 Guidance',), ('01 Hiring',), ('02 Promotion',), ('A1 Notes',)])

    def test_a_renumbered_section_is_renamed_not_made_again(self):
        """節の番号が変わっただけなら、Octavo の作ったコレクションの名前を変える（作り直さない）。"""
        from octavo import zotero
        _, got = self.run_cli()
        want = [c for c in got['create'] if 'はじめに' in c][0].split(' / ')[-1]
        self.cols += [{'key': 'OLD', 'version': 3, 'data': {'name': '09 はじめに', 'parentCollection': 'M'}}]
        self.items['OLD'] = [self.item('A', 'kept', ['OLD'])]
        self.items['M'] = [self.items['OLD'][0]]
        self.items['MS'] = []
        self.items['top'] = [self.items['OLD'][0], *self.items['S']]
        self.record_path().write_text(json.dumps({'made': {'OLD': 'Paper / 09 はじめに'}}), encoding='utf-8')
        code, got = self.run_cli()
        self.assertEqual(got['rename'], [{'from': 'Paper / 09 はじめに', 'to': f'Paper / {want}'}])
        self.assertNotIn(f'Paper / {want}', got['create'])
        self.assertEqual(got['delete'], [])
        renamed = []
        with unittest.mock.patch.object(zotero, '_web_rename_collection',
                                        lambda key, version, name: renamed.append((key, version, name))):
            code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 0, got)
        self.assertEqual(renamed, [('OLD', 3, want)])
        self.assertEqual(self.record()['made']['OLD'], f'Paper / {want}')
        self.assertNotIn(('A', 7, {'collections': ['OLD']}), self.patches)

    def test_apply_only_the_keys_given(self):
        code, got = self.run_cli('--apply', '--keys', 'wanted', write=True)
        self.assertEqual(got['done'], ['wanted'])
        self.assertEqual([p[0] for p in self.patches], ['E'])
        self.assertEqual(self.created, [('02 はじめに', 'M')])                   # 要るものだけ作る

    def test_a_read_only_key_stops_at_once(self):
        from octavo import zotero

        def refuse(name, parent):
            self.created.append(name)
            raise zotero.WriteRefused('no write access')
        cfgp = self.root / 'octavo.toml'
        from octavo import confedit
        confedit.set_value(cfgp, 'zotero_collection', 'Paper')
        confedit.set_value(cfgp, 'zotero_linked', 'Survey')
        with contextlib.ExitStack() as stack:
            for m in self.mocks():
                stack.enter_context(m)
            stack.enter_context(unittest.mock.patch.object(zotero, '_web_create_collection', refuse))
            plan = zotero.tidy_plan('Paper', 'Survey', ['kept', 'wanted'])
            done, failed = zotero.tidy_apply(plan)
        self.assertEqual((done, len(failed), len(self.created), self.patches), ([], 1, 1, []))

    def test_checkbib_points_at_tidy_for_a_missing_key(self):
        from octavo import confedit
        cfgp = self.root / 'octavo.toml'
        (self.root / 'literature.bib').write_text('@article{kept,\n author={A, B}, title={T}, year={2020}}\n',
                                                  encoding='utf-8')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            check.run(config.load(cfgp))
        self.assertNotIn('bib tidy', out.getvalue())
        confedit.set_value(cfgp, 'zotero_collection', 'Paper')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            check.run(config.load(cfgp))
        self.assertIn('bib tidy', out.getvalue())

    def test_no_main_collection(self):
        from octavo import zotero
        with unittest.mock.patch.object(zotero, 'credentials', lambda: ('k', '42')):
            with self.assertRaises(zotero.ZoteroError):
                zotero.tidy_plan(None, 'Survey', [])


class RPackageCheckCli(unittest.TestCase):
    """`octavo analysis missing|install <qmd>`: 拡張機能が .qmd を開いた・保存したときに使う。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=())

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *args):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = cli.main(['analysis', *args, '--json', '-c', str(self.root / 'octavo.toml')])
        return code, json.loads(out.getvalue().strip().splitlines()[-1])

    def test_missing_lists_what_the_qmd_uses(self):
        with unittest.mock.patch.object(envsetup, 'missing_packages', lambda root, q: ['quanteda.textplots']):
            code, got = self.run_cli('missing', 'analysis/analysis.qmd')
        self.assertEqual((code, got['ok'], got['missing'], got['renv']), (0, True, ['quanteda.textplots'], False))
        # 拡張機能（rpackages.ts）が読む欄
        ts = (ROOT / 'vscode-extension' / 'src' / 'rpackages.ts').read_text(encoding='utf-8')
        for field in ('ok', 'renv', 'missing', 'installed', 'failed', 'error'):
            self.assertIn(f'{field}', ts)

    def test_install_needs_renv(self):
        code, got = self.run_cli('install', 'analysis/analysis.qmd')
        self.assertEqual(code, 1)
        self.assertIn('octavo env', got['error'])
        (self.root / 'renv').mkdir()
        (self.root / 'renv' / 'activate.R').write_text('', encoding='utf-8')
        with unittest.mock.patch.object(envsetup, 'install_missing', lambda root, q: (['x'], [])):
            code, got = self.run_cli('install', 'analysis/analysis.qmd')
        self.assertEqual((code, got['installed']), (0, ['x']))


class WritingRules(unittest.TestCase):
    """octavo writing: ルール（writing/rules）とフレーズバンク（writing/phrases）の一覧。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=())
        self.home = self.d / 'conf'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def put(self, base, rel, text):
        p = base / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def test_project_files_override_the_users(self):
        from octavo import writing
        rule = '---\ntitle: 文体\nlang: ja\napplies: [paper]\n---\n\n## 一文一義\n\n規則: …\n\n## 受け身\n\n規則: …\n'
        self.put(self.home / 'octavo' / 'writing', 'rules/style.md', '## 古い\n')
        self.put(self.home / 'octavo' / 'writing', 'phrases/review.md', '## 流れ\n\n- 〈現象〉は…\n')
        self.put(self.root / 'writing', 'rules/style.md', rule)
        self.put(self.root / 'writing', 'rules/README.md', '# これは数えない\n')
        with unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(self.home)}):
            got = writing.collect(self.root)
        self.assertEqual([(f['title'], f['where'], f['entries'], f['applies']) for f in got['rules']],
                         [('文体', 'project', 2, ['paper'])])
        self.assertEqual([(f['where'], f['entries']) for f in got['phrases']], [('user', 1)])


class WritingPacks(unittest.TestCase):
    """octavo writing のパック: 重ね方（extends・設定・原稿の冒頭）、節、使わない項目、--print。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mypaper'),), legacy=False, example=False)
        self.home = self.d / 'conf'
        self.env = unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(self.home)})
        self.env.start()
        w = self.home / 'octavo' / 'writing'
        self.put(w / 'academic-en' / 'pack.md', '---\ntitle: General\n---\n')
        self.put(w / 'academic-en' / 'rules' / 'core.md',
                 '---\ntitle: Core\nlang: en\n---\n\n## One claim per sentence\n\nRule: one.\n\n'
                 '```\n## not an entry\n```\n\n## Active voice\n\nRule: active.\n')
        self.put(w / 'academic-en' / 'rules' / 'slides.md',
                 '---\napplies: [slides]\n---\n\n## Short bullets\n\nRule: short.\n')
        self.put(w / 'academic-en' / 'rules' / 'ja.md', '---\nlang: ja\n---\n\n## 一文一義\n\n規則: …\n')
        self.put(w / 'academic-en' / 'phrases' / 'intro.md',
                 '---\nsection: introduction\n---\n\n## Gap\n\n- Little is known about 〈x〉.\n')
        self.put(w / 'polisci' / 'pack.md', '---\nextends: academic-en\nsections: [case-selection]\n---\n')
        self.put(w / 'polisci' / 'rules' / 'causal.md', '## Causal words\n\nRule: careful.\n')
        self.put(w / 'polisci' / 'phrases' / 'results.md',
                 '---\nsection: [results, discussion]\n---\n\n## Effect\n\n- A one-unit increase …\n')
        self.put(w / 'polisci' / 'phrases' / 'cases.md',
                 '---\nsection: case-selection\n---\n\n## Picking\n\n- We select …\n')
        self.put(w / 'apsr' / 'rules' / 'house.md', '## APSR\n\nRule: apsr.\n')
        self.put(self.root / 'notes' / 'writing' / 'rules' / 'mine.md', '## Mine\n\nRule: mine.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Introduction\n\nText.\n\n'
                            '# Data and Methods\n\nText.\n\n# Results\n\n## Main table\n\n'
                            'Text.\n\n# Robustness {.appendix}\n\nText.\n', encoding='utf-8')

    def tearDown(self):
        self.env.stop()
        shutil.rmtree(self.d, ignore_errors=True)

    def put(self, p, text):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def cfg(self):
        return config.load(self.root / 'octavo.toml')

    def front(self, extra):
        text = self.src.read_text(encoding='utf-8')
        self.src.write_text(text.replace('lang: en\n', 'lang: en\n' + extra), encoding='utf-8')

    def select(self, section=None, **kw):
        from octavo import writing
        cfg = self.cfg()
        return writing.select(cfg, cfg.documents['mypaper'], section, **kw)

    def used(self, sel):
        return [f['id'] for f in sel['files'] if f['used']]

    def test_without_a_choice_every_pack_is_used_extends_first_local_last(self):
        sel = self.select()
        self.assertEqual(sel['packs'], ['academic-en', 'apsr', 'polisci', 'local'])
        # 論文・英語・節を言わないとき: 核のルールだけ（スライド用・日本語・節のフレーズは除く）
        self.assertEqual(self.used(sel), ['academic-en/core', 'apsr/house', 'polisci/causal', 'local/mine'])
        skipped = {f['id']: f['skipped'] for f in sel['files'] if not f['used']}
        self.assertEqual(skipped, {'academic-en/slides': 'applies', 'academic-en/ja': 'lang',
                                   'academic-en/intro': 'section', 'polisci/results': 'section',
                                   'polisci/cases': 'section'})

    def test_the_project_and_the_manuscript_choose_the_manuscript_wins(self):
        from octavo import confedit
        confedit.set_value(self.root / 'octavo.toml', 'writing', 'apsr')
        self.assertEqual(self.select()['packs'], ['apsr', 'local'])
        self.front('writing: [polisci]\n')
        sel = self.select()
        self.assertEqual(sel['packs'], ['academic-en', 'polisci', 'local'])     # extends が前に入る
        self.assertTrue(sel['chosen_here'])
        self.front('writing: [nope]\n'.replace('writing: [nope]', 'writing_off: [x]'))
        self.assertIn('nothing', ' '.join(self.select()['warnings']))

    def test_items_turned_off_in_the_project_and_the_manuscript_add_up(self):
        from octavo import confedit, writing
        confedit.set_value(self.root / 'octavo.toml', 'writing_off', 'academic-en/core#active-voice')
        self.front('writing_off: [local/mine]\n')
        sel = self.select()
        self.assertEqual(sel['off'], ['academic-en/core#active-voice', 'local/mine'])
        self.assertNotIn('local/mine', self.used(sel))
        text = writing.render(sel)
        self.assertIn('One claim per sentence', text)
        self.assertNotIn('Active voice', text)
        self.assertIn('## not an entry', text)          # ``` の中は項目に切らない（前の項目の本文）
        self.assertEqual(sel['warnings'], [])

    def test_a_section_brings_its_phrases_and_the_order_is_general_first(self):
        from octavo import writing
        sel = self.select('results')
        self.assertIn('polisci/results', self.used(sel))
        self.assertNotIn('academic-en/intro', self.used(sel))
        self.assertIn('polisci/cases', self.used(self.select('case-selection')))   # パックが足した節
        text = writing.render(sel)
        self.assertLess(text.index('One claim'), text.index('Causal words'))
        self.assertLess(text.index('Causal words'), text.index('Mine'))
        self.assertLess(text.index('Mine'), text.index('A one-unit increase'))     # ルールのあとにフレーズ
        with self.assertRaises(SystemExit):
            self.select('resluts')

    def test_the_heading_above_the_line_picks_the_section(self):
        from octavo import writing
        text = self.src.read_text(encoding='utf-8')
        known = writing.known_sections(writing.packs(self.root))
        line = lambda s: text.split('\n').index(s) + 1
        self.assertEqual(writing.section_at(text, 2, known), (None, None))          # 冒頭
        self.assertEqual(writing.section_at(text, line('# Introduction') + 2, known)[0], 'introduction')
        self.assertEqual(writing.section_at(text, line('# Data and Methods') + 2, known),
                         ('design', 'Data and Methods'))
        # ## Main table は節に当たらないので、上の # Results へさかのぼる
        self.assertEqual(writing.section_at(text, line('## Main table') + 2, known),
                         ('results', 'Results'))
        self.assertEqual(writing.section_at(text, len(text.split('\n')), known)[0], 'appendix')
        self.assertEqual(writing.section_at(text, 1, known, appendix=True)[0], 'appendix')
        self.assertEqual(writing.match_section('Theory and Hypotheses', known), 'theory')
        self.assertEqual(writing.match_section('Case Selection', known), 'case-selection')
        self.assertEqual(writing.match_section('Case Selection', list(writing.SECTIONS)), 'design')

    def test_unknown_sections_in_files_are_reported(self):
        from octavo import audit, writing
        self.put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'typo.md',
                 '---\nsection: resluts\n---\n\n## X\n')
        got = writing.collect(self.root)
        self.assertTrue(any('resluts' in w for w in got['warnings']))
        self.assertEqual([p['name'] for p in got['packs']], ['academic-en', 'apsr', 'polisci', 'local'])
        row = next(i for i in audit.collect(self.cfg()) if i.label == 'writing rules')
        self.assertFalse(row.ok)
        self.assertFalse(row.fatal)

    def test_the_cli_reads_the_file_and_line(self):
        from octavo import cli
        out = io.StringIO()
        text = self.src.read_text(encoding='utf-8')
        n = text.split('\n').index('# Results') + 3
        with contextlib.redirect_stdout(out):
            code = cli.main(['writing', '-c', str(self.root / 'octavo.toml'), '--file', str(self.src),
                             '--line', str(n), '--print', '--json'])
        self.assertEqual(code or 0, 0)
        got = json.loads(out.getvalue())
        self.assertEqual((got['doc'], got['section'], got['heading']), ('mypaper', 'results', 'Results'))
        self.assertIn('A one-unit increase', got['text'])
        for k in ('packs', 'chosen', 'chosen_here', 'sections', 'off', 'files', 'warnings'):
            self.assertIn(k, got)
        f = got['files'][0]
        for k in ('id', 'pack', 'kind', 'path', 'title', 'used', 'skipped', 'items', 'where'):
            self.assertIn(k, f)
        self.assertLessEqual({'title', 'slug', 'line', 'id', 'off', 'aliases', 'stage', 'scope', 'sections',
                              'skipped'}, set(f['items'][0]))

    def test_the_extension_reads_keys_the_cli_writes(self):
        from octavo import cli, writing
        ts = ROOT / 'vscode-extension' / 'src' / 'writing.ts'
        fields = lambda name: PreviewContract.fields(self, name, ts)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['writing', '-c', str(self.root / 'octavo.toml'), '--for', 'mypaper', '--all', '--json'])
        got = json.loads(out.getvalue())
        self.assertLessEqual(fields('WritingReport') - {'text'}, set(got) | {'heading'})
        self.assertLessEqual(fields('WritingFile'), set(got['files'][0]))
        self.assertLessEqual(fields('WritingItem'), set(got['files'][0]['items'][0]))
        packs = writing.collect(self.root)
        self.assertLessEqual(fields('PacksReport'), set(packs))
        self.assertLessEqual(fields('PackInfo'), set(packs['packs'][0]))

    def test_config_and_front_matter_take_lists(self):
        from octavo import confedit
        confedit.set_value(self.root / 'octavo.toml', 'writing', 'academic-en, polisci')
        self.assertEqual(self.cfg()['writing'], ['academic-en', 'polisci'])
        confedit.set_value(self.root / 'octavo.toml', 'writing', None)
        self.assertIsNone(self.cfg()['writing'])
        cfg = self.cfg()
        confedit.set_doc_value(cfg, cfg.documents['mypaper'], 'writing', 'apsr;polisci')
        self.assertIn('writing: [apsr, polisci]', self.src.read_text(encoding='utf-8'))
        self.assertEqual(self.select()['packs'], ['apsr', 'academic-en', 'polisci', 'local'])
        cfg = self.cfg()
        confedit.set_doc_value(cfg, cfg.documents['mypaper'], 'writing', 'none')
        self.assertEqual(self.select()['packs'], ['academic-en', 'apsr', 'polisci', 'local'])

    def test_the_older_flat_files_still_work(self):
        from octavo import writing
        got = writing.collect(self.root)
        self.assertEqual([(f['pack'], f['title']) for f in got['rules'] if f['pack'] == 'local'],
                         [('local', 'mine')])



    def test_a_missing_extends_is_reported_even_without_a_choice(self):
        from octavo import writing
        w = self.home / 'octavo' / 'writing'
        self.put(w / 'polisci' / 'pack.md', '---\nextends: [academic-en, nosuch]\n---\n')
        got = writing.collect(self.root)
        self.assertTrue(any('nosuch' in x for x in got['warnings']), got['warnings'])
        self.assertTrue(any('nosuch' in x for x in self.select()['warnings']))

    def test_writing_off_takes_a_file_name_alone(self):
        self.front('writing_off: [causal]\n')
        sel = self.select()
        self.assertNotIn('polisci/causal', self.used(sel))
        self.assertFalse(any('names nothing' in x for x in sel['warnings']), sel['warnings'])

    def test_a_kind_comes_only_from_files_this_manuscript_uses(self):
        """lang・applies が合わないファイルや外したファイルの種類は、名指しされても出さない。"""
        w = self.home / 'octavo' / 'writing'
        self.put(w / 'polisci' / 'phrases' / 'talk.md',
                 '---\napplies: [slides]\n---\n\n## Opening\n\n- Today 〈x〉.\n')
        sel = self.select(kinds=['polisci/talk#opening', 'polisci/results#effect'])
        self.assertEqual(sel['paragraph_kinds'], ['polisci/results#effect'])
        self.assertTrue(any('not used for this manuscript' in x for x in sel['warnings']), sel['warnings'])
        self.front('writing_off: [polisci/results#effect]\n')
        sel = self.select(kinds=['results#effect'])
        self.assertEqual(sel['paragraph_kinds'], [])

    def test_the_outline_marks_a_kind_this_manuscript_does_not_use(self):
        from octavo import paragraphs, writing
        self.front('writing_off: [polisci/results]\n')
        sel = self.select(every=True)
        text = '# Results\n\n<!-- para: polisci/results#effect | c -->\nText.\n\n<!-- para: nosuch#x | c -->\nText.\n'
        got = paragraphs.review(text, writing.kind_index(sel), sel['sections'],
                                every=writing.kind_index(sel, usable=False))
        self.assertEqual([r['problems'] for r in got['paragraphs']], [['unused-kind'], ['unknown-kind']])

    def test_contains_is_read_into_the_json(self):
        from octavo import paragraphs
        got = paragraphs.entry_fields('## Main\n\nWhen: w\nContains: the estimate; its size\n- Open: x 〈y〉.\n')
        self.assertEqual(got['contains'], 'the estimate; its size')
        self.assertEqual(got['when'], 'w')


class WritingFlags(unittest.TestCase):
    """ルールの `Flag:`（読み直す所）と、--section-only。"""

    setUp = WritingPacks.setUp
    tearDown = WritingPacks.tearDown
    put = WritingPacks.put
    cfg = WritingPacks.cfg

    def run_cli(self, *argv):
        from octavo import cli
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(list(argv[:1]) + ['-c', str(self.root / 'octavo.toml')] + list(argv[1:]))
        return code or 0, out.getvalue(), err.getvalue()

    def flagged(self):
        w = self.home / 'octavo' / 'writing' / 'polisci' / 'rules'
        self.put(w / 'causal.md',
                 '## Causal words\n\nRule: "effect" for a causal estimate only.\n'
                 'Flag: \\beffects?\\b\nFlag: `^(Moreover|Additionally),`\n\n'
                 '## Broken\n\nRule: x.\nFlag: (unclosed\n\n'
                 '```\nFlag: in-code\n```\n\n## Off\n\nRule: y.\n検出: 効果\n')
        self.put(w / 'results.md', '---\nsection: results\n---\n\n## Significant\n\n'
                                   'Rule: statistical only.\nFlag: (?i)\\bsignificant(ly)?\\b\n')
        self.src.write_text(
            '---\ntitle: The effect of X\nlang: en\n---\n\n# Introduction\n\n'
            'The effect is large.\nMoreover, it is significant.\nIt is, moreover, robust.\n'
            'See `effect` and {{effect_size}} and [@effect2020] and @fig-effect.\n'
            '<!-- the effect\nof effects -->\n\n```\neffect <- 1\n```\n\n'
            '## The effect {#sec-effect}\n\nNo hit: [a link](effect.html){.effect}.\n\n'
            '# Results\n\nSignificantly more. 効果がある。\n', encoding='utf-8')

    def test_flags_list_the_lines_rule_by_rule(self):
        self.flagged()
        code, out, err = self.run_cli('writing', '--for', 'mypaper', '--flags', '--json')
        self.assertEqual(code, 0)
        got = json.loads(out)
        rules = {r['id']: [(h['line'], h['match']) for h in r['hits']] for r in got['rules']}
        lines = self.src.read_text(encoding='utf-8').split('\n')
        at = lambda text: lines.index(text) + 1
        self.assertEqual(rules, {
            # 冒頭・コード・値・引用・ラベル・コメント・見出し・リンクの先には当てない
            'polisci/causal#causal-words': [(at('The effect is large.'), 'effect'),
                                            (at('Moreover, it is significant.'), 'Moreover,')],
            'polisci/causal#off': [(at('Significantly more. 効果がある。'), '効果')],
            # 節を決めたルールは、その節の行だけ（序論の significant には当てない）
            'polisci/results#significant': [(at('Significantly more. 効果がある。'), 'Significantly')]})
        self.assertEqual(got['count'], 4)
        self.assertEqual(len(got['warnings']), 1)                    # 壊れた正規表現は知らせて、続ける
        self.assertIn('Broken', got['warnings'][0])
        code, text, err = self.run_cli('writing', '--for', 'mypaper', '--flags')
        self.assertIn('Causal words  (polisci/causal#causal-words) — 2', text)
        self.assertIn('The effect is large.', text)
        self.assertIn('Broken', err)
        # 使わない項目の Flag は当てない
        add_config(self.root / 'octavo.toml', writing_off=['polisci/causal#off'])
        code, out, err = self.run_cli('writing', '--for', 'mypaper', '--flags', '--json')
        self.assertNotIn('polisci/causal#off', [r['id'] for r in json.loads(out)['rules']])

    def test_check_counts_them_without_failing(self):
        from octavo import audit
        self.flagged()
        items = audit.collect(self.cfg())
        row = next(i for i in items if i.label == 'places to reread')
        self.assertTrue(row.ok)                                      # --strict でも止めない
        self.assertIn('4 lines match', row.detail)
        self.assertIn('octavo revise mypaper', row.detail)
        rules = next(i for i in items if i.label == 'writing rules')
        self.assertFalse(rules.ok)                                   # 壊れた Flag は警告
        self.assertIn('Broken', rules.detail)

    def test_nothing_flagged_says_so(self):
        code, text, err = self.run_cli('writing', '--for', 'mypaper', '--flags')
        self.assertEqual(code, 0)
        self.assertIn('no line matches', text)
        self.assertFalse([i for i in __import__('octavo.audit', fromlist=['x']).collect(self.cfg())
                          if i.label == 'places to reread'])

    def test_a_heading_names_its_section_by_its_label(self):
        from octavo import writing
        known = writing.known_sections(writing.packs(self.root))
        text = ('# Adding Capacity When Work Rises {#sec-literature}\n\nA.\n\n'
                '## How Offices Respond {#sec-theory-2}\n\nB.\n\n'
                '# Where It All Comes From {#sec-data}\n\nC.\n\n'
                '# What We Did First {#sec-intro}\n\nD.\n\n'
                '# Results {#sec-design}\n\nE.\n\n'
                '# A Title With No Hint {#sec-other}\n\n## Deeper\n\nF.\n')
        at = lambda body: text.split('\n').index(body) + 1
        self.assertEqual([writing.section_at(text, at(x + '.'), known)[0] for x in 'ABCDEF'],
                         ['literature', 'theory', 'design', 'introduction',
                          'design',                      # ラベルは見出しの言葉より先
                          None])

    def test_a_heading_that_names_no_section_is_reported(self):
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\nBefore any heading.\n\n'
                            '# A Title With No Hint\n\nText.\n\n# Results\n\nText.\n', encoding='utf-8')
        lines = self.src.read_text(encoding='utf-8').split('\n')
        n = lines.index('# A Title With No Hint') + 3
        code, out, err = self.run_cli('writing', '--file', str(self.src), '--line', str(n), '--print')
        self.assertIn('"A Title With No Hint" names no section', err)
        self.assertIn('--section NAME', err)
        self.assertIn('names no section', out.split('\n# ')[0])        # 出力の頭にも（AI が読む）
        code, out, err = self.run_cli('writing', '--file', str(self.src), '--line', str(n), '--json')
        self.assertIn('names no section', json.loads(out)['no_section'])
        # 節を言えば出ない。節が決まる行、見出しより前の行でも出ない
        for extra in (['--line', str(n), '--section', 'results'], ['--line', str(len(lines) - 1)],
                      ['--line', '6']):
            code, out, err = self.run_cli('writing', '--file', str(self.src), *extra, '--json')
            self.assertIsNone(json.loads(out)['no_section'], extra)
            self.assertEqual(err, '')

    def test_section_only_leaves_out_what_is_always_read(self):
        code, full, _ = self.run_cli('writing', '--for', 'mypaper', '--section', 'results', '--print')
        code, only, _ = self.run_cli('writing', '--for', 'mypaper', '--section', 'results',
                                     '--section-only', '--print')
        self.assertIn('Rule: careful.', full)
        self.assertIn('## Effect', full)
        self.assertNotIn('Rule: careful.', only)
        self.assertNotIn('Rule: one.', only)
        self.assertIn('## Effect', only)
        self.assertIn('only the files for this section', only)
        self.assertLess(len(only), len(full))
        code, out, _ = self.run_cli('writing', '--for', 'mypaper', '--section', 'results',
                                    '--section-only', '--json')
        got = json.loads(out)
        self.assertTrue(got['section_only'])
        self.assertEqual({f['skipped'] for f in got['files'] if f['section'] == ['all'] and not f['excluded']},
                         {'always'})
        # 行から節を選んでもよい。節が決まらなければ言う
        n = self.src.read_text(encoding='utf-8').split('\n').index('## Main table') + 3
        code, only, _ = self.run_cli('writing', '--file', str(self.src), '--line', str(n),
                                     '--section-only', '--print')
        self.assertIn('## Effect', only)
        code, _, err = self.run_cli('writing', '--for', 'mypaper', '--section-only', '--print')
        self.assertEqual(code, 2)
        self.assertIn('--section-only needs the section', err)


class WritingRevise(unittest.TestCase):
    """推敲（octavo revise）、ルールの欄（Id・Stage・Scope・Section・Replaces・Count）、パックの点検、
    直しの材料（--harvest）、従の種類。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('paper', 'mypaper'),), legacy=False, example=False)
        env = unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(self.d / 'conf'), 'OCTAVO_LANG': 'en'})
        env.start()
        self.addCleanup(env.stop)
        self.w = self.root / 'notes' / 'writing'
        self.put(self.w / 'base' / 'pack.md', '---\ntitle: Base\n---\n')
        self.put(self.w / 'base' / 'rules' / 'style.md',
                 '---\ntitle: Style\n---\n\n'
                 '## Doubled hedges\nId: hedges\nStage: revise\nRule: Cut one of two hedges.\n'
                 'Bad: This may possibly hold.\nGood: This may hold.\nFlag: (?i)\\bmay possibly\\b\n'
                 'Count: `(?i)\\b(may|might|perhaps)\\b` per paragraph > 2\n\n'
                 '## Ends on the point\nScope: last-sentence\nRule: The last sentence states the point.\n'
                 'Flag: ^However\\b\n\n'
                 '## Significant\nStage: lookup\nRule: Statistical only.\nFlag: \\bsignificant\\b\n\n'
                 '## Results only\nSection: results\nRule: Report the estimate first.\n\n'
                 '## Old name\nRule: Parent rule.\n')
        self.put(self.w / 'child' / 'pack.md', '---\nextends: base\n---\n')
        self.put(self.w / 'child' / 'rules' / 'house.md',
                 '## House version\nReplaces: base/style#old-name\nRule: Child rule.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self.write('Regression discontinuity (RDD) is used here.\n'
                   'This may possibly hold, and it might perhaps be so, or may not.\n'
                   'However the data are thin.\n\n'
                   'This study uses RDD.\nThis study is short.\nThis study is done.\n')

    def put(self, p, text):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def write(self, intro, results='We find a significant effect.\n'):
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Introduction\n\n' + intro
                            + '\n# Results\n\n' + results, encoding='utf-8')

    def run_cli(self, *argv):
        from octavo import cli
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(list(argv[:1]) + ['-c', str(self.root / 'octavo.toml')] + list(argv[1:]))
        return code or 0, out.getvalue(), err.getvalue()

    def found(self, *extra):
        code, out, err = self.run_cli('revise', 'mypaper', '--json', *extra)
        self.assertEqual(code, 0, err)
        return json.loads(out)

    def line(self, text):
        return self.src.read_text(encoding='utf-8').split('\n').index(text) + 1

    def test_drafting_leaves_out_revise_rules_and_unmatched_lookups(self):
        code, out, _ = self.run_cli('writing', '--for', 'mypaper', '--section', 'introduction', '--print')
        self.assertNotIn('Doubled hedges', out)                  # Stage: revise
        self.assertNotIn('Results only', out)                    # Section: results（その項目だけ）
        self.assertNotIn('Old name', out)                        # child が置き換えた
        self.assertIn('House version', out)
        self.assertNotIn('Statistical only', out)                # lookup: 序論に significant は無い
        self.assertNotIn('Flag:', out)                           # Octavo だけが読む欄は渡さない
        self.assertNotIn('Scope:', out)
        self.assertIn('Ends on the point', out)
        code, out, _ = self.run_cli('writing', '--for', 'mypaper', '--section', 'results', '--print')
        self.assertIn('Results only', out)
        self.assertIn('Statistical only', out)                   # 結果の節に significant がある

    def test_a_stable_id_and_the_old_slug_as_an_alias(self):
        from octavo import writing
        cfg = config.load(self.root / 'octavo.toml')
        sel = writing.select(cfg, cfg.documents['mypaper'], every=True)
        items = {i['id']: i for f in sel['files'] for i in f['items']}
        self.assertIn('base/style#hedges', items)
        self.assertEqual(items['base/style#hedges']['aliases'], ['doubled-hedges'])
        cfg_file = add_config(self.root / 'octavo.toml', writing_off=['style#doubled-hedges'])
        cfg = config.load(cfg_file)
        sel = writing.select(cfg, cfg.documents['mypaper'], every=True)
        self.assertEqual(sel['warnings'], [])
        self.assertTrue(next(i for f in sel['files'] for i in f['items'] if i['id'] == 'base/style#hedges')['off'])

    def test_revise_lists_rules_counts_scopes_and_builtin_checks(self):
        got = self.found()
        rows = {(f['rule'], f['line']) for f in got['findings']}
        hedge = self.line('This may possibly hold, and it might perhaps be so, or may not.')
        self.assertIn(('base/style#hedges', hedge), rows)                          # Flag
        self.assertIn(('base/style#ends-on-the-point', self.line('However the data are thin.')), rows)
        self.assertIn(('base/style#significant', self.line('We find a significant effect.')), rows)
        self.assertIn(('octavo/repeated-opening', self.line('This study is done.')), rows)
        counts = [f for f in got['findings'] if f['check'] == 'count']
        self.assertEqual(len(counts), 1)
        self.assertIn('4 matches', counts[0]['note'])
        self.assertFalse(any(f['rule'] == 'octavo/abbreviation' for f in got['findings']))
        # 定義より前の略語、長い文、terms.csv の別表記
        self.write('This study uses RDD.\nA regression discontinuity design (RDD) follows, and it is the '
                   'design we use for every one of the many cases that we have in the sample here.\n'
                   'We use the dataset.\n')
        self.put(self.root / 'notes' / 'writing' / 'terms.csv', 'en,ja,variants\ndata set,データ,dataset\n')
        add_config(self.root / 'octavo.toml', revise_sentence_words=20)
        got = {f['rule']: f for f in self.found()['findings']}
        self.assertEqual(got['octavo/abbreviation']['line'], self.line('This study uses RDD.'))
        self.assertIn('octavo/long-sentence', got)
        self.assertEqual(got['octavo/term-variant']['match'], 'dataset')

    def test_japanese_endings_and_openings(self):
        from octavo import revise
        self.write('本稿は分析である。結果は明確である。意味は大きいである。\n\n'
                   'また、一つ目。\n\nまた、二つ目。\n\nまた、三つ目。\n')
        got = self.found()['findings']
        self.assertTrue(any(f['rule'] == 'octavo/repeated-ending' and f['match'] == 'ある' for f in got))
        self.assertTrue(any(f['rule'] == 'octavo/repeated-opening' and f['match'] == 'また、' for f in got))
        self.assertEqual(revise._ending('分析を示した。」'), 'した')

    def test_passes_are_recorded_and_judged(self):
        self.run_cli('revise', 'mypaper')                                 # 1回目: 全部が新しい
        got = self.found()
        self.assertTrue(all(f['state'] == 'seen' for f in got['findings']))
        rep = next(f for f in got['findings'] if f['rule'] == 'octavo/repeated-opening')
        code, _, err = self.run_cli('revise', 'mypaper', '--fine', rep['key'][:6])
        self.assertEqual(code, 0, err)
        self.assertNotIn(rep['key'], [f['key'] for f in self.found()['findings']])
        self.assertIn(rep['key'], [f['key'] for f in self.found('--all')['findings']])
        # 段落を直すと: その段落の指摘は「直した」、残った文の指摘は同じ指摘のまま
        text = self.src.read_text(encoding='utf-8').replace(
            'This may possibly hold, and it might perhaps be so, or may not.', 'This holds.')
        self.src.write_text(text, encoding='utf-8')
        got = self.found()
        self.assertEqual(got['changed'], 1)
        states = {f['rule']: f['state'] for f in got['findings']}
        self.assertEqual(states['base/style#ends-on-the-point'], 'seen')
        self.assertNotIn('base/style#hedges', states)
        self.run_cli('revise', 'mypaper')
        code, _, err = self.run_cli('revise', 'mypaper', '--verdict', 'base/style#hedges',
                                    str(self.line('This holds.')), 'fine', '--note', 'one hedge is fine')
        self.assertEqual(code, 0, err)
        code, out, _ = self.run_cli('writing', '--stats', '--json')
        rows = {r['rule']: r for r in json.loads(out)['rules']}
        self.assertEqual((rows['base/style#hedges']['found'], rows['base/style#hedges']['fixed'],
                          rows['base/style#hedges']['fine']), (2, 2, 1))
        self.assertEqual(rows['octavo/repeated-opening']['fine'], 1)
        rec = json.loads((self.src.parent / 'revise.json').read_text(encoding='utf-8'))
        self.assertEqual(len(rec['mypaper']['passes']), 2)
        code, _, err = self.run_cli('revise', 'mypaper', '--verdict', 'x', 'abc', 'fine')
        self.assertEqual(code, 2)

    def test_print_hands_over_rules_and_only_the_changed_paragraphs(self):
        code, out, _ = self.run_cli('revise', 'mypaper', '--print')
        self.assertIn('<!-- rule: base/style#hedges -->', out)
        self.assertIn('Doubled hedges', out)
        self.assertNotIn('Old name', out)
        self.assertIn('| However the data are thin.', out)
        self.assertIn('Places Octavo found', out)
        code, out, _ = self.run_cli('revise', 'mypaper', '--print')
        self.assertIn('| However the data are thin.', out)                 # 本文が同じ回は飛ばして比べる
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('This study is done.', 'It is done.'),
                            encoding='utf-8')
        code, out, _ = self.run_cli('revise', 'mypaper', '--print', '--section', 'introduction')
        self.assertIn('| It is done.', out)
        self.assertNotIn('| However the data', out)
        code, out, _ = self.run_cli('revise', 'mypaper', '--print', '--json', '--no-record')
        self.assertEqual(json.loads(out)['passes'][0]['scope'], 'text')

    def test_the_pack_check_tries_each_flag_on_its_examples(self):
        from octavo import writing
        self.put(self.w / 'base' / 'rules' / 'bad.md',
                 '## Misses\nRule: x.\nFlag: \\bnever\\b\nBad: it happens\nGood: it never happens\n\n'
                 '## Wrong\nStage: later\nScope: page\nStage: lookup\nReplaces: nowhere#x\nCount: oops\n')
        found = writing.check_packs(writing.packs(self.root))
        text = [(x['id'], x['level'], x['problem']) for x in found]
        self.assertIn(('base/bad#misses', 'problem', 'the Flag misses the Bad example: it happens'), text)
        self.assertIn(('base/bad#misses', 'note', 'the Flag matches the Good example: it never happens'), text)
        wrong = [p for i, _, p in text if i == 'base/bad#wrong']
        self.assertEqual(len(wrong), 5, wrong)
        # プロジェクトの外から
        code, out, err = self.run_cli('writing', '--check', '--pack-dir', str(self.w), '--json')
        self.assertEqual(code, 1)
        self.assertEqual(json.loads(out)['packs'], ['base', 'child'])
        from octavo import cli
        with contextlib.redirect_stdout(io.StringIO()) as out:
            code = cli.main(['writing', '--check', '--pack-dir', str(self.w / 'child')])
        self.assertEqual(code, 1)                                   # 親の無い子だけ: Replaces の先が無い
        self.assertIn('Replaces base/style#old-name', out.getvalue())
        from octavo import audit
        rows = {i.label: i for i in audit.collect(config.load(self.root / 'octavo.toml'))}
        self.assertIn('octavo writing --check', rows['writing rules'].detail)

    def test_secondary_kinds(self):
        from octavo import paragraphs
        self.put(self.w / 'base' / 'phrases' / 'results.md',
                 '## Main\n- We find 〈x〉.\nContains: the estimate\n\n## Robust\n- The result holds.\n'
                 'Contains: the check\n')
        self.write('Text.\n', '<!-- para: base/results#main + base/results#robust | It holds -->\n'
                              'We find a big effect.\n')
        p = paragraphs.parse(self.src.read_text(encoding='utf-8'))[-1]
        self.assertEqual((p['kind'], p['also']), ('base/results#main', ['base/results#robust']))
        code, out, _ = self.run_cli('writing', '--file', str(self.src), '--line',
                                    str(self.line('We find a big effect.')), '--print')
        self.assertIn('We find 〈x〉', out)
        self.assertIn('The result holds', out)
        code, out, _ = self.run_cli('outline', 'mypaper', '--paragraphs', '--contains')
        self.assertIn('base/results#main + base/results#robust', out)
        self.assertIn('the check', out)

    def test_the_extension_reads_keys_the_cli_writes(self):
        ts = ROOT / 'vscode-extension/src/revise.ts'
        got = self.found()
        self.assertLessEqual(PreviewContract.fields(self, 'ReviseReport', ts), set(got))
        self.assertLessEqual(PreviewContract.fields(self, 'ReviseFinding', ts), set(got['findings'][0]))
        self.assertIn("'revise', doc, '--json'", ts.read_text(encoding='utf-8'))

    @unittest.skipUnless(shutil.which('git'), 'git is not installed')
    def test_harvest_pairs_the_revised_sentences(self):
        run = lambda *a: subprocess.run(['git', '-C', str(self.root), *a], capture_output=True, check=True)
        run('init', '-q')
        run('add', '-A')
        run('-c', 'user.email=a@b', '-c', 'user.name=a', 'commit', '-qm', 'draft')
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('This study is short.', 'It is short.'),
                            encoding='utf-8')
        code, out, err = self.run_cli('writing', '--harvest', 'HEAD', '--json')
        self.assertEqual(code, 0, err)
        self.assertEqual([(p['before'], p['after']) for p in json.loads(out)['pairs']],
                         [('This study is short.', 'It is short.')])
        code, out, _ = self.run_cli('writing', '--harvest', 'HEAD')
        self.assertIn('- Before: This study is short.', out)
        code, _, err = self.run_cli('writing', '--harvest', 'no-such-ref')
        self.assertEqual(code, 2)


@unittest.skipUnless(shutil.which('git'), 'git is not installed')
class WritingPackVersions(unittest.TestCase):
    """`writing: ['名前@版']`: パックを git の版（タグ）から読む。パックを直し続けても、版を書いた
    原稿は同じルールのまま。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('paper', 'mypaper'),), legacy=False, example=False)
        env = unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(self.d / 'conf'),
                                                    'XDG_CACHE_HOME': str(self.d / 'cache'),
                                                    'OCTAVO_LANG': 'en'})
        env.start()
        self.addCleanup(env.stop)
        # パックは別のリポジトリにあり、~/.config/octavo/writing からリンクされている
        self.repo = self.d / 'packs'
        self.put(self.repo / 'base' / 'pack.md', '---\ntitle: Base\n---\n')
        self.put(self.repo / 'base' / 'rules' / 'style.md', '## Short\nRule: Old base rule.\n')
        self.put(self.repo / 'house' / 'pack.md', '---\nextends: base@v1\n---\n')
        self.put(self.repo / 'house' / 'rules' / 'house.md', '## House\nRule: Old house rule.\n')
        self.git('init', '-q')
        self.commit('v1')
        self.git('tag', 'base@v1')
        self.git('tag', 'v1')
        self.put(self.repo / 'base' / 'rules' / 'style.md', '## Short\nRule: New base rule.\n')
        self.put(self.repo / 'house' / 'rules' / 'house.md', '## House\nRule: New house rule.\n')
        self.commit('v2')
        self.git('tag', 'base@v2')
        (self.d / 'conf' / 'octavo').mkdir(parents=True)
        try:
            (self.d / 'conf' / 'octavo' / 'writing').symlink_to(self.repo, target_is_directory=True)
        except OSError:
            shutil.copytree(self.repo, self.d / 'conf' / 'octavo' / 'writing')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'

    def put(self, p, text):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def git(self, *args):
        subprocess.run(['git', '-C', str(self.repo), *args], check=True, capture_output=True)

    def commit(self, msg):
        self.git('add', '-A')
        self.git('-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-qm', msg)

    def uses(self, writing):
        self.src.write_text(f'---\ntitle: T\nlang: en\nwriting: {writing}\n---\n\n# Introduction\n\nText.\n',
                            encoding='utf-8')
        self.n = getattr(self, 'n', 0) + 1                  # 前の冒頭の控えを使わせない（同じ大きさ・同じ秒）
        os.utime(self.src, (1_700_000_000 + self.n, 1_700_000_000 + self.n))
        from octavo import cli
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(['writing', '-c', str(self.root / 'octavo.toml'), '--for', 'mypaper', '--print'])
        self.assertEqual(code or 0, 0, err.getvalue())
        return out.getvalue(), err.getvalue()

    def test_a_pinned_pack_is_read_from_its_tag(self):
        out, err = self.uses('[base@v1]')
        self.assertIn('Old base rule.', out)
        self.assertNotIn('New base rule.', out)
        self.assertIn('base@v1', out)
        self.assertEqual(err, '')
        out, _ = self.uses('[base@v2]')
        self.assertIn('New base rule.', out)
        out, _ = self.uses('[base]')                        # 版を書かなければ今のフォルダ
        self.assertIn('New base rule.', out)

    def test_a_plain_tag_and_a_pin_in_extends(self):
        out, _ = self.uses('[house@v1]')                    # house@v1 のタグは無いので v1
        self.assertIn('Old house rule.', out)
        self.assertIn('Old base rule.', out)                # extends: base@v1
        out, _ = self.uses('[base@v2, house@v1]')           # writing に書いた版が勝つ
        self.assertIn('New base rule.', out)
        self.assertIn('Old house rule.', out)

    def test_a_missing_version_uses_nothing_and_says_so(self):
        out, err = self.uses('[base@v9]')
        self.assertNotIn('base rule', out)
        self.assertIn('no version v9', err)

    def test_the_project_layers_over_a_pinned_pack(self):
        self.put(self.root / 'notes' / 'writing' / 'base' / 'rules' / 'local.md', '## Local\nRule: Project rule.\n')
        out, _ = self.uses('[base@v1]')
        self.assertIn('Old base rule.', out)
        self.assertIn('Project rule.', out)

    def test_the_listing_shows_the_versions(self):
        cfg = add_config(self.root / 'octavo.toml', writing=['base@v1'])
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            cli.main(['writing', '-c', str(cfg), '--json'])
        packs = {p['name']: p for p in json.loads(out.getvalue())['packs']}
        self.assertEqual(packs['base']['versions'], ['v1', 'v2'])
        self.assertEqual(packs['base']['pin'], 'v1')
        self.assertTrue(packs['base']['commit'])


class ParagraphPlan(unittest.TestCase):
    """段落の構成表: <!-- para: 種類 | 主張 -->、octavo writing --kind / --line、outline --paragraphs。"""

    setUp = WritingPacks.setUp
    tearDown = WritingPacks.tearDown
    put = WritingPacks.put
    cfg = WritingPacks.cfg

    PLAN = ('---\ntitle: T\nlang: en\n---\n\n# Results\n\n## Main table\n\n'
            '<!-- para: polisci/results#effect | The effect is large -->\n'
            'For example, the effect is large. It is e.g. bigger than X.\n\n'
            '<!-- para: cases#picking |\n  We picked well -->\n'
            'For example, we picked well.\n'
            '<!-- para: results#efect | joined -->\nJoined text.\n\n'
            '<!-- para: | a claim, no kind yet -->\n\n'
            'Unmarked paragraph. Second.\n\n- a list item\n\n'
            '```\n<!-- para: x#y | in code -->\n```\n')

    def write_plan(self):
        self.put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md',
                 '---\nsection: [results, discussion]\n---\n\n## Effect\n\nWhen: an estimate.\n'
                 '- Open: Table 〈2〉 reports 〈X〉.\n- Body: For example, 〈X〉.\n'
                 '- Close: This is consistent with 〈H1〉.\n\n## Other\n\n- Body: Other.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self.src.write_text(self.PLAN, encoding='utf-8')
        return self.PLAN.split('\n')

    def run_cli(self, *argv):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(list(argv[:1]) + ['-c', str(self.root / 'octavo.toml')] + list(argv[1:]))
        return code or 0, out.getvalue()

    def test_marks_are_read_with_their_paragraphs(self):
        from octavo import paragraphs as P
        got = P.parse(self.PLAN)
        rows = [(p['kind'], p['claim'], p['body_line'] is not None, p['prose'], p['joined']) for p in got]
        self.assertEqual(rows, [
            ('polisci/results#effect', 'The effect is large', True, True, False),
            ('cases#picking', 'We picked well', True, True, False),     # 2行にわたるコメント
            ('results#efect', 'joined', True, True, True),             # 本文の直後のコメント
            ('', 'a claim, no kind yet', False, False, False),         # 本文はまだ無い
            (None, None, True, True, False),                           # 印の無い段落
            (None, None, True, False, False),                          # 箇条書き
            (None, None, True, False, False)])                         # コードの中の印は読まない
        self.assertEqual(got[0]['heading'], 'Main table')
        lines = self.PLAN.split('\n')
        n = lines.index('For example, we picked well.') + 1
        self.assertEqual(P.at_line(got, n)['kind'], 'cases#picking')
        self.assertEqual(P.first_sentence(got[0]['body']), 'For example, the effect is large.')
        self.assertEqual(P.first_sentence('It is e.g. bigger. Next.'), 'It is e.g. bigger.')
        self.assertEqual(P.first_sentence('日本語の文。次の文。'), '日本語の文。')

    def test_the_mark_on_the_line_picks_only_that_kind(self):
        lines = self.write_plan()
        n = lines.index('<!-- para: polisci/results#effect | The effect is large -->') + 2
        code, out = self.run_cli('writing', '--file', str(self.src), '--line', str(n), '--print', '--json')
        self.assertEqual(code, 0)
        got = json.loads(out)
        self.assertEqual(got['section'], 'results')
        self.assertEqual(got['paragraph_kinds'], ['polisci/results#effect'])
        self.assertEqual(got['paragraph']['claim'], 'The effect is large')
        self.assertIn('## Effect', got['text'])
        self.assertNotIn('## Other', got['text'])
        self.assertIn('Rule: careful.', got['text'])                   # ルールは今までどおり
        self.assertIn('most sentences need none', got['text'])
        item = next(i for f in got['files'] for i in f['items'] if i.get('picked'))
        self.assertEqual([x['position'] for x in item['lines']], ['open', 'body', 'close'])
        self.assertEqual(item['when'], 'an estimate.')
        # 別の節のファイルの種類も（ファイルをまたいで）
        code, out = self.run_cli('writing', '--file', str(self.src), '--line',
                                 str(lines.index('For example, we picked well.') + 1), '--print')
        self.assertIn('## Picking', out)
        self.assertNotIn('## Effect', out)
        # 印の無い段落では節で絞る
        code, out = self.run_cli('writing', '--file', str(self.src), '--line',
                                 str(lines.index('Unmarked paragraph. Second.') + 1), '--print')
        self.assertIn('## Effect', out)
        self.assertIn('## Other', out)

    def test_kind_names_kinds_and_a_typo_is_reported(self):
        self.write_plan()
        code, out = self.run_cli('writing', '--for', 'mypaper', '--kind', 'results#efect', '--json')
        got = json.loads(out)
        self.assertEqual(got['paragraph_kinds'], [])
        self.assertIn('results#effect', ' '.join(got['warnings']))
        code, out = self.run_cli('writing', '--for', 'mypaper', '--kind', 'intro#gap',
                                 '--kind', 'polisci/results#other', '--print')
        self.assertIn('## Gap', out)
        self.assertIn('## Other', out)
        self.assertNotIn('## Effect', out)

    def test_outline_lists_the_plan_and_marks_problems(self):
        self.write_plan()
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual(code, 0)
        doc = json.loads(out)[0]
        rows = [(r['kind'], r['problems']) for r in doc['paragraphs']]
        self.assertEqual(rows, [('polisci/results#effect', []), ('cases#picking', []),
                                ('results#efect', ['unknown-kind', 'joined']),
                                ('', ['no-kind', 'no-text']), (None, ['no-kind'])])
        self.assertIn('results#effect', doc['paragraphs'][2]['near'])
        self.assertEqual(doc['paragraphs'][0]['first_sentence'], 'For example, the effect is large.')
        # 同じ見出しの下で "For example, 〈X〉." を2回
        self.assertEqual([(r['id'], len(r['lines'])) for r in doc['repeats']],
                         [('polisci/results#effect', 2)])
        code, text = self.run_cli('outline', 'mypaper', '--paragraphs')
        self.assertIn('[unknown kind]', text)
        self.assertIn('claim: The effect is large', text)

    def test_a_frame_must_be_used_word_for_word(self):
        from octavo import paragraphs as P
        hit = lambda frame, sentence: bool(P.frame_pattern(frame).search(sentence))
        robust = 'The 〈results〉 〈hold / remain similar〉 when 〈X〉.'
        self.assertFalse(hit(robust, 'The same pattern holds when we drop Tokyo.'))   # holds は hold でない
        self.assertTrue(hit(robust, 'The estimates remain similar when we drop Tokyo [@a].'))
        share = 'Of the 〈N units〉, 〈P〉 percent 〈X〉.'
        self.assertFalse(hit(share, 'The share averaged 30 of the units at 40 percent.'))  # 文の頭でない
        self.assertTrue(hit(share, 'Of the 52 divisions, 40 percent were redrawn.'))
        finding = 'The 〈results / findings〉 〈show / suggest / indicate〉 that 〈X〉.'
        self.assertFalse(hit(finding, 'The data show that it holds.'))               # 選ぶ言葉の外
        self.assertTrue(hit(finding, 'The findings suggest that it holds.'))
        self.assertTrue(hit('In other words,', 'In other words, it holds.'))         # 文の一部の型
        self.assertIsNone(P.frame_pattern('〈X〉, as 〈H1〉.'))                         # 言葉が1語だけ
        self.assertEqual(P.sentences('It is e.g. bigger. Next one.'), ['It is e.g. bigger.', 'Next one.'])

    def test_frames_count_only_in_their_own_section(self):
        self.write_plan()
        self.put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'abstract.md',
                 '---\nsection: abstract\n---\n\n## State the finding\n\n'
                 '- Body: The 〈results / findings〉 〈show / suggest〉 that 〈X〉.\n')
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Hypotheses\n\n'
                            'The results show that it rose. The results show that it fell.\n\n'
                            '# Results\n\nFor example, A.\n\nFor example, B.\n', encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        got = json.loads(out)[0]['repeats']
        self.assertEqual([(r['id'], r['section']) for r in got], [('polisci/results#effect', 'results')])

    def test_the_same_kind_is_noted_only_from_the_third_in_a_row(self):
        self.write_plan()
        mark = '<!-- para: polisci/results#effect | c -->\nText {}.\n\n'
        self.src.write_text('# Results\n\n' + ''.join(mark.format(i) for i in range(3)), encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        rows = json.loads(out)[0]['paragraphs']
        self.assertEqual([r['problems'] for r in rows], [[], [], ['same-kind']])

    def test_a_kind_that_says_repeat_is_not_noted(self):
        self.write_plan()
        f = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md'
        f.write_text(f.read_text(encoding='utf-8').replace('When: an estimate.\n',
                                                           'When: an estimate.\nRepeat: yes\n'),
                     encoding='utf-8')
        mark = '<!-- para: polisci/results#effect | c -->\nText {}.\n\n'
        self.src.write_text('# Results\n\n' + ''.join(mark.format(i) for i in range(4)), encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual([r['problems'] for r in json.loads(out)[0]['paragraphs']], [[], [], [], []])
        from octavo import paragraphs as P
        self.assertTrue(P.entry_fields('## X\n\n繰り返し: はい\n- a\n')['repeat'])
        self.assertFalse(P.entry_fields('## X\n\nRepeat: no\n- a\n')['repeat'])

    def test_a_continuation_mark_takes_the_kind_above_it(self):
        self.write_plan()
        self.src.write_text(
            '# Results\n\n<!-- para: + -->\nNothing above.\n\n## Main\n\n'
            '<!-- para: polisci/results#effect | c -->\nFirst, a.\n\n'
            '<!-- para: + -->\nSecond, b.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n'
            '<!-- para: + | and the table shows it -->\nAfter the table.\n\n'
            '<!-- para: polisci/results#effect | c -->\nAgain.\n\n'
            '<!-- para: polisci/results#effect | c -->\nThird of the kind.\n', encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        rows = json.loads(out)[0]['paragraphs']
        self.assertEqual([(r['kind'], r['continues'], r['problems']) for r in rows], [
            ('', True, ['continues-nothing']),                      # 見出しをまたいでは引き継がない
            ('polisci/results#effect', False, []),
            ('polisci/results#effect', True, []),                   # 種類なしにならない
            ('polisci/results#effect', True, []),                   # 表をはさんでも。数には入れない
            ('polisci/results#effect', False, []),
            ('polisci/results#effect', False, ['same-kind'])])
        self.assertEqual(rows[3]['claim'], 'and the table shows it')
        code, text = self.run_cli('outline', 'mypaper', '--paragraphs')
        self.assertIn('+ polisci/results#effect', text)
        self.assertIn('[continues nothing', text)
        # その行で読むフレーズも、引き継いだ種類のもの
        n = self.src.read_text(encoding='utf-8').split('\n').index('Second, b.') + 1
        code, out = self.run_cli('writing', '--file', str(self.src), '--line', str(n), '--json')
        self.assertEqual(json.loads(out)['paragraph_kinds'], ['polisci/results#effect'])

    def test_a_marked_quotation_is_a_paragraph(self):
        self.write_plan()
        self.src.write_text(
            '# Results\n\n> An unmarked quotation.\n\n'
            '<!-- para: polisci/results#other | H1 -->\n> **H1.** More X, more output.\n> It holds. Always.\n',
            encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        rows = json.loads(out)[0]['paragraphs']
        self.assertEqual([(r['kind'], r['problems'], r['first_sentence']) for r in rows],
                         [('polisci/results#other', [], '**H1.** More X, more output.')])

    def test_a_section_whose_phrases_are_sentences_asks_for_no_kind(self):
        self.write_plan()
        w = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases'
        self.put(w / 'abstract.md', '---\nsection: abstract\nentries: sentences\n---\n\n'
                                    '## Open with the question\n\n- We examine 〈X〉.\n')
        self.src.write_text('# Abstract\n\nWe examine it.\n\n# Results\n\nNo mark here.\n',
                            encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        rows = json.loads(out)[0]['paragraphs']
        self.assertEqual([(r['heading'], r['problems']) for r in rows],
                         [('Abstract', []), ('Results', ['no-kind'])])
        # その節に段落の種類のファイルもあれば、今までどおり
        self.put(w / 'abstract2.md', '---\nsection: abstract\n---\n\n## A kind\n\n- Body: x y z.\n')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual(json.loads(out)[0]['paragraphs'][0]['problems'], ['no-kind'])

    def test_contains_is_listed_under_each_paragraph_and_lines_narrow(self):
        self.write_plan()
        f = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md'
        f.write_text(f.read_text(encoding='utf-8').replace(
            'When: an estimate.\n', 'When: an estimate.\nContains: the estimate; what it means\n'),
            encoding='utf-8')
        self.src.write_text('# Results\n\n<!-- para: polisci/results#effect | a -->\nOne.\n\n'
                            '<!-- para: polisci/results#effect | b -->\nTwo.\n\n'
                            '<!-- para: polisci/results#effect | c -->\nThree.\n<!-- ask: n? -->\n',
                            encoding='utf-8')
        code, text = self.run_cli('outline', 'mypaper', '--paragraphs')
        self.assertNotIn('contains:', text)
        code, text = self.run_cli('outline', 'mypaper', '--paragraphs', '--contains')
        self.assertEqual(text.count('contains: the estimate; what it means'), 3)
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--lines', '9-', '--json')
        got = json.loads(out)[0]
        # 3つ目だけ。印（同じ種類の3つ目）は原稿全体で数えたまま
        self.assertEqual([(r['line'], r['problems'], r['contains']) for r in got['paragraphs']],
                         [(9, ['same-kind'], 'the estimate; what it means')])
        self.assertEqual(len(got['asks']), 1)
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--lines', '3-7', '--json')
        got = json.loads(out)[0]
        self.assertEqual([r['line'] for r in got['paragraphs']], [3, 6])
        self.assertEqual(got['asks'], [])
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(self.run_cli('outline', 'mypaper', '--paragraphs', '--lines', 'x')[0], 2)
            self.assertEqual(self.run_cli('outline', 'mypaper', '--contains')[0], 2)

    def test_questions_for_the_author_are_listed(self):
        from octavo import audit
        self.write_plan()
        self.src.write_text('# Results\n\nText.\n<!-- ask: What was N in 2019?\n  The data stop in 2018. -->\n\n'
                            '```\n<!-- ask: in code -->\n```\n', encoding='utf-8')
        code, out = self.run_cli('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual(json.loads(out)[0]['asks'],
                         [{'line': 4, 'text': 'What was N in 2019? The data stop in 2018.'}])
        code, text = self.run_cli('outline', 'mypaper', '--paragraphs')
        self.assertIn('question for the author at line 4', text)
        row = next(i for i in audit.collect(self.cfg()) if i.label == 'questions for the author')
        self.assertFalse(row.ok)
        self.assertFalse(row.fatal)
        self.assertIn('mypaper.md:4', row.lines[0])

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is not installed')
    def test_the_marks_never_reach_the_output(self):
        self.write_plan()
        cfg = self.cfg()
        build.build_one(cfg, cfg.documents['mypaper'], 'typst', citations=False, offline=True)
        body = (self.root / 'build' / 'pdf' / 'mypaper' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('the effect is large', body)
        self.assertNotIn('para: polisci', body)
        self.assertNotIn('picked well -->', body)

class PriorworkHandoff(unittest.TestCase):
    """Priorwork の受け取り場所（literature/priorwork/）。添え状の見本は tests/handoff.json で、
    priorwork-dev の tests/fixtures/handoff.json と同じ中身（形を変えるときは版を上げ、両方を直す）。"""

    TEXT = ('# Previous research\n\n@card1994 found no fall, unlike @PRIORWORK:10.1/neum [p. 5] '
            'and [@{PRIORWORK:10.1002/(sici)1099}].\n')

    def setUp(self):
        import hashlib
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mypaper'),), legacy=False, example=False)
        self.inbox = self.root / 'literature' / 'priorwork'
        self.inbox.mkdir(parents=True)
        m = json.loads((ROOT / 'tests' / 'handoff.json').read_text(encoding='utf-8'))
        self.assertEqual((m['format'], m['version']), ('priorwork-handoff', 1))
        m['sha256'] = hashlib.sha256(self.TEXT.encode('utf-8')).hexdigest()
        self.manifest = m
        (self.inbox / m['text']).write_text(self.TEXT, encoding='utf-8')
        (self.inbox / '20261028_mw.json').write_text(json.dumps(m), encoding='utf-8')
        (self.root / 'literature' / 'literature.bib').write_text(
            '@article{card1994,\n title={Minimum Wages}, doi={10.1/card}, year={1994}}\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self):
        return config.load(self.root / 'octavo.toml')

    def test_the_inbox_is_not_a_manuscript(self):
        from octavo import handoff
        (self.inbox / 'notes.md').write_text('# x\n', encoding='utf-8')
        cfg = self.cfg()
        srcs = [str(src) for _, src, _ in cfg.sources()]
        self.assertFalse(any('literature' in s for s in srcs), srcs)
        # 実体どうしで比べる（macOS の /var -> /private/var、Windows の短い名前）
        self.assertEqual(handoff.inbox(cfg.root).resolve(), self.inbox.resolve())

    def test_reading_the_manifest(self):
        from octavo import handoff
        (row,) = handoff.read(self.root, self.cfg())
        self.assertEqual((row['survey'], row['kind'], row['lang']), ('20261028_mw', 'draft', 'en'))
        self.assertEqual((row['marks'], row['resolvable'], row['edited']), (2, 0, False))
        self.assertEqual((row['citations'], row['not_in_bib']), (2, 1))
        self.assertEqual((row['collection'], row['collection_in']), ('Minimum wages / Survey', None))
        self.assertEqual(row['warnings'], [])
        # 手で変えると分かる
        (self.inbox / '20261028_mw.md').write_text(self.TEXT + 'more\n', encoding='utf-8')
        self.assertTrue(handoff.read(self.root, self.cfg())[0]['edited'])

    def test_a_newer_version_is_read_with_a_warning(self):
        from octavo import handoff
        m = dict(self.manifest, version=2, extra='new')
        (self.inbox / '20261028_mw.json').write_text(json.dumps(m), encoding='utf-8')
        (row,) = handoff.read(self.root, self.cfg())
        self.assertEqual(row['survey'], '20261028_mw')
        self.assertTrue(row['warnings'])

    def test_resolve_by_doi_and_still_not_edited(self):
        from octavo import handoff
        from octavo import cli
        with open(self.root / 'literature' / 'literature.bib', 'a', encoding='utf-8') as fh:
            fh.write('\n@article{neumark2007,\n title={MW}, doi={10.1/NEUM}, year={2007}}\n')
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8') + '\nAs [@PRIORWORK:10.1/neum] shows.\n', encoding='utf-8')
        self.assertEqual(handoff.resolvable(self.cfg()), 2)
        with contextlib.redirect_stdout(io.StringIO()):
            cli.main(['priorwork', 'resolve', '-c', str(self.root / 'octavo.toml')])
        self.assertIn('[@neumark2007]', src.read_text(encoding='utf-8'))
        text = (self.inbox / '20261028_mw.md').read_text(encoding='utf-8')
        self.assertIn('unlike @neumark2007 [p. 5]', text)
        self.assertIn('@{PRIORWORK:10.1002/(sici)1099}', text)         # .bib に無いものは残る
        (row,) = handoff.read(self.root, self.cfg())
        self.assertFalse(row['edited'])                                 # 置き換えは手の変更に数えない
        self.assertEqual(row['marks'], 1)

    def test_link_adds_the_collection_to_zotero_linked(self):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['priorwork', 'link', '--json', '-c', str(self.root / 'octavo.toml')])
        self.assertEqual(json.loads(out.getvalue())['added'], ['Minimum wages / Survey'])
        self.assertEqual(self.cfg()['zotero_linked'], 'Minimum wages / Survey')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['priorwork', 'link', '--json', '-c', str(self.root / 'octavo.toml')])
        self.assertEqual(json.loads(out.getvalue())['added'], [])

    def test_the_sidebar_reads_only_fields_the_cli_writes(self):
        from octavo import handoff
        ts = (ROOT / 'vscode-extension' / 'src' / 'sidebar.ts').read_text(encoding='utf-8')
        body = re.search(r'export interface Survey \{(.*?)\n\}', ts, re.S).group(1)
        fields = set(re.findall(r'(\w+)\??:', body))
        (row,) = handoff.read(self.root, self.cfg())
        self.assertLessEqual(fields, set(row), fields - set(row))

    def put_cards(self):
        cards = (ROOT / 'tests' / 'handoff-cards.json').read_text(encoding='utf-8')
        self.assertEqual(json.loads(cards)['format'], 'priorwork-cards')
        (self.inbox / self.manifest['cards']).write_text(cards, encoding='utf-8')

    def test_cards_by_key_and_after_resolve_by_doi(self):
        from octavo import handoff
        self.put_cards()
        got = handoff.cards(self.root, self.cfg())
        self.assertEqual(got['card1994'][0]['evidence'], 'fulltext')
        self.assertEqual(got['card1994'][0]['fields']['findings'], 'No fall in employment (p. 792)')
        self.assertEqual(got['PRIORWORK:10.1/neum'][0]['label'], 'Neumark & Wascher (2007)')
        with open(self.root / 'literature' / 'literature.bib', 'a', encoding='utf-8') as fh:
            fh.write('\n@article{neumark2007,\n title={MW}, doi={10.1/NEUM}, year={2007}}\n')
        got = handoff.cards(self.root, self.cfg())
        self.assertEqual(got['neumark2007'][0]['survey'], '20261028_mw')     # resolve したあとのキーでも
        (row,) = handoff.read(self.root, self.cfg())
        self.assertTrue(row['cards'].endswith('20261028_mw.cards.json'))

    def test_checkbib_notes_papers_not_read_in_full(self):
        self.put_cards()
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}\n', '# はじめに {#sec-intro}\n\nAs @card1994 and @PRIORWORK:10.1/neum.\n'),
            encoding='utf-8')
        r = check.collect(self.cfg())
        self.assertEqual(r.unchecked, [['PRIORWORK:10.1/neum', 'abstract', '20261028_mw']])

    def test_a_request_goes_to_the_workspace_and_its_answer_comes_back(self):
        from octavo import handoff
        ws = self.d / 'pw'
        (ws / '.priorwork').mkdir(parents=True)
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        path = handoff.write_request(ws, self.root, 'start', 'Read it.', src)
        mine = json.loads(path.read_text(encoding='utf-8'))
        fixture = json.loads((ROOT / 'tests' / 'request.json').read_text(encoding='utf-8'))
        self.assertEqual(set(mine), set(fixture))                         # 同じ形（priorwork-request 版 1）
        self.assertEqual((mine['status'], mine['from'], mine['kind']), ('open', 'octavo', 'start'))
        self.assertEqual(mine['id'], path.stem)
        # Priorwork が結果を書き込む
        mine.update(status='done', survey='20261028_mw', done_at='2026-10-28T13:00:00')
        path.write_text(json.dumps(mine), encoding='utf-8')
        (other := dict(fixture)).update(project='/elsewhere')
        (path.parent / 'x.json').write_text(json.dumps(other), encoding='utf-8')
        (got,) = handoff.requests(ws, self.root)                          # ほかのプロジェクトの依頼は出さない
        self.assertEqual((got['status'], got['survey']), ('done', '20261028_mw'))
        self.assertFalse(handoff.is_workspace(self.d))

    def test_the_extension_reads_only_fields_the_cli_writes(self):
        from octavo import handoff
        def fields(ts_file, name):
            ts = (ROOT / 'vscode-extension' / 'src' / ts_file).read_text(encoding='utf-8')
            body = re.search(r'export interface ' + name + r' \{(.*?)\n\}', ts, re.S).group(1)
            return set(re.findall(r'(\w+)\??:', body))
        self.put_cards()
        card = handoff.cards(self.root, self.cfg())['card1994'][0]
        self.assertLessEqual(fields('cards.ts', 'Card'), set(card))
        ws = self.d / 'pw'
        (ws / '.priorwork').mkdir(parents=True)
        handoff.write_request(ws, self.root, 'other', 'x')
        (q,) = handoff.requests(ws, self.root)
        self.assertLessEqual(fields('sidebar.ts', 'PriorworkRequest'), set(q))

    def test_checkbib_tells_priorwork_marks_apart(self):
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8').replace(        # 参考文献の節より前に
            '# はじめに {#sec-intro}\n',
            '# はじめに {#sec-intro}\n\nSee @PRIORWORK:10.1/neum, [@{PRIORWORK:10.1002/(sici)1099}] and @nokey.\n'),
            encoding='utf-8')
        r = check.collect(self.cfg())
        self.assertEqual(sorted(r.priorwork), ['PRIORWORK:10.1/neum', 'PRIORWORK:10.1002/(sici)1099'])
        self.assertIn('nokey', r.missing)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            check.run(self.cfg())
        self.assertIn('octavo priorwork resolve', out.getvalue())


class CitedKeys(unittest.TestCase):
    def test_suppress_author_counts_as_a_citation(self):
        got = md.cited_keys('As [@a; -@b] and [-@c, p. 3], [see -@f], x-@d, me@e.org.\n')
        self.assertEqual(got, {'a', 'b', 'c', 'f'})

    def test_nocite_in_the_front_matter_reaches_pandoc(self):
        # 冒頭の front matter は Octavo が取り除くので、nocite: は本文の YAML ブロックに置き直す
        self.assertEqual(md.nocite_block('---\ntitle: x\nnocite: |\n  @a, @b\n  @c\nauthor: y\n---\nbody'),
                         '\n\n---\nnocite: "@a, @b, @c"\n---\n')
        self.assertEqual(md.nocite_block('---\nnocite: "@*"\n---\n'), '\n\n---\nnocite: "@*"\n---\n')
        self.assertEqual(md.nocite_block('---\ntitle: x\n---\n'), '')


class ConfEdit(unittest.TestCase):
    """`octavo config` — 画面から設定を変える口（VS Code のサイドバーが使う）。

    手で書く Python を書き換えるので、「その行だけ変わる」「コメントは残る」
    「通らない値では何も変わらない」を見張る。
    """

    def setUp(self):
        from octavo import confedit
        self.ce = confedit
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('slides', 'deck'),))
        self.path = self.d / 'p' / 'octavo.toml'
        self.orig = self.path.read_text(encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_set_then_unset_restores_the_file_exactly(self):
        self.ce.set_value(self.path, 'word_limit', '8000')
        self.ce.set_value(self.path, 'slides_numbering', '1.1')
        self.assertIn("\nword_limit = 8000\nslides_numbering = \"1.1\"\n", self.path.read_text(encoding='utf-8'))
        self.assertEqual(config.load(self.path)['word_limit'], 8000)
        self.ce.set_value(self.path, 'word_limit', None)
        self.ce.set_value(self.path, 'slides_numbering', None)
        self.assertEqual(self.path.read_text(encoding='utf-8'), self.orig)

    def test_an_existing_line_keeps_its_comment(self):
        self.assertIn('slides_aspect = "16-9"', self.orig)
        self.ce.set_value(self.path, 'slides_aspect', '4-3')
        text = self.path.read_text(encoding='utf-8')
        line = next(l for l in text.split('\n') if l.startswith('slides_aspect'))
        old = next(l for l in self.orig.split('\n') if l.startswith('slides_aspect'))
        self.assertIn('"4-3"', line)
        self.assertEqual(line.split('#', 1)[1:], old.split('#', 1)[1:])

    def test_the_old_python_file_is_still_edited_in_place(self):
        old = self.path.with_name('octavo.config.py')
        old.write_text("CONFIG = {\n    'lang': 'ja',  # language\n}\n", encoding='utf-8')
        self.path.unlink()
        self.ce.set_value(old, 'lang', 'en')
        self.ce.set_value(old, 'word_limit', '100')
        self.assertIn("'lang': 'en',  # language", old.read_text(encoding='utf-8'))
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(config.load(old)['word_limit'], 100)

    def test_16_9_is_not_arithmetic(self):
        k = self.ce.knob('slides_aspect')
        self.assertEqual(self.ce.parse_value(k, '16-9'), '16-9')

    def test_a_bad_value_leaves_the_file_alone(self):
        for key, raw in (('slides_accent', 'blue'),        # Config が弾く
                         ('slides_aspect', '5-4'),         # 選択肢にない
                         ('word_limit', 'many'),
                         ('lang', 'fr')):
            with self.assertRaises(self.ce.EditError, msg=key):
                self.ce.set_value(self.path, key, raw)
            self.assertEqual(self.path.read_text(encoding='utf-8'), self.orig, key)

    def test_keys_that_are_not_offered_are_refused(self):
        with self.assertRaises(self.ce.EditError):
            self.ce.set_value(self.path, 'documents', '{}')

    def test_a_multi_line_value_is_not_touched(self):
        text = self.orig.replace('lang = "ja"', 'lang = """\nja"""')
        self.assertEqual(tomllib.loads(text)['lang'], 'ja')
        self.path.write_text(text, encoding='utf-8')
        with self.assertRaises(self.ce.EditError):
            self.ce.set_value(self.path, 'lang', 'en')
        self.assertEqual(self.path.read_text(encoding='utf-8'), text)

    def test_show_marks_what_is_written_and_what_is_default(self):
        rows = {r['key']: r for r in self.ce.show(config.load(self.path))}
        self.assertTrue(rows['lang']['explicit'])
        self.assertFalse(rows['word_limit']['explicit'])
        self.assertEqual(rows['slides_running_header']['value'], True)
        self.assertEqual([r['key'] for r in self.ce.show(config.load(self.path))],
                         [k.key for k in self.ce.KNOBS if k.project])

    def test_every_offered_key_exists_in_the_defaults(self):
        for k in self.ce.KNOBS:
            if k.project:
                self.assertIn(k.key, config.DEFAULTS, k.key)
            if k.docs:                     # 原稿の冒頭に書けるものは DOC_KEYS にある
                self.assertIn(k.key, config.DOC_KEYS, k.key)


# =====================================================================
class TomlSettings(unittest.TestCase):
    """設定ファイルは octavo.toml。前の octavo.config.py も読め、`octavo migrate --toml` で書き換える。"""

    OLD = ded("""
        # My project's settings
        CONFIG = {
            # ---- Bibliography ----
            'bib_file': 'literature.bib',   # from Zotero
            # 'csl': 'apa',
            'lang': 'ja',
            'typst_slides_accent': None,
            'word_limit': 8000,
            'meta': {'title': 'T', 'author': '著者'},
            'documents': {
                'docs': {'src': 'docs/*/'},
            },
            'analysis': [{'src': 'analysis/a.qmd', 'deps': ['data/raw/*'], 'manual': True}],
        }
        """)

    def setUp(self):
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def old(self, text=None) -> Path:
        p = self.d / 'octavo.config.py'
        p.write_text(text or self.OLD, encoding='utf-8')
        return p

    def migrate(self, *extra):
        from octavo import cli
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(['migrate', '--toml', '-c', str(self.d), *extra])
        return code, out.getvalue(), err.getvalue()

    def test_none_is_the_string_none(self):
        from octavo import tomlio
        self.assertEqual(tomlio.loads('a = "none"\nb = ["x", "None"]\n'), {'a': None, 'b': ['x', None]})
        self.assertEqual(tomlio.value(None), '"none"')

    def test_dumps_reads_back_the_same(self):
        from octavo import tomlio
        cfg = {'lang': 'ja', 'n': 3, 'x': 1.5, 'on': True, 'off': None, 'l': ['a', 'b'],
               'meta': {'title': 'T', 'inner': {'k': 'v'}},
               'documents': {'docs': {'src': 'docs/*/'}, 'old': {'src': 'p/*.md', 'targets': ['typst']}},
               'analysis': [{'src': 'a.qmd', 'deps': ['d/*']}, {'src': 'b.qmd', 'manual': True}],
               'odd key': 'q"uote'}
        self.assertEqual(tomlio.loads(tomlio.dumps(cfg)), cfg)

    def test_the_old_file_is_still_read_with_a_note(self):
        self.old()
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            cfg = config.load(self.d)
            config.load(self.d)
        self.assertIsNone(cfg['slides_accent'])
        self.assertEqual(err.getvalue().count('octavo migrate --toml'), 1)     # 1度だけ言う
        self.assertEqual(config.find(self.d).name, 'octavo.config.py')

    def test_the_old_name_finds_the_new_file_beside_it(self):
        (self.d / 'octavo.toml').write_text('lang = "en"\n', encoding='utf-8')
        self.assertEqual(config.resolve(self.d / 'octavo.config.py'), self.d / 'octavo.toml')
        self.assertEqual(config.resolve(self.d), self.d / 'octavo.toml')

    def test_migrate_keeps_the_values_and_the_comments(self):
        with contextlib.redirect_stderr(io.StringIO()):
            before = config.renamed(config.read_values(self.old()))
        code, out, err = self.migrate()
        self.assertEqual(code, 0, err)
        self.assertFalse((self.d / 'octavo.config.py').exists())
        text = (self.d / 'octavo.toml').read_text(encoding='utf-8')
        self.assertIn('# My project', text)
        self.assertIn('bib_file = "literature.bib"  # from Zotero', text)
        self.assertIn('# csl = "apa"', text)                  # コメントにした見本も TOML の書き方に
        self.assertIn('slides_accent = "none"', text)          # 前の名前は今の名前に
        self.assertIn('typst_slides_accent -> slides_accent', out)
        self.assertIn('[documents.docs]', text)
        self.assertIn('[[analysis]]', text)
        self.assertEqual(tomllib.loads(text)['analysis'][0]['manual'], True)
        after = config.read_values(self.d / 'octavo.toml')
        self.assertEqual(json.dumps(after, sort_keys=True), json.dumps(before, sort_keys=True))
        config.load(self.d)
        self.assertEqual(self.migrate()[0], 0)                 # 2度目は何もしない

    def test_dry_run_changes_nothing(self):
        self.old()
        code, out, _ = self.migrate('--dry-run')
        self.assertEqual(code, 0)
        self.assertIn('[meta]', out)
        self.assertFalse((self.d / 'octavo.toml').exists())
        self.assertTrue((self.d / 'octavo.config.py').exists())

    def test_computed_values_are_written_as_their_results(self):
        self.old("import os\nBASE = 'lit'\nCONFIG = {\n    'bib_file': BASE + '/x.bib',  # joined\n}\n")
        code, out, err = self.migrate()
        self.assertEqual(code, 0, err)
        text = (self.d / 'octavo.toml').read_text(encoding='utf-8')
        self.assertIn('bib_file = "lit/x.bib"  # joined', text)
        self.assertIn('computes some values', out)

    def test_the_sidebar_is_told_there_is_something_to_update(self):
        from octavo import cli
        self.old()
        with contextlib.redirect_stderr(io.StringIO()):
            keys = [p['key'] for p in cli.pending_updates(config.load(self.d))[0]]
        self.assertIn('config', keys)

    def test_the_examples_are_valid_settings_with_the_same_keys(self):
        got = {}
        for lang in ('en', 'ja'):
            p = paths.example_config(lang)
            d = self.d / lang
            d.mkdir()
            shutil.copy(p, d / 'octavo.toml')
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                cfg = config.load(d)
            self.assertNotIn('unknown', err.getvalue().lower(), lang)
            got[lang] = sorted(tomllib.loads(p.read_text(encoding='utf-8')))
            self.assertTrue(cfg['lang'])
        self.assertEqual(got['en'], got['ja'])


# =====================================================================
class RustBinary(unittest.TestCase):
    """Rust の octavo（rust/）。まだないコマンドは、そのまま Python 版に渡す。"""
    RUST = ROOT / 'rust'

    def test_the_version_is_the_packages(self):
        cargo = tomllib.loads((self.RUST / 'Cargo.toml').read_text(encoding='utf-8'))
        self.assertEqual(cargo['package']['version'], octavo.__version__)
        lock = tomllib.loads((self.RUST / 'Cargo.lock').read_text(encoding='utf-8'))
        self.assertEqual([p['version'] for p in lock['package'] if p['name'] == 'octavo'],
                         [octavo.__version__])            # cargo --locked が落ちないように

    @classmethod
    def binary(cls) -> Path:
        if not hasattr(cls, '_built'):
            r = subprocess.run(['cargo', 'build', '--quiet', '--locked', '--message-format=json'],
                               cwd=cls.RUST, capture_output=True, text=True, encoding='utf-8')
            if r.returncode != 0:
                raise AssertionError(r.stderr)
            found = None
            for line in r.stdout.splitlines():
                try:
                    msg = json.loads(line)
                except ValueError:
                    continue
                if msg.get('reason') == 'compiler-artifact' and msg.get('executable'):
                    found = Path(msg['executable'])
            exe = 'octavo.exe' if os.name == 'nt' else 'octavo'
            cls._built = found or (cls.RUST / 'target' / 'debug' / exe)
        return cls._built

    def run_both(self, args, cwd):
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_PYTHON_CLI='')
        rust = subprocess.run([str(self.binary()), *args], cwd=cwd, capture_output=True,
                              text=True, encoding='utf-8', env=env)
        py = subprocess.run([sys.executable, str(ROOT / 'bin' / 'octavo'), *args], cwd=cwd,
                            capture_output=True, text=True, encoding='utf-8', env=env)
        return rust, py

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_version_is_answered_like_the_python_cli(self):
        rust, py = self.run_both(['--version'], ROOT)
        self.assertEqual(rust.stdout, py.stdout)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_json_the_extension_reads_is_answered_like_the_python_cli(self):
        # documents / config / values --json are answered by the Rust octavo itself; its copies of
        # the setting list and the Japanese messages must stay equal to Python's, in both languages
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'pp'), ('lecture', 'notes')), legacy=False,
                            example=True)
        values = root / 'assets' / 'values'
        values.mkdir(parents=True, exist_ok=True)
        (values / 'more.json').write_text('{"n_obs": 12, "share": 0.25, "big": 1523.0}',
                                          encoding='utf-8')
        notes = root / 'docs' / 'notes' / 'notes.md'
        notes.write_text(notes.read_text(encoding='utf-8') + ded('''

            ::: {.slides-only}
            ::: {.no-slides}
            x
            :::
            :::

            ~~~
            ::: {.pdf-only}
            ~~~

            ::: notes
            n
            :::

            ::: {.script-only}
            unclosed'''), encoding='utf-8')
        cases = [['documents', '--json'], ['config', '--json'], ['values', '--json'],
                 ['analysis', '--json'], ['checkbib', '--json'], ['migrate', '--json']]
        cases += [['config', '--doc', n, '--json'] for n in ('pp', 'notes')]
        for lang in ('en', 'ja'):
            env = dict(os.environ, OCTAVO_LANG=lang, OCTAVO_PYTHON_CLI='')
            for args in cases:
                rust = subprocess.run([str(self.binary()), *args], cwd=root, capture_output=True,
                                      text=True, encoding='utf-8', env=env)
                py = subprocess.run([sys.executable, str(ROOT / 'bin' / 'octavo'), *args], cwd=root,
                                    capture_output=True, text=True, encoding='utf-8',
                                    env=dict(env, OCTAVO_RUST='off'))
                self.assertTrue(py.stdout.strip(), (args, py.stderr))
                # values --json lists the referenced names from a set: compare as data
                self.assertEqual((rust.returncode, json.loads(rust.stdout)),
                                 (py.returncode, json.loads(py.stdout)), (lang, args))

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_checks_the_rust_octavo_answers_print_what_python_prints(self):
        # check (whole and its parts) and lint are answered by the Rust octavo itself. The Python
        # CLI it would hand them to is replaced by a script that leaves a mark: no mark = native
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'pp'), ('lecture', 'notes')), legacy=False,
                            example=True)
        mark = d / 'handed-to-python'
        fake = d / 'fake_cli.py'
        fake.write_text(f'import pathlib, sys\npathlib.Path({str(mark)!r}).write_text("x")\nsys.exit(97)\n',
                        encoding='utf-8')
        cases = [['check'], ['check', '--json'], ['check', '--strict'], ['check', '--verbose'],
                 ['check', '--anonymous'], ['check', 'values'], ['check', 'cites'], ['check', 'lint']]
        for lang in ('en', 'ja'):
            env = dict(os.environ, OCTAVO_LANG=lang, OCTAVO_PYTHON_CLI=f'{sys.executable} {fake}')
            for args in cases:
                rust = subprocess.run([str(self.binary()), *args], cwd=root, capture_output=True,
                                      text=True, encoding='utf-8', env=env)
                self.assertFalse(mark.exists(), (lang, args, rust.stderr))
                py = subprocess.run([sys.executable, str(ROOT / 'bin' / 'octavo'), *args], cwd=root,
                                    capture_output=True, text=True, encoding='utf-8',
                                    env=dict(env, OCTAVO_RUST='off'))
                self.assertTrue(py.stdout.strip(), (args, py.stderr))
                self.assertEqual((rust.returncode, rust.stdout), (py.returncode, py.stdout), (lang, args))

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_other_commands_reach_the_python_cli_unchanged(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p', docs=(('paper', 'pp'),), legacy=False, example=False)
        for args in (['config', '--json'], ['documents', '--json'], ['build', 'nosuchdoc']):
            rust, py = self.run_both(args, d / 'p')
            self.assertEqual((rust.returncode, rust.stdout), (py.returncode, py.stdout), args)
        # 標準入力と標準出力もそのまま（プレビューの常駐は1行ずつやりとりする）
        ask = '{"id": 1, "doc": "nosuchdoc", "to": "pdf"}\n{"quit": true}\n'
        got = [subprocess.run(cmd + ['preview-server'], input=ask, cwd=d / 'p', capture_output=True,
                              text=True, encoding='utf-8', timeout=120,
                              env=dict(os.environ, OCTAVO_LANG='en')) for cmd in
               ([str(self.binary())], [sys.executable, str(ROOT / 'bin' / 'octavo')])]
        self.assertTrue(got[1].stdout.strip(), got[1].stderr)
        self.assertEqual([(r.returncode, r.stdout) for r in got][0], (got[1].returncode, got[1].stdout))

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_rust_unit_tests_pass(self):
        r = subprocess.run(['cargo', 'test', '--quiet', '--locked'], cwd=self.RUST,
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


class RustMarkdown(unittest.TestCase):
    """Rust の Markdown -> Typst（`octavo md2typst`）は pandoc と同じ文字列を出す。
    読めないもの（HTML のブロック、知らない数式）は断る（終了コード 3）= pandoc に任せる。"""
    CASES = ROOT / 'rust' / 'src' / 'markdown' / 'cases.json'

    @staticmethod
    def pinned_pandoc() -> str:
        m = re.search(r'^PANDOC_VER="([^"]+)"', (ROOT / 'setup.sh').read_text(encoding='utf-8'), re.M)
        return m.group(1)

    @staticmethod
    def pandoc_version() -> str:
        if not shutil.which('pandoc'):
            return ''
        out = subprocess.run(['pandoc', '--version'], capture_output=True, text=True,
                             encoding='utf-8').stdout
        return out.split('\n')[0].split(' ')[-1]

    def test_the_cases_were_recorded_with_the_pinned_pandoc(self):
        data = json.loads(self.CASES.read_text(encoding='utf-8'))
        self.assertEqual(data['pandoc'], f'pandoc {self.pinned_pandoc()}')

    def test_the_recorded_cases_are_the_tools_list(self):
        tool = ROOT / 'tools' / 'markdown_cases.py'
        if not tool.exists():
            self.skipTest('tools/ がない（公開版）')
        spec = importlib.util.spec_from_file_location('markdown_cases', tool)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        data = json.loads(self.CASES.read_text(encoding='utf-8'))
        self.assertEqual([c['markdown'] for c in data['cases']], [md for md, _ in mod.CASES],
                         'run python3 tools/markdown_cases.py')

    def test_the_repositorys_markdown_converts_as_pandoc_does(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo がない')
        if self.pandoc_version() != self.pinned_pandoc():
            self.skipTest('pandoc が setup.sh の版でない')
        exe = RustBinary.binary()
        files = sorted({*ROOT.glob('docs/*.md'), *ROOT.glob('templates/**/*.md'), *ROOT.glob('*.md'),
                        ROOT / 'vscode-extension' / 'CHANGELOG.md'})
        checked, wrong = 0, []
        for f in files:
            src = f.read_text(encoding='utf-8')
            want = subprocess.run(['pandoc', '-f', 'markdown+raw_attribute+east_asian_line_breaks',
                                   '-t', 'typst-citations', '--wrap=preserve'], input=src,
                                  capture_output=True, text=True, encoding='utf-8')
            if want.returncode != 0:
                continue                  # 雛形の @@NAME@@ など、pandoc も読めないもの
            got = subprocess.run([str(exe), 'md2typst', '--east-asian'], input=src,
                                 capture_output=True, text=True, encoding='utf-8')
            if got.returncode == 3:
                continue                  # 断った（pandoc に任せる）
            checked += 1
            if got.stdout != want.stdout:
                diff = difflib.unified_diff(want.stdout.splitlines(), got.stdout.splitlines(),
                                            'pandoc', 'octavo', n=0, lineterm='')
                wrong.append(f'{f.relative_to(ROOT)}\n' + '\n'.join(list(diff)[2:8]))
        self.assertGreater(checked, 20)
        self.assertEqual(wrong, [])


class RustPackaging(unittest.TestCase):
    """rust/package.py: the Rust octavo in platform wheels, .vsix files and Release archives."""

    @staticmethod
    def package():
        import importlib.util
        spec = importlib.util.spec_from_file_location('octavo_rust_package', ROOT / 'rust' / 'package.py')
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod

    def bindir(self, d: Path, exe: str = 'octavo') -> Path:
        b = d / 'bin'
        b.mkdir()
        (b / exe).write_bytes(b'\x7fELF fake binary')
        (b / 'octavo-THIRD-PARTY.txt').write_text('notices\n', encoding='utf-8')
        return b

    def test_a_platform_wheel_carries_the_binary_and_a_valid_record(self):
        import base64
        import csv
        import hashlib
        import zipfile
        pkg = self.package()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        pure = d / 'octavo_kit-9.9.9-py3-none-any.whl'
        with zipfile.ZipFile(pure, 'w') as z:
            z.writestr('octavo/__init__.py', "__version__ = '9.9.9'\n")
            z.writestr('octavo_kit-9.9.9.dist-info/WHEEL',
                       'Wheel-Version: 1.0\nGenerator: x\nRoot-Is-Purelib: true\nTag: py3-none-any\n')
            z.writestr('octavo_kit-9.9.9.dist-info/RECORD', 'stale\n')
        whl = pkg.platform_wheel('linux-x64', pure, self.bindir(d), d / 'out')
        self.assertEqual(whl.name, 'octavo_kit-9.9.9-py3-none-manylinux_2_28_x86_64.whl')
        with zipfile.ZipFile(whl) as z:
            names = z.namelist()
            self.assertIn('octavo/bin/octavo', names)
            self.assertIn('octavo/bin/octavo-THIRD-PARTY.txt', names)
            self.assertEqual((z.getinfo('octavo/bin/octavo').external_attr >> 16) & 0o777, 0o755)
            wheel = z.read('octavo_kit-9.9.9.dist-info/WHEEL').decode()
            self.assertIn('Root-Is-Purelib: false', wheel)
            self.assertIn('Tag: py3-none-manylinux_2_28_x86_64', wheel)
            rows = list(csv.reader(z.read('octavo_kit-9.9.9.dist-info/RECORD').decode().splitlines()))
            self.assertEqual(sorted(r[0] for r in rows), sorted(names))
            for name, digest, size in rows:
                if name.endswith('RECORD'):
                    continue
                data = z.read(name)
                self.assertEqual(int(size), len(data))
                self.assertEqual(digest, 'sha256=' + base64.urlsafe_b64encode(
                    hashlib.sha256(data).digest()).rstrip(b'=').decode())

    def test_the_release_archives(self):
        import tarfile
        import zipfile
        pkg = self.package()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        tgz = pkg.archive('linux-x64', self.bindir(d), '9.9.9', d / 'out')
        self.assertEqual(tgz.name, 'octavo-9.9.9-linux-x64.tar.gz')
        with tarfile.open(tgz) as t:
            self.assertEqual(sorted(t.getnames()), [
                'octavo-9.9.9-linux-x64/LICENSE', 'octavo-9.9.9-linux-x64/octavo',
                'octavo-9.9.9-linux-x64/octavo-THIRD-PARTY.txt'])
            self.assertEqual(t.getmember('octavo-9.9.9-linux-x64/octavo').mode, 0o755)
        w = d / 'w'
        w.mkdir()
        z = pkg.archive('win32-x64', self.bindir(w, 'octavo.exe'), '9.9.9', d / 'out')
        with zipfile.ZipFile(z) as zz:
            self.assertIn('octavo-9.9.9-win32-x64/octavo.exe', zz.namelist())

    def test_the_release_builds_every_target(self):
        text = (ROOT / '.github' / 'workflows' / 'release.yml').read_text(encoding='utf-8')
        for target in self.package().TARGETS:
            self.assertIn(f'target: {target},', text)
        self.assertIn('rust/package.py wheel', text)
        self.assertIn('vsce package --target', text)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo が要る')
    def test_the_notice_names_the_crates_and_the_fonts(self):
        pkg = self.package()
        text = pkg.notice('x86_64-unknown-linux-gnu')
        self.assertIn('typst 0.15.1', text)
        self.assertIn('SIL Open Font License', text)       # the fonts built into the binary
        # a crate without license files of its own points to one that gives the full text
        self.assertRegex(text, r'Apache-2\.0: the full text is under \S+ \d')

    def test_a_wheel_s_binary_is_found(self):
        from octavo import paths
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        exe = d / 'bin' / ('octavo.exe' if os.name == 'nt' else 'octavo')
        exe.parent.mkdir()
        exe.write_bytes(b'x')
        old = paths.PKG
        paths.PKG = d
        try:
            with unittest.mock.patch.dict(os.environ, {'OCTAVO_RUST': '', 'OCTAVO_HANDOFF_SKIP': ''}):
                self.assertEqual(paths.rust_octavos()[0], exe)
                with unittest.mock.patch.dict(os.environ, {'OCTAVO_RUST': 'off'}):
                    self.assertEqual(paths.rust_octavos(), [])
        finally:
            paths.PKG = old


class TypstExec(unittest.TestCase):
    """octavo/typstexec.py: `typst compile …` as a request to the Rust octavo's Typst."""

    def test_commands_become_requests(self):
        from octavo import typstexec
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        out = d / 'build' / 'pdf'
        out.mkdir(parents=True)
        req = typstexec._request(['typst', 'compile', '--root', '../..', '--input', 'octavo-part=appendix',
                                  'main.typ', 'appendix.pdf'], out)
        self.assertEqual(req, {'root': str(d), 'main': str(out / 'main.typ'),
                               'pdf': str(out / 'appendix.pdf'),
                               'inputs': {'octavo-part': 'appendix'}, 'cwd': str(out)})
        req = typstexec._request(['typst', 'compile', '--root', '.', '--pages', '1-2,12-19',
                                  'a.typ', str(d / 'cut.pdf')], out)
        self.assertIsNone(req['pdf'])
        self.assertEqual(req['exports'], [{'pdf': str(d / 'cut.pdf'), 'ranges': [(1, 2), (12, 19)]}])
        req = typstexec._request(['/usr/bin/typst', 'compile', '--format', 'png', '--ppi', '300',
                                  'f.typ', 'f.png'], out)
        self.assertEqual((req['pdf'], req['ppi']), (str(out / 'f.png'), 300.0))
        self.assertEqual(typstexec._request(['typst', 'compile', 'a.typ'], out)['pdf'],
                         str(out / 'a.pdf'))
        # anything else is left to the Typst command
        for cmd in (['typst', 'eval', 'x', '--in', 'a.typ'], ['typst', 'compile', '--open', 'a.typ'],
                    ['typst', 'compile', '--format', 'svg', 'a.typ', 'a.svg'], ['latexmk', 'a.tex']):
            self.assertIsNone(typstexec._request(cmd, out), cmd)

    def test_doctor_names_the_typst_built_into_the_rust_octavo(self):
        from octavo import doctor
        cargo = (ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8')
        self.assertIn(f'typst = "={doctor.TYPST_IN_RUST}"', cargo)
        self.assertIn(f'TYPST_IN_RUST: &str = "{doctor.TYPST_IN_RUST}"',
                      (ROOT / 'rust' / 'src' / 'doctor.rs').read_text(encoding='utf-8'))


class RustBuild(unittest.TestCase):
    """A Typst build's text work in the Rust octavo (prepare.py: `octavo prepare` with its session
    stage, `octavo deck`, `octavo slide-cuts`) writes what the Python path writes: per-session decks,
    the script, the reference sheet, the handout, the continuation slides and their memo."""

    LECTURE = """---
title: 講義
outputs: [pdf, slides, script]
slides_bibliography: both
---

\\session{第1回} {#w1}

# 導入

## 一枚目

- 一つ [@smith2003]

::: notes
ここで話す。

- 箇条
:::

## 長い

@@ITEMS@@

::: {.question #question-a title="問い"}
本文
:::

\\session{第2回} {#w2}

# 続き

## 参照

@question-a を見る。

::: notes
二つ目のノート
:::
"""

    def test_the_same_files_either_way(self):
        if not (shutil.which('cargo') and HAVE_PANDOC and shutil.which('typst')):
            self.skipTest('cargo, pandoc と typst が要る')
        exe = RustBinary.binary()
        from octavo import prepare
        probe = subprocess.run([str(exe), 'prepare', '--probe'], capture_output=True, text=True,
                               encoding='utf-8')
        self.assertEqual(probe.stdout.strip(), prepare.PROBE)       # the Rust side is really used
        d = Path(tempfile.mkdtemp()).resolve()  # Windows: not the short RUNNER~1 form
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        items = '\n'.join(f'- 項目 {i}' for i in range(30))
        got = {}
        for mode, rust in (('python', 'off'), ('rust', str(exe))):
            root = make_project(d / mode, docs=(), analysis=False, legacy=False, example=True)
            (root / 'docs' / 'lec').mkdir(parents=True)
            (root / 'docs' / 'lec' / 'lec.md').write_text(
                self.LECTURE.replace('@@ITEMS@@', items), encoding='utf-8')
            files = {}
            env = dict(os.environ, OCTAVO_RUST=rust, OCTAVO_LANG='en')
            if mode == 'rust' and os.name != 'nt':
                # the Rust octavo has Typst built in: a `typst` command that fails shows any use
                fake = d / 'fake-typst'
                fake.mkdir(exist_ok=True)
                (fake / 'typst').write_text('#!/bin/sh\necho "typst was run: $*" >&2\nexit 9\n',
                                            encoding='utf-8')
                (fake / 'typst').chmod(0o755)
                env['PATH'] = str(fake) + os.pathsep + env.get('PATH', '')
            for _ in range(2):          # the second build uses the remembered cuts
                r = subprocess.run([sys.executable, str(ROOT / 'bin' / 'octavo'), 'build',
                                    '--compile', '--no-analysis', '--offline'], cwd=root,
                                   capture_output=True, text=True, encoding='utf-8', env=env)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                report = r.stdout.replace(str(root.resolve()), '<root>').replace(str(root), '<root>')
            for p in sorted((root / 'build').rglob('*')):
                if p.suffix == '.typ' or p.name.endswith(('.octavo-cuts.json', '.notes.json', '.pdfpc')):
                    files[p.relative_to(root).as_posix()] = p.read_text(encoding='utf-8')
            got[mode] = (files, report)
        files, report = got['rust']
        self.assertNotIn('typst was run', report)
        self.assertIn('build/slides/lec-slides-w1.typ', files)
        self.assertIn('build/slides/lec-slides-w1-references.typ', files)
        self.assertIn('build/slides/lec-slides-w1.octavo-cuts.json', files)
        self.assertIn('[長い（続き）]', files['build/slides/lec-slides-w1.typ'])
        self.assertEqual(sorted(files), sorted(got['python'][0]))
        for name in files:
            self.assertEqual(files[name], got['python'][0][name], name)
        self.assertEqual(report, got['python'][1])


class SpeakerNotes(unittest.TestCase):
    """The `::: notes` of a deck, written for presenter programs beside its PDF
    (build/slides/<name>.pdfpc, pdfpc's JSON format 2): the same by the Python code, by Python with
    the Rust octavo, and by the Rust octavo alone."""

    TALK = """---
title: Talk
lang: en
outputs: [slides]
---

## One

Text.

## Two {#sec-two}

::: notes
<!-- to myself -->
Say **this**, see @sec-two and $x_1 + y$.

- first [@smith2003, p. 3; -@smith2003]
- `code @smith2003` and [small]{.small} by @smith2003 [p. 4].[^n]

![A drawing](figures/none.png){width=50%}

```{=typst}
#v(1em)
```

[^n]: a footnote
:::

- a

  ::: notes
  Second \\poscite{smith2003}, unknown [@nobody2000].
  :::

## Three

::: {.no-slides}
::: notes
Not in the deck.
:::
:::

::: notes
<!-- nothing to say -->
:::

End.
"""
    NOTE = ('Say **this**, see Section 2 and $x_1 + y$.\n\n'
            '- first (Smith and Taylor 2003, p. 3; 2003)\n'
            '- `code @smith2003` and small by Smith and Taylor (2003, p. 4).\n\n'
            'A drawing\n\n'
            "Second Smith and Taylor's (2003), unknown [@nobody2000].")

    def ways(self) -> dict:
        exe = str(RustBinary.binary()) if shutil.which('cargo') else None
        cli = [sys.executable, str(ROOT / 'bin' / 'octavo')]
        out = {}
        if HAVE_PANDOC and shutil.which('typst'):
            out['python'] = (cli, 'off')
        if exe:
            out['both'] = (cli, exe)
            out['rust'] = ([exe], exe)
        if not out:
            self.skipTest('cargo, または pandoc と typst が要る')
        return out

    def build(self, way: tuple, root: Path) -> str:
        cli, rust = way
        # the Rust octavo alone: a Python CLI it could hand over to would hide what it cannot do
        env = dict(os.environ, OCTAVO_RUST=rust, OCTAVO_LANG='en', OCTAVO_PYTHON_CLI='none')
        r = subprocess.run([*cli, 'build', '--compile', '--no-analysis', '--offline', '--json'], cwd=root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout

    def project(self, name: str, text: str) -> Path:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), analysis=False, legacy=False, example=True)
        (root / 'docs' / name).mkdir(parents=True)
        (root / 'docs' / name / f'{name}.md').write_text(text, encoding='utf-8')
        bib = next(root.rglob('literature.bib'))
        bib.write_text('@article{smith2003,\n  author = {Smith, Alice and Taylor, Bob},\n'
                       '  title = {An Example},\n  journal = {J},\n  year = {2003}\n}\n',
                       encoding='utf-8')
        return root

    def test_a_deck(self):
        for name, way in self.ways().items():
            with self.subTest(way=name):
                root = self.project('talk', self.TALK)
                f = root / 'build' / 'slides' / 'talk.pdfpc'
                self.assertIn('speaker notes for presenter programs: build/slides/talk.pdfpc',
                              self.build(way, root))
                first = f.read_bytes()
                got = json.loads(first.decode('utf-8'))
                # the title page is page 1; exactly the schema's keys (it allows no other)
                self.assertEqual(got, {'pdfpcFormat': 2, 'disableMarkdown': False, 'pages': [
                    {'idx': 2, 'label': '3', 'overlay': 0, 'note': self.NOTE}]})
                self.assertNotIn(b'\r', first)

                # changed by a presenter program: left alone, and said so
                f.write_text(first.decode('utf-8').replace('Say', 'Shout'), encoding='utf-8')
                self.assertIn('was changed after Octavo wrote it', self.build(way, root))
                self.assertIn('Shout', f.read_text(encoding='utf-8'))
                # deleted: written again
                f.unlink()
                self.build(way, root)
                self.assertEqual(f.read_bytes(), first)
                # no notes any more: the file goes
                md = root / 'docs' / 'talk' / 'talk.md'
                md.write_text('---\ntitle: Talk\noutputs: [slides]\n---\n\n## One\n\nText.\n',
                              encoding='utf-8')
                self.build(way, root)
                self.assertEqual([p.name for p in f.parent.iterdir() if 'pdfpc' in p.name], [])

    def test_the_preview_writes_them_and_still_shows_a_split_slide(self):
        # the notes' pages are read after the screen was told: read before, the split (which moves
        # the last note to the next page) would no longer be seen as a change
        if not (shutil.which('cargo') and HAVE_PANDOC and shutil.which('pdftotext')):
            self.skipTest('cargo, pandoc と pdftotext が要る')
        exe = str(RustBinary.binary())
        text = ('---\ntitle: Talk\nlang: en\noutputs: [slides]\n---\n\n## Long\n\n::: notes\nat the top\n:::\n\n'
                + '\n'.join(f'- item {i}' for i in range(30)) + '\n\n::: notes\nat the end\n:::\n\nLast.\n')
        ask = json.dumps({'id': 1, 'doc': 'talk', 'to': 'typst-slides'}) + '\n{"quit": true}\n'
        for name, argv, more in (
                ('rust', [exe], {}),
                ('python', [sys.executable, str(ROOT / 'bin' / 'octavo')], {'OCTAVO_PREVIEW_PYTHON': '1'})):
            with self.subTest(server=name):
                root = self.project('talk', text)
                r = subprocess.run([*argv, 'preview-server'], input=ask, cwd=root, capture_output=True,
                                   text=True, encoding='utf-8', timeout=300,
                                   env=dict(os.environ, OCTAVO_RUST=exe, OCTAVO_LANG='en', **more))
                said = [json.loads(x) for x in r.stdout.splitlines()]
                self.assertIn('updated', [m.get('event') for m in said], r.stdout + r.stderr)
                f = root / 'build' / 'slides' / 'talk.pdfpc'
                pages = json.loads(f.read_text(encoding='utf-8'))['pages']
                text_of = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(f.with_suffix('.pdf')), '-'],
                                         capture_output=True, text=True, encoding='utf-8').stdout
                last = [i for i, page in enumerate(text_of.split('\f')) if 'Last.' in page]
                self.assertGreater(last[0], 1)                 # the slide was split
                self.assertEqual([(p['idx'], p['note']) for p in pages],
                                 [(1, 'at the top'), (last[0], 'at the end')])

    def test_the_sample_shared_with_the_reader(self):
        # pdfpc-sample.pdfpc is in the tests of the program that reads it too: change both together
        here = ROOT / 'tests'
        for name, way in self.ways().items():
            with self.subTest(way=name):
                root = self.project('sample', (here / 'pdfpc-sample.md').read_text(encoding='utf-8'))
                self.build(way, root)
                self.assertEqual(
                    json.loads((root / 'build' / 'slides' / 'sample.pdfpc').read_text(encoding='utf-8')),
                    json.loads((here / 'pdfpc-sample.pdfpc').read_text(encoding='utf-8')))

    def test_the_sessions_of_a_lecture_in_japanese(self):
        text = ('---\ntitle: 講義\noutputs: [slides]\n---\n\n\\session{第1回} {#w1}\n\n# 導入\n\n'
                '## 一枚目\n\n本文\n\n::: notes\n@smith2003 と [@smith2003] を話す。@sec-b も。\n:::\n\n'
                '\\session{第2回} {#w2}\n\n# 続き\n\n## 二枚目 {#sec-b}\n\n本文\n\n'
                '::: notes\n二回目\n:::\n')
        got = {}
        for name, way in self.ways().items():
            with self.subTest(way=name):
                root = self.project('lec', text)
                self.build(way, root)
                out = root / 'build' / 'slides'
                got[name] = {p.name: p.read_text(encoding='utf-8') for p in out.glob('*.pdfpc')}
                self.assertEqual(sorted(got[name]), ['lec-slides-w1.pdfpc', 'lec-slides-w2.pdfpc'])
                note = json.loads(got[name]['lec-slides-w1.pdfpc'])['pages'][0]['note']
                self.assertEqual(note, 'Smith・Taylor（2003） と （Smith・Taylor 2003） を話す。第2.1節 も。')
                self.assertNotIn('@', note)
                # a session renamed: its old file goes, unless it was changed
                (out / 'lec-slides-w2.pdfpc').write_text('mine', encoding='utf-8')
                md = root / 'docs' / 'lec' / 'lec.md'
                md.write_text(text.replace('{#w1}', '{#x1}').replace('{#w2}', '{#x2}'), encoding='utf-8')
                self.build(way, root)
                self.assertEqual(sorted(p.name for p in out.glob('*.pdfpc')),
                                 ['lec-slides-w2.pdfpc', 'lec-slides-x1.pdfpc', 'lec-slides-x2.pdfpc'])
        for name in got:
            self.assertEqual(got[name], next(iter(got.values())), name)


class RustBuildCommand(unittest.TestCase):
    """`octavo build --json` answered by the Rust octavo itself (no Python): the same results, the
    same files and the same PDFs as the Python CLI; what it cannot do it hands to the Python CLI."""

    PAPER = """---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

Text [@smith2003] and @sec-more.

# More {#sec-more}

Done.
"""
    APPENDIX = """# Extra {#sec-extra}

More text, see @sec-intro.
"""

    def project(self, root_parent: Path) -> Path:
        root = make_project(root_parent, docs=(), analysis=False, legacy=False, example=True)
        (root / 'docs' / 'lec').mkdir(parents=True)
        items = '\n'.join(f'- 項目 {i}' for i in range(30))
        (root / 'docs' / 'lec' / 'lec.md').write_text(
            RustBuild.LECTURE.replace('@@ITEMS@@', items), encoding='utf-8')
        (root / 'docs' / 'paper').mkdir(parents=True)
        (root / 'docs' / 'paper' / 'paper.md').write_text(self.PAPER, encoding='utf-8')
        (root / 'docs' / 'paper' / 'appendix.md').write_text(self.APPENDIX, encoding='utf-8')
        return root

    def run_build(self, argv: list, root: Path, env: dict) -> tuple:
        r = subprocess.run(argv, cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
        masked = r.stdout.replace(str(root.resolve()), '<root>').replace(str(root), '<root>')
        return r.returncode, masked, r.stderr

    def snapshot(self, root: Path) -> dict:
        files = {}
        for p in sorted((root / 'build').rglob('*')):
            rel = p.relative_to(root).as_posix()
            if p.suffix == '.typ' or p.name.endswith(('.octavo-cuts.json', '.notes.json', '.pdfpc')):
                files[rel] = p.read_text(encoding='utf-8')
            elif p.suffix == '.pdf':
                txt = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(p), '-'], capture_output=True,
                                     text=True, encoding='utf-8').stdout
                files[rel] = txt
        return files

    def test_the_same_results_files_and_pdfs_as_python(self):
        self.same_as_python('en')

    def test_the_same_report_in_japanese(self):
        # the report lines are a person's text: in Japanese when the display language is
        self.same_as_python('ja')

    def same_as_python(self, lang: str):
        if not (shutil.which('cargo') and HAVE_PANDOC and shutil.which('pdftotext')):
            self.skipTest('cargo, pandoc と pdftotext が要る')
        if os.name == 'nt':
            self.skipTest('the fake Python CLI is a shell script')
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        fake = d / 'fake-python-cli'
        fake.write_text('#!/bin/sh\necho "handed to python: $*" >&2\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)
        args = ['build', '--compile', '--json', '--no-analysis', '--offline']
        got = {}
        for mode in ('python', 'rust'):
            root = self.project(d / mode)
            env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG=lang)
            if mode == 'python':
                argv = [sys.executable, str(ROOT / 'bin' / 'octavo'), *args]
            else:
                argv = [str(exe), *args]
                env['OCTAVO_PYTHON_CLI'] = str(fake)        # a hand-off would fail loudly
            for _ in range(2):          # the second build reuses what the first kept
                code, out, err = self.run_build(argv, root, env)
                self.assertNotIn('handed to python', err)
                self.assertEqual(code, 0, out + err)
            got[mode] = (json.loads(out), self.snapshot(root))
        (pj, pf), (rj, rf) = got['python'], got['rust']
        self.assertEqual(rj, pj)
        self.assertIn('build/slides/lec-slides-w1.pdf', rf)
        self.assertIn('build/pdf/paper.pdf', rf)
        self.assertEqual(sorted(rf), sorted(pf))
        for name in rf:
            self.assertEqual(rf[name], pf[name], name)

    def test_what_it_cannot_do_goes_to_the_python_cli(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if os.name == 'nt':
            self.skipTest('the fake Python CLI is a shell script')
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        fake = d / 'fake-python-cli'
        fake.write_text('#!/bin/sh\necho "handed to python: $*" >&2\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)
        root = self.project(d / 'p')
        env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en', OCTAVO_PYTHON_CLI=str(fake))
        for extra in (['--to', 'word'], ['--to', 'word', '--json'], ['--to', 'all']):
            argv = [str(exe), 'build', '--compile', '--no-analysis', '--offline', *extra]
            code, _, err = self.run_build(argv, root, env)
            self.assertEqual(code, 7, extra)
            self.assertIn('handed to python: build', err)


class PreviewLinePositions(unittest.TestCase):
    """The preview's Rust octavo tells where each manuscript line went in the PDF (marks that are
    Typst comments, read back from the glyphs' sources), so the preview follows the cursor without
    searching text. The marks change nothing in the layout."""

    def test_each_marked_line_is_on_its_page_and_the_pdf_is_unchanged(self):
        if not (shutil.which('cargo') and HAVE_PANDOC and shutil.which('pdftotext')):
            self.skipTest('cargo, pandoc と pdftotext が要る')
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = RustBuildCommand().project(d / 'p')
        env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en')
        ask = ''.join(json.dumps(x) + '\n' for x in (
            {'id': 1, 'doc': 'lec', 'to': 'typst'}, {'id': 2, 'doc': 'lec-w1', 'to': 'typst-slides'},
            {'quit': True}))
        r = subprocess.run([str(exe), 'preview-server'], input=ask, cwd=root, capture_output=True,
                           text=True, encoding='utf-8', env=env, timeout=300)
        got = {}
        for line in r.stdout.splitlines():
            m = json.loads(line)
            if 'results' in m:
                got[m['id']] = m['results'][0]
            elif m.get('event') == 'updated' and m.get('lines') is not None:
                got[m['id']]['lines'] = m['lines']
        src = (root / 'docs' / 'lec' / 'lec.md').read_text(encoding='utf-8').split('\n')
        shown = {}
        for rid, res in got.items():
            self.assertTrue(res['ok'], res['report'])
            lines = res['lines']
            self.assertTrue(lines, rid)
            self.assertEqual([x[0] for x in lines], sorted(x[0] for x in lines))
            for line, page, y in lines:
                self.assertTrue(0 <= y <= 1)
                text = subprocess.run(['pdftotext', '-enc', 'UTF-8', '-f', str(page), '-l', str(page),
                                       res['compiled'], '-'], capture_output=True, text=True,
                                      encoding='utf-8').stdout
                # the line's first plain words (references and citations print otherwise)
                plain = re.sub(r'@[\w:-]+|\[[^\]]*\]', ' ', re.sub(r'^\s*([-*+]|\d+[.)]|#+)\s+', '',
                                                                   src[line - 1]))
                self.assertIn(plain.split()[0], text, (rid, line, page))
            shown[rid] = Path(res['compiled']).read_bytes()
        # the same layout as `octavo build` (which has no marks): the words in the same places
        subprocess.run([str(exe), 'build', '--compile', '--json', '--no-analysis', '--offline'],
                       cwd=root, capture_output=True, env=env, check=True)
        for rid, built in ((1, root / 'build' / 'pdf' / 'lec.pdf'),
                           (2, root / 'build' / 'slides' / 'lec-slides-w1.pdf')):
            boxes = []
            for pdf in (got[rid]['compiled'], built):
                x = subprocess.run(['pdftotext', '-bbox', str(pdf), '-'], capture_output=True,
                                   text=True, encoding='utf-8').stdout
                boxes.append(re.findall(r'<word .*?</word>', x))
            self.assertEqual(boxes[0], boxes[1], rid)


class TypstErrorsInTheManuscript(unittest.TestCase):
    """A Typst error points at the generated .typ; beside each .typ the Rust build writes
    `<name>.typ.octavo-lines.json` ({"source", "sha256" of the .typ, "lines": [[typ_line, md_line], ...]}:
    from typ_line on, line typ_line + k came from md_line + k), so the extension can show the error at
    the manuscript's line. The .typ itself is the same as without it."""

    MD = """---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

First paragraph
on two lines.

- an item
- another

```{=typst}
#let ok = 1
#nosuchfunc()
```

Last paragraph.
"""

    def test_the_error_maps_to_the_manuscript_line(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), analysis=False, legacy=False, example=False)
        (root / 'docs' / 'paper').mkdir(parents=True, exist_ok=True)
        src = root / 'docs' / 'paper' / 'paper.md'
        src.write_text(self.MD, encoding='utf-8')
        env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(exe), 'build', 'paper', '--compile', '--json', '--no-analysis', '--offline',
                            '--no-citations'], cwd=root, capture_output=True, text=True, encoding='utf-8',
                           env=env)
        got = json.loads(r.stdout)
        res = got['results'][0]
        self.assertFalse(res['ok'])
        report = '\n'.join(res['report'])
        m = re.search(r'error: unknown variable: nosuchfunc\n\s*┌─ (\S+?):(\d+):\d+', report)
        self.assertIsNotNone(m, report)
        body = Path(res['outputs'][0]).parent / m.group(1)
        side = Path(str(body) + '.octavo-lines.json')
        self.assertTrue(side.is_file(), sorted(p.name for p in body.parent.iterdir()))
        info = json.loads(side.read_text(encoding='utf-8'))
        self.assertEqual(Path(info['source']).resolve(), src.resolve())
        import hashlib
        self.assertEqual(info['sha256'], hashlib.sha256(body.read_bytes()).hexdigest())
        typ_line = int(m.group(2))
        start = max((e for e in info['lines'] if e[0] <= typ_line), key=lambda e: e[0])
        md_line = start[1] + (typ_line - start[0])
        self.assertEqual(self.MD.split('\n')[md_line - 1], '#nosuchfunc()')
        # the paragraphs map too: the generated line of "Last paragraph." -> its manuscript line
        typ = body.read_text(encoding='utf-8').split('\n')
        t = next(i + 1 for i, l in enumerate(typ) if 'Last paragraph.' in l)
        start = max((e for e in info['lines'] if e[0] <= t), key=lambda e: e[0])
        self.assertEqual(self.MD.split('\n')[start[1] + (t - start[0]) - 1], 'Last paragraph.')
        self.assertNotIn('/*o:', '\n'.join(typ))


class RustPlay(unittest.TestCase):
    """For the classes below: the Python and the Rust CLI go through the same steps in a copy each, and
    everything seen from outside must be equal. quarto, Rscript and uv are small stand-ins that write down
    how they were called."""

    QUARTO = r'''#!/bin/sh
if [ "$1" = --version ]; then echo 9.9.9; exit 0; fi
{ echo "quarto $*"; echo "cwd $(pwd)"; env | grep -E '^(OCTAVO_(ROOT|VALUES_DIR|FIGURE_DIR|TABLE_DIR|INPUT_.*)|QUARTO_PYTHON)=' | sort; } >> "$FAKE_LOG"
src="$2"; stem=$(basename "$src" .qmd)
if grep -q FAIL-ALWAYS "$src"; then i=0; while [ $i -lt 30 ]; do echo "line $i"; i=$((i+1)); done; echo "Error: broken $stem" >&2; exit 1; fi
if grep -q FAIL-LIB "$src"; then echo "libglpk.so.40: cannot open shared object file" >&2; echo "libodd.so.1: cannot open shared object file" >&2; exit 1; fi
if grep -q FAIL-PKG "$src" && [ ! -f "$OCTAVO_ROOT/pkg-installed" ]; then echo "there is no package called newpkg" >&2; exit 1; fi
if grep -q WRITES-DERIVED "$src"; then mkdir -p "$OCTAVO_ROOT/data/derived"; echo "derived 2" > "$OCTAVO_ROOT/data/derived/x.csv"; fi
if grep -q KEEPS "$src"; then mkdir -p "$(dirname "$src")/${stem}_cache"; fi
n=1; if grep -q CHUNK-MOVES "$src"; then case "$*" in *" --cache"*) n=2;; esac; fi
printf '{"%s_n": %s, "%s_x": 1.5}' "$stem" "$n" "$stem" > "$OCTAVO_VALUES_DIR/$stem.json"
'''
    RSCRIPT = r'''#!/bin/sh
{ echo "Rscript in $(pwd)"; cat "$1"; } >> "$FAKE_LOG"
if grep -Eq 'renv::restore|languageserver' "$1"; then echo "R at work"; exit ${FAKE_R_EXIT:-0}; fi
if grep -q OCTAVO-MISSING: "$1"; then [ -n "$FAKE_R_BROKEN" ] || printf '\nOCTAVO-MISSING: %s \n' "$FAKE_R_MISSING"; exit 0; fi
echo "R said this"; echo "and that" >&2
[ -n "$FAKE_R_FAILED" ] || touch pkg-installed
printf 'progress \rOCTAVO-INSTALLED: %s \nOCTAVO-FAILED: %s\n' "$FAKE_R_INSTALLED" "$FAKE_R_FAILED"
'''
    UV = r'''#!/bin/sh
{ echo "uv $*"; echo "cwd $(pwd)"; env | grep '^VIRTUAL_ENV=' ; } >> "$FAKE_LOG"
echo "uv at work"; [ "$1" != venv ] || mkdir -p "$2"; exit ${FAKE_UV_EXIT:-0}
'''
    QMD = '---\ntitle: "{stem}"\n---\n\nProse.\n\n```{{{lang}}}\nx <- 1  # {note}\n```\n'

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if os.name == 'nt':
            self.skipTest('the stand-ins are shell scripts')
        self.exe = RustBinary.binary()

    def project(self, root: Path, qmds: dict, config: str = '', files: dict | None = None) -> None:
        root.mkdir(parents=True)
        (root / 'octavo.toml').write_text(
            'lang = "en"\nanalysis = ["analysis/*.qmd"]\n' + config
            + '\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        paper = {'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\n\nn = {{a_n}}.\n'}
        for name, text in {**paper, **(files or {})}.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        for name, text in qmds.items():
            stem = Path(name).stem
            if not text.startswith('---'):
                lang = 'python' if text.startswith('python ') else 'r'
                text = self.QMD.format(stem=stem, lang=lang, note=text)
            (root / 'analysis').mkdir(exist_ok=True)
            (root / 'analysis' / name).write_text(text, encoding='utf-8')

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, tools=('quarto', 'Rscript'), **kw) -> None:
        """Both CLIs go through the same steps (a list of arguments, or a function of the project's
        folder) in a copy each; everything seen from outside must be equal."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        bin_ = d / 'bin'
        bin_.mkdir()
        # only these tools: whatever quarto / R this machine has must not be found
        for name in ('sh', 'env', 'grep', 'sort', 'basename', 'dirname', 'cat', 'touch', 'mkdir', 'uname'):
            os.symlink(shutil.which(name), bin_ / name)
        for name, text in (('quarto', self.QUARTO), ('Rscript', self.RSCRIPT), ('uv', self.UV)):
            if name in tools:
                (bin_ / name).write_text(text, encoding='utf-8')
                (bin_ / name).chmod(0o755)
        fake = d / 'fake-python-cli'
        fake.write_text('#!/bin/sh\necho "handed to python: $*" >&2\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)
        seen = {}
        for mode in ('python', 'rust'):
            root = d / mode / 'project'
            self.project(root, **kw)
            (d / 'home').mkdir(exist_ok=True)
            log = d / f'{mode}.log'
            log.write_text('', encoding='utf-8')
            e = {k: v for k, v in os.environ.items() if k not in ('QUARTO_PYTHON', 'OCTAVO_RUST_WHY')}
            e.update(PATH=str(bin_), OCTAVO_LANG=lang, FAKE_LOG=str(log), OCTAVO_RUST=str(self.exe),
                     HOME=str(d / 'home'), OCTAVO_FONTS_FETCH='off', OCTAVO_RUST_WHY='1', **(env or {}))
            if mode == 'python':
                head = [sys.executable, str(ROOT / 'bin' / 'octavo')]
            else:
                head = [str(self.exe)]
                e['OCTAVO_PYTHON_CLI'] = str(fake)        # a hand-off would show
            mask = lambda s: re.sub(r'\(\d+\.\ds\)|（\d+\.\d 秒）', '(T s)', re.sub(
                r'octavo-(missing|check|env|r-editor)-\w+', r'octavo-\1-X', re.sub(
                    r'"rendered_at": \d+\.\d+', '"rendered_at": T', s.replace(str(root), '<root>'))))
            out = []
            for step in steps:
                if callable(step):
                    step(root)
                    continue
                r = subprocess.run(head + step, cwd=root, capture_output=True, text=True, encoding='utf-8', env=e)
                out.append((step, r.returncode, mask(r.stdout), mask(r.stderr)))
            files = {}
            for p in sorted(root.rglob('*')):
                rel = p.relative_to(root).as_posix()
                if p.is_dir() or (rel.startswith('build/') and not (
                        rel.startswith(self.SEE) and p.suffix in ('.typ', '.svg', '.pdf'))):
                    continue
                if p.suffix in ('.pdf', '.png', '.csv'):      # a PDF carries the time it was made
                    files[rel] = pdf_words(p) if p.suffix == '.pdf' else p.read_bytes()
                    continue
                text = p.read_text(encoding='utf-8')
                if p.name == '.analysis-stamp.json':
                    # the times differ, but must be numbers in the same places
                    text = re.sub(r'(_at|newest)": \d+\.\d+(e\d+)?', r'\1": T', text)
                files[rel] = re.sub(r'"_taken": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d"', '"_taken": T', mask(text))
            seen[mode] = (out, mask(log.read_text(encoding='utf-8')), files)
        for a, b in zip(seen['python'][0], seen['rust'][0]):
            self.assertEqual(b, a)
        self.assertEqual(seen['rust'][1], seen['python'][1])          # how quarto and R were called
        self.assertEqual(seen['rust'][2], seen['python'][2])          # what was written
        self.last = seen['python']

    @staticmethod
    def edit(name: str, text: str = '\nMore prose.\n', later: float = 5):
        def step(root: Path):
            p = root / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text((p.read_text(encoding='utf-8') if p.exists() else '') + text, encoding='utf-8')
            os.utime(p, (time.time() + later, time.time() + later))
        return step

    @staticmethod
    def touch(name: str):
        return lambda root: os.utime(root / name, (time.time() + 5, time.time() + 5))

    RUN = ['analysis', 'run']
    SEE = ('\0',)          # folders under build/ whose files are compared too


class RustAnalysis(RustPlay):
    """`octavo analysis run|mark-fresh|prose|missing|install`, `octavo env` and a build with a stale
    analysis, answered by the Rust octavo itself: the same words, calls and records as Python's."""

    def test_run_what_is_stale(self):
        for lang in ('en', 'ja'):
            self.play([self.RUN, self.RUN, ['analysis', '--json'], self.touch('analysis/a.qmd'), self.RUN,
                       self.edit('analysis/a.qmd'), self.RUN, [*self.RUN, '--force'], [*self.RUN, 'b'],
                       [*self.RUN, 'analysis/a.qmd', 'b.qmd'], [*self.RUN, 'nothing']],
                      lang, qmds={'a.qmd': 'one', 'b.qmd': 'python two'})
            self.assertIn('analysis/a.qmd', self.last[1])

    def test_a_failure(self):
        for lang in ('en', 'ja'):
            self.play([self.RUN, self.RUN], lang,
                      qmds={'a.qmd': 'FAIL-ALWAYS', 'b.qmd': 'fine', 'c.qmd': 'python FAIL-LIB'})
            self.assertEqual(self.last[0][0][1], 1)

    def test_r_packages_are_installed_and_it_runs_again(self):
        renv = {'renv/activate.R': '# renv\n'}
        for lang in ('en', 'ja'):
            self.play([self.RUN], lang, {'FAKE_R_INSTALLED': 'newpkg other'}, qmds={'a.qmd': 'FAIL-PKG'}, files=renv)
            self.play([self.RUN], lang, {'FAKE_R_FAILED': 'newpkg'}, qmds={'a.qmd': 'FAIL-PKG'}, files=renv)
            self.play([self.RUN], lang, qmds={'a.qmd': 'FAIL-PKG'}, files=renv)                # nothing was missing
            self.play([self.RUN], lang, qmds={'a.qmd': 'FAIL-PKG'})                            # no renv
            self.play([self.RUN], lang, qmds={'a.qmd': 'FAIL-PKG'}, files=renv, tools=('quarto',))   # no R

    def test_missing_and_install(self):
        renv = {'renv/activate.R': '# renv\n'}
        q = 'analysis/a.qmd'
        steps = [['analysis', 'missing', q, '--json'], ['analysis', 'missing', q], ['analysis', 'install', q, '--json'],
                 ['analysis', 'install', q, 'analysis/b.qmd'], ['analysis', 'missing'], ['analysis', 'install']]
        two = {'a.qmd': 'one', 'b.qmd': 'two'}
        for lang in ('en', 'ja'):
            for env in ({'FAKE_R_MISSING': 'p1 p2', 'FAKE_R_INSTALLED': 'p1', 'FAKE_R_FAILED': 'p2'},
                        {'FAKE_R_MISSING': '', 'FAKE_R_INSTALLED': 'p1 p2'}, {'FAKE_R_BROKEN': '1'}):
                self.play(steps, lang, env, qmds=two, files=renv)
            self.play(steps, lang, qmds=two)                                   # no renv
            self.play(steps, lang, qmds=two, files=renv, tools=('quarto',))    # no R

    def test_deps_manual_and_the_order(self):
        # the first writes what the second reads; own settings in the .qmd; the config's options
        qmds = {'a.qmd': 'WRITES-DERIVED',
                'b.qmd': '---\ntitle: b\noctavo:\n  deps: ["data/derived/*", "data/none.csv"]\n---\n\n```{r}\n1\n```\n',
                'm.qmd': '---\ntitle: m\noctavo:\n  manual: true\n---\n\n```{r}\n1\n```\n'}
        self.play([self.RUN, self.edit('data/raw/r.csv', 'x\n'), self.RUN, ['build', '--json', '--offline'],
                   ['analysis', 'mark-fresh', 'm'], ['analysis', '--json'], ['analysis', 'mark-fresh'],
                   ['analysis', 'mark-fresh', 'zzz']],
                  qmds=qmds, config='analysis_to = "html"\nanalysis_args = ["--quiet", "-P", "n:3"]\n'
                                    'analysis_deps = ["data/raw/*"]\n',
                  files={'data/raw/r.csv': 'r\n', 'data/derived/x.csv': 'derived 1\n'})

    def test_the_environment_quarto_gets(self):
        self.play([self.RUN], qmds={'a.qmd': 'python one'}, config='[inputs]\nprep = "other"\n',
                  files={'.venv/bin/python': '#!/bin/sh\nexit 1\n', 'other/x.csv': '1\n'})
        self.assertIn('QUARTO_PYTHON=<root>/.venv/bin/python', self.last[1])
        self.assertIn('OCTAVO_INPUT_PREP=<root>/other', self.last[1])

    def test_prose(self):
        keep, prose = [*self.RUN, '--keep-cache'], ['analysis', 'prose', 'analysis/a.qmd', '--json']
        for lang in ('en', 'ja'):
            self.play([prose, self.RUN, prose, self.edit('analysis/a.qmd'), prose, keep, prose,
                       self.edit('analysis/a.qmd'), prose, prose, ['analysis', '--json'],
                       self.edit('analysis/a.qmd', '\nInline `r x` code.\n'), prose, ['analysis', 'prose', 'a'],
                       ['analysis', 'prose'], ['analysis', 'prose', 'zzz', '--json']],
                      lang, qmds={'a.qmd': 'KEEPS'})
            self.play([keep, self.edit('analysis/a.qmd'), prose], lang, qmds={'a.qmd': 'KEEPS CHUNK-MOVES'})
            self.play([keep, self.edit('analysis/a.qmd'), prose], lang,
                      qmds={'a.qmd': '---\ntitle: a\n---\n\n```{r}\n#| cache: false\n1  # KEEPS\n```\n'})
            self.play([keep], lang, qmds={'a.qmd': 'python KEEPS'})             # no jupyter-cache

    def test_without_quarto_and_without_an_analysis(self):
        for lang in ('en', 'ja'):
            self.play([self.RUN, ['build', '--json', '--offline']], lang, tools=(), qmds={'a.qmd': 'one', 'b.qmd': 'two'},
                      files={'assets/values/a.json': '{"a_n": 1}'})
            self.play([self.RUN, ['analysis', 'mark-fresh', 'a']], lang, qmds={})

    def test_a_build_runs_the_stale_analysis_first(self):
        for lang in ('en', 'ja'):
            self.play([['build', '--json', '--offline'], ['build', '--json', '--offline'], self.edit('analysis/a.qmd'),
                       ['build', '--json', '--offline', '--force-analysis']], lang, qmds={'a.qmd': 'one'})
            self.assertEqual(self.last[1].count('quarto render'), 2)
            self.play([['build', '--json', '--offline'], ['build', '--json', '--offline', '--no-analysis']], lang,
                      qmds={'a.qmd': 'FAIL-ALWAYS'}, files={'assets/values/a.json': '{"a_n": 1}'})
            self.assertEqual(self.last[0][0][1], 1)

    def test_a_build_handed_over_after_the_analysis_does_not_run_it_again(self):
        # a formula it cannot read needs pandoc's whole conversion: the Rust octavo finds that out only after the
        # analysis ran, and passes the build on without the analysis
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'project'
        self.project(root, {'a.qmd': 'one', 'm.qmd': '---\ntitle: m\noctavo:\n  manual: true\n---\n'},
                     files={'docs/paper/paper.md': '---\ntitle: P\noutputs: [pdf]\n---\n\n'
                                                   '$\\unknowncommand{x}$\n'})
        (d / 'quarto').write_text(self.QUARTO, encoding='utf-8')
        (d / 'python-cli').write_text('#!/bin/sh\necho "handed: $*"\n', encoding='utf-8')
        for name in ('quarto', 'python-cli'):
            (d / name).chmod(0o755)
        env = dict(os.environ, PATH=f'{d}{os.pathsep}{os.environ["PATH"]}', FAKE_LOG=str(d / 'log'),
                   OCTAVO_PYTHON_CLI=str(d / 'python-cli'), OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(self.exe), 'build', '--json', '--force-analysis', '--offline'], cwd=root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.stdout, 'handed: build --json --offline --no-analysis\n', r.stderr)
        self.assertEqual((d / 'log').read_text(encoding='utf-8').count('quarto render'), 1)

    @unittest.skipIf(hasattr(os, 'geteuid') and os.geteuid() == 0, 'root may write anywhere')
    def test_a_record_that_cannot_be_written_is_a_failure(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'project'
        self.project(root, {'a.qmd': 'one'}, files={'assets/values/.analysis-stamp.json': '{}'})
        (root / 'assets/values/.analysis-stamp.json').chmod(0o444)
        r = subprocess.run([str(self.exe), 'analysis', 'mark-fresh', 'a'], cwd=root, capture_output=True, text=True,
                           encoding='utf-8')
        self.assertEqual(r.returncode, 1)
        self.assertIn('.analysis-stamp.json', r.stderr)

    def test_the_environment(self):
        env, both = ['env'], ('uv', 'Rscript')
        req = {'requirements.txt': '# a comment\n\npandas==2.3.1\n'}
        for lang in ('en', 'ja'):
            self.play([env, env], lang, tools=both, qmds={'a.qmd': 'one'}, files={'requirements.txt': '# none\n'})
            self.assertIn('renv::init(', self.last[1])
            self.play([env], lang, tools=both, qmds={'a.qmd': 'one', 'b.qmd': 'python two'}, files=req)
            self.play([env], lang, tools=both, qmds={'b.qmd': 'python two'}, files=req)       # no renv
            self.assertNotIn('Rscript', self.last[1])
            for only in (('uv',), ('Rscript',), ()):
                self.play([env], lang, tools=only, qmds={'a.qmd': 'one'}, files=req)
            self.play([env], lang, tools=(), qmds={'b.qmd': 'python two'})
            self.play([env], lang, {'FAKE_UV_EXIT': '3'}, both, qmds={'a.qmd': 'one'})
            self.play([env], lang, {'FAKE_R_EXIT': '1'}, both, qmds={'a.qmd': 'one'})
            self.play([env], lang, tools=both, qmds={})

    def test_the_r_library_of_the_editor(self):
        for lang in ('en', 'ja'):
            for env in ({}, {'FAKE_R_EXIT': '1'}):
                self.play([['setup', '--r-editor']], lang, env, qmds={})
            self.play([['setup', '--r-editor']], lang, qmds={}, tools=())

    def test_values_are_kept_as_the_previous_ones(self):
        self.play([self.RUN, self.edit('assets/values/z.json', '{"z": 1523.0, "名": "字", "n": 1523, "e": 1e-7}'),
                   self.edit('analysis/a.qmd'), self.RUN], qmds={'a.qmd': 'one'})


def pdf_words(p: Path) -> str:
    """The words of a PDF; without pdftotext (as on the public CI) only that it is one, or what stands in for one."""
    tool = shutil.which('pdftotext')
    if tool is None:
        data = p.read_bytes()
        return 'a PDF' if data.startswith(b'%PDF-') and len(data) > 1000 else repr(data)
    return subprocess.run([tool, '-enc', 'UTF-8', str(p), '-'], capture_output=True, text=True, encoding='utf-8').stdout


# argparse of Python 3.11 refuses a positional argument after an option (`set --json KEY VALUE`), which 3.12's and
# the Rust octavo take
newer_argparse = unittest.skipIf(sys.version_info < (3, 12), 'argparse of 3.11 reads the arguments otherwise')


class RustZoteroPlay(RustPlay):
    """For the two classes below: as RustPlay, but each CLI also has a home of its own (compared too, with
    the files' modes), a step may give standard input and environment variables, and both talk to a mock
    Zotero on 127.0.0.1 which writes down every request. Nothing here can reach a real Zotero: both
    addresses are replaced for every command that runs."""

    TOML = 'lang = "en"\nbib_file = "literature/literature.bib"\n{config}\n[documents.docs]\nsrc = "docs/*/"\n'

    def project(self, root: Path, config: str = '', files: dict | None = None) -> None:
        root.mkdir(parents=True)
        base = {'octavo.toml': self.TOML.format(config=config),
                'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\n\nHello.\n'}
        for name, text in {**base, **(files or {})}.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))

    @staticmethod
    def step(*args, stdin: str = '', **env):
        return {'args': list(args), 'stdin': stdin, 'env': env}

    def tree(self, top: Path) -> dict:
        got = {}
        for p in sorted(top.rglob('*')):
            if p.is_file():
                raw = p.read_bytes().replace(str(top).encode(), b'<top>')
                raw = re.sub(rb'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d|\d{8}T\d{6}', b'<time>', raw)
                name = re.sub(r'\d{8}T\d{6}', '<time>', p.relative_to(top).as_posix())
                got[name] = (oct(p.stat().st_mode & 0o777), raw)
        return got

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, zotero=None, **kw) -> None:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        fake = d / 'fake-python-cli'
        fake.write_text('#!/bin/sh\necho "handed to python: $*" >&2\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)

        def one(mode: str) -> tuple:
            top = d / mode
            root = top / 'project'
            self.project(root, **kw)
            (top / 'home').mkdir()
            server = zotero() if zotero else None
            closed = 'http://127.0.0.1:9'                    # nothing listens on the discard port
            address = server.start() if server else closed
            e = {k: v for k, v in os.environ.items()
                 if not k.startswith(('ZOTERO_', 'XDG_', 'OCTAVO_')) and not k.lower().endswith('_proxy')}
            e.update(HOME=str(top / 'home'), REFOLIO_CONFIG=str(top / 'home' / 'env'), OCTAVO_LANG=lang,
                     XDG_CACHE_HOME=str(top / 'cache'), OCTAVO_FONTS_FETCH='off',
                     OCTAVO_TEST_ZOTERO_LOCAL=f'{address}/local' if server else closed,
                     OCTAVO_TEST_ZOTERO_WEB=f'{address}/web' if server else closed, **(env or {}))
            if mode == 'python':
                head = [sys.executable, str(ROOT / 'bin' / 'octavo')]
                e['OCTAVO_RUST'] = 'off'
            else:
                head = [str(self.exe)]
                e.update(OCTAVO_PYTHON_CLI=str(fake), OCTAVO_RUST_WHY='1')      # a hand-off would show
            mask = lambda s: re.sub(r'\d{8}T\d{6}', '<time>', re.sub(
                r'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d', '<time>', s.replace(str(top), '<top>').replace(address, '<zotero>')))
            out = []
            for step in steps:
                if callable(step):
                    step(root) if not hasattr(step, 'server') else step(server)
                    continue
                step = step if isinstance(step, dict) else self.step(*step)
                r = subprocess.run(head + step['args'], cwd=root, capture_output=True, env={**e, **step['env']},
                                   input=step['stdin'].encode('utf-8'), timeout=120)
                got = (r.returncode, mask(r.stdout.decode('utf-8')), mask(r.stderr.decode('utf-8')))
                self.assertNotIn('Traceback', got[2], step['args'])
                out.append((step['args'], *got))
            if server:
                server.stop()
            return out, server.log if server else [], self.tree(top)

        import concurrent.futures
        with concurrent.futures.ThreadPoolExecutor(2) as pool:            # each has its own folder and server
            seen = dict(zip(('python', 'rust'), pool.map(one, ('python', 'rust'))))
        for a, b in zip(seen['python'][0], seen['rust'][0]):
            self.assertEqual(b, a)
        self.assertEqual(seen['rust'][1], seen['python'][1])          # every request to Zotero
        self.assertEqual(seen['rust'][2], seen['python'][2])          # every file, with its mode
        self.last = seen['python']

    def said(self, *args) -> tuple:
        """(exit code, stdout, stderr) of the last run of these arguments in the last play."""
        return [x[1:] for x in self.last[0] if x[0] == list(args)][-1]


class RustPriorwork(RustZoteroPlay):
    """`octavo priorwork` in all its forms, answered by the Rust octavo itself."""

    TEXT = PriorworkHandoff.TEXT + 'Again @PRIORWORK:10.1/neum.\n\n```\n@PRIORWORK:10.1/neum\n```\n'

    def inbox(self) -> dict:
        import hashlib
        m = json.loads((ROOT / 'tests' / 'handoff.json').read_text(encoding='utf-8'))
        cards = json.loads((ROOT / 'tests' / 'handoff-cards.json').read_text(encoding='utf-8'))
        sha = hashlib.sha256(self.TEXT.encode('utf-8')).hexdigest()
        at = 'literature/priorwork/'
        put = lambda name, **change: {at + name: json.dumps({**m, **change}, ensure_ascii=False)}
        coll = lambda name: {**(m['zotero_collection'] or {}), 'name': name}
        return {
            'literature/literature.bib':
                '@article{card1994,\n title={Minimum Wages}, doi={10.1/card}, year={1994}}\n'
                '@article{neumark2007,\n title={MW}, doi={https://doi.org/10.1/NEUM}, year={2007}}\n',
            'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\r\n\r\n'
                                   'As [@PRIORWORK:10.1/neum; @PRIORWORK:roe1999] shows.\r\n',
            'docs/paper/appendix.md': '# Extra\n\nNot x@PRIORWORK:10.1/neum, but -@PRIORWORK:10.1/neum, @PRIORWORK:10.1/NEUM. '
                                      '`@PRIORWORK:10.1/neum`\n',
            **put('20261028_mw.json', sha256=sha), at + m['text']: self.TEXT,
            **put('調査.json', survey='調査', topic='最低賃金', text='調査.md', sha256='0' * 64,
                  zotero_collection=coll(' main ')), at + '調査.md': '手で直した @PRIORWORK:10.9/x\r\n',
            **put('b.json', survey='b', text='b.md', cards=None, zotero_collection=coll('Linked')),
            **put('newer.json', survey=None, version=2, text='', zotero_collection=coll('"Q" \\ 調査 # x')),
            at + 'newer.md': '',
            **put('odd.json', survey='odd', version='x', zotero_collection='Not an object', topic=['a', 1, None]),
            at + 'other.json': '{"format": "something else"}', at + 'list.json': '[1, 2]',
            at + 'bad1.json': '{"a": 1,\r\n "b" 2}', at + 'bad2.json': '', at + 'bad3.json': '{"a": "x\ny"}',
            at + 'bad4.json': '[1 2]', at + 'bad5.json': '{"a": "\\q"}', at + 'bad6.json': '{"日本": "x',
            at + 'bad7.json': b'{"a": "\x82\xa0"}', at + 'bad8.json': b'{"a": "\xe3\x81', at + 'bad9.json': '\ufeff{}',
            at + 'bad10.json': '{} x', at + 'bad11.json': '{"a": 01}', at + 'bad12.json': '{1: 2}',
            at + 'bad13.json': '"\\u12"', at + 'bad14.json': '{"a": tru}', at + 'folder.json/x': '',
            at + '20261028_mw.cards.json': json.dumps({**cards, 'papers': [
                {'key': 'neumark2007', 'label': '調査'}, *cards['papers'], 'x', {'label': 'no key'}]}),
            at + 'z.cards.json': json.dumps({'format': 'priorwork-cards', 'papers': [{'key': 'card1994'}]}),
        }

    def test_list_cards_and_resolve(self):
        config = 'zotero_collection = "Main"\nzotero_linked = ["linked", "Other"]\n'
        for lang in ('en', 'ja'):
            self.play([
                ['priorwork'], ['priorwork', 'list', '--json'], ['priorwork', '--json', '-c', 'octavo.toml', 'list'],
                self.step('priorwork', '--json', ZOTERO_API_KEY='k'), ['priorwork', 'cards'],
                ['priorwork', 'resolve', '--dry-run'], ['priorwork', 'resolve', '--dry-run', '--json'],
                ['priorwork', 'resolve'], ['priorwork', 'resolve', '--json'], ['priorwork', 'resolve'],
                ['priorwork', '--config=.'], ['priorwork', 'list', '--json'],
                ['checkbib'], ['checkbib', '--list', '--unused'], ['check', 'cites', '-c', '.'],
            ], lang, config=config, files=self.inbox())
            self.assertIn('調査', self.said('priorwork')[1] if lang == 'ja' else self.last[0][0][2])
            code, out, _ = self.said('priorwork', 'list', '--json')
            rows = {r['survey']: r for r in json.loads(out)['surveys'] if 'survey' in r}
            self.assertEqual((rows['20261028_mw']['edited'], rows['調査']['edited']), (False, True))
            self.assertEqual((rows['調査']['collection_in'], rows['b']['collection_in']), ('main', 'linked'))
            text = self.last[2]['project/docs/paper/paper.md'][1].decode('utf-8')
            self.assertIn('[@neumark2007; @PRIORWORK:roe1999]', text)

    def test_nothing_there(self):
        for lang in ('en', 'ja'):
            self.play([['priorwork'], ['priorwork', '--json'], ['priorwork', 'cards'], ['priorwork', 'resolve'],
                       ['priorwork', 'link'], ['priorwork', 'link', '--json'], ['priorwork', 'link', 'nosuch'],
                       ['checkbib'], ['checkbib', '--unused']], lang)

    def test_accepted_findings(self):
        bib_ = ('@article{roe2000,\n author = {Roe, A.},\n title = {A}\n}\n\n@book{doe2001,\n author = {Doe, B.},\n title = {B}\n}\n')
        paper = {'docs/paper/paper.md': '---\ntitle: P\n---\n\n# A\n\n[@roe2000; @doe2001]\n', 'literature/literature.bib': bib_}
        for lang in ('en', 'ja'):
            for line in ('roe2000 = "known"', 'roe2000 = { "no journal title" = "known", "ページも DOI もない" = "none" }',
                         'roe2000 = { "no such finding" = "x" }\ndoe2001 = ""', ''):
                self.play([['checkbib'], ['checkbib', '--json'], ['check', '--json']], lang, files=paper,
                          config='[bib_accepted]\n' + line + '\n')
                rows = json.loads(self.last[0][1][2])['accepted']
                self.assertEqual({r['reason'] for r in rows if r['key'] == 'roe2000'},
                                 {'known', ''} if 'DOI' in line else {'known'} if 'known' in line else set())

    def test_link(self):
        """The line in octavo.toml: written new, rewritten with its comment kept, added where there is no
        table, refused when it goes on over the next lines."""
        steps = [['priorwork', 'link', '--dry-run'], ['priorwork', 'link', '--dry-run', '--json'],
                 ['priorwork', 'link', 'nosuch'], ['priorwork', 'link', '調査'], ['priorwork', 'link', 'newer', '--json'],
                 ['priorwork', 'link'], ['priorwork', 'link'], ['priorwork', 'link', '--json'], ['priorwork'], ['checkbib']]
        files = self.inbox()
        for config in ('bib_accepted = { "roe2000" = "known" }\n', 'zotero_linked = "A # b"   # the surveys\n', 'zotero_linked = ["A", " "]\n\n# docs\n',
                       '"zotero_linked" = []\r\n', 'zotero_collection = "Main"\n# a note\n'):
            self.play(steps, config=config, files=files)
            self.assertIn('調査', self.last[2]['project/octavo.toml'][1].decode('utf-8'))
        toml = 'bib_file = "literature/literature.bib"\ndocuments = { docs = { src = "docs/*/" } }\n\n\n'
        self.play(steps, 'ja', files={**files, 'octavo.toml': toml})
        self.play([['priorwork', 'link']], config='zotero_linked = [\n  "A",\n]\n', files=files)
        self.assertEqual(self.last[0][0][1], 1)

    def test_requests(self):
        def answer(root: Path):
            folder = root / 'pw' / '.priorwork' / 'requests'
            for i, p in enumerate(sorted(folder.glob('*.json'))):
                m = json.loads(p.read_text(encoding='utf-8'))
                m.update([{'status': 'done', 'survey': 'mw'}, {'status': 'declined', 'note': '範囲の外'},
                          {'status': 'half'}, {'status': None}][i % 4])
                p.write_text(json.dumps(m), encoding='utf-8')
            (folder / 'x.json').write_text(json.dumps({**json.loads((ROOT / 'tests' / 'request.json').read_text(
                encoding='utf-8')), 'project': '/elsewhere'}), encoding='utf-8')
            (folder / 'y.json').write_text('{', encoding='utf-8')
        ask = lambda *a, **k: self.step('priorwork', 'ask', '--workspace', './pw/', *a, **k)
        fresh = lambda root: time.sleep(1.05 - time.time() % 1)              # a request's name is its second

        def taken(root: Path):
            for i in range(20):
                name = time.strftime('%Y%m%dT%H%M%S', time.localtime(time.time() + i))
                (root / 'pw' / '.priorwork' / 'requests' / f'{name}-project.json').write_text('{', encoding='utf-8')
        for lang in ('en', 'ja'):
            self.play([
                ['priorwork', 'ask', '--text', 'x'], ['priorwork', 'requests', '--json'],
                ['priorwork', 'requests', '--workspace', 'docs'],
                ask('--text', '  Read "it" — 読んで\n', '--kind', 'start', '--manuscript', 'docs/../docs/paper/paper.md'),
                fresh, ask('--json', stdin='From stdin\r\nline 2 \n'), fresh, ask('--text=-x', '--kind=use-surveys'),
                fresh, ask('--text', '- a list'), ask(stdin=' \n'), ask('--text', ''),
                ['priorwork', 'requests', '--workspace=pw'], answer,
                self.step('priorwork', 'requests', OCTAVO_PRIORWORK_WORKSPACE='pw'),
                self.step('priorwork', 'requests', '--json', OCTAVO_PRIORWORK_WORKSPACE='pw'),
                taken, ask('--json', '--text', 'again'),
            ], lang, files={'pw/.priorwork/x': ''})
            got = json.loads(self.last[0][-2][2])['requests']
            self.assertEqual(len(got), 4)
            self.assertEqual(self.said('priorwork', 'requests', '--workspace', 'docs')[0], 1)
            made = next(v[1] for k, v in self.last[2].items() if 'requests/<time>-project-2' in k)
            self.assertEqual(set(json.loads(made)), set(json.loads(
                (ROOT / 'tests' / 'request.json').read_text(encoding='utf-8'))))


class MockZotero:
    """Zotero's local API and Better BibTeX below /local, the web API below /web, on 127.0.0.1. Every
    request is written down; what is written changes what is read after it, as in Zotero."""

    KEY = 'secret-key-never-shown'

    def __init__(self, cols=(), items=(), bbt=False, here=False):
        self.cols, self.items = json.loads(json.dumps([cols, items]))      # copies: PATCH changes them
        self.bbt, self.here = bbt, here          # Better BibTeX there; a Zotero running here
        self.deleted, self.log = [], []
        self.faults = []                          # [part of the address, status, headers, times, body]
        self.made = 0
        self.lone_entries = False                 # a local API that does not send the entries along

    def start(self) -> str:
        import http.server
        import threading
        mock = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def answer(self):
                n = int(self.headers.get('Content-Length') or 0)
                body = self.rfile.read(n).decode('utf-8')
                headers = {k.lower(): v for k, v in self.headers.items() if k.lower() != 'host'}
                if 'zotero-api-key' in headers:
                    headers['zotero-api-key'] = headers['zotero-api-key'] == mock.KEY
                mock.log.append((self.command, self.path, headers, body))
                code, more, text = mock.reply(self.command, self.path, body, headers)
                raw = text.encode('utf-8')
                self.send_response(code)
                for k, v in {'Content-Length': str(len(raw)), **more}.items():
                    self.send_header(k, v)
                self.end_headers()
                self.wfile.write(raw)
            do_GET = do_POST = do_PATCH = do_DELETE = answer

            def log_message(self, *a):
                pass
        self.http = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=self.http.serve_forever, daemon=True).start()
        return f'http://127.0.0.1:{self.http.server_address[1]}'

    def stop(self) -> None:
        self.http.shutdown()
        self.http.server_close()

    def reply(self, method, path, body, headers) -> tuple:
        import urllib.parse
        for f in self.faults:
            if f[0] in f'{method} {path}' and f[3] > 0:
                f[3] -= 1
                return f[1], f[2], f[4] if len(f) > 4 else 'busy'
        where, _, query = path.partition('?')
        q = dict(urllib.parse.parse_qsl(query))
        missing = (404, {}, 'nothing here')
        if where.startswith('/local/'):
            if not self.here:
                return missing
            if where == '/local/connector/ping':
                return 200, {}, 'ok'
            if where.startswith('/local/better-bibtex/'):
                if not self.bbt:
                    return missing
                if where.endswith('/cayw'):
                    return 200, {}, 'ready'
                name, fmt = urllib.parse.unquote(query).split('/', 2)[2].rsplit('.', 1)
                keys = [c['key'] for c in self.cols if c['key'] == name or self.path_of(c) == name]
                if name != 'library' and not keys or '?/0/' in path:
                    return missing
                got = [i for i in self.items if name == 'library' or keys[0] in i['data']['collections']]
                return 200, {}, '\n\n'.join(i[fmt] for i in got if fmt in i)
            rest = where[len('/local/api/users/0'):]
        else:
            rest = where[len('/web/users/42'):]
            if not headers.get('zotero-api-key') or not where.startswith('/web/users/42/'):
                return 403, {}, 'Forbidden'
        if method != 'GET':
            return self.write(method, rest, body, headers)
        if rest == '/deleted':
            return 200, {}, json.dumps({'items': self.deleted, 'collections': []})
        if rest == '/collections':
            got = self.cols
        else:
            got = [i for i in self.items if int(q.get('since') or 0) < i['version']]
            if rest.startswith('/collections/'):
                got = [i for i in got if rest.split('/')[2] in i['data'].get('collections', [])]
            if 'itemKey' in q:
                got = [i for i in got if i['key'] in q['itemKey'].split(',')]
        start, limit = int(q.get('start') or 0), int(q.get('limit') or 100)
        page, total = got[start:start + limit], {'Total-Results': str(len(got))}
        if q.get('format') in ('biblatex', 'bibtex'):
            return 200, total, '\n'.join(i.get(q['format'], '') for i in page) + '\n'
        if self.lone_entries:
            page = [{k: v for k, v in i.items() if k not in ('biblatex', 'bibtex')} for i in page]
        return 200, total, json.dumps(page, ensure_ascii=len(self.log) % 2 == 0)

    def path_of(self, c) -> str:
        up = next((x for x in self.cols if x['key'] == c['data'].get('parentCollection')), None)
        return (self.path_of(up) + '/' if up else '') + c['data']['name']

    def write(self, method, rest, body, headers) -> tuple:
        data = json.loads(body) if body else None
        if method == 'POST':
            self.made += 1
            key = f'N{self.made}'
            self.cols.append({'key': key, 'version': 50, 'data': data[0]})
            if self.made % 2:                     # both forms Zotero has answered with
                return 200, {}, json.dumps({'successful': {'0': {'key': key}}, 'success': {}, 'failed': {}})
            return 200, {}, json.dumps({'successful': {}, 'success': {'0': key}, 'failed': {}})
        _, kind, key = rest.split('/')
        rows = self.items if kind == 'items' else self.cols
        row = next((r for r in rows if r['key'] == key), None)
        if row is None:
            return 404, {}, 'not found'
        if str(row.get('version', 0)) != headers.get('if-unmodified-since-version'):
            return 412, {}, 'changed'
        if method == 'DELETE':
            rows.remove(row)
        else:
            row['data'].update(data)
            row['version'] = max(i['version'] for i in self.items) + 1
        return 204, {}, ''


class RustBibCommand(RustZoteroPlay):
    """`octavo bib` in all its forms, answered by the Rust octavo itself: the same words, files, copy of the
    library and requests to Zotero as Python's."""

    COLS = [{'key': 'M', 'version': 5, 'data': {'name': 'Paper', 'parentCollection': False}, 'meta': {'numItems': 3}},
            {'key': 'MT', 'data': {'name': 'theory / 理論', 'parentCollection': 'M', 'version': 6}},
            {'key': 'MA', 'version': 6, 'data': {'name': 'Appendix', 'parentCollection': 'M'}},
            {'key': 'S', 'version': 7, 'data': {'name': 'Survey', 'parentCollection': False}},
            {'key': 'E', 'version': 7, 'data': {'name': 'Empty', 'parentCollection': False}},
            {'key': 'S2', 'version': 7, 'data': {'name': 'Appendix', 'parentCollection': 'S'}},
            {'key': 'X', 'version': 7, 'data': {'name': 'Old', 'parentCollection': 'S', 'deleted': True}},
            {'key': 'X2', 'version': 7, 'data': {'name': 'Older', 'parentCollection': 'X'}}]
    maxDiff = None
    LOGIN = dict(ZOTERO_API_KEY=MockZotero.KEY, ZOTERO_USER_ID='42')
    FILES = {'docs/paper/paper.md':
                 '---\ntitle: Paper\noutputs: [pdf]\n---\n\nBefore [@first].\n\n# Intro {#sec-i}\n\nAs @kept, '
                 '@wanted, [-@nowhere], @loose2 and @ghost say; @hofstede1990, @PRIORWORK:10.1/doi too.\n\n'
                 '```\n# Not a heading @code\n```\n\n::: {.slides-only}\n# Slides\n\n@onslides\n:::\n\n'
                 '# 方法  と *data* #\n\n@kept again.\n\n# Empty\n\nNothing.\n',
             'literature/literature.bib': '@article{old,\r\n title={O}\r\n}\r\n'}

    @staticmethod
    def item(key, cite, cols, pinned=True, version=7, **data):
        d = {'key': key, 'version': version, 'collections': cols, 'title': f'Title of {cite} — 題', **data}
        if pinned == 'extra':
            d['extra'] = f'note\nCitation Key: {cite}\nDOI: 10.5/EXTRA'
        elif pinned:
            d['citationKey'] = cite
        entry = f'@article{{zot_{cite},\n title = {{T, @not{{an entry}}}},\n author = {{A, B}},\n year = {{2020}}\n}}'
        return {'key': key, 'version': version, 'data': d, 'biblatex': entry, 'bibtex': entry.replace('@article', '@book')}

    def items(self) -> list:
        i = self.item
        return [i('A', 'kept', ['M']), i('B', 'stale', ['M', 'S']), i('C', 'loose', ['M'], pinned=False),
                i('D', 'inTheory', ['MT'], pinned='extra'), i('E1', 'wanted', ['S', 'S2']),
                i('F', 'nowhere', []), i('G', 'loose2', ['S'], pinned=False),
                i('H', 'bydoi', ['S2'], DOI='https://doi.org/10.1/DOI'), i('I', 'hofstede1990a', ['S']),
                i('J', 'first', ['MA', 'M']),
                {'key': 'N', 'version': 7, 'data': {'itemType': 'note', 'collections': ['M']}},
                {'key': 'T', 'version': 7, 'data': {'title': 'x', 'deleted': 1, 'collections': ['M']}}]

    def mock(self, **kw):
        return lambda: MockZotero(**{'cols': self.COLS, 'items': self.items(), **kw})

    @staticmethod
    def change(fn):
        """A step that changes the mock server."""
        def step(server):
            fn(server)
        step.server = True
        return step

    @classmethod
    def fault(cls, part, code, times=1, body='busy', **headers):
        headers = {k.replace('_', '-'): v for k, v in (headers or {'Retry_After': '0'}).items()}
        return cls.change(lambda s: s.faults.append([part, code, headers, times, body]))

    def test_the_addresses_can_only_be_replaced_by_this_machine(self):
        from octavo import zotero
        for bad in ('http://127.0.0.1:80@evil.example', 'http://evil.example', 'https://127.0.0.1:1',
                    'http://127.0.0.1:1/x?y', 'http://127.0.0.1:1\n', 'http://127.0.0.10:1', ''):
            with unittest.mock.patch.dict(os.environ, {'OCTAVO_TEST_ZOTERO_WEB': bad, 'OCTAVO_TEST_ZOTERO_LOCAL': bad}):
                self.assertEqual((zotero._web(), zotero._local('127.0.0.1')),
                                 ('https://api.zotero.org', 'http://127.0.0.1:23119'))

    def test_login(self):
        old = '\ufeff# mine\nAI_URL=http://x\r\nZOTERO_API_KEY = "older"\nZOTERO_API_KEY=oldest\n#ZOTERO_USER_ID=1\nlast=1'

        def put(mode):
            def step(root: Path):
                p = root.parent / 'home' / 'env'
                p.write_bytes(old.encode('utf-8'))
                p.chmod(mode)
            return step
        key = MockZotero.KEY
        for lang in ('en', 'ja'):
            self.play([
                ['bib', 'login'], ['bib', 'login', '--user-id', '42'], self.step('bib', 'login', stdin=f'{key}\n'),
                self.step('bib', 'login', '--user-id', ' 42 ', stdin=f' {key} \r\nmore\n'),
                ['bib', 'collections', '--source', 'web'], ['bib', 'login', '--user-id', '43', '--api-key', key],
                put(0o600), self.step('bib', 'login', '--user-id=42', stdin=key),
                put(0o644), self.step('bib', 'login', '--user-id=42', stdin=key), ['bib', 'collections', '--source=web'],
                self.fault('/collections', 500, 9), self.step('bib', 'login', '--user-id=42', stdin=key),
                self.step('bib', 'login', '--user-id', '7', stdin='wrong'), ['priorwork', '--json'],
            ], lang, zotero=self.mock())
            for args, code, out, err in self.last[0]:
                self.assertNotIn(key, out + err)
            self.assertEqual([x[1] for x in self.last[0]], [2, 2, 2, 0, 0, 1, 0, 0, 0, 1, 1, 0])
            mode, text = self.last[2]['home/env']
            self.assertEqual(mode, '0o644')
            self.assertEqual(text.decode('utf-8'), '# mine\nAI_URL=http://x\nZOTERO_API_KEY=wrong\n'
                             '#ZOTERO_USER_ID=1\nlast=1\nZOTERO_USER_ID=7\n')

        def older(root: Path):
            p = root.parent / 'home' / '.config' / 'octavo' / 'zotero.env'
            p.parent.mkdir(parents=True)
            p.write_text(f"ZOTERO_API_KEY='{key}'\nZOTERO_USER_ID=42\n", encoding='utf-8')
        self.play([older, ['bib', 'collections'], self.step('bib', 'collections', REFOLIO_CONFIG='')], zotero=self.mock())
        self.play([self.step('bib', 'login', '--user-id=42', stdin=key)], zotero=self.mock())
        self.assertEqual(self.last[2]['home/env'][0], '0o600')

    def test_collections(self):
        c = [['bib', 'collections'], ['bib', 'collections', '--json'], ['bib', 'collections', '--source', 'web'],
             ['bib', '--json', 'collections', '--source=local'], ['bib', 'collections', '--source', 'local']]
        many = [{'key': f'K{i:03}', 'data': {'name': f'Name {i % 7} {i}', 'parentCollection': f'K{i // 3:03}' if i else False}}
                for i in range(230)]
        for lang in ('en', 'ja'):
            self.play(c, lang, zotero=self.mock(here=True))
            self.play(c, lang, zotero=self.mock())
            self.play(c, lang, env=self.LOGIN, zotero=self.mock(cols=many))
            self.play(c, lang, env=self.LOGIN, zotero=self.mock(cols=many, here=True))
            self.play([self.fault('/api/users/0/collections', 404), *c[:1], self.fault('/api/users/0/coll', 403, 9), *c[:2]],
                      lang, zotero=self.mock(here=True))
        # nothing listens at all: the local one is not asked twice, the web one is
        self.play([['bib', 'collections'], ['bib', 'pull']])
        self.play([['bib', 'collections', '--source=web']], env=self.LOGIN)
        self.assertIn('Connection refused', self.last[0][0][3])

    PULLS = [['bib', 'pull'], ['bib', 'pull', '--collection', 'Paper / theory / 理論'], ['bib', 'pull', '--collection=E'],
             ['bib', 'pull', '--collection', 'appendix'], ['bib', 'pull', '--collection', "No 'such'"],
             ['bib', 'pull', '--collection', 'survey/appendix', '--format', 'bibtex', '--out', './new/dir/x.bib'],
             ['bib', 'pull', '--collection', 'Survey', '--out', 'other.bib'], ['bib', 'pull', '--collection', 'S']]

    def test_pull(self):
        dup = [*self.items(), self.item('K', 'kept', ['S']), self.item('L', 'comma', ['S'], extra='x')]
        dup += [self.item(f'Q{i}', f'many{i}', [], pinned=i % 2 == 0) for i in range(150)]
        for lang in ('en', 'ja'):
            for kw in (dict(here=True, bbt=True), dict(here=True), dict()):
                for config in ('', 'zotero_collection = "Paper"\n',
                               'zotero_collection = ["MA", "Survey", " "]\n')[:3 if lang == 'en' else 1]:
                    self.play(self.PULLS, lang, env=self.LOGIN, config=config, files=self.FILES,
                              zotero=self.mock(items=dup, **kw))
                    self.assertEqual(self.said('bib', 'pull', '--collection', "No 'such'")[0], 1)
                    self.assertIn('@article{', self.last[2]['project/other.bib'][1].decode('utf-8'))
        old = {k: v for k, v in self.FILES.items() if not k.endswith('.bib')}
        self.play([['bib', 'pull', '--source', 'local'], ['bib', 'pull', '--source', 'web'], ['priorwork', 'resolve'],
                   ['bib', 'pull', '-c', 'nosuch/../']], env=self.LOGIN, files=old, zotero=self.mock(here=True, bbt=True))

    def test_pull_when_something_is_wrong(self):
        one = ['bib', 'pull']
        named = ['bib', 'pull', '--collection', 'Paper']
        for lang in ('en', 'ja'):
            # Better BibTeX there but failing: stops, nothing is written, no other way is tried
            self.play([self.fault('better-bibtex/export', 500, 2), one, self.fault('better-bibtex', 404, 9), one, named,
                       ], lang, files=self.FILES, zotero=self.mock(here=True, bbt=True))
            bbt = lambda *f: self.play([*f, named, one], lang, files=self.FILES, zotero=self.mock(here=True, bbt=True))
            bbt(*(self.fault(f'better-bibtex/{x}', 503, 99) for x in ('export', 'collection', 'library')))
            self.assertEqual([x[1] for x in self.last[0]], [1, 1])
            self.assertEqual(self.last[2]['project/literature/literature.bib'][1], b'@article{old,\r\n title={O}\r\n}\r\n')
            self.assertFalse(any('/items/top' in x[1] for x in self.last[1]))
            bbt(self.fault('better-bibtex/export', 404, 1))
            bbt(self.fault('better-bibtex/export', 200, 1, body='<html>' + 'あ' * 200))
            bbt(self.fault('/api/users/0/collections', 200, 1, body='not json'))
            bbt(self.fault('/api/users/0/collections', 404, 9))
            # the local API
            here = lambda *f: self.play([*f, named, one], lang, files=self.FILES, zotero=self.mock(here=True))
            here(self.fault('/items/top', 500, 9))
            here(self.fault('/items/top', 404, 9))
            here(self.fault('/api/users/0/collections', 403, 9))
            here(self.change(lambda s: setattr(s, 'lone_entries', True)))
            # an empty answer does not empty the .bib that is there
            here(self.change(lambda s: s.items.clear()))
            self.assertIn(b'@article{old', self.last[2]['project/literature/literature.bib'][1])
            # the web API
            web = lambda *f: self.play([*f, named, one], lang, env=self.LOGIN, files=self.FILES, zotero=self.mock())
            web(self.fault('/web/', 429, 2, Backoff='0'))
            web(self.fault('/web/', 503, 4))
            web(self.fault('/items/top', 403, 9))
            web(self.fault('/items/top', 404, 1), self.fault('/items/top', 400, 1))
            web(self.fault('/web/', 302, 1, Location='/web/users/42/collections?format=json'))
            web(self.fault('/web/', 302, 9, Location='/local/connector/ping'))

    def test_the_key_goes_to_no_other_server(self):
        """A redirect to another server is not followed with the key (urllib would)."""
        other = MockZotero()
        address = other.start()
        self.addCleanup(other.stop)
        mock = MockZotero(self.COLS)
        web = mock.start()
        self.addCleanup(mock.stop)
        mock.faults.append(['/web/', 302, {'Location': f'{address}/web/users/42/collections'}, 9])
        with tempfile.TemporaryDirectory() as d:
            env = {**os.environ, **self.LOGIN, 'HOME': d, 'REFOLIO_CONFIG': f'{d}/env', 'OCTAVO_LANG': 'en',
                   'OCTAVO_TEST_ZOTERO_WEB': f'{web}/web', 'OCTAVO_TEST_ZOTERO_LOCAL': f'{web}/local',
                   'OCTAVO_PYTHON_CLI': str(Path(d) / 'none')}
            r = subprocess.run([str(self.exe), 'bib', 'collections', '--source', 'web'], capture_output=True,
                               text=True, encoding='utf-8', env=env, cwd=d)
        self.assertIn('302', r.stderr)
        self.assertEqual((len(mock.log), other.log), (1, []))

    @newer_argparse
    def test_clean_and_rekey(self):
        bib = ('@article{smith2009a,\n  title = {A},\n  file = {a {nested} b},\n\n  Abstract={x\n y},  keywords = {k},\n'
               '  shorttitle\n = {s}, copyright = {c}\n}\n\n @book{ lee2010b ,\n  title={B}, annotation = {open\n')
        text = ('As @smith2009a shows [-@smith2009a, p. 3; @other2001;-@lee2010b]. End @smith2009a.\r\n'
                'Braced @{smith2009a}, \\poscite{smith2009a}, \\poscite{no}, @{smith2009ab}, not @smith2009ab nor '
                '@smith2009a.b nor mail@smith2009a nor x-@smith2009a nor `@smith2009a` @@smith2009a 日@smith2009a '
                '@smith2009a日 @smith2009a/ @鈴木2001 @x @y @k:1/a.\n\n```\n@smith2009a\n```\n')
        rec = lambda *pairs, **more: json.dumps({'renamed': [
            {'key': 'K', 'old': a, 'new': b, **more} for a, b in pairs] + ['odd', {'old': 1}]}, ensure_ascii=False)
        files = {
            'literature/literature.bib': bib + '}\n}\n@book{lee2010,\n title={C}}\n',
            'docs/paper/paper.md': '---\ntitle: P\noutputs: [pdf]\n---\n\n' + text, 'docs/paper/appendix.md': text,
            'docs/paper/paper.ja.md': '---\nlang: ja\n---\n\n# 節\n\n[@smith2009a]\n',
            'notes/n.md': text, 'notes/a-b/x.md': '@smith2009a', 'notes/a/日本.md': '@lee2010b\n', 'notes/a/x.txt': '@smith2009a',
            'r.json': rec(('smith2009a', 'smith2009'), ('lee2010b', 'lee2010'), ('鈴木2001', '鈴木2002'), ('x', 'y'), ('y', 'x'),
                          ('k', 'z'), ('k:1/a', 'k:1/b')),
            'chain.json': rec(('smith2009', 's1'), ('s1', 's2'), ('', 'q'), ('same', 'same')),
            'plain.json': '{"lee2010": "lee2011"}', 'empty.json': '{}', 'list.json': '[1]', 'number.json': '{"a": 1}',
            'bad.json': '{"renamed": [', 'half.json': b'{"\xe3\x81'}
        for lang in ('en', 'ja'):
            self.play([
                ['bib', 'clean'], ['bib', 'clean', '--out', 'x/../slim.bib'], ['bib', 'rekey'],
                *(['bib', 'rekey', f'{n}.json'] for n in ('nosuch', 'list', 'number', 'bad', 'half', 'empty')),
                ['bib', 'rekey', 'r.json', '--dry-run', '--bib'], ['bib', 'rekey', '--dry-run', './r.json'],
                ['bib', 'rekey', 'r.json'], ['bib', 'rekey', 'r.json', '--bib'], ['bib', 'rekey', '--bib', 'chain.json'],
                ['bib', 'rekey', 'plain.json', '--bib'], ['bib', 'rekey', 'plain.json'],
            ], lang, files={**files, 'x/y': ''})
            got = self.last[2]
            self.assertIn('@smith2009a日', got['project/docs/paper/paper.md'][1].decode('utf-8'))
            self.assertIn(b'[@s2]', got['project/docs/paper/paper.ja.md'][1])
            self.assertNotIn(b'nested', got['project/slim.bib'][1])

    CONFIG = 'zotero_collection = "Paper"\nzotero_linked = "Survey"\n'
    TIDY = [['bib', 'tidy'], ['bib', 'tidy', '--json'], ['bib', 'tidy', '--library'], ['bib', 'tidy', '--json', '--library']]

    def tidy(self, steps, lang='en', config=CONFIG, files=None, **kw):
        self.play(steps, lang, env=self.LOGIN, config=config, files={**self.FILES, **(files or {})}, zotero=self.mock(**kw))

    def writes(self) -> list:
        return [x for x in self.last[1] if x[0] != 'GET']

    def test_tidy_plan(self):
        for lang in ('en', 'ja'):
            self.tidy(self.TIDY, lang)
            self.assertEqual(self.writes(), [])
            got = json.loads(self.said('bib', 'tidy', '--json')[1])
            self.assertEqual({x['key']: x.get('mark') for x in got['add']}, {
                'wanted': None, 'bydoi': 'PRIORWORK:10.1/doi'})
            self.assertEqual(got['near']['hofstede1990'], 'hofstede1990a')
            # what stops it
            self.tidy([['bib', 'tidy'], ['bib', 'tidy', '--json']], lang, config='')
            self.tidy([['bib', 'tidy'], ['bib', 'tidy', '--json']], lang, config='zotero_collection = "appendix"\n')
            self.tidy([self.step('bib', 'tidy', ZOTERO_API_KEY=''), self.fault('/items/top', 500, 4), ['bib', 'tidy'],
                       self.fault('/collections', 403), ['bib', 'tidy', '--json']], lang)
            # refused without zotero_write
            self.tidy([['bib', 'tidy', '--apply'], ['bib', 'tidy', '--apply', '--json']], lang)
            self.assertEqual((self.writes(), [x[1] for x in self.last[0]]), ([], [1, 1]))

    def test_tidy_with_several_documents_and_languages(self):
        files = {'docs/paper/appendix.md': '# Extra\n\n@kept\n\n# More\n\n@stale\n',
                 'docs/lec/lec.md': '---\ntitle: L\nlang: ja\noutputs: [pdf, slides]\nfirst_section: 0\n---\n\n@first\n\n'
                                    '## 案内\n\n@kept\n\n## 二 {.unnumbered}\n\n@stale\n\n## Notes {.appendix}\n\n@wanted\n',
                 'docs/lec/lec.en.md': '---\nlang: en\n---\n\n## Guide\n\n@kept @ghost2\n'}
        self.tidy(self.TIDY, files=files)
        got = json.loads(self.said('bib', 'tidy', '--json')[1])
        self.assertIn('Paper / lec / A1 Notes', got['create'])
        self.tidy(self.TIDY, 'ja', files={'docs/paper/paper.md': '---\nlang: ja\noutputs: [pdf]\n---\n\n@first\n'})
        self.assertIn('Paper / 非引用文献', json.loads(self.said('bib', 'tidy', '--json')[1])['create'])

    def test_tidy_apply(self):
        """Applied, planned again, the manuscript changed, applied again: the requests that write are only of
        the kinds allowed, and the record and the copy of the library stay the same as Python's."""
        config = self.CONFIG + 'zotero_write = true\n'
        renumber = self.edit('docs/paper/paper.md', '\n# Last\n\n@inTheory\n', 0)

        def before(root: Path):
            p = root / 'docs/paper/paper.md'
            p.write_text(p.read_text(encoding='utf-8').replace('# Intro', '# New\n\n@nowhere\n\n# Intro')
                         .replace('# 方法  と *data* #\n\n@kept', '# Other\n\n@kept'), encoding='utf-8')

        def in_zotero(s):
            s.items = [i for i in s.items if i['key'] != 'E1']
            s.deleted.append('E1')
            s.items.append(self.item('Z', 'ghost', ['S'], version=90))
            s.items.append(self.item('Y', 'x', ['S'], pinned=False, version=91))
        for lang in ('en', 'ja'):
            self.tidy([
                ['bib', 'tidy', '--apply', '--keys', 'wanted, PRIORWORK:10.1/doi,', '--json'], ['bib', 'tidy', '--keys=kept'],
                ['bib', 'tidy', '--apply', '--json'], ['bib', 'tidy'], ['bib', 'tidy', '--json'], ['bib', 'tidy', '--apply'],
                before, renumber, self.change(in_zotero), ['bib', 'tidy', '--json'], ['bib', 'tidy', '--library', '--apply'],
                ['bib', 'tidy', '--json'], ['bib', 'tidy', '--apply', '--json'], ['bib', 'tidy'], ['bib', 'pull'],
            ], lang, config=config)
            self.assertEqual({x[1] for x in self.last[0][:-1]}, {0})
            kinds = {(m, '/'.join(p.split('/')[4:5]), tuple(sorted(json.loads(b)[0] if m == 'POST' else json.loads(b) if b else [])))
                     for m, p, _, b in self.writes()}
            self.assertEqual(kinds, {
                ('POST', 'collections', ('name', 'parentCollection')), ('PATCH', 'collections', ('name',)),
                ('DELETE', 'collections', ()), ('PATCH', 'items', ('collections',))})
            self.assertTrue(json.loads(self.last[2]['project/literature/zotero-collections.json'][1])['made'])
            self.assertEqual(json.loads(self.last[2]['cache/octavo/zotero-42.json'][1])['format'], 2)

    def test_tidy_apply_when_something_is_wrong(self):
        config = self.CONFIG + 'zotero_write = true\n'
        both = [['bib', 'tidy', '--apply'], ['bib', 'tidy', '--apply', '--json']]
        made = {'literature/zotero-collections.json': json.dumps({'made': {'MT': 'x', 'GONE': 'y', 'OLD': 'Paper / 09 Intro'},
                                                                  'note': {'b': 1, 'a': [1.5, None, True]}})}
        cols = [*self.COLS, {'key': 'OLD', 'version': 3, 'data': {'name': '09 Intro', 'parentCollection': 'M'}}]
        for lang in ('en', 'ja'):
            for f in ([self.fault('POST', 403)], [self.fault('POST', 503, 2), self.fault('PATCH', 429, 1)],
                      [self.fault('POST', 200, body='{"successful": {}, "failed": {"0": {"message": "名前が長い"}}}')],
                      [self.fault('POST', 200, body='{"failed": {}}')], [self.fault('PATCH', 412)], [self.fault('PATCH', 403)],
                      [self.fault('PATCH /web/users/42/items', 403)], [self.fault('PATCH /web/users/42/items', 500, 4)],
                      [self.fault('DELETE', 412)], [self.fault('PATCH /web/users/42/items', 400, 9)]):
                self.tidy([*f, *both], lang, config=config, files=made, cols=cols)
        for record in ('[]', '{"made": []}', 'not json', ''):
            self.tidy(both, config=config, files={'literature/zotero-collections.json': record})

    def test_a_copy_of_the_library_from_either(self):
        """The copy (~/.cache/octavo) one CLI writes is read by the other: nothing is read whole again."""
        copies = []
        self.tidy([['bib', 'tidy', '--json']])
        copies.append(self.last[2]['cache/octavo/zotero-42.json'][1])

        def put(text):
            def step(root: Path):
                p = root.parent / 'cache' / 'octavo' / 'zotero-42.json'
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(text)
            return step
        self.tidy([put(copies[0]), ['bib', 'tidy', '--json']])
        self.assertFalse(any('/collections/' in x[1] for x in self.last[1]))
        for odd in (b'{', b'[]', copies[0].replace(b'"format": 2', b'"format": 1'), b'{"format": 2, "version": 3}'):
            self.tidy([put(odd), ['bib', 'tidy', '--json']])
            self.assertTrue(any('/collections/' in x[1] for x in self.last[1]))


class RustFiguresAndTables(RustPlay):
    """figures/*.typ and tables/*.csv made again by the Rust octavo itself, in a build and in the preview:
    the same files and words as Python's."""

    BUILD = ['build', '--json', '--offline', '--no-analysis']
    PAPER = """---
title: Paper
outputs: [pdf]
---

# Intro

![A figure](../../assets/figures/dag.png){#fig-dag}

See @fig-dag and @tbl-one.

: A table {#tbl-one}
"""
    DAG = '#import "/figures/_parts.typ": node\n#set page(width: auto, height: auto, margin: 5pt)\n#node[X] 因果\n'
    PARTS = '#let node(x) = box(stroke: 1pt, inset: 4pt, x)\n'
    ONE = 'name,n\nalpha,1\nbeta,"2,000"\n'

    def setUp(self):
        super().setUp()
        if not shutil.which('pdftotext'):
            self.skipTest('pdftotext が要る')

    def files(self, **more) -> dict:
        return {'docs/paper/paper.md': self.PAPER, 'figures/dag.typ': self.DAG, 'figures/_parts.typ': self.PARTS,
                'tables/one.csv': self.ONE, **more}

    def test_made_when_missing_or_old(self):
        for lang in ('en', 'ja'):
            self.play([self.BUILD, self.BUILD, self.edit('figures/_parts.typ', '#let more = 1\n'), self.BUILD,
                       self.edit('tables/one.csv', 'gamma,3\n', 9), self.BUILD, self.edit('figures/dag.typ', '\nY\n', 12),
                       self.BUILD], lang, qmds={}, files=self.files())
            self.assertEqual([x[1] for x in self.last[0]], [0] * 5)
            self.assertIn('assets/figures/dag.png', self.last[2])
            self.assertIn('gamma', self.last[2]['assets/tables/one.tex'])
            self.assertIn('Y', self.last[2]['assets/figures/dag.pdf'])

    def test_a_figure_that_fails(self):
        for lang in ('en', 'ja'):
            self.play([self.BUILD, self.edit('figures/dag.typ', '\n#nonesuch\n'), self.BUILD], lang, qmds={},
                      files=self.files(**{'figures/a.typ': 'fine\n', 'figures/.hidden.typ': '#no\n'}))
            self.assertEqual([x[1] for x in self.last[0]], [0, 1])

    def test_a_figure_reads_the_values_of_the_analysis(self):
        self.play([['build', '--json', '--offline']], qmds={'a.qmd': 'one'}, files=self.files(
            **{'figures/v.typ': '#json("/assets/values/a.json").a_x\n'}))
        self.assertIn('1.5', self.last[2]['assets/figures/v.pdf'])

    def test_a_table_of_the_analysis_with_the_same_name(self):
        theirs = {'assets/tables/one.typ': '// ov_table\n#table()\n'}
        for lang in ('en', 'ja'):
            self.play([self.BUILD], lang, qmds={}, files=self.files(**theirs))
            self.assertEqual(self.last[0][0][1], 1)
            self.play([self.BUILD], lang, qmds={}, files=self.files(**{'assets/tables/one.typ': '// octavo:placeholder\n'}))
            self.assertEqual(self.last[0][0][1], 0)

    def test_every_kind_of_table(self):
        wide = '長い文章の列は幅を広げて折り返しにする比較表のため'
        tables = {
            'merged': 'Model,OLS,,IV,\nVar,b,se,b,se\nx,1.0,(0.1),2.0**,[0.2]\ny,-3,–,4%,"1,234.5"\n',
            'pulled': 'Name,Group,\n,a,b\nx,1,2\n',
            'two-rows': 'A,B,\n1,2,3\n',
            'long': f'item,text\nx,"{wide}"\ny,"two\nlines, and quotes "" here @cite *bold* #hash"\n',
            'edge30': 'a,b\n' + 'x' * 30 + ',' + 'x' * 31 + '\n' + 'あ' * 15 + ',' + 'あ' * 15 + 'ｱ\n',
            'widths': 'a,b,c,d\n' + ','.join(('α' * 31, '①' * 16, '😀' * 16, 'é' * 16)) + '\n',
            'escapes': 'a\\b,c&d%e$f#g_h{i}j~k^l\n"[x](y)<z>",`c` | d\n',
            'numbers': 'n,m,o,p,q\n1e-5,+2,−3,12abc,5 %\n"(1,000)",.5,–4,1†,\n[0.1]*,0,３,x,.\n',
            'ragged': 'a,b,c,,\n1\n2,3\n\n4,5,6,,\n,,,,\n\n',
            'one-cell': 'only\n', 'spaces': '  a , b \n 1 ,　2　\n',
            'crlf': 'a,b\r\n1,2\r\n', 'quoted': '"a""b","c\r\nd"\n"1"x,2"y"\n',
        }
        files = {f'tables/{k}.csv': v.encode('utf-8') for k, v in tables.items()}
        files['tables/bom.csv'] = '\ufeff名前,数\n甲,1\n'.encode('utf-8')
        files['tables/sjis.csv'] = '名前,数,記号\n表計算ソ,1,①～−∥\n髙﨑,2,纊\n'.encode('cp932', 'replace')
        files['tables/日本語.csv'] = 'a\n1\n'
        files['tables/_skip.csv'] = b'\xff\xfe'
        for lang in ('en', 'ja'):
            self.play([self.BUILD], lang, qmds={}, files=self.files(**files))
            self.assertEqual(self.last[0][0][1], 0, self.last[0])
            self.assertIn('assets/tables/日本語.md', self.last[2])

    def test_a_table_that_cannot_be_read(self):
        for lang in ('en', 'ja'):
            for bad in (b'', b'\n\n , \n', b'a,b\n\x81\x00\xff,\xa0\n', b'a,b\rc,d\r', b'a,"b\n1,2\n'):
                self.play([self.BUILD], lang, qmds={}, files=self.files(**{'tables/bad.csv': bad}))

    def test_the_preview_makes_them_too(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        fake = d / 'python-cli'
        fake.write_text('#!/bin/sh\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)
        got = {}
        for mode in ('python', 'rust'):
            root = d / mode
            self.project(root, {}, files=self.files())
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe))
            if mode == 'python':
                env['OCTAVO_PREVIEW_PYTHON'] = '1'
                argv = [sys.executable, str(ROOT / 'bin' / 'octavo'), 'preview-server']
            else:
                env['OCTAVO_PYTHON_CLI'] = str(fake)
                argv = [str(self.exe), 'preview-server']
            proc = subprocess.Popen(argv, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    stderr=subprocess.DEVNULL, text=True, encoding='utf-8', env=env)
            self.addCleanup(proc.stdout.close)
            self.addCleanup(proc.stdin.close)
            self.addCleanup(proc.kill)

            def ask(i):
                proc.stdin.write(json.dumps({'id': i, 'doc': 'paper', 'to': 'typst'}) + '\n')
                proc.stdin.flush()
                while True:
                    line = proc.stdout.readline()
                    self.assertTrue(line, f'{mode}: the server ended')
                    a = json.loads(line)
                    if a.get('id') == i and a.get('event') is None:
                        return a

            answers = [ask(1)]
            words = pdf_words(Path(answers[0]['results'][0]['compiled']))
            self.edit('tables/one.csv', 'gamma,3\n')(root)
            answers.append(ask(2))
            words2 = pdf_words(Path(answers[1]['results'][0]['compiled']))
            self.edit('figures/dag.typ', '\n#nonesuch\n', 9)(root)
            answers.append(ask(3))
            proc.stdin.write('{"quit": true}\n')
            proc.stdin.flush()
            self.assertEqual(proc.wait(20), 0)
            got[mode] = ([(a.get('ok'), a.get('error', '').replace(str(root), '<root>')) for a in answers], words, words2)
        self.assertEqual(got['rust'], got['python'])
        self.assertEqual([a[0] for a in got['rust'][0]], [True, True, False])
        self.assertIn('gamma', got['rust'][2])


class RustPoster(RustPlay):
    """Posters (outputs: [poster]) built by the Rust octavo itself, in `build --json` and the preview: the same
    .typ, QR code, report and PDF as Python's."""

    SEE = ('build/poster/',)
    BUILD = ['build', '--json', '--compile', '--offline']
    HEAD = '---\ntitle: A *Poster* [x]\nauthor: [Ann, 太郎]\noutputs: [poster]\n{more}---\n\n'
    BIB = '@article{a2020, author={Abe, Ann}, title={A Title}, journal={J}, year={2020}}\n'
    SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="9" height="9"/></svg>\n'

    def poster(self, body: str, more: str = '', config: str = '', steps=(), lang: str = 'en', files=None) -> list:
        """The steps' results after a first build (Python's, equal to Rust's)."""
        self.play([self.BUILD, *steps], lang, qmds={}, config='bib_file = "l.bib"\n' + config, files={
            'docs/paper/paper.md': self.HEAD.replace('{more}', more) + body, 'l.bib': self.BIB,
            'docs/paper/logo.svg': self.SVG, 'figures/dag.typ': 'A drawing\n', 'tables/one.csv': 'n,v\na,1\n',
            **(files or {})})
        return self.last[0]

    def setUp(self):
        super().setUp()
        if not shutil.which('pdftotext'):
            self.skipTest('pdftotext が要る')

    BODY = """# Question {#sec-q}

Why @fig-dag and @tbl-one, see @sec-r [@a2020].

# Data and method

- one
- two

$$ y = x^2 $$ {#eq-m}

![A figure](../../assets/figures/dag.png){#fig-dag}

# Results {#sec-r span=2}

: A table {#tbl-one}

::: {.theorem #thm-a}
Text.
:::

```python
# not a cell
x = 1
```

# Last {cell="2,3"}

**Bold** and `code` @eq-m.
"""

    def test_a_whole_poster(self):
        for lang in ('en', 'ja'):
            out = self.poster(self.BODY, 'subtitle: S\naffiliation: U\nevent: E\ndate: 2026-10-02\nlogo: logo.svg\n'
                              'qr: https://example.org/a?b=c&d=日本\nqr_label: More\nposter_rows: [1, 2, 1]\n',
                              steps=[self.BUILD], lang=lang)
            self.assertEqual([x[1] for x in out], [0, 0], out)
            self.assertIn('build/poster/paper-qr.svg', self.last[2])
            self.assertIn('Results', self.last[2]['build/poster/paper.pdf'])

    def test_settings(self):
        for more, config in (('poster_size: a1\nposter_orientation: landscape\nposter_grid: 3x2\n', ''),
                             ('', 'poster_size = "594.5 x 420 mm"\nposter_grid = [1, 2]\nposter_rows = "1, 2.5fr"\n'),
                             ('poster_size: 40x30in\nlang: ja\n', 'slides_accent = "none"\nposter_font = "Noto Sans CJK JP"\n'),
                             ('logos: [logo.svg, logo.svg]\ninstitute: [A, B]\n', 'crossref_numbering = "section"\n'),
                             ('poster_select: marked\n', ''), ('nocite: "@a2020"\n', 'reference_section_title = "Refs"\n')):
            body = '# One\n\ntext\n\n# Two {.on-poster}\n\n[in]{.poster-only} [out]{.slides-only}\n'
            self.assertEqual(self.poster(body, more, config)[0][1], 0, (more, config, self.last[0]))

    def test_the_cells(self):
        for body in ('Before any heading.\n\n# A\n\nx\n', '# A\n\n# B {rows=2}\n\nx\n\n# C\n\n# D {span=2}\n', '<!-- only a comment -->\n\n# A\n',
                     '## A\n\n### sub\n\nx\n\n## B {cell="1x3" span=2}\n', 'no heading\n', '# A {.unnumbered}\n\n# "Q" \\\\ b\n',
                     '\n'.join(f'- a long item number {i} with words' for i in range(150)) + '\n',
                     '# Long\n\n' + '\n'.join(f'- a long item number {i} with words' for i in range(150)) + '\n'):
            for lang in ('en', 'ja'):
                self.poster(body, lang=lang)
        self.assertRegex(self.last[0][0][2], 'mm')              # the last one runs over, and that is said

    def test_cells_without_room(self):
        for body in ('# A {span=3}\n', '# A {cell="1,1"}\n\n# B {cell="1,1"}\n', '# A {cell="3,1"}\n',
                     ''.join(f'# C{i}\n\nx\n\n' for i in range(7)), '# A {rows=3 span=2}\n\n# B\n'):
            for lang in ('en', 'ja'):
                self.assertEqual(self.poster(body, lang=lang)[0][1], 1, body)

    def test_with_other_outputs_and_anonymous(self):
        self.poster(self.BODY, 'qr: https://example.org\n', steps=[
            [*self.BUILD, '--to', 'poster'], [*self.BUILD, '--to', 'typst-poster', '--anonymous'], [*self.BUILD, '--no-citations'],
            self.edit('docs/paper/paper.md', '\n@nosuch and @fig-none\n'), self.BUILD],
            files={'docs/two/two.md': '---\ntitle: Two\noutputs: [pdf, slides, poster]\n---\n\n# A\n\n## a\n\nx\n\n# B\n'})

    def test_a_typst_error(self):
        out = self.poster('# A\n\n```{=typst}\n#nonesuch\n```\n')
        self.assertEqual(out[0][1], 1)

    def test_qr_codes(self):
        for url in ('a', 'HTTPS://EXAMPLE.ORG', 'https://example.org/' + 'x' * 100, 'https://例え.jp/' + '長' * 40,
                    '12345678901234567890', 'https://example.org/?' + 'q=1&' * 60):
            self.poster('# A\n', f'qr: "{url}"\n')

    def test_the_preview(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        got = {}
        for mode in ('python', 'rust'):
            root = d / mode
            self.project(root, {}, 'bib_file = "l.bib"\n', files={
                'docs/paper/paper.md': self.HEAD.replace('{more}', '') + self.BODY, 'l.bib': self.BIB,
                'figures/dag.typ': 'A drawing\n', 'tables/one.csv': 'n,v\na,1\n'})
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe))
            argv = [sys.executable, str(ROOT / 'bin' / 'octavo'), 'preview-server']
            if mode == 'python':
                env['OCTAVO_PREVIEW_PYTHON'] = '1'
            else:
                argv, env['OCTAVO_PYTHON_CLI'] = [str(self.exe), 'preview-server'], shutil.which('false')
            ask = json.dumps({'id': 1, 'doc': 'paper', 'to': 'typst-poster'}) + '\n{"quit": true}\n'
            r = subprocess.run(argv, input=ask, cwd=root, env=env, capture_output=True, text=True, encoding='utf-8',
                               timeout=120)
            a = next(x for x in map(json.loads, r.stdout.splitlines()) if x.get('id') == 1 and 'results' in x)
            self.assertTrue(a['ok'], a)
            got[mode] = pdf_words(Path(a['results'][0]['compiled']))
        self.assertEqual(got['rust'], got['python'])


class RustDoctor(unittest.TestCase):
    """`octavo doctor` and `doctor --json` from the Rust octavo (asked by the extension where there is no Python
    octavo): the same findings and words as Python's, for the same stand-in tools. It leaves out what is about
    the Python octavo itself (the `python` line, a clone's folder), and says so with "native": true."""

    RSCRIPT = r'''#!/bin/sh
case "$*" in
  *--version*) echo "Rscript (R) version 4.6.2 (2026-10-31)";;
  *OCTAVO-REPOS*) printf "OCTAVO-REPOS: %s \n" "${FAKE_REPOS:-@CRAN@}";;
  *normalizePath*) [ -n "$FAKE_NO_EDITOR" ] || printf "%s\n/home/u/R/lib\n%s" "${FAKE_KNITR:-TRUE}" "${FAKE_LS:-TRUE}";;
  *NeedsCompilation*) printf "$FAKE_STALE";;
  *renv*) echo "noise"; printf "%s" "${FAKE_RENV:-TRUE}";;
esac
'''
    TOOLS = {
        'pandoc': 'echo "pandoc ${FAKE_PANDOC:-3.11}"', 'typst': 'case "$1" in fonts) printf "Noto Sans CJK JP\\nInter\\n$FAKE_FONTS";; '
        '*) echo "typst ${FAKE_TYPST:-0.15.1} (abc)";; esac', 'lualatex': 'echo "This is LuaHBTeX, Version 1.17.0 (TeX Live 2023)"; echo more',
        'latexmk': ':', 'biber': ':', 'git': ':', 'quarto': 'echo 1.10.18', 'uv': 'echo "uv 0.12.18 (x86_64)"', 'refolio': ':',
        'fc-list': 'printf "Noto Sans CJK JP,x\\nIPAGothic\\n\\nBIZ UDGothic\\nA\\nB\\n"', 'Rscript': None,
        'kpsewhich': 'case "$1" in $FAKE_NO_TEX) exit 1;; *) echo "/tex/$1";; esac',
        'ldconfig': 'printf "\\tlibc.so.6 (libc6) => /lib\\n${FAKE_LIB-\\tlibglpk.so.40 (libc6) => /lib}\\n"',
    }

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if not sys.platform.startswith('linux'):
            self.skipTest('the stand-ins are shell scripts, for Linux')
        self.exe = RustBinary.binary()

    def both(self, tools=tuple(TOOLS), env=None, lang='en', shared: str | None = None, mode: int = 0o600) -> dict:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        (d / 'home').mkdir()
        for name in ('sh', 'printf', 'echo'):
            if shutil.which(name):
                os.symlink(shutil.which(name), d / 'bin' / name)
        for name in tools:
            f = d / 'bin' / name
            f.write_text(self.RSCRIPT if name == 'Rscript' else f'#!/bin/sh\n{self.TOOLS[name]}\n', encoding='utf-8')
            f.chmod(0o755)
        if 'ldconfig' not in tools:                      # else the machine's own in /sbin would be asked
            (d / 'bin' / 'ldconfig').write_text('#!/bin/sh\nexit 1\n', encoding='utf-8')
            (d / 'bin' / 'ldconfig').chmod(0o755)
        cfg = d / 'shared.env'
        if shared is not None:
            cfg.write_text(shared, encoding='utf-8')
            cfg.chmod(mode)
        e = {'PATH': str(d / 'bin'), 'HOME': str(d / 'home'), 'OCTAVO_LANG': lang, 'OCTAVO_RUST': str(self.exe),
             'REFOLIO_CONFIG': str(cfg), 'OCTAVO_FONTS_FETCH': 'off', 'OCTAVO_PYTHON_CLI': shutil.which('false'),
             'LANG': 'en_US.UTF-8', **(env or {})}
        seen = {}
        for who, argv in (('python', [sys.executable, str(ROOT / 'bin' / 'octavo')]), ('rust', [str(self.exe)])):
            j = subprocess.run([*argv, 'doctor', '--json'], cwd=d, env=e, capture_output=True, text=True, encoding='utf-8')
            r = subprocess.run([*argv, 'doctor'], cwd=d, env=e, capture_output=True, text=True, encoding='utf-8')
            self.assertEqual(j.returncode, 0, who + j.stderr)
            data = json.loads(j.stdout)
            self.assertEqual(data.pop('version'), octavo.__version__)
            self.assertEqual(data.pop('native', False), who == 'rust')
            clone = data.pop('clone')
            self.assertEqual(clone, None if who == 'rust' else str(ROOT))
            self.assertEqual('python' in data['tools'], who == 'python')
            data['tools'].pop('python', None)
            data['tools']['csl'] = None                   # a clone keeps its styles in its own folder
            text = [x for x in r.stdout.splitlines() if not re.match(r'\[.*?\] (Python|CSL cache|CSL のキャッシュ) ', x)]
            seen[who] = (data, list(data['tools']), r.returncode, text, j.stderr, r.stderr)
        for got, want in zip(seen['rust'], seen['python']):
            self.assertEqual(got, want)
        return seen['rust']

    def test_everything_there(self):
        for lang in ('en', 'ja'):
            data, _, code, *_ = self.both(lang=lang)
            self.assertEqual((data['ready'], code), (True, 0))

    def test_nothing_there(self):
        for lang in ('en', 'ja'):
            data, *_ = self.both(tools=(), lang=lang)
            self.assertFalse(data['analysis']['uv'])
            self.assertIsNone(data['r_editor'])

    def test_one_tool_missing_or_old(self):
        for name in self.TOOLS:
            self.both(tools=[x for x in self.TOOLS if x != name], lang='ja')
        for env in ({'FAKE_PANDOC': '2.9.2'}, {'FAKE_PANDOC': '2.17'}, {'FAKE_TYPST': '0.13.1'}, {'FAKE_RENV': 'FALSE'},
                    {'FAKE_FONTS': 'BIZ UDMincho\\nBIZ UDGothic\\nLibertinus Serif\\n'}, {'FAKE_NO_TEX': '*.cls'},
                    {'FAKE_NO_TEX': 'beamer*'}, {'FAKE_LIB': ''}, {'FAKE_NO_EDITOR': '1'},
                    {'FAKE_KNITR': 'FALSE', 'FAKE_LS': 'FALSE'}, {'FAKE_REPOS': 'https://cloud.r-project.org'},
                    {'FAKE_REPOS': 'https://packagemanager.posit.co/cran/latest'},
                    {'FAKE_STALE': '/usr/lib/R/library\\t2\\t4.4,4.5\\tFALSE\\n/usr/local/lib/R/site-library\\t1\\t4.5\\tFALSE\\n'
                                   '/home/u/R\\t3\\t4.3\\tTRUE\\nnoise\\n'}):
            for lang in ('en', 'ja'):
                self.both(env=env, lang=lang)

    def test_the_shared_settings_and_the_language(self):
        text = 'ZOTERO_API_KEY=secret-value\nZOTERO_USER_ID=12\nAI_URL=http://localhost:1\nAI_MODEL=\n# x\n'
        for mode in (0o600, 0o644):
            for lang in ('en', 'ja'):
                data, _, _, out, *_ = self.both(shared=text, mode=mode, lang=lang)
                self.assertNotIn('secret-value', json.dumps(data) + '\n'.join(out))
        self.both(shared=text, env={'OCTAVO_AI_URL': 'http://x', 'ZOTERO_API_KEY': 'k'})
        for env in ({'OCTAVO_LANG': '', 'LANG': 'ja_JP.UTF-8'}, {'OCTAVO_LANG': '', 'LC_ALL': 'C', 'LANG': 'ja_JP.UTF-8'},
                    {'OCTAVO_LANG': '', 'LANG': ''}):
            self.both(env=env)


class ReferencesOnANewPage(RustPlay):
    """In lecture notes with sessions (each on a new page) the reference list starts on a new page too,
    with or without an appendix; and there is never an empty page before it."""

    HEAD = '---\ntitle: L\noutputs: [pdf]\nsessions: true\n---\n\n'
    BIB = '@article{a2020, author={Abe, Ann}, title={A Title}, journal={J}, year={2020}}\n'

    def setUp(self):
        super().setUp()
        if not shutil.which('pdftotext'):
            self.skipTest('pdftotext が要る')

    def pages(self, body: str, head: str | None = None) -> list:
        """What each page says, from both CLIs (they must agree)."""
        got = {}
        for mode in ('python', 'rust'):
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            root = d / 'p'
            self.project(root, {}, 'bib_file = "l.bib"\n', files={
                'docs/lec/lec.md': (self.HEAD if head is None else head) + body, 'l.bib': self.BIB})
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe))
            argv = [sys.executable, str(ROOT / 'bin' / 'octavo')]
            if mode == 'rust':
                argv, env['OCTAVO_PYTHON_CLI'] = [str(self.exe)], shutil.which('false')
            r = subprocess.run([*argv, 'build', 'lec', '--compile', '--json'], cwd=root, env=env, capture_output=True,
                               text=True, encoding='utf-8')
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            got[mode] = [' '.join(p.split()) for p in pdf_words(root / 'build/pdf/lec.pdf').split('\f')[:-1]]
        self.assertEqual(got['rust'], got['python'])
        return got['rust']

    def test_it_starts_on_a_new_page(self):
        body = ('\\session{One} {#w1}\n\n# Alpha\n\nText [@a2020].\n\n'
                '\\session{Two} {#w2}\n\n# Beta\n')
        for more in ('', '\nSome text.\n', '\n\\newpage\n', '\n# Extra {.appendix}\n\nMore.\n'):
            pages = self.pages(body + more)
            refs = [p for p in pages if 'References' in p and 'Abe' in p]
            self.assertEqual(len(refs), 1, pages)
            self.assertNotIn('Beta', refs[0])
            beta = next(i for i, p in enumerate(pages) if 'Beta' in p and 'Contents' not in p)
            self.assertEqual(pages.index(refs[0]), beta + 1, (more, pages))        # no empty page between

    def test_without_sessions_it_already_did(self):
        # every `#` starts a page there, the reference list's heading among them
        pages = self.pages('# Alpha\n\nText [@a2020].\n', '---\ntitle: L\noutputs: [pdf]\n---\n\n')
        self.assertEqual([p.split()[0] for p in pages], ['L', '1', 'References'])


class RustHeadingPlaces(RustPlay):
    """The preview follows the cursor to a heading itself, also in a session with headings only
    (it used to go to the next text, in another session, or to the same word somewhere else)."""

    LEC = """---
title: L
outputs: [pdf, slides]
sessions: true
---

\\session{One} {#w1}

# Value

## Point

Some text.

\\session{Two} {#w2}

# Empty

\\session{Three} {#w3}

# Value

# Last {.appendix}

- the end
"""

    def setUp(self):
        super().setUp()
        if not shutil.which('pdftotext'):
            self.skipTest('pdftotext が要る')

    def test_each_heading_has_its_own_place(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'p'
        self.project(root, {}, files={'docs/lec/lec.md': self.LEC})
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_PYTHON_CLI=shutil.which('false'))
        asked = ''.join(json.dumps({'id': i, 'doc': 'lec', 'to': to}) + '\n'
                        for i, to in enumerate(('typst', 'typst-slides')))
        r = subprocess.run([str(self.exe), 'preview-server'], cwd=root, input=asked + '{"quit": true}\n', env=env,
                           capture_output=True, text=True, encoding='utf-8')
        got = [a for a in map(json.loads, r.stdout.splitlines()) if 'results' in a]
        self.assertEqual([a['ok'] for a in got], [True, True], r.stderr)
        lines = self.LEC.split('\n')
        value, again = [i + 1 for i, x in enumerate(lines) if x == '# Value']
        empty, last, end = (lines.index(x) + 1 for x in ('# Empty', '# Last {.appendix}', '- the end'))
        at = {n: (page, y) for n, page, y in got[0]['results'][0]['lines']}
        self.assertLessEqual({value, empty, again, last, end}, set(at))
        self.assertEqual(sorted(at.values()), [at[n] for n in sorted(at)])           # in the order of the text
        pages = [pdf_words(Path(got[0]['results'][0]['compiled'])).split('\f')[at[n][0] - 1] for n in (empty, last)]
        self.assertIn('Empty', pages[0])
        self.assertIn('Last', pages[1])
        decks = {Path(x['compiled']).stem[-2:]: [n for n, _, _ in x['lines']] for x in got[1]['results']}
        self.assertIn(value, decks['w1'])
        self.assertEqual(decks['w2'], [empty])
        self.assertIn(again, decks['w3'])
        self.assertNotIn(value, decks['w3'])


class RustConversion(unittest.TestCase):
    """ビルドの Markdown -> Typst は Rust の octavo（mdconvert.py）、引用だけ pandoc。
    出るものは、文書全体を pandoc に通したときと同じ。使えないときは None（pandoc に戻る）。"""

    ARGS = ['-f', 'markdown+raw_attribute+east_asian_line_breaks', '-t', 'typst-citations',
            '--wrap=preserve', '--top-level-division=section', '--shift-heading-level-by=-1',
            '--lua-filter', '/x/citecache.lua', '--lua-filter', '/x/japanese.lua',
            '--bibliography', 'a.bib', '--csl', 'c.csl', '-M', 'lang=ja-JP',
            '--resource-path', 'a:b']

    def test_only_arguments_it_can_honour(self):
        from octavo import mdconvert
        self.assertEqual(mdconvert._parse(self.ARGS),
                         (['--east-asian', '--shift-heading-level-by=-1'], 'typst-citations', True))
        self.assertEqual(mdconvert._parse(['-f', 'markdown+raw_attribute', '-t', 'typst',
                                           '--wrap=preserve']), ([], 'typst', False))
        for bad in (['-t', 'latex'], ['--lua-filter', '/x/figure-note.lua'], ['--standalone'],
                    ['-f', 'markdown+raw_attribute+smart']):
            self.assertIsNone(mdconvert._parse(self.ARGS + bad), bad)

    def test_marks_are_replaced(self):
        from octavo import mdconvert
        text = 'a \ue0000\ue001 b \ue0001\ue001\n\n\ue000refs\ue001\n'
        self.assertEqual(mdconvert._put(text, ['X', 'Y', '#block[] <refs>']),
                         'a X b Y\n\n#block[] <refs>\n')
        self.assertEqual(mdconvert._put('a\n\n\ue000end\ue001\n', ['']), 'a\n')
        self.assertEqual(mdconvert._put('a\n\ue000end\ue001\n', ['= R']), 'a\n= R\n')

    def test_builds_give_pandocs_text(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo がない')
        if RustMarkdown.pandoc_version() != RustMarkdown.pinned_pandoc():
            self.skipTest('pandoc が setup.sh の版でない')
        from octavo import mdconvert
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        seen = []
        real = mdconvert.run

        def both(md, args, cwd, store=None):
            got = real(md, args, cwd, store)
            want = pandocrun.run(md, args, cwd=cwd, quiet=True)
            seen.append((got is not None, got == want, cwd))
            return got
        with unittest.mock.patch.dict(os.environ, {"OCTAVO_RUST": str(exe)}), \
                unittest.mock.patch.object(mdconvert, "run", both):
            mdconvert.binary.cache_clear()
            mdconvert.cite_binary.cache_clear()
            self.addCleanup(mdconvert.binary.cache_clear)
            self.addCleanup(mdconvert.cite_binary.cache_clear)
            for lang in ('ja', 'en'):
                root = make_project(d / lang, docs=(('paper', 'paper'), ('slides', 'talk')),
                                    lang=lang, legacy=False)
                src = root / 'docs' / 'talk' / 'talk.md'
                # 冒頭の nocite: は本文の末尾の YAML ブロックになる（書誌は pandoc が足す）
                src.write_text(src.read_text(encoding='utf-8').replace(
                    '---\n', '---\nnocite: "@yamada2020"\n', 1), encoding='utf-8')
                cfg = config.load(root / 'octavo.toml')
                for name, to in (('paper', 'typst'), ('talk', 'typst-slides')):
                    for _ in range(2):          # 2回目は取っておいた引用を使う
                        r = build.build_one(cfg, cfg.document(name), to, citations=True,
                                            offline=True)
                        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertTrue(seen)
        self.assertTrue(all(used for used, _, _ in seen), seen)
        self.assertEqual([c for _, same, c in seen if not same], [])


class MacrosAndHtmlWithoutPandoc(unittest.TestCase):
    """A manuscript with math macros, HTML tags, character references and comments before text is
    built by the Rust octavo alone — no pandoc, no Python — as pandoc converts it."""

    MD = r"""---
title: T
lang: en
outputs: [pdf, slides]
---

\newcommand{\E}[1]{\mathbb{E}\left[#1\right]} % expectation
\DeclareMathOperator*{\argmax}{arg\,max}

# One

<!-- a remark --> The mean $\E{Y}$ &amp; $\argmax_x f(x)$, 50&nbsp;kg, $\text{if $x$ is 5\%}$.

<div class="note" id="n1">

Inside **it**: $\E{X_i}$.

</div>

<details>
<summary>More</summary>

Hidden text.

</details>

# Two

- a $\E{Z}$

::: notes
Say $\E{Z}$.
:::
"""

    def test_the_same_typst_as_with_pandoc(self):
        if not (shutil.which('cargo') and HAVE_PANDOC):
            self.skipTest('cargo と pandoc が要る')
        if os.name == 'nt':
            self.skipTest('PATH の差し替えにシンボリックリンクを使う')
        exe = str(RustBinary.binary())
        got = {}
        for name in ('pandoc', 'rust'):
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            root = make_project(d / 'p', docs=(), analysis=False, legacy=False, example=True)
            (root / 'docs' / 'm').mkdir(parents=True)
            (root / 'docs' / 'm' / 'm.md').write_text(self.MD, encoding='utf-8')
            opts = ['build', '--no-analysis', '--offline', '--json']
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_PYTHON_CLI='none')
            if name == 'pandoc':
                r = subprocess.run([sys.executable, str(ROOT / 'bin' / 'octavo'), *opts], cwd=root,
                                   capture_output=True, text=True, encoding='utf-8',
                                   env=dict(env, OCTAVO_RUST='off'))
            else:
                r = TypstWithoutPandoc._without_pandoc(
                    [exe, *opts, '--compile'], cwd=root, capture_output=True, text=True,
                    encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertTrue(json.loads(r.stdout)['ok'], r.stdout)
            got[name] = {p.relative_to(root).as_posix(): p.read_text(encoding='utf-8')
                         for p in (root / 'build').rglob('*.typ')}
            if name == 'rust':
                self.assertTrue((root / 'build' / 'slides' / 'm.pdf').is_file())
        self.assertEqual(sorted(got['rust']), ['build/pdf/m.typ', 'build/slides/m.typ'])
        self.assertEqual(got['rust'], got['pandoc'])
        text = got['rust']['build/pdf/m.typ']
        self.assertIn('The mean $bb(E) [Y]$ &', text)       # the words after a comment are kept
        self.assertNotIn('expectation', text)               # the remark behind a definition is not


class TypstWithoutPandoc(unittest.TestCase):
    """Typst ビルド（Python octavo build / Rust build-typst / Rust preview-server）は、
    Rust 版の octavo が全工程をこなせるなら pandoc なしでも動き、pandoc ありと同じ出力を出す。"""

    CSL = textwrap.dedent("""\
        <?xml version="1.0" encoding="utf-8"?>
        <style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
          <info><title>Author-Date</title><id>author-date</id><updated>2020-01-01T00:00:00+00:00</updated></info>
          <citation et-al-min="3" et-al-use-first="1">
            <layout prefix="(" suffix=")" delimiter="; ">
              <group delimiter=", ">
                <names variable="author"><name form="short" and="symbol"/></names>
                <date variable="issued"><date-part name="year"/></date>
              </group>
            </layout>
          </citation>
          <bibliography>
            <sort>
              <key variable="author"/>
              <key variable="issued"/>
            </sort>
            <layout suffix=".">
              <names variable="author"><name and="symbol"/></names>
              <text value=" ("/>
              <date variable="issued"><date-part name="year"/></date>
              <text value="). "/>
              <text variable="title" font-style="italic"/>
              <group prefix=". ">
                <text variable="container-title"/>
                <text variable="volume" prefix=", "/>
                <text variable="page" prefix=": "/>
              </group>
            </layout>
          </bibliography>
        </style>
        """)

    EXTRA_BIB = textwrap.dedent("""\
        @article{sato2018,
          author = {佐藤, 一郎 and 鈴木, 次郎 and 高橋, 三郎 and 伊藤, 四郎},
          title = {共同研究の分析},
          journaltitle = {見本学会誌},
          date = {2018},
          volume = {9},
          pages = {10--25},
          langid = {japanese},
        }
        @article{smith2003,
          author = {Smith, Jane and Doe, John},
          title = {Comparative Methods},
          journaltitle = {Review of Examples},
          date = {2003},
          volume = {4},
          pages = {1--10},
          langid = {english},
        }
        """)

    @staticmethod
    def _without_pandoc(command, **kw) -> subprocess.CompletedProcess:
        """PATH から pandoc を隠して command を実行する（tools/without.py と同じ仕組み）。"""
        tool = ROOT / 'tools' / 'without.py'
        if tool.is_file():
            spec = importlib.util.spec_from_file_location('octavo_tools_without', tool)
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            return mod.run(['pandoc'], command, **kw)
        env = dict(kw.pop('env', None) or os.environ)
        with tempfile.TemporaryDirectory(prefix='without-pandoc-') as tmp:
            out, seen = [], set()
            for i, d in enumerate(env.get('PATH', '').split(os.pathsep)):
                if not d or d in seen:
                    continue
                seen.add(d)
                src = Path(d)
                try:
                    entries = list(src.iterdir())
                except OSError:
                    continue
                if not any(e.name == 'pandoc' for e in entries):
                    out.append(d)
                    continue
                shadow = Path(tmp) / str(i)
                shadow.mkdir()
                for e in entries:
                    if e.name != 'pandoc':
                        (shadow / e.name).symlink_to(e)
                out.append(str(shadow))
            env['PATH'] = os.pathsep.join(out)
            return subprocess.run(command, env=env, **kw)

    @staticmethod
    def _setup_project(root: Path, lang: str, ja_filter: bool = True) -> Path:
        make_project(root, docs=(('paper', 'paper'),), lang=lang, legacy=False, example=True)
        (root / 'csl').mkdir(exist_ok=True)
        (root / 'csl' / 'author-date.csl').write_text(TypstWithoutPandoc.CSL, encoding='utf-8')
        cfg_path = root / 'octavo.toml'
        cfg_text = cfg_path.read_text(encoding='utf-8')
        cfg_text = re.sub(r'^csl\s*=.*$', 'csl = "csl/author-date.csl"', cfg_text, flags=re.M)
        if not ja_filter:
            cfg_text = 'citations_by_language = false\n' + cfg_text
        cfg_path.write_text(cfg_text, encoding='utf-8')
        bib_path = root / 'literature' / 'literature.bib'
        bib_path.write_text(
            bib_path.read_text(encoding='utf-8') + '\n' + TypstWithoutPandoc.EXTRA_BIB,
            encoding='utf-8',
        )
        paper = root / 'docs' / 'paper' / 'paper.md'
        text = paper.read_text(encoding='utf-8')
        if lang == 'ja':
            text = text.replace('ここに要旨を書く。', 'ここに要旨を書く[@yamada2020]。', 1)
            text = text.replace('同じ論点は他にもある[@tanaka2019]。',
                                '同じ論点は他にもある[@tanaka2019; @sato2018; @smith2003]。', 1)
        else:
            text = text.replace('Write the abstract here.',
                                'Write the abstract here [@yamada2020].', 1)
            text = text.replace('The same point is made elsewhere [@tanaka2019].',
                                'The same point is made elsewhere [@tanaka2019; @smith2003].', 1)
        paper.write_text(text, encoding='utf-8')
        return root

    def test_cite_format_probe_and_refusal(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo がない')
        from octavo import mdconvert
        exe = RustBinary.binary()
        r = subprocess.run([str(exe), 'cite-format', '--probe'], capture_output=True, text=True,
                           encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), mdconvert.CITE_PROBE)
        # Rust and Python share the same cache-key marker when pandoc is absent
        rs = (ROOT / 'rust' / 'src' / 'build' / 'mdconvert.rs').read_text(encoding='utf-8')
        self.assertIn(f'pub const RUST_CITESTEP_KEY: &str = "{mdconvert.RUST_CITESTEP_KEY}";', rs)
        # Refused runs exit with code 3
        with tempfile.TemporaryDirectory() as tmp:
            bad_no_csl = subprocess.run(
                [str(exe), 'cite-format', tmp, '--', '-f', 'markdown+raw_attribute',
                 '-t', 'typst-citations', '--citeproc', '--bibliography', 'missing.bib'],
                input='X [@a]\n', capture_output=True, text=True, encoding='utf-8',
            )
            self.assertEqual(bad_no_csl.returncode, 3)
            bad_flag = subprocess.run(
                [str(exe), 'cite-format', tmp, '--', '--unknown-flag'],
                input='X\n', capture_output=True, text=True, encoding='utf-8',
            )
            self.assertEqual(bad_flag.returncode, 3)

    def test_typst_builds_without_pandoc_match_pandoc(self):
        if not (shutil.which('cargo') and HAVE_PANDOC):
            self.skipTest('cargo と pandoc が要る')
        if os.name == 'nt':
            self.skipTest('PATH の差し替えにシンボリックリンクを使う')
        if RustMarkdown.pandoc_version() != RustMarkdown.pinned_pandoc():
            self.skipTest('pandoc が setup.sh の版でない')
        exe = RustBinary.binary()
        can_pdf = bool(shutil.which('typst') and shutil.which('pdftotext'))
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        cases = [
            ('en', 'en', False),
            ('ja-with-lua', 'ja', True),
            ('ja-no-lua', 'ja', False),
        ]
        for label, lang, ja_filter in cases:
            with self.subTest(case=label):
                got = {}
                for mode in ('pandoc', 'no-pandoc'):
                    root = self._setup_project(d / f'{label}-{mode}' / 'proj', lang, ja_filter=ja_filter)
                    cmd = [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build',
                           '--no-analysis', '--offline']
                    if can_pdf:
                        cmd.append('--compile')
                    if mode == 'pandoc':
                        env = dict(os.environ, OCTAVO_RUST='off', OCTAVO_LANG='en')
                        r = subprocess.run(cmd, cwd=root, capture_output=True, text=True,
                                           encoding='utf-8', env=env)
                    else:
                        env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en')
                        r = self._without_pandoc(cmd, cwd=root, capture_output=True, text=True,
                                                 encoding='utf-8', env=env)
                    self.assertEqual(r.returncode, 0, f'{label}/{mode}:\n{r.stdout}\n{r.stderr}')
                    typs = {
                        p.relative_to(root).as_posix(): p.read_text(encoding='utf-8')
                        for p in sorted((root / 'build').rglob('*.typ'))
                    }
                    pdfs = {}
                    if can_pdf:
                        for p in sorted((root / 'build').rglob('*.pdf')):
                            pt = subprocess.run(['pdftotext', str(p), '-'], capture_output=True,
                                                text=True, encoding='utf-8')
                            self.assertEqual(pt.returncode, 0, pt.stderr)
                            pdfs[p.relative_to(root).as_posix()] = pt.stdout
                    kept_keys = {
                        p.relative_to(root).as_posix(): json.loads(p.read_text(encoding='utf-8'))['key']
                        for p in sorted((root / 'build').rglob('.*.octavo-md2typst.json'))
                    }
                    got[mode] = (typs, pdfs, kept_keys, root)

                p_typs, p_pdfs, _, _ = got['pandoc']
                r_typs, r_pdfs, py_keys, _ = got['no-pandoc']
                self.assertTrue(p_typs)
                self.assertEqual(sorted(r_typs), sorted(p_typs))
                for rel in p_typs:
                    self.assertEqual(r_typs[rel], p_typs[rel], f'{label}: {rel}')
                if can_pdf:
                    self.assertTrue(p_pdfs)
                    self.assertEqual(sorted(r_pdfs), sorted(p_pdfs))
                    for rel in p_pdfs:
                        self.assertEqual(r_pdfs[rel], p_pdfs[rel], f'{label} pdf text: {rel}')

                # Rust `build-typst` with pandoc hidden writes the same .typ files AND same cache key
                bt_root = self._setup_project(d / f'{label}-build-typst' / 'proj', lang, ja_filter=ja_filter)
                bt_env = dict(os.environ, OCTAVO_LANG='en')
                bt = self._without_pandoc(
                    [str(exe), 'build-typst', str(bt_root / 'octavo.toml'), 'paper', 'typst',
                     '--offline'],
                    cwd=bt_root, capture_output=True, text=True, encoding='utf-8', env=bt_env,
                )
                self.assertEqual(bt.returncode, 0, bt.stderr)
                bt_ans = json.loads(bt.stdout)
                self.assertTrue(bt_ans.get('ok'), bt_ans)
                for rel in ('build/pdf/paper/body.typ', 'build/pdf/paper/abstract.typ'):
                    self.assertEqual(
                        (bt_root / rel).read_text(encoding='utf-8'),
                        p_typs[rel],
                        f'{label} build-typst: {rel}',
                    )
                # Cache key match: re-run Python build on the SAME directory (so paths in args match)
                py_key_check = self._without_pandoc(
                    [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build', 'paper',
                     '--to', 'typst', '--no-analysis', '--offline'],
                    cwd=bt_root, capture_output=True, text=True, encoding='utf-8',
                    env=dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en'),
                )
                self.assertEqual(py_key_check.returncode, 0, py_key_check.stdout + py_key_check.stderr)
                rust_store = bt_root / 'build' / 'pdf' / 'paper' / '.body.octavo-md2typst.json'
                rust_key = json.loads(rust_store.read_text(encoding='utf-8'))['key']
                # Poison the stored result and rebuild in Python -> must hit the same key
                rust_store.write_text(
                    rust_store.read_text(encoding='utf-8').replace('2020', '2999'),
                    encoding='utf-8',
                )
                py_hit = self._without_pandoc(
                    [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build', 'paper',
                     '--to', 'typst', '--no-analysis', '--offline'],
                    cwd=bt_root, capture_output=True, text=True, encoding='utf-8',
                    env=dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en'),
                )
                self.assertEqual(py_hit.returncode, 0, py_hit.stdout + py_hit.stderr)
                self.assertEqual(json.loads(rust_store.read_text(encoding='utf-8'))['key'], rust_key)
                self.assertIn('2999', (bt_root / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8'))
                self.assertTrue(py_keys)

        # Rust `preview-server` with pandoc hidden builds and compiles a Typst paper with citations
        pv_root = self._setup_project(d / 'preview-ja', 'ja', ja_filter=True)
        pv = self._without_pandoc(
            [str(exe), 'preview-server'],
            cwd=pv_root,
            input='{"id": 1, "doc": "paper", "to": "typst"}\n{"quit": true}\n',
            capture_output=True, text=True, encoding='utf-8',
            env=dict(os.environ, OCTAVO_LANG='en'),
        )
        self.assertEqual(pv.returncode, 0, pv.stderr)
        ans = json.loads(pv.stdout.strip().splitlines()[0])
        self.assertTrue(ans.get('ok'), ans)
        self.assertTrue((pv_root / 'build' / 'pdf' / 'paper' / 'main.pdf').is_file())

    def test_doctor_and_fallbacks_without_pandoc(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo がない')
        if os.name == 'nt':
            self.skipTest('PATH の差し替えにシンボリックリンクを使う')
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG='en')

        # doctor --json reports Typst targets ready without pandoc, but Word / LaTeX / Beamer not
        doc_r = self._without_pandoc(
            [sys.executable, str(ROOT / 'bin' / 'octavo'), 'doctor', '--json'],
            cwd=d, capture_output=True, text=True, encoding='utf-8', env=env,
        )
        self.assertEqual(doc_r.returncode, 0, doc_r.stderr)
        report = json.loads(doc_r.stdout)
        self.assertFalse(report['tools']['pandoc']['ok'])
        if report['tools']['typst_cjk']['ok']:
            for tname in ('typst', 'typst-slides', 'typst-slides-handout', 'typst-notes', 'typst-poster'):
                self.assertTrue(report['formats'][tname], (tname, report['formats']))
        for tname in ('docx', 'latex', 'beamer'):
            self.assertFalse(report['formats'][tname], (tname, report['formats']))

        # Word / LaTeX / whole-document fallback report "pandoc not found"
        root = self._setup_project(d / 'fallback', 'en', ja_filter=False)
        for target in ('docx', 'latex'):
            r = self._without_pandoc(
                [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build', 'paper',
                 '--to', target, '--no-analysis', '--offline'],
                cwd=root, capture_output=True, text=True, encoding='utf-8', env=env,
            )
            self.assertNotEqual(r.returncode, 0)
            self.assertIn('pandoc not found', r.stdout + r.stderr)

        # Whole-document fallback (a formula md2typst refuses) on Typst -> "pandoc not found"
        paper = root / 'docs' / 'paper' / 'paper.md'
        paper.write_text(
            paper.read_text(encoding='utf-8').replace(
                '# Conclusion {#sec-conclusion}\n',
                '# Conclusion {#sec-conclusion}\n\n$\\unknowncommand{x}$\n',
                1,
            ),
            encoding='utf-8',
        )
        r = self._without_pandoc(
            [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build', 'paper',
             '--to', 'typst', '--no-analysis', '--offline'],
            cwd=root, capture_output=True, text=True, encoding='utf-8', env=env,
        )
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('pandoc not found', r.stdout + r.stderr)


# =====================================================================
class RustWriting(RustPlay):
    """Shared by the classes below: projects with writing packs, git, and no quarto or R."""

    PAPER = 'docs/paper/paper.md'
    SEE_HOME = True

    def sh(self, *args, at='.'):
        """A git call in the project, at a fixed time: both copies get the same commits."""
        def step(root: Path):
            e = {'PATH': os.environ['PATH'], 'HOME': str(root.parent / 'home'), 'GIT_CONFIG_NOSYSTEM': '1',
                 'GIT_AUTHOR_DATE': '2026-01-02T03:04:05Z', 'GIT_COMMITTER_DATE': '2026-01-02T03:04:05Z'}
            for who in ('AUTHOR', 'COMMITTER'):
                e.update({f'GIT_{who}_NAME': 'A', f'GIT_{who}_EMAIL': 'a@example.org'})
            subprocess.run(['git', *args], cwd=root / at, check=True, capture_output=True, env=e)
        return step

    def commit(self, message='one', at='.'):
        return lambda root: [self.sh(*c, at=at)(root) for c in (('init', '-q', '-b', 'main'), ('add', '-A'),
                                                                ('commit', '-q', '-m', message))]

    @staticmethod
    def put(name: str, text):
        def step(root: Path):
            p = root / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    @staticmethod
    def swap(name: str, old: str, new: str):
        def step(root: Path):
            text = (root / name).read_bytes().decode('utf-8')
            assert old in text, old
            (root / name).write_bytes(text.replace(old, new).encode('utf-8'))
        return step

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, files: dict | None = None,
             config: str = '', home: dict | None = None, tools=('git',), handed: bool = False) -> list:
        """As in RustPlay. A step may be (folder, [arguments]). Dates of today are masked, and the files
        under the home folder (what is written there too) are compared."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        bin_ = d / 'bin'
        bin_.mkdir()
        for name in tools:
            os.symlink(shutil.which(name), bin_ / name)
        fake = d / 'fake-python-cli'
        fake.write_text('#!/bin/sh\necho "handed to python: $*" >&2\nexit 7\n', encoding='utf-8')
        fake.chmod(0o755)
        seen = {}
        for mode in ('python', 'rust'):
            top = d / mode
            root, home_ = top / 'project', top / 'home'
            home_.mkdir(parents=True)
            self.project(root, {}, config=config, files=files)
            for name, text in (home or {}).items():
                self.put(name, text)(home_)
            e = {'PATH': str(bin_), 'OCTAVO_LANG': lang, 'HOME': str(home_), 'OCTAVO_FONTS_FETCH': 'off',
                 'XDG_CONFIG_HOME': str(home_ / '.config'), 'XDG_CACHE_HOME': str(home_ / '.cache'),
                 'REFOLIO_CONFIG': str(home_ / 'refolio'), 'OCTAVO_RUST_WHY': '1', 'GIT_CONFIG_NOSYSTEM': '1',
                 **(env or {})}
            head = [str(self.exe)]
            if mode == 'python':
                head = [sys.executable, str(ROOT / 'bin' / 'octavo')]
                e['OCTAVO_RUST'] = 'off'
            else:
                e['OCTAVO_PYTHON_CLI'] = str(fake)        # a hand-off would show
            today = re.compile(r'20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d')
            mask = lambda s: today.sub('<now>', s.replace(str(top), '<top>'))
            out = []
            for step in steps:
                if callable(step):
                    step(root)
                    continue
                at, args = step if isinstance(step, tuple) else ('.', step)
                args = [a.replace('<root>', str(root)) for a in args]
                r = subprocess.run(head + args, cwd=root / at, capture_output=True, env=e)
                out.append((step, r.returncode, mask(r.stdout.decode('utf-8')), mask(r.stderr.decode('utf-8'))))
            wrote = {p.relative_to(top).as_posix(): (p.stat().st_mode & 0o777, mask(p.read_bytes().decode('utf-8', 'replace')))
                     for p in sorted(top.rglob('*')) if p.is_file() and '.git' not in p.relative_to(top).parts}
            seen[mode] = (out, wrote)
        for a, b in zip(seen['python'][0], seen['rust'][0]):
            if handed:
                self.assertIn('handed to python', b[3])
            else:
                self.assertEqual(b, a)
        if not handed:
            self.assertEqual(seen['rust'][1], seen['python'][1])
        self.last = seen['python']
        return seen['python'][0]


class RustFmtAndOutline(RustWriting):
    """`octavo fmt` and `octavo outline`, answered by the Rust octavo itself."""

    BROKEN = ('---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro {#sec-intro}\n\nA sentence that is\nbroken in two.\n'
              'And one, e.g. this, that\n  goes on [@key]\n\n一つめの文。二つめの文（中。に）。 [@a2020] 三つめ。「かぎ。」四つめ\nは続く。\n\n'
              '- item goes\n  on here\n- next。文。\n\n1. one\n   more\n\n> quoted\nlazy\n\n```r\na\nb。c\n```\n\n$$\nx\ny\n$$\n\n'
              '<!-- a comment\nthat goes on\n-->\n\n| a | b |\n|---|---|\n\nhard break  \nhere\\\nand `code。here`。終わり\n\n'
              '::: {.note}\ninside a\nblock\n:::\n\n: Caption\nafter\n\nEnds (here).\nA “quote.”\nNext… \nmore①\n②と\nx\n')
    JA = ('# 見出し\n\nこれは文で\nabc と\nつながる。１番。Ａ。b。*強調。*次。\n\n全角　空白　　\nの後\n')

    def test_fmt(self):
        files = {self.PAPER: self.BROKEN, 'docs/paper/appendix.md': self.JA,
                 'docs/日本語/日本語.md': self.JA.replace('\n', '\r\n'), 'docs/fine/fine.md': '# H\n\nFine.\n',
                 'docs/empty/empty.md': ''}
        for lang in ('en', 'ja'):
            self.play([['fmt'], ['fmt', 'paper'], ['fmt', 'fine'], ['fmt', 'paper', 'empty', '--no-split'],
                       ['fmt', 'nothing', 'another', 'paper'], ['fmt', '--apply', '日本語'], ['fmt'],
                       self.commit(), self.swap(self.PAPER, 'And one', 'And two'), ['fmt', '--apply'],
                       ['fmt', '--apply', '--no-split', '--allow-dirty'], ['fmt', '--apply', '--allow-dirty'], ['fmt']],
                      lang, files=files)
            self.assertIn('\r\n', self.last[1]['project/docs/日本語/日本語.md'][1])
            self.assertIn('--- ' + self.PAPER, self.last[0][0][2])

    def test_a_long_manuscript_is_compared_as_difflib_does(self):
        # in 200 lines or more, what is there often (empty lines) begins no match
        rng = random.Random(5)
        body = ''.join(rng.choice(['one\ntwo.\n', '\n', 'same line.\n', 'また。次。\n', 'x y z\n\n', '- a\n  b\n'])
                       for _ in range(260))
        self.play([['fmt'], ['fmt', '--no-split']], files={self.PAPER: '# H\n\n' + body})

    def test_fmt_without_git(self):
        self.play([['fmt', '--apply']], tools=(), files={self.PAPER: self.BROKEN}, handed=True)
        self.play([['fmt']], tools=(), files={self.PAPER: self.BROKEN})

    PLAN = ('---\ntitle: P\noutputs: [pdf]\n---\n\nBefore any heading we show that it grows.\n\n# Introduction {#sec-intro}\n\n'
            '<!-- para: phrases#opening | It opens -->\nWe show that the gap is wide [@a2020]. More of it.\nAnd more.\n\n'
            '<!-- PARA: + | goes on -->\n> We show that nothing moved. Not at all.\n\nNo mark here; see Fig. 2. Next.\n\n'
            '<!-- para: + -->\n\n## Data\n\n<!-- para: + -->\nNothing above.\n<!-- para: phrases#opning | typo\n over two lines -->\nJoined here.\n\n'
            '<!-- para: phrases#opening + phrases#closing + phrases#nosuch | Mixed -->\n- a list\n- of two\n\n<!-- para: phrases#old-name -->\n一つめ。二つめ。\n続き\n\n'
            '# Results\n\n<!-- para: phrases#main -->\nA.\n\n<!-- para: phrases#main -->\nB is larger than C, and so on.\n\n<!-- para: phrases#main -->\nD is smaller than E, and so on.\n\n'
            '<!-- para: phrases#calm -->\nF.\n\n<!-- para: phrases#calm -->\nG.\n\n<!-- para: phrases#calm -->\nH.\n\n<!-- para: | no kind yet -->\nI.\n\n'
            '```\n<!-- para: phrases#main -->\n<!-- ask: not this -->\n```\n\n$$\n# not a heading\n$$ {#eq-x}\n\n$$ a $$\n\n'
            '<!-- ask: Which  year? -->\nText <!-- ask: and\nthis --> goes <!-- ask: twice --> on.\n\n![Fig](x.png){#fig-x}\n\n'
            '# Abstract\n\nOne sentence. Two.\n\n# What Is Said {.appendix}\n\n<!-- para: slides#slidesy -->\nSaid.\n\n<!-- para: phrases#offed -->\nOff.\n\n<!-- para: unended\n')
    PHRASES = ('---\ntitle: Phrases\n---\n\n## Opening\n\nWhen: at the start\nContains: the question; the answer\n'
               '- Open: We show that 〈X〉.\n- show that 〈X〉\n- 〈A〉 is 〈larger / smaller〉 than 〈B〉\n\n## Closing\n\n場面: 終わり\nContains: the end\n'
               '- Close: In sum, 〈X〉 / To conclude, 〈Y〉.\n- 続く〈何か〉ことを示す。\n\n## New name\nAlias: old name\n\n## Main\n\n## Calm\nRepeat: Yes.\n\n## Offed\n- so on\n')

    def test_outline(self):
        files = {self.PAPER: self.PLAN, 'docs/paper/appendix.md': '# More\n\nWe show that A. We show that B.\n',
                 'docs/deck/deck.md': '---\noutputs: [slides]\n---\n\n# One {#sec-one}\n\n##### deep\n\n## Two #\n\ntext\n\n# References\n',
                 'notes/writing/phrases/phrases.md': self.PHRASES,
                 'notes/writing/phrases/slides.md': '---\napplies: slides\n---\n\n## Slidesy\n',
                 'notes/writing/phrases/abstract.md': '---\nsection: abstract\nentries: sentences\n---\n\n## First\n- One sentence\n'}
        p = ['outline', '--paragraphs']
        for lang in ('en', 'ja'):
            self.play([['outline'], ['outline', 'deck'], ['outline', 'nothing'], ['outline', '--json'], p, [*p, '--json'],
                       [*p, 'paper', '--contains'], [*p, '--lines', '20-40'], [*p, '--lines', ' 30 - ', '--json'],
                       [*p, '--lines=33'], [*p, '--lines', 'x'], ['outline', '--contains'], ['outline', '--lines', '3']],
                      lang, files=files, config='writing_off = ["phrases#offed"]\n')
            self.assertIn('[no kind]' if lang == 'en' else '[種類なし]', self.last[0][4][2])
            for word in ('the third', 'larger', 'twice') if lang == 'en' else ():
                self.assertIn(word, self.last[0][4][2].split('== paper')[1])
        # no pack at all, and CRLF
        self.play([p, [*p, '--json'], ['outline']], files={self.PAPER: self.PLAN.replace('\n', '\r\n')})


class RustTranslation(RustWriting):
    """`octavo translation`, and `octavo check` with a manuscript in two languages."""

    JA = ('---\ntitle: 論文\nabstract: 要旨。\noutputs: [pdf]\n---\n\nはじめの文。\n\n# 序論 {#sec-intro}\n\n図は@fig-aで[@key2020]、{{n_obs}}件。\n\n'
          '## 小節\n\n文。 [-@tbl-b]\n\n## 小節2 ##\n\n![図](x.png){#fig-a}\n\n# 方法\n\n```\n# コード @fig-no\n```\n\n## 節\n\n`{{no}}` 文\n\n'
          '# 終わり {#終わり}\n\nここまで。\n\n# 参考文献\n')
    EN = ('---\ntitle: Paper\n---\n\n# Introduction {#sec-intro}\n\nSee @fig-b and [@other]. We have {{n}} rows.\n\n'
          '## Sub\n\nText [-@tbl-b].\n\n# Methods\n\nText.\n\n# Extra {#sec-extra}\n\nMore.\n')
    FILES = {'docs/paper/paper.md': JA, 'docs/paper/paper.en.md': EN, 'docs/paper/appendix.md': '# 付録 {#sec-app}\n\n文。\n',
             'docs/paper/appendix.en.md': '# Appendix {#sec-app}\n\nText [@a].\n', 'docs/alone/alone.md': '# One\n\nText.\n',
             'docs/talk/talk.md': '---\noutputs: [slides]\n---\n\n# A\n', 'docs/talk/talk.ja.md': '# い\n\n文\n'}
    T = ['translation']

    def test_the_sections_side_by_side(self):
        t = self.T
        for lang in ('en', 'ja'):
            self.play([t, [*t, '--json'], [*t, 'paper'], [*t, 'paper.en', '--json'], [*t, 'paper', '--print', 'sec-intro'],
                       [*t, 'paper.en', '--print', 'sec-extra'], [*t, 'paper', '--print', 'appendix:sec-app'],
                       [*t, 'paper', '--print', 'none'], [*t, 'alone'], [*t, 'talk'], [*t, 'nothing'], [*t, 'paper', '--lang', 'ja'],
                       ['check'], ['check', '--json'],
                       [*t, 'paper', '--mark', 'sec-intro', 'h1.1'], [*t, 'paper', '--mark', 'sec-extra', 'zzz'], [*t, 'paper'],
                       self.swap('docs/paper/paper.md', 'はじめの', '最初の'), self.swap('docs/paper/paper.md', '件。', '件だ。  '),
                       self.swap('docs/paper/paper.en.md', 'Text.\n\n# Extra', 'Words.\n\n# Extra'), t, [*t, 'paper'],
                       ['check'], [*t, '--mark', 'k1'], [*t, 'paper', '--mark'], [*t, 'paper'], ['check', '--strict'],
                       self.swap('docs/paper/paper.en.md', '# Extra {#sec-extra}', '# Extra'), [*t, 'paper.en', '--mark', 'sec-intro', 'sec-intro'],
                       [*t, 'paper', '--print', 'h1.2'], [*t, 'paper', '--json']],
                      lang, files={**self.FILES, 'notes/writing/terms.csv': '\nja,en\n議員,legislator\n\n'})
            self.assertIn('sec-intro', self.last[1]['project/docs/paper/translation.json'][1])

    def test_no_pair_and_three_languages(self):
        for lang in ('en', 'ja'):
            self.play([self.T, [*self.T, '--json'], [*self.T, 'paper'], ['check']], lang,
                      files={self.PAPER: self.EN}, config='[theorem_envs]\nclaim = "Claim"\n')
            self.play([self.T, [*self.T, 'paper'], [*self.T, 'paper', '--lang=en'], [*self.T, 'paper', '--lang', 'ja', '--mark'],
                       ['check']], lang, files={'docs/paper/paper.md': '# A\n\n@claim-x\n', 'docs/paper/paper.en.md': '# B\n', 'docs/paper/paper.ja.md': ''},
                      config='[theorem_envs]\nclaim = "Claim"\n')

    def test_records_that_are_not_ours(self):
        name = 'docs/paper/translation.json'
        for text in ('', '[]', '{"en": {"sec-intro": 1, "old": {"main": "x"}, "h1.1": {"main": "x", "other": 2}}, "de": {"a": [1, 2.5]}}',
                     '\ufeff{}', '{"en": '):
            self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark', 'sec-intro']], files={**self.FILES, name: text})
        self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark']],
                  files={k: v.replace('\n', '\r\n') for k, v in self.FILES.items()})

    def test_what_is_left_to_python(self):
        files = {**self.FILES, 'docs/paper/paper.md': '---\ntitle: [a, b]\n---\n\n# A\n'}
        self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark']],
                  files=files, handed=True)


class RustWritingPacks(RustWriting):
    """`octavo writing`: packs in layers, for a manuscript and a line, checked, counted, from a version in git."""

    CORE = ('---\ntitle: Core\nstage: draft\n---\n\nRead these.\n\n## Be clear\nId: clear\nRule: be clear\n'
            'Flag: `(?i)\\bvery\\b`\nFlag: (?<!not )really\n検出: とても(?!も)\nGood: a clear one\nBad: "a very long one"\n'
            'Bad:\n- it is unclear\n> とても長い\n\n## Count them\nCount: \\b[A-Z]\\w+ly\\b per sentence > 1\nCount: `、` per paragraph >= 3\n'
            'Count: (?P<w>\\bthe\\b) per section ≥ 2\nCount: nonsense\nScope: paragraph\nStage: both\n\n## Late rule ##\nStage: revise\nRule: later\n\n'
            '## Look up\nStage: lookup\nFlag: [ぁ-ん]{2}Tokyo|\\bdata is\\b\nAlias: older, Other Name\n\n## Never read\nStage: lookup\n\n'
            '## Twice\nId: clear\n\n## Twice\n\n## Twice\nReplaces: core#gone; core#twice\nStage: odd\nScope: odd\nSection: nowhere\n\n'
            '```\n## Not an entry\nFlag: x\n```\n\n## ① 仮説 の 節\nSection: results, theory\nScope: last-sentence\nFlag: \\w+²\nGood: x² here\n\n'
            '## Broken\nFlag: (unclosed\nFlag: [a\nFlag: *x\nFlag: (?<=a|bc)d\nFlag: \\p{L}\nCount: a{3,1} per section > 1\n')
    CHILD = ('---\ntitle: 子\nlang: en\nsection: [introduction, own-part]\n---\n\n## Clearer\nReplaces: base/core#clear\nRule: x\nFlag: \\bclear\\b\n'
             'Good: be clear\n\n## Off here\nFlag: \\btext\\b\n')
    PHRASES = ('---\ntitle: Frames\nsection: introduction\n---\n\n## Opening\nWhen: first\n場面: 初め\nContains: it\n- Open: We show 〈X〉.\n'
               '* so we go\n\n## Second\nRepeat: yes\n\n## 終わり\nId: end\nAlias: the end\n- おわりに\n')
    HOME = {'.config/octavo/writing/base/pack.md': '---\ntitle: Base pack\nsections: own-part\n---\n\nFor all.\nStill.\n\nMore.\n',
            '.config/octavo/writing/base/rules/core.md': CORE, '.config/octavo/writing/base/rules/README.md': '## No\n',
            '.config/octavo/writing/base/phrases/frames.md': PHRASES,
            '.config/octavo/writing/base/phrases/ja.md': '---\nlang: ja\n---\n\n## 日本語\n',
            '.config/octavo/writing/.hidden/pack.md': '', '.config/octavo/writing/nopack/x.md': 'x'}
    FILES = {'notes/writing/child/pack.md': '---\nextends: base, missing\nsections: [design-2, own part]\n---\n',
             'notes/writing/child/rules/intro.md': CHILD,
             'notes/writing/child/rules/slides.md': '---\napplies: [slides, poster]\nsection: unheard\n---\n\n## S\nFlag: a\n',
             'notes/writing/child/rules/empty.md': 'No entries, only text.\n',
             'notes/writing/child/rules/results.md': '---\nsection: results\n---\nJust text for results.\n',
             'writing/rules/loose.md': '## Loose\n規則: ゆるい\nFlag: \\bin fact\\b\n', 'writing/child/phrases/more.md': '## More\n- and more\n',
             'docs/paper/paper.md': (
                 '---\ntitle: P\noutputs: [pdf, slides]\n---\n\nThe text is very, very long; the data is here.\n\n# Introduction\n\n'
                 '<!-- para: base/frames#opening + second | A claim -->\nIt is really clear. Not not really. In fact so.\n\n'
                 '<!-- very\nvery --> a very late one\n\nSee `very` and [very](very.md) {{very}} [@very; -@really] @very {.very} but '
                 + 'padding words ' * 9 + 'then very at the end of a long line of text ' + 'and on ' * 12 + '\n\n```\nvery\n```\n\n$$\nvery\n$$\n\n$$ very $$\n\n'
                 '# Adding Capacity {#sec-results}\n\nx² とてもTokyo。ですTokyo。\n\n## Odd heading\n\nThe text.\n\n# Design Two {#sec-design-2}\n\nThe data is.\n\n# Ünknown words\n\n<!-- para: nosuch -->\nHere.\n'),
             'docs/paper/appendix.md': '# More\n\nA very late appendix, really.\n',
             'docs/talk/talk.md': '---\noutputs: [slides]\nwriting: [child, nothing]\nwriting_off: child/intro#off-here\n---\n\n# A\n\nIn fact.\n',
             'docs/study/study.md': '---\nsessions: true\nlang: ja\nwriting: []\n---\n\n# 一\n\nとても。\n'}
    CONFIG = 'writing_off = ["core#count-them", "nothing/here", "ja", "frames#the-end"]\n'
    W = ['writing']

    def test_the_lists(self):
        w, of = self.W, [*self.W, '--for', 'paper']
        for lang in ('en', 'ja'):
            self.play([w, [*w, '--json'], of, [*of, '--json'], [*of, '--all'], [*of, '--section', 'results'], [*of, '--section', 'own-part', '--json'],
                       [*of, '--section', 'nope'], [*of, '--section-only'], [*of, '--section-only', '--section=introduction'],
                       [*w, '--for', 'talk'], [*w, '--for', 'study', '--json'], [*w, '--for', 'zzz'], [*w, '--for', 'study-1'], [*w, '--section', 'theory'],
                       [*w, '--print'], [*w, '--docx', 'x', '--line', '0']], lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
            self.play([w, [*w, '--json'], [*w, '--check'], [*w, '--for', 'paper'], [*w, '--for', 'paper', '--print']], lang)      # no packs at all

    def test_what_the_ai_reads(self):
        of = [*self.W, '--for', 'paper', '--print']
        at = [*self.W, '--file', self.PAPER, '--print', '--line']
        for lang in ('en', 'ja'):
            self.play([of, [*of, '--json'], [*of, '--all'], [*of, '--section', 'introduction', '--section-only'], [*at, '6'], [*at, '8'], [*at, '11'],
                       [*at, '11', '--json'], [*at, '11', '--kind', 'frames#end'], [*at, '45', '--section-only'], [*at, '49', '--json'],
                       [*at, '53'], [*at, '56'], [*at, '56', '--json'], [*at, '999'], [*at, '4', '--all'],
                       [*self.W, '--file', 'docs/paper/appendix.md', '--line', '3', '--json'], ('docs', [*self.W, '-c', '..', '--file', 'paper/../paper/paper.md', '--line', '9']),
                       [*of, '--kind', 'base/frames#opening, frames#second', '--kind', 'frames#the-end;frames#opning nothing', '--kind', 'ja#日本語'],
                       [*of, '--kind', 'zzz'], [*of, '--kind', ' '], [*self.W, '--file', 'README.md'], [*self.W, '--file', '<root>/docs/talk/talk.md']],
                      lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
        self.assertIn('Rule: x', self.last[0][6][2])

    def test_check_flags(self):
        f = [*self.W, '--flags']
        for lang in ('en', 'ja'):
            self.play([[*self.W, '--check'], [*self.W, '--check', '--json'], [*f, '--for', 'paper'], [*f, '--for', 'paper', '--json'],
                       [*f, '--file', 'docs/paper/appendix.md'], [*f, '--file', self.PAPER, '--json'], [*f, '--file', self.PAPER, '--for', 'talk'],
                       [*f, '--for', 'talk'], f, ['check'], ['check', '--json'],
                       [*self.W, '--check', '--pack-dir', '../home/.config/octavo/writing'], ('notes', [*self.W, '--check', '--pack-dir', 'writing/child/', '--json']),
                       [*self.W, '--check', '--pack-dir', 'none', '--pack-dir=./notes/writing', '--pack-dir', '../home/.config/octavo/writing/base'],
                       ('notes/writing/child', [*self.W, '--check', '--pack-dir', '.']), [*self.W, '--pack-dir', 'x']],
                      lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
        self.assertIn('look-behind requires fixed-width pattern', self.last[0][0][2])
        # only what is worth a note, and CRLF
        good = {'notes/writing/rules/a.md': '## One\r\nFlag: one\r\nGood: this one\r\nBad: one\r\n', self.PAPER: '# A\r\n\r\nThis one.\r\n'}
        self.play([[*self.W, '--check'], [*self.W, '--check', '--json'], [*f, '--for', 'paper']], files=good)

    def test_versions(self):
        home = '../home/.config/octavo/writing'
        name = '.config/octavo/writing/base/rules/core.md'
        edit = lambda root: self.put('base/rules/core.md', '## Now\nFlag: now\n')(root / home)
        later = [self.commit(at=home), self.sh('tag', 'base@v1', at=home), self.sh('tag', 'v0', at=home), edit,
                 lambda root: self.put('base/rules/deep/x.md', 'no part')(root / home), self.sh('add', '-A', at=home),
                 self.sh('commit', '-q', '-m', 'two', at=home), self.sh('tag', 'base@v10', at=home), self.sh('tag', 'base@v2', at=home)]
        all_ = [self.W, [*self.W, '--json'], [*self.W, '--for', 'paper'], [*self.W, '--for', 'paper', '--json'],
                [*self.W, '--for', 'paper', '--print'], [*self.W, '--for', 'paper', '--flags'], ['revise', 'paper', '--json'],
                ['check'], [*self.W, '--check']]
        for lang, pins in (('en', '"base@v1", "child"'), ('ja', '"child", "base@v0"'), ('en', '"base@v9", "nope@v1"'), ('ja', '"base@v1", "base@v2"')):
            self.play([*later, *all_], lang, files=self.FILES, home=self.HOME, config=f'writing = [{pins}]\n')
        self.assertTrue(any('.cache/octavo/writing/base-' in n for n in self.last[1]))
        # a version asked for by a pack, and a pack with its own repository
        files = {**self.FILES, 'notes/writing/child/pack.md': '---\nextends: base@v1\n---\n'}
        own = [self.commit(at='notes/writing/child'), self.sh('tag', 'v3', at='notes/writing/child')]
        self.play([*later, *own, *all_], files=files, home=self.HOME, config='writing = ["child@v3"]\n')
        self.play([*later, *all_], files=files, home=self.HOME)
        self.play(all_, files=files, home=self.HOME, tools=(), config='writing = ["base@v1"]\n')      # no git
        self.play(all_, files=files, home=self.HOME, config='writing = ["base@v1"]\n')                # no repository
        self.assertEqual(self.HOME[name], self.CORE)

    def test_harvest_with_a_coauthors_docx(self):
        docx = RustReview.docx(RustReview.BODY, RustReview.COMMENTS)
        files = {**self.FILES, 'back 返.docx': docx, 'bad.docx': 'not a zip'}
        h = [*self.W, '--harvest', 'HEAD', '--docx']
        for lang in ('en', 'ja'):
            self.play([self.commit(), self.swap(self.PAPER, 'It is really clear', 'It is clear'), [*h, 'back 返.docx'], [*h, './back 返.docx', '--json'],
                       [*h, 'bad.docx'], [*h, 'none.docx'], lambda root: [p.unlink() for p in root.glob('*.docx')]], lang, files=files, home=self.HOME)
        self.assertIn('田中', self.last[0][0][2])

    def test_harvest(self):
        h = [*self.W, '--harvest']
        text = '# A\n\nOne is here.\nTwo is there.\nThree.\n\nSame   line.\n\nFour goes.\nFive.\n\n| a |\n'
        new = '# B\n\nOne was here.\nTwo was there.\nThree.\n\nSame line.\n\nFour went, and five.\n\n| b |\nSix.\n'
        for lang in ('en', 'ja'):
            self.play([[*h, 'HEAD'], self.commit(), [*h, 'HEAD'], self.put(self.PAPER, new), self.put('docs/new/new.md', '# N\n\nx\n'),
                       self.put('docs/日本/日本.md', '# い\n\n直した文。\n'), [*h, 'HEAD'], [*h, 'HEAD', '--json'], [*h, 'HEAD', '--for', 'paper'],
                       [*h, 'HEAD', '--for', 'nothing'], [*h, 'nosuch'], [*h, 'nosuch', '--json']],
                      lang, files={self.PAPER: text, 'docs/日本/日本.md': '# い\n\n前の文。\n'})
            self.play([[*h, 'HEAD']], lang, tools=())
        self.assertEqual(self.last[0][0][1], 2)
        self.play([[*h, 'HEAD', '--docx', 'x.docx']])

    def test_patterns_left_to_python(self):
        for flag in ('(?x) a b', r'(\w)(?(1)a|b)', '[[a]', r'\N{DASH}'):
            self.play([[*self.W, '--check']], files={'notes/writing/rules/a.md': f'## One\nFlag: {flag}\n'}, handed=True)
        self.play([[*self.W, '--section', '']], handed=True)


class RustRevise(RustWriting):
    """`octavo revise`: what is found, what is recorded, and what the AI is given."""

    RULES = {'notes/writing/rules/r.md': (
        '## Very\nFlag: (?i)\\bvery\\b\n\n## First\nScope: first-sentence\nFlag: \\bThis\\b\n\n## Last\nScope: last-sentence\nFlag: [。.]$|\\bend\\b\n\n'
        '## Words\nCount: \\bthe\\b per sentence > 1\nCount: 、 per paragraph > 2\nCount: (?i)however per section >= 2\n\n## Look\nStage: lookup\nFlag: \\bdata is\\b\n\n'
        '## Section wide\nScope: section\nSection: introduction\nStage: revise\n\n## All of it\nScope: document\n\n## Off\nFlag: a\n'
        + ''.join(f'\n## Rule {i}\nRule: number {i}\nId: r{i}\n' for i in range(9)) + '\n## Broken\nFlag: (a\n'),
        'notes/writing/phrases/p.md': '## Kind\n- We find that 〈X〉\n\n## Other\n',
        'notes/writing/terms.csv': '\ufeffen,ja, Variants \nlegislator,議員,"lawmaker; MP"\nturnout,投票率,voter turnout|turn-out\nlast,,,\n議席,議席,席 / 議席数\n'}
    LONG = 'This sentence goes ' + 'on and on ' * 20 + 'to its end.'
    PAPER_TEXT = (
        '---\ntitle: P\noutputs: [pdf]\n---\n\nThis is very short. However, however. The turnout was low; the voter turnout of the MP.\n\n# Introduction {#sec-intro}\n\n'
        '<!-- para: p#kind | We say it -->\nWe find that A, 12.5% of it. We find that B. However, the\nlawmaker said the RDD holds.\nThe data is here.\n\n'
        '<!-- para: p#nokind -->\n<!-- ask: which? -->\n\nThe regression discontinuity design (RDD) is used. The RDDs too. The end\n\n' + LONG + '\n\n'
        '- The list item, very long\n- another one\n\n> The quoted\n> words. End.\n\n| a | very |\n\n![very](x.png)\n\n```\nvery\n```\n\n'
        '# 結果\n\nそう言える。また言える。まだ言える。これも言える。\n\nまた、一つ、二つ、三つ。\n\nまた、次。席が増えた。\n\nまた、最後。GDP（国内総生産）と`very`。\n' + '長' * 101 + '。\n\n'
        '$x = very$ and [very](very) {.very}\n')
    FILES = {**RULES, 'docs/paper/paper.md': PAPER_TEXT, 'docs/paper/appendix.md': '# More\n\nA very late GDP.\n\nNothing.\n',
             'docs/paper/paper.ja.md': '# 序論 {#sec-intro}\n\n文。\n\n# 別\n\n議員。\n', 'docs/bare/bare.md': '# A\n\nPlain.\n', 'docs/empty/empty.md': ''}
    CONFIG = 'writing_off = ["r#off"]\n'
    R = ['revise', 'paper']

    def test_the_list_and_the_passes(self):
        r = self.R
        for lang in ('en', 'ja'):
            self.play([[*r, '--json'], r, r, [*r, '--json'], [*r, '--no-record', '--lines', '9-20'], [*r, '--section', 'introduction', '--json'],
                       [*r, '--file', 'docs/paper/appendix.md'], [*r, '--file', './docs/paper/none.md', '--no-record'], [*r, '--print', '--no-record'],
                       self.swap(self.PAPER, 'very short', 'short'), self.swap(self.PAPER, 'まだ言える', 'まだ言う'), [*r, '--print'], [*r, '--print', '--json', '--all'],
                       [*r, '--print', '--pass', '2', '--no-record'], [*r, '--print', '--pass', '9'], [*r, '--print', '--pass', '0'], r, [*r, '--all'],
                       self.swap(self.PAPER, 'lawmaker', 'legislator'), r,
                       self.swap(self.PAPER, 'The data is', 'The data are'), r, r,
                       ['writing', '--stats'], ['writing', '--stats', '--json'], ['writing', '--stats', '--for', 'bare'], ['writing', '--stats', '--for', 'x'],
                       ['revise', 'paper.ja'], ['revise', 'paper.ja', '--json'], ['revise', 'bare'], ['revise', 'bare', '--print'], ['revise', 'empty'],
                       ['revise', 'empty', '--print'], ['revise', 'nothing'], [*r, '--section', 'nope'], [*r, '--lines', 'abc'], [*r, '--lines', '5-', '--json'],
                       ['writing', '--stats']], lang, files=self.FILES, config=self.CONFIG)
            rules = {f['rule'] for f in json.loads(self.last[0][0][2])['findings']}
            for rule in ('local/r#very', 'local/r#words', 'local/r#look', 'octavo/long-sentence', 'octavo/repeated-ending', 'octavo/repeated-opening',
                         'octavo/abbreviation', 'octavo/term-variant', 'outline/unknown-kind', 'outline/repeated-frame', 'ask', 'lint/percent', 'lint/wrapped'):
                self.assertIn(rule, rules)

    def test_decisions(self):
        # the keys are the same in both languages but where a note is part of them
        self.play([[*self.R, '--json']], files=self.FILES, config=self.CONFIG)
        keys = [(f['rule'], f['key']) for f in json.loads(self.last[0][0][2])['findings']]
        one = next(k for r, k in keys if r == 'local/r#very')
        two = [k for r, k in keys if r == 'local/r#last'][:2]
        shared = next(k for _, k in keys if sum(x.startswith(k[:1]) for _, x in keys) > 1)[:1]
        r = self.R
        v = [*r, '--verdict', 'local/r#r1', '11', 'fine']
        self.play([[*r, '--fine', one[:7]], r, [*r, '--fine', *two, '--json'], [*r, '--fine', one, 'zzz'], [*r, '--fine', shared], r, [*r, '--all'],
                   v, [*v, '--note', 'too long, "said" the AI'], [*r, '--verdict', 'x', '12', 'fixed', '--json'], [*r, '--verdict', 'x', '1', 'fine'],
                   [*r, '--verdict', 'x', 'y', 'fine'], [*r, '--verdict', 'x', '11', 'good'], [*r, '--verdict', 'x', '3', 'fine', '--file', 'docs/paper/appendix.md'],
                   [*r, '--fine', two[0], '--verdict', 'x', '9999', 'fine'], [*r, '--print'], [*r, '--print', '--all', '--lines', '9-30'],
                   self.swap(self.PAPER, 'We find that A', 'We find that C'), r, r, ['writing', '--stats'], [*r, '--json']],
                  files=self.FILES, config=self.CONFIG)
        self.assertIn('Already judged fine', self.last[0][15][2])

    def test_each_reads_the_others_record(self):
        """A record Python wrote goes on in Rust, and the other way."""
        files = {**self.FILES, 'docs/paper/paper.ja.md': '# 序論 {#sec-intro}\n\nとても。\n'}
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = {**os.environ, 'OCTAVO_LANG': 'en', 'HOME': str(d), 'XDG_CONFIG_HOME': str(d), 'XDG_CACHE_HOME': str(d), 'OCTAVO_PYTHON_CLI': '/nowhere'}
        heads = {'p': [sys.executable, str(ROOT / 'bin' / 'octavo')], 'r': [str(self.exe)]}
        ends = {}
        for order in ('pppp', 'rrrr', 'prpr', 'rprp'):
            root = d / order
            self.project(root, {}, config=self.CONFIG, files=files)
            for k, who in enumerate(order):
                if k == 2:
                    self.swap(self.PAPER, 'The data is', 'The data are')(root)
                args = ['revise', 'paper', '--verdict', 'x', '11', 'fine'] if k == 1 else ['revise', 'paper.ja' if k == 3 else 'paper']
                out = subprocess.run(heads[who] + args, cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
                self.assertEqual(out.returncode, 0, out.stderr)
            ends[order] = re.sub(r'T\d\d:\d\d:\d\d', '', (root / 'docs/paper/revise.json').read_text(encoding='utf-8'))
        self.assertEqual(len(set(ends.values())), 1, list(ends))

    def test_other_records_and_settings(self):
        name = 'docs/paper/revise.json'
        for text in ('', '{}', '{"paper": {}, "other": {"x": [1.50, null, "é"]}}', '{"paper": {"passes": [], "verdicts": {"k": {"verdict": "fine", "check": "ai", "para": "p"}}}}', '{"pa'):
            self.play([self.R, ['writing', '--stats']], files={**self.FILES, name: text}, config=self.CONFIG)
        self.play([self.R], files={**self.FILES, name: '[]'}, handed=True)
        self.play([self.R, [*self.R, '--print']], files={k: v.replace('\n', '\r\n') for k, v in self.FILES.items()},
                  config='revise_sentence_words = 5\nrevise_sentence_chars = 0\n')

    def test_what_is_left_to_python(self):
        for args in ([*self.R, '--fine', ''],):
            self.play([args], files=self.FILES, handed=True)
        self.play([self.R], files={**self.FILES, 'notes/writing/rules/z.md': '## Z\nCount: a* per sentence > 1\n'}, handed=True)


class Messages(unittest.TestCase):
    def test_no_english_source_is_translated_twice(self):
        # a dict keeps the last of two equal keys silently; the earlier Japanese never shows
        import ast
        import collections
        tree = ast.parse((ROOT / 'octavo' / 'lang_ja.py').read_text(encoding='utf-8'))
        twice = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Dict):
                keys = [k.value for k in node.keys if isinstance(k, ast.Constant)]
                twice += [k for k, n in collections.Counter(keys).items() if n > 1]
        self.assertEqual(twice, [])

    """画面に出す文字列。**原文は英語**で、日本語は lang_ja.py の対訳表。

    言語は OCTAVO_LANG、なければロケール（LC_ALL / LC_MESSAGES / LANG）。
    訳がなければ英語のまま出て落ちないので、**抜けは誰にも知らされない**。
    それを数えるのがこのクラス。
    """
    SRC = sorted(list((ROOT / 'octavo').glob('*.py'))
                 + list((ROOT / 'octavo' / 'backends').glob('*.py')))

    def used(self) -> set:
        """コードの中の `t('…')` / `tag('…')` の原文。

        構文木から拾う。引用符の種類や行またぎの連結、文字列の中の引用符を
        正規表現で追うと必ず取りこぼすため。
        """
        out: set = set()
        for f in self.SRC:
            if f.name in ('lang_ja.py', 'i18n.py'):
                continue
            tree = ast.parse(f.read_text(encoding='utf-8'))
            for node in ast.walk(tree):
                if not isinstance(node, ast.Call) or not node.args:
                    continue
                name = getattr(node.func, 'id', None)
                first = node.args[0]
                if not isinstance(first, ast.Constant) or not isinstance(first.value, str):
                    continue
                if name == 't':
                    out.add(first.value)
                elif name == 'tag':
                    out.add(f'[{first.value}]')
        # 表から引いて t() に渡すもの（呼び出しの形では見えない）
        from octavo import cli, doctor
        for table in (doctor.NEED_LABELS, doctor.HINTS, doctor.HINTS_MACOS, doctor.LABELS):
            out |= set(table.values())
        out |= {why for _cmd, why in cli.USAGE_LINES}
        from octavo import confedit
        out |= {k.label for k in confedit.KNOBS} | set(confedit.SECTIONS.values())
        from octavo import selftest
        out |= {label for checks in selftest.CHECKS.values() for label, _ in checks}
        from octavo import backends as be
        out |= {b.label for b in be.REGISTRY.values()}
        from octavo import review
        out |= set(review.WARNING_LINES)
        # checkbib の指摘: bib.problems() の (key, 指摘, 詳細) の真ん中
        src = (ROOT / 'octavo' / 'bib.py').read_text(encoding='utf-8')
        fn = next(n for n in ast.walk(ast.parse(src))
                  if isinstance(n, ast.FunctionDef) and n.name == 'problems')
        out |= {n.elts[1].value for n in ast.walk(fn)
                if isinstance(n, ast.Tuple) and len(n.elts) == 3
                and isinstance(n.elts[0], ast.Name) and isinstance(n.elts[1], ast.Constant)}
        return out

    def test_language_comes_from_the_environment(self):
        from octavo import i18n
        cases = {('en_US.UTF-8', None): 'en', ('ja_JP.UTF-8', None): 'ja',
                 ('en_US.UTF-8', 'ja'): 'ja', ('ja_JP.UTF-8', 'en'): 'en',
                 ('C', None): 'en'}
        for (loc, explicit), want in cases.items():
            env = {'LANG': loc}
            env['OCTAVO_LANG'] = explicit if explicit else ''
            with unittest.mock.patch.dict(os.environ, env, clear=False):
                if not explicit:
                    os.environ.pop('OCTAVO_LANG', None)
                os.environ.pop('LC_ALL', None)
                os.environ.pop('LC_MESSAGES', None)
                self.assertEqual(i18n.language(), want, (loc, explicit))

    def test_every_message_has_a_japanese_translation(self):
        from octavo.lang_ja import MESSAGES
        used = self.used()
        self.assertGreater(len(used), 200, 't() がほとんど見つかっていない')
        self.assertEqual(used - set(MESSAGES), set(), '日本語訳がない文字列')

    def test_no_unused_translations(self):
        from octavo.lang_ja import MESSAGES
        self.assertEqual(set(MESSAGES) - self.used(), set(), '使われていない訳')

    def test_slots_match_between_the_two_languages(self):
        """`{name}` の名前が原文と訳で食い違うと、訳のほうだけ穴が空く。"""
        from octavo.lang_ja import MESSAGES
        from octavo.i18n import _PLURAL, _SLOT
        def names(s):
            return set(_SLOT.findall(s)) | {m[0] for m in _PLURAL.findall(s)}
        for en, ja in MESSAGES.items():
            # 単複の形 `{n|file|files}` は英語にしかなく、訳は `{n}` で書くので、
            # 「片方で使う名前が、もう片方でも（どちらかの形で）使われている」を見る
            self.assertLessEqual(set(_SLOT.findall(en)), names(ja), f'訳で穴が空く: {en!r}')
            self.assertLessEqual(set(_SLOT.findall(ja)), names(en), f'訳だけの名前: {en!r}')

    def test_plural_forms(self):
        from octavo import i18n
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            self.assertEqual(i18n.t('made {n} {n|file|files}', n=1), 'made 1 file')
            self.assertEqual(i18n.t('made {n} {n|file|files}', n=0), 'made 0 files')
            self.assertEqual(i18n.t('made {n} {n|file|files}', n='1,523'), 'made 1,523 files')
            self.assertEqual(i18n.t('{n|the one is|all # are} fine', n=1), 'the one is fine')
            self.assertEqual(i18n.t('{n|the one is|all # are} fine', n=3), 'all 3 are fine')
            # 数でないもの（名前の並び）は複数として扱う
            self.assertEqual(i18n.t('{n|is|are}', n='a, b'), 'are')
            # {{…}} は差し込みでも単複でもない
            self.assertEqual(i18n.t('{{a|b|c}} {n}', n=1), '{{a|b|c}} 1')
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'ja'}):
            self.assertEqual(i18n.t('made {n} {n|file|files}', n=1), '1 ファイル作った')

    def test_every_plural_form_is_in_english_only(self):
        """日本語の訳に単複の形を書いても意味がない（書いたら書き間違い）。"""
        from octavo.lang_ja import MESSAGES
        from octavo.i18n import _PLURAL
        self.assertEqual([ja for ja in MESSAGES.values() if _PLURAL.search(ja)], [])

    def test_a_missing_translation_falls_back_to_english(self):
        from octavo import i18n
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'ja'}):
            self.assertEqual(i18n.t('no such message, surely'),
                             'no such message, surely')

    def test_braces_that_are_not_slots_are_left_alone(self):
        """`{{n_obs}}` や `\\label{}` を壊さないこと（str.format を使わない理由）。"""
        from octavo import i18n
        self.assertEqual(i18n.t('{{n_obs}} and {x}', x='1'), '{{n_obs}} and 1')
        self.assertEqual(i18n.t('\\label{} {x}', x='2'), '\\label{} 2')

    def test_the_japanese_output_really_is_japanese(self):
        from octavo import i18n
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'ja'}):
            self.assertEqual(i18n.tag('figure'), '[図]')
            self.assertIn('組版', i18n.t('failed:') + i18n.tag('typeset'))


# =====================================================================
class PdfViewer(unittest.TestCase):
    """The PDF viewer (webview code, PDFium, a font for Japanese): what the .vsix must carry, and where it comes from.
    That it draws is checked in VS Code by tools/vscode_test.py."""

    EXT = ROOT / 'vscode-extension'

    def test_pdfium_is_pinned_and_its_licences_are_for_that_release(self):
        pin = json.loads((self.EXT / 'scripts' / 'pdfium.json').read_text(encoding='utf-8'))
        self.assertRegex(pin['release'], r'^\w+$')
        self.assertRegex(pin['sha256'], r'^[0-9a-f]{64}$')
        self.assertIn('pdfium.json', (self.EXT / 'scripts' / 'fetch-pdfium.mjs').read_text(encoding='utf-8'))
        licences = (self.EXT / 'third_party' / 'pdfium' / 'LICENSES.md').read_text(encoding='utf-8')
        self.assertIn(f'release {pin["release"]},', licences)          # renewed with the release

    def test_the_vsix_carries_the_viewer_with_its_licences(self):
        pkg = json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))
        self.assertIn('fetch-pdfium.mjs', pkg['scripts']['assets'])
        ignore = (self.EXT / '.vscodeignore').read_text(encoding='utf-8')
        self.assertNotRegex(ignore, r'(?m)^media/(\*\*|pdfium|fonts)')
        self.assertIn('SIL OPEN FONT LICENSE', (self.EXT / 'media' / 'fonts' / 'OFL.txt').read_text(encoding='utf-8').upper())
        self.assertIn('Refolio', (self.EXT / 'media' / 'preview.js').read_text(encoding='utf-8')[:400])      # its origin

    def test_the_extension_and_the_page_know_the_same_messages(self):
        page = (self.EXT / 'media' / 'preview.js').read_text(encoding='utf-8')
        known = set(re.findall(r"m\.type === '(\w+)'", page))
        sent = set()
        for name in ('preview.ts', 'viewerControls.ts', 'pdfView.ts'):
            text = (self.EXT / 'src' / name).read_text(encoding='utf-8')
            sent |= set(re.findall(r"(?:post|send|postMessage)\(\{ type: '(\w+)'", text))
        self.assertGreater(len(sent), 8)
        self.assertEqual(sent - known, set())


def _node_reads_typescript() -> bool:
    node = shutil.which('node')
    if not node:
        return False
    src = (ROOT / 'vscode-extension' / 'src' / 'qmdStructure.ts').as_uri()
    r = subprocess.run([node, '--no-warnings', '--experimental-strip-types', '--input-type=module', '-e',
                        f'import * as q from {json.dumps(src)}; console.log(typeof q.blocksOf)'],
                       capture_output=True, text=True, encoding='utf-8')
    return r.returncode == 0 and r.stdout.strip() == 'function'


class QmdStructure(unittest.TestCase):
    """拡張機能の qmdStructure.ts（.qmd の目次・折りたたみ・セルの補完・セルを足すが使う行の読み方）を、
    node で TypeScript のまま実行して確かめる。"""

    SRC = ROOT / 'vscode-extension' / 'src' / 'qmdStructure.ts'

    @classmethod
    def setUpClass(cls):
        if not _node_reads_typescript():
            raise unittest.SkipTest('node 22.6+ (TypeScript without compiling) is not here')

    def call(self, fn: str, *args):
        script = (f'import * as q from {json.dumps(self.SRC.as_uri())};\n'
                  f'const args = JSON.parse(process.argv[1]);\n'
                  f'console.log(JSON.stringify(q[{json.dumps(fn)}](...args)));')
        r = subprocess.run([shutil.which('node'), '--no-warnings', '--experimental-strip-types',
                            '--input-type=module', '-e', script, json.dumps(args)],
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)

    DOC = ['---', 'title: x', '# not a heading', '---', '# Data {#sec-data}', '',
           '```{r setup, include=FALSE}', '# a comment, not a heading', '```', '',
           '## Model', '```{python}', '#| label: fig-z', 'x = 1', '```', 'Text.', '',
           '````', '```{r}', '````', '# End', '```{r, label="last"}', 'y', '```']

    def test_blocks_labels_and_fences(self):
        got = self.call('blocksOf', self.DOC)
        self.assertEqual([(b['open'], b['close'], b['lang'], b['label']) for b in got],
                         [(6, 8, 'r', 'setup'), (11, 14, 'python', 'fig-z'), (17, 19, None, None),
                          (21, 23, 'r', 'last')])

    def test_headings_skip_code_and_front_matter(self):
        got = self.call('headingsOf', self.DOC)
        self.assertEqual([(h['line'], h['level'], h['text']) for h in got],
                         [(4, 1, 'Data'), (10, 2, 'Model'), (20, 1, 'End')])

    def test_folds(self):
        self.assertEqual(self.call('foldsOf', self.DOC),
                         [[0, 3], [6, 8], [11, 14], [17, 19], [21, 23], [4, 19], [10, 19], [20, 23]])

    def test_embedded_text_keeps_the_lines(self):
        r = self.call('embeddedText', self.DOC, 'r').split('\n')
        # R は検査を止める印で囲む（注意が「問題」パネルに残るため）。行はずれない
        self.assertEqual((r[0], r[len(self.DOC):]), ('# nolint start', ['# nolint end']))
        self.assertEqual([i for i, x in enumerate(r) if x and 'nolint' not in x], [7, 22])     # セルの中の行だけ、同じ行に
        py = self.call('embeddedText', self.DOC, 'python').split('\n')
        self.assertEqual(py[12:14], ['#| label: fig-z', 'x = 1'])

    def test_new_cell_language_and_place(self):
        self.assertEqual(self.call('cellLanguage', self.DOC), 'r')
        self.assertEqual(self.call('cellLanguage', ['```{python}', '```']), 'python')
        self.assertEqual(self.call('cellLanguage', ['text']), 'r')
        ins = lambda lines, at: self.call('cellInsertion', lines, at, 'r')
        # セルの中: そのセルのあと。文書の終わりなら行の終わりに足す
        self.assertEqual(ins(['a', '```{r}', 'x', '```'], 2),
                         {'line': 3, 'atEnd': True, 'text': '\n\n```{r}\n\n```', 'cursor': 6})
        # 文の行: 次の行に、前後に空行を挟んで
        self.assertEqual(ins(['para', 'next'], 0),
                         {'line': 1, 'atEnd': False, 'text': '\n```{r}\n\n```\n\n', 'cursor': 3})
        # 空行: その行に
        self.assertEqual(ins(['para', '', 'next'], 1),
                         {'line': 1, 'atEnd': False, 'text': '\n```{r}\n\n```\n', 'cursor': 3})
        self.assertEqual(ins([''], 0), {'line': 0, 'atEnd': False, 'text': '```{r}\n\n```\n', 'cursor': 1})


class VSCodeExtensionL10n(unittest.TestCase):
    """拡張の表示文字列が英語で書かれ、日本語訳が揃っていること。

    ここを Python 側のテストで見張るのは、リポジトリに JS のテスト基盤が
    ないため。tsc は「訳がない」を見つけてくれない（実行時に原文のまま
    出るだけ）ので、機械で数えられるこれだけは数えておく。
    """
    EXT = ROOT / 'vscode-extension'

    def manifest(self) -> str:
        return (self.EXT / 'package.json').read_text(encoding='utf-8')

    def nls(self, name: str) -> dict:
        return json.loads((self.EXT / name).read_text(encoding='utf-8'))

    def test_manifest_keys_resolve_in_both_languages(self):
        used = set(re.findall(r'%([\w.]+)%', self.manifest()))
        self.assertTrue(used, '%key% が1つもない')
        en, ja = self.nls('package.nls.json'), self.nls('package.nls.ja.json')
        self.assertEqual(used - set(en), set(), 'package.nls.json にないキー')
        self.assertEqual(used - set(ja), set(), 'package.nls.ja.json にないキー')
        self.assertEqual(set(en), set(ja), '英語と日本語でキーが違う')
        self.assertEqual(set(en) - used, set(), '使われていないキー')

    def test_marketplace_listing_is_complete(self):
        """Marketplace に出すのに要るものが揃っていること。

        LICENSE は vsce が拡張のフォルダの中にしか探さないので、ルートの
        コピーを置いている。コピーが食い違わないよう中身まで比べる。
        """
        m = json.loads(self.manifest())
        self.assertNotIn('private', m, '"private": true だと vsce publish が断る')
        icon = self.EXT / m['icon']
        self.assertEqual(icon.suffix, '.png', 'Marketplace のアイコンは PNG でないと通らない')
        self.assertEqual(icon.read_bytes()[:8], b'\x89PNG\r\n\x1a\n')
        self.assertEqual((self.EXT / 'LICENSE').read_text(encoding='utf-8'),
                         (ROOT / 'LICENSE').read_text(encoding='utf-8'),
                         'vscode-extension/LICENSE をルートの LICENSE からコピーし直す')
        self.assertTrue((self.EXT / 'CHANGELOG.md').is_file())
        # CLI と拡張は同じ版番号で出す（公開のタグ v<版> が両方を指す）
        import octavo
        self.assertEqual(m['version'], octavo.__version__)
        self.assertIn(f"## {m['version']}",
                      (self.EXT / 'CHANGELOG.md').read_text(encoding='utf-8'),
                      'CHANGELOG.md に今の版の節がない')

    def test_manifest_has_no_japanese_left(self):
        """訳に回し忘れた文字列が残っていないこと。

        例外は problemMatcher の正規表現で、これは CLI の**出力**（日本語）を
        拾うためのもの。表示文字列ではない。
        """
        for line in self.manifest().splitlines():
            if '"regexp"' in line:
                continue
            self.assertIsNone(re.search(r'[ぁ-んァ-ヶ一-龠]', line),
                              f'訳に出していない日本語: {line.strip()}')

    def test_every_runtime_string_has_a_japanese_translation(self):
        bundle = self.nls('l10n/bundle.l10n.ja.json')
        found = set()
        for f in sorted((self.EXT / 'src').glob('*.ts')):
            src = f.read_text(encoding='utf-8')
            # 'a' + 'b' のような行またぎの連結を1つの文字列に均す
            src = re.sub(r"'\s*\+\s*'", '', src)
            for lit in re.findall(r"vscode\.l10n\.t\(\s*'((?:[^'\\]|\\.)*)'", src):
                found.add(re.sub(r'\\(.)',
                                 lambda m: {'n': '\n', 't': '\t'}.get(m.group(1), m.group(1)),
                                 lit))
        self.assertTrue(found, 'vscode.l10n.t( が1つもない')
        self.assertEqual(found - set(bundle), set(), '日本語訳がない文字列')
        self.assertEqual(set(bundle) - found, set(), '使われていない訳')

    def test_l10n_folder_is_declared(self):
        pkg = json.loads(self.manifest())
        self.assertEqual(pkg.get('l10n'), './l10n')


# =====================================================================
class PreviewContract(unittest.TestCase):
    """拡張の preview.ts が読む JSON の**キー名**が、CLI の出すものと合うこと。

    拡張側は TypeScript の interface で受けるだけなので、Python 側でキーの
    綴りを変えても tsc は何も言わず、プレビューが黙って動かなくなる。
    ここで両側を突き合わせておく。
    """
    PREVIEW = ROOT / 'vscode-extension' / 'src' / 'preview.ts'

    def test_both_views_have_the_find_widget(self):
        """PDF のプレビューも .qmd の HTML の画面も、Ctrl+F で文字列を探せる（tsc では
        指定が抜けても気づけない）。retainContextWhenHidden が要るので、それも付いていること。"""
        for name in ('preview.ts', 'qmdPreview.ts'):
            text = (ROOT / 'vscode-extension' / 'src' / name).read_text(encoding='utf-8')
            self.assertIn('enableFindWidget: true', text, name)
            self.assertIn('retainContextWhenHidden: true', text, name)

    def test_the_qmd_view_follows_the_cursor_with_one_page_script(self):
        """.qmd の HTML の画面は、カーソルに合わせてスクロールする。ページに足すスクリプトは
        acquireVsCodeApi を1回しか呼べない（2回目は例外）ので、スクロールの記憶と追従は
        1枚にまとめてある。拡張側が送るメッセージの型と、ページ側が受ける型も同じであること。"""
        text = (ROOT / 'vscode-extension' / 'src' / 'qmdPreview.ts').read_text(encoding='utf-8')
        page = text[text.index('const PAGE_SCRIPT'):text.index('export function withPreviewScript')]
        self.assertEqual(page.count('acquireVsCodeApi()'), 1)
        self.assertIn("m.type==='sync'", page)
        self.assertIn("type: 'sync'", text)
        self.assertIn("'previewFollowCursor'", text)          # PDF と同じ設定
        body = page[page.index('`') + 1:page.rindex('`')]
        self.assertNotIn('`', body)                      # String.raw の中に ` や ${ を書かない
        self.assertNotIn('${', body)

    SIDEBAR = ROOT / 'vscode-extension' / 'src' / 'sidebar.ts'

    def fields(self, name: str, src=None) -> set:
        """preview.ts（か src）の `interface X { … }` の項目名。

        1行で書いたものも複数行のものもあるので、`{` から対応する `}` まで
        数えて取る（正規表現だと次の interface まで飲み込む）。
        """
        text = (src or self.PREVIEW).read_text(encoding='utf-8')
        m = re.search(r'(?:export )?interface %s\s*\{' % name, text)
        self.assertIsNotNone(m, f'interface {name} がない')
        depth, i = 1, m.end()
        while depth and i < len(text):
            depth += {'{': 1, '}': -1}.get(text[i], 0)
            i += 1
        body = re.sub(r'//.*', '', text[m.end():i - 1])
        return set(re.findall(r'(\w+)\s*\??\s*:', body))

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=ALL_KINDS)
        self.cfg_path = self.d / 'p' / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cli_json(self, *argv) -> dict:
        from octavo import cli
        import io, contextlib
        args = cli.make_parser().parse_args(list(argv) + ['-c', str(self.cfg_path)])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            args.func(args)
        return json.loads(buf.getvalue().strip().split('\n')[-1])

    def test_documents_json_has_every_field_the_preview_reads(self):
        got = self.cli_json('documents', '--json')
        self.assertEqual(self.fields('DocumentsReport') - set(got), set())
        doc = next(d for d in got['documents'] if d['name'] == '講義')
        self.assertEqual(self.fields('DocInfo') - set(doc), set())
        self.assertEqual(self.fields('Part') - set(doc['parts'][0]), set())

    def test_doctor_json_has_every_field_the_setup_reads(self):
        """拡張の setup.ts は doctor --json を見て「セットアップ」を出すかを決める。"""
        got = doctor.as_json()
        src = ROOT / 'vscode-extension' / 'src' / 'setup.ts'
        self.assertEqual(self.fields('DoctorReport', src) - set(got), set())
        if got['r_editor'] is not None:          # R がない機械では null
            self.assertEqual(self.fields('REditor', src) - set(got['r_editor']), set())
        self.assertEqual(got['version'], octavo.__version__)
        self.assertEqual(set(got['analysis']), set(doctor.ANALYSIS_TOOLS))

    def test_build_json_has_every_field_the_preview_reads(self):
        from octavo import cli
        import io, contextlib
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            cli.print_results_json([build.Result(doc='x', target='typst')])
        got = json.loads(buf.getvalue())
        self.assertEqual(self.fields('BuildReport') - set(got), set())
        self.assertEqual(self.fields('BuildOne') - set(got['results'][0]), set())

    def test_build_and_check_json_have_every_field_the_runs_read(self):
        """runs.ts（サイドバーのビルド・チェックを出力パネルと「問題」欄に出す）が読む項目。"""
        from octavo import cli
        import io, contextlib
        runs = ROOT / 'vscode-extension' / 'src' / 'runs.ts'
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            cli.print_results_json([build.Result(doc='x', target='typst')])
        got = json.loads(buf.getvalue())
        self.assertEqual(self.fields('RunBuildReport', runs) - set(got), set())
        self.assertEqual(self.fields('RunBuildOne', runs) - set(got['results'][0]), set())
        doc = self.cfg_path.parent / 'docs'
        md = next(doc.rglob('*.md')) if doc.is_dir() else next(self.cfg_path.parent.rglob('paper.md'))
        md.write_text(md.read_text(encoding='utf-8') + '\nSee @fig-nowhere.\n', encoding='utf-8')
        got = self.cli_json('check', '--json')
        self.assertEqual(self.fields('CheckReport', runs) - set(got), set())
        self.assertEqual(self.fields('CheckItem', runs) - set(got['items'][0]), set())
        places = [p for i in got['items'] for p in i['places']]
        self.assertTrue(any(p['line'] for p in places), places)
        self.assertEqual(self.fields('CheckPlace', runs) - set(places[0]), set())

    def test_config_json_has_every_field_the_sidebar_reads(self):
        got = self.cli_json('config', '--json')
        self.assertEqual(self.fields('ConfigReport', self.SIDEBAR) - set(got), set())
        self.assertEqual(self.fields('Setting', self.SIDEBAR) - set(got['settings'][0]),
                         set())

    def test_config_set_json_has_what_the_sidebar_reads(self):
        from octavo import cli
        import io, contextlib
        args = cli.make_parser().parse_args(
            ['config', 'set', 'word_limit', 'lots', '--json', '-c', str(self.cfg_path)])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = args.func(args)
        got = json.loads(buf.getvalue())
        self.assertEqual(code, 1)
        self.assertEqual(self.fields('SetReport', self.SIDEBAR) - set(got), set())

    ANALYSIS = ROOT / 'vscode-extension' / 'src' / 'analysis.ts'

    def test_analysis_json_has_every_field_the_extension_reads(self):
        got = self.cli_json('analysis', '--json')
        self.assertEqual(self.fields('AnalysisReport', self.ANALYSIS) - set(got), set())
        self.assertTrue(got['units'])
        self.assertEqual(self.fields('AnalysisUnit', self.ANALYSIS) - set(got['units'][0]),
                         set())

    SCAFFOLD = ROOT / 'vscode-extension' / 'src' / 'scaffold.ts'

    def test_keep_cache_comes_after_the_names(self):
        """argparse は、名前の前に置いたオプションのあとの名前を受け取らない。"""
        self.assertIn("'run', ...names, ...keep]", self.ANALYSIS.read_text(encoding='utf-8'))
        from octavo import cli
        got = cli.make_parser().parse_args(['analysis', 'run', 'a.qmd', '--keep-cache'])
        self.assertEqual(got.names, ['a.qmd'])
        self.assertTrue(got.keep_cache)

    def test_prose_json_has_every_field_the_extension_reads(self):
        got = self.cli_json('analysis', 'prose', 'nothing-registered', '--json')
        self.assertEqual(self.fields('ProseResult', self.ANALYSIS) - set(got), set())
        self.assertEqual(got['status'], 'skipped')

    MIGRATE = ROOT / 'vscode-extension' / 'src' / 'migrate.ts'

    def test_migrate_json_has_every_field_the_sidebar_reads(self):
        """「今の形にする」は octavo migrate --json の args をそのまま渡して実行する。"""
        from octavo import cli
        got = self.cli_json('migrate', '--json')
        self.assertEqual(self.fields('MigrateReport', self.MIGRATE) - set(got), set())
        self.assertIn('docs', [u['key'] for u in got['updates']])       # 前からの置き場所のプロジェクト
        for u in got['updates']:
            self.assertEqual(self.fields('Update', self.MIGRATE) - set(u), set())
            # 拡張はこの引数に --dry-run を足して実行する。どれも octavo migrate が受け取れること
            cli.make_parser().parse_args(['migrate', *u['args'], '--dry-run'])

    def test_new_json_has_every_field_the_extension_reads(self):
        """「足す」は octavo new --json の open を開く。パスは拡張機能が組み立てない。"""
        got = self.cli_json('new', 'slides', 'added-deck', '--json')
        self.assertEqual(self.fields('NewReport', self.SCAFFOLD) - set(got), set())
        self.assertTrue(got['ok'])
        self.assertTrue(got['open'].endswith('added-deck.md'))
        got = self.cli_json('new', 'analysis', 'extra', '--json')
        self.assertTrue(got['open'].endswith('extra.qmd'))
        # 手で作る図と表は、元のファイル（組んだ assets/ のものではなく）を開く
        got = self.cli_json('new', 'figure', 'dag', '--json')
        self.assertEqual(Path(got['open']).parent.name, 'figures')
        self.assertTrue(Path(got['open']).is_file())
        got = self.cli_json('new', 'table', 'compare', '--json')
        self.assertEqual(Path(got['open']).parent.name, 'tables')
        self.assertTrue(Path(got['open']).is_file())
        # 既にある論文に付録を足すと、付録を開く
        paper = next(n for n, d in config.load(self.cfg_path).documents.items()
                     if d.profile == 'paper')
        got = self.cli_json('new', 'paper', paper, '--appendix', '--json')
        self.assertTrue(got['ok'])
        self.assertTrue(got['open'].endswith('appendix.md'))
        got = self.cli_json('new', 'paper', 'added-deck', '--json')     # 名前がぶつかる
        self.assertFalse(got['ok'])
        self.assertIn('added-deck', got['error'])

    def test_the_preview_never_runs_the_analysis(self):
        """プレビューの組み直しで重い分析が走らないこと（古ければ帯とボタンで知らせる）。"""
        text = self.PREVIEW.read_text(encoding='utf-8')
        self.assertIn("'--no-analysis'", text)
        from octavo import cli
        args = cli.make_parser().parse_args(['build', '--no-analysis'])
        self.assertTrue(args.no_analysis)

    def test_the_preview_asks_for_the_commands_that_exist(self):
        """preview.ts が叩くサブコマンドが CLI にあること。"""
        text = self.PREVIEW.read_text(encoding='utf-8')
        for sub in ('documents', 'build'):
            self.assertIn(f"'{sub}'", text)
        from octavo import cli
        parser = cli.make_parser()
        actions = [a for a in parser._actions if hasattr(a, 'choices') and a.choices]
        names = set()
        for a in actions:
            names |= set(a.choices)
        self.assertIn('documents', names)

    def test_the_targets_the_preview_can_pick_are_real_backends(self):
        text = self.PREVIEW.read_text(encoding='utf-8')
        picked = set(re.findall(r"'(typst[\w-]*|latex|beamer|docx)'", text))
        self.assertTrue(picked)
        self.assertEqual(picked - set(be.ALL), set())


# =====================================================================
class Placeholders(unittest.TestCase):
    """図がまだなくても組版が通るように置く仮の画像。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_png_is_valid(self):
        p = scaffold.write_placeholder_png(self.d / 'x.png', 32, 16)
        raw = p.read_bytes()
        self.assertEqual(raw[:8], b'\x89PNG\r\n\x1a\n')
        self.assertIn(b'IHDR', raw[:32])
        self.assertTrue(raw.rstrip().endswith(b'IEND\xaeB`\x82'))

    def test_pdf_offsets_are_consistent(self):
        p = scaffold.write_placeholder_pdf(self.d / 'x.pdf')
        raw = p.read_bytes()
        self.assertTrue(raw.startswith(b'%PDF-'))
        self.assertTrue(raw.rstrip().endswith(b'%%EOF'))
        start = int(raw.split(b'startxref')[1].split()[0])
        self.assertEqual(raw[start:start + 4], b'xref')
        # xref に並んだ位置に実際にオブジェクトがあるか
        table = raw[start:].split(b'\n')[3:8]      # xref / 0 N / 自由項目 の次から
        for i, line in enumerate(table, start=1):
            off = int(line.split()[0])
            self.assertEqual(raw[off:off + 5], f'{i} 0 o'.encode())

    def test_selftest_fixtures_are_coherent(self):
        self.assertIn('\\poscite{smith2003}', selftest.DRAFT)
        self.assertIn('@smith2003', selftest.BIB.replace('@article{', '@'))
        for key in ('smith2003', 'yamada2020', 'exampleorg2011'):
            self.assertIn(key, selftest.BIB)


# =====================================================================
class Values(unittest.TestCase):
    """分析が出した数値を本文の {{…}} に差し込む。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'assets' / 'values').mkdir(parents=True)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self, extra: str = '') -> config.Config:
        write_config(self.d, 
            "CONFIG = {'lang': 'ja'" + extra + '}', encoding='utf-8')
        return config.load(self.d / 'octavo.toml')

    def results(self, name: str, obj: dict) -> None:
        (self.d / 'assets' / 'values' / f'{name}.json').write_text(
            json.dumps(obj, ensure_ascii=False), encoding='utf-8')

    def sub(self, text: str, cfg=None, report=None) -> str:
        cfg = cfg or self.cfg()
        vals, _ = values.load(cfg)
        return values.substitute(text, vals, cfg, report)

    def test_int_gets_thousands_separator(self):
        self.results('a', {'n_obs': 1523})
        self.assertEqual(self.sub('N は {{n_obs}} だった'), 'N は 1,523 だった')

    def test_thousands_separator_can_be_turned_off(self):
        self.results('a', {'n_obs': 1523})
        cfg = self.cfg(", 'value_thousands_sep': False")
        self.assertEqual(self.sub('{{n_obs}}', cfg), '1523')

    def test_float_uses_default_format(self):
        self.results('a', {'coef': 0.34219})
        self.assertEqual(self.sub('{{coef}}'), '0.342')

    def test_inline_spec_wins(self):
        self.results('a', {'coef': 0.34219})
        self.assertEqual(self.sub('{{coef:.1f}} と {{coef}}'), '0.3 と 0.342')

    def test_object_form_carries_its_own_format(self):
        self.results('a', {'coef': {'value': 0.34219, 'fmt': '.2f',
                                    'note': 'モデル2'}})
        self.assertEqual(self.sub('{{coef}}'), '0.34')
        vals, _ = values.load(self.cfg())
        self.assertEqual(vals['coef'].note, 'モデル2')

    def test_string_value_passes_through(self):
        self.results('a', {'p': '< .001'})
        self.assertEqual(self.sub('*p* {{p}}'), '*p* < .001')

    def test_spaces_inside_braces_are_allowed(self):
        self.results('a', {'n_obs': 12})
        self.assertEqual(self.sub('{{ n_obs }}'), '12')

    def test_missing_value_is_left_in_place_and_reported(self):
        self.results('a', {'n_obs': 12})
        rep: list = []
        out = self.sub('{{n_obs}} と {{nope}}', report=rep)
        self.assertEqual(out, '12 と {{nope}}')          # 消さずに残す
        self.assertTrue(any('nope' in r and '[warning]' in r for r in rep))

    def test_latex_double_braces_are_not_touched(self):
        self.results('a', {'n_obs': 12})
        raw = r'\newcommand{\x}{{\bf y}} と {{n_obs}}'
        self.assertEqual(self.sub(raw), r'\newcommand{\x}{{\bf y}} と 12')

    def test_underscore_and_dot_in_names(self):
        self.results('a', {'m1.coef_x': 1.5})
        self.assertEqual(self.sub('{{m1.coef_x}}'), '1.500')

    def test_meta_keys_are_not_values(self):
        self.results('a', {'_generated': '2026-01-01', 'n_obs': 3})
        vals, _ = values.load(self.cfg())
        self.assertEqual(set(vals), {'n_obs'})

    def test_collision_between_files_warns(self):
        self.results('a', {'n_obs': 1})
        self.results('b', {'n_obs': 2})
        _, rep = values.load(self.cfg())
        self.assertTrue(any('is in both' in r for r in rep))

    def test_broken_json_is_reported_not_raised(self):
        (self.d / 'assets' / 'values' / 'bad.json').write_text('{ oops', encoding='utf-8')
        vals, rep = values.load(self.cfg())
        self.assertEqual(vals, {})
        self.assertTrue(any('cannot read' in r for r in rep))

    def test_referenced_collects_names(self):
        self.assertEqual(values.referenced('{{a}} と {{b:.2f}} と {{a}}'),
                         {'a', 'b'})
    def test_inline_code_is_left_alone(self):
        self.results('a', {'n_obs': 12})
        self.assertEqual(self.sub('`{{n_obs}}` と {{n_obs}}'), '`{{n_obs}}` と 12')

    def test_fenced_code_is_left_alone(self):
        self.results('a', {'n_obs': 12})
        src = ded("""
            前 {{n_obs}}

            ```markdown
            書き方の説明: {{n_obs}}
            ```

            後 {{n_obs}}
            """)
        out = self.sub(src)
        self.assertIn('書き方の説明: {{n_obs}}', out)
        self.assertIn('前 12', out)
        self.assertIn('後 12', out)

    def test_raw_passthrough_block_still_gets_values(self):
        """```{=latex} は組版に渡る中身なので置換する。"""
        self.results('a', {'n_obs': 12})
        src = '```{=latex}\n\\textbf{{{n_obs}}}\n```\n'
        self.assertIn(r'\textbf{12}', self.sub(src))

    def test_referenced_ignores_code(self):
        self.assertEqual(values.referenced('`{{a}}` と {{b}}'), {'b'})

    def test_missing_inside_code_is_not_reported(self):
        self.results('a', {})
        rep: list = []
        self.sub('`{{nope}}`', report=rep)
        self.assertEqual(rep, [])


# =====================================================================
class AnalysisUnits(unittest.TestCase):
    """.qmd の登録と、再実行の要否。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'analysis').mkdir()
        (self.d / 'data').mkdir()
        for n in ('one.qmd', 'two.qmd'):
            (self.d / 'analysis' / n).write_text('---\n---\n', encoding='utf-8')
        (self.d / 'data' / 'x.csv').write_text('a,b\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self, extra: str) -> config.Config:
        write_config(self.d, 
            "CONFIG = {'lang': 'ja', " + extra + '}', encoding='utf-8')
        return config.load(self.d / 'octavo.toml')

    def test_glob_expands_to_every_qmd(self):
        us = analysis.units(self.cfg("'analysis': ['analysis/*.qmd']"))
        self.assertEqual([u.src.name for u in us], ['one.qmd', 'two.qmd'])

    def test_dict_form_carries_deps(self):
        cfg = self.cfg("'analysis': [{'src': 'analysis/one.qmd',"
                       " 'deps': ['data/*.csv']}]")
        us = analysis.units(cfg)
        self.assertEqual(len(us), 1)
        self.assertEqual([p.name for p in us[0].deps], ['x.csv'])

    def test_common_deps_apply_to_all(self):
        cfg = self.cfg("'analysis': ['analysis/*.qmd'],"
                       " 'analysis_deps': ['data/*.csv']")
        us = analysis.units(cfg)
        self.assertTrue(all(u.deps for u in us))

    def test_bad_entry_exits(self):
        with self.assertRaises(SystemExit):
            analysis.units(self.cfg("'analysis': [123]"))

    def test_non_list_analysis_exits(self):
        with self.assertRaises(SystemExit):
            self.cfg("'analysis': 'analysis/one.qmd'")

    def test_stale_until_stamped_then_fresh(self):
        cfg = self.cfg("'analysis': ['analysis/one.qmd']")
        u = analysis.units(cfg)[0]
        self.assertTrue(analysis.is_stale(cfg, u, {}))
        analysis.write_stamp(cfg, {analysis.key(cfg, u): {'newest': u.newest()}})
        self.assertFalse(analysis.is_stale(cfg, u, analysis.read_stamp(cfg)))

    def test_touching_a_dependency_makes_it_stale(self):
        cfg = self.cfg("'analysis': [{'src': 'analysis/one.qmd',"
                       " 'deps': ['data/*.csv']}]")
        u = analysis.units(cfg)[0]
        analysis.write_stamp(cfg, {analysis.key(cfg, u): {'newest': u.newest()}})
        self.assertFalse(analysis.is_stale(cfg, u, analysis.read_stamp(cfg)))
        later = time.time() + 10
        os.utime(self.d / 'data' / 'x.csv', (later, later))
        self.assertTrue(analysis.is_stale(cfg, u, analysis.read_stamp(cfg)))

    def test_a_new_time_with_the_same_contents_is_not_stale(self):
        """git でブランチを切り替えて戻すと、中身が同じでも更新時刻だけ新しくなる。"""
        cfg = self.cfg("'analysis': [{'src': 'analysis/one.qmd',"
                       " 'deps': ['data/*.csv']}]")
        u = analysis.units(cfg)[0]
        analysis.write_stamp(cfg, {analysis.key(cfg, u): u.record()})
        later = time.time() + 10
        os.utime(self.d / 'analysis' / 'one.qmd', (later, later))
        self.assertFalse(analysis.is_stale(cfg, u, analysis.read_stamp(cfg)))
        (self.d / 'data' / 'x.csv').write_text('a,b\n1,2\n', encoding='utf-8')
        os.utime(self.d / 'data' / 'x.csv', (later + 1, later + 1))
        self.assertTrue(analysis.is_stale(cfg, u, analysis.read_stamp(cfg)))

    def test_mark_fresh_records_without_running(self):
        cfg = self.cfg("'analysis': ['analysis/*.qmd']")
        report: list = []
        with unittest.mock.patch.object(analysis, 'render') as render:
            analysis.mark_fresh(cfg, ['one'], report)
        render.assert_not_called()
        stamp = analysis.read_stamp(cfg)
        one, two = analysis.units(cfg)
        self.assertFalse(analysis.is_stale(cfg, one, stamp))
        self.assertTrue(analysis.is_stale(cfg, two, stamp))
        self.assertIn('marked_at', stamp[analysis.key(cfg, one)])

    def test_stamp_lives_in_values_dir(self):
        cfg = self.cfg("'analysis': ['analysis/one.qmd']")
        self.assertEqual(analysis.stamp_path(cfg).parent, Path(cfg['values_dir']))

    def test_run_without_quarto_warns_but_succeeds(self):
        if shutil.which('quarto'):
            self.skipTest('Quarto があるので「ないとき」の挙動は試せない')
        cfg = self.cfg("'analysis': ['analysis/one.qmd']")
        rep: list = []
        n, ok = analysis.run(cfg, report=rep)
        self.assertEqual(n, 0)
        self.assertTrue(ok)                       # 変換までは止めない
        self.assertTrue(any('no quarto' in r for r in rep))

    def test_missing_qmd_is_reported(self):
        cfg = self.cfg("'analysis': ['analysis/nope.qmd']")
        rep: list = []
        analysis.run(cfg, report=rep)
        self.assertTrue(any('not found' in r for r in rep))

    def test_hidden_files_are_not_watched(self):
        (self.d / 'data' / '.DS_Store').write_text('x', encoding='utf-8')
        cfg = self.cfg("'analysis': ['analysis/one.qmd'],"
                       " 'analysis_deps': ['data/*']")
        deps = analysis.units(cfg)[0].deps
        self.assertEqual([p.name for p in deps], ['x.csv'])

    def test_watch_paths_include_qmd_and_deps(self):
        cfg = self.cfg("'analysis': ['analysis/*.qmd'],"
                       " 'analysis_deps': ['data/*.csv']")
        names = {p.name for p in analysis.watch_paths(cfg)}
        self.assertEqual(names, {'one.qmd', 'two.qmd', 'x.csv'})


# =====================================================================
class ValuesInPreprocess(unittest.TestCase):
    """前処理を通したときに数値が本当に入るか（pandoc は要らない）。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'assets' / 'values').mkdir(parents=True)
        (self.d / 'assets' / 'values' / 'a.json').write_text(
            '{"n_obs": 1523, "coef": 0.342}', encoding='utf-8')
        (self.d / 'draft.md').write_text(ded("""
            ---
            title: 題
            ---

            ## 要旨

            標本 {{n_obs}} 件の分析。

            ## 1. はじめに

            係数は {{coef}}（{{coef:.1f}}）だった。
            """), encoding='utf-8')
        write_config(self.d, 
            "CONFIG = {'lang': 'ja'}", encoding='utf-8')
        self.cfg = config.load(self.d / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def preprocess(self):
        doc = self.cfg.document('paper')
        backend = be.get('latex')
        ctx = Ctx(cfg=self.cfg, backend=backend, out_dir=self.d,
                  profile=doc.profile, doc_name='paper')
        ctx.values, _ = values.load(self.cfg)
        body, abstract = build.preprocess(self.cfg, doc, backend, ctx,
                                          md.read(Path(doc.src)))
        return body, abstract, ctx

    def test_body_and_abstract_both_get_values(self):
        body, abstract, ctx = self.preprocess()
        self.assertIn('係数は 0.342（0.3）だった', body)
        self.assertIn('標本 1,523 件', abstract)
        self.assertNotIn('{{', body)
        self.assertTrue(any(r.startswith('[values]') for r in ctx.report))


# =====================================================================
class LectureSplit(unittest.TestCase):
    """講義ノート1本を `#` の回ごとのスライドに分ける。pandoc は呼ばない。"""

    SRC = ded("""
        ---
        title: 講義の見本
        date: 2026-04-10
        ---

        前置き（プリントだけ）

        # 第1回

        ## 狙い

        ```python
        # これは見出しではない
        ```

        # 第2回 {#second}

        ## 例

        # 参考文献
        """)

    def test_sessions_and_their_keys(self):
        self.assertEqual(md.section_keys(self.SRC),
                         [('01', '第1回'), ('second', '第2回')])

    def test_a_session_takes_the_title_slide(self):
        meta, body = md.split_front_matter(md.section_part(self.SRC, '01'))
        self.assertEqual(meta['title'], '第1回')
        self.assertEqual(meta['subtitle'], '講義の見本')     # ノート全体の題は副題に
        self.assertEqual(meta['date'], '2026-04-10')
        self.assertIn('## 狙い', body)
        self.assertIn('# これは見出しではない', body)          # コードの中は分けない
        self.assertNotIn('前置き', body)
        self.assertNotIn('# 第1回', body)               # 見出しはタイトル部分に回した
        self.assertNotIn('## 例', body)

    def test_unknown_session_is_none(self):
        self.assertIsNone(md.section_part(self.SRC, '02'))

    def test_run_builds_the_handout_once_and_slides_per_session(self):
        d = make_project(Path(tempfile.mkdtemp()) / 'p', docs=(('lecture', '講義'),))
        try:
            cfg = config.load(d / 'octavo.toml')
            calls = []

            def fake(cfg, doc, target, **kw):
                calls.append((doc.name, target))
                return build.Result(doc=doc.name, target=target)

            with unittest.mock.patch.object(build, 'build_one', side_effect=fake):
                build.run(cfg, ['講義'])
                self.assertEqual(calls, [('講義', 'typst'), ('講義-01', 'typst-slides'),
                                         ('講義-02', 'typst-slides')])
                calls.clear()
                build.run(cfg, ['講義-02'], targets=['typst-slides'])
                self.assertEqual(calls, [('講義-02', 'typst-slides')])
        finally:
            shutil.rmtree(d.parent, ignore_errors=True)


# =====================================================================
class ProjectScaffold(unittest.TestCase):
    """octavo init が共通部分を作り、octavo new が原稿を足すか。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def make(self, lang='ja', docs=ALL_KINDS, **kw) -> Path:
        return make_project(self.d / 'proj', docs=docs, lang=lang, **kw)

    def test_init_makes_the_research_tree_and_no_manuscript(self):
        d = self.d / 'p'
        scaffold.init(d, quiet=True)
        for rel in ('figures/.gitkeep', 'literature/literature.bib',
                    'octavo.toml', 'AGENTS.md', 'CLAUDE.md', 'README.md', '.gitignore'):
            self.assertTrue((d / rel).exists(), rel)
        # 分析も原稿も、足すまではない
        for rel in ('draft.md', 'appendix.md', 'papers', 'slides', 'lectures', 'build',
                    'analysis', 'data', 'tables', 'results', 'requirements.txt'):
            self.assertFalse((d / rel).exists(), rel)
        self.assertEqual(config.load(d / 'octavo.toml').documents, {})

    def test_init_writes_nothing_to_delete_later(self):
        """既定では見本を置かない。仮の値・仮の図表・見本の書誌・notes/refs は作らない。"""
        for lang in ('ja', 'en'):
            d = self.d / f'bare-{lang}'
            scaffold.init(d, lang=lang, quiet=True)
            for rel in ('results', 'assets/figures/trend.png', 'assets/figures/trend.pdf',
                        'assets/tables/summary.typ', 'notes', 'refs'):
                self.assertFalse((d / rel).exists(), rel)
            for f in d.rglob('*'):
                if f.is_file() and f.name != 'AGENTS.md':     # AGENTS.md は印の説明を持つ
                    text = f.read_text(encoding='utf-8', errors='replace')
                    self.assertNotIn('octavo:example', text, f)
                    self.assertNotIn('@article', text, f)
                    self.assertNotIn('set.seed', text, f)
            # README は自分で書き足す骨組み
            self.assertLess(len((d / 'README.md').read_text(encoding='utf-8').splitlines()), 20)
            self.assertEqual(lint.leftovers(config.load(d / 'octavo.toml')), [])

    def test_new_writes_only_headings(self):
        d = self.make(docs=ALL_KINDS, example=False)
        for rel in ('papers/paper/paper.md', 'slides/slides.md', 'lectures/講義.md'):
            text = (d / rel).read_text(encoding='utf-8')
            self.assertNotIn('octavo:example', text, rel)
            self.assertNotIn('{{', text, rel)
            self.assertNotIn('<!--', text, rel)
            self.assertRegex(text, r'\n#{1,2} ', rel)
        cfg = config.load(d / 'octavo.toml')
        self.assertEqual([k for k, _ in md.section_keys(
            (d / 'lectures/講義.md').read_text(encoding='utf-8'))], ['01'])
        self.assertFalse((d / 'papers/paper/appendix.md').exists())
        self.assertFalse((d / 'papers/paper/main.tex').exists())
        self.assertTrue((d / 'papers/paper/main.typ').is_file())
        self.assertIsNone(cfg.document('paper').appendix)

    def test_appendix_and_tex_can_be_added_to_an_existing_paper(self):
        d = self.make(docs=(('paper', 'mypaper'),), example=False)
        paper = d / 'papers/mypaper/paper.md'
        paper.write_text('# 書きかけ\n', encoding='utf-8')
        self.assertEqual(scaffold.new(d / 'octavo.toml', 'paper', 'mypaper',
                                      appendix=True, tex=True, quiet=True), 0)
        self.assertEqual(paper.read_text(encoding='utf-8'), '# 書きかけ\n')   # 触らない
        self.assertTrue((d / 'papers/mypaper/appendix.md').is_file())
        self.assertTrue((d / 'papers/mypaper/main.tex').is_file())
        cfg = config.load(d / 'octavo.toml')
        self.assertEqual(cfg.rel(cfg.document('mypaper').appendix), 'papers/mypaper/appendix.md')
        # 付録・main.tex は論文にだけ
        with contextlib_redirect():
            self.assertEqual(scaffold.new(d / 'octavo.toml', 'slides', 'deck',
                                          appendix=True, quiet=True), 1)
        self.assertFalse((d / 'slides/deck.md').exists())

    def test_init_example_is_a_whole_example(self):
        d = self.d / 'demo'
        scaffold.init(d, quiet=True, example=True)
        for rel in ('assets/values/analysis.json', 'assets/figures/trend.png', 'assets/figures/trend.pdf',
                    'assets/tables/summary.typ', 'docs/example-paper/example-paper.md',
                    'docs/example-paper/appendix.md', 'docs/example-paper/main.typ'):
            self.assertTrue((d / rel).exists(), rel)
        self.assertIn('set.seed', (d / 'analysis/analysis.qmd').read_text(encoding='utf-8'))
        self.assertIn('@article', (d / 'literature' / 'literature.bib').read_text(encoding='utf-8'))
        cfg = config.load(d / 'octavo.toml')
        self.assertEqual(list(cfg.documents), ['example-paper'])
        # 見本の論文の {{…}} は仮の値ですべて埋まり、見本だと分かる印がある
        vals, _ = values.load(cfg)
        used = set()
        for _, src, _ in cfg.sources():
            used |= values.referenced(src.read_text(encoding='utf-8'))
        self.assertTrue(used)
        self.assertEqual(used - set(vals), set())
        self.assertTrue(values.placeholder_files(cfg))
        self.assertTrue(lint.leftovers(cfg))

    def test_the_project_does_not_depend_on_what_is_added(self):
        """種類の違いは原稿のテンプレートだけ。init が作るものは同じ。"""
        a = make_project(self.d / 'a' / 'proj', docs=(('paper', 'x'),))
        b = make_project(self.d / 'b' / 'proj', docs=(('lecture', 'x'),))
        for rel in ('octavo.toml', 'README.md', '.gitignore', 'analysis/analysis.qmd'):
            self.assertEqual((a / rel).read_text(encoding='utf-8'),
                             (b / rel).read_text(encoding='utf-8'), rel)
        # CLAUDE.md は足したものの節だけが違う
        common = lambda d: (d / 'AGENTS.md').read_text(encoding='utf-8').split(
            '<!-- octavo:section analysis -->')[0]
        self.assertEqual(common(a), common(b))

    def test_new_puts_each_kind_where_the_config_finds_it(self):
        d = self.make(docs=(('paper', 'mypaper'), ('slides', 'keynote'), ('slides', 'deck'),
                            ('lecture', 'intro')))
        cfg = config.load(d / 'octavo.toml')
        self.assertEqual(sorted(cfg.documents), ['deck', 'intro', 'keynote', 'mypaper'])
        mypaper = cfg.document('mypaper')
        self.assertEqual(mypaper.profile, 'paper')
        self.assertEqual(cfg.rel(mypaper.src), 'papers/mypaper/paper.md')
        self.assertEqual(cfg.rel(mypaper.appendix), 'papers/mypaper/appendix.md')
        self.assertEqual(cfg.document('keynote').targets, ('typst-slides',))
        intro = cfg.document('intro')
        self.assertEqual((intro.profile, intro.split_slides), ('handout', True))
        self.assertEqual(intro.targets, ('typst', 'typst-slides'))
        # 論文の体裁は手で書くので、生成物ではなく原稿の隣に置く。main.tex は --tex のときだけ
        self.assertTrue((d / 'papers/mypaper/main.typ').is_file())
        self.assertFalse((d / 'papers/mypaper/main.tex').exists())
        self.assertFalse((d / 'build').exists())

    def test_the_paper_title_comes_from_the_manuscript(self):
        from octavo.backends.typst import paper_meta
        d = make_project(self.d / 'pm', docs=(('paper', 'p'),), lang='en', legacy=False)
        cfg = config.load(d / 'octavo.toml')
        ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=self.d, profile='paper')
        ctx.meta = {'title': 'A [bracketed] title', 'author': ['Ann Lee', 'Bob Ito'],
                    'institute': 'Kobe University', 'email': 'ann@example.org'}
        meta = paper_meta(ctx)
        self.assertIn('title: [A \\[bracketed\\] title]', meta)
        self.assertIn('author: ([Ann Lee], [Bob Ito], )', meta)
        self.assertIn('email: "ann@example.org"', meta)
        ctx.anonymous = True                                      # 匿名審査では渡さない
        meta = paper_meta(ctx)
        self.assertIn('author: none', meta)
        self.assertIn('affiliation: none', meta)
        self.assertIn('email: none', meta)
        self.assertIn('anonymous: true', meta)

    def test_layout_templates_follow_the_language(self):
        # 体裁は Typst も LaTeX も言語ごとに別のひな型がある
        ja = make_project(self.d / 'ja2', docs=(('paper', 'p'),), lang='ja')
        en = make_project(self.d / 'en2', docs=(('paper', 'p'),), lang='en')
        # Typst の体裁は表題を原稿から取るので、言語は説明の文で見分ける
        for d, typ_title, tex_title, avoid in (
                (ja, '原稿の冒頭', '論文タイトル', 'top of the'),
                (en, 'top of the', 'Paper Title', '原稿の冒頭')):
            scaffold.new(d / 'octavo.toml', 'paper', 'p', tex=True, quiet=True)
            typ = (d / 'papers' / 'p' / 'main.typ').read_text(encoding='utf-8')
            tex = (d / 'papers' / 'p' / 'main.tex').read_text(encoding='utf-8')
            self.assertIn(typ_title, typ)
            self.assertNotIn(avoid, typ)
            self.assertIn(tex_title, tex)
            # 匿名審査の分岐と、付録を読む行のコメントは両方の言語で同じ形
            self.assertTrue(be.get('typst').uses_anonymous_guard(typ))
            self.assertTrue(be.get('latex').uses_anonymous_guard(tex))
            # 付録は article.typ の octavo-part で別の PDF に組む（本文の続きにもできる）
            self.assertIn('octavo-part == "appendix"', typ)
            self.assertTrue(be.get('typst').splits_appendix(typ))
            # \newif は \title より前（後ろだと Undefined control sequence）
            self.assertLess(tex.index(r'\newif\ifanonymous'), tex.index(r'\title{'))

    def test_new_refuses_a_taken_name(self):
        d = self.make(docs=(('slides', 'x'),))
        with contextlib_redirect():
            rc = scaffold.new(d / 'octavo.toml', 'lecture', 'x', quiet=True)
        self.assertEqual(rc, 1)
        self.assertFalse((d / 'lectures' / 'x.md').exists())

    def test_new_refuses_names_that_are_not_one_path_part(self):
        d = self.make(docs=())
        for bad in ('a b', 'a/b', '.x', ''):
            with contextlib_redirect():
                rc = scaffold.new(d / 'octavo.toml', 'slides', bad, quiet=True)
            self.assertEqual(rc, 1, bad)
        self.assertFalse((d / 'slides').exists())

    def test_no_old_paper_names_survive(self):
        # CLI/設定ファイル/R ヘルパー/環境変数は octavo 系に改名済み。
        # プロファイル名の 'paper' は論文の意味なので対象外。
        old = re.compile(r'paper\.config|paper\.R\b|\bpt_[a-z]|PAPER_[A-Z]'
                         r'|\bpaper (build|init|values|check)\b|--kind\b')
        for lang in ('ja', 'en'):
            d = make_project(self.d / lang, docs=ALL_KINDS, lang=lang)
            for f in d.rglob('*'):
                if f.is_file() and f.suffix not in ('.png', '.pdf', '.pyc'):
                    m = old.search(f.read_text(encoding='utf-8'))
                    self.assertIsNone(m, f'{f.relative_to(d)}: {m and m.group(0)}')

    def test_no_container(self):
        # devcontainer は廃止した。分析の環境は .venv と renv。
        d = self.make()
        self.assertFalse((d / '.devcontainer').exists())
        for f in d.rglob('*.md'):
            self.assertNotIn('devcontainer', f.read_text(encoding='utf-8'),
                             f.relative_to(d))

    def test_refs_and_notes_are_distinct_places(self):
        # 外から来た資料は refs/、自分が書いたメモは notes/。作るのは要るときに自分で
        d = self.make(docs=())
        self.assertFalse((d / 'refs').exists())
        self.assertFalse((d / 'notes').exists())
        # refs/ は git に入れる（入れて困るものだけ手で無視する方針）
        rules = [l.strip() for l in (d / '.gitignore').read_text(encoding='utf-8')
                 .splitlines() if l.strip() and not l.startswith('#')]
        self.assertNotIn('refs/', rules)
        claude = (d / 'AGENTS.md').read_text(encoding='utf-8')
        self.assertIn('refs/', claude)
        self.assertIn('notes/', claude)

    def test_templates_are_marked_as_templates(self):
        # ひな型の「例」には印が付いていて、octavo check が残りを数えられる
        d = self.make(docs=ALL_KINDS)
        cfg = config.load(d / 'octavo.toml')
        marked = {lo.file for lo in lint.leftovers(cfg)}
        for f in ('papers/paper/paper.md', 'papers/paper/appendix.md',
                  'slides/slides.md', 'lectures/講義.md',
                  'analysis/analysis.qmd', 'literature.bib'):
            self.assertIn(f, marked, f)
        # 仮の値・仮の図にも、それと分かる印が入っている
        self.assertEqual(values.placeholder_files(cfg), ['analysis.json'])
        self.assertTrue(scaffold.is_placeholder(d / 'assets' / 'figures' / 'trend.png'))
        self.assertTrue(scaffold.is_placeholder(d / 'assets' / 'figures' / 'trend.pdf'))

    def test_analysis_env_scaffolding(self):
        d = self.make(docs=())
        # requirements.txt は最初から置く（renv.lock は octavo env が作る）
        req = (d / 'requirements.txt').read_text(encoding='utf-8')
        self.assertIn('octavo env', req)
        # 環境の中身は git に入れず、記録だけを入れる
        rules = [l.strip() for l in (d / '.gitignore').read_text(encoding='utf-8')
                 .splitlines() if l.strip() and not l.startswith('#')]
        for pat in ('.venv/', 'renv/library/'):
            self.assertIn(pat, rules)
        for keep in ('requirements.txt', 'renv.lock'):
            self.assertNotIn(keep, rules)
        # 作業の約束は .venv と renv を必ず使うと書く。README は再現の手順だけ
        text = (d / 'AGENTS.md').read_text(encoding='utf-8')
        self.assertIn('renv::snapshot()', text)
        self.assertIn('.venv', text)
        self.assertIn('octavo env', text)
        self.assertIn('octavo env', (d / 'README.md').read_text(encoding='utf-8'))

    def test_templates_render_cleanly(self):
        for lang in ('ja', 'en'):
            d = make_project(self.d / lang, docs=ALL_KINDS, lang=lang)
            for f in list(d.rglob('*.md')) + [d / 'octavo.toml']:
                text = f.read_text(encoding='utf-8')
                where = f'{lang}/{f.relative_to(d)}'
                self.assertNotIn('@@', text, where)
                self.assertNotRegex(text, r'<!-- (if:|endif)', where)

    def test_claude_md_grows_with_what_is_added(self):
        d = self.d / 'proj'
        scaffold.init(d, quiet=True)
        claude = d / 'AGENTS.md'
        text = claude.read_text(encoding='utf-8')
        self.assertIn('"proj"', text)                 # @@NAME@@ が埋まる
        for s in ('octavo new paper', 'octavo new slides', 'octavo new lecture',
                  'octavo new analysis'):
            self.assertIn(s, text)                    # 何を足せるかは最初から書いてある
        for s in ('data/raw', '## Submitting', '## Lecture notes'):
            self.assertNotIn(s, text)                 # 足していないものの約束はない
        cfg = d / 'octavo.toml'
        scaffold.new(cfg, 'slides', 'talk', quiet=True)
        scaffold.new(cfg, 'lecture', 'course', quiet=True)     # スライドと同じ節
        scaffold.new(cfg, 'analysis', 'model', quiet=True)
        text = claude.read_text(encoding='utf-8')
        self.assertIn('## Lecture notes', text)
        self.assertIn('ov_value', text)
        self.assertNotIn('## Submitting', text)
        self.assertEqual(text.count('<!-- octavo:section slides -->'), 1)
        scaffold.new(cfg, 'paper', 'p', quiet=True)
        self.assertIn('## Submitting', claude.read_text(encoding='utf-8'))
        # 自分で消した AGENTS.md は作り直さない（1行の CLAUDE.md には書き足さない）
        claude.unlink()
        scaffold.new(cfg, 'paper', 'q', quiet=True)
        self.assertFalse(claude.exists())

    def test_init_with_parts(self):
        self.assertEqual(scaffold.parse_parts('analysis, paper=mine'),
                         {'analysis': 'analysis', 'paper': 'mine'})
        with self.assertRaises(ValueError):
            scaffold.parse_parts('paper,flyer')
        d = self.d / 'study'
        scaffold.init(d, quiet=True, parts={'analysis': 'model', 'paper': 'p'})
        for rel in ('analysis/model.qmd', 'analysis/octavo.R', 'data/raw/README.md',
                    'requirements.txt', 'docs/p/p.md', 'docs/p/main.typ'):
            self.assertTrue((d / rel).exists(), rel)
        self.assertFalse((d / 'slides').exists())
        self.assertFalse((d / 'lectures').exists())
        self.assertEqual(list(config.load(d / 'octavo.toml').documents), ['p'])
        # CLI: --all は4つとも、名前は部品の名前。不明な部品は止まる
        from octavo import cli
        with contextlib_redirect(), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(['init', str(self.d / 'all'), '--all']), 0)
            self.assertEqual(cli.main(['init', str(self.d / 'bad'), '--with', 'flyer']), 2)
        for rel in ('analysis/analysis.qmd', 'docs/paper/paper.md', 'docs/slides/slides.md',
                    'docs/lecture/lecture.md', 'docs/poster/poster.md'):
            self.assertTrue((self.d / 'all' / rel).exists(), rel)
        self.assertFalse((self.d / 'bad').exists())

    def test_an_example_brings_what_it_uses(self):
        """枠だけのプロジェクトに見本の原稿を足すと、見本の値・図表・書誌も入る。"""
        d = self.d / 'bare'
        scaffold.init(d, quiet=True)
        (d / 'literature' / 'literature.bib').write_text('@book{mine2024, title={Mine}}\n', encoding='utf-8')
        scaffold.new(d / 'octavo.toml', 'slides', 'deck', quiet=True, example=True)
        cfg = config.load(d / 'octavo.toml')
        vals, _ = values.load(cfg)
        used = values.referenced((d / 'docs/deck/deck.md').read_text(encoding='utf-8'))
        self.assertEqual(used - set(vals), set())
        self.assertTrue((d / 'assets/figures/trend.png').exists())
        bib = (d / 'literature' / 'literature.bib').read_text(encoding='utf-8')
        self.assertIn('mine2024', bib)                 # 書誌は上書きせず書き足す
        self.assertIn('yamada2020', bib)
        # 2本目は何も足さない（値も書誌も既にある）
        scaffold.new(d / 'octavo.toml', 'paper', 'p', quiet=True, example=True)
        self.assertEqual((d / 'literature' / 'literature.bib').read_text(encoding='utf-8').count('yamada2020'), 1)
        self.assertEqual(sorted(p.name for p in (d / 'analysis').glob('*.qmd')), ['analysis.qmd'])
        # 自分の analysis.qmd があれば、見本はそれを上書きしない
        d2 = self.d / 'mine'
        scaffold.init(d2, quiet=True, parts={'analysis': 'analysis'})
        scaffold.new(d2 / 'octavo.toml', 'paper', 'p', quiet=True, example=True)
        self.assertNotIn('set.seed', (d2 / 'analysis/analysis.qmd').read_text(encoding='utf-8'))
        self.assertIn('set.seed', (d2 / 'analysis/example.qmd').read_text(encoding='utf-8'))

    def test_new_analysis(self):
        d = self.d / 'talk'
        scaffold.init(d, quiet=True, parts={'slides': 'talk'})
        self.assertFalse((d / 'analysis').exists())
        cfg = d / 'octavo.toml'
        self.assertEqual(scaffold.new(cfg, 'analysis', '01-clean.qmd', quiet=True), 0)
        self.assertEqual(scaffold.new(cfg, 'analysis', '02-model', quiet=True), 0)
        loaded = config.load(cfg)
        self.assertEqual([analysis.key(loaded, u) for u, _, _ in analysis.status(loaded)],
                         ['analysis/01-clean.qmd', 'analysis/02-model.qmd'])
        for rel in ('analysis/octavo.R', 'data/raw/README.md', 'data/derived/.gitkeep',
                    'assets/tables/.gitkeep', 'requirements.txt'):
            self.assertTrue((d / rel).exists(), rel)
        with contextlib_redirect():
            self.assertEqual(scaffold.new(cfg, 'analysis', 'x', appendix=True, quiet=True), 1)

    def test_check_says_nothing_about_an_analysis_there_is_not(self):
        d = self.d / 'talk'
        scaffold.init(d, quiet=True, parts={'slides': 'talk'})
        labels = [i.label for i in audit.collect(config.load(d / 'octavo.toml'))]
        for s in ('analysis freshness', 'placeholder values', 'environment record'):
            self.assertNotIn(s, labels)

    def test_english_project_docs(self):
        d = self.make(lang='en', docs=())
        claude = (d / 'AGENTS.md').read_text(encoding='utf-8')
        readme = (d / 'README.md').read_text(encoding='utf-8')
        self.assertIn('About this repository', claude)
        self.assertIn('octavo new lecture', claude)
        self.assertNotIn('@@', claude)
        self.assertNotIn('@@', readme)

    def test_gitignore_keeps_raw_data_out_but_keeps_its_readme(self):
        text = (self.make(docs=()) / '.gitignore').read_text(encoding='utf-8')
        self.assertIn('data/raw/*', text)
        self.assertIn('!data/raw/README.md', text)
        self.assertIn('data/derived/*', text)

    @unittest.skipUnless(shutil.which('git'), 'git がない')
    def test_git_tracks_the_layout_but_no_generated_output(self):
        """手で書く main.typ / main.tex は原稿の隣。build/ は丸ごと生成物。"""
        d = self.make(docs=(('paper', 'mypaper'),))
        scaffold.new(d / 'octavo.toml', 'paper', 'mypaper', tex=True, quiet=True)
        (d / 'build/typst/mypaper').mkdir(parents=True)
        (d / 'build/typst/mypaper/body.typ').write_text('x', encoding='utf-8')
        (d / 'build/typst/mypaper/main.typ').write_text('x', encoding='utf-8')
        (d / 'build/typst-slides').mkdir(parents=True)
        (d / 'build/typst-slides/talk.pdf').write_text('x', encoding='utf-8')
        subprocess.run(['git', 'init', '-q'], cwd=d, check=True)
        subprocess.run(['git', 'add', '-A'], cwd=d, check=True)
        files = subprocess.run(['git', 'ls-files'], cwd=d, check=True,
                               capture_output=True, text=True).stdout.split('\n')
        self.assertIn('papers/mypaper/main.typ', files)
        self.assertIn('papers/mypaper/main.tex', files)
        # build/ の下はコピーしたものも含めて1つも入らない
        self.assertFalse([f for f in files if f.startswith('build/')], files)

    def test_generated_config_registers_the_analysis(self):
        cfg = config.load(self.make(docs=()) / 'octavo.toml')
        us = analysis.units(cfg)
        self.assertEqual([u.src.name for u in us], ['analysis.qmd'])
        self.assertEqual(Path(cfg['values_dir']).name, 'values')

    def test_manuscript_placeholders_resolve_out_of_the_box(self):
        """分析を1度も実行していなくても、どの原稿のテンプレートの {{…}} も埋まること。"""
        for lang in ('ja', 'en'):
            d = make_project(self.d / lang, docs=ALL_KINDS, lang=lang)
            cfg = config.load(d / 'octavo.toml')
            vals, _ = values.load(cfg)
            for name, src, _ in cfg.sources():
                used = values.referenced(md.read(src))
                self.assertFalse(used - set(vals), f'{lang}/{name}')
                if name != 'paper' or src.name == 'paper.md':
                    self.assertTrue(used, f'{lang}/{cfg.rel(src)}')

    def test_lecture_template_splits_into_sessions(self):
        for lang in ('ja', 'en'):
            d = make_project(self.d / lang, docs=(('lecture', 'x'),), lang=lang)
            cfg = config.load(d / 'octavo.toml')
            self.assertEqual([p.name for p in cfg.parts(cfg.document('x'))],
                             ['x-01', 'x-02'])


# =====================================================================
class MultipleSources(unittest.TestCase):
    """原稿+付録、そして分析を複数の .qmd に分けたとき。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'draft.md').write_text('# 本文 {{a}}\n', encoding='utf-8')
        (self.d / 'appendix.md').write_text('# 付録 {{b}} @tanaka2019\n',
                                            encoding='utf-8')
        (self.d / 'analysis').mkdir()
        (self.d / 'assets' / 'values').mkdir(parents=True)
        for n in ('01-clean', '02-model'):
            (self.d / 'analysis' / f'{n}.qmd').write_text('---\n---\n',
                                                          encoding='utf-8')
            (self.d / 'assets' / 'values' / f'{n}.json').write_text('{}', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self, extra: str = '') -> config.Config:
        write_config(self.d, 
            "CONFIG = {'lang': 'ja', 'appendix': 'appendix.md'" + extra + '}',
            encoding='utf-8')
        return config.load(self.d / 'octavo.toml')

    def test_sources_include_the_appendix(self):
        rows = self.cfg().sources()
        self.assertEqual([(n, p.name, a) for n, p, a in rows],
                         [('paper', 'draft.md', False),
                          ('paper', 'appendix.md', True)])

    def test_main_typ_is_compiled_after_the_appendix(self):
        # main.typ は付録も読み込むので、付録を書き出してから組む
        cfg = self.cfg()
        calls = []
        with unittest.mock.patch.object(
                build, 'build_one',
                side_effect=lambda cfg, doc, t, appendix, do_compile, **kw:
                calls.append((appendix, do_compile))):
            build.run(cfg, targets=['typst'], appendix=True, do_compile=True)
        self.assertEqual(calls, [(False, False), (True, True)])

    def test_compile_main_only_where_it_has_one_way_to_run(self):
        cfg = self.cfg()
        out = self.d / 'build' / 'typst'
        out.mkdir(parents=True)
        typ = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=out, profile='paper')
        self.assertIsNone(be.get('typst').compile_main(typ))   # main.typ がまだない
        (out / 'main.typ').write_text('', encoding='utf-8')
        self.assertEqual(be.get('typst').compile_main(typ), out / 'main.typ')
        tex = Ctx(cfg=cfg, backend=be.get('latex'), out_dir=out, profile='paper')
        self.assertIsNone(be.get('latex').compile_main(tex))   # latexmk は main.tex 側で

    def test_typst_compile_can_read_figures_above_out_dir(self):
        # 根を上げないと body.typ の ../../figures が access denied になる
        cfg = self.cfg()
        out = self.d / 'build' / 'typst'
        out.mkdir(parents=True)
        ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=out, profile='paper')
        self.assertEqual(be.get('typst').compile(ctx, out / 'main.typ'),
                         ['typst', 'compile', '--root', '../..', 'main.typ'])

    def test_typst_root_survives_a_symlinked_folder(self):
        # macOS の /var -> /private/var と同じ形。out_dir だけリンク経由で渡っても
        # 根が / まで上がらないこと（CI の macos ジョブで見つかった）
        cfg = self.cfg()
        real = self.d / 'build' / 'typst'
        real.mkdir(parents=True)
        link = Path(tempfile.mkdtemp()) / 'via-link'
        try:
            link.symlink_to(self.d, target_is_directory=True)
        except OSError:
            self.skipTest('シンボリックリンクを作れない')
        try:
            ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=link / 'build' / 'typst',
                      profile='paper')
            self.assertEqual(be.get('typst').root_arg(ctx), '../..')
        finally:
            shutil.rmtree(link.parent, ignore_errors=True)

    def test_sources_skip_missing_files(self):
        (self.d / 'appendix.md').unlink()
        self.assertEqual([p.name for _, p, _ in self.cfg().sources()], ['draft.md'])

    def test_appendix_values_are_counted_as_referenced(self):
        """octavo values が付録の {{…}} を数え落とさないこと。"""
        cfg = self.cfg()
        seen = set()
        for _, src, _ in cfg.sources():
            seen |= values.referenced(md.read(src))
        self.assertEqual(seen, {'a', 'b'})

    def test_appendix_citations_are_checked(self):
        (self.d / 'literature.bib').write_text(
            '@book{tanaka2019, title={X}, date={2019}}\n', encoding='utf-8')
        r = check.collect(self.cfg())
        self.assertIn('appendix.md', r.cited_by_doc)
        self.assertIn('tanaka2019', r.cited)

    def test_config_order_is_the_run_order(self):
        """明示的に並べた .qmd は書いた順に走る（前段が後段の入力を作る場合）。"""
        cfg = self.cfg(", 'analysis': ['analysis/02-model.qmd',"
                       " 'analysis/01-clean.qmd']")
        self.assertEqual([u.src.stem for u in analysis.units(cfg)],
                         ['02-model', '01-clean'])

    def test_glob_runs_in_name_order(self):
        cfg = self.cfg(", 'analysis': ['analysis/*.qmd']")
        self.assertEqual([u.src.stem for u in analysis.units(cfg)],
                         ['01-clean', '02-model'])

    def test_orphan_results_are_found(self):
        cfg = self.cfg(", 'analysis': ['analysis/*.qmd']")
        self.assertEqual(analysis.orphan_results(cfg), [])
        (self.d / 'assets' / 'values' / 'old.json').write_text('{}', encoding='utf-8')
        self.assertEqual([p.name for p in analysis.orphan_results(cfg)],
                         ['old.json'])

    def test_no_orphans_reported_without_analysis(self):
        """分析を登録していないなら assets/values/ は手で置いたものなので黙る。"""
        (self.d / 'assets' / 'values' / 'manual.json').write_text('{}', encoding='utf-8')
        self.assertEqual(analysis.orphan_results(self.cfg()), [])

    def test_values_from_several_files_merge(self):
        (self.d / 'assets' / 'values' / '01-clean.json').write_text(
            '{"a": 1}', encoding='utf-8')
        (self.d / 'assets' / 'values' / '02-model.json').write_text(
            '{"b": 2.5}', encoding='utf-8')
        vals, warn = values.load(self.cfg())
        self.assertEqual(set(vals), {'a', 'b'})
        self.assertEqual(vals['a'].source, '01-clean.json')
        self.assertEqual(warn, [])

    def test_a_later_qmd_is_run_in_the_same_pass(self):
        """前段が後段の入力を書き換えたら、その回のうちに後段も走ること。

        todo を先に固定していると、後段が1回分あとに取り残される。
        Quarto は呼ばず、render を差し替えて順序だけ見る。
        """
        data = self.d / 'data'
        data.mkdir()
        (data / 'clean.csv').write_text('a\n', encoding='utf-8')
        cfg = self.cfg(", 'analysis': ["
                       "{'src': 'analysis/01-clean.qmd'},"
                       "{'src': 'analysis/02-model.qmd',"
                       " 'deps': ['data/*.csv']}]")
        # 02 は最新、01 だけが古い、という状態から始める
        stamp = {}
        for u in analysis.units(cfg):
            stamp[analysis.key(cfg, u)] = {'newest': u.newest()}
        analysis.write_stamp(cfg, stamp)
        later = time.time() + 10
        os.utime(self.d / 'analysis' / '01-clean.qmd', (later, later))

        ran = []

        def fake_render(cfg_, u, report, extra=()):
            ran.append(u.src.stem)
            if u.src.stem == '01-clean':          # 前段が後段の入力を書き換える
                t = time.time() + 20
                os.utime(data / 'clean.csv', (t, t))
            return True

        with unittest.mock.patch.object(analysis, 'render', fake_render), \
                unittest.mock.patch.object(analysis.shutil, 'which',
                                           lambda name: '/usr/bin/' + name):
            n, ok = analysis.run(cfg, report=[])
        self.assertTrue(ok)
        self.assertEqual(ran, ['01-clean', '02-model'])
        self.assertEqual(n, 2)

    def _all_stale(self, extra):
        cfg = self.cfg(extra)
        analysis.write_stamp(cfg, {})             # 記録がない = 全部古い
        return cfg

    def _run(self, cfg, **kw):
        ran, report = [], []

        def fake_render(cfg_, u, rep, extra=()):
            ran.append(u.src.stem)
            return True
        with unittest.mock.patch.object(analysis, 'render', fake_render), \
                unittest.mock.patch.object(analysis.shutil, 'which',
                                           lambda name: '/usr/bin/' + name):
            analysis.run(cfg, report=report, **kw)
        return ran, report

    MANUAL = (", 'analysis': [{'src': 'analysis/01-clean.qmd', 'manual': True},"
              "{'src': 'analysis/02-model.qmd'}]")

    def test_build_skips_a_manual_qmd_and_says_so(self):
        """時間のかかる .qmd（manual）は、組むたびには実行しない。"""
        cfg = self._all_stale(self.MANUAL)
        ran, report = self._run(cfg, auto=True)
        self.assertEqual(ran, ['02-model'])
        self.assertTrue(any('01-clean' in r and 'manual' in r for r in report), report)

    def test_analysis_run_includes_manual_ones(self):
        cfg = self._all_stale(self.MANUAL)
        ran, _ = self._run(cfg)
        self.assertEqual(ran, ['01-clean', '02-model'])

    def test_a_named_qmd_runs_even_when_fresh(self):
        cfg = self.cfg(self.MANUAL)
        analysis.write_stamp(cfg, {analysis.key(cfg, u): {'newest': u.newest() + 100}
                                   for u in analysis.units(cfg)})
        for name in ('analysis/02-model.qmd', '02-model.qmd', '02-model'):
            ran, _ = self._run(cfg, names=[name])
            self.assertEqual(ran, ['02-model'], name)
        with self.assertRaises(SystemExit):
            analysis.pick(cfg, ['nope'])

    def test_status_json_carries_manual_and_stale(self):
        cfg = self._all_stale(self.MANUAL)
        with unittest.mock.patch.object(analysis, 'quarto_version', lambda: ''):
            got = analysis.status_json(cfg)
        rows = {r['key']: r for r in got['units']}
        self.assertTrue(rows['analysis/01-clean.qmd']['manual'])
        self.assertFalse(rows['analysis/02-model.qmd']['manual'])
        self.assertEqual(got['stale'], 2)
        self.assertIsNone(got['quarto'])

    def test_manual_must_be_a_bool(self):
        with self.assertRaises(SystemExit):
            analysis.units(self.cfg(", 'analysis': [{'src': 'a.qmd', 'manual': 'yes'}]"))


# =====================================================================
class Lint(unittest.TestCase):
    """原稿に手入力された分析結果らしき数値を見つける。"""

    def find(self, text: str, accepted=()) -> list:
        return lint.scan(text, lint.CONVENTIONAL | set(accepted))

    def kinds(self, text: str) -> set:
        return {kind for _, kind, _, _ in self.find(text)}

    def hits(self, text: str) -> list:
        return [hit for _, _, hit, _ in self.find(text)]

    def test_finds_a_coefficient(self):
        self.assertEqual(self.hits('係数は 0.342 だった。'), ['0.342'])

    def test_finds_sample_size_and_pvalue(self):
        self.assertEqual(self.kinds('N = 1,523 で p < .001 だった。'),
                         {'n', 'pvalue'})

    def test_finds_percentage(self):
        self.assertEqual(self.hits('支持率は 42.3% だった。'), ['42.3%'])

    def test_conventional_constants_pass(self):
        self.assertEqual(self.find('有意水準 0.05、臨界値 1.96 を用いる。'), [])

    def test_accepted_from_config_passes(self):
        self.assertEqual(self.find('理論値は 2.25 である。', ['2.25']), [])

    def test_section_numbers_pass(self):
        self.assertEqual(self.find('第3.2節を参照。'), [])

    def test_table_rows_pass(self):
        self.assertEqual(self.find('| x | 1.234 |'), [])

    def test_headings_pass(self):
        self.assertEqual(self.find('## 2.1 結果'), [])

    def test_doi_and_links_pass(self):
        self.assertEqual(self.find('DOI: 10.1093/jopart/mug030'), [])
        self.assertEqual(self.find('[出典](http://a.b/1.234) を見よ。'), [])

    def test_code_passes(self):
        self.assertEqual(self.find('`p < 0.001` と書く。'), [])
        self.assertEqual(self.find('```r\ncoef <- 0.342\n```\n'), [])

    def test_placeholders_pass(self):
        """{{coef:.3f}} の書式指定を数値と取り違えない。"""
        self.assertEqual(self.find('係数は {{coef_x:.3f}} である。'), [])

    def test_front_matter_passes_and_line_numbers_survive(self):
        text = ded("""
            ---
            date: 2026-01-01
            ---

            係数は 0.342 だった。
            """)
        found = self.find(text)
        self.assertEqual([f[2] for f in found], ['0.342'])
        self.assertEqual(found[0][0], 5)          # 元のファイルでの行番号

    def test_collect_walks_appendix_too(self):
        d = Path(tempfile.mkdtemp())
        try:
            (d / 'draft.md').write_text('本文 0.342\n', encoding='utf-8')
            (d / 'appendix.md').write_text('付録 0.811\n', encoding='utf-8')
            write_config(d, 
                "CONFIG = {'lang': 'ja', 'appendix': 'appendix.md'}",
                encoding='utf-8')
            cfg = config.load(d / 'octavo.toml')
            self.assertEqual({f.doc for f in lint.collect(cfg)},
                             {'paper', 'paper (appendix)'})
        finally:
            shutil.rmtree(d, ignore_errors=True)


# =====================================================================
class ValuesDiff(unittest.TestCase):
    """再推定で本文の数字がどう動いたか。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'assets' / 'values').mkdir(parents=True)
        write_config(self.d, 
            "CONFIG = {'lang': 'ja'}", encoding='utf-8')
        self.cfg = config.load(self.d / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def write(self, obj: dict) -> None:
        (self.d / 'assets' / 'values' / 'a.json').write_text(
            json.dumps(obj), encoding='utf-8')

    def test_no_snapshot_yet(self):
        taken, changed, added, removed = values.diff(self.cfg)
        self.assertEqual((taken, changed, added, removed), ('', [], [], []))

    def test_changed_added_removed(self):
        self.write({'n_obs': 1523, 'coef': 0.342, 'old': 1.0})
        values.snapshot(self.cfg)
        self.write({'n_obs': 1608, 'coef': 0.342, 'new': 2.0})
        taken, changed, added, removed = values.diff(self.cfg)
        self.assertTrue(taken)
        self.assertEqual(changed, [('n_obs', '1,523', '1,608')])
        self.assertEqual((added, removed), (['new'], ['old']))

    def test_change_below_the_printed_precision_is_not_a_change(self):
        """本文が 0.342 のままなら「変わっていない」。"""
        self.write({'coef': 0.34219})
        values.snapshot(self.cfg)
        self.write({'coef': 0.34211})
        _, changed, _, _ = values.diff(self.cfg)
        self.assertEqual(changed, [])

    def test_diff_against_a_git_tag(self):
        """R&R で要るのは「投稿した版」との比較。git のタグに乗せる。"""
        if not shutil.which('git'):
            self.skipTest('git がない')

        def git(*args):
            subprocess.run(['git', *args], cwd=self.d, capture_output=True)

        self.write({'n_obs': 1523, 'coef': 0.342, 'dropped': 1.0})
        git('init', '-q')
        git('config', 'user.email', 'a@b')
        git('config', 'user.name', 't')
        git('add', '-A')
        git('commit', '-qm', 'v1')
        git('tag', 'v1-submitted')
        self.write({'n_obs': 1608, 'coef': 0.342, 'added': 2.0})

        taken, changed, added, removed = values.diff(self.cfg, 'v1-submitted')
        self.assertEqual(taken, 'git v1-submitted')
        self.assertEqual(changed, [('n_obs', '1,523', '1,608')])
        self.assertEqual((added, removed), (['added'], ['dropped']))

    def test_unknown_git_ref_is_reported_not_raised_silently(self):
        if not shutil.which('git'):
            self.skipTest('git がない')
        subprocess.run(['git', 'init', '-q'], cwd=self.d, capture_output=True)
        with self.assertRaises(values.GitError):
            values.diff(self.cfg, 'no-such-tag')

    def test_snapshot_is_not_read_as_a_values_file(self):
        self.write({'n_obs': 1})
        values.snapshot(self.cfg)
        vals, warn = values.load(self.cfg)
        self.assertEqual(set(vals), {'n_obs'})
        self.assertEqual(warn, [])


# =====================================================================
class Audit(unittest.TestCase):
    """octavo check がまとめる検査。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p')
        self.root = self.d / 'p'
        self.cfg = config.load(self.root / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def items(self, cfg=None) -> dict:
        return {i.label: i for i in audit.collect(cfg or self.cfg)}

    def test_a_fresh_project_is_fatal_only_for_the_placeholder_values(self):
        # 仮の値のまま組むと本文に仮の数字が入るので、これは致命的。
        # それ以外で新品のプロジェクトが引っかかってはいけない。
        bad = [i.label for i in audit.collect(self.cfg) if not i.ok and i.fatal]
        self.assertEqual(bad, ['placeholder values'])

    def test_real_values_clear_the_placeholder_item(self):
        # octavo.R が書き直すと _placeholder ごと消える
        (self.root / 'assets' / 'values' / 'analysis.json').write_text(
            '{"_generated": "2026-09-18 10:00:00", "n_obs": 1523, '
            '"coef_x": 0.342, "p_x": "< .001"}', encoding='utf-8')
        cfg = config.load(self.root / 'octavo.toml')
        item = self.items(cfg)['placeholder values']
        self.assertTrue(item.ok)
        self.assertEqual([i.label for i in audit.collect(cfg)
                          if not i.ok and i.fatal], [])

    def test_template_leftovers_are_a_warning(self):
        item = self.items()['template leftovers']
        self.assertFalse(item.ok)
        self.assertFalse(item.fatal)
        self.assertTrue(any('paper.md' in l for l in item.lines))
        # 印を消せば黙る
        src = self.root / 'papers' / 'paper' / 'paper.md'
        src.write_text('\n'.join(l for l in src.read_text(encoding='utf-8')
                                 .splitlines() if 'octavo:example' not in l),
                       encoding='utf-8')
        left = {lo.file for lo in lint.leftovers(self.cfg)}
        self.assertNotIn('papers/paper/paper.md', left)

    def test_a_mark_named_in_prose_is_not_a_mark(self):
        # 英語のひな型は説明文で `octavo:example` と書くので、英語だけ数が多く出ていた
        src = self.root / 'papers' / 'paper' / 'paper.md'
        src.write_text('Blocks marked `octavo:example` are examples.\n', encoding='utf-8')
        self.assertNotIn('papers/paper/paper.md',
                         {lo.file for lo in lint.leftovers(self.cfg)})

    def test_placeholder_figures_are_a_warning(self):
        item = self.items()['placeholder figures and tables']
        self.assertFalse(item.ok)
        self.assertFalse(item.fatal)
        self.assertIn('assets/figures/trend.png', item.lines)
        self.assertIn('assets/tables/summary.typ', item.lines)       # 仮の表も
        # 本物の図に差し替えれば黙る（印は octavo init の書いたものにしかない）
        for ext in ('.png', '.pdf'):
            (self.root / 'assets' / 'figures' / f'trend{ext}').write_bytes(b'real figure')
        self.assertEqual([x for x in audit.placeholder_figures(self.cfg)
                          if x.startswith('assets/figures/')], [])

    def test_missing_figure_is_fatal(self):
        # 既定の形式は typst で、図は .pdf を使う（.png は Word 用）
        (self.root / 'assets' / 'figures' / 'trend.pdf').unlink()
        item = self.items()['figure files']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)

    def test_missing_citation_key_is_fatal(self):
        p = self.root / PAPER_MD
        p.write_text(p.read_text(encoding='utf-8').replace('@yamada2020',
                                                           '@nosuch2020'),
                     encoding='utf-8')
        item = self.items(config.load(self.root / 'octavo.toml'))['citation keys']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)

    def test_unresolved_value_is_fatal(self):
        p = self.root / PAPER_MD
        p.write_text(p.read_text(encoding='utf-8') + '\n{{nope}}\n',
                     encoding='utf-8')
        item = self.items()['{{…}} in the text']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)

    def test_raw_numbers_are_a_warning_not_fatal(self):
        p = self.root / PAPER_MD
        p.write_text(p.read_text(encoding='utf-8') + '\n係数は 0.342 だった。\n',
                     encoding='utf-8')
        item = self.items()['hand-typed numbers']
        self.assertFalse(item.ok)
        self.assertFalse(item.fatal)

    def test_a_missing_analysis_table_is_fatal(self):
        # 本文の `: 記述統計 {#tbl-summary}` は assets/tables/summary.* を差し込む
        self.assertTrue(self.items()['table files'].ok)
        (self.root / 'assets' / 'tables' / 'summary.typ').unlink()
        item = self.items()['table files']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)
        self.assertTrue(any(line.endswith('summary.typ') for line in item.lines))

    def test_a_reference_to_no_label_is_fatal(self):
        self.assertTrue(self.items()['cross-references'].ok)
        p = self.root / PAPER_MD
        p.write_text(p.read_text(encoding='utf-8').replace('@fig-trend', '@fig-gone'),
                     encoding='utf-8')
        item = self.items(config.load(self.root / 'octavo.toml'))['cross-references']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)


# =====================================================================
class Bundle(unittest.TestCase):
    """投稿用にまとめ直す。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p')
        self.root = self.d / 'p'
        self.cfg = config.load(self.root / 'octavo.toml')
        out = self.cfg.out_dir('latex', self.cfg.document('paper'))
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text(
            '\\includegraphics[width=1.0\\textwidth]'
            '{../../../assets/figures/trend.pdf}\n'
            '\\inputtable{../../../assets/tables/summary}\n', encoding='utf-8')
        (out / 'abstract.tex').write_text('要旨。\n', encoding='utf-8')
        (self.root / 'assets' / 'tables' / 'summary.tex').write_text(
            '\\begin{table}\\end{table}\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_paths_are_flattened_and_assets_collected(self):
        dest = self.d / 'out'
        res = bundle.collect(self.cfg, 'latex', dest, self.cfg.document('paper'))
        self.assertTrue(res.ok, '\n'.join(res.report))
        names = {p.name for p in res.files}
        self.assertLessEqual({'body.tex', 'trend.pdf', 'summary.tex',
                              'literature.bib'}, names)
        body = (dest / 'body.tex').read_text(encoding='utf-8')
        self.assertIn('{trend.pdf}', body)
        self.assertIn('{summary}', body)
        self.assertNotIn('../../', body)

    def test_main_tex_does_not_overwrite_the_flattened_body(self):
        """main.tex の \\input{body} が、書き換え済みの body.tex を潰さない。"""
        dest = self.d / 'out'
        bundle.collect(self.cfg, 'latex', dest, self.cfg.document('paper'))
        self.assertNotIn('../../',
                         (dest / 'body.tex').read_text(encoding='utf-8'))

    def test_macro_definitions_and_comments_are_not_followed(self):
        """main.tex の \\newcommand や説明コメントを参照として拾わない。"""
        res = bundle.collect(self.cfg, 'latex', self.d / 'out', self.cfg.document('paper'))
        self.assertFalse([r for r in res.report if 'xxx' in r or '#1' in r],
                         '\n'.join(res.report))

    def test_optional_include_may_be_absent(self):
        """main.tex の \\IfFileExists{abstract.tex} はなくても欠落にしない。"""
        (self.cfg.out_dir('latex', self.cfg.document('paper')) / 'abstract.tex').unlink()
        res = bundle.collect(self.cfg, 'latex', self.d / 'out', self.cfg.document('paper'))
        self.assertTrue(res.ok, '\n'.join(res.report))

    def test_missing_reference_is_reported(self):
        (self.root / 'assets' / 'figures' / 'trend.pdf').unlink()
        res = bundle.collect(self.cfg, 'latex', self.d / 'out', self.cfg.document('paper'))
        self.assertFalse(res.ok)
        self.assertTrue(any('[missing]' in r for r in res.report))

    def test_typst_comment_lines_are_not_followed(self):
        """main.typ の `// #include "appendix.typ"` を辿ると、付録がないだけで欠落になる。"""
        text, refs = be.get('typst').flatten_assets(
            '// #include "appendix.typ"\n#include "body.typ"\n'
            '#image("../../../assets/figures/a.png")\n')
        self.assertEqual(refs, ['body.typ', '../../../assets/figures/a.png'])
        self.assertIn('// #include "appendix.typ"', text)

    def test_which_paper_to_bundle(self):
        self.assertEqual(bundle.pick_paper(self.cfg, None).name, 'paper')
        scaffold.new(self.root / 'octavo.toml', 'paper', 'second', quiet=True)
        scaffold.new(self.root / 'octavo.toml', 'slides', 'talk', quiet=True)
        cfg = config.load(self.root / 'octavo.toml')
        with self.assertRaises(SystemExit):
            bundle.pick_paper(cfg, None)                  # 2本あるなら名前が要る
        self.assertEqual(bundle.pick_paper(cfg, 'second').name, 'second')

    def test_no_build_output_is_reported_not_raised(self):
        shutil.rmtree(self.cfg.out_dir('latex', self.cfg.document('paper')))
        res = bundle.collect(self.cfg, 'latex', self.d / 'out', self.cfg.document('paper'))
        self.assertFalse(res.ok)
        self.assertTrue(any('no output at' in r for r in res.report))


# =====================================================================
class QmdOnly(unittest.TestCase):
    """原稿がなく、.qmd だけで使うプロジェクト（レポート・課題）。

    .qmd の出力（Quarto がいつもどおり隣に書くもの）そのものが提出物なので、
    原稿がないことは問題にしない。
    """

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(), example=False, analysis=False)
        (self.root / 'analysis').mkdir()
        (self.root / 'analysis' / 'mine.qmd').write_text(
            '---\ntitle: mine\nformat: html\n---\n\n```{r}\n1 + 1\n```\n', encoding='utf-8')
        self.cfg = config.load(self.root / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_no_manuscript_is_not_fatal_when_there_is_a_qmd(self):
        items = audit.collect(self.cfg)
        row = next(i for i in items if i.label == 'manuscript')
        self.assertTrue(row.ok)
        self.assertFalse([i for i in items if i.fatal and not i.ok])
        # 値を書かない .qmd では、環境の記録（_session）の行は出さない
        self.assertFalse([i for i in items if i.label == 'environment record'])

    def test_no_manuscript_and_no_qmd_is_still_fatal(self):
        (self.root / 'analysis' / 'mine.qmd').unlink()
        items = audit.collect(config.load(self.root / 'octavo.toml'))
        row = next(i for i in items if i.label == 'manuscript')
        self.assertFalse(row.ok)
        self.assertTrue(row.fatal)

    def test_build_ends_cleanly(self):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(['build', '--no-analysis', '-c', str(self.root / 'octavo.toml')])
        self.assertEqual(code, 0)

    def test_quarto_output_stays_out_of_the_replication_package(self):
        a = self.root / 'analysis'
        (a / 'mine.html').write_text('<html></html>', encoding='utf-8')
        (a / 'mine_files').mkdir()
        (a / 'mine_files' / 'x.png').write_bytes(b'')
        (a / 'notes.pdf').write_bytes(b'%PDF')          # .qmd の出力ではない
        res = bundle.replication(self.cfg, self.d / 'rep')
        names = sorted(p.relative_to(self.d / 'rep').as_posix() for p in res.files
                       if p.relative_to(self.d / 'rep').parts[0] == 'analysis')
        self.assertEqual(names, ['analysis/mine.qmd', 'analysis/notes.pdf'])

    def test_quarto_working_folders_are_ignored_at_any_depth(self):
        lines = (ROOT / 'templates' / 'project' / 'en' / 'gitignore').read_text(
            encoding='utf-8').splitlines()
        self.assertIn('.quarto/', lines)
        self.assertNotIn('/.quarto/', lines)
        self.assertIn('analysis/*.html', lines)


class SystemLibraries(unittest.TestCase):
    """R のパッケージが読み込むシステムのライブラリ（Linux）。

    Posit Package Manager の igraph は GLPK とつないでビルドされていて、libglpk.so.40 が
    なければ入っても読み込めない（quanteda.textplots も巻き添えになる）。
    setup.sh が入れ、doctor が見て、分析が失敗したら apt の行を出す。
    """

    def test_setup_installs_glpk(self):
        text = (paths.REPO / 'setup.sh').read_text(encoding='utf-8')
        loop = text[text.index('RPKGS=(r-base r-base-dev)'):]
        loop = loop[:loop.index('done')]
        self.assertIn('libglpk-dev', loop)
        for _, apt, _ in analysis.R_SYSLIBS:
            self.assertIn(apt, loop)

    def ldconfig(self, out):
        return unittest.mock.patch.object(doctor, '_run', return_value=(0, out))

    def test_doctor_finds_a_missing_library(self):
        out = ('123 libs found in cache\n'
               '\tlibxml2.so.2 (libc6,x86-64) => /lib/x86_64-linux-gnu/libxml2.so.2\n')
        with self.ldconfig(out), unittest.mock.patch.object(
                doctor.shutil, 'which', return_value='/sbin/ldconfig'):
            ok, detail = doctor.r_syslibs_state()
        self.assertFalse(ok)
        self.assertIn('libglpk', detail)
        self.assertIn('igraph', detail)
        self.assertEqual([a for _, a, _ in doctor.LAST_R_SYSLIBS], ['libglpk-dev'])
        out += '\tlibglpk.so.40 (libc6,x86-64) => /lib/x86_64-linux-gnu/libglpk.so.40\n'
        with self.ldconfig(out), unittest.mock.patch.object(
                doctor.shutil, 'which', return_value='/sbin/ldconfig'):
            self.assertTrue(doctor.r_syslibs_state()[0])
        self.assertEqual(doctor.LAST_R_SYSLIBS, [])

    def test_not_checked_counts_as_fine(self):
        """macOS / Windows では調べないので、拡張機能に「足りない」と言わない。"""
        self.assertTrue(doctor._ok({}, 'r_syslibs'))
        self.assertFalse(doctor._ok({}, 'renv'))
        self.assertFalse(doctor._ok({'r_syslibs': (False, '')}, 'r_syslibs'))

    def test_a_failed_render_names_the_apt_package(self):
        out = ("Error: package or namespace load failed for 'quanteda.textplots':\n"
               " .onLoad failed in loadNamespace() for 'igraph', details:\n"
               "  unable to load shared object '/x/igraph/libs/igraph.so':\n"
               "  libglpk.so.40: cannot open shared object file: No such file or directory\n")
        with unittest.mock.patch.object(analysis.sys, 'platform', 'linux'):
            notes = analysis.syslib_notes(out)
            self.assertEqual(len(notes), 1)
            self.assertIn('sudo apt install libglpk-dev', notes[0])
            other = analysis.syslib_notes('libfoo.so.3: cannot open shared object file')
            self.assertIn('apt-file search libfoo.so.3', other[0])
            self.assertEqual(analysis.syslib_notes('Error: object x not found'), [])
        with unittest.mock.patch.object(analysis.sys, 'platform', 'darwin'):
            self.assertEqual(analysis.syslib_notes(out), [])


class OctavoRFromEitherFolder(unittest.TestCase):
    """.qmd の最初のチャンクは、Render（作業フォルダ analysis/）でも、チャンクだけの実行
    （VS Code の Run Cell など。作業フォルダはプロジェクトの直下）でも octavo.R を読む。"""

    def setup_chunk(self, qmd: Path) -> str:
        text = qmd.read_text(encoding='utf-8')
        start = text.index('```{r}')
        body = text[start:text.index('```', start + 6)]
        return '\n'.join(ln for ln in body.splitlines()[1:] if not ln.startswith('#'))

    def test_every_template_looks_in_both(self):
        for lang in ('ja', 'en'):
            for rel in ('analysis.qmd', 'example/analysis.qmd'):
                code = self.setup_chunk(paths.templates_dir() / 'manuscripts' / lang / rel)
                self.assertIn('file.exists("octavo.R")', code, (lang, rel))
                self.assertIn('file.path("analysis", "octavo.R")', code, (lang, rel))

    @unittest.skipUnless(HAVE_R, 'R が要る')
    def test_it_loads_from_the_project_folder_and_from_analysis(self):
        d = Path(tempfile.mkdtemp())
        try:
            root = make_project(d / 'p', docs=(), example=False)
            qmd = next((root / 'analysis').glob('*.qmd'))
            script = d / 'chunk.R'
            script.write_text(self.setup_chunk(qmd) + '\ncat("OV", exists("ov_value"), "\\n")\n',
                              encoding='utf-8')
            env = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
            for cwd in (root, root / 'analysis'):
                r = subprocess.run(['Rscript', '--vanilla', str(script)], cwd=str(cwd), env=env,
                                   capture_output=True, text=True, encoding='utf-8')
                self.assertIn('OV TRUE', r.stdout, (cwd, r.stderr))
        finally:
            shutil.rmtree(d, ignore_errors=True)


class ValuesOutsideARender(unittest.TestCase):
    """チャンク（セル）だけを実行したとき、ov_value() は値を書かない。どの .qmd か
    分からないので別の名前のファイルに書くと、Render した本来の値と同じ名前で並び、
    試しに実行した値のほうが本文に入ってしまう。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        write_config(self.d, 'CONFIG = {}\n', encoding='utf-8')

    def values(self):
        return sorted(p.name for p in (self.d / 'assets' / 'values').glob('*.json')) \
            if (self.d / 'assets' / 'values').is_dir() else []

    def test_python_shows_the_value_and_writes_nothing(self):
        r = run_helper(self.d, 'ov_value("n_obs", 12)', qmd='')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('n_obs = 12', r.stdout)
        self.assertEqual(self.values(), [])
        # Quarto を通せば、その .qmd の名前のファイルに書く
        run_helper(self.d, 'ov_value("n_obs", 12)', qmd='model.qmd')
        self.assertEqual(self.values(), ['model.json'])

    @unittest.skipUnless(HAVE_R, 'R が要る')
    def test_r_shows_the_value_and_writes_nothing(self):
        helper = (paths.templates_dir() / 'analysis/common/analysis/octavo.R').as_posix()
        env = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
        r = subprocess.run(['Rscript', '--vanilla', '-e',
                            f'source("{helper}"); ov_value("n_obs", 12L)'],
                           cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('n_obs = 12', r.stderr)
        self.assertEqual(self.values(), [])
        # 名前を渡せば書く（options(octavo.values = …)）
        subprocess.run(['Rscript', '--vanilla', '-e',
                        f'options(octavo.values = "model"); source("{helper}"); ov_value("n_obs", 12L)'],
                       cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(self.values(), ['model.json'])


class MissingRPackages(unittest.TestCase):
    """.qmd が使っているのに入っていない R のパッケージを入れる。

    octavo env は毎回（記録を戻したあとに）足りないものを入れ、分析が失敗したときは
    その .qmd の分を入れて1回だけやり直す。R と renv は使わず、入れる部分を差し替える。
    """

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(), example=False, analysis=False)
        (self.root / 'analysis').mkdir()
        self.qmd = self.root / 'analysis' / 'a.qmd'
        self.qmd.write_text('---\ntitle: a\n---\n\n```{r}\nlibrary(praise)\n```\n',
                            encoding='utf-8')
        (self.root / 'renv').mkdir()
        (self.root / 'renv' / 'activate.R').write_text('', encoding='utf-8')
        self.cfg = config.load(self.root / 'octavo.toml')
        self.u = analysis.units(self.cfg)[0]
        self.calls = 0

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def render(self, *results):
        it = iter(results)

        def fake(cfg, u, report, extra=()):
            self.calls += 1
            ok = next(it)
            report.append('ran' if ok else 'failed')
            return ok
        return unittest.mock.patch.object(analysis, 'render', fake)

    def test_installs_and_runs_again(self):
        with self.render(False, True), unittest.mock.patch.object(
                envsetup, 'install_missing', return_value=(['praise'], [])) as inst:
            report: list = []
            self.assertTrue(analysis.render_installing(self.cfg, self.u, report))
        inst.assert_called_once()
        self.assertEqual(self.calls, 2)
        self.assertNotIn('failed', report)              # 最初の失敗は報告しない
        self.assertTrue(any('praise' in r for r in report))

    def test_nothing_missing_keeps_the_first_failure(self):
        with self.render(False), unittest.mock.patch.object(
                envsetup, 'install_missing', return_value=([], [])):
            report: list = []
            self.assertFalse(analysis.render_installing(self.cfg, self.u, report))
        self.assertEqual(self.calls, 1)
        self.assertIn('failed', report)

    def test_what_cannot_be_installed_is_named(self):
        with self.render(False), unittest.mock.patch.object(
                envsetup, 'install_missing', return_value=([], ['nothere'])):
            report: list = []
            self.assertFalse(analysis.render_installing(self.cfg, self.u, report))
        self.assertTrue(any('renv::install("nothere")' in r for r in report))

    def test_python_and_no_renv_are_left_alone(self):
        self.qmd.write_text('```{python}\nimport x\n```\n', encoding='utf-8')
        with self.render(False), unittest.mock.patch.object(envsetup, 'install_missing') as inst:
            self.assertFalse(analysis.render_installing(self.cfg, self.u, []))
        inst.assert_not_called()
        self.qmd.write_text('```{r}\nlibrary(x)\n```\n', encoding='utf-8')
        (self.root / 'renv' / 'activate.R').unlink()
        self.calls = 0
        with self.render(False), unittest.mock.patch.object(envsetup, 'install_missing') as inst:
            report: list = []
            self.assertFalse(analysis.render_installing(self.cfg, self.u, report))
        inst.assert_not_called()
        self.assertTrue(any('octavo env' in r for r in report))

    def test_the_r_output_is_read_even_after_a_progress_bar(self):
        out = '\x1b[?25l  (0/1) Downloading\x1b[?25h\nOCTAVO-INSTALLED: a b \nOCTAVO-FAILED: c \n'
        self.assertEqual(envsetup._installed_lines(out), (['a', 'b'], ['c']))
        self.assertEqual(envsetup._installed_lines('\x1b[?25hOCTAVO-INSTALLED: a\n'), (['a'], []))

    def test_env_installs_what_the_project_uses(self):
        self.assertIn('octavo_missing(".")', envsetup.R_SCRIPT)
        self.assertIn('renv::snapshot', envsetup.MISSING_SCRIPT)

    def test_a_failure_says_to_look_at_compiling_and_shows_the_end_of_the_output(self):
        """CRAN にあるのに入らないのは、ソースからのコンパイルの失敗が多い。「CRAN にない？」と
        言わず、Linux では ビルド済み（PPM）かビルド用のツールを案内し、R の出力の終わりを見せる。"""
        envsetup.LAST_OUTPUT[:] = ['line 1', 'ERROR: compilation failed for package \'igraph\'']
        with self.render(False), unittest.mock.patch.object(
                envsetup, 'install_missing', return_value=([], ['quanteda.textplots'])), \
                unittest.mock.patch.object(analysis.sys, 'platform', 'linux'):
            report: list = []
            self.assertFalse(analysis.render_installing(self.cfg, self.u, report))
        text = '\n'.join(report)
        self.assertNotIn('not on CRAN?', text)
        self.assertIn('compiling it from source', text)
        self.assertIn('libglpk-dev', text)
        self.assertIn("compilation failed for package 'igraph'", text)
        # Linux でなければ apt の案内は出ない
        with self.render(False), unittest.mock.patch.object(
                envsetup, 'install_missing', return_value=([], ['x'])), \
                unittest.mock.patch.object(analysis.sys, 'platform', 'darwin'):
            report = []
            analysis.render_installing(self.cfg, self.u, report)
        self.assertNotIn('libglpk-dev', '\n'.join(report))

    @unittest.skipUnless(HAVE_R, 'R が要る')
    def test_an_unset_cran_means_ready_made_packages_on_linux(self):
        """repos が未設定のとき、Linux では Posit Package Manager（ビルド済み）、つながらない・
        Linux でないなら cloud.r-project.org。設定済みの repos はそのまま。"""
        def choose(prefix: str) -> str:
            code = prefix + envsetup.R_REPOS + 'cat(octavo_repos()[["CRAN"]], "\\n")\n'
            with tempfile.NamedTemporaryFile('w', suffix='.R', delete=False, encoding='utf-8') as fh:
                fh.write(code)
            try:
                r = subprocess.run(['Rscript', '--vanilla', fh.name], capture_output=True,
                                   text=True, encoding='utf-8')
            finally:
                os.unlink(fh.name)
            return r.stdout.strip()
        up = 'curlGetHeaders <- function(...) structure(character(), status = 200L)\n'
        down = 'curlGetHeaders <- function(...) stop("offline")\n'
        self.assertEqual(choose(down), 'https://cloud.r-project.org')
        self.assertEqual(choose(up + 'options(repos = c(CRAN = "https://example.org/cran"))\n'),
                         'https://example.org/cran')
        if sys.platform.startswith('linux'):
            self.assertEqual(choose(up), 'https://packagemanager.posit.co/cran/latest')

    def test_both_r_scripts_choose_the_source_the_same_way(self):
        for code in (envsetup.R_FUNCTIONS, envsetup.R_EDITOR_SCRIPT):
            self.assertIn('octavo_repos()', code)
            self.assertNotIn('repos <- c(CRAN = "https://cloud.r-project.org")', code)
        # PPM の URL は renv が Linux 用に書き換えるので、記録（renv.lock）には Mac でも使える形が残る
        self.assertIn('packagemanager.posit.co/cran/latest', envsetup.R_REPOS)
        self.assertNotIn('__linux__', envsetup.R_REPOS)

    def test_doctor_notices_a_source_only_cran_on_linux(self):
        def state(out: str):
            fake = unittest.mock.Mock(stdout=out, stderr='', returncode=0)
            with unittest.mock.patch.object(doctor.subprocess, 'run', return_value=fake):
                return doctor.r_repos_state()
        ok, _ = state('OCTAVO-REPOS: https://packagemanager.posit.co/cran/latest\n')
        self.assertTrue(ok)
        self.assertEqual(doctor.LAST_R_REPOS, [])
        ok, _ = state('OCTAVO-REPOS: @CRAN@\n')
        self.assertTrue(ok)
        ok, detail = state('OCTAVO-REPOS: https://cloud.r-project.org\n')
        self.assertFalse(ok)
        self.assertEqual(doctor.LAST_R_REPOS, ['https://cloud.r-project.org'])
        self.assertIn('cloud.r-project.org', detail)
        doctor.LAST_R_REPOS.clear()


class ReplicationLanguage(unittest.TestCase):
    """再現用パッケージの言語。Octavo は訳さず、翻訳ファイルの行を複製に当てるだけ。"""
    QMD = ('---\ntitle: "題"\n---\n\n本文です。\n\n```{r}\n# 準備\nx <- 1  # 説明\n'
           'y <- d[d$k == "本会議", ]\n```\n')

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        make_project(self.d / 'p')
        self.cfg = config.load(self.d / 'p' / 'octavo.toml')
        self.q = self.d / 'p' / 'analysis' / 'analysis.qmd'
        self.q.write_text(self.QMD, encoding='utf-8')
        self.table = self.d / 'p' / 'analysis' / 'replication' / 'analysis.en.json'
        self.n = 0

    def package(self, **kw):
        self.n += 1
        return bundle.replication(self.cfg, self.d / f'out{self.n}', **kw)

    def text(self, res, rel='analysis/analysis.qmd'):
        return (res.out / rel).read_text(encoding='utf-8')

    def test_lines_are_sorted_by_how_safe_they_are_to_translate(self):
        got = translate.classify(self.QMD)
        self.assertEqual(got['prose'], ['title: "題"', '本文です。'])
        self.assertEqual(got['comments'], ['# 準備', 'x <- 1  # 説明'])
        self.assertEqual(got['code'], ['y <- d[d$k == "本会議", ]'])

    def test_english_is_the_default_and_ja_translates_nothing(self):
        self.assertIn('再現用パッケージ', self.text(self.package(lang='ja'), 'README.md'))
        self.assertFalse(self.table.exists())
        res = self.package()
        self.assertIn('Replication package', self.text(res, 'README.md'))
        self.assertIn('本文です', self.text(res))
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文です。'], '')

    def test_scripts_are_listed_for_translation_too(self):
        script = self.d / 'p' / 'analysis' / 'tools.R'
        script.write_text('# 準備\nx <- "本会議"\ny <- 1  # 説明\n', encoding='utf-8')
        self.package()
        path = self.d / 'p' / 'analysis' / 'replication' / 'tools.R.en.json'
        table = json.loads(path.read_text(encoding='utf-8'))
        self.assertEqual(sorted(table['comments']), ['# 準備', 'y <- 1  # 説明'])
        self.assertEqual(list(table['code']), ['x <- "本会議"'])
        table['comments']['# 準備'] = '# Setup'
        path.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        res = self.package()
        self.assertIn('# Setup', self.text(res, 'analysis/tools.R'))
        self.assertIn('# 準備', script.read_text(encoding='utf-8'))

    def test_the_helpers_the_package_ships_are_in_english(self):
        res = self.package()
        for rel in ('analysis/octavo.R',):
            self.assertFalse(translate.has_japanese(self.text(res, rel)), rel)
        for p in ('common/analysis/octavo.R', 'python/analysis/octavo_helper.py'):
            text = (ROOT / 'templates' / 'analysis' / p).read_text(encoding='utf-8')
            self.assertFalse(translate.has_japanese(text), p)

    def test_an_older_japanese_helper_is_listed_unless_standalone_removes_it(self):
        helper = self.d / 'p' / 'analysis' / 'octavo.R'
        helper.write_text(helper.read_text(encoding='utf-8') + '# 古い説明\n', encoding='utf-8')
        path = self.d / 'p' / 'analysis' / 'replication' / 'octavo.R.en.json'
        self.q.write_text('Text.\n\n```{r}\nov_value("n", 1)\n```\n', encoding='utf-8')
        self.package(standalone=True)
        self.assertFalse(path.exists())
        self.package()
        self.assertIn('# 古い説明', path.read_text(encoding='utf-8'))

    def test_settings_lose_their_japanese_comments_but_keep_working(self):
        config_file = self.d / 'p' / 'octavo.toml'
        original = config_file.read_text(encoding='utf-8')
        config_file.write_text('# 日本語の説明\nslides_accent = "#ffffff"  # 色\n' + original
                               + '\n[inputs]\nprep = "../調査"  # 前の調査\n', encoding='utf-8')
        self.cfg = config.load(config_file)
        res = self.package()
        got = self.text(res, 'octavo.toml')
        self.assertNotIn('日本語の説明', got)
        self.assertNotIn('前の調査', got)
        self.assertIn('slides_accent = "#ffffff"\n', got)
        self.assertIn('prep = "../調査"', got)
        self.assertEqual(tomllib.loads(got)['slides_accent'], '#ffffff')
        self.assertIn('日本語の説明', config_file.read_text(encoding='utf-8'))
        table = self.d / 'p' / 'analysis' / 'replication' / 'package.en.json'
        filled = json.loads(table.read_text(encoding='utf-8'))
        filled['code']['prep = "../調査"'] = 'prep = "../survey"'
        table.write_text(json.dumps(filled, ensure_ascii=False), encoding='utf-8')
        self.assertIn('prep = "../survey"', self.text(self.package(), 'octavo.toml'))

    def test_notes_octavo_wrote_become_english_and_the_rest_is_reported(self):
        tables = Path(self.cfg['table_dir'])
        (tables / 'old.typ').write_text('// octavo.R の ov_table() が作ったファイル。手で直さない。\n#table()\n',
                                        encoding='utf-8')
        (tables / 'hand.md').write_text('<!-- octavo が hand.csv から作ったファイル。手で直さない（hand.csv を直す）。 -->\n\n| a |\n',
                                        encoding='utf-8')
        (tables / 'label.md').write_text('| 都道府県 |\n', encoding='utf-8')
        requirements = self.d / 'p' / 'requirements.txt'
        requirements.write_text('# 説明\npandas==2.0  # 表\n', encoding='utf-8')
        res = self.package()
        self.assertEqual(self.text(res, 'requirements.txt'), 'pandas==2.0\n')
        self.assertIn('# 説明', requirements.read_text(encoding='utf-8'))
        self.assertIn('Written by ov_table() in octavo.R', self.text(res, tables.relative_to((self.d / 'p').resolve()).as_posix() + '/old.typ'))
        self.assertIn('Written by octavo from hand.csv', self.text(res, tables.relative_to((self.d / 'p').resolve()).as_posix() + '/hand.md'))
        said = '\n'.join(res.report)
        self.assertIn('label.md (1)', said)
        self.assertNotIn('old.typ', said)
        hashes = json.loads(self.text(res, 'data/HASHES.json'))
        self.assertFalse(translate.has_japanese(hashes['_note']))

    def test_translated_lines_reach_only_the_package(self):
        res = self.package(lang='en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文です。'], '')
        self.assertIn('本文です', self.text(res))          # 訳がなければそのまま
        table['prose']['本文です。'] = 'The text.'
        table['comments']['# 準備'] = '# Setup'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        res = self.package(lang='en')
        got = self.text(res)
        self.assertIn('The text.', got)
        self.assertIn('\n# Setup\n', got)
        self.assertIn('"本会議"', got)                     # データと照合する文字列は、空のままなら残る
        self.assertEqual(self.q.read_text(encoding='utf-8'), self.QMD)
        self.assertFalse((res.out / 'analysis' / 'replication').exists())

    def test_a_changed_line_comes_back_as_to_do(self):
        self.package(lang='en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        table['prose']['本文です。'] = 'The text.'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        self.q.write_text(self.QMD.replace('本文です。', '本文を直した。'), encoding='utf-8')
        res = self.package(lang='en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文を直した。'], '')
        self.assertIn('本文を直した。', self.text(res))
        self.assertTrue(any('1' in line and 'replication/analysis.en.json' in line and '.qmd' in line
                            for line in res.report[-3:]))

    def test_the_translation_goes_in_before_the_helpers_come_out(self):
        self.q.write_text('Text.\n\n```{r}\n# 準備\nov_value("n", 1)\n```\n', encoding='utf-8')
        self.package(lang='en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        table['comments']['# 準備'] = '# Setup'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        got = self.text(self.package(lang='en', standalone=True))
        self.assertIn('# Setup', got)
        self.assertNotIn('ov_value', got)

    def test_only_a_replication_package_has_a_language(self):
        with self.assertRaises(SystemExit):
            bundle.run(self.cfg, lang='en')
        with self.assertRaises(SystemExit):
            bundle.run(self.cfg, verify=True)

    def test_a_broken_translation_file_stops_with_its_name(self):
        self.table.parent.mkdir(parents=True)
        self.table.write_text('{', encoding='utf-8')
        with self.assertRaises(SystemExit) as got:
            self.package(lang='en')
        self.assertIn('analysis.en.json', str(got.exception))


class BundleOutput(unittest.TestCase):
    """出力先にある、Octavo が作ったのではないものを消さない。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        make_project(self.d / 'p')
        self.root = (self.d / 'p').resolve()
        self.cfg = config.load(self.root / 'octavo.toml')

    def package(self, **kw):
        with contextlib.redirect_stdout(io.StringIO()):
            return bundle.run(self.cfg, as_replication=True, **kw)

    def mine(self, rel):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('mine', encoding='utf-8')
        return path

    def test_the_default_zip_leaves_a_folder_of_the_same_name(self):
        kept = self.mine('replication/notes.txt')
        self.assertEqual(self.package(), 0)
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')
        self.assertTrue(zipfile.is_zipfile(self.root / 'replication.zip'))

    def test_a_zip_named_after_a_project_folder_leaves_that_folder(self):
        kept = self.mine('data/mine.csv')
        self.assertEqual(self.package(out='data.zip'), 0)
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')
        self.assertTrue((self.root / 'analysis' / 'analysis.qmd').is_file())

    def test_the_project_and_what_holds_it_cannot_be_the_output(self):
        for out in ('.', '..', str(self.root)):
            with self.assertRaises(SystemExit):
                self.package(as_dir=True, out=out)
        self.assertTrue((self.root / 'octavo.toml').is_file())

    def test_a_folder_octavo_did_not_write_is_refused(self):
        kept = self.mine('rep/notes.txt')
        with self.assertRaises(SystemExit) as got:
            self.package(as_dir=True, out='rep')
        self.assertIn('rep', str(got.exception))
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')

    def test_octavos_own_folder_is_made_again_until_something_is_added(self):
        self.assertEqual(self.package(as_dir=True, out='rep'), 0)
        stale = self.root / 'rep' / 'README.md'
        stale.write_text('old', encoding='utf-8')
        self.assertEqual(self.package(as_dir=True, out='rep'), 0)
        self.assertNotEqual(stale.read_text(encoding='utf-8'), 'old')
        kept = self.mine('rep/added.txt')
        with self.assertRaises(SystemExit):
            self.package(as_dir=True, out='rep')
        self.assertTrue(kept.is_file())

    def test_a_file_that_is_not_a_zip_is_not_overwritten(self):
        cfg_file = self.root / 'octavo.toml'
        before = cfg_file.read_bytes()
        with self.assertRaises(SystemExit):
            self.package(out='octavo.toml')
        self.assertEqual(cfg_file.read_bytes(), before)
        with self.assertRaises(SystemExit):
            self.package(as_dir=True, out='octavo.toml')

    def test_a_zip_is_replaced_and_no_work_folder_is_left(self):
        self.assertEqual(self.package(), 0)
        self.assertEqual(self.package(), 0)
        self.assertFalse((self.root / 'replication').exists())

    def test_a_failed_verify_makes_no_zip_and_says_why(self):
        out = io.StringIO()
        with unittest.mock.patch.object(bundle.transmod, 'verify', return_value=False), contextlib.redirect_stdout(out):
            self.assertEqual(bundle.run(self.cfg, as_replication=True, verify=True), 1)
        self.assertFalse((self.root / 'replication.zip').exists())
        self.assertIn('--verify', out.getvalue())
        self.assertNotIn('anonymis', out.getvalue())


class ReplicationSteps(unittest.TestCase):
    """手順書の「環境を作る」と「実行する」。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        make_project(self.d / 'p')
        self.root = self.d / 'p'
        self.cfg = config.load(self.root / 'octavo.toml')
        self.q = self.root / 'analysis' / 'fetch.qmd'
        self.q.write_text('---\ntitle: f\noctavo:\n  manual: true\n---\n\n```{r}\nx <- 1\n```\n', encoding='utf-8')
        self.cfg = config.load(self.root / 'octavo.toml')

    def readme(self, **kw):
        res = bundle.replication(self.cfg, self.d / 'out', **kw)
        return (res.out / 'README.md').read_text(encoding='utf-8')

    def test_a_manual_analysis_is_shown_apart_and_not_in_the_steps(self):
        for standalone in (False, True):
            text = self.readme(standalone=standalone)
            self.assertNotIn('@@', text)
            self.assertIn('    quarto render analysis/analysis.qmd', text)
            self.assertNotIn('quarto render analysis/fetch.qmd', text)
            self.assertIn('- `analysis/fetch.qmd`', text)
            self.assertNotIn('analysis/*.qmd', text)
            shutil.rmtree(self.d / 'out')

    def test_the_recorded_versions_can_be_restored(self):
        self.assertNotIn('renv::restore', self.readme())
        shutil.rmtree(self.d / 'out')
        (self.root / 'renv.lock').write_text('{}', encoding='utf-8')
        text = self.readme()
        self.assertLess(text.index('renv::activate()'), text.index('renv::restore(prompt = FALSE)'))
        self.assertNotIn('pip install', text)

    def test_quarto_settings_travel_with_the_package(self):
        (self.root / '_quarto.yml').write_text('project:\n  type: default\n', encoding='utf-8')
        res = bundle.replication(self.cfg, self.d / 'out')
        self.assertTrue((res.out / '_quarto.yml').is_file())


class ExtensionSaveAll(unittest.TestCase):
    """「すべて保存」: 別のプロジェクトの .qmd も、そのファイルのプロジェクトで組み直す。"""

    def test_the_project_comes_from_the_saved_file(self):
        src = (ROOT / 'vscode-extension' / 'src' / 'qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIn('findConfig(doc.uri)', src)
        self.assertIn('findConfig(vscode.Uri.file(fsPath))', src)
        self.assertNotIn('findConfig()', src)
        self.assertIn('savedAgain.set(p, doc)', src)


class ProseOnly(unittest.TestCase):
    """地の文だけの変更か、コードを実行してはいけない変更かの見分け。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        make_project(self.d / 'p')
        self.cfg = config.load(self.d / 'p' / 'octavo.toml')
        self.q = self.d / 'p' / 'analysis' / 'analysis.qmd'
        self.q.write_text('---\ntitle: A\n---\n\nProse.\n\n```{r}\nx <- 1\n```\n\nInline `r x`.\n\n```r\nshown\n```\n',
                          encoding='utf-8')
        self.u = analysis.units(self.cfg)[0]
        self.mark = analysis.cache_mark(self.u)

    def edit(self, a, b):
        self.q.write_text(self.q.read_text(encoding='utf-8').replace(a, b), encoding='utf-8')
        return analysis.cache_mark(self.u) == self.mark

    def test_prose_and_shown_code_are_not_code(self):
        self.assertTrue(self.edit('Prose.', 'Other words.'))
        self.assertTrue(self.edit('shown', 'also shown'))

    def test_what_runs_is_code(self):
        self.assertFalse(self.edit('x <- 1', 'x <- 2'))

    def test_inline_code_and_the_front_matter_are_code(self):
        self.assertFalse(self.edit('`r x`', '`r x + 1`'))
        self.edit('`r x + 1`', '`r x`')
        self.assertFalse(self.edit('title: A', 'title: B'))

    def test_a_changed_input_counts(self):
        dep = self.d / 'dep.csv'
        dep.write_text('1', encoding='utf-8')
        u = analysis.Unit(src=self.q, deps=(dep,))
        mark = analysis.cache_mark(u)
        dep.write_text('2', encoding='utf-8')
        self.assertNotEqual(analysis.cache_mark(u), mark)

    def prepared(self):
        stamp = {'analysis/analysis.qmd': {**self.u.record(), 'cache': analysis.cache_mark(self.u)}}
        analysis.write_stamp(self.cfg, stamp)
        analysis.cache_dir(self.u).mkdir()

    def status(self):
        with unittest.mock.patch.object(analysis, 'render', side_effect=AssertionError('must not render')):
            return analysis.render_prose(self.cfg, 'analysis/analysis.qmd')['status']

    def test_nothing_is_rendered_without_kept_results(self):
        self.edit('Prose.', 'Other words.')
        self.assertEqual(self.status(), 'needs-run')

    def test_an_unchanged_file_is_not_rendered(self):
        self.prepared()
        self.assertEqual(self.status(), 'skipped')

    def test_a_code_change_is_not_rendered(self):
        self.prepared()
        self.edit('x <- 1', 'x <- 2')
        self.assertEqual(self.status(), 'needs-run')

    def test_a_chunk_that_never_caches_is_not_rendered(self):
        self.edit('x <- 1', '#| cache: false\nx <- 1')
        self.prepared()
        self.edit('Prose.', 'Other words.')
        self.assertEqual(self.status(), 'needs-run')

    def test_a_chunk_that_ran_anyway_cannot_shrink_the_values(self):
        self.prepared()
        self.edit('Prose.', 'Other words.')
        values = Path(self.cfg['values_dir']) / 'analysis.json'
        values.write_text('{"a": 1, "b": 2}', encoding='utf-8')

        def ran(cfg, u, report, extra=()):
            values.write_text('{"b": 2}', encoding='utf-8')
            return True
        with unittest.mock.patch.object(analysis, 'render', ran), unittest.mock.patch.object(analysis.shutil, 'which', return_value='q'):
            got = analysis.render_prose(self.cfg, 'analysis/analysis.qmd')
        self.assertEqual(got['status'], 'rendered')
        self.assertEqual(values.read_text(encoding='utf-8'), '{"a": 1, "b": 2}')
        self.assertTrue(analysis.is_stale(self.cfg, self.u, analysis.read_stamp(self.cfg)))

    def test_replication_leaves_out_the_cache_and_carries_the_package_records(self):
        analysis.cache_dir(self.u).mkdir()
        (analysis.cache_dir(self.u) / 'x.rdb').write_text('x', encoding='utf-8')
        (self.d / 'p' / 'renv.lock').write_text('{}', encoding='utf-8')
        (self.d / 'p' / 'requirements.txt').write_text('pandas', encoding='utf-8')
        res = bundle.replication(self.cfg, self.d / 'out')
        self.assertTrue(res.ok)
        self.assertFalse((self.d / 'out' / 'analysis' / 'analysis_cache').exists())
        self.assertTrue((self.d / 'out' / 'renv.lock').is_file())
        self.assertTrue((self.d / 'out' / 'requirements.txt').is_file())


def _trial_prose(test, cfg, marker):
    """実際に Quarto で: 結果を残して実行し、地の文だけ変えて組み直す。コードは2度動かないこと。"""
    q = analysis.units(cfg)[0].src
    count = Path(cfg.root) / 'runs.txt'
    q.write_text(q.read_text(encoding='utf-8') + marker.format(count=count.as_posix())
                 + '\n\nOriginal prose.\n', encoding='utf-8')
    report: list = []
    _, ok = analysis.run(cfg, force=True, report=report, keep_cache=True)
    test.assertTrue(ok, '\n'.join(report))
    values = Path(cfg['values_dir']) / f'{q.stem}.json'
    before = values.read_bytes()
    q.write_text(q.read_text(encoding='utf-8').replace('Original prose.', 'Changed prose.'), encoding='utf-8')
    got = analysis.render_prose(cfg, analysis.key(cfg, analysis.units(cfg)[0]))
    test.assertEqual(got['status'], 'rendered', got['message'])
    test.assertIn('Changed prose', q.with_suffix('.html').read_text(encoding='utf-8'))
    test.assertEqual(len(count.read_text(encoding='utf-8').splitlines()), 1)
    test.assertEqual(values.read_bytes(), before)
    test.assertFalse(analysis.status(cfg)[0][2])
    test.assertEqual((analysis.cache_dir(analysis.units(cfg)[0]) / '.gitignore').read_text(encoding='utf-8'), '*\n')
    # コードを変えたら、組まない。ふつうの実行のあとは、残した結果を使わない
    q.write_text(q.read_text(encoding='utf-8').replace('Changed prose.', 'Again.'), encoding='utf-8')
    analysis.run(cfg, force=True, report=[])
    q.write_text(q.read_text(encoding='utf-8').replace('Again.', 'Once more.'), encoding='utf-8')
    test.assertEqual(analysis.render_prose(cfg, analysis.key(cfg, analysis.units(cfg)[0]))['status'], 'needs-run')


@unittest.skipUnless(HAVE_QUARTO and HAVE_R, 'Quarto と R が要る')
class AnalysisEndToEnd(unittest.TestCase):
    """**octavo.R を実際に実行する。**

    ここが通らないかぎり、分析側は「設計しただけ」の状態にとどまる。
    手元に Quarto と R があれば走り、なければ飛ぶ。CI は専用の job で
    Quarto と R を入れて、飛ばされていないことまで確かめている。
    """

    @classmethod
    def setUpClass(cls):
        cls.d = Path(tempfile.mkdtemp())
        make_project(cls.d / 'p')
        cls.cfg = config.load(cls.d / 'p' / 'octavo.toml')
        # 出荷時の仮の値と仮の図を消す。**.qmd が本当に書いたか**を見るため。
        (Path(cls.cfg['values_dir']) / 'analysis.json').unlink()
        for ext in ('.pdf', '.png'):
            (Path(cls.cfg['figure_dir']) / f'trend{ext}').unlink()
        cls.report = []
        cls.ran, cls.ok = analysis.run(cls.cfg, force=True, report=cls.report)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    def test_render_succeeded(self):
        self.assertTrue(self.ok, '\n'.join(self.report))
        self.assertEqual(self.ran, 1)

    def _verify_project(self, chunk):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p')
        cfg = config.load(d / 'p' / 'octavo.toml')
        q = d / 'p' / 'analysis' / 'analysis.qmd'
        q.write_text(q.read_text(encoding='utf-8') + f'\n```{{r}}\n{chunk}\n```\n', encoding='utf-8')
        return d, cfg, q

    def test_verify_runs_the_package_not_the_project(self):
        # プロジェクトでは動くが、パッケージに入らないものに頼っている
        d, cfg, _ = self._verify_project('source("../scripts/util.R")\nov_value("twice", double_it(2))')
        (d / 'p' / 'scripts').mkdir()
        (d / 'p' / 'scripts' / 'util.R').write_text('double_it <- function(x) x * 2\n', encoding='utf-8')
        report: list = []
        self.assertTrue(analysis.run(cfg, force=True, report=report)[1], report)
        res = bundle.replication(cfg, d / 'out', verify=True)
        self.assertFalse(res.ok, res.report)
        self.assertTrue(any('analysis/analysis.qmd' in line and 'util.R' in line for line in res.report), res.report)

    def test_verify_says_when_only_the_raw_data_is_missing(self):
        d, cfg, _ = self._verify_project('r <- read.csv("../data/raw/in.csv")\nov_value("rows", nrow(r))')
        (d / 'p' / 'data' / 'raw').mkdir(parents=True, exist_ok=True)
        (d / 'p' / 'data' / 'raw' / 'in.csv').write_text('a\n1\n2\n', encoding='utf-8')
        report: list = []
        self.assertTrue(analysis.run(cfg, force=True, report=report)[1], report)
        res = bundle.replication(cfg, d / 'out', verify=True)
        self.assertTrue(res.ok, res.report)
        self.assertTrue(any('data/raw' in line and '[verify]' in line for line in res.report), res.report)
        self.assertFalse((d / 'out' / 'data' / 'raw' / 'in.csv').exists())

    def test_verify_runs_the_rewritten_package_too(self):
        d, cfg, _ = self._verify_project('ov_value("two", 2L)')
        report: list = []
        self.assertTrue(analysis.run(cfg, force=True, report=report)[1], report)
        res = bundle.replication(cfg, d / 'out', standalone=True, verify=True)
        self.assertTrue(res.ok, res.report)
        self.assertTrue(any('.qmd' in line and ('rewritten' in line or '書き換えた' in line) for line in res.report), res.report)

    def test_verify_with_only_manual_analyses_does_not_pass(self):
        d, cfg, q = self._verify_project('ov_value("two", 2L)')
        q.write_text(q.read_text(encoding='utf-8').replace('---\n', '---\noctavo:\n  manual: true\n', 1), encoding='utf-8')
        cfg = config.load(d / 'p' / 'octavo.toml')
        res = bundle.replication(cfg, d / 'out', verify=True)
        self.assertFalse(res.ok, res.report)

    def test_verify_catches_a_translation_that_changes_a_value(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p')
        cfg = config.load(d / 'p' / 'octavo.toml')
        q = d / 'p' / 'analysis' / 'analysis.qmd'
        code = 'ov_value("checked", nchar("日本語"))'
        q.write_text(q.read_text(encoding='utf-8') + f'\n```{{r}}\n{code}\n```\n', encoding='utf-8')
        report: list = []
        self.assertTrue(analysis.run(cfg, force=True, report=report)[1], report)
        before = sorted(p.name for p in (d / 'p').iterdir())
        res = bundle.replication(cfg, d / 'same', lang='en', verify=True)
        self.assertTrue(res.ok, res.report)
        self.assertTrue(any('values' in line or '数値' in line for line in res.report), res.report)
        table = d / 'p' / 'analysis' / 'replication' / 'analysis.en.json'
        got = json.loads(table.read_text(encoding='utf-8'))
        got['code'][code] = 'ov_value("checked", nchar("Japanese"))'
        table.write_text(json.dumps(got, ensure_ascii=False), encoding='utf-8')
        res = bundle.replication(cfg, d / 'differs', lang='en', verify=True)
        self.assertFalse(res.ok)
        self.assertTrue(any('checked' in line for line in res.report), res.report)
        self.assertEqual(before, sorted(p.name for p in (d / 'p').iterdir()))

    def test_a_prose_edit_reaches_the_html_without_running_the_code(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p')
        _trial_prose(self, config.load(d / 'p' / 'octavo.toml'),
                     '\n```{{r}}\ncat("x\\n", file = "{count}", append = TRUE)\n```\n')

    def test_the_standalone_package_runs_without_the_helper(self):
        dest = self.d / 'standalone'
        _, got = _render_standalone(self.cfg, dest)
        self.assertEqual(got.returncode, 0, got.stderr)
        self.assertFalse((dest / 'analysis' / 'octavo.R').exists())
        self.assertFalse((dest / 'octavo.toml').exists())
        html = (dest / 'analysis' / 'analysis.html').read_text(encoding='utf-8')
        self.assertIn('n_obs: 1523', html)
        for ext in ('.pdf', '.png'):
            self.assertGreater((dest / 'assets' / 'figures' / f'trend{ext}').stat().st_size, 500)
        self.assertGreater((dest / 'assets' / 'tables' / 'summary.csv').stat().st_size, 5)

    def test_format_p_and_tint_agree_with_the_r_helper(self):
        snippets = ROOT / 'templates' / 'replication' / 'standalone'
        script = self.d / 'compare.R'
        script.write_text(
            f'source("{(self.cfg.root / "analysis" / "octavo.R").as_posix()}")\n'
            f'source("{(snippets / "format_p.R").as_posix()}")\n'
            f'source("{(snippets / "tint.R").as_posix()}")\n'
            'for (p in c(0.5, 0.0004, 0.042, NA)) stopifnot(identical(format_p(p), ov_pval(p)))\n'
            'stopifnot(identical(tint("#0072B2", 0.3), ov_tint("#0072B2", 0.3)))\n', encoding='utf-8')
        got = subprocess.run(['Rscript', str(script)], capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(got.returncode, 0, got.stderr)

    def test_values_were_written(self):
        vals, warn = values.load(self.cfg)
        self.assertEqual(warn, [])
        self.assertIn('n_obs', vals)
        # nrow() は整数 -> 桁区切り、coef() は小数 -> 既定 3 桁
        self.assertEqual(values.render(vals['n_obs'], '', self.cfg), '1,523')
        self.assertIsInstance(vals['coef_x'].value, float)
        self.assertRegex(values.render(vals['coef_x'], '', self.cfg),
                         r'^-?\d+\.\d{3}$')
        self.assertEqual(vals['n_obs'].note, '分析に使った観測数')

    def test_session_was_recorded(self):
        sess = values.session_info(self.cfg)
        self.assertTrue(sess)
        one = next(iter(sess.values()))
        self.assertEqual(one['engine'], 'R')
        self.assertTrue(one['version'])
        self.assertIsInstance(one['packages'], dict)

    def test_figure_written_in_both_extensions(self):
        for ext in ('.pdf', '.png'):
            p = Path(self.cfg['figure_dir']) / f'trend{ext}'
            self.assertTrue(p.is_file(), p)
            self.assertGreater(p.stat().st_size, 500)

    def test_table_written_for_latex_and_typst(self):
        tex = (Path(self.cfg['table_dir']) / 'summary.tex') \
            .read_text(encoding='utf-8')
        typ = (Path(self.cfg['table_dir']) / 'summary.typ') \
            .read_text(encoding='utf-8')
        md_ = (Path(self.cfg['table_dir']) / 'summary.md').read_text(encoding='utf-8')
        # 表の中身だけ。表題とラベル（#tbl-summary）は原稿が持つ
        self.assertIn(r'\toprule', tex)
        self.assertNotIn(r'\caption', tex)
        self.assertNotIn(r'\label', tex)
        self.assertIn('#table(', typ)
        self.assertIn('table.hline()', typ)
        self.assertNotIn('#figure', typ)
        self.assertIn('| 変数 |', md_)                          # Word 用
        self.assertFalse(scaffold.is_placeholder(Path(self.cfg['table_dir']) / 'summary.typ'))

    def test_the_shipped_draft_resolves_completely(self):
        cited = values.referenced(md.read(self.cfg.document('paper').src))
        vals, _ = values.load(self.cfg)
        self.assertTrue(cited)
        self.assertFalse(cited - set(vals))

    def test_check_finds_nothing_fatal(self):
        bad = [i.label for i in audit.collect(self.cfg) if not i.ok and i.fatal]
        self.assertEqual(bad, [])


# =====================================================================
class DataFingerprint(unittest.TestCase):
    """data/HASHES.json —「同じデータで実行したか」の記録。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        write_config(self.d, "CONFIG = {'lang': 'ja'}",
                                                encoding='utf-8')
        (self.d / 'data' / 'raw').mkdir(parents=True)
        (self.d / 'data' / 'derived').mkdir()
        (self.d / 'data' / 'raw' / 'survey.csv').write_text('a,b\n1,2\n',
                                                            encoding='utf-8')
        (self.d / 'data' / 'derived' / 'clean.csv').write_text('a\n1\n',
                                                               encoding='utf-8')
        self.cfg = config.load(self.d / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_scan_finds_files_and_skips_dotfiles(self):
        (self.d / 'data' / '.DS_Store').write_text('x', encoding='utf-8')
        self.assertEqual(sorted(dataset.scan(self.cfg)),
                         ['derived/clean.csv', 'raw/survey.csv'])

    def test_record_then_no_drift(self):
        n, p = dataset.write(self.cfg)
        self.assertEqual(n, 2)
        self.assertTrue(p.is_file())
        self.assertEqual(dataset.compare(self.cfg), [])

    def test_the_note_is_english_but_an_older_japanese_one_is_kept(self):
        """共有のファイルは英語。前に日本語で書いた説明は、書き直しても差分が出ないように残す。"""
        _, p = dataset.write(self.cfg)
        self.assertEqual(json.loads(p.read_text(encoding='utf-8'))['_note'], dataset.NOTE['en'])
        body = json.loads(p.read_text(encoding='utf-8'))
        body['_note'] = dataset.NOTE['ja']
        p.write_text(json.dumps(body), encoding='utf-8')
        dataset.write(self.cfg)
        self.assertEqual(json.loads(p.read_text(encoding='utf-8'))['_note'], dataset.NOTE['ja'])

    def test_manifest_is_not_counted_as_data(self):
        dataset.write(self.cfg)
        self.assertNotIn('HASHES.json', dataset.scan(self.cfg))
        self.assertEqual(dataset.compare(self.cfg), [])

    def test_changed_file_is_caught(self):
        dataset.write(self.cfg)
        (self.d / 'data' / 'raw' / 'survey.csv').write_text('a,b\n9,9\n',
                                                            encoding='utf-8')
        drift = dataset.compare(self.cfg)
        self.assertEqual([(x.kind, x.path) for x in drift],
                         [('changed', 'raw/survey.csv')])

    def test_missing_and_untracked_are_caught(self):
        dataset.write(self.cfg)
        (self.d / 'data' / 'raw' / 'survey.csv').unlink()
        (self.d / 'data' / 'raw' / 'new.csv').write_text('x\n', encoding='utf-8')
        kinds = {x.kind for x in dataset.compare(self.cfg)}
        self.assertEqual(kinds, {'missing', 'untracked'})

    def test_no_record_means_no_drift(self):
        self.assertEqual(dataset.compare(self.cfg), [])


# =====================================================================
class SlideBibliography(unittest.TestCase):
    """slides_bibliography: slide / off / sheet（参考文献だけの A4 の別紙）/ both。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('lecture', 'notes'), ('slides', 'talk')), legacy=False)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_the_defaults_and_the_old_values(self):
        cfg = config.load(self.root / 'octavo.toml')
        self.assertEqual(build.slide_bib_mode(cfg, cfg.document('notes')), 'slide')
        self.assertEqual(build.slide_bib_mode(cfg, cfg.document('talk')), 'off')
        for old, new in ((True, 'slide'), (False, 'off'), ('both', 'both')):
            self.assertEqual(config.slide_bib(old), new)

    def test_none_in_the_front_matter_means_off(self):
        src = self.root / 'docs' / 'notes' / 'notes.md'
        text = src.read_text(encoding='utf-8')
        for value, want in (('none', 'off'), ('sheet', 'sheet'), ('true', 'slide')):
            got = config.doc_settings(src, text.replace('---\n', f'---\nslides_bibliography: {value}\n', 1))
            self.assertEqual(got['slides_bibliography'], want)
        with self.assertRaises(SystemExit):
            src.write_text(text.replace('---\n', '---\nslides_bibliography: maybe\n', 1), encoding='utf-8')
            cfg = config.load(self.root / 'octavo.toml')
            cfg.for_document(cfg.document('notes'))

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_sheet_is_made_beside_the_deck(self):
        src = self.root / 'docs' / 'notes' / 'notes.md'
        src.write_text(src.read_text(encoding='utf-8').replace('---\n', '---\nslides_bibliography: sheet\n', 1),
                       encoding='utf-8')
        cfg = config.load(self.root / 'octavo.toml')
        part = cfg.parts(cfg.document('notes'))[1]                      # 引用のある回
        r = build.build_one(cfg, part, 'typst-slides', do_compile=True, offline=True)
        self.assertTrue(r.ok, r.report)
        sheet = r.compiled.with_name(r.compiled.stem + '-references.pdf')
        self.assertTrue(sheet.is_file(), r.report)
        self.assertIn(sheet, r.outputs)
        deck = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(r.compiled), '-'], capture_output=True,
                              encoding='utf-8').stdout if shutil.which('pdftotext') else ''
        if deck:
            self.assertNotIn('参考文献', deck)                       # デッキには出さない
        # 別紙をやめたら消える
        src.write_text(src.read_text(encoding='utf-8').replace('slides_bibliography: sheet', 'slides_bibliography: slide'),
                       encoding='utf-8')
        cfg = config.load(self.root / 'octavo.toml')
        build.build_one(cfg, cfg.parts(cfg.document('notes'))[1], 'typst-slides', do_compile=True, offline=True)
        self.assertFalse(sheet.exists())


class HandoutSlides(unittest.TestCase):
    """slides-handout: 配布用のスライド。.screen-only は投影するスライドだけ、.no-screen は配布用に。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('slides', 'talk'),), legacy=False)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_what_each_deck_keeps(self):
        text = 'A [answer]{.screen-only}[blank]{.no-screen}.\n\n::: {.slides-only}\nboth\n:::\n'
        got = {}
        for b in ('typst-slides', 'typst-slides-handout', 'typst'):
            keep = Ctx(cfg=None, backend=be.get(b), out_dir=self.d, profile='slides').keep_classes
            got[b] = md.filter_spans(md.filter_divs(text, keep), keep)
        self.assertIn('answer', got['typst-slides'])
        self.assertNotIn('blank', got['typst-slides'])
        self.assertIn('blank', got['typst-slides-handout'])
        self.assertNotIn('answer', got['typst-slides-handout'])
        self.assertIn('both', got['typst-slides-handout'])
        self.assertNotIn('answer', got['typst'])

    def test_the_handout_deck_has_its_own_folder_and_name(self):
        cfg = config.load(self.root / 'octavo.toml')
        handout = be.get('slides-handout')
        self.assertEqual(cfg.rel(cfg.out_dir(handout.name)), 'build/slides-handout')
        self.assertEqual(handout.file_stem('talk'), 'talk-handout')
        self.assertEqual(handout.file_stem('notes-02', '02'), 'notes-slides-handout-02')


class TypstSlides(unittest.TestCase):
    """TeX 無しで組むスライド。pandoc を呼ばない部分。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=ALL_KINDS)
        self.cfg = config.load(self.d / 'p' / 'octavo.toml')
        self.backend = be.get('typst-slides')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def ctx(self, **kw) -> Ctx:
        return Ctx(cfg=self.cfg, backend=self.backend, out_dir=self.d,
                   profile='handout', **kw)

    def figure(self, line: str, backend=None, **kw) -> str:
        backend = backend or self.backend
        ctx = Ctx(cfg=self.cfg, backend=backend, out_dir=self.d, profile='handout', **kw)
        m = crossref.IMAGE.match(line)
        return backend.fmt_figure(m, crossref.label_in(m.group('attr'), 'fig'), ctx)

    def test_a_figure_caption_and_label_make_a_numbered_figure(self):
        # キャプションとラベルがあれば番号付きの図（プリントと同じ番号、@fig-… の先）
        out = self.figure('![推移の説明](../assets/figures/trend.png){#fig-trend}')
        self.assertIn('image("', out)
        self.assertIn('#figure(', out)
        self.assertIn('caption: [推移の説明]', out)
        self.assertIn('<fig-trend>', out)

    def test_cjk_notice_ignores_the_template_and_comments(self):
        """英語の文書で毎回 [CJK] と出ていた。体裁の分岐・注釈の日本語は組まれない。"""
        from octavo.backends.latex import check_cjk
        for f in Path(self.cfg['table_dir']).glob('*'):
            f.unlink()                   # 日本語の仮の表は、ここでは数えさせない
        tpl = self.d / 'tpl.typ'
        tpl.write_text('#let case(b) = if lang == "ja" { "事例" } else { "Case" }\n',
                       encoding='utf-8')
        ctx = self.ctx()
        ctx.report = []
        check_cjk('// 手で直さない\n' + tpl.read_text(encoding='utf-8') + '\n= Title\n',
                  ctx, '.typ', 'hint', templates=[tpl])
        self.assertFalse(any('CJK' in r for r in ctx.report), ctx.report)
        check_cjk('= 見出し\n', ctx, '.typ', 'hint', templates=[tpl])
        self.assertTrue(any('CJK' in r for r in ctx.report), ctx.report)

    def test_a_figure_without_a_caption_stays_bare(self):
        out = self.figure('![](../assets/figures/trend.png)')
        self.assertIn('image("', out)
        self.assertNotIn('#figure(', out)

    def test_an_english_deck_does_not_count_the_numbering_rules_as_japanese(self):
        from octavo.backends.typst import crossref_rules
        ctx = self.ctx()
        ctx.report = []
        for f in Path(self.cfg['table_dir']).glob('*'):
            f.unlink()
        self.backend.check('#let octavo = (lang: "en")\n' + crossref_rules(ctx)
                           + '\n= Title\n', ctx)
        self.assertFalse(any('CJK' in r for r in ctx.report), ctx.report)

    def test_slide_options_default_to_the_old_layout_and_a_blue_accent(self):
        # #25: 差し色を書かないかぎり見た目（番号・扉・走りヘッダ）は変えない。
        # #28: 差し色そのものは既定でこの青が入る（None にすれば #25 の黒一色に戻せる）。
        typ = self.backend.meta_block(self.ctx(meta={}), 2)
        self.assertIn('numbering: none', typ)
        # 節の扉は既定で出さない（ユーザーの判断で True から変えた）
        self.assertIn('section-slides: false', typ)
        self.assertIn('accent: rgb("#0e2f92")', typ)
        # 左上の節名は既定で出す（#25 で既定を False にしたのを、ユーザーが戻した）
        self.assertIn('running-header: true', typ)

    def test_accent_can_still_be_turned_off_for_the_old_plain_look(self):
        self.cfg._v.update(slides_accent=None)
        typ = self.backend.meta_block(self.ctx(meta={}), 2)
        self.assertIn('accent: none', typ)

    def test_slide_options_reach_the_template(self):
        self.cfg._v.update(slides_numbering='1.1',
                           slides_section_slides=True,
                           slides_accent='#0e2f92',
                           slides_running_header=True)
        typ = self.backend.meta_block(self.ctx(meta={}), 2)
        self.assertIn('numbering: "1.1"', typ)
        self.assertIn('section-slides: true', typ)
        self.assertIn('accent: rgb("#0e2f92")', typ)
        self.assertIn('running-header: true', typ)

    def test_the_template_keys_the_restyling_off_the_accent(self):
        # 体裁の分岐は `styled`（= 差し色があるか）1つに集約してある。
        # 箇条書きの字下げだけは差し色と無関係に常に効く
        from octavo.paths import templates_dir
        tmpl = (templates_dir() / 'slides/typst-slides.typ').read_text(encoding='utf-8')
        self.assertIn('#let styled = octavo.accent != none', tmpl)
        self.assertRegex(tmpl, r'#set list\([^)]*indent: 1\.1em')
        self.assertNotRegex(tmpl.split('#let styled')[1].split('#set list')[0],
                            r'marker:')

    def test_a_bad_accent_or_numbering_is_refused(self):
        conf = self.d / 'p' / 'octavo.toml'
        original = conf.read_text(encoding='utf-8')
        for key, bad in (('slides_accent', '"blue"'),
                         ('slides_accent', '"#ZZZ"'),
                         ('slides_numbering', '3')):
            with self.subTest(f'{key}={bad}'):
                conf.write_text(f'{key} = {bad}\n' + original, encoding='utf-8')
                with contextlib_redirect(), self.assertRaises(SystemExit):
                    config.load(conf)
        conf.write_text(original, encoding='utf-8')

    def test_the_numbering_rules_come_after_the_slide_template(self):
        # テンプレートの show heading は見出しを作り直すので、番号の体裁が先にあると
        # 節を数える処理まで届かず、節ごとの番号（図2.1）にならない
        typ = self.backend.postprocess('= 節\n== 枠\n本文\n', self.ctx(meta={}))
        self.assertLess(typ.index('#show heading: it =>'),
                        typ.index('#show: octavo-crossref-rules.with('))
        self.assertIn('section: auto', typ)
        self.assertIn('count-unnumbered: true', typ)

    def test_lecture_keeps_slide_blocks_and_drops_notes(self):
        doc = self.cfg.document('講義')
        ctx = self.ctx()
        body, _ = build.preprocess(self.cfg, doc, self.backend, ctx,
                                   doc.src.read_text(encoding='utf-8'))
        self.assertIn('スライドにだけ出る', body)
        self.assertNotIn('プリントにだけ出る', body)
        self.assertEqual(ctx.keep_classes, {'slides', 'slide', 'screen', 'typst-slides'})

    def test_notes_are_kept_only_where_they_can_be_shown(self):
        self.assertFalse(self.backend.keeps_notes)
        self.assertTrue(be.get('beamer').keeps_notes)

    def test_heading_with_content_becomes_a_titled_slide(self):
        from octavo.backends.typst_slides import promote_sections_with_content
        typ = ('= 背景\n<sec:1>\n== 問い\n<q>\n本文\n\n'
               '= 今日の狙い\n<aim>\n- 箇条\n\n'
               '#heading(level: 1, numbering: none)[参考文献]\n<bibliography>\n#block[x]\n\n'
               '= まとめ\n<end>\n')
        out = promote_sections_with_content(typ).split('\n')
        self.assertIn('= 背景', out)                    # 直後が見出し -> 節の扉のまま
        self.assertIn('== 今日の狙い', out)             # 直後が本文 -> 1枚
        self.assertIn('#heading(level: 2, numbering: none)[参考文献]', out)
        self.assertIn('= まとめ', out)                  # 最後で中身がない -> 扉のまま

    def test_meta_is_escaped_and_anonymous_drops_the_author(self):
        ctx = self.ctx(anonymous=True)
        ctx.meta = {'title': '題 [仮] #1', 'author': ['山田', '田中'], 'date': '2026'}
        block = self.backend.meta_block(ctx, 2)
        self.assertIn('title: [題 \\[仮\\] \\#1]', block)
        self.assertIn('author: none', block)            # anonymous_drop_meta に author
        self.assertIn('slide-level: 2', block)
        # 既定は等幅の BIZ UDゴシック、欧文だけ Inter、なければ Noto に落ちる
        self.assertIn('font: ((name: "Inter", covers: "latin-in-cjk"), '
                      '"BIZ UDGothic", "Noto Sans CJK JP", "Hiragino Kaku Gothic ProN", '
                      '"Yu Gothic", )',
                      block)

    def test_no_proportional_bizud_anywhere(self):
        """BIZ UD は等幅だけ。プロポーショナル（UDP）は使わない（ユーザーの指定）。"""
        from octavo.backends.typst import FONTS
        names = [n for latin, cjk in FONTS.values() for n in (latin, *cjk)]
        for tmpl in ('paper/ja/main.typ', 'paper/en/main.typ', 'slides/typst-slides.typ',
                     'slides/typst-notes.typ'):
            names += re.findall(r'"(BIZ [^"]+)"',
                                (ROOT / 'templates' / tmpl).read_text(encoding='utf-8'))
        self.assertTrue(any(n.startswith('BIZ UD') for n in names))
        self.assertFalse([n for n in names if n.startswith('BIZ UDP')])

    def test_english_decks_put_the_latin_font_first_without_covers(self):
        from octavo.backends.typst import font_expr
        self.assertTrue(font_expr('en', 'sans').startswith('("Inter", '))
        self.assertIn('covers: "latin-in-cjk"', font_expr('ja', 'sans'))

    def test_a_configured_font_list_is_used_as_is(self):
        self.cfg._v.update(slides_font=['Noto Sans CJK JP'])
        block = self.backend.meta_block(self.ctx(meta={}), 1)
        self.assertIn('font: ("Noto Sans CJK JP", )', block)

    def test_the_paper_layout_uses_the_same_fonts_as_the_handout(self):
        """論文のフォントは Octavo が article.typ に書く（FONTS から。main.typ には書かない）。"""
        from octavo.backends.typst import FONTS
        latin, cjk = FONTS['serif']
        files = dict(be.get('typst').crossref_files(Ctx(cfg=self.cfg, backend=be.get('typst'),
                                                         out_dir=self.d, profile='paper')))
        for name in (latin, *cjk):
            self.assertIn(f'"{name}"', files['article.typ'])
        for lang in ('ja', 'en'):
            text = (ROOT / 'templates' / f'paper/{lang}/main.typ').read_text(encoding='utf-8')
            self.assertNotIn('#set text(font', text)

    def test_every_font_list_ends_with_what_a_bare_mac_or_windows_has(self):
        # 何も足していない Mac・Windows でも和文が組めること（ヒラギノ・游書体は最初からある）
        from octavo.backends.typst import FONTS, PLATFORM_FALLBACKS
        for kind, (_, cjk) in FONTS.items():
            for plat, names in PLATFORM_FALLBACKS.items():
                self.assertTrue(set(names) & set(cjk), f'{kind}: {plat} の受け皿がない')
            # 受け皿は並びの最後（ほかのどれもないときだけ使う）
            tail = cjk[-len(PLATFORM_FALLBACKS):]
            self.assertTrue(all(any(n in names for names in PLATFORM_FALLBACKS.values())
                                for n in tail), cjk)

    @unittest.skipUnless(shutil.which('pandoc'), 'pandoc がない')
    def test_the_handout_template_gets_the_font_list(self):
        # A4 プリントは自前のテンプレート（handout/handout.typ）で組む。pandoc には
        # --standalone も mainfont も渡さず、書体の並びは `#let octavo = (…)` で渡る
        from octavo.backends.typst import TypstBackend, handout_meta
        b = TypstBackend()
        ctx = Ctx(cfg=self.cfg, backend=b, out_dir=self.d, profile='handout')
        args = ' '.join(b.pandoc_args(ctx))
        self.assertNotIn('--standalone', args)
        self.assertNotIn('mainfont=', args)
        meta = handout_meta(ctx)
        # 講義ノートの本文はゴシック（明朝は使わない）
        font = meta.split('  font: ')[1].split('\n')[0]
        self.assertIn('BIZ UDGothic', font)
        self.assertNotIn('Mincho', font)
        self.assertIn('head-font: ((name: "Inter"', meta)

    def test_aspect_is_validated(self):
        (self.d / 'x.config.py').write_text(
            "CONFIG = {'slides_aspect': '16:9'}", encoding='utf-8')
        with self.assertRaises(SystemExit):
            config.load(self.d / 'x.config.py')

    def test_theorem_helpers_are_defined_before_first_use(self):
        # #show heading（節ごとにリセットする側）より前に定義されていないと
        # Typst の compile が「未定義の変数」で止まる。定義順そのものを固定する。
        from octavo.paths import templates_dir
        tmpl = (templates_dir() / 'slides/typst-slides.typ').read_text(encoding='utf-8')
        for name in ('theorem-counter', 'theorem-section', 'theorem(', 'labeled(',
                    'case(body)', 'question(body)', 'aside(body)', 'nb(body)',
                    'memo(body)', 'smallgray('):
            self.assertIn(name, tmpl)
        self.assertLess(tmpl.index('#let theorem-counter'),
                        tmpl.index('#show heading: it =>'))
        self.assertIn('theorem-counter.update(0)', tmpl)
        self.assertIn('theorem-section.step()', tmpl)

    @unittest.skipUnless(shutil.which('typst'), 'typst がない')
    def test_theorem_helpers_compile_and_reset_per_section(self):
        # 事例・論点・余談・注意・付記（旧ベーマープリアンブルの \newtheorem 相当）を
        # 原稿の素通しブロックから呼んで、節をまたいでも typst compile が通ることを見る。
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        slides_md = self.d / 'p' / 'slides' / 'slides.md'
        text = slides_md.read_text(encoding='utf-8')
        text += ded("""

            # 第2部

            ## 事例で確かめる

            ```{=typst}
            #case[○○の場合]
            #question[なぜ○○なのか]
            #aside[余談として]
            #nb[これは注意]
            #memo[これは付記]
            #smallgray[出典: テスト]
            ```
            """)
        slides_md.write_text(text, encoding='utf-8')
        r = build.build_one(self.cfg, self.cfg.document('slides'), 'typst-slides',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertIsNotNone(r.compiled, '\n'.join(r.report))
        self.assertTrue(r.compiled.exists())

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_captioned_figure_stays_on_its_slide(self):
        """本文のあとのキャプションつきの図は、同じスライドの残りに収まる。

        図の中に「残りの高さ」の箱を入れていた頃は、画像が残りを使い切って
        キャプションの分だけはみ出し、図ごと題のない次のページに送られていた。
        """
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        slides_md = self.d / 'p' / 'slides' / 'slides.md'
        slides_md.write_text(ded("""
            ---
            title: 題
            ---

            ## 結果

            本文が1行ある。推移は@fig-trend。

            ![推移](../assets/figures/trend.png){#fig-trend}

            ## まとめ

            おわり
            """), encoding='utf-8')
        r = build.build_one(self.cfg, self.cfg.document('slides'), 'typst-slides',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        pdf = r.compiled.read_bytes()
        # タイトルスライド + 結果 + まとめ = 3 ページ（はみ出せば 4 になる）
        self.assertEqual(len(re.findall(rb'/Type\s*/Page(?!s)', pdf)), 3)


# =====================================================================
class RustMoved(RustPlay):
    """What the classes of the commands moved whole (rust/src/ported.rs) share."""

    def play(self, steps, lang='en', env=None, more=(), **kw):
        """As RustPlay.play. `more`: tools of this machine the steps need; `self.raw(name)` as a step
        compares a file's bytes (its line endings) and `self.git(…)` runs git in the project."""
        self.noted = {}
        self.maxDiff = None
        env = dict(env or {}, XDG_CONFIG_HOME='', XDG_CACHE_HOME='', REFOLIO_CONFIG='/nonexistent/env')
        def tools(root: Path):
            for name in more:
                if not (root.parent.parent / 'bin' / name).exists():
                    os.symlink(shutil.which(name), root.parent.parent / 'bin' / name)
        steps = [tools, *steps]
        kw.setdefault('qmds', {})
        super().play(steps, lang, env=env, **kw)
        self.assertEqual(self.noted.get('rust'), self.noted.get('python'))
        self.assertNotIn('Traceback', self.outputs())

    def note(self, root: Path, what) -> None:
        self.noted.setdefault(root.parent.name, []).append(what)

    def raw(self, *names):
        return lambda root: self.note(root, [(root / n).read_bytes() if (root / n).exists() else None
                                             for n in names])

    def git(self, *args):
        def step(root: Path):
            env = dict(os.environ, GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_SYSTEM='/dev/null')
            r = subprocess.run(['git', '-c', 'user.name=a', '-c', 'user.email=a@example.com', *args],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            if args[0] == 'status':
                self.note(root, r.stdout)
        return step

    @staticmethod
    def no_git(root: Path):
        shutil.rmtree(root / '.git')           # not text; what matters was noted before

    @staticmethod
    def put(name: str, text):
        def step(root: Path):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    def outputs(self) -> str:
        """Everything the Python CLI said, for a look at whether the steps reach what they should."""
        return ''.join(out + err for _, _, out, err in self.last[0])


class RustConfigSet(RustMoved):
    """`octavo config` for people and `octavo config [--doc NAME] set|unset` in the Rust octavo."""

    LECTURE = {'docs/講義/講義.md': '---\ntitle: "講義"\noutputs: [pdf, slides]\nsessions: true\n---\n\n'
                                    '\\session{One} {#w1}\n\n## A\n\nx\n',
               'docs/poster/poster.md': '---\ntitle: P\noutputs: [poster]\nposter_rows: [1, 2, 1]\n'
                                        'poster_grid: 2x3\n---\n\n# A\n',
               'docs/plain/plain.md': '# No front matter\n\nText.\n'}

    def test_the_listing(self):
        for lang in ('en', 'ja'):
            self.play([['config'], ['config', 'show'], ['config', 'show', 'csl'], ['config', '--doc', 'paper'],
                       ['config', '--doc=講義'], ['config', '--doc', 'poster', 'show'], ['config', '--doc', '講義-w1'],
                       ['config', '--doc', 'nothing'], ['config', '-c', 'docs/..', 'show']],
                      lang, files=self.LECTURE,
                      config='slides_accent = "none"\nwriting = ["a", "it\'s"]\nword_limit = 9000\n')
            self.assertIn("['a', \"it's\"]", self.outputs())

    def test_every_kind_of_value(self):
        sets = [('lang', 'ja'), ('lang', 'fr'), ('csl', 'apa'), ('csl', ''), ('reference_section_title', '参考 "文献"'),
                ('zotero_collection', 'A / B; C'), ('zotero_collection', 'One'), ('zotero_collection', ' ; '),
                ('zotero_linked', '["A", "B / C"]'), ('zotero_linked', '[A, B]'), ('zotero_linked', '[]'),
                ('zotero_write', 'yes'), ('zotero_write', 'Off'), ('zotero_write', 'maybe'),
                ('ai_url', 'http://localhost:1/v1'), ('ai_url', 'localhost'), ('ai_url', 'none'),
                ('writing', 'a; b,c'), ('writing', '["a", \'b\']'), ('writing', '[a, "b]'), ('writing', '[a, b@v1]'),
                ('writing', 'none'), ('writing_off', ''), ('writing_off', '[]'),
                ('crossref_numbering', 'section'), ('crossref_numbering', 'None'), ('crossref_numbering', 'x'),
                ('slides_accent', '#123abc'), ('slides_accent', 'red'), ('slides_accent', 'none'),
                ('slide_level', '3'), ('slide_level', '7'), ('slide_level', '0'), ('slide_level', 'none'),
                ('first_section', '0'), ('first_section', '-5'), ('first_section', 'one'),
                ('word_limit', '10,000'), ('word_limit', '-0.5'), ('word_limit', '1.5'), ('word_limit', ' 12 '),
                ('japanese_citation_form', 'period'), ('japanese_citation_form', 'mine'),
                ('poster_size', '1189x841mm'), ('poster_size', 'c9'), ('poster_grid', '3x3'), ('poster_grid', 'many'),
                ('fontsize', '10.5pt'), ('fontsize', '10'), ('date_format', '%Y年%-m月%-d日'),
                ('typst_slides_accent', '#ffffff'), ('handout_font', 'BIZ UDGothic'),
                ('outputs', 'pdf'), ('sessions', 'true'), ('documents', 'x'), ('nothing', 'x')]
        for lang in ('en', 'ja'):
            steps = []
            for i, (k, v) in enumerate(sets):
                steps += [['config', 'set', k, v] + (['--json'] if i % 2 else []), self.raw('octavo.toml')]
            for i, k in enumerate(['csl', 'csl', 'word_limit', 'slides_accent', 'handout_font', 'nothing', 'toc']):
                steps += [['config', 'unset', k] + ([] if i % 2 else ['--json']), self.raw('octavo.toml')]
            self.play([*steps, ['config']], lang)

    @newer_argparse
    def test_the_wrong_number_of_arguments(self):
        for lang in ('en', 'ja'):
            self.play([['config', 'set'], ['config', 'set', 'csl'], ['config', 'unset'], ['config', 'set', '', 'x'],
                       ['config', 'unset', 'csl', 'ignored'], ['config', '--json', 'set', 'csl'],
                       ['config', '--json', '--doc', 'paper', 'set', 'csl', 'apa'],
                       ['config', 'set', '--json', 'csl', '--doc', 'paper', 'ieee'],
                       ['config', 'set', 'csl', 'apa', '--doc', 'none']], lang)

    def test_the_layout_of_the_settings_file_stays(self):
        head = '# 設定\n\nlang = "en"   # "ja" でも\n"csl" = "apa#7" #x # y\n\n\n'
        texts = [
            head + 'typst_slides_accent = "#111111"  # old name\n\n# the documents\n# (all)\n[documents.docs]\nsrc = "docs/*/"\n',
            head + 'word_limit = 5\n[documents.docs]\nsrc = "docs/*/"\n',
            'lang = "en"\nwriting = [\n  "a",\n]\nzotero_linked = ["a", # one\n "b"]\n\n[documents.docs]\nsrc = "docs/*/"\ncsl = 1\n',
            '\n[documents.docs]\nsrc = "docs/*/"\n',
            '# only\n[documents.docs]\nsrc = "docs/*/"\n',
            '\nlang = "en"\n\n\n',
            'lang = "en"',
            '',
        ]
        texts += [t.replace('\n', '\r\n') for t in texts[:2]]
        for text in texts:
            see = self.raw('octavo.toml')
            self.play([self.put('octavo.toml', text), see, ['config', 'unset', 'toc_never'], ['config', 'unset', 'word_limit'], see,
                       ['config', 'set', 'csl', 'nature'], see, ['config', 'set', 'slides_accent', '#222222'], see,
                       ['config', 'set', 'writing', 'x'], see, ['config', 'unset', 'zotero_linked'], see,
                       ['config', 'set', 'word_limit', '7'], see, ['config', 'set', 'word_limit', '7'], see,
                       ['config', 'unset', 'csl'], see, ['config', 'unset', 'slides_accent'], see])

    def test_a_document(self):
        paper, lec = 'docs/paper/paper.md', 'docs/講義/講義.md'
        for lang in ('en', 'ja'):
            steps = []
            for name, src, k, v in [
                    ('paper', paper, 'csl', 'apa'), ('paper', paper, 'csl', 'nature'), ('paper', paper, 'csl', None),
                    ('paper', paper, 'reference_section_title', '#1: "文献"'), ('paper', paper, 'lang', 'ja'),
                    ('paper', paper, 'word_limit', '8,000'), ('paper', paper, 'word_limit', 'none'),
                    ('paper', paper, 'zotero_write', 'true'), ('paper', paper, 'bad', '1'),
                    ('paper', paper, 'slides_aspect', '4-3'), ('paper', paper, 'targets', 'docx,typst,pdf'),
                    ('paper', paper, 'outputs', 'web'), ('paper', paper, 'outputs', None),
                    ('講義', lec, 'slide_level', '9'), ('講義', lec, 'slide_level', '3'),
                    ('講義', lec, 'typst_slides_accent', 'none'), ('講義', lec, 'sessions', 'no'),
                    ('講義', lec, 'toc', 'on'), ('講義', lec, 'writing', 'a;b'), ('講義', lec, 'writing', 'none'),
                    ('講義-w1', lec, 'pagebreak', 'None'), ('講義', lec, 'title', 'x'),
                    ('poster', 'docs/poster/poster.md', 'poster_grid', '2x2'),
                    ('poster', 'docs/poster/poster.md', 'poster_size', 'a3000'),
                    ('plain', 'docs/plain/plain.md', 'csl', None), ('plain', 'docs/plain/plain.md', 'csl', 'apa')]:
                what = ['unset', k] if v is None else ['set', k, v]
                steps += [['config', '--doc', name, *what], self.raw(src)]
            self.play([*steps, ['config', '--doc', '講義']], lang, files=self.LECTURE)

    def test_a_manuscript_written_otherwise(self):
        fm = ['---\ntitle: T\ncsl:\n  - apa\noutputs:\n- pdf\ntargets: [pdf]\n---\nBody\n',
              '---\ntitle: T\n\ntypst_slides_aspect : 4-3\n\ntargets: [slides]\n---\nBody\n',
              '---\r\ntitle: T\r\noutputs: [slides]\r\n---\r\n\r\nBody\r\n', '']
        for text in fm:
            see = self.raw('docs/paper/paper.md')
            self.play([self.put('docs/paper/paper.md', text),
                       ['config', '--doc', 'paper', 'set', 'csl', 'nature'], see,
                       ['config', '--doc', 'paper', 'set', 'slides_aspect', '16-9'], see,
                       ['config', '--doc', 'paper', 'unset', 'slides_aspect'], see,
                       ['config', '--doc', 'paper', 'set', 'outputs', 'pdf,slides', '--json'], see])


class RustMigrate(RustMoved):
    """`octavo migrate` in the Rust octavo, in every form but the conversion of octavo.config.py."""

    LEGACY = ('lang = "ja"\n\n# the documents\n[documents.papers]\nsrc = "papers/*/paper.md"\nappendix = "papers/*/appendix.md"\n'
              'profile = "paper"\ntargets = ["typst"]\n\n[documents.slides]\nsrc = "slides/*.md"\nprofile = "slides"\n'
              'targets = ["typst-slides", "beamer"]\n\n[documents.lectures]\nsrc = "lectures/*.md"\n'
              'appendix = "lectures/more/*.md"\nprofile = "handout"\n'
              'targets = ["typst"]\nsplit_slides = true\n')
    FILES = {
        'papers/研究/paper.md': '---\nauthor: A\ntargets: [typst]\n---\n\nA note.\n\n# 題: `x` その1\n\n## Intro\n\n'
                               '![a](../../assets/figures/a.png) `![b](b.png)`\n',
        'papers/研究/appendix.md': '# More\n\n![a](<../../assets/fig 1.png>)\n',
        'papers/研究/main.typ': '#let x = 1\n', 'papers/研究/sub/deep.txt': 'x\n', 'papers/研究/.hidden': 'h\n',
        'papers/two/paper.md': '---\ntitle: Mine\n---\n# "Quoted" title\n\n## A\n\nText.\n',
        'papers/three/paper.md': '<!-- only a comment -->\n\n# One\n\n# Two\n\n## A\n\nText.\n',
        'papers/four/paper.md': '# Plain title\n\n### A\n\nText.\n',
        'papers/five/paper.md': 'x\n', 'docs/five/notes.txt': 'taken\n',
        'slides/talk.md': '---\ntitle: T\ntargets : [slides]\n---\n\n# A\n\n![a](../assets/figures/a.png)\n',
        'lectures/lec.md': '# One {#w1}\n\ntext\n', 'lectures/more/lec.md': '# Extra\n\n![a](a.png)\n'}

    def play(self, steps, *a, git=True, **kw):
        kw.setdefault('more', ('git',))
        first = [self.git('init', '-q'), self.git('add', '-A'), self.git('commit', '-q', '-m', 'x')] if git else []
        last = [self.git('status', '--porcelain'), self.no_git] if git else []
        super().play([*first, *steps, *last], *a, **kw)

    def start(self, *more):
        """The older project: its settings, without the paper every project of RustPlay has."""
        return [self.put('octavo.toml', self.LEGACY), lambda root: shutil.rmtree(root / 'docs' / 'paper'),
                self.git('add', '-A'), self.git('commit', '-q', '-m', 'y'), *more]

    def test_docs(self):
        for lang in ('en', 'ja'):
            self.play(self.start(['migrate', '--docs', '--dry-run'], self.edit('slides/talk.md'),
                                 ['migrate', '--docs', '--dry-run'], ['migrate', '--docs'],
                                 ['migrate', '--docs', '--allow-dirty'], self.raw('octavo.toml'), ['documents', '--json'],
                                 ['migrate', '--docs']), lang, files=self.FILES)
            self.assertIn('docs/研究/研究.md', self.outputs())

    def test_docs_with_an_appendix_that_is_found_as_a_manuscript(self):
        """The appendix goes with its manuscript only; one that several share goes with each."""
        own = self.LEGACY.replace('lectures/more/*.md', 'lectures/lec-more.md')
        shared = {'lectures/lec.md': '# One {#w1}\n\ntext\n', 'lectures/lec2.md': '# Two\n\ntext\n',
                  'lectures/lec-more.md': '# Extra\n\n![a](a.png)\n'}
        for lang in ('en', 'ja'):
            self.play([self.put('octavo.toml', own), self.git('add', '-A'), self.git('commit', '-q', '-m', 'y'),
                       ['migrate', '--docs', '--dry-run'], ['migrate', '--docs'], ['documents', '--json']], lang, files=shared)
            files = {k.removeprefix('project/') for k in self.last[2]}
            self.assertIn('docs/lec/appendix.md', files)
            self.assertIn('docs/lec2/appendix.md', files)
            self.assertNotIn('docs/lec-more/lec-more.md', files)
            self.assertFalse([f for f in files if f.startswith('lectures/')])

    def test_docs_without_a_repository(self):
        crlf = {k: v.replace('\n', '\r\n') for k, v in self.FILES.items()}
        steps = self.start(['migrate', '--docs'], self.raw('docs/two/two.md', 'docs/研究/appendix.md', 'docs/研究/研究.md'))
        self.play([s for i, s in enumerate(steps) if i not in (2, 3)], files=crlf, git=False)
        self.assertFalse([k for k in self.last[2] if k.startswith('slides/')])

    def test_docs_already_named_in_the_settings(self):
        for own in ('[documents.docs]\nsrc = "docs/*/"\n', '[documents.docs]\nsrc = "manuscripts/*/"\n',
                    '[documents.others]\nsrc = "docs/*"\n'):
            self.play(self.start(self.put('octavo.toml', self.LEGACY + '\n' + own + '\n\n'),
                                 ['migrate', '--docs', '--allow-dirty'], self.raw('octavo.toml')),
                      files={k: v for k, v in self.FILES.items() if 'five' not in k})

    SYNTAX = ded("""
        ---
        title: 講義
        outputs: [pdf, slides]
        ---

        ::: {.session #week1 title="第1回 はじめに" date="2026-10-02"}
        :::

        # 節

        ## 1枚目

        ::: {.handout-only}
        プリントだけ
        :::

        - [プリントの言い方]{.handout-only}[スライドの言い方]{.slides-only}

        ::: {.slide title="区切った1枚"}
        :::

        - 中身

        ::: {.slide .no-title}
        :::

        - 題なし

        ::: {.slide}
        :::

        - 続き

        ```markdown
        ::: {.handout-only}
        :::
        ```

        <!-- ::: {.slide}
        ::: -->

        ::: {.session title="中身"}

        ::: {.note}
        x
        :::

        :::

        ::: {.session #w3 kind="odd"}
        :::

        ::: {.slide title="a" .other}
        :::

        ::: {.slide title="{b}"}
        :::

        ::: {.slide title="filled"}
        text
        :::

        ::: only-handout
        A
        :::

          ::: {.no-handout .big}
          B
          :::

        handout-only [a]{.not-handout}[b]{.x}
        """)

    def test_syntax(self):
        files = {'docs/lec/lec.md': self.SYNTAX,
                 'docs/lec/appendix.md': '# X\r\n\r\n::: {.handout-only}\r\nx\r\n:::\r\n',
                 'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides]\n---\n\n# A\n\n::: {.slide title="B"}\n:::\n\n'
                                      '- x [y]{.no-handout}\n',
                 'docs/post/post.md': '---\ntitle: P\noutputs: [pdf, poster]\n---\n\n# A\n\n::: {.handout-only}\nx\n:::\n'}
        for lang in ('en', 'ja'):
            self.play([['migrate', '--syntax', '--dry-run'], self.edit('docs/lec/lec.md', '\nMore.\n'), ['migrate', '--syntax'],
                       self.git('commit', '-qam', 'z'), ['migrate', '--syntax'],
                       self.raw('docs/lec/lec.md', 'docs/lec/appendix.md'), ['migrate', '--syntax'],
                       ['migrate', '--syntax', '--json']],
                      lang, files=files, more=('git', 'pandoc'))
            if lang == 'en':
                self.assertEqual(self.outputs().count('every output is the same'), 2, self.outputs())

    def test_syntax_that_would_change_an_output_is_put_back(self):
        # the word is in a title, which is rewritten too
        text = ('---\ntitle: L\noutputs: [pdf, slides]\n---\n\n## S\n\n::: {.example #example-a title="Case (handout-only)"}\n'
                'x\n:::\n\n::: {.slide title="N"}\n:::\n\ny\n')
        for lang in ('en', 'ja'):
            self.play([['migrate', '--syntax'], self.raw('docs/lec/lec.md')], lang, more=('git', 'pandoc'),
                      files={'docs/lec/lec.md': text, 'docs/fine/fine.md': '::: {.slide}\n:::\n\nx\n'})
            self.assertEqual(self.last[2]['docs/lec/lec.md'], text)
            self.assertNotIn('.slide}', self.last[2]['docs/fine/fine.md'])

    def test_syntax_without_pandoc(self):
        self.play([['migrate', '--syntax', '--allow-dirty']], files={'docs/lec/lec.md': self.SYNTAX}, git=False, more=())

    def test_rules(self):
        d = ROOT / 'templates' / 'claude' / 'en'
        section = lambda n: (d / f'{n}.md').read_text(encoding='utf-8').replace('@@NAME@@', 'project')
        now = '\n\n'.join(section(n).rstrip('\n') for n in ('common', 'slides', 'analysis')) + '\n'
        old = 'My own words.\n\n' + now.replace('octavo', 'Octavo', 4).replace('\n\n', '\n\nMine.\n\n', 3) \
            + '\n<!-- octavo:section mine -->\n\nstays\n'
        cases = [now, old, old.replace('\n', '\r\n'), 'No sections.\n', '']
        for lang in ('en', 'ja'):
            for i, text in enumerate(cases):
                name = 'CLAUDE.md' if i == 1 else 'AGENTS.md'
                self.play([self.put(name, text), ['migrate', '--rules', '--dry-run'], ['migrate', '--rules'],
                           self.git('add', '-A'), ['migrate', '--rules'], self.git('commit', '-qm', 'z', '--allow-empty'),
                           ['migrate', '--rules'], self.raw(name, name + '.bak'),
                           self.put(name, old), ['migrate', '--rules'], ['migrate', '--rules', '--allow-dirty'],
                           self.raw(name)], lang)
        self.play([['migrate', '--rules'], self.put('AGENTS.md', old), ['migrate', '--rules'],
                   self.raw('AGENTS.md.bak')], git=False)

    def test_claude_md(self):
        for text in (None, '# Rules\r\n\r\nMine.\r\n', '\n@AGENTS.md\n', ''):
            for lang in ('en', 'ja'):
                put = [self.put('CLAUDE.md', text)] if text is not None else []
                self.play([*put, ['migrate', '--dry-run'], ['migrate'], self.raw('AGENTS.md', 'CLAUDE.md'), ['migrate']],
                          lang, git=False)

    def test_helper(self):
        from octavo import helpers
        qmds = {'a.qmd': 'one', 'b.qmd': 'python two'}
        r, py = 'analysis/octavo.R', 'analysis/octavo_helper.py'
        listed = subprocess.run(['git', 'rev-list', '--objects', '--all'], cwd=ROOT, capture_output=True, text=True,
                                encoding='utf-8').stdout if shutil.which('git') else ''
        olds = {}
        for blob in [l.split()[0] for l in listed.splitlines() if l.endswith(('.R', '_helper.py'))]:
            data = subprocess.run(['git', 'cat-file', 'blob', blob], cwd=ROOT, capture_output=True).stdout
            mark = helpers.fingerprint(data)
            for name in helpers.KNOWN:
                if mark in helpers.KNOWN[name]:
                    olds[name, mark in helpers.WROTE_TO_RESULTS] = data
        cases = [[], [self.put(r, 'mine <- 1\n')], *[
            [self.put(r if name == 'octavo.R' else py, data)] for (name, _), data in sorted(olds.items())]]
        cases += [[self.put(r, data.replace(b'\n', b'\r\n'))] for (name, _), data in olds.items() if name == 'octavo.R'][:1]
        for lang in ('en', 'ja'):
            for case in cases:
                self.play([*case, ['migrate'], ['migrate', '--helper', '--dry-run'], ['migrate', '--helper'], self.raw(r, py),
                           ['migrate', '--helper'], ['migrate']], lang, git=False, qmds=qmds)
        self.play([['migrate', '--helper']], git=False)

    def test_toml(self):
        for lang in ('en', 'ja'):
            self.play([['migrate', '--toml'], ['migrate', '--toml', '--dry-run'],
                       lambda root: (root / 'octavo.toml').rename(root / 'other.toml'),
                       ['migrate', '--toml', '-c', 'other.toml']], lang, git=False)

    # every shape of comment and value the older settings files hold
    OLDER = [
        TomlSettings.OLD,
        ded('''
            # -*- coding: utf-8 -*-
            """Settings of a project.

              Indented words.
            """
            # above

            CONFIG = {  # opened
                # about documents
                'documents': {  # after the brace
                    # about papers
                    'papers': {
                        'src': 'papers/*/paper.md',  # where
                        'targets': [
                            'typst',  # first
                            # in a list
                        ],
                    },  # after papers
                    # at the end of documents
                },

                # a loose note
                # 'figure_dir': 'figs',   # a sample

                #   'csl': 'apa', # 1 # 2
                #'word_limit': 10,
                # 'bib_accepted': {('smith2020', 'no publisher'): 'a report'},
                # 'bad': apa,
                # 'two': 1, 'more': 2

                # ---- 分析
                'analysis': [
                    # shared data
                    {'src': 'analysis/a.qmd', 'manual': True},  # slow
                    # the second
                    {'src': 'analysis/b.qmd', 'deps': ('data/x',
                                                       # inside
                                                       'data/y')},
                ],
                'typst_slides_accent': None,
                'handout_font': 'A', 'font': 'B',   # both
                'meta': {'title': 'It\\'s "T"', 'author': '著者' '名', 'odd key': 1.50},
                'inputs': {},
                'bib_accepted': {
                    # why
                    ('smith2020', 'no publisher'): 'a report',  # really
                    ('smith2020', 'no author'): """x
            y # not a comment""",
                    'lee2021': 'fine',
                },
                'word_limit': 8000,
                'zotero_linked': [],   #
                # 'last': 'one',
                # and words
            }
            # below
            '''),
        "CONFIG = {}\n", "CONFIG = {'lang': 'ja'}", "# a\n\nCONFIG = {'meta': {'title': 'none'}}  # differs\n",
    ]

    def test_toml_from_the_older_settings(self):
        old = 'octavo.config.py'
        for lang in ('en', 'ja'):
            for text in (*self.OLDER, self.OLDER[1].replace('\n', '\r\n')):
                self.play([lambda root: (root / 'octavo.toml').unlink(), self.put(old, text),
                           self.put('draft.md', 'x\n'), ['migrate', '--json'],
                           ['migrate', '--toml', '--dry-run'], ['migrate', '--toml'], self.raw(old, 'octavo.toml'),
                           ['migrate', '--toml', '-c', old], ['migrate', '--json']], lang, git=False)
            # keys that are no setting any more: warned about, and carried over
            self.play([lambda root: (root / 'octavo.toml').unlink(), self.put('draft.md', 'x\n'),
                       self.put(old, "CONFIG = {'table_map': {'a': 1}, 'lang': 'ja', 'results_dir': 'r'}\n"),
                       ['migrate', '--toml'], self.raw(old, 'octavo.toml')], lang, git=False)


class RustExtract(RustMoved):
    """`octavo extract` in the Rust octavo: the same pages in the same files, the same words."""

    SEE = ('build/',)
    PAGE = '\n\n'.join(['Words that fill a page of the notes, line after line.'] * 45)
    LECTURE = ('---\ntitle: "講義"\noutputs: [pdf]\nsessions: true\n---\n\n\\session{One} {#w1}\n\n# Start\n\n' + PAGE
               + '\n\n![A figure](../../assets/figures/dag.pdf){#fig-dag}\n\n\\session{二回目} {#w2}\n\n# Next\n\nShort. @fig-dag\n\n'
               '\\session{Later} {#w3}\n\n<!-- nothing yet -->\n\n\\session{Last}\n\n# End\n\n' + PAGE + '\n')
    FILES = {'docs/lec/lec.md': LECTURE, 'figures/dag.typ': '#circle()\n', 'tables/t.csv': 'a,b\n1,2\n',
             'docs/plain/plain.md': '---\ntitle: P\noutputs: [pdf]\n---\n\n# One\n\nText.\n',
             'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides]\n---\n\n# A\n\nx\n'}

    def test_sessions_and_pages(self):
        see = self.raw('build/pdf/lec.pages.json')
        for lang in ('en', 'ja'):
            self.play([['extract', 'lec', '--offline'], see, ['extract', 'lec', '--offline', '--json'],
                       ['extract', 'lec', '-s', 'w2', '--cover', '--offline'], ['extract', 'lec', '--session=w1, w2', '--offline'],
                       ['extract', 'lec', '-s', 'w9,w1,w8', '--offline'], ['extract', 'lec', '-s', ',', '--offline', '--json'],
                       ['extract', 'lec', '--pages', '1-2,3', '--offline'], ['extract', 'lec', '-p', '2', '--cover', '--offline', '--json'],
                       ['extract', 'lec', '-p', '2-x', '--offline'], ['extract', 'lec', '-p', '900', '--offline'],
                       ['extract', 'lec', '-p', '0-1', '--offline'], ['extract', 'lec', '-p', '3-1', '--offline', '--json'],
                       ['extract', 'plain', '--offline'], ['extract', 'plain', '-s', 'w1', '--offline', '--json'],
                       ['extract', 'plain', '-p', '1', '--offline'],
                       ['extract', 'talk', '--offline'], ['extract', 'nothing', '--offline'], ['extract', 'nothing', '--json']],
                      lang, files=self.FILES)
            self.assertIn('build/handouts/lec-w1.pdf', self.last[2])
            self.assertNotIn('build/handouts/lec-w3.pdf', self.last[2])

    def test_a_figure_or_table_that_cannot_be_made(self):
        for lang in ('en', 'ja'):
            for name, text in (('figures/dag.typ', '#nothing()\n'), ('tables/t.csv', '"a,b\n')):
                self.play([['extract', 'lec', '--offline'], ['extract', 'lec', '--offline', '--json']], lang,
                          files={**self.FILES, name: text})
            self.play([self.put('docs/lec/lec.md', self.LECTURE + '\n```{=typst}\n#nothing()\n```\n'),
                       ['extract', 'lec', '--offline'], ['extract', 'lec', '--offline', '--json']], lang, files=self.FILES)

    def test_an_appendix_with_a_pdf_of_its_own(self):
        text = self.LECTURE + '\n# More {.appendix}\n\nExtra words.\n'
        for front in ('', 'appendix_separate: false\n', 'pagebreak: none\n'):
            self.play([['extract', 'lec', '--offline'], self.raw('build/pdf/lec.pages.json'),
                       # a handout made when the session still had something in it
                       self.put('build/handouts/lec-w3.pdf', 'old'), ['extract', 'lec', '--offline', '--json']],
                      files={**self.FILES, 'docs/lec/lec.md': text.replace('outputs:', front + 'outputs:')})


class Locks(unittest.TestCase):
    """`octavo lock` (rust/src/locks.rs): settled text is marked and recorded, a change is noticed and undone."""

    TEXT = ded("""
        ---
        title: 題
        outputs: [pdf]
        csl: apa
        abstract: |
          要旨の文。
          もう一文。
        ---

        # 序論 {#sec-a}

        最初の段落。 二文目 [@smith2003]。

        <!-- para: | 主張 -->
        二つめの段落 {{n_obs}} 件。

        - 項目

        - 項目2

        ## 節の中

        節の文章。

        # 結論

        終わり。
        """)

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        self.exe = RustBinary.binary()
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'octavo.toml').write_text('[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        self.p = self.d / 'docs' / 'a' / 'a.md'
        self.p.parent.mkdir(parents=True)
        self.p.write_text(self.TEXT, encoding='utf-8')

    def run_(self, *args, code=0, lang='en'):
        r = subprocess.run([str(self.exe), *args], cwd=self.d, capture_output=True, text=True, encoding='utf-8',
                           env={**os.environ, 'OCTAVO_LANG': lang, 'OCTAVO_PYTHON_CLI': '/nonexistent'})
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        return r.stdout

    def lock(self, *args, **kw):
        return json.loads(self.run_('lock', 'a', *args, '--json', **kw))

    def line(self, text: str) -> str:
        return str(next(i for i, ln in enumerate(self.read().split('\n'), 1) if text in ln))

    def read(self) -> str:
        return self.p.read_text(encoding='utf-8')

    def edit(self, a: str, b: str):
        t = self.read()
        self.assertIn(a, t)
        self.p.write_text(t.replace(a, b, 1), encoding='utf-8')

    def states(self) -> list:
        return [x['state'] for x in self.lock()['locks']]

    def test_a_paragraph(self):
        got = self.lock('--line', self.line('二つめ'))
        i = got['added'][0]
        self.assertIn(f'<!-- lock: {i} -->\n<!-- para: | 主張 -->\n二つめ', self.read())
        self.assertEqual(self.lock('--line', self.line('二つめ'))['added'], [i])          # already locked
        self.assertEqual(self.states(), ['same'])
        locked = self.read()
        # no change: line breaks, comments, what stands around it, its place
        self.edit('段落 {{n_obs}}', '段落\n{{n_obs}}')
        self.edit('<!-- para: | 主張 -->', '<!-- para: | 別の主張 -->')
        self.edit('最初の段落。', '書き直した段落。')
        self.assertEqual(self.states(), ['same'])
        self.edit('二つめの段落', '二番目の段落')
        self.assertEqual(self.states(), ['changed'])
        self.run_('lock', '--check', code=1)
        self.lock('--restore', i)
        self.assertIn('二つめの段落', self.read())
        self.assertIn('書き直した段落。', self.read())
        self.assertEqual(self.states(), ['same'])
        self.run_('lock', '--check')
        # accepted: the new wording is what is locked
        self.edit('二つめの段落', '二番目の段落')
        self.assertEqual(self.lock('--accept', i)['changed'], 0)
        self.assertIn('二番目の段落', (self.p.parent / 'locks.json').read_text(encoding='utf-8'))
        # unlocked: neither mark nor record is left
        self.lock('--unlock', i)
        self.assertNotIn('lock', self.read())
        self.assertFalse((self.p.parent / 'locks.json').exists())
        self.assertNotEqual(locked, self.read())

    def test_unlocking_leaves_the_file_as_it_was(self):
        for args in (['--line', '12'], ['--line', '12', '--section'], ['--document']):
            i = self.lock(*args)['added'][0]
            self.assertNotEqual(self.read(), self.TEXT)
            self.lock('--unlock', i)
            self.assertEqual(self.read(), self.TEXT, args)
        self.p.write_bytes(self.TEXT.replace('\n', '\r\n').encode('utf-8'))
        i = self.lock('--line', '12')['added'][0]
        self.assertNotIn(b'\n', self.p.read_bytes().replace(b'\r\n', b''))
        self.lock('--unlock', i)
        self.assertEqual(self.p.read_bytes(), self.TEXT.replace('\n', '\r\n').encode('utf-8'))

    def test_what_an_assistant_may_do_to_it(self):
        i = self.lock('--line', self.line('二つめ'))['added'][0]
        locked, mark = self.read(), f'<!-- lock: {i} -->\n'
        self.edit(mark, '')                                              # the mark alone
        self.assertEqual(self.states(), ['unmarked'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit(mark, '')                                              # the mark, and the text rewritten
        self.edit('二つめの段落 {{n_obs}} 件。', 'まるで違う文章。')
        self.assertEqual(self.states(), ['gone'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.assertNotIn('まるで違う文章', self.read())                 # it took the place of the rewritten one
        self.p.write_text(locked, encoding='utf-8')
        self.edit('二つめの段落 {{n_obs}} 件。', '二つめの\n\n段落 {{n_obs}} 件。')      # split in two
        self.assertEqual(self.states(), ['changed'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit('- 項目\n', mark + '二つめの段落 {{n_obs}} 件。\n\n- 項目\n')       # copied, with its mark
        self.assertEqual(self.states(), ['same', 'new'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit(self.read()[self.read().index('# 序論'):], '# 別\n')           # everything around it gone too
        self.assertEqual(self.states(), ['gone'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.edit(self.read()[self.read().index('<!-- lock'):], '')
        self.assertEqual(self.lock('--accept', i)['locks'], [])                  # let go
        self.assertIn('no lock zzzz', subprocess.run([str(self.exe), 'lock', '--accept', 'zzzz'], cwd=self.d, text=True,
                      capture_output=True, encoding='utf-8', env={**os.environ, 'OCTAVO_LANG': 'en'}).stderr)

    def test_a_section_and_a_document(self):
        s = self.lock('--line', self.line('最初の'), '--section')
        row = s['locks'][0]
        self.assertEqual((row['scope'], row['excerpt'][:4], row['end_line']), ('section', '# 序論', int(self.line('節の文章'))))
        self.edit('終わり。', '終わりの文。')                                   # another section
        self.assertEqual(self.states(), ['same'])
        self.edit('節の文章。', '節の文章。足した。')                           # an addition inside it
        self.assertEqual(self.states(), ['changed'])
        self.lock('--restore', row['id'])
        self.assertEqual(self.states(), ['same'])
        (self.p.parent / 'appendix.md').write_text('# 付録\n\n中身。\n', encoding='utf-8')
        got = self.lock('--document')
        self.assertEqual(len(got['added']), 2)
        self.assertEqual([x['scope'] for x in got['locks']], ['document', 'section', 'document'])
        self.edit('csl: apa', 'csl: chicago-author-date')                       # a setting is no text
        self.assertEqual(self.states(), ['same'] * 3)
        self.edit('  もう一文。', '  違う一文。')
        self.assertEqual(self.states(), ['changed', 'same', 'same'])
        self.lock('--restore', got['locks'][0]['id'])
        self.assertEqual(self.states(), ['same'] * 3)
        self.assertIn('csl: chicago-author-date', self.read())
        self.edit('節の文章。', '')                                              # both that hold it
        self.assertEqual(self.states(), ['changed', 'changed', 'same'])
        self.lock('--restore', got['locks'][0]['id'])
        self.assertEqual(self.states(), ['same'] * 3)

    def test_marks_written_by_hand(self):
        self.edit('終わり。', '<!-- lock -->\n終わり。\n\n```\n<!-- lock -->\n```')
        self.assertEqual(self.states(), ['new'])
        self.lock('--line', self.line('終わり。'))
        self.assertEqual(self.states(), ['same'])
        self.assertEqual(self.read().count('lock'), 2)
        # a paragraph copied with its mark: the copy gets an id of its own
        mark = re.search(r'<!-- lock: \w+ -->\n終わり。\n', self.read()).group(0)
        self.edit(mark, mark + '\n' + mark)
        self.assertEqual(self.states(), ['same', 'new'])
        self.lock('--line', str(len(self.read()[:self.read().rindex('終わり。')].split('\n'))))
        self.assertEqual(self.states(), ['same', 'same'])

    def test_a_moved_manuscript_takes_its_locks_along(self):
        (self.d / 'octavo.toml').write_text(
            '[documents.papers]\nsrc = "papers/*/paper.md"\nprofile = "paper"\n', encoding='utf-8')
        p = self.d / 'papers' / 'b' / 'paper.md'
        p.parent.mkdir(parents=True)
        p.write_text('---\ntitle: B\n---\n\n# A\n\n![x](../../figures/x.png)\n\n文章。\n', encoding='utf-8')
        for n in ('7', '9'):
            self.run_('lock', 'b', '--line', n if n == '7' else '10')
        self.run_('migrate', '--docs', '--allow-dirty')
        self.assertFalse(p.parent.exists())
        got = json.loads(self.run_('lock', 'b', '--json'))['locks']
        self.assertEqual([(x['state'], x['file']) for x in got], [('same', 'docs/b/b.md')] * 2)

    def test_the_others_leave_it_alone(self):
        self.lock('--line', self.line('二つめ'))
        # check says so in both CLIs; a revision proposes nothing for it
        for lang, head in (('en', 'locked text'), ('ja', 'ロックした文章')):
            for argv in ([str(self.exe)], [sys.executable, str(ROOT / 'bin' / 'octavo')]):
                r = subprocess.run([*argv, 'check', '--json'], cwd=self.d, capture_output=True, text=True, encoding='utf-8',
                                   env={**os.environ, 'OCTAVO_LANG': lang, 'OCTAVO_RUST': str(self.exe)})
                item = next(i for i in json.loads(r.stdout)['items'] if i['label'] == head)
                self.assertTrue(item['ok'], item)
        out = self.run_('revise', 'a', '--print', '--no-record')
        self.assertIn('最初の段落', out)
        self.assertNotIn('二つめの段落', out)
        # renamed citation keys are no change, a changed one is
        self.lock('--line', self.line('最初の'))
        (self.d / 'keys.json').write_text('{"smith2003": "smithExample2003"}', encoding='utf-8')
        subprocess.run([str(self.exe), 'bib', 'rekey', 'keys.json'], cwd=self.d, capture_output=True)
        self.assertIn('smithExample2003', self.read())
        self.assertEqual(self.states(), ['same', 'same'])
        self.edit('smith', 'jones')
        self.assertIn('changed', self.states())


class RustForAPerson(RustMoved):
    """`octavo build` and `octavo analysis` without `--json` in the Rust octavo: the same words, results
    and files as Python's."""

    SEE = ('build/',)
    FILES = {**RustExtract.FILES,
             'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro {#sec-i}\n\nn = {{a_n}}, @sec-x.\n',
             'docs/paper/appendix.md': '# Extra {#sec-x}\n\nMore, see @sec-i.\n',
             'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides, script, slides-handout]\n---\n\n# A\n\n## B\n\nx\n\n::: notes\nsay\n:::\n'}

    def test_build(self):
        off = ['--offline']
        for lang in ('en', 'ja'):
            self.play([['build', *off], ['build', *off], ['build', *off, '--compile'], ['build', 'paper', *off],
                       ['build', 'talk', '--to', 'slides', '--compile', *off], ['build', 'paper', '-tpdf', '--comp', *off],
                       ['build', 'plain', 'nothing', *off], ['build', 'plain', '--to', 'pdf,odd', *off],
                       ['build', 'plain', '--to', 'odd', '--json', *off], ['build', 'nothing', '--json', *off],
                       ['build', 'plain', '--anonymous', '--no-citations', *off],
                       self.edit('analysis/a.qmd'), ['build', 'plain', *off], ['build', 'plain', '--force-analysis', *off],
                       ['build', 'plain', '--no-analysis', *off]],
                      lang, files=self.FILES, qmds={'a.qmd': 'one', 'm.qmd': '---\noctavo:\n  manual: true\n---\nx\n'})
            self.assertIn('build/slides/talk-slides.pdf' if 'build/slides/talk-slides.pdf' in self.last[2]
                          else 'build/slides/talk.pdf', self.last[2])

    def test_build_with_a_pdf_per_session(self):
        for lang in ('en', 'ja'):
            self.play([['build', '--sessions', '--offline'], ['build', 'lec', '--sessions', '--json', '--offline'],
                       ['build', 'plain', '--sessions', '--compile', '--offline']], lang, files=RustExtract.FILES)
            self.assertIn('build/handouts/lec-w1.pdf', self.last[2])

    def test_what_stops_a_build(self):
        for lang in ('en', 'ja'):
            self.play([['build', '--offline'], ['build', '--json', '--offline']], lang, qmds={'a.qmd': 'FAIL-ALWAYS'})
            for name, text in (('figures/dag.typ', '#nothing()\n'), ('tables/t.csv', '"a,b\n'),
                               ('docs/plain/plain.md', '# A\n\n```{=typst}\n#nothing()\n```\n')):
                self.play([['build', 'plain', '--compile', '--offline'], ['build', 'plain', '--compile', '--offline', '--json']],
                          lang, files={**self.FILES, name: text})

    def test_no_manuscripts(self):
        gone = lambda root: shutil.rmtree(root / 'docs')
        for lang in ('en', 'ja'):
            for qmds in ({'a.qmd': 'one'}, {}):
                self.play([gone, ['build', '--offline'], ['build', '--json', '--offline']], lang, qmds=qmds)

    def test_documents_and_the_environment_after(self):
        for lang in ('en', 'ja'):
            self.play([['documents'], ['documents', '-c', 'docs/..'], lambda root: shutil.rmtree(root / 'docs'), ['documents']],
                      lang, files={**self.FILES, 'docs/講義/講義.md': RustConfigSet.LECTURE['docs/講義/講義.md']})
            for made in (['new', 'analysis', 'more', '--env'], ['new', 'analysis', 'more', '--env', '--json'],
                         ['new', 'paper', 'more', '--env'], ['init', 'p', '--env'],
                         ['init', 'p', '--all', '--env', '--engine', 'python'], ['init', 'p', '--with', 'analysis=x', '--env']):
                self.play([made], lang, tools=('quarto', 'Rscript', 'uv'))

    def test_analysis_listing(self):
        qmds = {'a.qmd': 'one', 'b.qmd': '---\ntitle: b\noctavo:\n  deps: ["data/x.csv", "data/none.csv", "prep:a.csv", "odd:a"]\n---\n\nx\n',
                'm.qmd': '---\ntitle: m\noctavo:\n  manual: true\n---\n\nx\n', 'n.qmd': '---\noctavo:\n  manual: true\n---\nx\n'}
        files = {'data/x.csv': 'x\n', 'other/octavo.toml': 'analysis = ["*.qmd"]\n', 'other/up.qmd': 'x\n',
                 'assets/values/old.json': '{"a_n": 2, "z": 1}', 'assets/values/list.json': '[1]'}
        config = '[inputs]\nprep = "other"\ngone = "nowhere"\n'
        for lang in ('en', 'ja'):
            self.play([['analysis'], ['analysis', 'status'], ['analysis', 'run'], ['analysis'], self.edit('analysis/m.qmd'),
                       ['analysis'], ['analysis', 'status', 'a'], ['analysis', 'status', 'a', '--json'],
                       ['analysis', 'run', '--json'], ['analysis', 'mark-fresh', 'a', '--json'], ['analysis', '--force']],
                      lang, qmds=qmds, files=files, config=config)
            self.play([['analysis']], lang, qmds=qmds, tools=())
            self.play([['analysis']], lang)
            self.play([lambda root: (root / 'octavo.toml').write_text('lang = "ja"\nanalysis = []\n', encoding='utf-8'),
                       ['analysis'], ['analysis', 'run']], lang)


class RustSmallCommands(RustMoved):
    """`octavo targets`, `docs`, `template` and `csl` in the Rust octavo."""

    def test_targets_and_docs(self):
        text = (ROOT / 'docs' / 'reference.md').read_text(encoding='utf-8')
        numbers = [m for m in re.findall(r'^#{2,3} (\d+(?:\.\d+)*)\.? ', text, re.M)]
        for lang in ('en', 'ja'):
            self.play([['targets'], ['docs'], ['docs', '--lang', 'ja'], ['docs', '--lang=en'], ['docs', '--all'],
                       *[['docs', n] for n in numbers[::4]], ['docs', '3.'], ['docs', 'posters'], ['docs', 'Word', 'output'],
                       ['docs', 'a'], ['docs', ''], ['docs', '--search', 'poster'], ['docs', '--search', 'ポスター', '--lang', 'ja'],
                       ['docs', '--search=qqqq'], ['docs', '99'], ['docs', 'no such words'], ['docs', '--all', 'x']], lang)

    def test_a_style_without_a_name(self):
        for lang in ('en', 'ja'):
            self.play([['csl', 'get'], ['csl', 'get', ''], ['csl', 'get', ' ']], lang)
            self.assertEqual({r[1] for r in self.last[0]}, {2})
            self.assertIn('octavo csl get apa', self.last[0][0][3])

    @newer_argparse
    def test_template(self):
        name = 'slides/typst-slides.typ'
        home = lambda root: root.parent.parent / 'home' / '.config' / 'octavo' / 'templates'

        def user(root: Path):
            for rel, text in (('README.md', 'x'), ('own/日本語.md', 'x\n'), ('paper/ja/main.typ', 'mine\n'), ('z.typ', '')):
                (home(root) / rel).parent.mkdir(parents=True, exist_ok=True)
                (home(root) / rel).write_text(text, encoding='utf-8')

        def clean(root: Path):
            self.note(root, [(str(p.relative_to(home(root))), p.read_bytes()) for p in sorted(home(root).rglob('*.typ'))])
            shutil.rmtree(home(root), ignore_errors=True)
        for lang in ('en', 'ja'):
            self.play([['template', 'list'], ['template', 'list', '--json'], ['template', 'copy', name], self.raw('templates/' + name),
                       ['template', 'diff', name], self.edit('templates/' + name, '\n// mine\n'),
                       ['template', 'diff', name], ['template', 'copy', name], ['template', 'copy', './slides//typst-slides.typ', '--force'],
                       self.put('templates/' + name, (ROOT / 'templates' / name).read_text(encoding='utf-8')
                                .replace('let', 'LET', 3).replace('\n', '\r\n').rstrip()),
                       self.put('templates/own/x.md', 'x'), self.put('templates/README.md', 'x'), user,
                       ['template', 'diff', name], ['template', 'diff', 'paper/ja/main.typ'], ['template', 'diff', 'slides/typst-notes.typ'],
                       ['template', 'list'], ['template', 'list', '--json'], ['template', 'list', name, '-c', '/'],
                       ['template', 'copy', '--user', name], ['template', 'copy', name, '--user'], ['template', 'diff', name, '-c', '/'],
                       ['template', 'copy', name, '-c', '/'],
                       ['template', 'copy'], ['template', 'diff', ''], ['template', 'copy', '../x'], ['template', 'copy', '/x'],
                       ['template', 'copy', 'nothing.typ'], ['template', 'diff', 'word'],
                       clean], lang)

    def test_the_word_template(self):
        def parts(root: Path):          # the zip itself holds the second it was made
            with zipfile.ZipFile(root / 'templates/word/reference.docx') as z:
                self.noted.setdefault(root.parent.name, []).append([(n, z.read(n)) for n in z.namelist()])
        steps = [['template', 'copy', 'word'], ['template', 'copy', 'word/reference.docx'], ['template', 'copy', 'word', '--force'],
                 ['template', 'copy', 'word', '-c', '/'], ['template', 'list'], parts,
                 lambda root: (root / 'templates/word/reference.docx').unlink()]
        for lang in ('en', 'ja'):
            self.play(steps, lang, more=('pandoc',))

    def test_csl(self):
        import http.server
        import threading
        style = lambda title, link='': f'<?xml version="1.0"?>\n<style>\n<info>{link}<title>{title}</title></info></style>\n'
        link = '<link href="http://www.zotero.org/styles/{}" rel="independent-parent"/>'
        pages = {'/a/apa.csl': style('American\n  Psychological'), '/b/ieee': style('IEEE – ウ'),
                 '/a/nature.csl': style('N', link.format('apa')), '/a/orphan.csl': style('O', link.format('gone')),
                 '/a/page.csl': '<html>', '/a/round.csl': style('R', link.format('round'))}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                data = pages.get(self.path)
                self.send_response(200 if data is not None else 404 if '/gone' in self.path or '/a/' in self.path else 500)
                data = (data or '').encode('utf-8')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *a):
                pass
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        at = f'http://127.0.0.1:{server.server_address[1]}'
        sources = (at + '/a/{id}.csl', at + '/b/{id}')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        # as installed from a wheel: a clone would keep the styles in its own csl/
        shutil.copytree(ROOT / 'octavo', d / 'lib' / 'octavo', ignore=shutil.ignore_patterns('__pycache__'))
        shutil.copytree(ROOT / 'templates', d / 'lib' / 'octavo' / 'templates')
        (d / 'lib' / 'octavo' / 'bin').mkdir(exist_ok=True)
        exe = d / 'lib' / 'octavo' / 'bin' / 'octavo'
        shutil.copy2(self.exe, exe)
        python = (f'import sys; sys.path.insert(0, {str(d / "lib")!r}); import octavo.csl as c; c.SOURCES = {sources!r}\n'
                  'from octavo.cli import main; sys.exit(main())')
        toml = 'csl = "{}"\n\n[documents.docs]\nsrc = "docs/*/"\n'
        for lang in ('en', 'ja'):
            seen = {}
            for mode, head in (('python', [sys.executable, '-c', python]), ('rust', [str(exe)])):
                root = d / lang / mode
                root.mkdir(parents=True)
                env = dict(os.environ, OCTAVO_LANG=lang, OCTAVO_TEST_CSL_SOURCES=' '.join(sources), HOME=str(root),
                           XDG_CACHE_HOME=str(root / 'cache'), XDG_CONFIG_HOME=str(root / 'config'),
                           OCTAVO_PYTHON_CLI='false', OCTAVO_RUST='off')
                out = []
                for args in (['list'], ['get', 'apa7'], ['get', 'ieee.csl'], ['get', 'nature'], ['get', 'orphan'], ['get', 'page'],
                             ['get', 'round'], ['get', 'nothing'], ['list'], ['list', 'x'], *[
                                 ['which', name] for name in ('apa', 'nature', 'chicago', 'own.csl', 'own', 'theirs', '')]):
                    if args[0] == 'which':
                        (root / 'octavo.toml').write_text(toml.format(args.pop()), encoding='utf-8')
                        (root / 'csl').mkdir(exist_ok=True)
                        (root / 'own.csl').write_text(style('Own'), encoding='utf-8')
                        (root / 'csl' / 'theirs.csl').write_text('no title', encoding='utf-8')
                    r = subprocess.run([*head, 'csl', *args], cwd=root, env=env, capture_output=True, text=True, encoding='utf-8')
                    out.append((args, r.returncode, r.stdout.replace(str(root), '<root>'), r.stderr.replace(str(root), '<root>')))
                seen[mode] = out + [(p.name, p.read_bytes()) for p in sorted((root / 'cache').rglob('*.csl'))]
            self.maxDiff = None
            self.assertEqual(seen['rust'], seen['python'])
            self.assertIn('HTTP Error 500', str(seen['python']))
            self.assertNotIn('Traceback', str(seen['python']))


class RustWatch(RustMoved):
    """`octavo watch` in the Rust octavo: what is saved is built again, until Ctrl-C."""

    def watch(self, args, changes, lang='en', end=signal.SIGINT, cli='exit 7', **kw):
        """Each CLI watches a copy while `changes` (steps of `play`) are made one by one; what it said
        after each, how it ended and what is in the folder."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        for name, text in (('quarto', self.QUARTO), ('Rscript', self.RSCRIPT), ('fake', f'#!/bin/sh\necho "fake $*"; {cli}\n')):
            (d / 'bin' / name).write_text(text, encoding='utf-8')
            (d / 'bin' / name).chmod(0o755)
        for name in ('sh', 'env', 'grep', 'sort', 'basename', 'dirname', 'cat', 'touch', 'mkdir', 'uname'):
            os.symlink(shutil.which(name), d / 'bin' / name)
        seen = {}
        for mode, head in (('python', [sys.executable, str(ROOT / 'bin' / 'octavo')]), ('rust', [str(self.exe)])):
            root = d / mode / 'project'
            self.project(root, **{'qmds': {}, **kw})
            env = dict(os.environ, PATH=str(d / 'bin'), HOME=str(d), OCTAVO_LANG=lang, OCTAVO_RUST=str(self.exe),
                       XDG_CONFIG_HOME='', XDG_CACHE_HOME='', FAKE_LOG=str(d / f'{mode}.log'), PYTHONUNBUFFERED='1',
                       OCTAVO_FONTS_FETCH='off', OCTAVO_RUST_WHY='1')
            if mode == 'rust':
                env['OCTAVO_PYTHON_CLI'] = str(d / 'bin' / 'fake')
            out, err = d / f'{mode}.out', d / f'{mode}.err'
            said = lambda: out.read_text(encoding='utf-8')
            with out.open('wb') as fo, err.open('wb') as fe:
                p = subprocess.Popen(head + ['watch', *args], cwd=root, env=env, stdout=fo, stderr=fe, start_new_session=True)
            try:
                self.until(lambda: 'Ctrl-C' in said() or p.poll() is not None, 'it starts')
                for n, change in enumerate(changes, 1):
                    if p.poll() is not None:
                        break
                    change(root)
                    self.until(lambda: said().count('\n--- ') >= n or p.poll() is not None, f'change {n} is seen')
                    # done when nothing more is said for a while
                    size, since = -1, time.time()
                    while time.time() - since < 2.5:
                        now = len(said()) + err.stat().st_size
                        size, since = now, (time.time() if now != size else since)
                        time.sleep(0.1)
                if p.poll() is None:
                    p.send_signal(end)
                code = p.wait(30)
            finally:
                try:
                    os.killpg(p.pid, signal.SIGKILL)       # nothing of it is left, whatever happened
                    left = True
                except ProcessLookupError:
                    left = False
            mask = lambda s: re.sub(r' \d\d:\d\d:\d\d\n', ' T\n', re.sub(r'\(\d+\.\ds\)|（\d+\.\d 秒）', '(T s)', s)).replace(
                str(root), '<root>')
            built = {f.relative_to(root).as_posix(): mask(f.read_text(encoding='utf-8')) for f in root.rglob('*.typ')}
            seen[mode] = (code, left, mask(said()), mask(err.read_text(encoding='utf-8')), built)
        self.maxDiff = None
        return seen

    def same(self, got):
        for r, p in zip(got['rust'][:4], got['python'][:4]):
            self.assertEqual(r, p)
        self.assertEqual(sorted(got['rust'][4]), sorted(got['python'][4]))
        self.assertEqual([k for k in got['rust'][4] if got['rust'][4][k] != got['python'][4][k]], [])

    def until(self, there, what, seconds=60):
        end = time.time() + seconds
        while not there():
            if time.time() > end:
                self.fail(f'not in {seconds} s: {what}')
            time.sleep(0.05)

    @staticmethod
    def later(name, text):
        """A file saved whole, as an editor does: it is never seen half written."""
        def step(root: Path):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            tmp = root / (name + '~')
            tmp.write_text(text, encoding='utf-8')
            tmp.replace(root / name)
        return step

    PAPER = '---\ntitle: Paper\noutputs: [pdf, slides]\n---\n\n# Intro\n\nWords {}.\n'

    def test_what_is_saved_is_built(self):
        paper = 'docs/paper/paper.md'
        files = {'figures/dag.typ': '#circle()\n', 'figures/_shared.typ': '', 'tables/t.csv': 'a\n1\n',
                 'docs/研究/研究.md': '---\noutputs: [pdf]\n---\n\n# A\n\nx\n'}
        for lang in ('en', 'ja'):
            got = self.watch([], [self.later(paper, self.PAPER.format('one')), self.later('analysis/a.qmd', '---\ntitle: a\n---\n'),
                                  self.later('figures/dag.typ', '#nothing()\n'), self.later('figures/dag.typ', '#square()\n'),
                                  self.later('tables/t.csv', '"a\n'), self.later('tables/t.csv', 'a\n2\n'),
                                  lambda root: (root / paper).unlink()], lang,
                             qmds={'a.qmd': 'one'}, files=files)
            self.same(got)
            self.assertEqual(got['python'][0], 0)
            self.assertEqual(got['python'][2].count('\n--- '), 7, got['python'])

    def test_options_and_a_failed_analysis(self):
        paper = 'docs/paper/paper.md'
        got = self.watch(['paper', '--to', 'pdf', '--compile', '--no-citations'], [
            self.later(paper, self.PAPER.format('@none2020')), self.later('analysis/a.qmd', 'FAIL-ALWAYS'),
            self.later('analysis/a.qmd', '---\ntitle: a\n---\n'), self.later(paper, self.PAPER.format('```{=typst}\n#no()\n```'))],
            qmds={'a.qmd': 'one'})
        self.same(got)
        got = self.watch(['--no-analysis', '--appendix'], [self.later('docs/paper/appendix.md', '# More\n\nx\n')],
                         qmds={'a.qmd': 'one'}, files={'docs/paper/appendix.md': '# More\n'})
        self.same(got)

    def test_how_it_ends(self):
        for args, more in ((['nothing'], {}), ([], {'config': 'word_limit = 5\n'})):
            for lang in ('en', 'ja'):
                got = self.watch(args, [], lang, end=signal.SIGTERM, **more)
                self.same(got)
        self.assertEqual(got['rust'][:2], (-signal.SIGTERM, False))

    def test_a_build_that_is_python_s(self):
        got = self.watch(['paper', '-tword', '--appendix'], [self.later('docs/paper/paper.md', self.PAPER.format('one')),
                                                              self.later('docs/paper/paper.md', self.PAPER.format('two'))])['rust']
        self.assertEqual(got[:2], (0, False))
        self.assertEqual(got[2].count('fake build paper --offline --no-analysis --appendix --to=word\n'), 2, got)


class TemplateOverrides(unittest.TestCase):
    """ひな型はプロジェクト → ユーザー → 同梱の順に探す（tmpl.py）。

    利用者が自分用に直す前提なので、直したものが init / new / build の
    すべてで本当に使われるかを見る。
    """

    def setUp(self):
        from octavo import tmpl
        self.tmpl = tmpl
        self.d = Path(tempfile.mkdtemp())
        self.home = self.d / 'config'
        self.env = unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(self.home)})
        self.env.start()
        self.user = self.home / 'octavo' / 'templates'

    def tearDown(self):
        self.env.stop()
        shutil.rmtree(self.d, ignore_errors=True)

    def cli(self, *argv, cwd=None) -> tuple:
        from octavo import cli
        import io, contextlib
        out, err = io.StringIO(), io.StringIO()
        old = os.getcwd()
        os.chdir(cwd or self.d)
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = cli.main(list(argv))
        finally:
            os.chdir(old)
        return code, out.getvalue(), err.getvalue()

    def test_the_languages_ship_the_same_files(self):
        """ja と en で片方にしかないひな型があると、その言語のプロジェクトだけ欠ける。"""
        names = self.tmpl.bundled_names()
        for group in ('manuscripts', 'paper', 'replication'):
            ja = {n.split('/', 2)[2] for n in names if n.startswith(f'{group}/ja/')}
            en = {n.split('/', 2)[2] for n in names if n.startswith(f'{group}/en/')}
            self.assertTrue(ja, group)
            self.assertEqual(ja, en, group)

    def test_an_english_project_is_written_in_english(self):
        """init --lang en が日本語のひな型を置いていた（公開前に見つけた）。"""
        proj = make_project(self.d / 'p', docs=ALL_KINDS, lang='en')
        kana = re.compile(r'[\u3040-\u30ff]')
        for p in proj.rglob('*'):
            if p.is_file() and p.suffix in ('.md', '.qmd', '.py', '.bib', '.txt', '.json', '') \
                    and 'CLAUDE' not in p.name:
                text = p.read_text(encoding='utf-8', errors='replace')
                self.assertIsNone(kana.search(text), p.relative_to(proj))

    def test_every_file_init_writes_is_listed(self):
        """init が書くものはどれも template list に出る（＝コピーして直せる）。

        一度、名前が README.md のものを全部「説明書き」として落としていた。
        """
        names = set(self.tmpl.bundled_names())
        for top in ('project', 'analysis'):
            for rel in self.tmpl.tree([f'{top}/common', f'{top}/en']):
                self.assertTrue(f'{top}/common/{rel}' in names or f'{top}/en/{rel}' in names, rel)
        self.assertIn('project/en/README.md', names)
        self.assertIn('analysis/en/data/raw/README.md', names)
        for section in ('common', 'analysis', 'paper', 'slides'):
            self.assertIn(f'claude/en/{section}.md', names)

    def test_the_shared_files_are_english_whatever_the_language(self):
        """共有のファイル（AGENTS.md・README.md・.gitignore・設定のコメント・data/raw/README.md）は
        英語。原稿の言語は lang に残り、題名欄に出る著者の仮の名前も原稿の言語。"""
        proj = make_project(self.d / 'p', docs=(('paper', 'pp'),), lang='ja', legacy=False)
        kana = re.compile(r'[\u3040-\u30ff]')
        for rel in ('AGENTS.md', 'CLAUDE.md', 'README.md', '.gitignore', 'data/raw/README.md',
                    'requirements.txt'):
            self.assertIsNone(kana.search((proj / rel).read_text(encoding='utf-8')), rel)
        conf = (proj / 'octavo.toml').read_text(encoding='utf-8')
        self.assertIn('lang = "ja"', conf)
        self.assertIn('author = "著者名"', conf)
        self.assertEqual(config.load(proj / 'octavo.toml')['lang'], 'ja')
        self.assertTrue(kana.search((proj / 'docs/pp/pp.md').read_text(encoding='utf-8')))

    def test_refs_private_stays_out_of_git(self):
        lines = (ROOT / 'templates/project/en/gitignore').read_text(encoding='utf-8').splitlines()
        self.assertIn('refs/private/', lines)
        self.assertIn('refs/private/', (ROOT / 'templates/claude/en/common.md').read_text(encoding='utf-8')
                      .replace('  private/', 'refs/private/'))

    def test_an_older_users_japanese_project_templates_still_apply(self):
        """前に日本語の版を上書きしていた人の project/ja/ は、日本語のプロジェクトに重なる。"""
        user = self.d / 'xdg'
        (user / 'octavo/templates/project/ja').mkdir(parents=True)
        (user / 'octavo/templates/project/ja/README.md').write_text('# 自分の @@NAME@@\n', encoding='utf-8')
        with unittest.mock.patch.dict(os.environ, {'XDG_CONFIG_HOME': str(user)}):
            scaffold.init(self.d / 'ja', lang='ja', quiet=True)
            scaffold.init(self.d / 'en', lang='en', quiet=True)
        self.assertEqual((self.d / 'ja/README.md').read_text(encoding='utf-8'), '# 自分の ja\n')
        self.assertNotIn('自分の', (self.d / 'en/README.md').read_text(encoding='utf-8'))

    @unittest.skipUnless((ROOT / '.git').exists() and shutil.which('git'), 'git の checkout ではない')
    def test_every_template_goes_public(self):
        """公開用ツリー（git archive）からひな型が1つも落ちないこと。

        `.gitattributes` の `CLAUDE.md export-ignore` が先頭の / 無しだったせいで、
        ひな型の project/*/CLAUDE.md まで公開ツリーから消えていた。
        """
        files = [f'templates/{n}' for n in self.tmpl.bundled_names()]
        out = subprocess.run(['git', '-C', str(ROOT), 'check-attr', 'export-ignore', '--', *files],
                             capture_output=True, text=True, check=True).stdout
        dropped = [line.split(':')[0] for line in out.splitlines() if line.endswith(': set')]
        self.assertEqual(dropped, [])

    def test_names_that_escape_are_refused(self):
        for bad in ('../x', '/etc/passwd', ''):
            with self.assertRaises(self.tmpl.TemplateError):
                self.tmpl.check_name(bad)

    def test_a_user_override_reaches_init_and_new(self):
        (self.user / 'project/ja/notes/reading').mkdir(parents=True)
        (self.user / 'project/ja/notes/reading/README.md').write_text('# 読書メモ @@NAME@@\n',
                                                                     encoding='utf-8')
        (self.user / 'paper/ja').mkdir(parents=True)
        (self.user / 'paper/ja/main.typ').write_text('// 自分の体裁\n', encoding='utf-8')
        proj = make_project(self.d / 'p', docs=(('paper', 'mypaper'),))
        self.assertEqual((proj / 'notes/reading/README.md').read_text(encoding='utf-8'),
                         '# 読書メモ p\n')
        self.assertEqual((proj / 'papers/mypaper/main.typ').read_text(encoding='utf-8'),
                         '// 自分の体裁\n')
        # 上書きしていないものは同梱のまま
        self.assertIn('octavo:example', (proj / 'papers/mypaper/paper.md').read_text(encoding='utf-8'))

    def test_the_project_beats_the_user_beats_the_bundled(self):
        proj = make_project(self.d / 'p', docs=())
        rel = 'slides/typst-slides.typ'
        self.assertEqual(self.tmpl.resolve(rel, proj)[0], self.tmpl.BUNDLED)
        (self.user / 'slides').mkdir(parents=True)
        (self.user / rel).write_text('// user\n', encoding='utf-8')
        self.assertEqual(self.tmpl.resolve(rel, proj)[0], self.tmpl.USER)
        (proj / 'templates/slides').mkdir(parents=True)
        (proj / 'templates' / rel).write_text('// project\n', encoding='utf-8')
        self.assertEqual(self.tmpl.resolve(rel, proj), (self.tmpl.PROJECT, proj / 'templates' / rel))

    def test_copy_list_and_diff(self):
        proj = make_project(self.d / 'p', docs=())
        rel = 'slides/typst-slides.typ'
        code, out, _ = self.cli('template', 'copy', rel, cwd=proj)
        self.assertEqual(code, 0)
        mine = proj / 'templates' / rel
        self.assertEqual(mine.read_bytes(), (paths.templates_dir() / rel).read_bytes())
        # 2回目は上書きしない
        code, _, err = self.cli('template', 'copy', rel, cwd=proj)
        self.assertEqual(code, 1)
        code, _, _ = self.cli('template', 'copy', rel, '--force', cwd=proj)
        self.assertEqual(code, 0)
        code, out, _ = self.cli('template', 'list', '--json', cwd=proj)
        rows = {r['name']: r['from'] for r in json.loads(out)['templates']}
        self.assertEqual(rows[rel], 'project')
        self.assertEqual(rows['slides/typst-notes.typ'], 'bundled')
        # 同梱と同じあいだは差分なし、直せば出る
        code, out, _ = self.cli('template', 'diff', rel, cwd=proj)
        self.assertNotIn('@@', out)
        mine.write_text(mine.read_text(encoding='utf-8') + '// mine\n', encoding='utf-8')
        code, out, _ = self.cli('template', 'diff', rel, cwd=proj)
        self.assertIn('+// mine', out)

    def test_copy_outside_a_project_needs_user(self):
        code, _, err = self.cli('template', 'copy', 'slides/typst-slides.typ')
        self.assertEqual(code, 1)
        self.assertIn('--user', err)
        code, _, _ = self.cli('template', 'copy', 'slides/typst-slides.typ', '--user')
        self.assertEqual(code, 0)
        self.assertTrue((self.user / 'slides/typst-slides.typ').is_file())
        code, _, _ = self.cli('template', 'copy', 'no/such.typ', '--user')
        self.assertEqual(code, 1)

    def test_headers_is_gone(self):
        """上書きの仕組みは1つだけ。`headers` はもう設定のキーではない。"""
        self.assertNotIn('headers', config.DEFAULTS)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc がない')
    def test_a_project_override_reaches_the_build(self):
        proj = make_project(self.d / 'p', docs=(('slides', 'deck'),))
        mine = proj / 'templates/slides/typst-slides.typ'
        mine.parent.mkdir(parents=True)
        mine.write_text((paths.templates_dir() / 'slides/typst-slides.typ')
                        .read_text(encoding='utf-8') + '\n// my-own-look\n', encoding='utf-8')
        cfg = config.load(proj / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('deck'), 'typst-slides',
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertIn('// my-own-look', r.outputs[0].read_text(encoding='utf-8'))


# =====================================================================
@unittest.skipUnless(shutil.which('git'), 'git がない')
class GitHubRelease(unittest.TestCase):
    """`octavo release`: 節目の版にタグを打ち、組んだ PDF を GitHub Release に付ける。

    本物の GitHub には行かない。`gh` は引数を書き残すだけの代役、push 先は
    手元の bare リポジトリ。
    """

    def setUp(self):
        from octavo import ghrelease
        self.gr = ghrelease
        self.d = Path(tempfile.mkdtemp())
        self.proj = make_project(self.d / 'p', docs=(('paper', 'mypaper'),))
        # 分析を実行した後の状態にする（仮の値ではなく、刻印も新しい）
        (self.proj / 'assets/values/analysis.json').write_text(
            '{"n_obs": 1523, "coef_x": 0.342, "se_x": 0.081, "p_x": "< .001"}\n',
            encoding='utf-8')
        cfg = config.load(self.proj / 'octavo.toml')
        analysis.write_stamp(cfg, {analysis.key(cfg, u): {'newest': u.newest()}
                                   for u in analysis.units(cfg)})
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.email', 't@example.org')
        self.git('config', 'user.name', 't')
        self.git('add', '-A')
        self.git('commit', '-qm', 'first')
        subprocess.run(['git', 'init', '-q', '--bare', str(self.d / 'remote.git')], check=True)
        self.git('remote', 'add', 'origin', str(self.d / 'remote.git'))
        self.cfg = config.load(self.proj / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def git(self, *args) -> str:
        return subprocess.run(['git', '-C', str(self.proj), *args], check=True,
                              capture_output=True, text=True).stdout

    def test_a_clean_project_passes(self):
        self.assertEqual(self.gr.preflight(self.cfg, 'mypaper', 'v1-submitted', need_gh=False),
                         'mypaper-v1-submitted')

    def test_every_problem_is_listed_at_once(self):
        """1つ直すたびに次の問題が出る、にならないように全部まとめて言う。"""
        self.git('tag', 'mypaper-v1')
        (self.proj / 'papers/mypaper/paper.md').write_text('changed\n', encoding='utf-8')
        (self.proj / 'assets/values/analysis.json').write_text(
            '{"_placeholder": "x", "n_obs": 1}\n', encoding='utf-8')
        with self.assertRaises(self.gr.ReleaseError) as cm:
            self.gr.preflight(self.cfg, 'mypaper', 'v1', need_gh=False)
        msg = str(cm.exception)
        self.assertIn('mypaper-v1', msg)                       # タグがもうある
        self.assertIn('papers/mypaper/paper.md', msg)          # コミットしていない
        self.assertIn('placeholder', msg)                   # 仮の値

    def test_a_stale_analysis_is_refused(self):
        qmd = self.proj / 'analysis/analysis.qmd'
        qmd.write_text(qmd.read_text(encoding='utf-8') + '\n', encoding='utf-8')
        self.git('commit', '-qam', 'edit the analysis')
        with self.assertRaises(self.gr.ReleaseError) as cm:
            self.gr.preflight(self.cfg, 'mypaper', 'v1', need_gh=False)
        self.assertIn('analysis/analysis.qmd', str(cm.exception))

    def test_bad_labels_and_unknown_documents(self):
        with self.assertRaises(self.gr.ReleaseError):
            self.gr.preflight(self.cfg, 'mypaper', 'v1 submitted', need_gh=False)
        with self.assertRaises(self.gr.ReleaseError):
            self.gr.preflight(self.cfg, 'nope', 'v1', need_gh=False)

    def test_outside_git(self):
        # Windows では .git の中のファイルが読み取り専用なので、書けるようにしてから消す
        def writable(f, p, _):
            os.chmod(p, 0o700)
            f(p)
        kw = {'onexc': writable} if sys.version_info >= (3, 12) else {'onerror': writable}
        shutil.rmtree(self.proj / '.git', **kw)
        with self.assertRaises(self.gr.ReleaseError):
            self.gr.preflight(self.cfg, 'mypaper', 'v1', need_gh=False)

    def test_attachments_are_named_after_the_version(self):
        """論文の PDF は main.pdf なので、そのままでは何の版か分からない。"""
        f = self.d / 'files'
        f.mkdir()
        for n in ('main.pdf', 'mypaper.docx', 'deck.pdf', 'deck-notes.pdf'):
            (f / n).write_bytes(b'x')
        R = build.Result
        got = self.gr.assets([
            R(doc='mypaper', target='typst', compiled=f / 'main.pdf'),
            R(doc='mypaper', target='docx', outputs=[f / 'mypaper.docx']),
            R(doc='deck', target='typst-slides', compiled=f / 'deck.pdf'),
            R(doc='deck', target='typst-notes', compiled=f / 'deck-notes.pdf'),
        ], 'v1')
        self.assertEqual([n for _, n in got],
                         ['mypaper-v1.pdf', 'mypaper-v1.docx',
                          'deck-v1-typst-slides.pdf', 'deck-v1-typst-notes.pdf'])

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc か typst がない')
    @unittest.skipIf(os.name == 'nt', 'gh の代役が sh のスクリプト')
    def test_release_tags_pushes_and_uploads_the_fresh_pdf(self):
        bin_ = self.d / 'bin'
        bin_.mkdir()
        log = self.d / 'gh.log'
        gh = bin_ / 'gh'
        gh.write_text('#!/bin/sh\nprintf "%s\\n" "$@" >> ' + str(log) + '\n'
                      'for a in "$@"; do case "$a" in *.pdf) cp "$a" ' + str(self.d) + '/;; esac; done\n',
                      encoding='utf-8')
        gh.chmod(0o755)
        with unittest.mock.patch.dict(os.environ,
                                      {'PATH': f'{bin_}{os.pathsep}{os.environ["PATH"]}'}):
            with contextlib_redirect():
                import contextlib, io
                with contextlib.redirect_stdout(io.StringIO()):
                    code = self.gr.run(self.cfg, 'mypaper', 'v1', offline=True)
        self.assertEqual(code, 0)
        calls = log.read_text(encoding='utf-8')
        self.assertIn('release', calls)
        self.assertIn('mypaper-v1', calls)
        self.assertTrue((self.d / 'mypaper-v1.pdf').read_bytes().startswith(b'%PDF'))
        remote_tags = subprocess.run(['git', '-C', str(self.d / 'remote.git'), 'tag'],
                                     capture_output=True, text=True).stdout.split()
        self.assertEqual(remote_tags, ['mypaper-v1'])
        # 組んでも作業ツリーは汚れない（build/ は git の外）
        self.assertEqual(self.git('status', '--porcelain'), '')


# =====================================================================
class SectionSpans(unittest.TestCase):
    """講義ノートの「何行目から何行目までが第N回か」。

    VS Code のプレビューが、カーソルのある回のスライドを出すのに使う。
    回の拾い方は section_keys と同じ実装（_sections）を通ること。
    """
    DOC = ded("""
        ---
        title: 講義ノート
        ---

        前置き。どの回にも入らない。

        # 第1回 導入 {#intro}

        本文。

        ```
        # これは見出しではない
        ```

        # 第2回 理論

        本文2。

        # References
    """)

    def test_line_numbers_point_at_the_headings(self):
        lines = self.DOC.split('\n')
        spans = md.section_spans(self.DOC)
        self.assertEqual([k for k, _, _, _ in spans], ['intro', '02'])
        for _key, _title, start, _end in spans:
            self.assertTrue(lines[start - 1].startswith('# '))

    def test_the_spans_are_contiguous_and_stop_before_the_references(self):
        lines = self.DOC.split('\n')
        spans = md.section_spans(self.DOC)
        self.assertEqual(spans[0][3] + 1, spans[1][2])
        self.assertFalse(lines[spans[-1][3] - 1].startswith('# References'))

    def test_a_heading_inside_a_fence_is_not_a_session(self):
        self.assertEqual(len(md.section_spans(self.DOC)), 2)

    def test_the_keys_match_section_keys(self):
        self.assertEqual([(k, t) for k, t, _, _ in md.section_spans(self.DOC)],
                         md.section_keys(self.DOC))

    def test_no_front_matter_still_lines_up(self):
        doc = '# 一\n\na\n\n# 二\n\nb\n'
        spans = md.section_spans(doc)
        self.assertEqual([(k, a) for k, _, a, _ in spans], [('01', 1), ('02', 5)])

    def test_a_document_without_sections_has_no_spans(self):
        self.assertEqual(md.section_spans('ただの本文。\n'), [])


# =====================================================================
class TypstNotes(unittest.TestCase):
    """台本（発表者ノート）。スライドが落とす `::: notes` の行き先。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('slides', 'deck'),))
        self.cfg = config.load(self.d / 'p' / 'octavo.toml')
        self.src = ded("""
            ## スライドの題

            - 項目

            ::: notes
            ここで*例*を出す。
            :::
        """)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def filtered(self, backend_name: str) -> str:
        b = be.get(backend_name)
        ctx = Ctx(cfg=self.cfg, backend=b, out_dir=self.d, profile='slides')
        return md.filter_divs(self.src, ctx.keep_classes,
                              keep_notes=b.keeps_notes, report=[],
                              notes_wrap=b.notes_wrap)

    def test_slides_drop_the_notes(self):
        out = self.filtered('typst-slides')
        self.assertNotIn('例', out)
        self.assertNotIn('octavo-note', out)

    def test_notes_backend_wraps_them_in_raw_typst(self):
        out = self.filtered('typst-notes')
        self.assertIn('#octavo-note[', out)
        self.assertIn('ここで*例*を出す。', out)   # 中身は Markdown のまま
        self.assertNotIn('::: notes', out)
        # 開きと閉じが同じ数だけ出ること
        self.assertEqual(out.count('#octavo-note['), out.count('] // octavo-note'))

    def test_beamer_still_gets_the_div_itself(self):
        # beamer は div のまま pandoc に渡すと \note{} になる。包んではいけない
        out = self.filtered('beamer')
        self.assertIn('::: notes', out)
        self.assertNotIn('octavo-note', out)

    def test_it_keeps_the_same_content_as_the_deck(self):
        """取捨は typst-slides と同じ（is_slides）。違うのはノートと体裁だけ。"""
        slides = Ctx(cfg=self.cfg, backend=be.get('typst-slides'),
                     out_dir=self.d, profile='slides').keep_classes
        notes = Ctx(cfg=self.cfg, backend=be.get('typst-notes'),
                    out_dir=self.d, profile='slides').keep_classes
        self.assertEqual(slides - {'typst-slides'}, notes - {'typst-notes', 'script'})

    def test_a_figure_is_capped_so_the_note_fits_on_the_page(self):
        backend = be.get('typst-notes')
        ctx = Ctx(cfg=self.cfg, backend=backend, out_dir=self.d, profile='slides')
        m = crossref.IMAGE.match('![推移](../assets/figures/trend.png){#fig-trend}')
        out = backend.fmt_figure(m, 'fig-trend', ctx)
        self.assertIn('height: 5cm', out)
        self.assertNotIn('1fr', out)

    def test_the_two_templates_define_the_same_helpers(self):
        """同じ原稿が両方に通るので、`#case[…]` 等が片方にないと落ちる。"""
        import re as _re
        def helpers(name):
            text = (ROOT / 'templates' / name).read_text(encoding='utf-8')
            body = '\n'.join(l for l in text.split('\n')
                              if not l.lstrip().startswith('//'))
            return set(_re.findall(r'^#let ([\w-]+)', body, _re.M))
        slides = helpers('slides/typst-slides.typ')
        notes = helpers('slides/typst-notes.typ')
        self.assertEqual(slides - notes, set())
        self.assertEqual(notes - slides, {'octavo-note', 'octavo-script'})

    def test_helpers_are_defined_before_the_show_rule(self):
        text = (ROOT / 'templates' / 'slides/typst-notes.typ').read_text(encoding='utf-8')
        show = text.index('#show heading: it =>')
        for name in ('octavo-note', 'case', 'question', 'aside', 'nb', 'memo', 'octavo-untitled-slide'):
            self.assertLess(text.index(f'#let {name}'), show, name)

    @unittest.skipUnless(shutil.which('typst'), 'typst がない')
    def test_a_real_script_pdf_comes_out(self):
        """ノートと事例の両方を入れて、本当に typst compile まで通ること。"""
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        deck = self.d / 'p' / 'slides' / 'deck.md'
        deck.write_text(deck.read_text(encoding='utf-8') + ded("""

            ## 台本を試す

            - 見せる中身

            ```{=typst}
            #case[○○の場合]
            ```

            ::: notes
            ここは**話すだけ**。板書しない。
            :::
            """), encoding='utf-8')
        r = build.build_one(self.cfg, self.cfg.document('deck'), 'typst-notes',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertIsNotNone(r.compiled, '\n'.join(r.report))
        self.assertTrue(r.compiled.exists())
        # 台本はスライド（deck.pdf）と別の名前
        self.assertEqual(r.compiled.name, 'deck-notes.pdf')
        self.assertIn('#octavo-script(', r.outputs[0].read_text(encoding='utf-8'))
        # ノートは、スライドの PDF の中で書いてあったページに付く
        pages = json.loads((r.outputs[0].parent / 'deck.notes.json').read_text(encoding='utf-8'))
        deck_pdf = self.cfg.out_dir('typst-slides', self.cfg.document('deck')) / 'deck.pdf'
        self.assertTrue(deck_pdf.is_file())
        self.assertEqual(pages['pages'][-1], pages['count'])     # 最後に足したスライド
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(r.compiled), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('話すだけ', text)
            self.assertIn('台本を試す', text)        # スライドの絵（PDF のページ）の文字

    def test_the_deck_marks_where_each_note_was(self):
        b = be.get('typst-slides')
        ctx = Ctx(cfg=self.cfg, backend=b, out_dir=self.d, profile='slides')
        out = md.filter_divs(self.src + '\n::: notes\n2つ目\n:::\n', ctx.keep_classes,
                             keep_notes=False, notes_mark=b.notes_mark)
        self.assertIn('#metadata(0) <octavo-note-at>', out)
        self.assertIn('#metadata(1) <octavo-note-at>', out)
        self.assertNotIn('2つ目', out)

    def test_the_script_keeps_only_the_notes(self):
        b = be.get('typst-notes')
        doc = self.cfg.document('deck')
        ctx = Ctx(cfg=self.cfg, backend=b, out_dir=self.d, profile='slides', doc_name='deck',
                  document=doc)
        body = md.filter_divs('## 題\n\n見せる[^a]\n\n::: notes\n話す\n:::\n\n- 項目\n\n'
                              '  ::: notes\n  - 字下げ\n  :::\n\n[^a]: 脚注\n',
                              ctx.keep_classes, keep_notes=True, notes_wrap=b.notes_wrap)
        out = b.final_markdown(body, ctx)
        self.assertNotIn('見せる', out)
        self.assertIn('話す', out)
        self.assertIn('\n- 字下げ', out)                # 字下げは外す
        self.assertIn('[^a]: 脚注', out)
        self.assertIn('#octavo-script(json("deck.notes.json")', out)
        self.assertEqual(out.count('```{=typst}\n][\n```'), 1)


# =====================================================================
class PreviewCli(unittest.TestCase):
    """VS Code のプレビューが読む2つの口（`--json`）。

    拡張はここから「今のファイルはどの文書か」「PDF はどこに出たか」を
    引く。形を変えると拡張が黙って壊れるので、形そのものを見張る。
    """

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=ALL_KINDS)
        self.cfg_path = self.d / 'p' / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *argv) -> dict:
        from octavo import cli
        import io, contextlib
        args = cli.make_parser().parse_args(list(argv) + ['-c', str(self.cfg_path)])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            args.func(args)
        return json.loads(buf.getvalue().strip().split('\n')[-1])

    def test_documents_json_lists_every_manuscript(self):
        got = self.run_cli('documents', '--json')
        names = {d['name'] for d in got['documents']}
        self.assertEqual(names, {'paper', 'slides', '講義'})
        paper = next(d for d in got['documents'] if d['name'] == 'paper')
        self.assertEqual(paper['profile'], 'paper')
        self.assertTrue(paper['src'].endswith('paper.md'))
        self.assertTrue(paper['appendix'].endswith('appendix.md'))
        self.assertTrue(Path(paper['src']).is_absolute())

    def test_a_lecture_carries_its_sessions_with_line_numbers(self):
        got = self.run_cli('documents', '--json')
        lec = next(d for d in got['documents'] if d['name'] == '講義')
        self.assertTrue(lec['split_slides'])
        self.assertTrue(lec['parts'])
        lines = Path(lec['src']).read_text(encoding='utf-8').split('\n')
        for part in lec['parts']:
            self.assertTrue(part['name'].startswith('講義-'))
            self.assertTrue(lines[part['start_line'] - 1].startswith('# '))
            self.assertGreaterEqual(part['end_line'], part['start_line'])

    def test_a_lecture_says_whether_it_can_be_cut_into_handouts(self):
        """拡張は handouts を見て「回ごとの配布資料を作る」を出し、保存のたびに作り直す。
        回の区切り（::: {.session}）がなければ切り出せないので false。"""
        def lecture():
            return next(d for d in self.run_cli('documents', '--json')['documents']
                        if d['name'] == '講義')
        self.assertFalse(lecture()['handouts'])
        src = Path(lecture()['src'])
        text = src.read_text(encoding='utf-8')
        at = text.index('\n# ')
        src.write_text(text[:at] + '\n\n::: {.session #one}\n:::\n' + text[at:], encoding='utf-8')
        self.assertTrue(lecture()['handouts'])
        others = [d for d in self.run_cli('documents', '--json')['documents'] if d['name'] != '講義']
        self.assertFalse(any(d['handouts'] for d in others))

    def test_sessions_cover_the_cursor_without_gaps(self):
        """カーソル行から回を引くので、回と回のあいだに隙間があってはいけない。"""
        lec = next(d for d in self.run_cli('documents', '--json')['documents']
                   if d['name'] == '講義')
        for a, b in zip(lec['parts'], lec['parts'][1:]):
            self.assertEqual(a['end_line'] + 1, b['start_line'])

    def test_build_json_says_where_the_pdf_is(self):
        from octavo import cli
        import io, contextlib
        results = [build.Result(doc='paper', target='typst',
                                outputs=[Path('/tmp/body.typ')],
                                compiled=Path('/tmp/main.pdf'))]
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = cli.print_results_json(results)
        got = json.loads(buf.getvalue())
        self.assertEqual(code, 0)
        self.assertTrue(got['ok'])
        self.assertEqual(got['results'][0]['compiled'], str(Path('/tmp/main.pdf')))
        self.assertEqual(got['results'][0]['outputs'], [str(Path('/tmp/body.typ'))])

    def test_build_json_reports_a_failure(self):
        from octavo import cli
        import io, contextlib
        results = [build.Result(doc='paper', target='typst', ok=False,
                                report=['[組版] 失敗'])]
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = cli.print_results_json(results)
        got = json.loads(buf.getvalue())
        self.assertEqual(code, 1)
        self.assertFalse(got['ok'])
        self.assertIsNone(got['results'][0]['compiled'])
        self.assertIn('[組版] 失敗', got['results'][0]['report'])

    def test_build_json_says_pandoc_is_needed_when_it_is_missing(self):
        # a Word output without pandoc: the extension reads `needs` and offers to fetch pandoc
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), analysis=False, legacy=False, example=False)
        (root / 'docs' / 'w').mkdir(parents=True)
        (root / 'docs' / 'w' / 'w.md').write_text('---\ntitle: W\noutputs: [word]\n---\n\nText.\n',
                                                  encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_RUST='off')
        r = TypstWithoutPandoc._without_pandoc(
            [sys.executable, str(ROOT / 'bin' / 'octavo'), 'build', '--json', '--no-analysis', '--offline'],
            cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
        got = json.loads(r.stdout.strip().split('\n')[-1])
        self.assertFalse(got['ok'])
        self.assertEqual(got['needs'], ['pandoc'])
        # with nothing missing there is no `needs` (the Rust octavo's JSON has none either)
        buf = __import__('io').StringIO()
        with __import__('contextlib').redirect_stdout(buf):
            __import__('octavo.cli', fromlist=['cli']).print_results_json(
                [build.Result(doc='x', target='typst')])
        self.assertNotIn('needs', json.loads(buf.getvalue()))

# =====================================================================
class Anonymous(unittest.TestCase):
    """匿名審査用に組む。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p')
        self.root = self.d / 'p'
        (self.root / PAPER_MD).write_text(ded("""
            ---
            title: 題
            ---

            ## 1. はじめに

            本文。

            ::: {.no-anonymous}
            謝辞: 科研費…の助成を受けた。
            :::

            ::: {.anonymous-only}
            [謝辞は査読後に記載]
            :::
            """), encoding='utf-8')
        self.cfg = config.load(self.root / 'octavo.toml')
        # 著者名の突き合わせを試す側なので、名前はここで決める
        # （ひな型は '著者名' というただの placeholder）
        self.cfg['meta']['author'] = AUTHOR

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def body(self, anonymous: bool) -> str:
        doc = self.cfg.document('paper')
        backend = be.get('latex')
        ctx = Ctx(cfg=self.cfg, backend=backend, out_dir=self.root,
                  profile=doc.profile, doc_name='paper', anonymous=anonymous)
        ctx.values, _ = values.load(self.cfg)
        return build.preprocess(self.cfg, doc, backend, ctx, md.read(Path(doc.src)))[0]

    def test_acknowledgements_are_dropped_only_when_anonymous(self):
        self.assertIn('謝辞: 科研費', self.body(False))
        self.assertNotIn('謝辞は査読後', self.body(False))
        self.assertNotIn('謝辞: 科研費', self.body(True))
        self.assertIn('謝辞は査読後', self.body(True))

    def test_keep_classes_gets_the_flag(self):
        ctx = Ctx(cfg=self.cfg, backend=be.get('latex'), out_dir=self.root,
                  anonymous=True)
        self.assertIn('anonymous', ctx.keep_classes)

    def test_title_metadata_is_dropped(self):
        doc = self.cfg.document('paper')
        for anonymous, expected in ((False, True), (True, False)):
            ctx = Ctx(cfg=self.cfg, backend=be.get('docx'), out_dir=self.root,
                      profile='paper', anonymous=anonymous)
            ctx.meta = {'title': '題', 'author': AUTHOR, 'institute': '所属'}
            m = build._pandoc_meta(self.cfg, ctx)
            self.assertEqual('author' in m, expected)
            self.assertIn('title', m)

    def test_flags_file_contents(self):
        for anonymous, want in ((True, 'true'), (False, 'false')):
            ctx = Ctx(cfg=self.cfg, backend=be.get('latex'), out_dir=self.root,
                      anonymous=anonymous)
            name, text = be.get('latex').flags(ctx)
            self.assertEqual(name, 'flags.tex')
            self.assertIn(f'\\anonymous{want}', text)
            name, text = be.get('typst').flags(ctx)
            self.assertIn(f'#let anonymous = {want}', text)

    def test_guard_detection_ignores_declaration_and_comments(self):
        latex = be.get('latex')
        self.assertFalse(latex.uses_anonymous_guard(
            '\\newif\\ifanonymous\\anonymousfalse\n'))
        self.assertFalse(latex.uses_anonymous_guard('% \\ifanonymous を使う\n'))
        self.assertTrue(latex.uses_anonymous_guard(
            '\\newif\\ifanonymous\n\\ifanonymous\\else\\author{X}\\fi\n'))
        typst = be.get('typst')
        self.assertFalse(typst.uses_anonymous_guard('// #if anonymous と書く\n'))
        self.assertTrue(typst.uses_anonymous_guard('#if anonymous [A] else [B]\n'))

    def test_self_citations_are_found(self):
        (self.root / PAPER_MD).write_text('@sato2023 と @yamada2020。\n',
                                            encoding='utf-8')
        (self.root / 'literature.bib').write_text(
            '@article{sato2023, author={' + AUTHOR + '}, title={X}, date={2023}}\n'
            '@article{yamada2020, author={山田 太郎}, title={Y}, date={2020}}\n',
            encoding='utf-8')
        cfg = config.load(self.root / 'octavo.toml')
        cfg['meta']['author'] = AUTHOR
        self.assertEqual(check.self_citations(cfg), ['sato2023'])

    def test_bundle_flags_an_unguarded_author_name(self):
        out = self.cfg.out_dir('latex', self.cfg.document('paper'))
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'main.tex').write_text('\\author{' + AUTHOR + '}\n', encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymoustrue\n', encoding='utf-8')
        dest = self.d / 'sub'
        res = bundle.collect(self.cfg, 'latex', dest, self.cfg.document('paper'))
        bundle.check_anonymous(self.cfg, 'latex', dest, res)
        self.assertFalse(res.ok)
        self.assertTrue(any('is still in' in r for r in res.report))

    def test_bundle_accepts_a_guarded_author_name(self):
        out = self.cfg.out_dir('latex', self.cfg.document('paper'))
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'main.tex').write_text(
            '\\ifanonymous\\author{[匿名]}\\else\\author{' + AUTHOR + '}\\fi\n',
            encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymoustrue\n', encoding='utf-8')
        dest = self.d / 'sub'
        res = bundle.collect(self.cfg, 'latex', dest, self.cfg.document('paper'))
        bundle.check_anonymous(self.cfg, 'latex', dest, res)
        self.assertTrue(res.ok, '\n'.join(res.report))
        self.assertTrue(any('does not reach the typeset output' in r for r in res.report))

    def test_bundle_refuses_when_the_build_was_not_anonymous(self):
        out = self.cfg.out_dir('latex', self.cfg.document('paper'))
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymousfalse\n', encoding='utf-8')
        dest = self.d / 'sub'
        res = bundle.collect(self.cfg, 'latex', dest, self.cfg.document('paper'))
        bundle.check_anonymous(self.cfg, 'latex', dest, res)
        self.assertFalse(res.ok)
        self.assertTrue(any('no sign this was built anonymously' in r for r in res.report))


# =====================================================================
class WordReview(unittest.TestCase):
    """共著者が返してきた .docx から変更履歴を拾う。"""

    W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def make(self, body: str, comments: str = '') -> Path:
        import zipfile as zf
        p = self.d / 'back.docx'
        with zf.ZipFile(p, 'w') as z:
            z.writestr('word/document.xml',
                       f'<?xml version="1.0"?><w:document {self.W}><w:body>'
                       f'{body}</w:body></w:document>')
            if comments:
                z.writestr('word/comments.xml',
                           f'<?xml version="1.0"?><w:comments {self.W}>'
                           f'{comments}</w:comments>')
        return p

    def test_insertion_and_deletion(self):
        p = self.make(
            '<w:p><w:r><w:t>係数は 0.342</w:t></w:r>'
            '<w:ins w:id="1" w:author="田中" w:date="2026-09-05T10:11:00Z">'
            '<w:r><w:t>（有意）</w:t></w:r></w:ins>'
            '<w:del w:id="2" w:author="田中"><w:r><w:delText>。以上。</w:delText>'
            '</w:r></w:del></w:p>')
        paras = review.collect(p)
        self.assertEqual(len(paras), 1)
        kinds = [(c.kind, c.text) for c in paras[0].changes]
        self.assertEqual(kinds, [('ins', '（有意）'), ('del', '。以上。')])
        # 反映後の読み: 挿入は入り、削除は消える
        self.assertEqual(paras[0].context, '係数は 0.342（有意）')

    def test_comment_is_attached_to_its_paragraph(self):
        p = self.make(
            '<w:p><w:commentRangeStart w:id="7"/><w:r><w:t>先行研究</w:t></w:r>'
            '<w:commentRangeEnd w:id="7"/>'
            '<w:r><w:commentReference w:id="7"/></w:r></w:p>',
            '<w:comment w:id="7" w:author="田中" w:date="2026-09-05T10:20:00Z">'
            '<w:p><w:r><w:t>Sato (2021) にも触れては</w:t></w:r></w:p>'
            '</w:comment>')
        paras = review.collect(p)
        self.assertEqual([c.kind for c in paras[0].changes], ['comment'])
        self.assertEqual(paras[0].changes[0].text, 'Sato (2021) にも触れては')

    def test_a_comment_is_not_reported_twice(self):
        p = self.make(
            '<w:p><w:commentRangeStart w:id="1"/><w:r><w:t>x</w:t></w:r>'
            '<w:commentRangeEnd w:id="1"/>'
            '<w:r><w:commentReference w:id="1"/></w:r></w:p>',
            '<w:comment w:id="1" w:author="A"><w:p><w:r><w:t>note</w:t></w:r>'
            '</w:p></w:comment>')
        self.assertEqual(len(review.collect(p)[0].changes), 1)

    def test_untouched_paragraphs_are_skipped(self):
        p = self.make('<w:p><w:r><w:t>触っていない</w:t></w:r></w:p>')
        self.assertEqual(review.collect(p), [])

    def test_authors_are_counted(self):
        p = self.make(
            '<w:p><w:ins w:id="1" w:author="田中"><w:r><w:t>a</w:t></w:r></w:ins>'
            '<w:ins w:id="2" w:author="佐藤"><w:r><w:t>b</w:t></w:r></w:ins></w:p>')
        self.assertEqual(review.authors(review.collect(p)), {'田中': 1, '佐藤': 1})

    def test_a_non_docx_is_reported_not_raised(self):
        bad = self.d / 'x.docx'
        bad.write_text('これは zip ではない', encoding='utf-8')
        with self.assertRaises(review.DocxError):
            review.collect(bad)
        self.assertEqual(review.run(bad), 1)


# =====================================================================
class SubmissionChecks(unittest.TestCase):
    """投稿規定の分量と、複製パッケージ。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('paper', 'paper'), ('slides', 'talk')))
        self.root = self.d / 'p'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self, extra: str = '') -> config.Config:
        write_config(self.root, 
            "CONFIG = {'lang': 'ja', 'analysis': ['analysis/*.qmd'], "
            "'documents': {'paper': {'src': 'papers/paper/paper.md', 'profile': 'paper'},"
            " 'talk': {'src': 'slides/talk.md', 'profile': 'slides'}}" + extra + '}',
            encoding='utf-8')
        return config.load(self.root / 'octavo.toml')

    def test_no_limits_means_no_item(self):
        labels = [i.label for i in audit.collect(self.cfg())]
        self.assertNotIn('length', labels)

    def test_exceeding_a_limit_is_fatal(self):
        cfg = self.cfg(", 'word_limit': 5")
        item = {i.label: i for i in audit.collect(cfg)}['length']
        self.assertFalse(item.ok)
        self.assertTrue(item.fatal)

    def test_limits_apply_to_papers_only(self):
        """投稿規定は論文のもの。同じリポジトリのスライドを数えて落とさない。"""
        cfg = self.cfg(", 'word_limit': 5")
        lines = {i.label: i for i in audit.collect(cfg)}['length'].lines
        self.assertTrue(any('paper' in line for line in lines))
        self.assertFalse(any('talk' in line for line in lines))

    def test_within_a_limit_is_ok(self):
        cfg = self.cfg(", 'word_limit': 100000")
        item = {i.label: i for i in audit.collect(cfg)}['length']
        self.assertTrue(item.ok)

    def test_abstract_is_measured_separately(self):
        cfg = self.cfg(", 'abstract_char_limit': 5")
        over = [line for line in
                {i.label: i for i in audit.collect(cfg)}['length'].lines
                if 'abstract' in line]
        self.assertTrue(over)

    def test_replication_package_contents(self):
        cfg = self.cfg()
        (self.root / 'data' / 'derived' / 'clean.csv').write_text(
            'a\n1\n', encoding='utf-8')
        dest = self.d / 'rep'
        res = bundle.replication(cfg, dest)
        names = {p.relative_to(dest).as_posix() for p in res.files}
        self.assertIn('analysis/analysis.qmd', names)
        self.assertIn('assets/values/analysis.json', names)
        self.assertIn('data/HASHES.json', names)
        self.assertIn('data/derived/clean.csv', names)
        self.assertIn('analysis/octavo.R', names)
        self.assertIn('README.md', names)
        self.assertIn('literature.bib', names)

    def test_replication_keeps_the_project_layout(self):
        # 分析の書き出し先（assets/…）も、手で描いた図の元（figures/*.typ）も、プロジェクトと同じ場所
        cfg = self.cfg()
        (self.root / 'figures' / 'dag.typ').write_text('#box[]', encoding='utf-8')
        names = {p.relative_to(self.d / 'rep2').as_posix()
                 for p in bundle.replication(cfg, self.d / 'rep2').files}
        self.assertIn('figures/dag.typ', names)
        self.assertTrue(any(n.startswith('assets/figures/') for n in names), names)
        self.assertTrue(any(n.startswith('assets/tables/') for n in names), names)

    def test_raw_data_is_excluded_unless_asked(self):
        cfg = self.cfg()
        (self.root / 'data' / 'raw' / 'survey.csv').write_text(
            'a\n1\n', encoding='utf-8')
        plain = {p.name for p in bundle.replication(cfg, self.d / 'a').files}
        self.assertNotIn('survey.csv', plain)
        withraw = {p.name for p in
                   bundle.replication(cfg, self.d / 'b', with_raw=True).files}
        self.assertIn('survey.csv', withraw)

    def test_replication_readme_mentions_the_session(self):
        cfg = self.cfg()
        text = (bundle.replication(cfg, self.d / 'c').out / 'README.md') \
            .read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertIn('octavo data status', text)


class CitationsByLanguage(unittest.TestCase):
    """日本語の文書: 英語の文献は英語の決まりで、日本語の文献（langid）は日本語の形で組む。"""

    BIB = textwrap.dedent("""\
        @article{smith2003, author={Smith, John and Taylor, Ann and Brown, Bob and Green, Carl},
          title={An Example Article}, journaltitle={Journal of Examples}, date={2003},
          volume={4}, pages={1--10}, langid={english}}
        @article{yamada2020, author={山田, 太郎 and 田中, 花子}, title={日本語論文の例},
          journaltitle={見本学会誌}, date={2020}, volume={12}, pages={1--20}, langid={japanese}}
        @book{sato2018, author={佐藤, 一郎 and 鈴木, 次郎 and 高橋, 三郎 and 伊藤, 四郎},
          title={日本語の本}, publisher={見本出版}, date={2018}, langid={japanese}}
        @incollection{kato2015, author={加藤, 五郎}, title={論文集の章}, booktitle={論文集の名前},
          editor={中村, 六郎}, publisher={見本出版}, date={2015}, pages={10--20}, langid={japanese}}
        @article{ito2021, author={伊藤, 七子}, title={号と DOI}, journaltitle={見本学会誌},
          date={2021}, volume={3}, number={2}, pages={5--9}, doi={10.1234/abcd}, langid={japanese}}
        """)

    # APA のように、2人を & でつなぎ、年の前に , を置く書式（CSL はキャッシュで CI に無いので、ここで書く）
    APA_LIKE = textwrap.dedent("""\
        <?xml version="1.0" encoding="utf-8"?>
        <style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
          <info><title>t</title><id>t</id><updated>2020-01-01T00:00:00+00:00</updated></info>
          <citation et-al-min="3" et-al-use-first="1">
            <layout prefix="(" suffix=")" delimiter="; ">
              <group delimiter=", "><names variable="author"><name form="short" and="symbol"/></names>
              <date variable="issued"><date-part name="year"/></date></group></layout>
          </citation>
          <bibliography><layout><names variable="author"><name and="symbol"/></names>
            <text value=". "/><text variable="title" font-style="italic"/></layout></bibliography>
        </style>
        """)

    def filter_for(self, lang, **cfg_over):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'p'
            make_project(root, docs=(), lang=lang, analysis=False)
            cfg = config.load(root / 'octavo.toml')
            cfg._v.update(cfg_over)
            ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=root, profile='paper')
            return build.citation_filter(cfg, ctx)

    def test_only_japanese_documents_use_the_filter(self):
        self.assertEqual(self.filter_for('ja').name, 'japanese.lua')
        self.assertIsNone(self.filter_for('en'))
        self.assertIsNone(self.filter_for('ja', citations_by_language=False))
        self.assertIsNone(self.filter_for('ja', csl_locale='en-US'))

    def run_filter(self, text, csl=None, form=None):
        with tempfile.TemporaryDirectory() as tmp:
            bib = Path(tmp) / 'r.bib'
            bib.write_text(self.BIB, encoding='utf-8')
            style = None
            if csl:
                style = Path(tmp) / 's.csl'
                style.write_text(csl, encoding='utf-8')
            lua = tmpl.find('citations/japanese.lua')
            args = pandocrun.citeproc_args(bib, style, 'ja-JP', '参考文献', lua_filter=lua)
            from octavo import jaforms
            spec = form if isinstance(form, dict) else jaforms.forms(None)[form or 'standard']
            args += jaforms.meta_args(spec)
            self.assertIn('--lua-filter', args)
            self.assertNotIn('--citeproc', args)
            return pandocrun.run(text, ['-f', 'markdown', '-t', 'plain', '--wrap=none', *args],
                                 cwd=Path(tmp))

    @unittest.skipUnless(HAVE_PANDOC and pandocrun.at_least(2, 19, 1), 'needs pandoc 2.19.1+')
    def test_japanese_entries_do_not_depend_on_the_style(self):
        out = self.run_filter('[@yamada2020]、[@sato2018]、[@kato2015]、[@ito2021]。\n',
                              self.APA_LIKE)
        self.assertIn('(山田・田中, 2020)', out)              # & も ・ に。年の前の , は書式のまま
        self.assertIn('(佐藤ほか, 2018)', out)
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12: 1–20.', out)
        self.assertIn('加藤五郎（2015）「論文集の章」中村六郎編『論文集の名前』見本出版, 10–20.', out)
        self.assertIn('伊藤七子（2021）「号と DOI」『見本学会誌』3（2）: 5–9. '
                      'https://doi.org/10.1234/abcd', out)
        self.assertNotIn('山田太郎.', out)                     # 書式の書誌の形（名前. 題）は使わない

    @unittest.skipUnless(HAVE_PANDOC and pandocrun.at_least(2, 19, 1), 'needs pandoc 2.19.1+')
    def test_the_form_of_japanese_works_can_be_chosen(self):
        text = '[@yamada2020]、[@sato2018]、[@kato2015]、[@ito2021]。\n'
        out = self.run_filter(text, form='fullwidth')
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12巻、1–20頁。', out)
        self.assertIn('佐藤一郎・鈴木次郎・高橋三郎・伊藤四郎（2018）『日本語の本』見本出版。', out)
        self.assertIn('加藤五郎（2015）「論文集の章」中村六郎編『論文集の名前』見本出版、10–20頁。', out)
        self.assertIn('伊藤七子（2021）「号と DOI」『見本学会誌』3巻2号、5–9頁。 '
                      'https://doi.org/10.1234/abcd', out)
        out = self.run_filter(text, form='period')
        self.assertIn('山田太郎・田中花子．2020．「日本語論文の例」『見本学会誌』12巻、1–20頁。', out)
        # 本文中の引用は書式（CSL）のまま
        self.assertIn('(山田・田中 2020)', out)

    def test_the_form_reaches_the_filter_only_when_it_is_used(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'p'
            make_project(root, docs=(), lang='ja', analysis=False)
            cfg = config.load(root / 'octavo.toml')
            cfg._v['japanese_citation_form'] = 'period'
            ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=root, profile='paper')
            got = build.citation_form_args(cfg, ctx)
            self.assertIn('octavo-ja-head={author}．{year}．', got)
            self.assertIn('octavo-ja-stop=。', got)
            cfg._v['citations_by_language'] = False
            self.assertEqual(build.citation_form_args(cfg, ctx), [])

    def test_the_samples_are_made_from_the_forms(self):
        from octavo import jaforms
        got = {k: jaforms.sample(f) for k, f in jaforms.forms(None).items()}
        self.assertEqual(got, {
            'standard': '山田太郎・田中花子（2020）「題」『誌名』12（3）: 1–20.',
            'fullwidth': '山田太郎・田中花子（2020）「題」『誌名』12巻3号、1–20頁。',
            'period': '山田太郎・田中花子．2020．「題」『誌名』12巻3号、1–20頁。'})

    def test_a_project_adds_a_form_and_changes_a_part(self):
        from octavo import confedit, jaforms
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'p'
            make_project(root, docs=(), lang='ja', analysis=False)
            p = add_config(root / 'octavo.toml', japanese_citation_forms={
                'mine': {'base': 'fullwidth', 'head': '{author}［{year}］'}, 'standard': {'stop': ''}},
                japanese_citation_form='mine')
            cfg = config.load(p)
            forms = jaforms.of(cfg)
            self.assertEqual(list(forms), ['standard', 'fullwidth', 'period', 'mine'])
            self.assertEqual(jaforms.sample(forms['mine']), '山田太郎・田中花子［2020］「題」『誌名』12巻3号、1–20頁。')
            self.assertTrue(jaforms.sample(forms['standard']).endswith('1–20'))     # 部品だけ変えた
            row = next(r for r in confedit.show(cfg) if r['key'] == 'japanese_citation_form')
            self.assertEqual(row['choices'][-1], 'mine')
            self.assertEqual(len(row['samples']), 4)
            confedit.set_value(p, 'japanese_citation_form', 'period')
            with self.assertRaises(confedit.EditError):
                confedit.set_value(p, 'japanese_citation_form', 'nenpo')

    def test_a_form_with_a_mistake_is_refused(self):
        from octavo import jaforms
        for extra, says in (({'x': {'head': '{author}'}}, 'lacks'),
                            ({'x': {'base': 'nope'}}, 'nope'),
                            ({'x': {'base': 'standard', 'heading': ''}}, 'heading'),
                            ({'x': {'base': 'standard', 'stop': '{year}'}}, '{year}'),
                            ({'x': {'base': 'y'}, 'y': {'base': 'x'}}, 'its own base')):
            with self.assertRaises(jaforms.FormError) as e, unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
                jaforms.forms(None, extra)
            self.assertIn(says, str(e.exception))

    @unittest.skipUnless(HAVE_PANDOC and pandocrun.at_least(2, 19, 1), 'needs pandoc 2.19.1+')
    def test_the_filter_uses_the_parts_it_is_given(self):
        from octavo import jaforms
        mine = jaforms.forms(None, {'mine': {'base': 'fullwidth', 'head': '{author}［{year}］',
                                             'book_title': '〈{title}〉', 'pages_sep': ' '}})['mine']
        out = self.run_filter('[@yamada2020]、[@sato2018]、[@ito2021]。\n', form=mine)
        self.assertIn('山田太郎・田中花子［2020］「日本語論文の例」『見本学会誌』12巻 1–20頁。', out)
        self.assertIn('〈日本語の本〉見本出版。', out)
        self.assertIn('『見本学会誌』3巻2号 5–9頁。 https://doi.org/10.1234/abcd', out)
        self.assertIn('(山田・田中 2020)', out)                 # 本文中の引用は書式（CSL）のまま
        # 見本（Python）とフィルター（Lua）は同じ組み方
        self.assertEqual(jaforms.sample(mine), '山田太郎・田中花子［2020］「題」『誌名』12巻3号 1–20頁。')

    def test_an_unknown_form_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / 'x.config.py'
            p.write_text("CONFIG = {'japanese_citation_form': 'nenpo'}", encoding='utf-8')
            with self.assertRaises(SystemExit), contextlib_redirect():
                config.load(p)

    @unittest.skipUnless(HAVE_PANDOC and pandocrun.at_least(2, 19, 1), 'needs pandoc 2.19.1+')
    def test_each_work_in_its_own_language(self):
        out = self.run_filter('@smith2003、[@yamada2020]、@sato2018。\n')
        self.assertIn('Smith et al. (2003)', out)            # 英語の文献は英語のまま
        self.assertIn('(山田・田中 2020)', out)
        self.assertIn('佐藤ほか (2018)', out)
        self.assertIn('Ann Taylor, Bob Brown, and Carl Green. 2003.', out)
        self.assertIn('“An Example Article.”', out)
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12: 1–20.', out)
        self.assertIn('伊藤四郎（2018）『日本語の本』見本出版.', out)
        self.assertNotIn('年', out)                          # ja-JP の「2003年」にならない
        self.assertNotIn('ほか (2003', out)


class MathMacros(unittest.TestCase):
    """数式のマクロ。論文の本文・要旨・付録と講義の回ごとのデッキは別々に pandoc に
    通すので、定義を集めてそれぞれに付け直す（さもないと、どこかで効かない）。"""

    SRC = ded("""
        ---
        title: T
        ---

        \\newcommand{\\E}{\\mathbb{E}}
        \\DeclareMathOperator{\\Cov}{Cov}

        ```latex
        \\newcommand{\\Shown}{only an example}
        ```

        ## 要旨

        期待値 $\\E[y]$。

        ## 1. はじめに

        本文でも $\\E[x]$。
        """)

    def test_definitions_outside_code_are_collected_once(self):
        got = md.math_macros(self.SRC, '\\newcommand{\\E}{\\mathbb{E}}\n\\renewcommand{\\x}{y}\n')
        self.assertEqual(got, ['\\newcommand{\\E}{\\mathbb{E}}',
                               '\\DeclareMathOperator{\\Cov}{Cov}',
                               '\\renewcommand{\\x}{y}'])
        self.assertEqual(md.math_macros('\\newcommandfoo\n'), [])

    def test_they_are_dropped_where_written_but_code_is_left_alone(self):
        out = md.drop_math_macros(self.SRC)
        self.assertNotIn('\\newcommand{\\E}', out)
        self.assertNotIn('\\DeclareMathOperator', out)
        self.assertIn('\\newcommand{\\Shown}', out)

    def test_every_part_gets_them(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p', docs=(('paper', 'paper'),))
        cfg = config.load(d / 'p' / 'octavo.toml')
        doc = cfg.document('paper')
        backend = be.get('typst')
        ctx = Ctx(cfg=cfg, backend=backend, out_dir=d, profile='paper')
        ctx.math_macros = md.math_macros(self.SRC)
        body, abstract = build.preprocess(cfg, doc, backend, ctx, self.SRC)
        for part in (body, abstract):
            self.assertIn('\\newcommand{\\E}{\\mathbb{E}}', part)
            self.assertEqual(part.count('\\newcommand{\\E}'), 1)   # 二重に定義しない

    def test_passed_through_definitions_leave_the_output(self):
        tex = '\\newcommand{\\E}{\\mathbb{E}}\n\\(\\mathbb{E}[x]\\)\n'
        self.assertEqual(md.drop_output_macros(tex, ['\\newcommand{\\E}{\\mathbb{E}}']),
                         '\\(\\mathbb{E}[x]\\)\n')

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc がない')
    def test_body_abstract_appendix_and_sessions_all_expand(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc が古い')
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'paper'), ('lecture', 'lec')))
        # 論文: 定義は最初の見出しの前（題の周りと一緒に落とされやすい所）
        paper = root / 'papers' / 'paper' / 'paper.md'
        text = paper.read_text(encoding='utf-8')
        at = text.index('\n# ')
        text = text[:at] + '\n\n\\newcommand{\\E}{\\mathbb{E}}\n' + text[at:]
        text = re.sub(r'(\n# (?:要旨|Abstract)\s*\n+)', r'\1要旨で $\\E[y]$。\n\n', text, count=1)
        text = re.sub(r'(\n# はじめに[^\n]*\n)', r'\1\n本文で $\\E[x]$。\n', text, count=1)
        paper.write_text(text, encoding='utf-8')
        (root / 'papers' / 'paper' / 'appendix.md').write_text(
            '## 付録A．補足\n\n付録で $\\E[z]$。\n', encoding='utf-8')
        # 講義: 定義は最初の `#` の前（回ごとに分けると落ちる所）
        lec = root / 'lectures' / 'lec.md'
        text = lec.read_text(encoding='utf-8')
        at = text.index('\n# ')
        text = text[:at] + '\n\n\\newcommand{\\E}{\\mathbb{E}}\n' + text[at:]
        lec.write_text(re.sub(r'(\n# [^\n]*\n)', r'\1\n回で $\\E[w]$。\n', text), encoding='utf-8')
        cfg = config.load(root / 'octavo.toml')

        for tgt, ext in (('typst', '.typ'), ('latex', '.tex')):
            for appendix in (False, True):
                r = build.build_one(cfg, cfg.document('paper'), tgt, appendix=appendix,
                                    citations=False, offline=True)
                self.assertTrue(r.ok, '\n'.join(r.report))
            out = cfg.out_dir(tgt, cfg.document('paper'))
            for f in ('body', 'abstract', 'appendix'):
                text = (out / (f + ext)).read_text(encoding='utf-8')
                self.assertIn('bb(E)' if tgt == 'typst' else '\\mathbb{E}', text, f + ext)
                self.assertNotIn('\\newcommand{\\E}', text, f + ext)   # main.tex で二重定義しない
        parts = cfg.parts(cfg.document('lec'))
        self.assertTrue(parts)
        for part in parts:
            r = build.build_one(cfg, part, 'typst-slides', citations=False, offline=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            deck = (cfg.out_dir('typst-slides', part) / f'lec-slides-{part.part}.typ').read_text(encoding='utf-8')
            self.assertIn('bb(E)', deck, part.name)


class CrossRefs(unittest.TestCase):
    """図・表・式・節のラベルと参照（crossref.py）。番号は組版が振り、原稿は名前で指す。"""

    SRC = ded("""
        ## はじめに {#sec-intro}

        @sec-analysisで述べる。推移は@fig-trendに、式は[-@eq-model]。

        ![推移](assets/figures/trend.png){#fig-trend}

        ![](assets/figures/bare.png)

        $$
        y = x
        $$

        ## 分析 {#sec-analysis}

        ### 細目 {#sec-detail}

        | a | b |
        |---|---|
        | 1 | 2 |

        : 記述統計 {#tbl-desc}

        : 分析の表 {#tbl-summary}

        $$
        y = a + b x
        $$ {#eq-model}

        ![キャプションだけの図](assets/figures/x.png)

        ## 補足 {.unnumbered}

        ```markdown
        ![見本](assets/figures/code.png){#fig-code}  と @fig-nowhere は数えない
        ```
        """)

    def items(self, **kw):
        return {(i.kind, i.label): i for i in crossref.number(self.SRC, **kw).items}

    def test_numbers_by_section(self):
        got = self.items()
        self.assertEqual(got[('sec', 'sec-intro')].number, '1')
        self.assertEqual(got[('sec', 'sec-detail')].number, '2.1')
        self.assertEqual(got[('fig', 'fig-trend')].number, '1.1')
        # キャプションのない図は数えない。ラベルのないキャプション付きの図は数える
        self.assertEqual(got[('fig', None)].number, '2.1')
        self.assertEqual(got[('tbl', 'tbl-desc')].number, '2.1')
        self.assertEqual(got[('tbl', 'tbl-summary')].number, '2.2')
        self.assertTrue(got[('tbl', 'tbl-summary')].external)     # 中身のないキャプション
        self.assertFalse(got[('tbl', 'tbl-desc')].external)
        # ラベルのない式は数えない
        self.assertEqual(got[('eq', 'eq-model')].number, '2.1')
        self.assertNotIn(('sec', None), got)                      # {.unnumbered}
        self.assertNotIn(('fig', 'fig-code'), got)                # コードの中

    def test_numbers_straight_through(self):
        got = self.items(mode='document')
        self.assertEqual(got[('fig', 'fig-trend')].number, '1')
        self.assertEqual(got[('fig', None)].number, '2')

    def test_appendix_letters(self):
        got = {(i.kind, i.label): i for i in crossref.number(self.SRC, appendix=True).items}
        self.assertEqual(got[('sec', 'sec-analysis')].number, 'B')
        self.assertEqual(got[('tbl', 'tbl-desc')].number, 'B.1')
        self.assertEqual(crossref.text_of(got[('sec', 'sec-analysis')], 'ja'), '付録B')
        self.assertEqual(crossref.text_of(got[('sec', 'sec-analysis')], 'en'), 'Appendix B')

    def test_a_session_deck_keeps_the_handout_number(self):
        got = {i.label: i for i in crossref.number('## 枠\n\n![図](a.png){#fig-a}\n',
                                                   top=1, section=3).items if i.label}
        self.assertEqual(got['fig-a'].number, '3.1')

    def test_references_end_at_japanese_and_skip_code_and_comments(self):
        refs = crossref.references(self.SRC + '\n<!-- @fig-hidden -->\n'
                                   'メール a@fig-x.jp、`@fig-code`\n')
        self.assertEqual([(lab, short) for lab, short, _ in refs],
                         [('sec-analysis', False), ('fig-trend', False), ('eq-model', True)])

    def test_replacement_and_unknown_labels(self):
        known = crossref.number(self.SRC).labels()
        report = []
        out = crossref.replace_references(
            self.SRC + '\n@tbl-nowhere\n', known,
            lambda it, short: crossref.text_of(it, 'ja', short), report)
        self.assertIn('第2節で述べる', out)
        self.assertIn('推移は図1.1に', out)
        self.assertIn('式は(2.1)', out)
        self.assertIn('??', out)
        self.assertIn('@fig-nowhere', out)                       # コードの中は触らない
        self.assertTrue(any('tbl-nowhere' in r for r in report))

    def test_equation_labels_go_inside_the_math(self):
        out = crossref.label_equations('$$\ny = x\n$$ {#eq-m}\n')
        self.assertIn('\\label{eq-m} $$', out)
        tagged = crossref.label_equations('$$ y = x $$ {#eq-m}\n', tag_for=lambda lab: '(2.1)')
        self.assertIn('\\qquad (2.1)', tagged)
        self.assertNotIn('{#eq-m}', tagged)

    def test_crossrefs_are_not_citations(self):
        keys = md.cited_keys('@smith2003 と @fig-trendに、[@tbl-desc] と @eq-model。')
        self.assertEqual(keys, {'smith2003'})

    def test_word_gets_numbers_written_in(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p', docs=(('paper', 'paper'),))
        cfg = config.load(d / 'p' / 'octavo.toml')
        backend = be.get('docx')
        ctx = Ctx(cfg=cfg, backend=backend, out_dir=d / 'out', profile='paper')
        body, known = build.apply_crossrefs(self.SRC, cfg.document('paper'), backend, ctx)
        # 論文の既定は通し番号
        self.assertIn('## 1. はじめに {#sec-intro}', body)
        self.assertIn('### 2.1　細目', body)
        self.assertIn('![図1　推移]', body)
        self.assertIn(': 表1　記述統計 {#tbl-desc}', body)
        self.assertIn('\\qquad (1) $$', body)
        self.assertIn('[第2節](#sec-analysis)', body)             # ブックマークへのリンク
        # crossref_numbering: 'section' なら節ごと
        cfg._v['crossref_numbering'] = 'section'
        body, known = build.apply_crossrefs(self.SRC, cfg.document('paper'), backend, ctx)
        self.assertIn('![図1.1　推移]', body)
        self.assertIn(': 表2.1　記述統計 {#tbl-desc}', body)
        self.assertIn('\\qquad (2.1) $$', body)

    def test_labels_and_link_targets_are_not_counted_as_prose(self):
        text = '## 分析 {#sec-analysis}\n\n![推移](../../assets/figures/trend.png){#fig-trend width=80%}\n'
        self.assertEqual(md.char_count(text), len('分析推移'))
        self.assertEqual(md.word_count('## Data {#sec-data}\n\nSee [the site](https://x.org).')[0], 4)

    def test_appendix_labels_resolve_natively_only_when_main_includes_the_appendix(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'paper'),))
        cfg = config.load(root / 'octavo.toml')
        doc = cfg.document('paper')
        for target, expect_local in (('typst', False), ('docx', False)):
            backend = be.get(target)
            ctx = Ctx(cfg=cfg, backend=backend, out_dir=d / 'o', profile='paper')
            build.sibling_crossrefs(cfg, doc, backend, ctx, appendix=False)
            self.assertIn('tbl-definitions', ctx.crossrefs)            # 付録のラベルは知っている
            self.assertEqual('tbl-definitions' in ctx.crossref_local, expect_local, target)
        # 付録を本文の続きに付ける（appendix_separate: false）と、組版側が参照を張れる
        cfg._v['appendix_separate'] = False
        backend = be.get('typst')
        ctx = Ctx(cfg=cfg, backend=backend, out_dir=d / 'o', profile='paper')
        build.sibling_crossrefs(cfg, doc, backend, ctx, appendix=False)
        self.assertIn('tbl-definitions', ctx.crossref_local)
        self.assertEqual(backend.fmt_ref(ctx.crossrefs['tbl-definitions'], False, ctx),
                         '`#ref(<tbl-definitions>)`{=typst}')

    def test_check_reports_missing_duplicate_and_unused(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'paper'),))
        (root / 'papers' / 'paper' / 'paper.md').write_text(ded("""
            ## はじめに {#sec-intro}

            @fig-nowhere を見る。

            ![A](a.png){#fig-a}

            ![B](b.png){#fig-a}
            """), encoding='utf-8')
        got = crossref.collect(config.load(root / 'octavo.toml'))
        self.assertEqual([w for _, w in got['missing']], ['@fig-nowhere'])
        self.assertEqual([w for _, w in got['duplicate']], ['#fig-a'])
        in_paper = lambda rows: [w for at, w in rows if at.startswith('papers/paper/paper.md')]
        self.assertEqual(in_paper(got['unused']), ['#fig-a'])


# =====================================================================
@unittest.skipUnless(HAVE_PANDOC, 'pandoc がない')
class EndToEnd(unittest.TestCase):
    """実際に pandoc を呼んで変換する。引用の解決は環境に依存するので外す。"""

    @classmethod
    def setUpClass(cls):
        cls.d = Path(tempfile.mkdtemp())
        make_project(cls.d / 'p', docs=ALL_KINDS)
        cls.cfg = config.load(cls.d / 'p' / 'octavo.toml')

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    def build(self, doc, target):
        r = build.build_one(self.cfg, self.cfg.document(doc), target,
                            citations=False, offline=True)
        return r

    def test_latex_body(self):
        r = self.build('paper', 'latex')
        self.assertTrue(r.ok, '\n'.join(r.report))
        # main.tex は既定では作らない。なければ足し方を言う
        self.assertTrue(any('octavo new paper paper --tex' in line for line in r.report),
                        r.report)
        tex = (self.cfg.out_dir('latex', self.cfg.document('paper')) / 'body.tex').read_text(encoding='utf-8')
        self.assertIn(r'\section{はじめに}\label{sec-intro}', tex)
        self.assertIn(r'\includegraphics', tex)
        self.assertIn(r'第\ref{sec-intro}節', tex)
        self.assertIn(r'図\ref{fig-trend}', tex)
        self.assertIn(r'表\ref{tbl-summary}', tex)
        self.assertIn(r'\caption{記述統計}\label{tbl-summary}', tex)   # 分析の表を包む
        self.assertIn(r'\begin{equation}', tex)                         # ラベルのある式
        crossref_tex = (self.cfg.out_dir('latex', self.cfg.document('paper'))
                        / 'crossref.tex').read_text(encoding='utf-8')
        # 論文は通し番号（節で数え直さない）。付録は \appendix から A1
        self.assertNotIn(r'\counterwithin{figure}{section}', crossref_tex)
        self.assertIn(r'\renewcommand{\thefigure}{A\arabic{figure}}', crossref_tex)
        self.assertTrue((self.cfg.out_dir('latex', self.cfg.document('paper')) / 'abstract.tex').exists())

    def test_latex_has_no_yaml_leak(self):
        self.build('paper', 'latex')
        tex = (self.cfg.out_dir('latex', self.cfg.document('paper')) / 'body.tex').read_text(encoding='utf-8')
        self.assertNotIn('title:', tex)

    def test_handout_is_standalone(self):
        r = self.build('講義', 'latex')
        self.assertTrue(r.ok, '\n'.join(r.report))
        tex = (self.cfg.out_dir('latex') / '講義.tex').read_text(encoding='utf-8')
        self.assertIn(r'\begin{document}', tex)
        self.assertIn('ltjsarticle', tex)
        self.assertIn('プリントにだけ出る', tex)
        self.assertNotIn('スライドにだけ出る', tex)

    def test_beamer_drops_handout_only(self):
        r = self.build('講義', 'beamer')
        self.assertTrue(r.ok, '\n'.join(r.report))
        tex = (self.cfg.out_dir('beamer') / '講義.tex').read_text(encoding='utf-8')
        self.assertIn(r'\begin{frame}', tex)
        self.assertIn('スライドにだけ出る', tex)
        self.assertNotIn('プリントにだけ出る', tex)

    def test_docx_written(self):
        r = self.build('paper', 'docx')
        self.assertTrue(r.ok, '\n'.join(r.report))
        p = self.cfg.out_dir('docx') / 'paper.docx'
        self.assertTrue(p.exists())
        self.assertGreater(p.stat().st_size, 4000)

    def test_typst_refuses_on_old_pandoc(self):
        r = self.build('paper', 'typst')
        if pandocrun.at_least(3, 1):
            self.assertTrue(r.ok, '\n'.join(r.report))
        else:
            self.assertFalse(r.ok)
            self.assertIn('pandoc 3.1', '\n'.join(r.report))

    def test_typst_citations_are_formatted_by_csl(self):
        # 新しい pandoc は --citeproc でも #cite(<key>) を出す。CSL の書式が
        # 捨てられ、main.typ に書誌がないので typst compile も止まる
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        r = build.build_one(self.cfg, self.cfg.document('paper'), 'typst',
                            citations=True, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (self.cfg.out_dir('typst', self.cfg.document('paper')) / 'body.typ').read_text(encoding='utf-8')
        self.assertNotIn('#cite(', typ)
        self.assertIn('2020', typ)

    def test_the_bibliography_heading_is_a_heading(self):
        """`##` で書いた原稿は段を1つ上げて変換する。pandoc が差し込む書誌の見出しにも
        それが効いて0段目（ただの段落）になっていた。"""
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        doc = self.cfg.document('paper')
        title = self.cfg['reference_section_title']
        r = build.build_one(self.cfg, doc, 'typst', citations=True, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (self.cfg.out_dir('typst', doc) / 'body.typ').read_text(encoding='utf-8')
        self.assertIn(f'#heading(level: 1, numbering: none)[{title}]', typ)
        self.assertNotIn(f'\n{title}\n', typ)
        r = build.build_one(self.cfg, doc, 'latex', citations=True, offline=True)
        tex = (self.cfg.out_dir('latex', doc) / 'body.tex').read_text(encoding='utf-8')
        self.assertIn(f'\\section*{{{title}}}', tex)

    @unittest.skipUnless(shutil.which('typst'), 'typst がない')
    def test_typst_compiles_to_pdf(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        for doc, target in (('paper', 'typst'),          # main.typ 方式
                            ('講義', 'typst'),           # 完結した文書
                            ('講義', 'typst-slides'),
                            ('講義-02', 'typst-slides'),  # 講義ノートを分けた1回分
                            ('slides', 'typst-slides')):
            r = build.build_one(self.cfg, self.cfg.document(doc), target,
                                citations=True, offline=True, do_compile=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            self.assertIsNotNone(r.compiled, '\n'.join(r.report))
            self.assertTrue(r.compiled.exists())

    @unittest.skipUnless(shutil.which('typst'), 'typst がない')
    def test_a_missing_citation_does_not_stop_the_pdf(self):
        """.bib に無いキーが1つあるだけで、書誌の項目へのリンク先が無いと Typst が止まっていた。"""
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        doc = self.cfg.document('paper')
        before = doc.src.read_text(encoding='utf-8')
        try:
            # 要旨でも参考文献でもない本文に
            # 本文と要旨の両方に（要旨は書誌を付けずに組むのでリンクにならないが、それも確かめる）
            text = before.replace('{#sec-intro}\n', '{#sec-intro}\n\n本文 [@nosuchkey2099] と。\n', 1)
            text = text.replace('ここに要旨を書く。', 'ここに要旨 [@nosuchkey2098] を書く。', 1)
            doc.src.write_text(text, encoding='utf-8')
            r = build.build_one(self.cfg, doc, 'typst', citations=True, offline=True,
                                do_compile=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            self.assertIsNotNone(r.compiled, '\n'.join(r.report))
            self.assertTrue(any('nosuchkey2099' in l and '.bib' in l for l in r.report), r.report)
        finally:
            doc.src.write_text(before, encoding='utf-8')

    def test_example_marks_never_reach_the_output(self):
        # ひな型の印は HTML コメントなので、組版には1つも出てはいけない
        # （閉じの印を段落に続けて書くと、キャプションに文字列として入る）
        for doc, target in (('paper', 'typst'), ('paper', 'latex'),
                            ('slides', 'typst-slides'), ('講義', 'typst')):
            r = build.build_one(self.cfg, self.cfg.document(doc), target,
                                citations=False, offline=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            for out in self.cfg.out_dir(target, self.cfg.document(doc)).glob('*'):
                if out.suffix in ('.typ', '.tex'):
                    self.assertNotIn('octavo:example',
                                     out.read_text(encoding='utf-8'),
                                     f'{doc} -> {target}: {out.name}')

    def test_an_uncaptioned_figure_path_is_rebased(self):
        # キャプションのない図は fmt_figure を通らないので、rebase_links が
        # 直していないと `../assets/figures/…` のまま出て組版が落ちる
        doc = self.cfg.document('slides')
        original = doc.src.read_text(encoding='utf-8')
        self.addCleanup(doc.src.write_text, original, encoding='utf-8')
        doc.src.write_text('---\ntitle: 図\n---\n\n## 図だけ\n\n'
                           '![](../assets/figures/trend.png)\n', encoding='utf-8')
        r = build.build_one(self.cfg, doc, 'typst-slides',
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (self.cfg.out_dir('typst-slides', doc)
               / 'slides.typ').read_text(encoding='utf-8')
        self.assertIn('../../assets/figures/trend.pdf', typ)     # Typst は .pdf（ベクター）
        self.assertNotIn('"../assets/figures/', typ)
        # 素通りしていたときは check が「OK」と言ってしまっていた
        self.assertFalse(any('not reachable from the output' in line for line in r.report),
                         '\n'.join(r.report))

    def test_a_path_that_resolves_nowhere_is_reported(self):
        doc = self.cfg.document('slides')
        original = doc.src.read_text(encoding='utf-8')
        self.addCleanup(doc.src.write_text, original, encoding='utf-8')
        doc.src.write_text('---\ntitle: 図\n---\n\n## 図だけ\n\n'
                           '![](../assets/figures/typo/trend.png)\n', encoding='utf-8')
        r = build.build_one(self.cfg, doc, 'typst-slides',
                            citations=False, offline=True)
        self.assertTrue(any('not reachable from the output' in line for line in r.report),
                        '\n'.join(r.report))

    def test_japanese_after_a_crossref_survives(self):
        # Typst の `@label` は非 ASCII が続く限りラベル名が伸びるので、
        # 「図1に示す」が `<fig:trendに示す>` になって組版が止まっていた。
        # 日本語では参照の直後に助詞が来るのがふつう。
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        src = self.cfg.document('paper').src
        original = src.read_text(encoding='utf-8')
        self.addCleanup(src.write_text, original, encoding='utf-8')
        src.write_text(
            '## Abstract\n\n要旨。\n\n'
            '## はじめに {#sec-intro}\n\n本文。\n\n'
            '## 分析\n\n@sec-introで述べたとおり、推移を@fig-trendに示す。\n\n'
            '![推移](../../assets/figures/trend.png){#fig-trend}\n',
            encoding='utf-8')
        r = build.build_one(self.cfg, self.cfg.document('paper'), 'typst',
                            citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (self.cfg.out_dir('typst', self.cfg.document('paper'))
               / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('#ref(<sec-intro>)で述べたとおり', typ)
        self.assertIn('#ref(<fig-trend>)に示す', typ)

    @unittest.skipUnless(shutil.which('typst'), 'typst がない')
    def test_a_crossref_followed_by_japanese_compiles(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        self.test_japanese_after_a_crossref_survives()
        r = build.build_one(self.cfg, self.cfg.document('paper'), 'typst',
                            citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        self.assertTrue(r.compiled.exists())

    def test_a_fresh_paper_bundles_without_gaps(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        doc = self.cfg.document('paper')
        r = build.build_one(self.cfg, doc, 'typst', citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        res = bundle.collect(self.cfg, 'typst', self.d / 'sub', doc)
        self.assertTrue(res.ok, '\n'.join(res.report))
        self.assertLessEqual({'main.typ', 'body.typ', 'trend.pdf'},
                             {p.name for p in res.files})

    def test_a_session_deck_has_its_own_title(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        r = self.build('講義-02', 'typst-slides')
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = (self.cfg.out_dir('typst-slides') / '講義-slides-02.typ').read_text(encoding='utf-8')
        self.assertIn('title: [第2回 タイトル（見本）]', typ)
        self.assertIn('subtitle: [講義の見本]', typ)
        self.assertIn('具体例', typ)
        self.assertNotIn('今日の狙い', typ)                 # 1回目の中身は入らない

    def test_missing_source_is_reported_not_raised(self):
        doc = config.Document('nope', self.d / 'nope.md')
        r = build.build_one(self.cfg, doc, 'latex', citations=False, offline=True)
        self.assertFalse(r.ok)
        self.assertIn('no manuscript at', '\n'.join(r.report))




class StaleRPackages(unittest.TestCase):
    """R を上げたあとに残る、古い R 向けのパッケージ（doctor が知らせる）。"""

    def test_the_r_output_is_read_per_library(self):
        out = ('/usr/local/lib/R/site-library\t51\t4.3\tFALSE\n'
               'Warning: something R said\n'
               '/usr/lib/R/library\t13\t4.2,4.3\tFALSE\n')
        with unittest.mock.patch('shutil.which', return_value='/usr/bin/Rscript'), \
                unittest.mock.patch.object(doctor, '_run', return_value=(0, out)) as run:
            rows = doctor.stale_r_libraries()
        self.assertIn('--vanilla', run.call_args[0][0])     # renv のプロジェクトの中でも R 本体を見る
        self.assertEqual(rows, [('/usr/local/lib/R/site-library', 51, '4.3', False),
                                ('/usr/lib/R/library', 13, '4.2,4.3', False)])
        with unittest.mock.patch('shutil.which', return_value=None):
            self.assertEqual(doctor.stale_r_libraries(), [])

    def test_the_rebuild_command_fits_the_library(self):
        with unittest.mock.patch('platform.system', return_value='Linux'):
            self.assertEqual(doctor.rebuild_command('/usr/lib/R/library', False), 'sudo apt upgrade')
            cmd = doctor.rebuild_command('/usr/local/lib/R/site-library', False)
            self.assertTrue(cmd.startswith('sudo Rscript -e "update.packages('), cmd)
            self.assertIn("lib.loc='/usr/local/lib/R/site-library', checkBuilt=TRUE", cmd)
            self.assertFalse(doctor.rebuild_command('/home/u/R/lib', True).startswith('sudo'))
        with unittest.mock.patch('platform.system', return_value='Windows'):
            self.assertFalse(doctor.rebuild_command('C:/R/library', False).startswith('sudo'))

    def test_doctor_says_how_to_rebuild_but_the_extension_is_not_asked_to_set_up(self):
        stale = [('/usr/local/lib/R/site-library', 51, '4.3', False)]
        with unittest.mock.patch.object(doctor, 'stale_r_libraries', return_value=stale), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                doctor.report()
            out = buf.getvalue()
            data = doctor.as_json()
        if shutil.which('Rscript'):
            self.assertIn('51 packages built for an older R (4.3) do not load', out)
            self.assertIn("update.packages(lib.loc='/usr/local/lib/R/site-library'", out)
            self.assertFalse(data['tools']['r_packages']['ok'])
        # 「セットアップ」では直らないので、拡張機能が見る analysis には入れない
        self.assertNotIn('r_packages', data['analysis'])


class MacOS(unittest.TestCase):
    """Mac 向けの出し分け。手元に Mac はないので、ここでは platform を差し替えて見る
    （実機に近い確認は CI の macos ジョブが Homebrew で入れて組むところまでやる）。"""

    def test_hints_are_homebrew_on_macos(self):
        from octavo import doctor
        with unittest.mock.patch('platform.system', return_value='Darwin'):
            self.assertTrue(doctor.is_macos())
            self.assertEqual(doctor.hint('pandoc'), 'brew install pandoc')
            self.assertIn('brew', doctor.hint('typst_default_fonts'))
            # Mac 用がないものは共通の案内
            with unittest.mock.patch.dict(doctor.HINTS, {'common-only': 'same everywhere'}):
                self.assertEqual(doctor.hint('common-only'), 'same everywhere')
        with unittest.mock.patch('platform.system', return_value='Linux'):
            self.assertIn('apt', doctor.hint('pandoc'))

    def test_no_apt_line_reaches_a_mac(self):
        """Mac 用の案内が抜けていると apt の行が Mac の人に出る。"""
        from octavo import doctor
        with unittest.mock.patch('platform.system', return_value='Darwin'):
            for key in doctor.HINTS:
                self.assertNotIn('apt ', doctor.hint(key), key)

    def test_the_mac_hints_name_real_keys(self):
        from octavo import doctor
        self.assertEqual(set(doctor.HINTS_MACOS) - set(doctor.HINTS), set())

    def test_doctor_runs_as_if_on_a_mac_without_fontconfig(self):
        from octavo import doctor
        real_which = shutil.which
        with unittest.mock.patch('platform.system', return_value='Darwin'), \
                unittest.mock.patch('platform.mac_ver', return_value=('15.4', ('', '', ''), '')), \
                unittest.mock.patch('shutil.which',
                                    side_effect=lambda n: None if n == 'fc-list' else real_which(n)):
            f = doctor.collect()
            self.assertEqual(f['wsl'][1], 'macOS 15.4')
            self.assertTrue(f['cjkfonts'][0])
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                doctor.report()
            self.assertNotIn('apt ', out.getvalue())

    def test_setup_sh_has_a_homebrew_path(self):
        text = (ROOT / 'setup.sh').read_text(encoding='utf-8')
        self.assertIn('Darwin', text)
        for pkg in ('pandoc', 'typst', 'quarto', 'font-biz-udmincho', 'mactex-no-gui'):
            self.assertIn(pkg, text)
        # Windows の bash は WSL の起動用（System32\\bash.exe）のことがあり、WSL が
        # ないと黙って失敗する。構文は Linux と macOS の CI が見る
        if shutil.which('bash') and os.name != 'nt':
            r = subprocess.run(['bash', '-n', str(ROOT / 'setup.sh')],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)



class RustSubmitPlay(RustPlay):
    """RustPlay for the classes below: git, other stand-ins, and a repository around the project."""

    GIT = {'GIT_CONFIG_NOSYSTEM': '1', 'GIT_AUTHOR_NAME': 'A', 'GIT_AUTHOR_EMAIL': 'a@example.org',
           'GIT_COMMITTER_NAME': 'A', 'GIT_COMMITTER_EMAIL': 'a@example.org',
           'GIT_AUTHOR_DATE': '2026-01-02T03:04:05Z', 'GIT_COMMITTER_DATE': '2026-01-02T03:04:05Z'}

    def folder(self) -> Path:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        return d

    def play(self, steps, lang='en', env=None, tools=('quarto', 'Rscript'), machine=(), scripts=None, **kw):
        """machine: tools of this machine that are found too; scripts: more stand-ins (name -> shell script)."""
        def more(root: Path):
            bin_ = root.parent.parent / 'bin'
            for name in machine:
                if not (bin_ / name).exists():
                    os.symlink(shutil.which(name), bin_ / name)
            for name, text in (scripts or {}).items():
                (bin_ / name).write_text(text, encoding='utf-8')
                (bin_ / name).chmod(0o755)
        super().play([more, *steps], lang, {**self.GIT, **(env or {})}, tools, **kw)

    @classmethod
    def git(cls, *args):
        """A step: run git in the project. Its .git is kept beside the project, so that only the project's
        own files are compared."""
        def step(root: Path):
            e = {**os.environ, **cls.GIT, 'HOME': str(root.parent)}
            subprocess.run(['git', *args], cwd=root, check=True, capture_output=True, env=e)
        return step

    @classmethod
    def repository(cls, root: Path):
        cls.git('init', '-q', '-b', 'main', '--separate-git-dir=../gitdir')(root)
        (root / '.git').write_text('gitdir: ../gitdir\n', encoding='utf-8')

    @classmethod
    def commit(cls, message: str = 'x'):
        def step(root: Path):
            cls.git('add', '-A')(root)
            cls.git('commit', '-q', '-m', message)(root)
        return step

    @staticmethod
    def write(name: str, text):
        def step(root: Path):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    @staticmethod
    def remove(name: str):
        return lambda root: (root / name).unlink()


class RustData(RustSubmitPlay):
    """`octavo data` and `octavo values --diff`, answered by the Rust octavo itself."""

    FILES = {'data/raw/survey.csv': 'a,b\n1,2\n', 'data/raw/a-b/x.csv': 'x', 'data/raw/a/y.csv': 'y' * 1500,
             'data/raw/日本 語.csv': 'j', 'data/raw/empty.csv': '', 'data/raw/.hidden/z': 'z', 'data/.DS_Store': 'x',
             'data/derived/clean.csv': 'c\n', 'data/raw/README.md': '# raw\n'}
    HASH, STATUS = ['data', 'hash'], ['data', 'status']

    @staticmethod
    def same_time(root: Path):
        p = root / 'data/HASHES.json'
        text = p.read_bytes().decode('utf-8')
        assert re.search(r'"_recorded": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d"', text), text
        p.write_bytes(re.sub(r'"_recorded": "[^"]*"', '"_recorded": "2026-01-02T03:04:05"', text).encode('utf-8'))

    @staticmethod
    def keep_cache(root: Path):
        """The kept hashes, put into the project so that they are compared."""
        name = hashlib.sha256(str(root).encode('utf-8')).hexdigest()[:16]
        text = (Path(os.environ['XDG_CACHE_HOME']) / 'octavo/hashes' / f'{name}.json').read_text(encoding='utf-8')
        (root / 'kept.json').write_text(re.sub(r'\d{19}', 'NS', text), encoding='utf-8')

    def test_record_and_compare(self):
        for lang in ('en', 'ja'):
            self.play([['data'], self.HASH, self.same_time, self.keep_cache, self.STATUS, ['data', '-c', 'octavo.toml'],
                       self.write('data/raw/survey.csv', 'a,b\n' + '9' * 1234567), self.remove('data/raw/a/y.csv'),
                       self.write('data/raw/new.csv', 'n'), self.STATUS, self.keep_cache, ['check'],
                       ['data', 'status', 'ignored', '--json'], self.HASH, self.same_time, self.STATUS],
                      lang, qmds={}, files=self.FILES)
        self.assertIn('8 -> 1,234,571 bytes', self.last[0][4][2])
        self.assertNotIn('.hidden', self.last[2]['data/HASHES.json'])

    def test_the_record_has_odd_contents(self):
        good = {'files': {'raw/survey.csv': {'sha256': 'x'}}, '_recorded': 5}
        ja = json.dumps({'_note': dataset.NOTE['ja'], 'files': {}}, ensure_ascii=False)
        for text in ('{', '[]', '{"files": []}', '{"files": {}, "inputs": {"p": 1, "q": {"files": {}}}}', b'\xff',
                     json.dumps(good), json.dumps({**good, 'inputs': {'gone': {'files': {'a': {}}, 'commit': 'abc',
                                                                               'modified': True}}})):
            self.play([self.STATUS, self.HASH, self.same_time], qmds={},
                      files={'data/raw/survey.csv': 'a\r\nb', 'data/HASHES.json': text})
        self.play([self.HASH, self.same_time], qmds={}, files={'data/raw/s.csv': 'a', 'data/HASHES.json': ja})
        self.assertIn('octavo data hash が作る', self.last[2]['data/HASHES.json'])

    def test_no_data_and_derived_left_out(self):
        self.play([['data'], self.HASH, self.same_time, ['data']], qmds={})
        self.play([['data'], self.HASH, self.same_time, ['data']], qmds={}, files=self.FILES,
                  config='data_hash_derived = false\n')

    def test_a_linked_folder_is_not_gone_into(self):
        out = self.folder()
        (out / 'far.csv').write_text('far', encoding='utf-8')
        link = lambda root: (os.symlink(out, root / 'data/raw/link'), os.symlink(out / 'far.csv', root / 'data/raw/f.csv'))
        self.play([link, ['data'], ['check'], self.HASH, self.same_time], qmds={}, files={'data/raw/s.csv': 'a'})
        self.assertNotIn('link', self.last[2]['data/HASHES.json'])

    def test_inputs(self):
        cfg = '[inputs]\nprep = "other"\nlist = "~/none"\npacked = "../nowhere"\n'
        qmds = {'a.qmd': '---\ntitle: a\noctavo:\n  deps: ["prep:d/*.csv", "list:q.csv"]\n---\n'}
        files = {'other/d/one.csv': '1', 'other/d/two.csv': '22', 'other/unused.csv': 'u', 'data/raw/r.csv': 'r',
                 'inputs/packed/x': 'x'}
        show = ['data', 'inputs']
        for lang in ('en', 'ja'):
            self.play([show, [*show, '--json'], [*show, 'prep'], [*show, 'zzz'], self.HASH, self.same_time, self.STATUS,
                       self.write('other/d/one.csv', '3'), self.write('other/d/three.csv', '3'), self.STATUS],
                      lang, qmds=qmds, files=files, config=cfg)
            self.play([show, [*show, '--json']], lang, {'OCTAVO_INPUT_PREP': ' elsewhere '}, qmds=qmds, files=files,
                      config=cfg)
            self.play([show, [*show, '--json'], [*show, 'prep']], lang, qmds={})

    def test_an_input_that_is_a_project_in_git(self):
        other = self.folder()
        self.project(other / 'p', {'b.qmd': 'one'})
        self.repository(other / 'p')
        self.commit()(other / 'p')
        cfg = f'[inputs]\nprep = "{other / "p"}"\n'
        text = (other / 'p/octavo.toml').read_text(encoding='utf-8')
        put = lambda more: lambda root: (other / 'p/octavo.toml').write_text(text + more, encoding='utf-8')
        for lang in ('en', 'ja'):
            self.play([put(''), ['data', 'inputs'], ['data', 'inputs', '--json'], put('# more\n'), ['data', 'inputs'], self.HASH,
                       self.same_time, self.STATUS], lang, machine=('git',), config=cfg,
                      qmds={'a.qmd': '---\ntitle: a\noctavo:\n  deps: ["prep:analysis/b.qmd"]\n---\n'})
        self.assertIn('"modified": true', self.last[2]['data/HASHES.json'])
        self.assertIn('analysis/b.qmd', self.last[0][0][2])

    def test_track(self):
        gi = 'build/\ndata/raw/*\n!data/raw/README.md\ndata/derived/*\n\n*.log\n'
        t = ['data', 'track']
        for lang in ('en', 'ja'):
            for ignore in (gi, gi.replace('\n', '\r\n'), '', '*.csv\n', None):
                files = dict(self.FILES, **{'data/raw/a/b/c.csv': 'c', 'notes.txt': 'n'})
                if ignore is not None:
                    files['.gitignore'] = ignore
                self.play([self.repository, t, [*t, 'data/raw/survey.csv', 'data/raw/a/b/c.csv'],
                           [*t, 'data/raw/survey.csv'], [*t, 'data/derived/clean.csv', 'notes.txt', '../x', 'data/raw/no'],
                           [*t, 'data/raw/日本 語.csv']], lang, machine=('git',), qmds={}, files=files)
            self.play([[*t, 'data/raw/survey.csv']], lang, qmds={}, files=self.FILES)          # no git
        self.play([lambda root: (root / 'sub').mkdir(), [*t, 'data/raw/survey.csv', '-c', 'octavo.toml']], qmds={},
                  files=self.FILES)

    VALUES = {'a_n': 1523, 'x': 0.3419, 'same': 'text', 'fmt': {'value': 0.5, 'fmt': '.1f'}, '_session': {'r': 1}, 'gone': 1}

    def test_values_diff(self):
        now = {**self.VALUES, 'a_n': 1600, 'x': 0.34191, 'fmt': {'value': 0.57, 'fmt': '.1f'}, '新しい': [1, 2.5, 'x']}
        del now['gone']
        put = lambda v: self.write('assets/values/a.json', json.dumps(v))
        diff = ['values', '--diff']
        prev = 'assets/values/.values-prev.json'
        same_time = lambda root: self.write(prev, re.sub(r'\d{4}-\d\d-\d\dT[\d:]+', '2026-01-02T03:04:05',
                                                         (root / prev).read_text(encoding='utf-8')))(root)
        for lang in ('en', 'ja'):
            self.play([diff, self.RUN, same_time, diff, self.repository, self.commit(), self.git('tag', 'v1'), put(now), diff,
                       [*diff, 'v1'], ['values', '--diff=v1', '--unused', '--json'], [*diff, 'v9'], put(self.VALUES),
                       [*diff, 'HEAD'], ['values']], lang, machine=('git',),
                      qmds={'b.qmd': 'one'}, files={'assets/values/a.json': json.dumps(self.VALUES)})
            self.assertIn('1,523  ->  1,600', self.last[0][4][2])
            files = {'assets/values/a.json': '{"n": 1}'}
            self.play([[*diff, 'HEAD']], lang, machine=('git',), qmds={}, files=files)        # no repository
            self.play([[*diff, 'HEAD']], lang, qmds={}, files=files)             # no git
        out = self.folder()
        self.play([self.repository, self.commit(), [*diff, 'HEAD']], machine=('git',), qmds={},
                  config=f'values_dir = "{out}"\n')


class RustReview(RustSubmitPlay):
    """`octavo review`, answered by the Rust octavo itself."""

    BODY = ('<w:p><w:r><w:t>untouched</w:t></w:r></w:p>'
            '<w:p><w:commentRangeStart w:id="7"/><w:r><w:t xml:space="preserve">係数は  0.342 &amp; </w:t></w:r>'
            '<w:commentRangeEnd w:id="7"/><w:r><w:commentReference w:id="7"/></w:r>'
            '<w:ins w:id="1" w:author="田中" w:date="2026-09-05T10:11:00Z"><w:r><w:t>（有<!-- x -->意）\n two</w:t></w:r></w:ins>'
            '<w:del w:id="2"><w:r><w:delText>。以上。</w:delText></w:r></w:del>'
            '<w:ins w:id="3" w:author=""><w:r><w:t> </w:t></w:r></w:ins></w:p>'
            '<w:tbl><w:tr><w:tc><w:p><w:r><w:commentReference w:id="8"/></w:r><w:r><w:commentReference w:id="9"/></w:r>'
            '<w:ins w:author="B" w:date="x"><w:r><w:t>' + 'long 長い ' * 40 + '</w:t></w:r></w:ins>'
            '<w:r><w:t>' + 'なが い' * 40 + '</w:t></w:r></w:p></w:tc></w:tr></w:tbl>')
    COMMENTS = ('<w:comment w:id="7" w:author="B" w:date="2026-09-05T10:20:00Z"><w:p><w:r><w:t>See</w:t></w:r></w:p>'
                '<w:p><w:r><w:t> Sato   (2021)</w:t></w:r></w:p></w:comment><w:comment w:id="8"/>')

    @staticmethod
    def docx(body, comments='', name='word/document.xml', how=zipfile.ZIP_DEFLATED) -> bytes:
        head = '<?xml version="1.0" encoding="UTF-8"?>\n'
        ns = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
        out = io.BytesIO()
        with zipfile.ZipFile(out, 'w', how) as z:
            z.writestr('[Content_Types].xml', '<Types/>')
            z.writestr(name, f'{head}<w:document {ns}><w:body>{body}</w:body></w:document>')
            if comments:
                z.writestr('word/comments.xml', f'{head}<w:comments {ns}>{comments}</w:comments>')
        return out.getvalue()

    def test_changes_and_comments(self):
        files = {'back 返.docx': self.docx(self.BODY, self.COMMENTS), 'sub/b.docx': self.docx(self.BODY, how=0),
                 'none.docx': self.docx('<w:p><w:r><w:t>x</w:t></w:r></w:p>'), 'bad.docx': 'not a zip', 'empty.docx': '',
                 'other.docx': self.docx('', name='word/else.xml')}
        steps = [['review', name, *more] for name in (*files, './/sub/../sub//b.docx', 'missing.docx', 'docs')
                 for more in ((), ('--comments',), ('--insertions',), ('--json',), ('--json', '--comments'))]
        clean = lambda root: [(root / name).unlink() for name in files]
        for lang in ('en', 'ja'):
            self.play([*steps, clean], lang, qmds={}, files=files)
        self.assertIn('田中', self.last[0][0][2])
        self.assertEqual(self.last[0][3][1], 0)

    def test_what_it_cannot_read_is_left_to_python(self):
        d = self.folder()
        good = self.docx(self.BODY, how=0)
        for name, data in (('xml', self.docx('<w:p>')), ('crc', good.replace(b'untouched', b'untouchxd'))):
            (d / 'x.docx').write_bytes(data)
            (d / 'py').write_text('#!/bin/sh\necho "handed: $*"\n', encoding='utf-8')
            (d / 'py').chmod(0o755)
            r = subprocess.run([str(self.exe), 'review', 'x.docx'], cwd=d, capture_output=True, text=True,
                               encoding='utf-8', env=dict(os.environ, OCTAVO_PYTHON_CLI=str(d / 'py')))
            self.assertEqual(r.stdout, 'handed: review x.docx\n', name)


class RustAI(RustSubmitPlay):
    """`octavo ai`, answered by the Rust octavo itself. The AI is a server of this test on 127.0.0.1."""

    PDFTOTEXT = '#!/bin/sh\nif grep -q SCAN "$4"; then printf " \\n"; else printf "\\n text of a PDF 本文\\n\\n"; fi\n'
    PDFTOPPM = ('#!/bin/sh\nif grep -q BROKEN "$4"; then exit 1; fi\n'
                'for n in 10 9 1; do echo "png $n" > "$5-$n.png"; done\n')
    REFOLIO = r'''#!/bin/sh
{ echo "refolio $*"; echo "wait $REFOLIO_AI_TIMEOUT"; } >> "$FAKE_LOG"
case "$FAKE_MODE" in
old) echo "refolio: error: argument cmd: invalid choice: 'text'" >&2; exit 2;;
error) echo '{"event": "error", "message": "page 2 is broken"}'; exit 1;;
crash) printf 'one\ntwo\n' >&2; exit 3;;
esac
echo 'noise'; echo '[1]'
echo '{"event": "progress", "done": 1, "total": 2, "stage": "ndlocr"}'
echo '{"event": "progress", "done": 2}'
echo '{"event": "result", "engines": {"1": "layer", "2": "ndlocr", "3": "layer"}, "text": "=== page 1 ===\n\nFirst 字\n\n"}'
'''
    TOOLS = {'pdftotext': PDFTOTEXT, 'pdftoppm': PDFTOPPM}
    FILES = {'notes/a.md': '---\ntitle: T\nabstract: A\n---\n\nBefore.\n\n# One {#sec-one}\n\nx\r\n\n## Sub\n\ny\n\n```\n# no\n```\n'
                           '\n## Sub two\n\nz\n\n# 二つ目 #\n\nw\n\n# References\n',
             'notes/日本.txt': 'plain 😀\n', 'notes/empty.md': '', 'refs/private/s.md': 'secret text\n',
             'refs/private/p.png': b'\x89PNG private', 'refs/i.PNG': b'\x89PNG \x00\xff', 'refs/t.pdf': b'%PDF text',
             'refs/scan.pdf': b'%PDF SCAN', 'refs/private/scan.pdf': b'%PDF SCAN', 'refs/broken.pdf': b'%PDF BROKEN'}

    def setUp(self):
        super().setUp()
        import http.server
        import threading
        self.seen, test = [], self
        self.answer = (200, json.dumps({'choices': [{'message': {'content': ' the answer 答え\n\n'}}]}))

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                n = int(self.headers.get('Content-Length') or 0)
                test.seen.append((self.command, self.path, self.rfile.read(n).decode('ascii'),
                                  *(self.headers.get(k) for k in ('Authorization', 'User-Agent', 'Content-Type'))))
                models = json.dumps({'data': [{'id': 'zeta'}, {'id': 'fake'}, 'x', {}]})
                code, body = (200, models) if self.path.endswith('/models') and test.answer[0] == 200 else test.answer
                self.send_response(code)
                self.send_header('Content-Length', str(len(body.encode('utf-8'))))
                if code in (302, 307):
                    self.send_header('Location', 'http://127.0.0.1:1/elsewhere')
                self.end_headers()
                self.wfile.write(body.encode('utf-8'))
            do_POST = do_GET

        self.server = http.server.HTTPServer(('127.0.0.1', 0), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.url = f'http://127.0.0.1:{self.server.server_port}/v1'
        self.env = {'OCTAVO_AI_URL': self.url, 'OCTAVO_AI_MODEL': 'fake', 'OCTAVO_AI_KEY': '',
                    'REFOLIO_CONFIG': str(self.folder() / 'env')}

    def ask(self, steps, lang='en', env=None, refolio=False, **kw):
        """play(), and both must have sent the AI the same."""
        def times(root: Path):
            (root / 'refs/i.PNG').unlink(missing_ok=True)                     # not text
            for p in root.rglob('*.md'):
                text = p.read_bytes()
                if text.startswith(b'<!-- octavo ai: '):
                    p.write_bytes(re.sub(rb'\| \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d -->', b'| TIME -->', text, count=1))
        self.seen.clear()
        kw.setdefault('files', self.FILES)
        scripts = {**self.TOOLS, **({'refolio': self.REFOLIO} if refolio else {}), **kw.pop('scripts', {})}
        self.play([lambda root: self.seen.append('start'), *steps, times], lang, {**self.env, **(env or {})}, qmds={},
                  scripts=scripts, **kw)
        half = self.seen.index('start', 1)
        self.assertEqual(self.seen[half:], self.seen[:half])
        self.sent = self.seen[1:half]

    @staticmethod
    def run_(task, name, *more):
        return ['ai', 'run', task, name, *more]

    def test_list_and_a_task_of_ones_own(self):
        files = {'templates/ai/tone.md': '---\ntitle: Tone 調子\ninput: [pdf, text, odd]\n---\r\n\r\nCheck. \n',
                 'templates/ai/proofread.md': '---\ninput: image\noutput: "{dir}/{name}-{task}.md"\n---\nMine.\n',
                 'templates/ai/sub/x.md': 'no', 'templates/ai/x.txt': 'no'}
        for lang in ('en', 'ja'):
            self.ask([['ai'], ['ai', 'list', '--json']], lang, files=files)
        self.ask([self.run_('tone', 'templates/ai/x.txt')], files=files)
        self.assertEqual(json.loads(self.sent[0][2])['messages'][0]['content'], 'Check.')

    def test_check(self):
        steps = [['ai', 'check'], ['ai', 'check', '--json']]
        for lang in ('en', 'ja'):
            for env in ({}, {'OCTAVO_AI_MODEL': 'other'}, {'OCTAVO_AI_URL': ''}, {'OCTAVO_AI_MODEL': ''},
                        {'OCTAVO_AI_URL': 'http://127.0.0.1:1/v1/', 'OCTAVO_AI_KEY': 'k-123'}):
                self.ask(steps, lang, env)
                self.assertNotIn('k-123', str(self.last))
        for self.answer in ((500, ' down 止\n'), (404, ''), (200, 'no json')):
            self.ask(steps)

    def test_where_the_settings_come_from(self):
        shared = Path(self.env['REFOLIO_CONFIG'])
        shared.write_text(f'# c\nAI_URL="{self.url}/"\nAI_MODEL=\'shared\'\nAI_TIMEOUT= 33 \nAI_ALLOW=gpu.lab, other\n'
                          'OCTAVO_AI_KEY=from-file\nAI_KEY=from-file\n', encoding='utf-8')
        none = {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': '', 'AI_URL': 'http://bare.example.org/v1'}
        steps = [['ai', 'check'], ['ai', 'check', '--json'], self.run_('proofread', 'notes/日本.txt'),
                 self.run_('ocr', 'refs/scan.pdf')]
        for lang in ('en', 'ja'):
            for mode in (0o600, 0o644):
                shared.chmod(mode)
                self.ask(steps, lang, none, refolio=True)
                self.assertEqual({s[3] for s in self.sent}, {None})               # no key from a file
        self.assertIn('wait 33', self.last[1])
        self.ask(steps, 'en', none, refolio=True,
                 config=f'ai_url = "{self.url}"\nai_model = "fake"\nai_timeout = 44\nai_allow = ["lab"]\n')
        self.assertIn('--ai-allow lab', self.last[1])                               # the lists are not added up

    def test_text_goes_out_and_the_answer_into_its_own_file(self):
        a = 'notes/a.md'
        steps = [self.run_('proofread', a), self.run_('proofread', a, '--json'),
                 *(self.run_('proofread', a, '--section', s) for s in ('sec-one', 'sec-one/h2.2', 'h1.1', '_front',
                                                                       '_preamble', 'nope')),
                 self.run_('proofread', 'notes/empty.md', '--section', 'x'),
                 *(self.run_('proofread', a, '--lines', s) for s in ('2-3', ' 5-999 ', '3-2', '0-1', 'x', '７-８')),
                 self.run_('summarize', './/notes/日本.txt'), self.run_('summarize', 'refs/t.pdf', '--dry-run'),
                 self.run_('summarize', 'refs/t.pdf'), self.run_('proofread', a, '--out', 'new/dir/x.md', '--dry-run'),
                 self.run_('proofread', a, '--out=new/dir/x.md'), ['ai', 'run'], ['ai', 'run', 'proofread'],
                 self.run_('nothing', a), self.run_('proofread', 'missing.md'), self.run_('proofread', 'refs/t.pdf'),
                 self.run_('proofread', 'refs/i.PNG', '--json'), self.run_('ocr', a), self.run_('ocr', 'refs/i.PNG'),
                 self.run_('summarize', 'docs/paper/paper.md')]
        for lang in ('en', 'ja'):
            self.ask(steps, lang)
        self.assertEqual(len(self.sent), 15)
        self.ask([self.run_('proofread', a)], tools=(), scripts={})
        outside = self.folder() / 'far.md'
        outside.write_text('far', encoding='utf-8')
        self.ask([self.run_('proofread', str(outside)), self.run_('proofread', str(outside), '--section', 'q')])

    def test_the_pages_of_a_pdf_in_order(self):
        for lang in ('en', 'ja'):
            self.ask([self.run_('ocr', 'refs/scan.pdf'), self.run_('ocr', 'refs/broken.pdf')], lang)
        urls = [json.loads(s[2])['messages'][1]['content'][0]['image_url']['url'] for s in self.sent]
        import base64
        self.assertEqual([base64.b64decode(u.split(',')[1]) for u in urls], [b'png 1\n', b'png 9\n', b'png 10\n'])
        self.ask([self.run_('ocr', 'refs/scan.pdf'), self.run_('summarize', 'refs/t.pdf'),
                  self.run_('summarize', 'refs/scan.pdf')], scripts={'pdftoppm': '#!/bin/sh\nexit 1\n',
                                                                     'pdftotext': '#!/bin/sh\nexit 1\n'})

    def test_refolio_reads_a_scan(self):
        steps = [self.run_('ocr', 'refs/scan.pdf'), self.run_('summarize', 'refs/scan.pdf'),
                 self.run_('ocr', 'refs/private/scan.pdf', '--json'), self.run_('summarize', 'refs/t.pdf')]
        for lang in ('en', 'ja'):
            for mode in ('ok', 'old', 'error', 'crash'):
                self.ask(steps, lang, {'FAKE_MODE': mode}, refolio=True)
            self.ask(steps, lang, {'OCTAVO_AI_URL': ''}, refolio=True)

    # ---- the three rules that must hold

    def test_private_files_stay_on_this_machine(self):
        far = {'OCTAVO_AI_URL': 'http://ai.invalid:9/v1'}
        steps = [self.run_('summarize', 'refs/private/s.md'), self.run_('ocr', 'refs/private/p.png'),
                 self.run_('ocr', 'refs/private/scan.pdf'), self.run_('summarize', 'docs/../refs/private/s.md'),
                 self.run_('summarize', 'link.md', '--json'), self.run_('summarize', 'refs/private/s.md', '--lines', '1-1')]
        link = lambda root: os.symlink('refs/private/s.md', root / 'link.md')
        for lang in ('en', 'ja'):
            self.ask([link, *steps], lang, far)
            for (_, code, out, err) in self.last[0]:
                self.assertEqual(code, 1)
                self.assertRegex(out + err, 'sent only to an AI on this machine|この機械の AI')
                self.assertNotIn('ai.invalid:9/v1 (', out)                              # not even asked
        # refolio is not told of the AI elsewhere, and reads the pages without any
        self.ask([self.run_('ocr', 'refs/private/scan.pdf'), self.run_('summarize', 'refs/private/scan.pdf'),
                  self.run_('summarize', 'refs/scan.pdf')], env=far, refolio=True)
        self.assertEqual(self.last[1].count('--engine ndlocr'), 3)
        self.assertNotIn('ai.invalid', self.last[1])
        # localhost and a loopback address are this machine; another host only when the user lists it
        self.ask([link, *steps[:3]])
        self.assertEqual(len(self.sent), 5)
        local = self.url.replace('127.0.0.1', 'localhost')
        self.ask([link, *steps], env={'OCTAVO_AI_URL': local})
        self.assertGreater(len(self.sent), 0)
        self.ask(steps[:1], env=far, config='ai_allow = ["ai.invalid"]\n')
        self.assertIn('asking', self.last[0][0][2])
        self.ask([self.run_('summarize', 'refs/t.pdf'), self.run_('summarize', 'mine/a/x.txt')], env=far,
                 config='ai_private = ["/mine\\\\a/"]\n', files={**self.FILES, 'mine/a/x.txt': 'x'})
        self.assertIn('ai.invalid', self.last[0][0][2])

    def test_an_answer_that_sends_elsewhere_is_not_followed(self):
        # Python refuses a 307 for what was posted too
        self.answer = (307, 'moved')
        self.ask([self.run_('summarize', 'refs/private/s.md')])
        self.assertEqual(len(self.sent), 1)

    def test_an_address_read_two_ways_is_left_to_python(self):
        d = self.folder()
        self.project(d / 'p', {}, files=self.FILES)
        (d / 'py').write_text('#!/bin/sh\necho "handed: $*"\n', encoding='utf-8')
        (d / 'py').chmod(0o755)
        for more in ({'OCTAVO_AI_URL': 'http://localhost@ai.invalid/v1'}, {'http_proxy': 'http://127.0.0.1:1'},
                     {'OCTAVO_AI_KEY': 'a b'}):
            env = {**os.environ, **self.env, 'OCTAVO_PYTHON_CLI': str(d / 'py'), 'OCTAVO_RUST_WHY': '1', **more}
            r = subprocess.run([str(self.exe), *self.run_('summarize', 'refs/private/s.md')], cwd=d / 'p', env=env,
                               capture_output=True, text=True, encoding='utf-8')
            self.assertEqual(r.stdout, 'handed: ai run summarize refs/private/s.md\n')
            self.assertNotIn('a b', r.stderr)
        self.assertEqual(self.seen, [])

    def test_the_key_comes_from_the_environment_and_goes_nowhere_else(self):
        key = 'k-123-secret'
        steps = [['ai', 'check'], ['ai', 'check', '--json'], self.run_('proofread', 'notes/a.md'),
                 self.run_('ocr', 'refs/scan.pdf', '--json'), self.run_('summarize', 'refs/t.pdf', '--dry-run')]
        for refolio in (False, True):
            self.ask(steps, env={'OCTAVO_AI_KEY': key}, refolio=refolio)
            self.assertEqual({s[3] for s in self.sent}, {f'Bearer {key}'})
            self.assertNotIn(key, str(self.last))                                     # shown and written nowhere
        for self.answer in ((401, 'denied'), (200, '{}')):
            self.ask(steps[:3], env={'OCTAVO_AI_KEY': key})
            self.assertNotIn(key, str(self.last))
        self.ask([['ai', 'check'], self.run_('proofread', 'notes/a.md')], config='ai_model = "m"\n')
        self.assertEqual({s[3] for s in self.sent}, {None})

    def test_an_answer_never_replaces_what_is_yours(self):
        files = {**self.FILES, 'notes/ai/a.proofread.md': 'my notes\n', 'docs/paper/appendix.md': '# A\n',
                 'notes/marked.md': '<!-- octavo ai: x -->\nold\n', 'notes/almost.md': ' <!-- octavo ai: x -->\n'}
        a = 'notes/a.md'
        kept = [self.run_('proofread', a), *(self.run_('proofread', a, '--out', out, *force) for out, force in (
            ('docs/paper/paper.md', ()), ('docs/paper/paper.md', ('--force',)), ('docs/paper/appendix.md', ('--force',)),
            ('docs/paper/../paper/paper.md', ('--force', '--json')), (a, ('--force',)), ('notes/almost.md', ()),
            ('octavo.toml', ()), ('link.md', ('--force',)), ('notes/日本.txt', ())))]
        link = lambda root: os.symlink('docs/paper/paper.md', root / 'link.md')
        for lang in ('en', 'ja'):
            self.ask([link, *kept], lang, files=files)
            self.assertEqual({row[1] for row in self.last[0]}, {1})
            self.assertEqual(self.sent, [])                          # refused before anything is sent
            for name in ('notes/ai/a.proofread.md', 'docs/paper/appendix.md', 'notes/almost.md', 'notes/日本.txt'):
                self.assertEqual(self.last[2][name], files[name])
        self.ask([self.run_('proofread', a, '--out', 'notes/marked.md'), self.run_('proofread', a, '--force')], files=files)
        self.assertEqual({row[1] for row in self.last[0]}, {0})

    def test_a_manuscript_goes_with_its_writing_rules(self):
        files = {**RustRevise.FILES, 'docs/paper/paper.md': RustRevise.PAPER_TEXT, 'notes/plain.md': '# A\n\nVery.\n'}
        p, apx = 'docs/paper/paper.md', 'docs/paper/appendix.md'
        steps = [self.run_('proofread', p), self.run_('proofread', p, '--section', 'sec-intro'), self.run_('proofread', p, '--lines', '9-12'),
                 self.run_('proofread', apx), self.run_('revise', p), self.run_('revise', p, '--section', 'sec-intro', '--json'),
                 self.run_('revise', apx, '--lines', '1-3'), self.run_('revise', p, '--dry-run'), self.run_('proofread', 'docs/bare/bare.md'),
                 self.run_('revise', 'docs/bare/bare.md'), self.run_('revise', 'notes/plain.md')]
        for lang in ('en', 'ja'):
            self.ask(steps, lang, files=files, config=RustRevise.CONFIG)
            sent = '\n'.join(str(x) for x in self.sent)
            self.assertIn('local/r#very', sent)


class RustBundle(RustSubmitPlay):
    """`octavo bundle` of a document's output, by the Rust octavo itself. The zips hold the same files, times and
    permissions; only their own size differs (another compressor)."""

    LAYOUT = ('// 佐藤 花子\n// #include "none.typ"\n#include "body.typ"\n#if anonymous [x] else [佐藤 花子]\n'
              '#include "appendix.typ"\n#let p = sys.inputs.at("octavo-part")\n')
    BUILT = {'build/pdf/paper/main.typ': LAYOUT,
             'build/pdf/paper/body.typ': '#image("../../../assets/figures/図 1.pdf")\r\n  // image("no.png")\n'
                                         '#figure(image("../../../assets/figures/b.pdf"))#include "../../../assets/tables/t.typ"\n',
             'build/pdf/paper/abstract.typ': 'An abstract by Hanako Sato.\n',
             'build/pdf/paper/main.pdf': b'%PDF', 'build/pdf/paper/flags.typ': '#let anonymous = false\n',
             'build/word/paper.docx': 'word', 'build/word/other.docx': 'other',
             'build/slides/talk.typ': '#image("../../assets/figures/b.pdf")', 'build/slides/talk.pdf': b'%PDF',
             'assets/figures/図 1.pdf': b'%PDF 1', 'assets/figures/b.pdf': b'%PDF 2', 'assets/tables/t.typ': '#table()\n',
             'literature.bib': '@article{sato2020, author={Sato, Hanako}, title={T}, year={2020}}\n',
             'docs/paper/main.typ': LAYOUT, 'docs/paper/paper.md': '---\ntitle: P\noutputs: [pdf]\n---\n\n[@sato2020]\n',
             'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides]\n---\n\n# A\n'}
    CONFIG = '[meta]\nauthor = ["佐藤 花子", "Hanako Sato"]\ninstitute = "Univ"\n'

    def assertEqual(self, first, second, msg=None):
        size = lambda x: (tuple(size(y) for y in x) if isinstance(x, tuple) else
                          re.sub(r'(?<=[ (（])[\d,]+(?= (bytes|バイト)[)）])', 'N', x) if isinstance(x, str) else x)
        super().assertEqual(size(first), size(second), msg)

    @staticmethod
    def times(root: Path):
        """Every file a time of its own, the same for both."""
        for n, p in enumerate(sorted(p for p in root.rglob('*') if p.is_file())):
            os.utime(p, (1_600_000_000 + n * 1001, 1_600_000_000 + n * 1001))
        (root / 'literature.bib').chmod(0o640)

    @staticmethod
    def unzip(root: Path):
        """Each zip as a text that can be compared."""
        for p in sorted(root.rglob('*.zip')):
            if not zipfile.is_zipfile(p):
                continue
            with zipfile.ZipFile(p) as z:
                rows = [[i.filename, None if i.filename in ('main.typ', 'body.typ', 'abstract.typ', 'flags.typ', 'talk.typ',
                                                            'README.md') else i.date_time,
                         oct(i.external_attr), i.compress_type, i.create_system, i.flag_bits, i.extract_version,
                         i.file_size, z.read(i).decode('utf-8')] for i in z.infolist()]
            p.with_suffix('.zip.txt').write_text(json.dumps(rows, ensure_ascii=False, indent=1), encoding='utf-8')
            p.unlink()

    def pack(self, steps, lang='en', files=None, config=CONFIG, **kw):
        end = [self.unzip, lambda root: [p.write_text('') for p in root.rglob('*.pdf')]]
        self.play([self.times, *steps, *end], lang, qmds={}, files={**self.BUILT, **(files or {})}, config=config, **kw)

    B = ['bundle']

    def test_a_paper(self):
        for lang in ('en', 'ja'):
            self.pack([self.B, [*self.B, 'paper', '--dir'], [*self.B, '--dir', '--out', 'x/y'], [*self.B, '--out=x/z.zip'],
                       [*self.B, 'talk', '--to', 'slides'], [*self.B, 'paper', '-t', 'word'],
                       [*self.B, 'talk'], [*self.B, 'talk', '--to', 'typst', '--dir']], lang)
            self.assertIn('packed 8 files' if lang == 'en' else '8', self.last[0][0][2])
        self.assertIn('assets/figures', self.last[2]['docs/paper/main.typ'] + self.BUILT['build/pdf/paper/body.typ'])
        self.assertIn('image("b.pdf")', self.last[2]['submission-paper/body.typ'])

    def test_what_is_missing_or_clashes(self):
        body = ('#image("../../../assets/figures/none.pdf")\n#image("../../../assets/figures/b.pdf")\n'
                '#image("../../../figures/b.pdf")\n#include "gone.typ"\n')
        for lang in ('en', 'ja'):
            self.pack([self.B, [*self.B, '--dir']], lang,
                      files={'build/pdf/paper/body.typ': body, 'figures/b.pdf': b'%PDF another'})
            self.assertEqual(self.last[0][0][1], 1)
            self.play([self.B, [*self.B, '--dir'], self.B + ['--to', 'word']], lang, qmds={},
                      files={'docs/paper/main.typ': '', 'build/word/x': ''})                # nothing built
            self.play([self.write('build/pdf/paper/x', ''), self.B], lang, qmds={}, files={'docs/paper/main.typ': ''})

    def test_blind_review(self):
        yes = {'build/pdf/paper/flags.typ': '#let anonymous = true\n'}
        for lang in ('en', 'ja'):
            self.pack([[*self.B, '--anonymous'], [*self.B, '--anonymous', '--dir', '--out', 'd'],
                       [*self.B, '--anonymous', '--to', 'word']], lang)
            self.pack([[*self.B, '--anonymous']], lang, files=yes)
            self.assertIn('sato2020', self.last[0][0][2])
            self.pack([[*self.B, '--anonymous']], lang, files={**yes, 'build/pdf/paper/abstract.typ': 'A.\n'})
            self.assertEqual(self.last[0][0][1], 0)
        self.pack([[*self.B, '--anonymous']], files=yes, config='')
        self.pack([[*self.B, '--anonymous']], files=yes, config='[meta]\nauthor = "Hanako Sato"\n')

    def test_which_document(self):
        two = {'docs/second/second.md': '---\ntitle: S\noutputs: [pdf]\n---\n', 'docs/second/main.typ': ''}
        for lang in ('en', 'ja'):
            self.pack([self.B, [*self.B, 'paper']], lang, files=two)
            self.play([self.B, [*self.B, '--verify'], [*self.B, '--lang', 'en'], [*self.B, '--standalone']], lang, qmds={})

    def test_nothing_of_yours_is_removed(self):
        out = lambda name, *more: [*self.B, 'paper', '--out', name, *more]
        zipped = io.BytesIO()
        with zipfile.ZipFile(zipped, 'w') as z:
            z.writestr('old', 'old')
        files = {'mine/notes.txt': 'mine', 'mine.zip/notes.txt': 'mine', 'data/mine.csv': 'mine', 'empty/x/.keep': '',
                 'text.zip': 'not a zip', 'submission-paper/notes.txt': 'mine', 'old.zip': zipped.getvalue()}
        steps = [out('mine', '--dir'), out('mine.zip'), out('data.zip'), out('.', '--dir'), out('../..', '--dir'), out('.'),
                 out('octavo.toml'), out('octavo.toml', '--dir'), out('text.zip'), out('old.zip'),
                 [*self.B, 'paper', '--dir'], [*self.B, 'paper'], self.remove('empty/x/.keep'), out('empty', '--dir'),
                 out('own', '--dir'), self.write('own/body.typ', 'changed'), out('own', '--dir'),
                 self.write('own/added.txt', 'mine'), out('own', '--dir'),
                 self.write('build/.bundle-folders.json', 'broken'), self.remove('own/added.txt'), out('own', '--dir')]
        for lang in ('en', 'ja'):
            self.pack(steps, lang, files=files)
            self.assertEqual([row[1] for row in self.last[0]], [1, 1, 0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 0, 1, 1])
            for name in ('mine/notes.txt', 'mine.zip/notes.txt', 'text.zip', 'submission-paper/notes.txt', 'own/added.txt'):
                if name in self.last[2]:
                    self.assertEqual(self.last[2][name], files.get(name, 'mine'))
            self.assertIn('own/body.typ', self.last[2])

    def test_latex_is_left_to_python_before_anything_is_written(self):
        d = self.folder()
        self.project(d / 'p', {}, files={**self.BUILT, 'build/tex/paper/main.tex': 'x', 'mine/x': ''})
        (d / 'py').write_text('#!/bin/sh\necho "handed: $*"\n', encoding='utf-8')
        (d / 'py').chmod(0o755)
        seen = lambda: sorted((p.as_posix(), p.stat().st_mtime_ns) for p in d.rglob('*'))
        before = seen()
        for more in (['--to', 'latex'], ['--to', 'tex', '--dir'], ['--to', 'pdf,word'], ['--to', 'nothing']):
            r = subprocess.run([str(self.exe), 'bundle', 'paper', *more], cwd=d / 'p', capture_output=True, text=True,
                               env={**os.environ, 'OCTAVO_PYTHON_CLI': str(d / 'py')})
            self.assertEqual(r.stdout.replace('=', ' '), f'handed: bundle paper {" ".join(more)}\n', r.stderr)
        self.assertEqual(seen(), before)


class RustReplication(RustBundle):
    """`octavo bundle --replication`, with --standalone, the translation files and --verify, by the Rust octavo
    itself. quarto is a stand-in that says what it saw of the package."""

    QUARTO = r'''#!/bin/sh
here=$(pwd)
{ echo "quarto $1 ${2#"$here"/} $3 $4 $5"
  for n in OCTAVO_ROOT OCTAVO_VALUES_DIR OCTAVO_FIGURE_DIR OCTAVO_TABLE_DIR OCTAVO_INPUT_PREP; do
    eval "v=\${$n-none}"; echo "$n ${v#"$here"}"; done
  for f in .Rprofile renv .venv data/raw/r.csv data/derived/d.csv; do [ ! -e "$f" ] || echo "sees $f"; done; } >> "$FAKE_LOG"
if grep -q NEEDS-RAW "$2" && [ ! -e data/raw/r.csv ]; then echo "no raw"; exit 1; fi
if grep -q FAIL-ALWAYS "$2"; then i=0; while [ $i -lt 20 ]; do echo "line $i"; i=$((i+1)); done; echo "broken 壊" >&2; exit 1; fi
stem=$(basename "$2" .qmd)
if grep -q DRAWS "$2"; then mkdir -p assets/figures; echo png > "assets/figures/$stem.png"; fi
[ -n "$OCTAVO_VALUES_DIR" ] || exit 0
if grep -q RECORDS "$2"; then printf '{"n": 1.0, "m": %s, "_session": {}}' "${FAKE_M:-2}" > "$OCTAVO_VALUES_DIR/$stem.json"; fi
exit 0
'''
    HELPER = (ROOT / 'templates/analysis/common/analysis/octavo.R').read_text(encoding='utf-8')
    PY_HELPER = (ROOT / 'templates/analysis/python/analysis/octavo_helper.py').read_text(encoding='utf-8')
    A = ('---\ntitle: "題"\noctavo:\n  manual: false\n  deps: ["prep:d/one.csv", "prep:d"]\nlang: ja\n---\n\n'
         '<!-- octavo:example 見本 -->\n\n本文です。\n\n```{r}\nsource("octavo.R")  # 読み込み\n# 準備\nx <- 1  # 説明\n'
         'y <- d[d$k == "本会議", ]\nov_value("n", x)\n```\n\nEnd `r x`.\n')
    FILES = {'analysis/octavo.R': HELPER, 'analysis/octavo_helper.py': PY_HELPER, 'analysis/sub/tools.R': '# 準備\nx <- "本"\n',
             'analysis/a.html': 'made', 'analysis/other.html': 'kept', 'analysis/a_files/x.js': 'x', 'analysis/a_cache/x': 'x',
             'analysis/__pycache__/x.py': 'x', 'analysis/.hidden': 'x', 'analysis/sub/.q/x': 'x',
             'assets/values/a.json': '{"n": 1, "_session": {"engine": "R", "version": "4.4", "platform": "linux", '
                                     '"packages": {"dplyr": "1", "tidyr": "2"}}}',
             'assets/values/b.json': '{"m": 2, "_session": {}}', 'assets/figures/a.png': b'png', 'assets/tables/t.md': '| 都道府県 |\n',
             'assets/tables/old.typ': '// octavo.R の ov_table() が作ったファイル。手で直さない。\n#table()\n',
             'assets/tables/hand.md': '<!-- octavo が hand.csv から作ったファイル。手で直さない（hand.csv を直す）。 -->\n',
             'figures/f.typ': '= f\n', 'tables/hand.csv': 'a\n', 'literature.bib': '@a{b}\n', 'renv.lock': '{}\n',
             'requirements.txt': '# 説明\npandas==2.0  # 表\n', '_quarto.yml': 'project: {}\n', 'renv/activate.R': 'x', '.Rprofile': 'x',
             'data/raw/r.csv': 'raw', 'data/derived/d.csv': 'd' * 2500, 'data/derived/big/e.csv': 'e',
             'other/d/one.csv': '1', 'other/d/two.csv': '2', 'other/octavo.toml': 'lang = "en"\n',
             'other/analysis/make.qmd': 'x', 'other/analysis/make.pdf': 'made', 'other/analysis/m_files/x': 'x',
             'other/data/HASHES.json': '{}\n'}
    CONFIG = ('# 日本語の説明\nslides_accent = "#ffffff"  # 色\nbib_file = "literature.bib"\n\n[meta]\ntitle = "論文の題"\n\n'
              '[inputs]\nprep = "other"  # 調査\n')
    R = ['bundle', '--replication']

    @staticmethod
    def frozen(root: Path):
        """The one time written into the project."""
        for p in root.rglob('HASHES.json'):
            p.write_bytes(re.sub(rb'"_recorded": "[^"]*"', b'"_recorded": "T"', p.read_bytes()))

    @staticmethod
    def unzip(root: Path):
        for p in filter(zipfile.is_zipfile, sorted(root.rglob('*.zip'))):
            with zipfile.ZipFile(p) as z:
                # what is written while packing has the time of the packing
                rows = [[i.filename, None if i.date_time[0] > 2024 else i.date_time, oct(i.external_attr),
                         re.sub(r'"_recorded": "[^"]*"', 'T', z.read(i).decode('utf-8'))] for i in z.infolist()]
            p.with_suffix('.zip.txt').write_text(json.dumps(rows, ensure_ascii=False, indent=1), encoding='utf-8')
            p.unlink()

    def package(self, steps, lang='en', files=None, qmds=None, config=CONFIG, **kw):
        """The files of the last package are in self.made."""
        self.play([self.times, *steps, self.unzip, self.frozen], lang, qmds={'a.qmd': self.A, **(qmds or {})},
                  files={**self.FILES, **(files or {})}, config=config, **kw)
        text = [v for k, v in self.last[2].items() if k.endswith('.zip.txt')]
        self.made = {row[0]: row[3] for row in json.loads(text[-1])} if text else {}

    # what RustBundle tests is not run again
    test_a_paper = test_what_is_missing_or_clashes = test_blind_review = test_which_document = None
    test_nothing_of_yours_is_removed = test_latex_is_left_to_python_before_anything_is_written = None

    def test_the_package(self):
        for lang in ('en', 'ja'):
            self.package([self.R, [*self.R, '--dir'], ['data', 'hash'], [*self.R, '--out', 'x.zip', '--lang', 'ja']], lang,
                         qmds={'b.qmd': 'python two', 'm.qmd': '---\ntitle: m\noctavo:\n  manual: true\n---\n'})
            self.assertEqual({row[1] for row in self.last[0]}, {0})
        self.assertIn('再現用', self.made['README.md'])
        for name in ('a.html', 'a_files/x.js', 'a_cache/x', 'replication/a.en.json', '.hidden', '__pycache__/x.py'):
            self.assertNotIn(f'analysis/{name}', self.made)

    def test_raw_data_only_when_asked(self):
        raw = {'data/raw/r.csv', 'inputs/prep/d/one.csv'}
        self.package([self.R, ['data', 'inputs']])
        self.assertEqual(set(self.made) & raw, set())
        self.assertIn('inputs/prep/analysis/make.qmd', self.made)
        for lang in ('en', 'ja'):
            self.package([[*self.R, '--with-raw-data']], lang)
            self.assertLessEqual(raw, set(self.made))
            self.assertNotIn('inputs/prep/d/two.csv', self.made)            # not named in deps
            self.package([[*self.R, '--with-raw-data']], lang, config=self.CONFIG.replace('"other"', '"nowhere"'))
        self.package([[*self.R, '--with-raw-data']], config='replication_exclude = ["raw/*.csv", "*.typ", "d/one.csv", "[ab].qmd"]\n'
                     + self.CONFIG)
        self.assertEqual(set(self.made) & raw, set())
        self.assertNotIn('figures/f.typ', self.made)

    def test_an_empty_project(self):
        for lang in ('en', 'ja'):
            self.play([self.R, [*self.R, '--standalone', '--lang', 'ja', '--out', 'x.zip'], [*self.R, '--verify'],
                       self.unzip, self.frozen], lang, qmds={}, config='bib_file = "none.bib"\n')

    def test_nothing_of_yours_is_removed_by_a_package(self):
        out = lambda name, *more: [*self.R, '--out', name, *more]
        steps = [out('mine', '--dir'), out('.', '--dir'), out('octavo.toml'), self.R, [*self.R, '--dir'],
                 self.write('replication/mine.txt', 'mine'), [*self.R, '--dir'], out('data.zip')]
        self.package(steps, files={'mine/n.txt': 'mine', 'replication.zip': 'not a zip'})
        self.assertEqual([row[1] for row in self.last[0]], [1, 1, 1, 1, 0, 1, 0])
        self.assertEqual((self.last[2]['mine/n.txt'], self.last[2]['replication/mine.txt'], self.last[2]['data/raw/r.csv']),
                         ('mine', 'mine', b'raw'))

    def test_translations(self):
        def fill(root: Path):
            for p in (root / 'analysis/replication').rglob('*.json'):
                got = json.loads(p.read_text(encoding='utf-8'))
                for kind in got:
                    for n, line in enumerate(got[kind]):
                        got[kind][line] = f'  Line {n} of {kind}' if n % 3 != 2 else ' '
                got['prose']['もうない行'] = 'gone'
                got['odd'] = 1
                got['code']['数'] = 3
                p.write_text(json.dumps(got, ensure_ascii=False), encoding='utf-8')
        wide = {'c.qmd': '\u3000\n```{r}\nx <- 1 \u3000\ny <- "あ"   # い\n#| label: う\n```\n```{python 題}\n"""文\n# 文字列"""\n```\n```{r}\n# 開いたまま\n'}
        for lang in ('en', 'ja'):
            self.package([self.R, self.edit('analysis/a.qmd', '\n新しい行。\n'), fill, self.R, [*self.R, '--standalone']],
                         lang, qmds=wide)
        self.assertIn('Line 0 of prose', self.last[2]['replication.zip.txt'])
        d = self.folder()
        self.project(d / 'p', {'a.qmd': self.A}, files={**self.FILES, 'analysis/replication/a.en.json': '{'})
        (d / 'py').write_text('#!/bin/sh\necho "handed: $*"\n', encoding='utf-8')
        (d / 'py').chmod(0o755)
        for more in ([], ['--dir']):                      # a broken translation file: Python says what is wrong with it
            r = subprocess.run([str(self.exe), *self.R, *more], cwd=d / 'p', capture_output=True, text=True, encoding='utf-8',
                               env={**os.environ, 'OCTAVO_PYTHON_CLI': str(d / 'py')})
            self.assertEqual(r.stdout, f'handed: {" ".join([*self.R, *more])}\n')
            self.assertFalse((d / 'p/replication').exists())

    # ---- without the helper

    R_CODE = [
        'source(if (file.exists("octavo.R")) "octavo.R" else file.path("analysis", "octavo.R"))', 'root <- Sys.getenv("OCTAVO_ROOT", ".")  # x',
        'd <- read.csv(file.path(ov_root(), "data", "x.csv"))', 'ov_value("n_obs", nrow(d))', 'ov_value("x", mean(d$x), ".2f", note = "a note")',
        "ov_value(name = 'y', x = 1, fmt = NULL)", 'ov_value("z", 1, fmt = f)', 'ov_value(nm, 1)', 'ov_value("w", 1, more = 2)', 'ov_value("only")',
        'ov_value("a", 1); ov_value("b", 2)', 'x <- ov_value("a", 1)', '  ov_value("in", 1)', 'if (x) {\nov_value("a", 1)\n}', 'd |>\n  f() |>\nov_table("t")',
        'ov_value("a", 1) |>\n  print()', 'ov_value("a", 1)\n\n  + 2', 'ov_values(\n  a = 1, # first\n  # the second\n  b = g(ov_pval(2)) # last\n)', 'ov_values(1, b = 2)', 'ov_values()',
        'p <- ggplot(d) +\n  geom_line() +\n  ov_scale_colour_cud()', 'ov_figure(p, "trend", width = 5)', 'ov_figure(ggplot(d) + ov_scale_fill_cud(name = "k"), "f2", dpi = 72, formats = c("pdf", "svg"))',
        'f <- function() {\n  plot(1)  # )\n}', 'ov_figure(f, "a", formats = "png")', 'ov_figure(f, "a", formats = "svg")', 'ov_figure(\\() plot(1), "lam", height = 2)',
        'g <- function(x) {\n  ggplot(x) + geom_line()\n}', 'ov_figure(g(1), "gg")', 'ov_figure(h(1), "hh")', 'ov_figure(mystery, "trend")', 'ov_figure(p, "x", formats = fmts)', 'ov_figure(p, paste0("fig", i))',
        'ov_table(d, "summary", digits = 2, notes = "Note: a")', 'ov_table(list(tex = "x"), "t")', 'k <- kable(d)\nov_table(k, "t2")', 'ov_table("text", "t3")', 'ov_table(x = d,\n  name = "long"  # why\n)',
        'x <- "ov_value(1)"', 'y <- 2  # see ov_table and octavo', '# octavo only', '#| label: octavo', 'z <- oecd_gov_x + .ov_x + my.ov_value', 's <- r"---(ov_value("a", 1) )--" )---"', "s <- R'[ov_x]'",
        "q <- `ov_value`", 'pal <- ov_palette(3)', 'pal <- ov_palette(c("blue", "grey"))', 'pal <- ov_palette(c("blue", "odd"))', 'pal <- ov_palette(99L)', 'pal <- c(ov_cud["blue"], ov_palette())',
        'ov_dir()', 'w <- ov_dir("figures")', 'w <- ov_dir(kind)', 'i <- ov_input("prep", "d//one.csv")', 'i <- ov_input("prep")', 'i <- ov_input(n)', 'v <- ov_pval(0.03)', 't <- ov_tint("#000000", .2)',
        'ov_style()', 'ov_device("a.pdf", "pdf", 1, 1, 1)', 'ov_root', 'file.path(ov_root(1))', 'ov_value("open", (1', 'x <- "日本 ov_value(1)" # 語', "it's <- 1", '', 'ov_values(a = "x, y", b = c(1, 2))']
    PY_CODE = [
        'import os, sys', 'root = os.environ.get("OCTAVO_ROOT")', 'sys.path.insert(0, os.path.join(root, "analysis") if root else ".")', 'from octavo_helper import *', 'import octavo_helper',
        'ov_style()', 'fig, ax = plt.subplots()', 'ov_value("n", len(d), fmt=".2f")', "ov_value('m', 1, fmt=None)", 'ov_figure(fig, "trend", formats=("png",))', 'ov_figure(fig, "sized", width=3, height=2, dpi=90)',
        'ov_figure(fig, "half", width=3)', 'def draw():\n    plt.plot([1])', 'ov_figure(draw, "drawn")', 'p = (ggplot(d) + geom_line())', 'ov_figure(p, "nine")', 'ov_table(df, "s")', 'ov_table(df, "s2", notes="n")', 'p2 = ov_pval(0.5)',
        'd2 = ov_root() / "data"', 'c = ov_cud["blue"]', 'c = ov_palette(["blue", "red"])', 'c = ov_palette(["blue", "grey"])', 'x = """\nov_value("a", 1)\n"""', "y = 'ov_value(' # ov_x", 'os.getcwd()', 'z = ov_input("prep", "a/b.csv")',
        'ov_values(a=1, b={"k": 2})', 'if x:\n    ov_value("a", 1)', 'ov_value("a", 1) \\\n  + 2', 'c = ov_scale_fill_cud()', 'ov_dir("tables")', 'x = f"{ov_pval(1)}"', "s = 'open\nov_value(\"after\", 1)", '']
    PROSE = ['Text.', 'Value `r ov_pval(p)` here.', 'And `{python} ov_pval(p)` or `r x`.', '<!-- octavo:example x -->\n\nBody <!-- keep -->', '<!-- two\nlines of Octavo\n-->\nNext', '<!-- open octavo',
             '````{r}\nov_value("four", 1)\n````', '```{r, echo=FALSE}\nov_value("opt", 1)\n``` ', '```r\nov_value("plain", 1)\n```', '```{r}\nno end', '```{r}\n#| label: a\nsource("octavo.R")\n```']

    def qmds(self, seed: int, n: int) -> dict:
        """n files of the lines above in chance order: every line alone first, then together."""
        import random
        rnd = random.Random(seed)
        one = [('r', [x]) for x in self.R_CODE] + [('python', [x]) for x in self.PY_CODE]
        out = {f'one{i}.qmd': f'---\ntitle: t\noctavo:\n  manual: true\nlang: ja\n---\n\n```{{{lang}}}\n{code[0]}\n```\n'
               for i, (lang, code) in enumerate(one)}
        out.update({f'prose{i}.qmd': f'---\ntitle: t\n---\n{x}\n' for i, x in enumerate(self.PROSE)})
        for i in range(n):
            parts = ['---\ntitle: t\noctavo: x\n---']
            for _ in range(rnd.randint(1, 6)):
                lang, code = rnd.choice((('r', self.R_CODE), ('r', self.R_CODE), ('python', self.PY_CODE)))
                head = ['#| echo: false'] if rnd.random() < .3 else []
                chunk = '\n'.join(head + rnd.sample(code, rnd.randint(1, 5)))
                parts += [rnd.choice(self.PROSE), f'```{{{lang}}}\n{chunk}\n```']
            out[f'mix{i}.qmd'] = '\n\n'.join(parts) + '\n'
        return out

    def test_without_the_helper(self):
        lone = [*self.R, '--standalone', '--dir', '--lang', 'ja']
        for lang in ('en', 'ja'):
            self.package([lone, [*self.R, '--standalone']], lang,
                         files={'analysis/sub/deep/x.qmd': '```{r}\nsource("../../octavo.R")\nx <- ov_root()\n```\n'})
            self.assertNotIn('analysis/octavo.R', self.made)
            self.assertNotIn('octavo.toml', self.made)
            self.package([lone], lang, files={'analysis/more.R': 'ov_value("a", 1)\n'})
            self.assertIn('replication/analysis/octavo.R', self.last[2])
        config = self.CONFIG + '\n[documents.x]\nsrc = "none.md"\n'
        for seed in range(3):
            self.package([lone], ['en', 'ja'][seed % 2], qmds=self.qmds(seed, 150), config=config)
            self.assertEqual(self.last[0][0][1], 0)

    # ---- running the package

    def test_verify(self):
        lone = [*self.R, '--standalone', '--verify']
        fine = {'a.qmd': '```{r}\nov_value("n", 1) # RECORDS\n```\n', 'q.qmd': 'QUIET', 'n.qmd': '```{r}\n# NEEDS-RAW\n```\n',
                'm.qmd': '---\noctavo:\n  manual: true\n---\nDRAWS\n'}
        values = {'assets/values/a.json': '{"n": 1, "m": 2}', 'assets/values/b.json': '{"b": 1}'}
        config = 'analysis_to = "html"\nanalysis_args = ["--quiet"]\n' + self.CONFIG
        for lang in ('en', 'ja'):
            self.package([[*self.R, '--verify'], [*lone, '--dir']], lang, qmds=fine, files=values, config=config)
            self.assertEqual([r[1] for r in self.last[0]], [0, 0])
            self.assertIn('sees renv', self.last[1])
            self.package([[*self.R, '--verify'], [*lone, '--dir'], lone], lang, {**values, 'assets/values/a.json': '{"k": 3, "m": 5}'},
                         fine)                                                                   # the values differ
            self.assertEqual([r[1] for r in self.last[0]], [1, 1, 1])
            self.assertNotIn('replication.zip.txt', self.last[2])
            self.package([[*self.R, '--verify'], [*self.R, '--verify', '--with-raw-data']], lang, values,
                         {**fine, 'b.qmd': 'FAIL-ALWAYS'})
            self.package([lone], lang, {**values, 'assets/figures/left.png': b'x'}, {'a.qmd': 'DRAWS RECORDS'})
            self.package([lone, [*self.R, '--verify']], lang, values, {'a.qmd': 'RECORDS'}, tools=())       # no quarto
            self.package([[*self.R, '--verify']], lang, values, {'a.qmd': '---\noctavo:\n  manual: true\n---\n'})
        elsewhere = lambda root: self.write('octavo.toml', (root / 'octavo.toml').read_text(encoding='utf-8').replace(
            'analysis/*.qmd', 'elsewhere/*.qmd'))(root)
        self.package([elsewhere, [*self.R, '--verify']], files={**values, 'elsewhere/z.qmd': 'x'}, qmds=fine)
        self.assertEqual(self.last[0][0][1], 1)


class RustRelease(RustSubmitPlay):
    """`octavo release`, by the Rust octavo itself. `gh` is a stand-in and the remote a bare repository beside
    the project: nothing leaves this machine."""

    GH = r'''#!/bin/sh
if [ "$1" = auth ]; then exit ${FAKE_GH_AUTH:-0}; fi
for a in "$@"; do
  case "$a" in
    */notes.md) echo "gh notes"; cat "$a";;
    *.pdf|*.docx) echo "gh file $(basename "$a") $(head -c 5 "$a")";;
    *) echo "gh $a";;
  esac
done >> "$FAKE_LOG"
if [ -n "$FAKE_GH_FAILS" ]; then echo "gh: no" >&2; exit 1; fi
echo "https://example.org/releases/1"
'''
    PAPER = '---\ntitle: P\noutputs: [pdf]\n---\n\n# One\n\nText.\n'
    FILES = {'docs/paper/paper.md': PAPER, 'docs/paper/appendix.md': '# More\n\nText.\n', '.gitignore': 'build/\n',
             'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides, script]\n---\n\n## A\n\nx\n\n::: notes\ny\n:::\n',
             'docs/日本/日本.md': '---\ntitle: 日\noutputs: [pdf]\n---\n\n# 一\n\n文。\n',
             'docs/bad/bad.md': '---\ntitle: B\noutputs: [pdf]\n---\n\n```{=typst}\n#nosuch()\n```\n'}

    def ready(self, root: Path):
        """A repository with everything committed and a remote."""
        e = {**os.environ, **self.GIT}
        for c in (['init', '-q', '--bare', str(root.parent / 'remote.git')], ['init', '-q', '-b', 'main'], ['add', '-A'],
                  ['commit', '-qm', 'one'], ['remote', 'add', 'origin', '../remote.git']):
            subprocess.run(['git', *c], cwd=root, check=True, env=e, capture_output=True)

    @staticmethod
    def pushed(root: Path):
        out = subprocess.run(['git', '-C', str(root.parent / 'remote.git'), 'for-each-ref', '--format=%(refname) %(objecttype) %(contents)'],
                             capture_output=True, text=True, encoding='utf-8', check=True).stdout
        (root / 'pushed.txt').write_text(out, encoding='utf-8')
        shutil.rmtree(root / '.git')

    def go(self, steps, lang='en', env=None, tools=('gh',), **kw):
        kw.setdefault('files', self.FILES)
        self.play([*steps, self.pushed], lang, env, tools=(), machine=('git', 'head'), scripts={t: self.GH for t in tools},
                  qmds=kw.pop('qmds', {}), **kw)

    def test_tag_push_and_upload(self):
        for lang in ('en', 'ja'):
            self.go([self.ready, ['release', 'paper', 'v1', '--offline', '--dry-run'], ['release', 'paper', 'v1', '--offline'],
                     ['release', 'paper', 'v1', '--offline'], ['release', 'talk', 'v 1'], ['release', 'talk', 'v1', '--offline', '--to', 'slides,pdf'],
                     ['release', 'talk', 'all', '--offline'], ['release', '日本', '版', '--offline', '--anonymous']], lang)
            seen = self.last[0]
            self.assertEqual([x[1] for x in seen], [0, 0, 1, 1, 0, 0, 0])
            self.assertIn('refs/tags/paper-v1 tag paper v1', self.last[2]['pushed.txt'])
            self.assertNotIn('dry', self.last[2]['pushed.txt'])

    def test_what_stands_in_the_way(self):
        change = lambda root: (root / 'docs/paper/paper.md').write_text(self.PAPER + 'more\n', encoding='utf-8')
        many = lambda root: [(root / f'n{i:02}.txt').write_text('x', encoding='utf-8') for i in range(12)]
        files = {**self.FILES, 'figures/f.typ': '#circle()', 'figures/_x.typ': '', 'tables/t.csv': 'a,b\n1,2\n', 'tables/u.csv': 'a\n1\n',
                 'assets/tables/u.typ': 'mine', 'assets/values/a.json': '{"_placeholder": "x", "a_n": 1}'}
        for lang in ('en', 'ja'):
            self.play([['release', 'paper', 'v1'], lambda root: self.ready(root), ['release', 'nope', 'v1'], ['release', 'bad', 'v1', '--offline'],
                       change, ['release', 'paper', 'v1'], many, ['release', 'paper', 'a..b', '--dry-run'], self.pushed],
                      lang, tools=(), machine=('git', 'head'), scripts={'gh': self.GH}, qmds={}, files=self.FILES)
            self.go([self.ready, ['release', 'paper', 'v1']], lang, files=files, qmds={'a.qmd': 'one'})
            self.assertEqual(self.last[0][0][1], 1)
            self.go([self.ready, ['release', 'paper', 'v1']], lang, tools=())
            self.go([self.ready, ['release', 'paper', 'v1']], lang, {'FAKE_GH_AUTH': '1'})
        self.play([['release', 'paper', 'v1']], tools=(), qmds={}, files=self.FILES)                   # no git

    def test_when_a_step_fails(self):
        gone = lambda root: shutil.rmtree(root.parent / 'remote.git')
        back = lambda root: subprocess.run(['git', 'init', '-q', '--bare', str(root.parent / 'remote.git')], check=True)
        for lang in ('en', 'ja'):
            self.go([self.ready, ['release', 'paper', 'v1', '--offline']], lang, {'FAKE_GH_FAILS': '1'})
            self.assertEqual(self.last[0][0][1], 1)
            self.go([self.ready, gone, ['release', 'paper', 'v1', '--offline'], back], lang)
            self.assertEqual(self.last[2]['pushed.txt'], '')


class ToolSetup(unittest.TestCase):
    """道具を入れる入口（setup.sh / octavo setup / 拡張機能の「セットアップ」）。

    apt や sudo を実際に実行するテストはない。setup.sh を拡張機能と同じ置き方
    （clone の外）で実行する確認は、apt と sudo を差し替えて手で行っている。
    """
    SETUP = ROOT / 'setup.sh'
    EXT = ROOT / 'vscode-extension'

    def test_setup_sh_parses_and_knows_its_flags(self):
        text = self.SETUP.read_text(encoding='utf-8')
        for flag in ('--octavo-version', '--no-r', '--no-quarto', '--with-tex', '--check'):
            self.assertIn(flag, text)
        self.assertRegex(text, r'\nUV_VER="\d+\.\d+\.\d+"')
        self.assertIn('uv tool install --force "octavo-kit', text)
        self.assertIn('cloud.r-project.org/bin/linux/ubuntu', text)
        self.assertIn('packagemanager.posit.co', text)
        self.assertIn('brew_one --cask r', text)
        if os.name != 'nt':            # Windows の bash は WSL の起動用のことがある
            r = subprocess.run(['bash', '-n', str(self.SETUP)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipIf(os.name == 'nt', 'bash が WSL の起動用のことがある')
    def test_a_stale_clone_is_left_alone_but_named(self):
        """clone へのリンクは入れ替えない。古ければ git pull を案内する（黙っていると、
        拡張機能が「古い」と言い続けるのに「セットアップ」を押しても何も変わらない）。"""
        with tempfile.TemporaryDirectory() as d:
            # setup.sh はリンクを解決した先を出す（macOS の /var は /private/var）
            d = Path(d).resolve()
            home, clone = d / 'home', d / 'clone'
            (home / '.local' / 'bin').mkdir(parents=True)
            (clone / 'bin').mkdir(parents=True)
            (clone / 'octavo').mkdir()
            (clone / 'setup.sh').write_text('', encoding='utf-8')
            fake = clone / 'bin' / 'octavo'
            fake.write_text('#!/bin/sh\necho "octavo 0.1.0"\n', encoding='utf-8')
            fake.chmod(0o755)
            (home / '.local' / 'bin' / 'octavo').symlink_to(fake)
            script = d / 'setup.sh'                    # clone の外から実行する
            shutil.copy(self.SETUP, script)
            env = dict(os.environ, HOME=str(home), OCTAVO_LANG='en')

            def run(version):
                return subprocess.run(['bash', str(script), '--check', '--octavo-version', version],
                                      capture_output=True, text=True, encoding='utf-8',
                                      env=env, timeout=120).stdout

            out = run('0.2.0')
            self.assertIn('left alone, it points at a clone', out)
            self.assertIn('older than 0.2.0', out)
            self.assertIn(f'git -C "{clone}" pull', out)
            self.assertNotIn('uv tool install', out)
            self.assertNotIn('older than', run('0.1.0'))

    def test_doctor_json_says_whether_it_runs_from_a_clone(self):
        with unittest.mock.patch.object(paths, 'is_clone', return_value=True):
            self.assertEqual(doctor.as_json()['clone'], str(paths.REPO))
        with unittest.mock.patch.object(paths, 'is_clone', return_value=False):
            self.assertIsNone(doctor.as_json()['clone'])

    def test_every_message_is_in_both_languages(self):
        """拡張機能から英語の人も実行するので、say / msg は必ず2言語で書く。"""
        for n, line in enumerate(self.SETUP.read_text(encoding='utf-8').splitlines(), 1):
            s = line.strip()
            if re.match(r'(say|msg) ', s):
                self.assertTrue(s.endswith('\\') or re.search(r'"\s+"', s),
                                f'setup.sh:{n}: 片方の言語しかない: {s}')

    def test_cli_setup_passes_the_flags_and_the_version(self):
        from octavo import cli
        args = cli.make_parser().parse_args(['setup', '--no-r', '--check'])
        with unittest.mock.patch('subprocess.call', return_value=0) as call, \
                unittest.mock.patch.object(paths, 'on_windows', return_value=False), \
                unittest.mock.patch.object(paths, 'is_clone', return_value=False):
            self.assertEqual(cli.cmd_setup(args), 0)
        cmd = call.call_args[0][0]
        self.assertEqual(cmd[0], 'bash')
        self.assertEqual(Path(cmd[1]).name, 'setup.sh')
        self.assertIn('--no-r', cmd)
        self.assertIn('--check', cmd)
        self.assertEqual(cmd[cmd.index('--octavo-version') + 1], octavo.__version__)
        # clone からなら版を渡さない（setup.sh はリンクを張る）
        with unittest.mock.patch('subprocess.call', return_value=0) as call, \
                unittest.mock.patch.object(paths, 'on_windows', return_value=False):
            cli.cmd_setup(cli.make_parser().parse_args(['setup']))
        self.assertNotIn('--octavo-version', call.call_args[0][0])

    def test_the_wheel_carries_setup_sh(self):
        text = (ROOT / 'pyproject.toml').read_text(encoding='utf-8')
        self.assertIn('"setup.sh" = "octavo/setup.sh"', text)
        # wheel の中の setup.sh があっても clone 扱いにはしない（CSL を site-packages に書かない）
        with tempfile.TemporaryDirectory() as tmp:
            with unittest.mock.patch.object(paths, 'REPO', Path(tmp)):
                self.assertFalse(paths.is_clone())
                self.assertNotEqual(paths.csl_cache_dir().parent, paths.PKG)

    def test_the_extension_ships_the_same_setup_sh(self):
        pkg = json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))
        self.assertIn('copy-setup.mjs', pkg['scripts']['assets'])
        copy = (self.EXT / 'scripts' / 'copy-setup.mjs').read_text(encoding='utf-8')
        self.assertIn("['setup.sh', 'setup.ps1']", copy)
        self.assertIn("join(root, '..', name)", copy)
        self.assertIn("asAbsolutePath('setup')", (self.EXT / 'src' / 'setup.ts').read_text(encoding='utf-8'))
        runner = (self.EXT / 'src' / 'runner.ts').read_text(encoding='utf-8')
        self.assertIn("path.join(dir, 'setup.sh')", runner)
        self.assertIn("path.join(dir, 'setup.ps1')", runner)
        ignore = (self.EXT / '.vscodeignore').read_text(encoding='utf-8').split()
        self.assertFalse(any(p.startswith('setup') for p in ignore), '.vsix から setup/ が落ちる')
        for cmd in ('octavo.setup', 'octavo.envSetup'):
            self.assertIn(cmd, [c['command'] for c in pkg['contributes']['commands']])

    def test_setup_ps1_matches_setup_sh(self):
        """Windows 用は別のスクリプトだが、版と入れるものは setup.sh とそろえる。"""
        raw = (ROOT / 'setup.ps1').read_bytes()
        # BOM がないと Windows PowerShell 5.1 が日本語を読み違える
        self.assertTrue(raw.startswith(b'\xef\xbb\xbf'), 'setup.ps1 に BOM がない')
        ps1 = raw.decode('utf-8-sig')
        sh = self.SETUP.read_text(encoding='utf-8')
        for var in ('PANDOC_VER', 'TYPST_VER', 'QUARTO_VER', 'UV_VER'):
            v_sh = re.search(r'\n%s="([^"]+)"' % var, sh).group(1)
            v_ps = re.search(r"\n\$%s = '([^']+)'" % var, ps1).group(1)
            self.assertEqual(v_sh, v_ps, var)
        for pkg in ('JohnMacFarlane.Pandoc', 'Typst.Typst', 'Posit.Quarto', 'RProject.R',
                    'uv tool install --force', 'BIZUDMincho', 'BIZUDGothic', 'Inter'):
            self.assertIn(pkg, ps1)
        for flag in ('NoQuarto', 'NoR', 'OctavoVersion', 'Check'):
            self.assertIn('$' + flag, ps1)
        # 表示は2言語（Say / Info は日本語と英語を1つずつ取る）
        for n, line in enumerate(ps1.splitlines(), 1):
            s = line.strip()
            if re.match(r'(Say|Info) ', s):
                self.assertTrue(s.endswith('`') or re.search(r"""['"]\s+['"]""", s),
                                f'setup.ps1:{n}: 片方の言語しかない: {s}')

    def test_setup_sh_checks_r_packages_the_same_way_as_doctor(self):
        text = self.SETUP.read_text(encoding='utf-8')
        m = re.search(r"R_STALE='(.*?)'\n", text, re.S)
        self.assertIsNotNone(m)
        self.assertEqual(m.group(1).strip(), doctor.R_STALE.strip())

    def test_the_setup_scripts_install_languageserver_the_same_way(self):
        """VS Code の R 拡張機能用の languageserver は、setup.sh・setup.ps1・octavo setup --r-editor
        が同じ R のコードで、依存ごと利用者のライブラリに入れる。"""
        code = envsetup.R_EDITOR_SCRIPT.strip()
        sh = (ROOT / 'setup.sh').read_text(encoding='utf-8')
        m = re.search(r"R_EDITOR='(.*?)'\n", sh, re.S)
        self.assertIsNotNone(m)
        self.assertEqual(m.group(1).strip(), code)
        ps = (ROOT / 'setup.ps1').read_text(encoding='utf-8-sig')
        m = re.search(r"octavo-r-editor\.R'\n.*?@'\n(.*?)\n'@", ps, re.S)
        self.assertIsNotNone(m)
        self.assertEqual(m.group(1).strip(), code)
        self.assertIn('include.site = FALSE', code)       # renv と同じ見え方で確かめる
        self.assertIn('package_dependencies', code)       # 依存ごと（サイトライブラリは見えない）

    @unittest.skipIf(os.name == 'nt', 'bash が WSL の起動用のことがある')
    def test_setup_sh_names_the_rebuild_for_packages_of_an_older_r(self):
        """R を上げたあとに残った古い R 向けのパッケージは、入れ直すコマンドを言う。"""
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            fake = d / 'bin' / 'Rscript'
            fake.parent.mkdir()
            fake.write_text('#!/bin/sh\n'
                            'if [ "$1" = --vanilla ]; then\n'
                            '  printf "/usr/local/lib/R/site-library\\t51\\t4.3\\tFALSE\\n"\n'
                            '  printf "/home/u/R/lib\\t2\\t4.3\\tTRUE\\n"\n'
                            '  printf "/usr/lib/R/library\\t13\\t4.3\\tFALSE\\n"\n'
                            'else echo "Rscript (R) version 4.6.1"; fi\n', encoding='utf-8')
            fake.chmod(0o755)
            env = dict(os.environ, OCTAVO_LANG='en',
                       PATH=f'{fake.parent}{os.pathsep}{os.environ["PATH"]}')
            out = subprocess.run(['bash', str(self.SETUP), '--check', '--no-quarto'],
                                 capture_output=True, text=True, encoding='utf-8',
                                 env=env, timeout=120).stdout
            self.assertIn('built for an older R (4.3) do not load', out)
            self.assertIn("update.packages(lib.loc='/usr/local/lib/R/site-library'", out)
            self.assertIn('Rscript -e "update.packages(lib.loc=\'/home/u/R/lib\'', out)
            self.assertNotIn("sudo Rscript -e \"update.packages(lib.loc='/home/u/R/lib'", out)
            # apt の案内は Linux だけ（2つのライブラリで1回）
            self.assertEqual(out.count('sudo apt upgrade'),
                             1 if platform.system() == 'Linux' else 0)

    def test_no_variable_runs_into_japanese(self):
        """「$name）」は macOS の bash 3.2 が「name）」という変数に読み、set -u で止まる
        （brew の取得に失敗したとき、その失敗を知らせる行で落ちていた）。PowerShell も
        かなを変数名に含める。日本語の直前の変数は ${name} と書く。"""
        pat = re.compile(r'\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7F]')
        for name in ('setup.sh', 'setup.ps1'):
            text = (ROOT / name).read_text(encoding='utf-8-sig')
            bad = [line.strip() for line in text.splitlines() if pat.search(line)]
            self.assertEqual(bad, [], name)

    @unittest.skipUnless(shutil.which('pwsh'), 'PowerShell がない')
    def test_setup_ps1_parses(self):
        script = ('$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('
                  f"'{ROOT / 'setup.ps1'}',[ref]$null,[ref]$e); if ($e) {{ $e; exit 1 }}")
        r = subprocess.run(['pwsh', '-NoProfile', '-Command', script],
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_cli_setup_on_windows_runs_the_powershell_one(self):
        from octavo import cli
        args = cli.make_parser().parse_args(['setup', '--no-quarto', '--check'])
        with unittest.mock.patch.object(paths, 'on_windows', return_value=True), \
                unittest.mock.patch.object(paths, 'is_clone', return_value=False), \
                unittest.mock.patch('subprocess.call', return_value=0) as call:
            self.assertEqual(cli.cmd_setup(args), 0)
        cmd = call.call_args[0][0]
        self.assertEqual(cmd[0], 'powershell')
        self.assertEqual(Path(cmd[cmd.index('-File') + 1]).name, 'setup.ps1')
        self.assertIn('-NoQuarto', cmd)
        self.assertIn('-Check', cmd)
        self.assertEqual(cmd[cmd.index('-OctavoVersion') + 1], octavo.__version__)
        # TeX は Windows では入れない（言うだけ）
        with unittest.mock.patch.object(paths, 'on_windows', return_value=True), \
                self.assertRaises(SystemExit):
            cli.cmd_setup(cli.make_parser().parse_args(['setup', '--with-tex']))

    @unittest.skipUnless(shutil.which('apt-get') and shutil.which('sudo'),
                         'apt のない環境（setup.sh --check は apt の道を見る）')
    def test_check_mode_changes_nothing(self):
        r = subprocess.run(['bash', str(self.SETUP), '--check', '--no-r'],
                           capture_output=True, text=True, timeout=300,
                           env={**os.environ, 'OCTAVO_LANG': 'en'})
        self.assertEqual(r.returncode, 0, r.stdout[-2000:] + r.stderr[-2000:])
        # root で実行すると setup.sh は sudo を付けない（CI は一般の利用者で実行する）
        root = hasattr(os, 'geteuid') and os.geteuid() == 0
        self.assertIn('(not run) apt-get install' if root else '(not run) sudo apt-get install',
                      r.stdout)


class ProjectEnv(unittest.TestCase):
    """`octavo env`。uv と Rscript は、呼ばれた引数を書き残すだけの代役に差し替える。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', lang='en')
        self.cfg = config.load(str(self.root / 'octavo.toml'))
        self.bin = self.d / 'bin'
        self.bin.mkdir()
        self.log = self.d / 'calls.log'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def fake(self, *names):
        for n in names:
            f = self.bin / n
            f.write_text('#!/bin/sh\n'
                         f'printf "%s " {n} "$@" >> "{self.log}"\n'
                         f'echo >> "{self.log}"\n'
                         # Rscript にはファイルで渡すので、その中身も残す
                         + (f'/bin/cat "$1" >> "{self.log}"\n' if n == 'Rscript' else ''),
                         encoding='utf-8')
            f.chmod(0o755)

    def run_env(self) -> int:
        # 本物の uv / Rscript が見えないように、代役のフォルダだけにする
        env = {**os.environ, 'PATH': str(self.bin)}
        with unittest.mock.patch.dict(os.environ, env, clear=True), \
                contextlib.redirect_stdout(io.StringIO()):
            return envsetup.run(self.cfg)

    def calls(self) -> list:
        return self.log.read_text(encoding='utf-8').splitlines() if self.log.exists() else []

    @unittest.skipIf(os.name == 'nt', 'sh の代役を使う')
    def test_venv_then_renv(self):
        self.fake('uv', 'Rscript')
        self.assertEqual(self.run_env(), 0)
        calls = self.calls()
        self.assertTrue(calls[0].startswith('uv venv '), calls)
        # ひな型の requirements.txt はコメントだけなので、入れるものはない
        self.assertFalse(any(' pip install ' in c for c in calls), calls)
        r = self.log.read_text(encoding='utf-8').split('Rscript ', 1)[1]
        for s in ('renv::init(', 'renv::restore(', '"knitr"', '"rmarkdown"', 'renv::snapshot('):
            self.assertIn(s, r)

    @unittest.skipIf(os.name == 'nt', 'sh の代役を使う')
    def test_requirements_are_installed_into_the_venv(self):
        self.fake('uv')
        with open(self.root / 'requirements.txt', 'a', encoding='utf-8') as fh:
            fh.write('pandas==2.3.1\n')
        (self.root / '.venv').mkdir()
        self.assertEqual(self.run_env(), 0)
        self.assertEqual([c.split()[:4] for c in self.calls()],
                         [['uv', 'pip', 'install', '-r']])

    def test_nothing_to_do_it_with(self):
        self.assertEqual(self.run_env(), 1)

    def test_requirements_with_only_comments_list_nothing(self):
        self.assertFalse(envsetup.has_requirements(self.root / 'requirements.txt'))
        self.assertFalse(envsetup.has_requirements(self.root / 'nope.txt'))

    def test_the_analysis_runs_with_the_project_venv(self):
        self.assertNotIn('QUARTO_PYTHON', analysis._env(self.cfg))
        py = analysis.venv_python(self.root / '.venv')    # Windows は Scripts\\python.exe
        py.parent.mkdir(parents=True)
        py.write_text('', encoding='utf-8')
        with unittest.mock.patch.dict(os.environ):
            os.environ.pop('QUARTO_PYTHON', None)
            # macOS の一時フォルダは /var -> /private/var のリンクなので、実体で比べる
            self.assertEqual(Path(analysis._env(self.cfg)['QUARTO_PYTHON']).resolve(),
                             py.resolve())


def names(paths) -> list:
    return [p.name for p in paths]


class TypstFigures(unittest.TestCase):
    """figures/<name>.typ（Typst で描く図）を octavo build が .pdf と .png にする。"""

    def setUp(self):
        from octavo import diagrams
        self.diagrams = diagrams
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name) / 'proj'
        make_project(self.root, docs=(('paper', 'mypaper'),), analysis=False)
        self.cfg = config.load(self.root / 'octavo.toml')
        self.figs = self.root / 'figures'                  # 手で書く .typ
        self.out = self.root / 'assets' / 'figures'        # 組んだ .pdf / .png

    def tearDown(self):
        self.tmp.cleanup()

    def new_figure(self, name='dag', **kw):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return scaffold.new(self.root / 'octavo.toml', 'figure', name, **kw)

    def test_new_figure_writes_a_typ_that_needs_drawing(self):
        self.assertEqual(self.new_figure('dag.typ'), 0)        # 拡張子は付けても付けなくても
        src = self.figs / 'dag.typ'
        text = src.read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertIn('#fig-dag', text)
        self.assertIn('#let diagram(', text)
        # 設定のパスは実体に解決される（macOS の /var -> /private/var など）ので名前で比べる
        self.assertEqual(names(self.diagrams.stale(self.cfg)), ['dag.typ'])
        # 見本の部分には印があり、octavo check が「ひな型の残り」として数える
        marks = [lo.file for lo in lint.leftovers(self.cfg)]
        self.assertIn('figures/dag.typ', marks)

    def test_an_english_project_gets_the_english_template(self):
        d = Path(self.tmp.name) / 'en'
        make_project(d, docs=(), lang='en', analysis=False)
        with contextlib.redirect_stdout(io.StringIO()):
            scaffold.new(d / 'octavo.toml', 'figure', 'flow')
        text = (d / 'figures' / 'flow.typ').read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertNotRegex(text, r'[぀-ヿ]')
        self.assertIn('"Inter"', text)                 # 英語の文書の書体の並び

    def test_a_figure_from_the_analysis_is_not_overwritten(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'trend.png').write_bytes(b'png')
        self.assertEqual(self.new_figure('trend'), 1)
        self.assertFalse((self.figs / 'trend.typ').exists())

    def test_staleness_and_shared_parts(self):
        self.figs.mkdir(exist_ok=True)
        src = self.figs / 'a.typ'
        src.write_text('x', encoding='utf-8')
        parts = self.figs / '_parts.typ'
        parts.write_text('#let y = 1', encoding='utf-8')
        self.assertEqual(names(self.diagrams.sources(self.cfg)), ['a.typ'])   # _ で始まるものは組まない
        for out in self.diagrams.outputs(self.cfg, src):
            out.write_bytes(b'drawn')
        future = time.time() + 5
        for out in self.diagrams.outputs(self.cfg, src):
            os.utime(out, (future, future))
        self.assertEqual(self.diagrams.stale(self.cfg), [])
        later = future + 5
        os.utime(parts, (later, later))                  # 共通の部品が変わったら組み直す
        self.assertEqual(names(self.diagrams.stale(self.cfg)), ['a.typ'])

    def test_without_typst_it_warns_and_goes_on(self):
        self.new_figure()
        report: list = []
        # neither the Typst command nor the Rust octavo (which has Typst built in)
        with unittest.mock.patch('shutil.which', return_value=None), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_RUST': 'off'}):
            self.assertTrue(self.diagrams.run(self.cfg, report))
        self.assertIn('figures/dag.typ', ' '.join(report))
        self.assertFalse((self.out / 'dag.png').exists())

    @unittest.skipUnless(shutil.which('cargo'), 'cargo が要る')
    def test_the_rust_octavo_draws_them_without_the_typst_command(self):
        from octavo import typstexec
        self.new_figure()
        report: list = []
        real = shutil.which
        exe = str(RustBinary.binary())
        with unittest.mock.patch('shutil.which',
                                 side_effect=lambda n, *a, **k: None if n == 'typst' else real(n, *a, **k)), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_RUST': exe}):
            try:
                self.assertTrue(self.diagrams.run(self.cfg, report), report)
            finally:
                typstexec.reset()
        self.assertTrue((self.out / 'dag.pdf').read_bytes().startswith(b'%PDF'))
        self.assertTrue((self.out / 'dag.png').read_bytes().startswith(b'\x89PNG'))

    def test_check_reports_figures_not_drawn(self):
        self.new_figure()
        items = {i.label: i for i in audit.collect(self.cfg)}
        self.assertFalse(items['figures drawn in Typst'].ok)
        self.assertFalse(items['figures drawn in Typst'].fatal)

    def test_no_row_without_typst_figures(self):
        labels = [i.label for i in audit.collect(self.cfg)]
        self.assertNotIn('figures drawn in Typst', labels)

    @unittest.skipUnless(shutil.which('typst'), 'needs typst')
    def test_draws_pdf_and_png_and_stops_on_an_error(self):
        self.new_figure()
        report: list = []
        self.assertTrue(self.diagrams.run(self.cfg, report), report)
        self.assertEqual((self.out / 'dag.pdf').read_bytes()[:5], b'%PDF-')
        self.assertEqual((self.out / 'dag.png').read_bytes()[:4], b'\x89PNG')
        self.assertEqual(self.diagrams.stale(self.cfg), [])
        (self.figs / 'broken.typ').write_text('#undefined-thing\n', encoding='utf-8')
        report = []
        self.assertFalse(self.diagrams.run(self.cfg, report))
        self.assertIn('figures/broken.typ', report[0])
        self.assertIn('undefined-thing', '\n'.join(report))

    def test_code_in_a_raw_block_is_not_a_citation(self):
        """```{=typst} の `#import "@preview/…"` を引用キーと数えない。"""
        text = ('Text [@smith2003].\n\n```{=typst}\n#import "@preview/cetz:0.4.2"\n```\n\n'
              '```r\nemail <- "a@b"\n```\n')
        self.assertEqual(md.cited_keys(text), {'smith2003'})


class HandTables(unittest.TestCase):
    """tables/<name>.csv（手で作る表）を octavo build が assets/tables/ の3形式にする。"""

    def setUp(self):
        from octavo import handtables
        self.ht = handtables
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name) / 'proj'
        make_project(self.root, docs=(('paper', 'mypaper'),), analysis=False)
        self.cfg = config.load(self.root / 'octavo.toml')
        self.src = self.root / 'tables'
        self.out = self.root / 'assets' / 'tables'

    def tearDown(self):
        self.tmp.cleanup()

    def new_table(self, name='compare', **kw):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return scaffold.new(self.root / 'octavo.toml', 'table', name, **kw)

    def write(self, name, text, encoding='utf-8'):
        self.src.mkdir(exist_ok=True)
        (self.src / f'{name}.csv').write_bytes(text.encode(encoding))

    GROUPED = ',2020年,,2024年,\n地域,人数,割合,人数,割合\n北部,120,0.31,135,0.33\n'

    def test_merged_headings_make_two_heading_rows(self):
        tb = self.ht.parse(self.GROUPED)
        self.assertEqual((tb.head, tb.spans), (2, {1: 2, 3: 2}))
        self.assertEqual(tb.align, ['l', 'r', 'r', 'r', 'r'])
        typ = self.ht.to_typst(tb, 'tables/x.csv')
        self.assertIn('table.cell(colspan: 2, align: center, strong("2020年"))', typ)
        self.assertIn('table.hline(start: 3, end: 5, stroke: 0.5pt)', typ)
        tex = self.ht.to_latex(tb, 'tables/x.csv')
        self.assertIn(r'\multicolumn{2}{c}{\textbf{2024年}}', tex)
        self.assertIn(r'\cmidrule(lr){2-3} \cmidrule(lr){4-5}', tex)
        # Word（パイプ表）は結合できないので、見出しを1行にまとめる
        self.assertIn('| 地域 | 2020年 人数 | 2020年 割合 |', self.ht.to_markdown(tb, 'x'))

    def test_a_label_over_an_empty_cell_moves_down(self):
        """Excel で縦に結合した「地域」は、CSV では1行目にあり2行目が空になる。"""
        tb = self.ht.parse('地域,2020年,\n,人数,割合\n北部,1,2\n')
        self.assertEqual(tb.head, 2)
        self.assertEqual(tb.rows[:2], [['', '2020年', ''], ['地域', '人数', '割合']])

    def test_plain_tables_and_ragged_csv(self):
        tb = self.ht.parse('観点,A,B\n目的,短い\n\n罰則,あり,なし,\n\n')
        self.assertEqual(tb.head, 1)
        self.assertEqual(tb.spans, {})
        self.assertEqual(tb.rows, [['観点', 'A', 'B'], ['目的', '短い', ''], ['罰則', 'あり', 'なし']])
        long = self.ht.parse('観点,説明\n目的,' + 'とても長い説明の文章' * 4 + '\n')
        self.assertEqual(long.long, [False, True])
        self.assertIn('columns: (auto, 1fr,)', self.ht.to_typst(long, 'x'))
        # 数字の列: 桁区切り・括弧・負号・%・有意の印も数字、ダッシュは空欄あつかい
        nums = self.ht.parse('a,b\nx,"1,234"\ny,(0.05)\nz,−0.12***\nw,—\nv,12%\n')
        self.assertEqual(nums.align, ['l', 'r'])

    def test_cells_are_plain_text_in_every_format(self):
        tb = self.ht.parse('a,b\n"say ""hi"" \\ #x","@key *em* _u_ $5"\n')
        typ = self.ht.to_typst(tb, 'x')
        self.assertIn(r'"say \"hi\" \\ #x"', typ)
        md_ = self.ht.to_markdown(tb, 'x')
        self.assertIn(r'\@key \*em\* \_u\_ \$5', md_)
        tex = self.ht.to_latex(tb, 'x')
        self.assertIn(r'\_u\_ \$5', tex)

    def test_shift_jis_from_excel_is_read(self):
        self.write('sjis', '項目,内容\n見本,日本語\n', encoding='cp932')
        report: list = []
        self.assertTrue(self.ht.run(self.cfg, report), report)
        self.assertIn('Shift_JIS', report[0])
        self.assertIn('"日本語"', (self.out / 'sjis.typ').read_text(encoding='utf-8'))

    def test_new_table_then_build_makes_three_files(self):
        self.assertEqual(self.new_table('compare.csv'), 0)       # 拡張子は付けても付けなくても
        self.assertEqual((self.src / 'compare.csv').read_text(encoding='utf-8').splitlines()[0],
                         '項目,内容')
        self.assertEqual(names(self.ht.stale(self.cfg)), ['compare.csv'])
        report: list = []
        self.assertTrue(self.ht.run(self.cfg, report), report)
        for ext in ('.typ', '.tex', '.md'):
            self.assertTrue((self.out / f'compare{ext}').is_file(), ext)
        self.assertEqual(self.ht.stale(self.cfg), [])
        items = {i.label: i for i in audit.collect(self.cfg)}
        self.assertTrue(items['tables made by hand'].ok)
        # 再現用パッケージにも元の .csv が入る（プロジェクトと同じ場所に）
        with contextlib.redirect_stdout(io.StringIO()):
            rep = bundle.replication(self.cfg, Path(self.tmp.name) / 'rep')
        self.assertIn('tables/compare.csv',
                      [p.relative_to(Path(self.tmp.name) / 'rep').as_posix() for p in rep.files])

    def test_an_english_project_gets_the_english_template(self):
        d = Path(self.tmp.name) / 'en'
        make_project(d, docs=(), lang='en', analysis=False)
        with contextlib.redirect_stdout(io.StringIO()):
            scaffold.new(d / 'octavo.toml', 'table', 'compare')
        self.assertNotRegex((d / 'tables' / 'compare.csv').read_text(encoding='utf-8'),
                            r'[぀-ヿ]')

    def test_a_table_from_the_analysis_is_not_overwritten(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'summary.typ').write_text(
            '// octavo.R の ov_table() が作ったファイル。手で直さない。\n#table()\n',
            encoding='utf-8')
        self.assertEqual(self.new_table('summary'), 1)
        self.assertFalse((self.src / 'summary.csv').exists())
        # .csv を手で置いても、組むときに止める（どちらが組まれるかが順番で変わるため）
        self.write('summary', 'a,b\n1,2\n')
        report: list = []
        self.assertFalse(self.ht.run(self.cfg, report))
        self.assertIn('summary', report[0])
        items = {i.label: i for i in audit.collect(self.cfg)}
        self.assertFalse(items['tables made by hand'].ok)
        self.assertTrue(items['tables made by hand'].fatal)

    def test_a_placeholder_table_may_be_replaced(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'summary.typ').write_text('// octavo:placeholder 仮の表\n#table()\n',
                                              encoding='utf-8')
        self.write('summary', 'a,b\n1,2\n')
        report: list = []
        self.assertTrue(self.ht.run(self.cfg, report), report)
        self.assertIn('tables/summary.csv', (self.out / 'summary.typ').read_text(encoding='utf-8'))

    def test_no_row_without_hand_tables(self):
        labels = [i.label for i in audit.collect(self.cfg)]
        self.assertNotIn('tables made by hand', labels)

    def test_a_bad_csv_stops_the_build(self):
        self.write('empty', '\n\n')
        report: list = []
        self.assertFalse(self.ht.run(self.cfg, report))
        self.assertIn('tables/empty.csv', '\n'.join(report))

    @unittest.skipUnless(shutil.which('typst'), 'needs typst')
    def test_the_typst_file_compiles(self):
        self.write('grouped', self.GROUPED)
        self.write('long', '観点,制度A,制度B\n目的,"' + 'とても長い説明の文章' * 5
                   + '\n二行目",短い\n')
        report: list = []
        self.assertTrue(self.ht.run(self.cfg, report), report)
        doc = self.root / 'doc.typ'
        doc.write_text('#figure(include "assets/tables/grouped.typ", kind: table)\n'
                       '#figure(include "assets/tables/long.typ", kind: table)\n',
                       encoding='utf-8')
        r = subprocess.run(['typst', 'compile', str(doc)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipUnless(HAVE_PANDOC, 'needs pandoc')
    def test_the_manuscript_places_it_by_its_caption_line(self):
        self.write('compare', '観点,A\n目的,@nocite *x*\n')
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(self.ht.run(self.cfg, []))
        paper = self.root / 'papers' / 'mypaper' / 'paper.md'
        paper.write_text(paper.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}',
            '# はじめに {#sec-intro}\n\n@tbl-compare を見る。\n\n: 比較 {#tbl-compare}\n'),
            encoding='utf-8')
        doc = self.cfg.document('mypaper')
        for target in ('typst', 'docx'):
            res = build.build_one(self.cfg, doc, target, citations=False, offline=True)
            self.assertFalse([l for l in res.report if 'missing' in l or 'がない' in l],
                             res.report)
        body = (self.cfg.out_dir('typst', doc) / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('assets/tables/compare.typ', body)


class AssetsLayout(unittest.TestCase):
    """手で作るもの（figures/）と、分析と build が書くもの（assets/）の置き場。"""

    def test_defaults(self):
        d = config.DEFAULTS
        self.assertEqual((d['figure_src_dir'], d['table_src_dir'], d['figure_dir'],
                          d['table_dir'], d['values_dir']),
                         ('figures', 'tables', 'assets/figures', 'assets/tables',
                          'assets/values'))

    def test_vector_figures_everywhere_but_word(self):
        cfg = {'figure_ext': {}}
        for name in ('typst', 'typst-slides', 'typst-notes', 'latex', 'beamer'):
            self.assertEqual(be.get(name).figure_ext(cfg), '.pdf', name)
        self.assertEqual(be.get('docx').figure_ext(cfg), '.png')
        self.assertEqual(be.get('typst').figure_ext({'figure_ext': {'typst': '.png'}}), '.png')

    def test_a_hand_placed_photo_is_left_as_it_is(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'p'
            make_project(root, docs=(('paper', 'mypaper'),), analysis=False)
            cfg = config.load(root / 'octavo.toml')
            doc = cfg.document('mypaper')
            ctx = Ctx(cfg=cfg, backend=be.get('typst'), out_dir=cfg.out_dir('typst', doc),
                      profile='paper', doc_name='mypaper')
            photo = os.path.relpath(root / 'figures' / 'site.png', ctx.out_dir)
            drawn = os.path.relpath(root / 'assets' / 'figures' / 'trend.png', ctx.out_dir)
            self.assertEqual(ctx.figure_target(photo), photo)
            self.assertTrue(ctx.figure_target(drawn).endswith('assets/figures/trend.pdf'))

    def test_a_new_project_writes_into_assets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'p'
            make_project(root, docs=(('paper', 'mypaper'),))      # 見本の分析つき
            self.assertTrue((root / 'figures').is_dir())            # 手で作る図の置き場
            for rel in ('assets/values/analysis.json', 'assets/figures/trend.pdf',
                        'assets/tables/summary.typ'):
                self.assertTrue((root / rel).is_file(), rel)
            for old in ('results', 'tables'):
                self.assertFalse((root / old).exists(), old)


class Website(unittest.TestCase):
    """site/（GitHub Pages に出すページ）は公開リポジトリにそのまま出る。"""

    PAGES = {'en': ROOT / 'site' / 'index.html', 'ja': ROOT / 'site' / 'ja' / 'index.html'}

    def read(self, lang):
        return self.PAGES[lang].read_text(encoding='utf-8')

    def test_nothing_is_loaded_from_elsewhere(self):
        """外部のスクリプト・スタイル・画像・フォントを読まない（訪問者の情報を外に出さない）。"""
        for lang in self.PAGES:
            html = self.read(lang)
            # インラインの script だけ（言語の自動切り替え）。外から読むものはない
            self.assertNotRegex(html, r'<script\b[^>]*\bsrc=', lang)
            loaded = re.findall(r'<(?:img|link|source|iframe)\b[^>]*\b(?:src|href)="([^"]+)"', html)
            loaded = [u for u in loaded if not u.endswith(('/', '.html'))]
            self.assertTrue(loaded, lang)
            for url in loaded:
                self.assertNotRegex(url, r'^(?:https?:)?//', f'{lang}: {url}')
        css = (ROOT / 'site' / 'style.css').read_text(encoding='utf-8')
        self.assertNotRegex(css, r'@import|url\(')

    def test_local_files_exist(self):
        """ページが指すファイルが、Pages に出すときの配置（docs/images -> images/）にあること。"""
        for lang, page in self.PAGES.items():
            for url in re.findall(r'(?:src|href)="([^"#:]+)"', self.read(lang)):
                if url.endswith('/'):
                    url += 'index.html'
                path = (page.parent / url).resolve()
                rel = path.relative_to((ROOT / 'site').resolve())
                if rel.parts[0] == 'images':
                    path = ROOT / 'docs' / Path(*rel.parts)
                for slug in ('guide', 'lectures', 'writing', 'quickstart', 'install', 'reference'):
                    if slug in rel.parts:
                        # 手引きのページは docs/<slug>*.md から組む（site/build.sh）
                        path = ROOT / 'docs' / (f'{slug}.ja.md' if rel.parts[0] == 'ja'
                                                else f'{slug}.md')
                self.assertTrue(path.is_file(), f'{lang}: {url}')

    def test_no_personal_details(self):
        """ページに出る作者はハンドル名だけ。所属・実名・メールアドレス・手元のパスを書かない。"""
        for lang in self.PAGES:
            html = self.read(lang)
            self.assertNotRegex(html, r'@[\w.-]+\.(?:ac\.jp|edu|com|org)\b', lang)
            self.assertNotRegex(html, r'(?i)takahiro|/home/|university|大学', lang)
            self.assertIn('https://github.com/yoshida-kd"', html)

    def test_the_two_languages_match(self):
        """英日のページは同じ節・同じ数のリンクで、互いを指す。"""
        en, ja = self.read('en'), self.read('ja')
        count = lambda s, pat: len(re.findall(pat, s))
        for pat in (r'<h2>', r'<h3>', r'<pre>', r'<li>', r'<a '):
            self.assertEqual(count(en, pat), count(ja, pat), pat)
        self.assertIn('href="ja/"', en)
        self.assertIn('href="../"', ja)
        # 日本語は、HTML の改行が空白として出ないように、文の途中で改行しない
        self.assertNotRegex(ja, r'[^\x00-\x7f]\n[ \t]*[^<\s]')

    def test_the_language_switch_respects_a_choice(self):
        """英語版は日本語のブラウザだけを日本語版へ移し、リンクで選んだ人は動かさない。"""
        en, ja = self.read('en'), self.read('ja')
        self.assertIn("location.replace('ja/'", en)
        self.assertIn("localStorage.getItem('octavo-lang')", en)
        self.assertIn('data-lang="ja"', en)
        self.assertIn('data-lang="en"', ja)
        self.assertIn("localStorage.setItem('octavo-lang'", ja)
        self.assertNotIn('location.replace', ja)
        self.assertIn('hreflang="x-default"', en)

    def test_the_workflow_runs_only_on_the_public_repo(self):
        wf = (ROOT / '.github' / 'workflows' / 'pages.yml').read_text(encoding='utf-8')
        self.assertIn("if: github.repository == 'yoshida-kd/octavo'", wf)
        self.assertIn('cp docs/images/* _site/images/', wf)
        self.assertIn('sh site/build.sh _site', wf)


class GuidePages(unittest.TestCase):
    """手引き（docs/guide*.md）と講義ノートの手引き（docs/lectures*.md）、それを組んだ
    Pages のページ（site/build.sh）。"""

    GUIDES = {'en': ROOT / 'docs' / 'guide.md', 'ja': ROOT / 'docs' / 'guide.ja.md'}
    INSTALL = {'en': ROOT / 'docs' / 'install.md', 'ja': ROOT / 'docs' / 'install.ja.md'}
    REFERENCE = {'en': ROOT / 'docs' / 'reference.md', 'ja': ROOT / 'docs' / 'reference.ja.md'}
    # 英語と日本語の組。どの組もコードと見出しの数がそろっている
    PAIRS = {'guide': GUIDES, 'install': INSTALL, 'reference': REFERENCE,
             'lectures': {'en': ROOT / 'docs' / 'lectures.md',
                          'ja': ROOT / 'docs' / 'lectures.ja.md'},
             'writing': {'en': ROOT / 'docs' / 'writing.md',
                         'ja': ROOT / 'docs' / 'writing.ja.md'},
             'quickstart': {'en': ROOT / 'docs' / 'quickstart.md',
                            'ja': ROOT / 'docs' / 'quickstart.ja.md'}}

    @staticmethod
    def code_blocks(text: str) -> list:
        """コードブロックの中身から、コメントと日本語の説明を除いたもの（英日で同じはず）。"""
        out = []
        for lang, body in re.findall(r'^```(\w*)\n(.*?)^```', text, re.S | re.M):
            lines = []
            for line in body.split('\n'):
                line = re.sub(r'\s+#\s.*$', '', line)            # シェル・Python のコメント
                line = re.sub(r'\s+//.*$', '', line)
                if lang == '' and re.search(r'[^\x00-\x7f]', line):
                    # 説明つきの一覧（フォルダーの中身・コマンド一覧）は、左の列だけ比べる
                    line = re.split(r'\s{2,}', line.strip())[0]
                lines.append(line.rstrip())
            out.append((lang, '\n'.join(lines).strip()))
        return out

    def test_the_two_guides_have_the_same_code(self):
        """日本語の手引きのコードは英語のものと同じ（訳すのはコメントだけ）。"""
        for name, pair in self.PAIRS.items():
            en = self.code_blocks(pair['en'].read_text(encoding='utf-8'))
            ja = self.code_blocks(pair['ja'].read_text(encoding='utf-8'))
            self.assertEqual(len(en), len(ja), name)
            for (le, e), (lj, j) in zip(en, ja):
                self.assertEqual(le, lj, name)
                if le in ('bash', 'powershell', 'markdown', 'python', 'typst', 'r'):
                    self.assertEqual(e, j, name)

    def test_the_two_guides_have_the_same_chapters(self):
        count = lambda p, pat: len(re.findall(pat, p.read_text(encoding='utf-8'), re.M))
        for name, pair in self.PAIRS.items():
            for pat in (r'^## ', r'^### ', r'^#### '):
                self.assertEqual(count(pair['en'], pat), count(pair['ja'], pat), (name, pat))

    def test_install_has_a_section_for_each_system(self):
        for lang, p in self.INSTALL.items():
            text = p.read_text(encoding='utf-8')
            for heading in ('## 1. Linux', '## 2. macOS', '## 3. Windows'):
                self.assertIn(heading + '\n', text, lang)

    def test_the_guide_is_for_people_in_vs_code(self):
        """人間向けの手引きには、ターミナルのコマンドを書かない（それはリファレンスにある）。"""
        for lang, p in self.GUIDES.items():
            text = p.read_text(encoding='utf-8')
            self.assertEqual(re.findall(r'^```(?:bash|powershell)', text, re.M), [], lang)

    def test_every_section_is_numbered(self):
        """節（###）と項（####）には章の番号から続く番号が付いている。"""
        pages = [*self.GUIDES.values(), *self.INSTALL.values(), *self.REFERENCE.values()]
        for p in pages:
            name = p.name
            text = re.sub(r'^```.*?^```', '', p.read_text(encoding='utf-8'), flags=re.S | re.M)
            chapter = section = 0
            for level, title in re.findall(r'^(#{2,4}) (.*)$', text, re.M):
                if level == '##':
                    chapter, section = int(title.split('.')[0]), 0
                elif level == '###':
                    section += 1
                    self.assertTrue(title.startswith(f'{chapter}.{section} '), (name, title))
                else:
                    self.assertRegex(title, rf'^{chapter}\.{section}\.\d+ ', name)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_the_pages_build_and_every_link_inside_works(self):
        d = Path(tempfile.mkdtemp())
        try:
            subprocess.run(['sh', str(ROOT / 'site' / 'build.sh'), str(d)], check=True,
                           capture_output=True)
            for lang, rel in (('en', 'guide/index.html'), ('ja', 'ja/guide/index.html'),
                              ('en', 'install/index.html'), ('ja', 'ja/install/index.html'),
                              ('en', 'reference/index.html'), ('ja', 'ja/reference/index.html'),
                              ('en', 'lectures/index.html'), ('ja', 'ja/lectures/index.html'),
                              ('en', 'quickstart/index.html'), ('ja', 'ja/quickstart/index.html')):
                html = (d / rel).read_text(encoding='utf-8')
                ids = set(re.findall(r'\bid="([^"]+)"', html))
                broken = [a for a in re.findall(r'href="#([^"]+)"', html) if a not in ids]
                self.assertEqual(broken, [], lang)
                # 外から何も読まない
                self.assertNotRegex(html, r'<(?:script|img|link|iframe)\b[^>]*\b(?:src|href)="(?:https?:)?//', lang)
                # GitHub で読む人への案内は落ちている
                self.assertNotIn('pages:skip', html)
                # 言語の切り替えは同じページの別の言語へ
                other = rel.replace('ja/', '') if lang == 'ja' else 'ja/' + rel
                self.assertIn('/' + other.replace('index.html', '') + '"', html)
                if 'install' in rel:
                    self.assertIn('Linux', html)
                if lang == 'ja':
                    # 本文の日本語の途中に改行（＝空白）がない（コードブロックの中は除く）
                    prose = re.sub(r'<pre\b.*?</pre>', '', html, flags=re.S)
                    self.assertNotRegex(prose, r'[^\x00-\x7f]\n[^<\s]')
        finally:
            shutil.rmtree(d, ignore_errors=True)


class DocsMatchTheCommands(unittest.TestCase):
    """手引きとリファレンスに書いた octavo のコマンドとオプションが、実際にあること。
    AI アシスタントはリファレンスのとおりに実行するので、無いオプションを書くと誤った
    コマンドを打たせることになる。"""

    @staticmethod
    def options(parser) -> set:
        out = set()
        for a in parser._actions:
            out |= set(a.option_strings)
            if isinstance(a, argparse._SubParsersAction):
                for q in a.choices.values():
                    out |= DocsMatchTheCommands.options(q)
        return out

    @staticmethod
    def mentions(text: str) -> list:
        """コードブロックの行と、インラインのコードのうち `octavo …` で始まるもの。"""
        lines = []
        for _, body in re.findall(r'^```(\w*)\n(.*?)^```', text, re.S | re.M):
            lines += body.split('\n')
        lines += re.findall(r'`(octavo [^`]+)`', text)
        out = []
        for ln in lines:
            ln = re.sub(r'\s+(#|//)\s.*$', '', ln).strip()
            if ln.startswith('octavo '):
                out.append(ln)
        return out

    def test_every_command_and_option_exists(self):
        from octavo import cli
        sub = next(a for a in cli.make_parser()._actions
                   if isinstance(a, argparse._SubParsersAction))
        bad = []
        for doc in sorted((ROOT / 'docs').glob('*.md')):
            for ln in self.mentions(doc.read_text(encoding='utf-8')):
                for cmd in ln.split()[1].split('|'):
                    if cmd not in sub.choices:
                        bad.append((doc.name, ln))
                        continue
                    known = self.options(sub.choices[cmd])
                    bad += [(doc.name, f) for f in re.findall(r'(?<![\w-])--[a-z][a-z-]*', ln)
                            if f not in known]
        self.assertEqual(bad, [])


class ReferenceDocs(unittest.TestCase):
    """AI 向けのリファレンスは Octavo に同梱し、`octavo docs` で節ごとに読める。"""

    def run_docs(self, *args):
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(['docs', *args])
        return code, out.getvalue()

    def test_it_ships_in_the_wheel(self):
        text = (ROOT / 'pyproject.toml').read_text(encoding='utf-8')
        for name in ('reference.md', 'reference.ja.md'):
            self.assertIn(f'"docs/{name}" = "octavo/docs/{name}"', text)
            self.assertTrue(paths.reference_doc('ja' if 'ja' in name else 'en').exists())

    def test_list_number_words_and_search(self):
        code, out = self.run_docs('--lang', 'en')
        self.assertEqual(code, 0)
        self.assertIn('3. Writing manuscripts', out)
        self.assertIn('  3.8 Content for some outputs only', out)
        code, out = self.run_docs('3.8', '--lang', 'en')
        self.assertEqual(code, 0)
        self.assertTrue(out.startswith('### 3.8 Content for some outputs only'))
        self.assertNotIn('### 3.9', out)
        code, out = self.run_docs('posters', '--lang', 'en')
        self.assertIn('poster_grid', out)
        # 章が当たれば、その中の節を重ねて出さない
        code, out = self.run_docs('4', '--lang', 'en')
        self.assertEqual(out.count('### 4.5 Posters'), 1)
        code, out = self.run_docs('--search', 'slides_select', '--lang', 'en')
        self.assertIn('slides_select', out)
        self.assertNotIn('# Octavo reference', out)
        code, _ = self.run_docs('no-such-section', '--lang', 'en')
        self.assertEqual(code, 1)

    def test_headings_inside_code_are_not_sections(self):
        from octavo import docsref
        text = '# T\n\n## 1. A\n\n```bash\n## not a heading\n```\n\n### 1.1 B\n'
        self.assertEqual([s[1] for s in docsref.sections(text)], ['1. A', '1.1 B'])

    def test_the_rules_tell_the_assistant_where_to_look(self):
        text = (paths.templates_dir() / 'claude' / 'en' / 'common.md').read_text(encoding='utf-8')
        self.assertIn('octavo docs', text)


# =====================================================================
class OutputsAndDocs(unittest.TestCase):
    """文書は docs/<名前>/<名前>.md、作るものは冒頭の outputs、回は sessions。
    体裁は原稿の横の main.typ があればそれ、なければ組み込みのもの。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mine'), ('lecture', 'course'),
                                                     ('slides', 'talk')),
                                 example=False, legacy=False)
        self.cfgp = self.root / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cfg(self):
        return config.load(self.cfgp)

    def write(self, name, text):
        p = self.root / 'docs' / name / f'{name}.md'
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')
        return p

    def test_new_writes_into_docs_with_what_it_makes(self):
        for name in ('mine', 'course', 'talk'):
            self.assertTrue((self.root / f'docs/{name}/{name}.md').is_file(), name)
        self.assertTrue((self.root / 'docs/mine/main.typ').is_file())
        for old in ('papers', 'slides', 'lectures'):
            self.assertFalse((self.root / old).exists(), old)
        cfg = self.cfg()
        got = {n: (d.outputs, d.profile, d.sessions) for n, d in cfg.documents.items()}
        self.assertEqual(got, {'mine': (('pdf',), 'paper', False),
                               'course': (('pdf', 'slides'), 'handout', True),
                               'talk': (('slides',), 'slides', False)})
        self.assertTrue(all(d.derived for d in cfg.documents.values()))
        head = (self.root / 'docs/course/course.md').read_text(encoding='utf-8').split('---')[1]
        self.assertIn('outputs: [pdf, slides]', head)
        self.assertIn('sessions: true', head)

    def test_a_folder_without_its_manuscript_is_not_a_document(self):
        (self.root / 'docs/notes').mkdir()
        (self.root / 'docs/notes/scratch.md').write_text('# x\n', encoding='utf-8')
        self.assertNotIn('notes', self.cfg().documents)

    def test_outputs_take_the_output_names_and_the_old_format_names(self):
        p = self.write('wp', '---\noutputs: [pdf, word, script]\n---\n\n# A\n')
        cfg = self.cfg()
        self.assertEqual(cfg.document('wp').targets, ('typst', 'docx', 'typst-notes'))
        self.assertEqual(cfg.document('wp').outputs, ('pdf', 'word', 'script'))
        p.write_text('---\ntargets: [typst, docx]\n---\n\n# A\n', encoding='utf-8')
        self.assertEqual(self.cfg().document('wp').outputs, ('pdf', 'word'))
        with contextlib_redirect() as err:
            p.write_text('---\noutputs: [slides]\ntargets: [docx]\n---\n', encoding='utf-8')
            self.assertEqual(self.cfg().document('wp').outputs, ('slides',))
        for bad in ('[html]', '[pdf, flyer]'):
            p.write_text(f'---\noutputs: {bad}\n---\n', encoding='utf-8')
            with self.assertRaises(SystemExit):
                self.cfg()
        # 書かなければ pdf
        p.write_text('# A\n', encoding='utf-8')
        self.assertEqual(self.cfg().document('wp').outputs, ('pdf',))
        self.assertEqual(be.resolve_targets('pdf,slides,typst', 'paper'), ['typst', 'typst-slides'])
        with self.assertRaises(SystemExit):
            be.resolve_targets('flyer', 'paper')

    def test_the_layout_decides_paper_or_handout(self):
        self.write('wp', '# A\n')
        self.assertEqual(self.cfg().document('wp').profile, 'handout')
        (self.root / 'docs/wp/main.typ').write_text('', encoding='utf-8')
        self.assertEqual(self.cfg().document('wp').profile, 'paper')

    def test_session_markers_make_a_document_of_sessions(self):
        self.write('wp', '# A\n\n```\n::: {.session #x}\n:::\n```\n')
        self.assertFalse(self.cfg().document('wp').sessions)        # コードの中は数えない
        self.write('wp', '::: {.session #x}\n:::\n\n# A\n')
        doc = self.cfg().document('wp')
        self.assertTrue(doc.sessions)
        self.assertEqual([p.name for p in self.cfg().parts(doc)], ['wp-x'])
        self.write('wp', '---\nsessions: false\n---\n\n::: {.session #x}\n:::\n')
        self.assertFalse(self.cfg().document('wp').sessions)

    def ctx(self, doc, target='typst'):
        cfg = self.cfg()
        d = cfg.document(doc)
        return Ctx(cfg=cfg.for_document(d), backend=be.get(target), out_dir=self.root,
                   profile=d.profile, document=d)

    def test_contents_and_abstract_follow_sessions_in_the_builtin_layout(self):
        self.write('wp', '# A\n')
        self.assertFalse(self.ctx('wp').profile_opt('toc'))
        self.assertTrue(self.ctx('wp').profile_opt('abstract'))
        self.assertTrue(self.ctx('course').profile_opt('toc'))
        self.assertFalse(self.ctx('course').profile_opt('abstract'))
        self.write('wp', '---\ntoc: true\n---\n\n# A\n')
        self.assertTrue(self.ctx('wp').profile_opt('toc'))

    def test_a_single_heading_is_a_section_not_a_title(self):
        cfg = self.cfg()
        doc = cfg.document('mine')
        Path(doc.src).write_text('---\ntitle: T\n---\n\nLead.\n\n# Only\n\n## Sub\n',
                                 encoding='utf-8')
        ctx = self.ctx('mine')
        body, _ = build.preprocess(ctx.cfg, doc, ctx.backend, ctx, Path(doc.src).read_text(encoding='utf-8'))
        self.assertIn('# Only', body)
        self.assertIn('Lead.', body)

    def test_output_names_choose_what_is_kept(self):
        self.assertIn('pdf', self.ctx('mine').keep_classes)
        self.assertIn('word', self.ctx('mine', 'docx').keep_classes)
        self.assertIn('script', self.ctx('talk', 'typst-notes').keep_classes)
        src = '::: {.pdf-only}\nP\n:::\n\n::: {.word-only}\nW\n:::\n'
        out = md.filter_divs(src, self.ctx('mine').keep_classes)
        self.assertIn('P', out)
        self.assertNotIn('W', out)

    def test_newpage_becomes_each_outputs_page_break(self):
        src = 'a\n\n\\newpage\n\nb\n\n\\clearpage\n\n```\n\\newpage\n```\n'
        typ = md.page_breaks(src, be.get('typst').fmt_pagebreak(None))
        self.assertEqual(typ.count('#pagebreak()'), 2)
        self.assertIn('```\n\\newpage\n```', typ)                 # コードの中はそのまま
        self.assertIn('\\clearpage', md.page_breaks(src, be.get('latex').fmt_pagebreak(None)))
        self.assertIn('w:type="page"', md.page_breaks(src, be.get('docx').fmt_pagebreak(None)))
        self.assertNotIn('newpage', md.page_breaks(src, be.get('typst-slides').fmt_pagebreak(None))
                         .split('```')[0])

    def test_newslide_in_one_line(self):
        src = '## First\n\na\n\n\\newslide\n\nb\n\n\\newslide{Other}\n\nc\n\n\\newslide{}\n\nd\n'
        out = md.slide_marks(src, True, 'en')
        self.assertIn('## First (cont.) {.unnumbered}', out)
        self.assertIn('## Other {.unnumbered}', out)
        self.assertIn(md.UNTITLED_SLIDE, out)
        self.assertNotIn('newslide', md.slide_marks(src, False, 'en'))

    def test_renamed_keys_are_still_read(self):
        add_config(self.cfgp, typst_slides_accent=None, handout_fontsize='12pt')
        cfg = self.cfg()
        self.assertIsNone(cfg['slides_accent'])
        self.assertEqual(cfg['fontsize'], '12pt')
        # サイドバーから変えると、前の名前の行が今の名前になる（2行にしない）
        from octavo import confedit
        confedit.set_value(self.cfgp, 'slides_accent', '#123456')
        text = self.cfgp.read_text(encoding='utf-8')
        self.assertIn('slides_accent = "#123456"', text)
        self.assertNotIn('typst_slides_accent', text)
        # 原稿の冒頭でも
        p = self.root / 'docs/talk/talk.md'
        p.write_text('---\noutputs: [slides]\ntypst_slides_aspect: 4-3\n---\n\n## A\n',
                     encoding='utf-8')
        cfg = self.cfg()
        self.assertEqual(cfg.for_document(cfg.document('talk'))['slides_aspect'], '4-3')
        self.assertEqual(config.doc_setting_typos(p), [])
        confedit.set_doc_value(cfg, cfg.document('talk'), 'slides_aspect', '16-9')
        self.assertIn('slides_aspect: 16-9', p.read_text(encoding='utf-8'))
        self.assertNotIn('typst_slides_aspect', p.read_text(encoding='utf-8'))

    def test_build_folders_are_named_after_the_outputs(self):
        cfg = self.cfg()
        rel = {o: cfg.rel(cfg.out_dir(b)) for o, b in config.OUTPUTS.items()}
        self.assertEqual(rel, {'pdf': 'build/pdf', 'word': 'build/word', 'tex': 'build/tex',
                               'slides': 'build/slides', 'slides-handout': 'build/slides-handout',
                               'beamer': 'build/beamer',
                               'script': 'build/script', 'poster': 'build/poster'})
        self.assertEqual(cfg.rel(cfg.out_dir('typst', cfg.document('mine'))), 'build/pdf/mine')
        # 設定の out_dirs と figure_ext は出力の名前でも形式の名前でも書ける
        add_config(self.cfgp, out_dirs={'pdf': 'out/p', 'docx': 'out/w'}, figure_ext={'word': '.jpg'})
        cfg = self.cfg()
        self.assertEqual(cfg.rel(cfg.out_dir('typst')), 'out/p')
        self.assertEqual(cfg.rel(cfg.out_dir('docx')), 'out/w')
        self.assertEqual(cfg['figure_ext'], {'docx': '.jpg'})

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_every_kind_builds_from_docs(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        cfg = self.cfg()
        with contextlib.redirect_stdout(io.StringIO()):
            results = build.run(cfg, offline=True, citations=False)
        self.assertTrue(all(r.ok for r in results), [r.report for r in results if not r.ok])
        names = {(r.doc, r.target) for r in results}
        self.assertTrue({('mine', 'typst'), ('course', 'typst'), ('talk', 'typst-slides')} <= names)
        self.assertTrue((self.root / 'build/pdf/mine/body.typ').is_file())
        if shutil.which('typst'):
            with contextlib.redirect_stdout(io.StringIO()):
                r = build.build_one(cfg, cfg.document('mine'), 'typst', do_compile=True,
                                    offline=True, citations=False)
            self.assertTrue(r.ok, r.report)
            self.assertTrue((self.root / 'build/pdf/mine.pdf').is_file())     # 論文の PDF の写し
        self.assertTrue((self.root / 'build/pdf/course.typ').is_file())


# =====================================================================
class CommandCleanup(unittest.TestCase):
    """コマンドの整理: check values|cites|lint、build --sessions、template copy word、
    1行の \\session{…}。前からの書き方も残る。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mine'),), legacy=False)
        self.cfgp = str(self.root / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def cli(self, *argv):
        from octavo import cli
        with contextlib.redirect_stdout(io.StringIO()) as out, contextlib_redirect():
            rc = cli.main([*argv, '-c', self.cfgp])
        return rc, out.getvalue()

    def test_check_takes_one_part(self):
        for part, old in (('values', 'values'), ('cites', 'checkbib'), ('lint', 'lint')):
            new = self.cli('check', part, '--json')
            self.assertEqual(new, self.cli(old, '--json'), part)
            json.loads(new[1].strip().split('\n')[-1])
        self.assertIn('--diff', self.cli('check', 'values', '--diff')[1] + '--diff')

    def test_template_copy_word_is_used_for_word(self):
        if not HAVE_PANDOC:
            self.skipTest('pandoc が要る')
        rc, out = self.cli('template', 'copy', 'word')
        self.assertEqual(rc, 0, out)
        ref = self.root / 'templates/word/reference.docx'
        self.assertTrue(ref.is_file())
        self.assertNotEqual(self.cli('template', 'copy', 'word')[0], 0)    # 2度目は --force が要る
        cfg = config.load(self.cfgp)
        ctx = Ctx(cfg=cfg, backend=be.get('docx'), out_dir=self.root, profile='paper')
        args = be.get('docx').pandoc_args(ctx)
        # 一時フォルダーは macOS（/private/var）や Windows（短い名前）で別の書き方になるので、解決して比べる
        i = args.index('--reference-doc')
        self.assertEqual(Path(args[i + 1]).resolve(), ref.resolve())
        self.assertIn('word/reference.docx', self.cli('template', 'list')[1])

    def test_a_one_line_session_marker_has_every_attribute(self):
        src = ('\\session{Week 1: Intro} {#w1 date="2026-10-14" subtitle="S" author="A" institute="I"}\n\n'
               '# A\n\ntext\n\n\\session{} {#w2}\n\n# B\n\n```\n\\session{not this}\n```\n')
        _, parts, _ = md._sections(src)
        self.assertEqual([(k, t) for k, t, _, _ in parts], [('w1', 'Week 1: Intro'), ('w2', 'B')])
        self.assertEqual(parts[0][3], {'id': 'w1', 'title': 'Week 1: Intro', 'date': '2026-10-14',
                                       'subtitle': 'S', 'author': 'A', 'institute': 'I'})
        self.assertTrue(md.has_session_markers(src))
        out = md.replace_session_markers(src, lambda a: '<' + a['id'] + '>')
        self.assertIn('<w1>', out)
        self.assertNotIn('\\session{Week', out)
        self.assertIn('\\session{not this}', out)                 # コードの中はそのまま

    def test_build_sessions_cuts_the_handouts(self):
        if not (HAVE_PANDOC and shutil.which('typst')):
            self.skipTest('pandoc と typst が要る')
        p = self.root / 'docs/c/c.md'
        p.parent.mkdir(parents=True)
        p.write_text('---\ntitle: C\noutputs: [pdf]\n---\n\n\\session{One} {#one}\n\n# A\n\nx\n\n'
                     '\\session{Two} {#two}\n\n# B\n\ny\n', encoding='utf-8')
        rc, out = self.cli('build', 'c', '--compile', '--sessions', '--no-analysis', '--offline')
        self.assertEqual(rc, 0, out)
        for key in ('one', 'two'):
            self.assertTrue((self.root / f'build/handouts/c-{key}.pdf').is_file(), out)


# =====================================================================
class Poster(unittest.TestCase):
    """ポスター（outputs: [poster]）: 一番上の見出し1つが1マス、既定は A0 縦・2列×3行。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('poster', 'post'),), legacy=False)
        self.cfgp = self.root / 'octavo.toml'
        self.src = self.root / 'docs/post/post.md'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_new_poster_is_a_poster_document(self):
        doc = config.load(self.cfgp).document('post')
        self.assertEqual((doc.outputs, doc.profile), (('poster',), 'poster'))
        self.assertIn('<!-- octavo:section poster -->', (self.root / 'AGENTS.md').read_text(encoding='utf-8'))
        # 前からの置き場所のプロジェクトでは、docs/ が要ると言って断る
        old = make_project(self.d / 'old', docs=(), analysis=False)
        with contextlib_redirect():
            self.assertEqual(scaffold.new(old / 'octavo.toml', 'poster', 'x', quiet=True), 1)

    def test_paper_sizes_and_grid(self):
        from octavo.backends import typst_poster as tp
        self.assertEqual(tp.paper_mm('a0', 'portrait'), (841, 1189))
        self.assertEqual(tp.paper_mm('a0', 'landscape'), (1189, 841))
        self.assertEqual(tp.paper_mm('b0', 'portrait'), (1030, 1456))            # JIS B
        self.assertEqual(tp.paper_mm('48x36in', 'landscape'), (48 * 25.4, 36 * 25.4))
        self.assertEqual(tp.grid_shape('3x2'), (3, 2))
        self.assertEqual(tp.grid_shape(['2', '3']), (2, 3))
        self.assertEqual(tp.row_ratios(['2', '1'], 2), [2.0, 1.0])
        for bad in ('a9', 'big'):
            with self.assertRaises(ValueError):
                tp.paper_mm(bad, 'portrait')
        self.src.write_text('---\noutputs: [poster]\nposter_rows: [1, 2]\n---\n\n# A\n', encoding='utf-8')
        with self.assertRaises(SystemExit):                    # 行の比が格子の行の数と合わない
            cfg = config.load(self.cfgp)
            cfg.for_document(cfg.document('post'))

    def test_cells_are_placed_like_the_grid(self):
        from octavo.backends import typst_poster as tp
        body = ('<!-- a note -->\n\n# A\n\na\n\n# B\n\n# C {span=2}\n\n# D {cell="1,3"}\n\n'
                '# E\n\n```\n# not a cell\n```\n')
        cells = tp.poster_cells(body)
        self.assertEqual([c['name'] for c in cells], ['A', 'B', 'C', 'D', 'E'])
        self.assertEqual(tp.place_cells(cells, 2, 3), '')
        self.assertEqual({c['name']: c['at'] for c in cells},
                         {'A': (1, 1), 'B': (2, 1), 'C': (1, 2), 'D': (1, 3), 'E': (2, 3)})
        cells = tp.poster_cells('# A {span=3}\n')
        self.assertIn('A', tp.place_cells(cells, 2, 3))           # 入りきらなければ止める

    def test_qr_is_well_formed(self):
        from octavo import qr
        m = qr.matrix('https://example.org/paper')
        self.assertEqual(len(m), 25)                              # 25 字 → 型番 2（21 + 4）
        finder = [[True] * 7, [True] + [False] * 5 + [True]]
        self.assertEqual(m[0][:7], finder[0])
        self.assertEqual(m[1][:7], finder[1])
        self.assertTrue(m[len(m) - 8][8])                         # 常に黒のモジュール
        self.assertIn('<svg', qr.svg('x'))

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_it_typesets_and_reports_an_overflow(self):
        self.src.write_text('---\ntitle: T\noutputs: [poster]\nqr: https://example.org\n---\n\n'
                            '# Short\n\nx\n\n# Long\n\n' + 'word ' * 4000 + '\n', encoding='utf-8')
        cfg = config.load(self.cfgp)
        with contextlib.redirect_stdout(io.StringIO()):
            r = build.build_one(cfg, cfg.document('post'), 'typst-poster', do_compile=True,
                                offline=True, citations=False)
        self.assertTrue(r.ok, r.report)
        self.assertTrue((self.root / 'build/poster/post.pdf').is_file())
        self.assertTrue((self.root / 'build/poster/post-qr.svg').is_file())
        self.assertTrue(any('Long' in l and 'overflow' in l for l in r.report), r.report)
        self.assertFalse(any('Short' in l and 'overflow' in l for l in r.report), r.report)


# =====================================================================
class MarkedSelection(unittest.TestCase):
    """slides_select / poster_select: marked — 印（.on-slides / .on-poster）の所だけを出す。"""

    SRC = ('Intro.\n\n# S\n\n## A\n\nHandout only.\n\n### One\n\nNot this.\n\n'
           '::: {.on-slides}\n- picked\n:::\n\n::: notes\nsay\n:::\n\n### Two {.on-slides}\n\nWhole.\n\n'
           '#### Sub\n\nmore\n\n### Three\n\nText [short]{.on-slides} here.\n\n'
           '::: {.slides-only}\nonly slides\n:::\n\n```\n# code {.on-slides}\n```\n\n'
           '## B\n\nNothing.\n\n[^1]: note\n')

    def test_only_the_marked_parts_and_their_headings(self):
        out = md.select_marked(self.SRC, 'on-slides', ('slides-only',))
        for kept in ('# S', '## A', '### One', '- picked', '::: notes', '### Two {.on-slides}',
                     'Whole.', '#### Sub', 'more', '### Three', 'short', 'only slides', '[^1]: note'):
            self.assertIn(kept, out)
        for dropped in ('Intro.', 'Handout only.', 'Not this.', 'Text ', '## B', 'Nothing.',
                        '# code'):
            self.assertNotIn(dropped, out)
        self.assertNotIn('\n\n\n', out)

    def test_the_setting_is_checked_and_read_per_document(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('lecture', 'lec'),), example=False, legacy=False)
        src = root / 'docs/lec/lec.md'
        src.write_text('---\noutputs: [pdf, slides]\nsessions: true\nslides_select: marked\n---\n\n'
                       '# One\n\n## A\n\n### S {.on-slides}\n\nx\n\n# Two\n\n## B\n\ny\n',
                       encoding='utf-8')
        cfg = config.load(root / 'octavo.toml')
        doc = cfg.document('lec')
        self.assertEqual(build.marked_only(cfg.for_document(doc), be.get('typst-slides')),
                         ('on-slides', ('slides-only', 'only-slides', 'slide-only')))
        self.assertIsNone(build.marked_only(cfg.for_document(doc), be.get('typst')))
        self.assertEqual(build.unmarked_sessions(doc, 'on-slides'), {'02'})
        src.write_text('---\nslides_select: some\n---\n', encoding='utf-8')
        with self.assertRaises(SystemExit):
            cfg = config.load(root / 'octavo.toml')
            cfg.for_document(cfg.document('lec'))

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_deck_of_marked_parts_names_what_it_left_out_by_number(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), legacy=False)
        src = root / 'docs/t/t.md'
        src.parent.mkdir(parents=True)
        src.write_text('---\noutputs: [slides]\nslides_select: marked\n---\n\n# A\n\n## One\n\n'
                       '![Trend](../../assets/figures/trend.png){#fig-trend}\n\n'
                       '## Two {.on-slides}\n\nSee @fig-trend.\n', encoding='utf-8')
        cfg = config.load(root / 'octavo.toml')
        with contextlib.redirect_stdout(io.StringIO()):
            r = build.build_one(cfg, cfg.document('t'), 'typst-slides', do_compile=True,
                                offline=True, citations=False)
        self.assertTrue(r.ok, r.report)
        typ = (root / 'build/slides/t.typ').read_text(encoding='utf-8')
        self.assertNotIn('trend.pdf', typ)                      # 図は拾っていない
        self.assertNotIn('<fig-trend>', typ.split('#let octavo')[0] + typ.split('= Two')[-1])


# =====================================================================
class FixedNumbers(unittest.TestCase):
    """講義のデッキの図・表・式・ブロックの番号を、プリントでの番号に合わせる。"""

    def test_autolabel_names_what_gets_a_number(self):
        src = ('# A\n\n![Cap](a.png)\n\n![](b.png)\n\n![Has](c.png){#fig-has}\n\n| a |\n|---|\n| 1 |\n\n'
               ': Table cap\n\n::: question\nq\n:::\n\n::: {.nb}\nn\n:::\n\n```\n![Code](x.png)\n```\n')
        out = crossref.autolabel(src)
        self.assertEqual(out.count('\n'), src.count('\n'))           # 行の数は変えない
        labels = [it.label for it in crossref.number(out).items if it.kind != 'sec']
        self.assertEqual(len(labels), 4)
        self.assertTrue(all(labels))
        self.assertIn('fig-has', labels)
        self.assertNotIn('octavo', out.split('```')[1])               # コードの中はそのまま
        self.assertEqual(crossref.autolabel(src), out)                     # 何度でも同じ名前

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_deck_keeps_the_handout_numbers(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), legacy=False)
        src = root / 'docs/c/c.md'
        src.parent.mkdir(parents=True)
        src.write_text('---\noutputs: [pdf, slides]\nsessions: true\n---\n\n# W\n\n## A\n\n'
                       '::: {.pdf-only}\n![Only handout](../../assets/figures/trend.png)\n:::\n\n'
                       '### S\n\n![Both](../../assets/figures/trend.png){#fig-both}\n\n'
                       'See @fig-both.\n', encoding='utf-8')
        cfg = config.load(root / 'octavo.toml')
        with contextlib.redirect_stdout(io.StringIO()):
            r = build.build_one(cfg, cfg.document('c-01'), 'typst-slides', do_compile=True,
                                offline=True, citations=False)
        self.assertTrue(r.ok, r.report)
        typ = (root / 'build/slides/c-slides-01.typ').read_text(encoding='utf-8')
        self.assertIn('"fig-both": "1.2"', typ)
        text = subprocess.run(['pdftotext', str(root / 'build/slides/c-slides-01.pdf'), '-'],
                              capture_output=True, text=True, encoding='utf-8').stdout \
            if shutil.which('pdftotext') else ''
        if text:
            self.assertIn('1.2', text)
            self.assertNotIn('1.1', text)


# =====================================================================
class MigrateToDocs(unittest.TestCase):
    """octavo migrate --docs: 前からの置き場所の原稿を docs/<名前>/ へ移す。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.root = make_project(self.d / 'p', docs=(('paper', 'mine'), ('lecture', 'course'),
                                                     ('slides', 'talk')))
        self.cfgp = self.root / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_migrate(self, dry=False):
        from octavo import relocate
        with contextlib.redirect_stdout(io.StringIO()) as out:
            rc = relocate.run(config.load(self.cfgp), dry_run=dry)
        return rc, out.getvalue()

    def test_check_says_they_can_be_moved(self):
        rows = {i.label: i for i in audit.collect(config.load(self.cfgp))}
        self.assertIn('migrate --docs', rows['where manuscripts live'].detail)
        self.assertTrue(rows['where manuscripts live'].ok)

    def test_a_dry_run_changes_nothing(self):
        before = sorted(p.relative_to(self.root) for p in self.root.rglob('*'))
        rc, out = self.run_migrate(dry=True)
        self.assertEqual(rc, 0)
        self.assertIn('docs/course/course.md', out)
        self.assertEqual(before, sorted(p.relative_to(self.root) for p in self.root.rglob('*')))

    def test_it_moves_them_and_they_mean_the_same(self):
        # 前の書き方の論文: `# 題` が1つだけで、節は `##`
        paper = self.root / 'papers/mine/paper.md'
        paper.write_text('---\ntitle: T\ntargets: [typst, docx]\n---\n\n# Old title\n\n## Intro\n\nText.\n',
                         encoding='utf-8')
        talk = self.root / 'slides/talk.md'
        talk.write_text(talk.read_text(encoding='utf-8') + '\n![x](../assets/figures/trend.png)\n',
                        encoding='utf-8')
        before = {n: (d.outputs, d.sessions, d.profile) for n, d in config.load(self.cfgp).documents.items()}
        rc, out = self.run_migrate()
        self.assertEqual(rc, 0, out)
        cfg = config.load(self.cfgp)
        after = {n: (d.outputs, d.sessions, d.profile) for n, d in cfg.documents.items()}
        self.assertEqual(before, after)
        self.assertTrue(all(d.derived for d in cfg.documents.values()))
        self.assertTrue((self.root / 'docs/mine/appendix.md').is_file())
        self.assertTrue((self.root / 'docs/mine/main.typ').is_file())
        self.assertFalse((self.root / 'papers/mine').exists())
        text = (self.root / 'docs/mine/mine.md').read_text(encoding='utf-8')
        head = text.split('---')[1]
        self.assertIn('outputs: [pdf, word]', head)
        self.assertNotIn('targets', head)
        self.assertNotIn('# Old title', text)                  # title: はもうあるので消すだけ
        self.assertIn('../../assets/figures/trend.png',
                      (self.root / 'docs/talk/talk.md').read_text(encoding='utf-8'))
        self.assertIn('sessions: true', (self.root / 'docs/course/course.md').read_text(encoding='utf-8'))
        self.assertIn('[documents.docs]\nsrc = "docs/*/"', self.cfgp.read_text(encoding='utf-8'))
        # 2回目は何もしない
        rc, out = self.run_migrate()
        self.assertIn('nothing to move', out)

    def test_a_title_heading_moves_into_the_front_matter(self):
        from octavo import relocate
        mv = relocate.Move('x', Path('a'), Path('b'), front=['outputs: [pdf]'])
        got = relocate.rewrite('```r\n# Of `lm()`\n```\n\n# Of `lm()`  \n\n## Intro\n', mv, Path('/p/papers/x'),
                               Path('/p/docs/x'), True)
        self.assertEqual(got.split('---\n')[1:], ['title: Of `lm()`\noutputs: [pdf]\n',
                                                  '\n```r\n# Of `lm()`\n```\n\n\n## Intro\n'], got)
        got = relocate.rewrite('# The Title\n\n## Intro\n\nText.\n', mv, Path('/p/papers/x'),
                               Path('/p/docs/x'), True)
        self.assertTrue(got.startswith('---\ntitle: The Title\noutputs: [pdf]\n---\n'), got)
        self.assertNotIn('# The Title', got)

    @unittest.skipUnless(shutil.which('git'), 'git が要る')
    def test_it_uses_git_mv_and_stops_on_uncommitted_changes(self):
        def git(*a):
            return subprocess.run(['git', '-C', str(self.root), *a], capture_output=True, text=True)
        git('init', '-q')
        git('add', '-A')
        git('-c', 'user.email=a@b', '-c', 'user.name=a', 'commit', '-qm', 'x')
        talk = self.root / 'slides/talk.md'
        talk.write_text(talk.read_text(encoding='utf-8') + 'more\n', encoding='utf-8')
        rc, out = self.run_migrate()
        self.assertEqual(rc, 1)
        self.assertTrue(talk.is_file())
        git('checkout', '--', '.')
        rc, out = self.run_migrate()
        self.assertEqual(rc, 0, out)
        status = git('status', '--porcelain').stdout
        self.assertIn('R  papers/mine/main.typ -> docs/mine/main.typ', status)


# =====================================================================
class LectureRequests(unittest.TestCase):
    """講義ノートを書く中で出た不具合・要望（出し分け・囲みの検査・図表の注・題のない
    スライド・中身のない回・.qmd の冒頭の設定・綴り違いの知らせ）。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        make_project(self.d / 'p', docs=(('lecture', 'lec'),), example=False)
        self.cfg = config.load(self.d / 'p' / 'octavo.toml')
        self.notes = self.d / 'p' / 'lectures' / 'lec.md'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    SLIDES = {'slides', 'slide', 'screen', 'typst-slides'}
    PRINT = {'print', 'doc', 'typst', 'handout'}

    def test_conditional_blocks_inside_a_list_item(self):
        src = ded("""
            - 親.

              ::: {.handout-only}
              - プリントだけ
              :::

              ::: {.slides-only}
              - スライドだけ
              :::
            """)
        self.assertNotIn('スライドだけ', md.filter_divs(src, self.PRINT))
        self.assertIn('  - プリントだけ', md.filter_divs(src, self.PRINT))
        self.assertNotIn('プリントだけ', md.filter_divs(src, self.SLIDES))

    def test_inline_conditional_text(self):
        src = 'a [P]{.handout-only}[S]{.slides-only} [x]{#k .print-only} [l](u){.slides-only}'
        self.assertEqual(md.filter_divs(src, self.PRINT), 'a P [x]{#k} [l](u){.slides-only}')
        self.assertEqual(md.filter_divs(src, self.SLIDES), 'a S  [l](u){.slides-only}')

    def test_slide_only_means_slides_only(self):
        src = '::: {.slide-only}\nS\n:::\n'
        self.assertIn('S', md.filter_divs(src, self.SLIDES))
        self.assertNotIn('S', md.filter_divs(src, self.PRINT))

    def test_a_fence_shown_as_code_is_left_alone(self):
        src = '```\n::: {.slides-only}\nx\n:::\n```\n'
        self.assertEqual(md.filter_divs(src, self.PRINT), src)

    def test_lint_reports_blocks_pandoc_will_not_read(self):
        src = ded("""
            - 項目.
              ::: {.handout-only}
              - a
              :::

            ::: {.slids-only}
            :::

            [x]{.handouts-only} ::: {.no-slides}

            ```
            ::: {.whatever-only}
            ```
            """)
        got = [(k, fix) for _, k, _, fix in lint.div_problems(src)]
        self.assertIn(('literal', ''), got)
        self.assertIn(('unknown', 'slides-only'), got)
        self.assertIn(('unknown', 'handout-only'), got)
        self.assertEqual(len(got), 4)          # コードの中は見ない

    def test_no_lint_marks_and_phrases(self):
        src = ded("""
            成績: 中間40%, 期末[60%]{.no-lint}, 演習 30%.

            ::: {.no-lint}
            出席 10%
            :::
            """)
        hits = [h for _, _, h, _ in lint.scan(src, {'中間40%'})]
        self.assertEqual(hits, ['30%'])

    def test_a_misspelt_setting_is_named(self):
        self.notes.write_text('---\ntitle: x\nfirst-section-number: 0\nfont: y\n---\n# a\n',
                              encoding='utf-8')
        self.assertEqual(config.doc_setting_typos(self.notes),
                         [('first-section-number', 'first_section')])

    def test_figure_notes_find_their_figure_or_table(self):
        lines = ded("""
            ![T[^a]](x.png){#fig-a}

            ::: {.figure-note}
            src
            :::

            | a |
            |---|
            | 1 |

            : Cap {#tbl-b}

            ::: figure-note
            n
            :::

            text

            ::: {.figure-note}
            stray
            :::
            """).split('\n')
        found, stray = crossref.figure_notes(lines)
        self.assertEqual([(a, k) for a, _, _, k in found], [(0, 'fig'), (6, 'tbl')])
        self.assertEqual(len(stray), 1)
        self.assertEqual(crossref.IMAGE.match(lines[0]).group('alt'), 'T[^a]')

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_figure_note_stays_with_its_figure(self):
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        self.notes.write_text(ded("""
            ---
            title: x
            ---

            # 回

            ## 節

            ### 図のスライド {.no-title}

            ![推移[^t]](../assets/figures/trend.png){#fig-trend}

            ::: {.figure-note}
            出典：見本の注。[^s]
            :::

            [^t]: 題の脚注。
            [^s]: 注の脚注。

            ### 次

            @fig-trend を見る。
            """), encoding='utf-8')
        (self.d / 'p' / 'assets' / 'figures').mkdir(parents=True, exist_ok=True)
        subprocess.run(['typst', 'compile', '-', str(self.d / 'p' / 'assets' / 'figures' / 'trend.pdf')],
                       input='#rect(width: 4cm, height: 2cm)', text=True, check=True,
                       encoding='utf-8', capture_output=True)
        doc = self.cfg.document('lec')
        r = build.build_one(self.cfg, doc, 'typst', citations=False, offline=True, do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = r.outputs[0].read_text(encoding='utf-8')
        self.assertIn('#octavo-figure-group[', typ)
        self.assertIn('../../assets/figures/trend.pdf', typ)     # 題の脚注で道筋が崩れない
        part = self.cfg.parts(doc)[0]
        r = build.build_one(self.cfg, part, 'typst-slides', citations=False, offline=True,
                            do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = r.outputs[0].read_text(encoding='utf-8')
        self.assertIn('#octavo-figure-group(size: 0.62em, h => [', typ)
        self.assertIn('#octavo-untitled-slide()', typ)
        self.assertNotIn('図のスライド', typ)
        self.assertNotIn('[^t]', typ)

    def test_no_title_only_on_slides(self):
        src = '## 節\n\n### 図だけ {.no-title}\n\n本文\n'
        self.assertIn(md.UNTITLED_SLIDE, md.slide_marks(src, True))
        self.assertNotIn('図だけ', md.slide_marks(src, True))
        self.assertEqual(md.slide_marks(src, False), src)

    def test_an_empty_session_gets_no_deck_and_old_decks_go(self):
        self.notes.write_text(ded("""
            ---
            title: x
            ---

            ::: {.session #one}
            :::

            # 一

            本文。

            ::: {.session #two title="予告"}
            :::
            """), encoding='utf-8')
        doc = self.cfg.document('lec')
        out = self.cfg.out_dir('typst-slides', doc)
        out.mkdir(parents=True, exist_ok=True)
        for name in ('lec-01.typ', 'lec-01.pdf', 'lec-two.typ', 'other.pdf'):
            (out / name).write_text('x', encoding='utf-8')
        self.assertEqual(build.empty_sessions(doc), {'two'})
        with unittest.mock.patch.object(build, 'build_one',
                               side_effect=lambda cfg, d, tgt, **k: build.Result(doc=d.name,
                                                                                 target=tgt)):
            rs = build.run(self.cfg, ['lec'], targets=['typst-slides'])
        self.assertEqual([r.doc for r in rs], ['lec-one', 'lec-two'])
        self.assertIn('nothing in it', '\n'.join(rs[1].report))
        self.assertEqual(sorted(p.name for p in out.iterdir()), ['other.pdf'])

    def test_the_slide_level_is_the_whole_notes(self):
        notes = '# A\n## a\n### s\n# B\n## b\n### t\n'
        self.assertEqual(md.lecture_slide_level(notes), 3)
        self.assertEqual(md.lecture_slide_level('# A\n## s\n# B\n## t\n'), 2)
        self.assertEqual(md.lecture_slide_level('```\n####### x\n```\n# A\n## s\n'), 2)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_a_titled_marker_keeps_the_slides_at_the_third_level(self):
        """区切りに題を付けても、回の `#` がスライドに残っても、1枚は `###` のまま。"""
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        self.notes.write_text(ded("""
            ---
            title: x
            ---

            ::: {.session #week1 title="第1回 ガイダンス"}
            :::

            # 授業の案内

            ## 進め方

            ### 教科書

            本文。

            # 公務員の種類

            ## 種類

            ### 国家公務員

            本文。
            """), encoding='utf-8')
        part = self.cfg.document('lec-week1')
        r = build.build_one(self.cfg, part, 'typst-slides', citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        typ = r.outputs[0].read_text(encoding='utf-8')
        self.assertIn('slide-level: 3,', typ)
        self.assertIn('=== 教科書', typ)

    def test_only_a_promoted_hash_heading_counts_as_a_section(self):
        from octavo.backends.typst_slides import promote_sections_with_content
        typ = '= 回\n\n== 節\n\n本文\n\n=== 1枚\n\n本文\n'
        out = promote_sections_with_content(typ, 3)
        self.assertIn('=== 節', out)
        self.assertNotIn('<octavo-section-step>', out)      # 「##」で節番号は進まない
        # 1枚にしても走りヘッダには節として出る（でないと上の「#」の題が出る）
        self.assertIn('#metadata([節]) <octavo-header-section>\n=== 節', out)
        out = promote_sections_with_content('= 回\n\n== 節 <sec-x>\n\n本文\n', 3)
        self.assertIn('#metadata([節]) <octavo-header-section>', out)
        out = promote_sections_with_content('= 回\n\n本文\n', 3)
        self.assertIn('<octavo-section-step>', out)
        self.assertIn('=== 回', out)

    def test_an_empty_last_session_does_not_take_the_previous_page(self):
        """後ろに何もない区切りは改ページせず、目印が前の回の最後のページに乗る。"""
        from octavo import extract
        marks = {'octavo-session': [{'key': 'one', 'page': 3, 'shown': '1'},
                                    {'key': 'two', 'page': 10, 'shown': '8'}],
                 'octavo-body': [{'page': 3, 'shown': '1'}],
                 'octavo-end': [{'page': 10, 'shown': '8'}]}
        with unittest.mock.patch.object(extract, '_marks', lambda typ, root, label: marks.get(label, [])):
            t = extract.page_table(Path('x.typ'), '.', skip={'two'})
        self.assertEqual([(s['key'], s['first'], s['last']) for s in t['sessions']],
                         [('one', 3, 10)])

    def test_no_title_and_no_lint_are_not_conditions(self):
        """`no-title` / `no-lint` は `no-slides` と同じ形だが、出し分けの印ではない。"""
        src = '### A\n\ntext\n\n::: {.slide .no-title}\n:::\n\nmore [40%]{.no-lint}\n'
        out = md.slide_marks(md.filter_divs(src, self.SLIDES), True)
        self.assertIn(md.UNTITLED_SLIDE, out)
        self.assertIn('[40%]{.no-lint}', out)
        self.assertEqual([k for _, k, _, _ in lint.div_problems(src)], [])

    def test_a_slide_figure_leaves_only_its_captions_height(self):
        from octavo.backends.typst_slides import fitted_figure
        out = fitted_figure('x.pdf', '推移', ' <fig-x>')
        self.assertIn('measure(figure(box(width: 100%, height: 0pt), caption: [推移])', out)
        self.assertIn('height: size.height - used', out)
        self.assertNotIn('3em', out)

    def test_a_qmd_says_it_runs_by_hand(self):
        q = self.d / 'p' / 'analysis' / '00-fetch.qmd'
        q.parent.mkdir(exist_ok=True)
        q.write_text('---\ntitle: x\noctavo:\n  manual: true\n  deps:\n    - "data/raw/*"\n'
                     'format: html\n---\n', encoding='utf-8')
        (self.d / 'p' / 'data' / 'raw').mkdir(parents=True, exist_ok=True)
        (self.d / 'p' / 'data' / 'raw' / 'a.csv').write_text('x', encoding='utf-8')
        self.assertEqual(analysis.qmd_settings(q), {'manual': True, 'deps': ['data/raw/*']})
        u = [u for u in analysis.units(self.cfg) if u.src.name == '00-fetch.qmd'][0]
        self.assertTrue(u.manual)
        # 同じ .qmd を個別にも書けば、そちらが優先で、1本として数える
        self.cfg._v['analysis'] = list(self.cfg['analysis']) + [
            {'src': 'analysis/00-fetch.qmd', 'manual': False}]
        us = [u for u in analysis.units(self.cfg) if u.src.name == '00-fetch.qmd']
        self.assertEqual(len(us), 1)
        self.assertFalse(us[0].manual)

    def test_aside_is_not_numbered(self):
        envs = crossref.theorem_envs(self.cfg)
        self.assertIsNone(envs['aside'].counter)
        self.assertEqual(envs['case'].counter, envs['question'].counter)

# =====================================================================
HELPER_PY = paths.templates_dir() / 'analysis/python/analysis/octavo_helper.py'
HAVE_UV = shutil.which('uv') is not None


def run_helper(d: Path, code: str, qmd: str = 'a.qmd') -> subprocess.CompletedProcess:
    """octavo_helper.py を、プロジェクトの根を OCTAVO_ROOT にして別プロセスで動かす。"""
    (d / 'analysis').mkdir(exist_ok=True)
    shutil.copy(HELPER_PY, d / 'analysis' / 'octavo_helper.py')
    env = {**os.environ, 'OCTAVO_ROOT': str(d), 'QUARTO_DOCUMENT_FILE': qmd, 'PYTHONUTF8': '1'}
    for k in ('OCTAVO_VALUES_DIR', 'OCTAVO_FIGURE_DIR', 'OCTAVO_TABLE_DIR', 'OCTAVO_VALUES_NAME'):
        env.pop(k, None)
    return subprocess.run([sys.executable, '-c',
                           'import sys; sys.path.insert(0, "analysis")\n'
                           'from octavo_helper import *\n' + code],
                          cwd=str(d), env=env, capture_output=True, text=True, encoding='utf-8')


class PythonHelper(unittest.TestCase):
    """analysis/octavo_helper.py（octavo.R の Python 版）。標準ライブラリだけで動く部分。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_ok(self, code, **kw):
        r = run_helper(self.d, code, **kw)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r

    def test_values_keep_integer_and_float_apart(self):
        self.run_ok('ov_value("n_obs", 1523, note="N")\n'
                    'ov_value("whole", 2.0)\n'
                    'ov_value("flag", True)\n'
                    'ov_value("missing", None)\n'
                    'ov_value("name", "日本語")\n'
                    'ov_value("p", ov_pval(0.0004))\n'
                    'ov_value("q", ov_pval(0.0421))\n')
        raw = (self.d / 'assets/values/a.json').read_text(encoding='utf-8')
        doc = json.loads(raw)
        self.assertIsInstance(doc['n_obs']['value'], int)
        self.assertIsInstance(doc['whole']['value'], float)       # 2.0 は小数のまま
        self.assertIn('"value": 2.0', raw)
        self.assertIs(doc['flag']['value'], True)
        self.assertEqual(doc['missing']['value'], 'NA')
        self.assertEqual(doc['name']['value'], '日本語')          # \uXXXX にしない
        self.assertEqual(doc['p']['value'], '< .001')
        self.assertEqual(doc['q']['value'], '.042')
        self.assertEqual(doc['n_obs']['note'], 'N')
        self.assertEqual(doc['_session']['engine'], 'Python')
        self.assertFalse(raw.startswith('﻿'))                # BOM なし

    def test_the_values_file_is_named_after_the_qmd(self):
        self.run_ok('ov_value("x", 1)', qmd='02-model.qmd')
        self.assertTrue((self.d / 'assets/values/02-model.json').is_file())

    def test_the_values_file_is_read_by_octavo(self):
        p = make_project(self.d / 'p', example=False)
        cfg = config.load(p / 'octavo.toml')
        r = run_helper(p, 'ov_value("n_obs", 1523)\nov_value("coef_x", 0.34192)',
                       qmd='analysis.qmd')
        self.assertEqual(r.returncode, 0, r.stderr)
        vals, warn = values.load(cfg)
        self.assertEqual(warn, [])
        self.assertEqual(values.render(vals['n_obs'], '', cfg), '1,523')
        self.assertEqual(values.render(vals['coef_x'], '', cfg), '0.342')

    def test_a_bad_name_or_a_vector_is_refused(self):
        r = run_helper(self.d, 'ov_value("1bad", 1)')
        self.assertNotEqual(r.returncode, 0)
        r = run_helper(self.d, 'ov_value("many", [1, 2])')
        self.assertIn('exactly one value', r.stderr)

    def test_tables_are_contents_only_in_three_formats(self):
        self.run_ok('ov_table([["term", "est", "n"], ["x & y", 0.5, 10], ["z_1", 1.25, 20]],'
                    ' "summary", notes="注: 5%")')
        d = self.d / 'assets/tables'
        tex = (d / 'summary.tex').read_text(encoding='utf-8')
        typ = (d / 'summary.typ').read_text(encoding='utf-8')
        md_ = (d / 'summary.md').read_text(encoding='utf-8')
        self.assertIn(r'\toprule', tex)
        self.assertIn(r'x \& y & 0.500 & 10', tex)                # 小数は3桁、整数はそのまま
        self.assertNotIn(r'\caption', tex)                        # 表題は原稿が持つ
        self.assertIn(r'z\_1', typ)
        self.assertIn('align: (left, right, right)', typ)
        self.assertIn('table.hline(stroke: 0.5pt)', typ)
        self.assertIn('|:---|---:|---:|', md_)

    def test_a_ready_made_table_is_written_as_it_is(self):
        self.run_ok('ov_table({"tex": "\\\\begin{tabular}{l}x\\\\end{tabular}"}, "ready",'
                    ' formats=("tex",))')
        self.assertEqual((self.d / 'assets/tables/ready.tex').read_text(encoding='utf-8'),
                         '\\begin{tabular}{l}x\\end{tabular}\n')

    @unittest.skipUnless(HAVE_R, 'needs R')
    def test_tables_match_the_r_helper(self):
        """同じ表なら、R の ov_table() と Python の ov_table() は同じ中身を書く。"""
        self.run_ok('ov_table([["term", "est", "n"], ["x & y", 0.5, 10], ["z_1", 1.25, 20]],'
                    ' "t", notes="Note: 5%")')
        r_dir = self.d / 'r'
        r_dir.mkdir()
        code = ('source("%s")\nSys.setenv(OCTAVO_TABLE_DIR = "%s")\n'
                'tab <- data.frame(term = c("x & y", "z_1"), est = c(0.5, 1.25), n = c(10L, 20L))\n'
                'ov_table(tab, "t", notes = "Note: 5%%")\n'
                % ((paths.templates_dir() / 'analysis/common/analysis/octavo.R').as_posix(),
                   r_dir.as_posix()))
        r = subprocess.run(['Rscript', '-e', code], capture_output=True, text=True,
                           encoding='utf-8', env={**os.environ, 'OCTAVO_ROOT': str(self.d)})
        self.assertEqual(r.returncode, 0, r.stderr)
        for ext in ('tex', 'typ', 'md'):
            py = (self.d / 'assets/tables' / f't.{ext}').read_text(encoding='utf-8').split('\n', 1)[1]
            rr = (r_dir / f't.{ext}').read_text(encoding='utf-8').split('\n', 1)[1]
            self.assertEqual(py.strip(), rr.strip(), ext)

    def test_palette_and_tint(self):
        self.run_ok('assert ov_palette(3) == ["#0072B2", "#E69F00", "#009E73"]\n'
                    'assert ov_palette(["grey"]) == ["#999999"]\n'
                    'assert ov_tint("#000000", 1) == "#FFFFFF"\n'
                    'assert ov_tint("#0072B2", 0) == "#0072B2"\n')
        r = run_helper(self.d, 'ov_palette(9)')
        self.assertNotEqual(r.returncode, 0)

    def test_the_helper_has_no_third_party_import_at_the_top(self):
        tree = ast.parse(HELPER_PY.read_text(encoding='utf-8'))
        top = {n.module.split('.')[0] if isinstance(n, ast.ImportFrom) else a.name.split('.')[0]
               for n in tree.body if isinstance(n, (ast.Import, ast.ImportFrom))
               for a in (n.names if isinstance(n, ast.Import) else [n])}
        self.assertLessEqual(top, set(sys.stdlib_module_names) | {'__future__'}
                             if hasattr(sys, 'stdlib_module_names') else top)


class PythonScaffold(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def test_a_python_analysis_brings_the_python_helper_not_the_r_one(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        scaffold.new(p / 'octavo.toml', 'analysis', 'model', quiet=True, engine='python')
        self.assertTrue((p / 'analysis/octavo_helper.py').is_file())
        self.assertFalse((p / 'analysis/octavo.R').exists())
        qmd = (p / 'analysis/model.qmd').read_text(encoding='utf-8')
        self.assertIn('```{python}', qmd)
        self.assertNotIn('```{r}', qmd)
        self.assertNotIn('@@', qmd)
        req = (p / 'requirements.txt').read_text(encoding='utf-8')
        for pkg in ('ipykernel', 'nbformat', 'nbclient', 'pyyaml'):
            self.assertIn(pkg, req.split())
        self.assertIn('<!-- octavo:section analysis-python -->',
                      (p / 'AGENTS.md').read_text(encoding='utf-8'))
        self.assertEqual(analysis.engine(p / 'analysis/model.qmd'), 'python')

    def test_r_and_python_can_live_in_one_project(self):
        p = self.d / 'p'
        scaffold.init(p, lang='ja', quiet=True)
        scaffold.new(p / 'octavo.toml', 'analysis', 'a', quiet=True)
        scaffold.new(p / 'octavo.toml', 'analysis', 'b', quiet=True, engine='python')
        self.assertTrue((p / 'analysis/octavo.R').is_file())
        self.assertTrue((p / 'analysis/octavo_helper.py').is_file())
        cfg = config.load(p / 'octavo.toml')
        self.assertEqual(analysis.engines(cfg), {'r', 'python'})

    def test_requirements_are_added_once_and_names_already_there_are_kept(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        (p / 'requirements.txt').write_text('pandas==2.3.1\n', encoding='utf-8')
        cfg = p / 'octavo.toml'
        scaffold.new(cfg, 'analysis', 'a', quiet=True, engine='python')
        scaffold.new(cfg, 'analysis', 'b', quiet=True, engine='python')
        lines = [ln for ln in (p / 'requirements.txt').read_text(encoding='utf-8').splitlines()
                 if ln.strip() and not ln.startswith('#')]
        self.assertEqual(sorted(lines), sorted(set(lines)))
        self.assertIn('pandas==2.3.1', lines)
        self.assertNotIn('pandas', lines)

    def test_the_examples_resolve_in_both_languages(self):
        for lang in ('ja', 'en'):
            p = self.d / lang
            scaffold.init(p, lang=lang, quiet=True, example=True,
                          parts={'analysis': 'analysis', 'paper': 'p'}, engine='python')
            qmd = (p / 'analysis/analysis.qmd').read_text(encoding='utf-8')
            self.assertIn('octavo:example', qmd)
            vals, _ = values.load(config.load(p / 'octavo.toml'))
            self.assertTrue({'n_obs', 'coef_x', 'p_x'} <= set(vals))

    def test_an_unknown_engine_is_refused(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        with contextlib_redirect():
            self.assertEqual(scaffold.new(p / 'octavo.toml', 'analysis', 'a',
                                          quiet=True, engine='julia'), 1)

    def test_engine_is_read_from_the_chunks(self):
        q = self.d / 'x.qmd'
        for text, want in (('```{r}\n1\n```\n', 'r'), ('```{python}\n1\n```\n', 'python'),
                           ('```{r}\n1\n```\n```{python}\n2\n```\n', 'r+python'),
                           ('---\njupyter: python3\n---\ntext\n', 'python'), ('text\n', 'r')):
            q.write_text(text, encoding='utf-8')
            self.assertEqual(analysis.engine(q), want, text)

    def test_env_is_pending_until_the_venv_exists_and_json_says_so(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        scaffold.new(p / 'octavo.toml', 'analysis', 'a', quiet=True, engine='python')
        cfg = config.load(p / 'octavo.toml')
        self.assertTrue(envsetup.pending(cfg))
        (p / '.venv').mkdir()
        self.assertFalse(envsetup.pending(cfg))       # Python だけなら renv は要らない
        scaffold.new(p / 'octavo.toml', 'analysis', 'b', quiet=True)   # R の .qmd
        self.assertTrue(envsetup.pending(config.load(p / 'octavo.toml')))

    def test_new_json_tells_the_extension_to_set_up_the_environment(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        from octavo import cli
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(['new', 'analysis', 'a', '--engine', 'python', '--json',
                      '-c', str(p / 'octavo.toml')])
        res = json.loads(out.getvalue().strip().splitlines()[-1])
        self.assertTrue(res['ok'])
        self.assertTrue(res['env_needed'])
        self.assertTrue(res['open'].endswith('a.qmd'))

    def test_a_python_only_project_does_not_ask_for_r(self):
        p = self.d / 'p'
        scaffold.init(p, lang='en', quiet=True)
        scaffold.new(p / 'octavo.toml', 'analysis', 'a', quiet=True, engine='python')
        cfg = config.load(p / 'octavo.toml')
        with unittest.mock.patch.object(envsetup, 'python_env', return_value=True), \
                unittest.mock.patch.object(envsetup, 'r_env', return_value=True) as r_env, \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(envsetup.run(cfg), 0)
        r_env.assert_not_called()


@unittest.skipUnless(HAVE_QUARTO and HAVE_UV, 'needs Quarto and uv')
class PythonAnalysisEndToEnd(unittest.TestCase):
    """**Python の .qmd を Quarto で実際に動かす**（`octavo env` で .venv を作るので、
    ネットワークも要る。つながらなければ飛ばす）。"""

    @classmethod
    def setUpClass(cls):
        cls.d = Path(tempfile.mkdtemp())
        p = cls.d / 'p'
        scaffold.init(p, lang='en', quiet=True, example=True,
                      parts={'analysis': 'analysis'}, engine='python')
        cls.cfg = config.load(p / 'octavo.toml')
        (Path(cls.cfg['values_dir']) / 'analysis.json').unlink()      # .qmd が書いたかを見る
        for ext in ('.pdf', '.png'):
            (Path(cls.cfg['figure_dir']) / f'trend{ext}').unlink()
        with contextlib.redirect_stdout(io.StringIO()):
            rc = envsetup.run(cls.cfg)
        if rc != 0:
            raise unittest.SkipTest('could not set up .venv (offline?)')
        cls.report = []
        cls.ran, cls.ok = analysis.run(cls.cfg, force=True, report=cls.report)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    def test_render_succeeded(self):
        self.assertTrue(self.ok, '\n'.join(self.report))

    def test_a_prose_edit_reaches_the_html_without_running_the_code(self):
        _trial_prose(self, self.cfg, '\n```{{python}}\nopen("{count}", "a").write("x\\n")\n```\n')

    def test_the_standalone_package_runs_without_the_helper(self):
        dest = self.d / 'standalone'
        _, got = _render_standalone(self.cfg, dest, analysis._env(self.cfg))
        self.assertEqual(got.returncode, 0, got.stderr)
        self.assertFalse((dest / 'analysis' / 'octavo_helper.py').exists())
        html = (dest / 'analysis' / 'analysis.html').read_text(encoding='utf-8')
        self.assertIn('n_obs: 1523', html)
        for ext in ('.pdf', '.png'):
            self.assertGreater((dest / 'assets' / 'figures' / f'trend{ext}').stat().st_size, 500)
        self.assertGreater((dest / 'assets' / 'tables' / 'summary.csv').stat().st_size, 5)

    def test_values_figure_and_table_were_written(self):
        vals, warn = values.load(self.cfg)
        self.assertEqual(warn, [])
        self.assertEqual(values.render(vals['n_obs'], '', self.cfg), '1,523')
        self.assertRegex(values.render(vals['coef_x'], '', self.cfg), r'^-?\d+\.\d{3}$')
        self.assertEqual(next(iter(values.session_info(self.cfg).values()))['engine'], 'Python')
        for ext in ('.pdf', '.png'):
            self.assertGreater((Path(self.cfg['figure_dir']) / f'trend{ext}').stat().st_size, 500)
        for ext in ('.tex', '.typ', '.md'):
            self.assertTrue((Path(self.cfg['table_dir']) / f'summary{ext}').is_file())


class Standalone(unittest.TestCase):
    """`bundle --replication --standalone` の書き換え（Quarto を使わない部分）。"""
    DIRS = {'values': 'assets/values', 'figures': 'assets/figures', 'tables': 'assets/tables'}

    @staticmethod
    def snippet(name):
        return (ROOT / 'templates' / 'replication' / 'standalone' / name).read_text(encoding='utf-8')

    def convert(self, code, lang='r', up=1):
        from octavo import standalone
        return standalone.convert(f'---\ntitle: t\n---\n\n```{{{lang}}}\n{code}\n```\n', self.DIRS, up, self.snippet)

    def test_the_plain_calls_are_replaced_and_the_helper_is_not_loaded(self):
        r = self.convert('source(if (file.exists("octavo.R")) "octavo.R" else file.path("analysis", "octavo.R"))\n'
                         'd <- read.csv(file.path(ov_root(), "data", "x.csv"))\n'
                         'ov_value("n_obs", nrow(d))\n'
                         'p <- ggplot(d) + geom_line()\n'
                         'ov_figure(p, "trend", width = 5)\n'
                         'ov_table(d, "summary", digits = 2)')
        self.assertEqual((r.left, r.keeps), ([], set()))
        self.assertNotRegex(r.text, r'\bov_|octavo')
        self.assertIn('file.path("..", "data", "x.csv")', r.text)
        self.assertIn('cat("n_obs:", format(nrow(d)), "\\n")', r.text)
        self.assertIn('ggplot2::ggsave(file.path("..", "assets", "figures", "trend.png"), plot = p, width = 5', r.text)
        self.assertIn('write.csv(d, file.path("..", "assets", "tables", "summary.csv"), row.names = FALSE)', r.text)
        self.assertIn('dir.create(file.path("..", "assets", "figures")', r.text)

    def test_what_it_cannot_be_sure_of_is_listed_and_keeps_the_helper(self):
        for code in ('ov_figure(p, paste0("fig", i))',            # 名前が変数
                     'for (i in 1:3) {\n  ov_value("x", i)\n}',     # ブロックの中
                     'x <- ov_value("a", 1)',                     # 式の一部
                     'd |>\n  ov_table("t")',                      # 前の行から続く
                     'ov_figure(mystery, "trend")',               # 図の種類が分からない
                     'ov_table(list(tex = "x"), "t")',            # 出来合いの表
                     'ov_device("a.pdf", "pdf", 1, 1, 1)'):       # 置き換える先がない
            with self.subTest(code):
                r = self.convert('source("octavo.R")\n' + code)
                self.assertTrue(r.left)
                self.assertEqual(r.keeps, {'r'})
                self.assertIn('source("octavo.R")', r.text)
                self.assertGreater(r.left[0].line, 0)

    def test_strings_and_comments_are_not_calls(self):
        r = self.convert('source("octavo.R")\nx <- "ov_value(1)"\ny <- 2  # see ov_table\nz <- oecd_gov_x')
        self.assertEqual((r.left, r.keeps), ([], set()))
        self.assertIn('x <- "ov_value(1)"', r.text)
        self.assertIn('y <- 2\n', r.text)
        self.assertIn('z <- oecd_gov_x', r.text)

    def test_a_comment_between_values_stays_out_of_the_call(self):
        r = self.convert('ov_values(\n  a = 1, # first\n  # the second\n  b = 2 # last\n)')
        self.assertEqual(r.left, [])
        self.assertIn('cat("a:", format(1), "\\n")', r.text)
        self.assertIn('# the second\ncat("b:", format(2), "\\n")', r.text)

    def test_a_figure_drawn_by_a_function(self):
        r = self.convert('f <- function() {\n  plot(1)\n}\nov_figure(f, "a", formats = "png")')
        self.assertEqual(r.left, [])
        self.assertIn('png(file.path("..", "assets", "figures", "a.png"), width = 6, height = 4, units = "in", res = 300)\nf()\ninvisible(dev.off())', r.text)

    def test_a_function_that_returns_a_ggplot(self):
        r = self.convert('g <- function(x) {\n  ggplot(x) + geom_line()\n}\nov_figure(g(1), "a")')
        self.assertEqual(r.left, [])
        self.assertIn('plot = g(1)', r.text)

    def test_python(self):
        r = self.convert('import os, sys\nroot = os.environ.get("OCTAVO_ROOT")\n'
                         'sys.path.insert(0, os.path.join(root, "analysis") if root else ".")\n'
                         'from octavo_helper import *\nov_style()\n'
                         'fig, ax = plt.subplots()\nov_value("n", len(d), fmt=".2f")\n'
                         'ov_figure(fig, "trend", formats=("png",))\nov_table(df, "s")\n'
                         'p = ov_pval(0.5)\nd = ov_root() / "data"', lang='python')
        self.assertEqual((r.left, r.keeps), ([], set()))
        self.assertNotRegex(r.text, r'\bov_|octavo|OCTAVO|import os')
        self.assertIn('print("n:", format(len(d), ".2f"))', r.text)
        self.assertIn('fig.savefig(Path("..") / "assets" / "figures" / "trend.png", dpi=300, format="png")', r.text)
        self.assertIn('pd.DataFrame(df).to_csv(Path("..") / "assets" / "tables" / "s.csv", index=False)', r.text)
        self.assertIn('from pathlib import Path', r.text)
        self.assertIn('import pandas as pd', r.text)
        self.assertIn('def format_p(', r.text)
        self.assertIn('def setup_fonts(', r.text)

    def test_the_path_follows_the_depth_of_the_qmd(self):
        self.assertIn('file.path("../..", "data")', self.convert('x <- file.path(ov_root(), "data")', up=2).text)

    def test_octavo_marks_leave_the_prose_and_the_front_matter(self):
        from octavo import standalone
        r = standalone.convert('---\ntitle: t\noctavo:\n  manual: true\nlang: ja\n---\n\n'
                               '<!-- octavo:example x -->\n\nBody <!-- keep -->\n\n'
                               '```{r}\nx <- 1\n```\n', self.DIRS, 1, self.snippet)
        self.assertEqual(r.text.count('octavo'), 0)
        self.assertIn('lang: ja', r.text)
        self.assertIn('<!-- keep -->', r.text)

    def test_inline_code_is_listed(self):
        from octavo import standalone
        r = standalone.convert('Value `r ov_pval(p)` here.\n\n```{r}\nsource("octavo.R")\n```\n',
                               self.DIRS, 1, self.snippet)
        self.assertEqual(r.keeps, {'r'})
        self.assertEqual(r.left[0].line, 1)

    def test_the_colours_match_both_helpers(self):
        from octavo import standalone
        base = ROOT / 'templates' / 'analysis'
        py = (base / 'python' / 'analysis' / 'octavo_helper.py').read_text(encoding='utf-8')
        r = (base / 'common' / 'analysis' / 'octavo.R').read_text(encoding='utf-8')
        for name, colour in standalone.CUD.items():
            self.assertIn(f"'{name}': '{colour}'", py)
            self.assertIn(f'{name} = "{colour}"', r)
        self.assertIn(repr(standalone.ORDER), py)

    def test_format_p_and_tint_agree_with_the_python_helper(self):
        sys.path.insert(0, str(ROOT / 'templates' / 'analysis' / 'python' / 'analysis'))
        try:
            import octavo_helper as helper
        finally:
            sys.path.pop(0)
        scope: dict = {}
        exec(self.snippet('format_p.py') + self.snippet('tint.py'), scope)
        for p in (0.5, 0.0004, 0.042, float('nan')):
            self.assertEqual(scope['format_p'](p), helper.ov_pval(p))
        self.assertEqual(scope['tint']('#0072B2', 0.3), helper.ov_tint('#0072B2', 0.3))

    def test_the_project_is_not_touched_and_the_package_has_no_helper(self):
        with tempfile.TemporaryDirectory() as d:
            make_project(Path(d) / 'p')
            cfg = config.load(Path(d) / 'p' / 'octavo.toml')
            before = (cfg.root / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8')
            res = bundle.replication(cfg, Path(d) / 'out', standalone=True)
            self.assertEqual((cfg.root / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8'), before)
            self.assertTrue((cfg.root / 'analysis' / 'octavo.R').is_file())
            out = Path(d) / 'out'
            self.assertFalse((out / 'analysis' / 'octavo.R').exists())
            self.assertFalse((out / 'octavo.toml').exists())
            self.assertNotRegex((out / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8'), r'\bov_|octavo')
            self.assertNotIn('octavo', (out / 'README.md').read_text(encoding='utf-8').lower())
            self.assertTrue(all(p.is_file() for p in res.files))

    def test_a_script_that_uses_the_helper_keeps_it(self):
        with tempfile.TemporaryDirectory() as d:
            make_project(Path(d) / 'p')
            cfg = config.load(Path(d) / 'p' / 'octavo.toml')
            (cfg.root / 'analysis' / 'more.R').write_text('ov_value("a", 1)\n', encoding='utf-8')
            bundle.replication(cfg, Path(d) / 'out', standalone=True)
            self.assertTrue((Path(d) / 'out' / 'analysis' / 'octavo.R').is_file())
            self.assertTrue((Path(d) / 'out' / 'octavo.toml').is_file())

    def test_standalone_needs_replication(self):
        with tempfile.TemporaryDirectory() as d:
            make_project(Path(d) / 'p')
            with self.assertRaises(SystemExit):
                bundle.run(config.load(Path(d) / 'p' / 'octavo.toml'), standalone=True)


def _render_standalone(cfg, dest, env=None):
    """再現用パッケージを --standalone で作り、Octavo の環境変数なしで .qmd を実行する。"""
    res = bundle.replication(cfg, dest, standalone=True)
    for p in sorted((dest / 'assets').rglob('*')):
        if p.is_file():
            p.unlink()
    clean = {k: v for k, v in (env or os.environ).items() if not k.startswith('OCTAVO_')}
    got = subprocess.run([shutil.which('quarto'), 'render', str(dest / 'analysis' / 'analysis.qmd')],
                         env=clean, capture_output=True, text=True, encoding='utf-8')
    return res, got


class ExtensionProjectForm(unittest.TestCase):
    """新しいプロジェクトの画面・同梱する拡張機能・サイドバーの空の状態。"""
    EXT = ROOT / 'vscode-extension'

    def manifest(self) -> dict:
        return json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))

    def test_the_companion_extensions_are_bundled_as_a_pack(self):
        pack = self.manifest()['extensionPack']
        # Quarto の拡張は入れない（.qmd の色分けと塊の実行は Octavo がする。利用者の同意のうえで外した）
        self.assertEqual(sorted(p.lower() for p in pack), ['ms-python.python', 'reditorsupport.r'])
        # Typst の拡張（tinymist）は入れない（利用者の指示）
        self.assertFalse([p for p in pack if 'tinymist' in p.lower() or 'typst' in p.lower()])
        # 必須の依存にはしない（外したい人が外せる）
        self.assertNotIn('extensionDependencies', self.manifest())

    def test_an_empty_sidebar_offers_a_new_project(self):
        welcome = self.manifest()['contributes']['viewsWelcome']
        self.assertTrue(any('octavo.init' in json.dumps(w) or w['contents'].startswith('%')
                            for w in welcome))
        nls = json.loads((self.EXT / 'package.nls.json').read_text(encoding='utf-8'))
        self.assertIn('command:octavo.init', nls['view.project.welcome'])
        for w in welcome:
            key = w['contents'].strip('%')
            self.assertIn(key, nls)
            self.assertIn(key, json.loads((self.EXT / 'package.nls.ja.json')
                                          .read_text(encoding='utf-8')))
        self.assertIn('return [];', (self.EXT / 'src/sidebar.ts').read_text(encoding='utf-8'))

    def test_every_id_the_form_script_uses_is_in_the_page(self):
        js = (self.EXT / 'media/project.js').read_text(encoding='utf-8')
        ts = (self.EXT / 'src/projectForm.ts').read_text(encoding='utf-8')
        for i in set(re.findall(r"\$\('([A-Za-z-]+)'\)", js)):
            if i.endswith('-'):
                continue
            self.assertRegex(ts, r'id="%s"' % re.escape(i), i)
        for p in ('analysis', 'paper', 'slides', 'lecture'):
            for pre in ('use-', 'name-', 'part-'):
                self.assertIn(f'id="{pre}${{id}}"', ts)
            self.assertIn(f"part('{p}'", ts)

    def test_the_form_builds_a_command_the_cli_accepts(self):
        """画面が組む引数（init <名前> --lang … --with … --engine python --example）を CLI が受ける。"""
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        with contextlib.redirect_stdout(io.StringIO()):
            rc = cli.main(['init', str(d / 'x'), '--lang', 'en', '--with',
                           'analysis=model,paper,slides=talk', '--engine', 'python', '--example'])
        self.assertEqual(rc, 0)
        self.assertTrue((d / 'x/analysis/model.qmd').is_file())
        self.assertTrue((d / 'x/analysis/octavo_helper.py').is_file())
        self.assertTrue((d / 'x/docs/talk/talk.md').is_file())
        ts = (self.EXT / 'src/projectForm.ts').read_text(encoding='utf-8')
        for flag in ("'--lang'", "'--with'", "'--engine'", "'--example'"):
            self.assertIn(flag, ts)

    def test_every_id_the_preview_script_uses_is_in_its_page(self):
        js = (self.EXT / 'media/preview.js').read_text(encoding='utf-8')
        ts = (self.EXT / 'src/preview.ts').read_text(encoding='utf-8')
        for i in set(re.findall(r"getElementById\('([A-Za-z-]+)'\)", js)):
            self.assertRegex(ts, r'id="%s"' % re.escape(i), i)

    def test_following_the_cursor_and_the_qmd_preview_are_settings_that_can_be_turned_off(self):
        props = self.manifest()['contributes']['configuration']['properties']
        nls = json.loads((self.EXT / 'package.nls.json').read_text(encoding='utf-8'))
        ja = json.loads((self.EXT / 'package.nls.ja.json').read_text(encoding='utf-8'))
        for key in ('octavo.previewFollowCursor', 'octavo.qmdPreview'):
            self.assertIs(props[key]['default'], True)
            name = props[key]['description'].strip('%')
            self.assertIn(name, nls)
            self.assertIn(name, ja)
        # プレビュー側だけを自分でスクロールできる（スクロールそのものは奪わない）: スクロールを
        # 見るのは近くのページを描くためだけで、passive、追従の切り替えはしない
        js = (self.EXT / 'media/preview.js').read_text(encoding='utf-8')
        for m in re.finditer(r"addEventListener\('scroll',(.*?)\}, \{ passive: true \}\);", js, re.S):
            self.assertNotRegex(m.group(1), r'(?i)follow')
        self.assertEqual(js.count("addEventListener('scroll'"),
                         len(re.findall(r"addEventListener\('scroll',.*?\}, \{ passive: true \}\);", js, re.S)))
        # .qmd を保存で組み直すのは設定がオンのときだけで、判断は CLI に任せる
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIs(props['octavo.qmdPreviewOnSave']['default'], False)
        self.assertIn("get<boolean>('qmdPreviewOnSave', false)", q)
        self.assertIn('renderProse(', q)
        self.assertNotIn('quarto render', q)

    def test_the_qmd_view_steps_aside_for_quarto_preview(self):
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIn('quarto\\.previewView', q)     # その画面の viewType
        self.assertIn('quartoPreviewShown()', q)
        # ターミナルは見ない: 画面が見えないまま残ると、どちらのプレビューも見られなくなる
        self.assertNotIn('vscode.window.terminals', q)
        self.assertNotIn('onDidOpenTerminal', q)

    def test_the_qmd_view_can_always_be_brought_back(self):
        """手で閉じたあとも、タイトルバーのボタンで出せる。HTML がなければ案内を出す
        （何も出さずに終わる経路を作らない）。"""
        manifest = self.manifest()
        self.assertIn('octavo.showQmdHtml',
                      [c['command'] for c in manifest['contributes']['commands']])
        self.assertIn('octavo.showQmdHtml',
                      [m['command'] for m in manifest['contributes']['menus']['editor/title']])
        ext = (self.EXT / 'src/extension.ts').read_text(encoding='utf-8')
        self.assertIn("registerCommand('octavo.showQmdHtml'", ext)
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        show = q[q.index('private async show('):q.index('private disposing')]
        self.assertIn('this.notRendered(name)', show)
        self.assertNotIn('!this.panel) {\n            return', show)

    def test_the_missing_references_warning_can_be_acted_on(self):
        """ステータスバーの「文献が不足」は、押すと対処の一覧が出る（押してもビルドが走るだけに戻さない）。
        文献がそろっているときの押した動きはビルドのまま。"""
        ext = (self.EXT / 'src/extension.ts').read_text(encoding='utf-8')
        update = ext[ext.index('const updateStatusBar'):ext.index('context.subscriptions.push(\n        output')]
        self.assertIn("statusBar.command = 'octavo.build'", update)
        warn = update[update.index('report.missing.length > 0'):update.index('} else {')]
        self.assertIn("statusBar.command = 'octavo.fixMissingReferences'", warn)
        self.assertIn("registerCommand('octavo.fixMissingReferences'", ext)
        self.assertIn('octavo.fixMissingReferences',
                      [c['command'] for c in self.manifest()['contributes']['commands']])
        cit = (self.EXT / 'src/citations.ts').read_text(encoding='utf-8')
        fix = cit[cit.index('export async function fixMissingReferences'):cit.index('export async function insertCitationCommand')]
        for action in ("'octavo.bibPull'", "'octavo.bibTidy'", 'goToCitation('):
            self.assertIn(action, fix)

    def test_the_qmd_view_handles_page_links_vscode_does_not(self):
        """VS Code は href と a.hash が同じリンクだけをページ内リンクとして扱う。日本語の id では
        a.hash がパーセントエンコードされて一致しないので、ページのスクリプトが受ける。
        VS Code の処理は window で動くので、document で止めれば二重にならない。"""
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        page = q[q.index('const PAGE_SCRIPT'):q.index('export function withPreviewScript')]
        self.assertIn("document.addEventListener('click'", page)
        self.assertIn('h===a.hash', page)
        self.assertIn('decodeURIComponent', page)
        self.assertIn('e.stopPropagation()', page)

    def test_venv_activation_is_only_turned_off_for_r_projects_and_never_over_the_user(self):
        v = (self.EXT / 'src/venvActivation.ts').read_text(encoding='utf-8')
        for must in ("'.venv'", "'octavo.R'", 'ConfigurationTarget.WorkspaceFolder',
                     'globalValue', 'workspaceFolderValue', "vscode.l10n.t('Undo')"):
            self.assertIn(must, v)

    def test_adding_a_python_analysis_passes_the_engine_and_runs_the_env(self):
        ts = (self.EXT / 'src/scaffold.ts').read_text(encoding='utf-8')
        self.assertIn("flags.push('--engine', 'python')", ts)
        self.assertIn('report.env_needed', ts)


class DropReferences(unittest.TestCase):
    """参考文献節は「置き場所の印」だけを落とし、本文を消さない。"""

    def test_the_last_section_of_a_paper_is_dropped(self):
        src = '## Intro\n\nText.\n\n## References\n\n(dropped)\n'
        self.assertEqual(md.drop_references(src), '## Intro\n\nText.\n\n')

    def test_a_reading_list_inside_lecture_notes_keeps_the_rest(self):
        src = ('# S1\n\n### Slide\n\nA.\n\n### 参考文献\n\n- 山田 (2020)\n\n'
               '# S2\n\n### Slide B\n\nB.\n')
        out = md.drop_references(src)
        self.assertIn('# S2', out)
        self.assertIn('山田 (2020)', out)             # 読書案内は本文
        self.assertEqual([k for k, _ in md.section_keys(src)], ['01', '02'])

    def test_a_reading_list_in_the_last_session_is_kept(self):
        src = '# S1\n\n### Slide\n\nA.\n\n### 参考文献\n\n- 山田 (2020)\n'
        self.assertIn('山田 (2020)', md.drop_references(src))

    def test_a_placeholder_before_an_appendix_goes_but_the_appendix_stays(self):
        src = ('## Intro\n\nText.\n\n## References\n\n'
               '(This section is dropped at conversion time.)\n\n'
               '# Extra {.appendix}\n\n## Part {#sec-part}\n\nMore.\n')
        out = md.drop_references(src)
        self.assertNotIn('References', out)
        self.assertNotIn('dropped at conversion', out)
        self.assertIn('## Part {#sec-part}', out)
        self.assertEqual(out.count('\n'), src.count('\n'))   # 行の数は保つ

    def test_a_heading_inside_a_code_fence_is_not_a_section(self):
        src = '## Intro\n\n```\n## References\n```\n\nText after.\n'
        self.assertEqual(md.drop_references(src), src)


class AgentInstructions(unittest.TestCase):
    """プロジェクトの約束事は AGENTS.md（どの AI も読む）。CLAUDE.md はそれを指すだけ。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def test_agents_md_is_the_source_and_claude_md_points_at_it(self):
        for lang in ('ja', 'en'):
            p = self.d / lang
            scaffold.init(p, lang=lang, quiet=True)
            scaffold.new(p / 'octavo.toml', 'paper', 'p', quiet=True)
            self.assertIn('octavo:section common', (p / 'AGENTS.md').read_text(encoding='utf-8'))
            self.assertIn('octavo:section paper', (p / 'AGENTS.md').read_text(encoding='utf-8'))
            stub = (p / 'CLAUDE.md').read_text(encoding='utf-8')
            self.assertEqual(stub.splitlines()[0], '@AGENTS.md')
            self.assertNotIn('octavo:section', stub)            # 節は AGENTS.md だけに入る

    def test_with_agents_md_deleted_nothing_is_appended_to_the_one_line_claude_md(self):
        p = self.d / 'gone'
        scaffold.init(p, lang='en', quiet=True)
        stub = (p / 'CLAUDE.md').read_text(encoding='utf-8')
        (p / 'AGENTS.md').unlink()
        scaffold.new(p / 'octavo.toml', 'paper', 'p', quiet=True)
        self.assertEqual((p / 'CLAUDE.md').read_text(encoding='utf-8'), stub)
        self.assertFalse((p / 'AGENTS.md').exists())
        moved, _ = scaffold.migrate_instructions(p, dry_run=True)
        self.assertFalse(moved)

    def test_a_project_from_before_still_gets_its_sections_in_claude_md(self):
        p = self.d / 'old'
        scaffold.init(p, lang='en', quiet=True)
        (p / 'AGENTS.md').unlink()
        (p / 'CLAUDE.md').write_text('# My rules\n\n<!-- octavo:section common -->\nold\n',
                                     encoding='utf-8')
        scaffold.new(p / 'octavo.toml', 'slides', 's', quiet=True)
        self.assertFalse((p / 'AGENTS.md').exists())
        self.assertIn('octavo:section slides', (p / 'CLAUDE.md').read_text(encoding='utf-8'))

    def test_migrate_moves_the_rules_without_changing_them(self):
        """一時的な移行（この test ごと次の版で消す）。"""
        p = self.d / 'old'
        scaffold.init(p, lang='en', quiet=True)
        text = '# My rules\n\nmine, edited by hand\n'
        (p / 'AGENTS.md').unlink()
        (p / 'CLAUDE.md').write_text(text, encoding='utf-8')
        from octavo import cli
        with contextlib.redirect_stdout(io.StringIO()):
            cli.main(['migrate', '--dry-run', '-c', str(p / 'octavo.toml')])
        self.assertFalse((p / 'AGENTS.md').exists())                 # 試しただけ
        with contextlib.redirect_stdout(io.StringIO()):
            cli.main(['migrate', '-c', str(p / 'octavo.toml')])
        self.assertEqual((p / 'AGENTS.md').read_text(encoding='utf-8'), text)
        self.assertEqual((p / 'CLAUDE.md').read_text(encoding='utf-8').splitlines()[0], '@AGENTS.md')
        # 2回目は何もしない（AGENTS.md を上書きしない）
        (p / 'AGENTS.md').write_text('edited again\n', encoding='utf-8')
        with contextlib.redirect_stdout(io.StringIO()):
            cli.main(['migrate', '-c', str(p / 'octavo.toml')])
        self.assertEqual((p / 'AGENTS.md').read_text(encoding='utf-8'), 'edited again\n')

    def test_the_sections_are_not_named_after_one_assistant(self):
        for lang in ('ja', 'en'):
            for f in (paths.templates_dir() / 'claude' / lang).glob('*.md'):
                if f.name == 'stub.md':
                    continue
                self.assertNotIn('Claude', f.read_text(encoding='utf-8'), f)


class SlideBreaksAndChecks(unittest.TestCase):
    """講義ノートで見つかったもの: 見出しの下の `- `、`#` の下の `\\newslide`、検査の空振り。"""

    def test_a_dash_under_a_heading_is_not_its_underline(self):
        src = '### 官吏との対比\n- \n\n### みなし公務員\n- \n'
        out = md.keep_atx_headings(src)
        self.assertEqual(out, '### 官吏との対比\n\n- \n\n### みなし公務員\n\n- \n')
        self.assertEqual(md.keep_atx_headings('```\n# x\n-\n```'), '```\n# x\n-\n```')
        if HAVE_PANDOC:
            r = subprocess.run(['pandoc', '-f', 'markdown', '-t', 'typst'], input=out,
                               capture_output=True, text=True, encoding='utf-8')
            self.assertIn('=== みなし公務員', r.stdout)
            self.assertNotIn('\\#', r.stdout)

    def test_newslide_continues_a_shallower_heading(self):
        src = '# リアクションペーパー等\n- いち\n\\newslide\n- に\n\n## 節\n\n### 本題\n- さん\n'
        out = md.slide_marks(src, True, 'ja', level=3)
        self.assertIn('### リアクションペーパー等（続き） {.unnumbered}', out)

    def test_newslide_with_no_title_to_continue_is_untitled(self):
        out = md.slide_marks('- いち\n\\newslide\n- に\n', True, 'ja', level=3)
        self.assertIn('octavo-untitled-slide', out)
        self.assertNotIn('（続き）', out)

    def test_newslide_leaves_a_break_in_other_outputs(self):
        out = md.slide_marks('前\n\\newslide{題}\n::: {.x}\n中\n:::\n', False, 'ja')
        self.assertEqual(out, '前\n\n::: {.x}\n中\n:::\n')

    def test_output_names_are_known_to_the_check(self):
        src = '::: {.pdf-only}\nプリント\n:::\n\n[行]{.word-only} [行]{.script-only}\n'
        self.assertEqual(lint.div_problems(src), [])

    def test_a_block_right_after_a_one_line_mark_is_read(self):
        for mark in ('\\newslide{講義の進め方}', '\\newslide', '\\newpage',
                     '\\session{第1回} {#w1}'):
            src = f'{mark}\n::: {{.slides-only}}\n- だけ\n:::\n'
            self.assertEqual(lint.div_problems(src), [], mark)

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_slide_that_runs_over_is_reported(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d, docs=(), analysis=False, legacy=False)
            (d / 'docs' / 'talk').mkdir(parents=True)
            items = '\n'.join(f'- 項目 {i}' for i in range(30))
            (d / 'docs' / 'talk' / 'talk.md').write_text(
                f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 短い\n\n- 一つ\n\n'
                f'## 長い\n\n{items}\n', encoding='utf-8')
            cfg = config.load(d / 'octavo.toml')
            res = build.build_one(cfg, cfg.document('talk'), 'typst-slides',
                                  citations=False, offline=True, do_compile=True)
            text = '\n'.join(res.report)
            self.assertIn('長い（続き）', text)
            self.assertNotIn('短い', text)
            typ = (d / 'build' / 'slides' / 'talk.typ').read_text(encoding='utf-8')
            self.assertIn('[長い（続き）]', typ)
            self.assertNotIn('octavo-at', typ)              # 測るための目印は残さない
            from octavo.backends import typst_slides
            # 一時フォルダーはリンク越しのことがある（macOS の /var）ので、解決してから渡す
            self.assertEqual(typst_slides.overflowing_slides(
                (d / 'build' / 'slides' / 'talk.typ').resolve(), str(d.resolve())), [])
        finally:
            shutil.rmtree(d, ignore_errors=True)


class ContinuationSlides(unittest.TestCase):
    """入りきらない1枚を「題（続き）」に分ける: 入れ子の項目がページをまたいでも二重にしない。"""

    def test_no_cut_inside_the_reference_list(self):
        # pandoc は `(` だけをエスケープする（`\\(Un)principled`）。対の `)` で閉じたと数えると、
        # 参考文献の箱の中に「（続き）」の見出しを入れてしまい、Typst が組めなくなっていた
        from octavo.backends import typst_slides
        lines = ['=== References', '<bibliography>', '#block[', '#block[',
                 'Schuster. 2020. “\\(Un)principled Principals.”', '', '] <ref-a>',
                 '#block[', 'Tanabe. 1993.', '] <ref-b>', '] <refs>', '', '=== Next', '- one']
        groups = typst_slides.slide_groups(lines, 3, 0)
        self.assertEqual([(i, heads) for i, _, heads in groups], [(0, [2]), (12, [13])])

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_a_nested_item_running_over_moves_whole(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d, docs=(), analysis=False, legacy=False)
            (d / 'docs' / 'talk').mkdir(parents=True)
            items = '\n'.join(f'- 項目 {i}\n  - 入れ子 {i}' for i in range(9))
            case = '事例の本文。' * 25
            (d / 'docs' / 'talk' / 'talk.md').write_text(
                f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 長い\n\n'
                f'::: {{.case #case-x title="題"}}\n{case}\n:::\n\n{items}\n\n## 次\n\n- 一つ\n',
                encoding='utf-8')
            cfg = config.load(d / 'octavo.toml')
            res = build.build_one(cfg, cfg.document('talk'), 'typst-slides',
                                  citations=False, offline=True, do_compile=True)
            self.assertTrue(res.ok, '\n'.join(res.report))
            typ = (d / 'build' / 'slides' / 'talk.typ').read_text(encoding='utf-8')
            from octavo.backends import typst_slides
            self.assertEqual(typst_slides.overflowing_slides(
                (d / 'build' / 'slides' / 'talk.typ').resolve(), str(d.resolve())), [])
            # 続きの1枚どうしのあいだには、項目が2つ以上ある（1つだけの続きを作らない）
            parts = typ.split('[長い（続き）]')
            self.assertGreaterEqual(len(parts), 2)
            for part in parts[1:-1]:
                self.assertGreaterEqual(part.count('\n- 項目'), 2, part[:200])
        finally:
            shutil.rmtree(d, ignore_errors=True)


@unittest.skipUnless(HAVE_PANDOC and shutil.which('lualatex') and shutil.which('latexmk'),
                     'pandoc・LuaLaTeX・latexmk が要る（公開の CI には TeX がない）')
class LaTeXCompiles(unittest.TestCase):
    """LaTeX の出力が実際に組める（論文・プリント・Beamer）。TeX を入れて初めて組んだとき、3つとも止まっていた。"""

    def test_paper_handout_and_beamer_typeset(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        for lang in ('ja', 'en'):
            root = make_project(d / lang, docs=(('paper', 'paper'), ('lecture', 'notes'), ('slides', 'talk')),
                                lang=lang)
            cfg = config.load(root / 'octavo.toml')
            for name, to in (('notes', 'latex'), ('talk', 'beamer')):
                r = build.build_one(cfg, cfg.document(name), to, citations=True, offline=True,
                                    do_compile=True)
                self.assertTrue(r.ok and r.compiled and Path(r.compiled).is_file(),
                                f'{lang} {name}: ' + '\n'.join(r.report[-8:]))
            # 論文は main.tex（手で持つ体裁）。--compile は組まないので latexmk を自分で
            paper = cfg.document('paper')
            main = Path(paper.src).parent / 'main.tex'
            if not main.is_file():
                main.write_text((ROOT / 'templates' / 'paper' / lang / 'main.tex').read_text(encoding='utf-8'),
                                encoding='utf-8')
            r = build.build_one(cfg, paper, 'latex', citations=True, offline=True)
            self.assertTrue(r.ok, '\n'.join(r.report))
            out = cfg.out_dir('latex', paper)
            run = subprocess.run(['latexmk', '-lualatex', '-interaction=nonstopmode', '-halt-on-error',
                                  'main.tex'], cwd=str(out), capture_output=True, text=True,
                                 encoding='utf-8', errors='replace')
            log = (out / 'main.log').read_text(encoding='utf-8', errors='replace') \
                if (out / 'main.log').is_file() else run.stdout
            self.assertTrue((out / 'main.pdf').is_file(),
                            f'{lang} paper: ' + '\n'.join(l for l in log.split('\n') if l.startswith('!'))[:800])


class ChunkedPandoc(unittest.TestCase):
    """プレビューの常駐は、直した区切りだけ pandoc に通す（octavo/chunks.py）。出力は全体を通したときと同じ。"""

    def test_split_refuses_what_a_part_cannot_say_alone(self):
        from octavo import chunks
        ok = '---\ntitle: T\n---\n\n# A\n\ntext[^1]\n\n[^1]: note\n\n# B\n\nmore\n'
        head, parts = chunks.split(ok)
        self.assertEqual(len(parts), 2)
        self.assertTrue(head.startswith('---'))
        # 脚注の定義が別の区切り、リンクの定義、setext の見出し、番号付きの例
        for bad in ('# A\n\ntext[^1]\n\n# B\n\n[^1]: note\n',
                    '# A\n\n[x][y]\n\n# B\n\n[y]: http://example.org\n',
                    '# A\n\nTitle\n=====\n\n# B\n',
                    '# A\n\n(@) one\n\n# B\n'):
            self.assertIsNone(chunks.split(bad), bad)
        self.assertIsNone(chunks.split('# only one\n\ntext\n'))
        # コードの中・div の中の見出しでは区切らない
        _, parts = chunks.split('# A\n\n```\n# not\n```\n\n::: {.x}\n# inner\n:::\n\n# B\n')
        self.assertEqual(len(parts), 2)
        self.assertFalse(chunks.usable(['-f', 'markdown', '-t', 'latex']))
        self.assertFalse(chunks.usable(['-t', 'typst', '--lua-filter', 'other.lua']))
        self.assertTrue(chunks.usable(['-t', 'typst', '--lua-filter', '/x/citecache.lua']))

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_one_part_again_gives_the_whole_output(self):
        from octavo import chunks
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        store = d / 'store.json'
        args = ['-f', 'markdown', '-t', 'typst', '--wrap=preserve']
        md = ('---\ntitle: T\n---\n\n# Intro\n\n## Same\n\n- a\n\n# Body\n\n## Same\n\n'
              'See [Same] and a note.[^n]\n\n[^n]: The note.\n\n# End\n\n## Same\n\n- z\n')
        calls = []
        real = pandocrun.run

        def spy(text, a, **k):
            calls.append(text)
            return real(text, a, **k)
        norm = lambda s: re.sub(r'\n{2,}', '\n\n', s).strip()
        with unittest.mock.patch.object(chunks.pandocrun, 'run', spy):
            first = chunks.run(md, args, d, store, d / 'fill.lua')
            self.assertEqual(norm(first), norm(real(md, args)))
            edited = md.replace('- z', '- z and more')
            calls.clear()
            got = chunks.run(edited, args, d, store, d / 'fill.lua')
        self.assertEqual(len(calls), 1)
        self.assertNotIn('See [Same]', calls[0])          # 直した区切りだけ（ほかは見出しだけ）
        self.assertEqual(norm(got), norm(real(edited, args)))   # 見出しの名前（same-2）も同じ
        self.assertIn('same-2', got)

    def test_bib_is_read_again_only_when_it_changes(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        f = d / 'a.bib'
        f.write_text('@book{k1, title={One}, year={2001}}\n', encoding='utf-8')
        a = bib.parse(f)
        a['k1']['title'] = 'changed by a caller'
        with unittest.mock.patch.object(bib, '_parse', side_effect=AssertionError('read again')):
            self.assertEqual(bib.parse(f)['k1']['title'], 'One')
        f.write_text('@book{k2, title={Two}, year={2002}}\n', encoding='utf-8')
        os.utime(f, ns=(1, 10 ** 18))
        self.assertEqual(list(bib.parse(f)), ['k2'])


class CitationCache(unittest.TestCase):
    """引用の処理の結果を使い回す（citecache.lua）: 前と同じ引用なら citeproc を走らせず、出力は同じ。"""

    def setUp(self):
        if not (HAVE_PANDOC and pandocrun.at_least(3, 1)):
            self.skipTest('pandoc 3.1 以上が要る')
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def check(self, lang):
        from octavo import mdconvert
        root = make_project(self.d / lang, docs=(('paper', 'paper'),), lang=lang)
        cfg = config.load(root / 'octavo.toml')
        # 論文（書誌の置き場所を Octavo が書く）と、そうでないデッキ（pandoc が書誌を足す）
        with unittest.mock.patch.object(mdconvert, 'cite_binary', return_value=None):
            for name, to, file in (('paper', 'typst', 'body.typ'), ('paper', 'typst-slides', 'paper.typ')):
                doc = cfg.document(name)
                out = cfg.out_dir(to, doc)

                def typ():
                    r = build.build_one(cfg, doc, to, citations=True, offline=True)
                    self.assertTrue(r.ok, '\n'.join(r.report))
                    return (out / file).read_text(encoding='utf-8')

                first = typ()
                caches = list(out.glob('.*.octavo-cites.json'))
                self.assertEqual(len(caches), 1, name)
                self.assertNotIn('octavo-cite', first)
                self.assertEqual(typ(), first, name)              # 前の結果を使っても同じ
                # 使ったことを確かめる: ファイルの中の書誌を書き換えると、それが出る
                cached = json.loads(caches[0].read_text(encoding='utf-8'))
                text = json.dumps(cached, ensure_ascii=False)
                self.assertIn('2020', text)
                caches[0].write_text(text.replace('2020', '2999'), encoding='utf-8')
                # 本文を Rust の octavo で変換したときは、pandoc に通した引用もそのまま取ってある
                for kept in out.glob('.*.octavo-md2typst.json'):
                    kept.write_text(kept.read_text(encoding='utf-8').replace('2020', '2999'),
                                    encoding='utf-8')
                self.assertIn('2999', typ())
                # 引用が変われば使わない
                src = doc.src
                body = src.read_text(encoding='utf-8')
                i = body.rindex('@tanaka2019') + len('@tanaka2019')   # 本文の引用（見本の注釈の中ではない）
                src.write_text(body[:i] + ', p. 77' + body[i:], encoding='utf-8')
                changed = typ()
                self.assertIn('77', changed)
                self.assertNotIn('2999', changed)
                caches[0].unlink()
                self.assertEqual(typ(), changed)                   # いちから組んだものと同じ

    def test_japanese_documents(self):
        self.check('ja')

    def test_english_documents(self):
        self.check('en')


class PreviewServer(unittest.TestCase):
    """octavo preview-server: 頼まれたら組んで PDF を返す。直したあとも、組み直した PDF を返す。"""

    def test_sources_are_written_whole_and_only_when_changed(self):
        # typst watch は書き込みを見て組み直す: 同じ中身なら書かない、書くときは1回で置き換える
        from octavo import build
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = d / 'a.typ'
        self.assertTrue(build.put_text(p, 'one'))
        stamp, inode = build.LAST_WRITE, p.stat().st_ino
        self.assertFalse(build.put_text(p, 'one'))
        self.assertEqual(build.LAST_WRITE, stamp)
        self.assertTrue(build.put_text(p, 'two'))
        self.assertEqual(p.read_text(encoding='utf-8'), 'two')
        self.assertGreater(build.LAST_WRITE, stamp)
        if os.name != 'nt':
            self.assertNotEqual(p.stat().st_ino, inode)      # 置き換えた（書き足していない）
        self.assertEqual(sorted(x.name for x in d.iterdir()), ['a.typ'])

    def test_a_typst_command_becomes_a_request(self):
        from octavo import preview_server
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        out = d / 'build' / 'pdf'
        out.mkdir(parents=True)
        req = preview_server.typst_request(
            ['typst', 'compile', '--root', '../..', '--input', 'octavo-part=appendix', 'main.typ',
             'appendix.pdf'], out, out / 'appendix.pdf')
        self.assertEqual(req, {'root': str(d), 'main': str(out / 'main.typ'),
                               'pdf': str(out / 'appendix.pdf'), 'inputs': {'octavo-part': 'appendix'},
                               'cwd': str(out)})

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst') and shutil.which('pdftotext'),
                         'pandoc・typst・pdftotext が要る')
    def test_builds_on_request_and_again_after_an_edit_with_typst_watch(self):
        self.builds_on_request_and_again_after_an_edit({'OCTAVO_RUST': 'off'})

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst') and shutil.which('pdftotext')
                         and shutil.which('cargo'), 'pandoc・typst・pdftotext・cargo が要る')
    def test_builds_on_request_and_again_after_an_edit_with_rust(self):
        self.builds_on_request_and_again_after_an_edit({'OCTAVO_RUST': str(RustBinary.binary())})

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst') and shutil.which('cargo'),
                         'pandoc・typst・cargo が要る')
    def test_the_resident_rust_octavo_answers_the_text_work_as_the_commands_do(self):
        # in the preview, prepare / deck requests go to the resident typst-server (no start, no
        # regexes compiled again); the decks are the same as with one `octavo prepare` per step
        from octavo import build, config, preview_server, prepare
        exe = RustBinary.binary()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        old = os.environ.get('OCTAVO_RUST')
        os.environ['OCTAVO_RUST'] = str(exe)
        prepare.binary.cache_clear()

        def restore():
            if old is None:
                os.environ.pop('OCTAVO_RUST', None)
            else:
                os.environ['OCTAVO_RUST'] = old
            prepare.binary.cache_clear()
        self.addCleanup(restore)
        items = '\n'.join(f'- 項目 {i}' for i in range(30))
        got = {}
        for mode in ('commands', 'resident'):
            root = make_project(d / mode, docs=(), analysis=False, legacy=False, example=True)
            (root / 'docs' / 'lec').mkdir(parents=True)
            (root / 'docs' / 'lec' / 'lec.md').write_text(
                RustBuild.LECTURE.replace('@@ITEMS@@', items).replace(' [@smith2003]', ''),
                encoding='utf-8')
            server = preview_server.Server(preview_server.RustTypst(exe)) if mode == 'resident' else None
            used = []
            if server is not None:
                real = server.rust_run
                server.rust_run = lambda *a: used.append(a[1]) or real(*a)
                self.addCleanup(server.stop)
            cwd = os.getcwd()
            os.chdir(root)
            build.COMPILER = server
            try:
                cfg = config.load(str(config.find(root)))
                for _ in range(2):
                    results = build.run(cfg, doc_names=['lec-w1'], targets=['typst-slides'],
                                        do_compile=True, offline=True)
                    for _key, fn in (server.now if server else []):
                        fn()
                    if server:
                        server.now = []
                    self.assertTrue(all(r.ok for r in results), [r.report for r in results])
            finally:
                build.COMPILER = None
                os.chdir(cwd)
            if server is not None:
                self.assertIn('prepare', used)
                self.assertIn('deck', used)
            got[mode] = {p.relative_to(root).as_posix(): p.read_text(encoding='utf-8')
                         for p in sorted((root / 'build').rglob('*'))
                         if p.suffix == '.typ' or p.name.endswith('.octavo-cuts.json')}
        self.assertIn('build/slides/lec-slides-w1.typ', got['resident'])
        self.assertEqual(got['resident'], got['commands'])

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst') and shutil.which('pdftotext')
                         and shutil.which('cargo'), 'pandoc・typst・pdftotext・cargo が要る')
    def test_the_appendix_is_cut_off_from_memory_with_rust(self):
        # Rust の Typst は組んだ文書を覚えているので、付録を分けた本来の PDF も答えのすぐあとにできる
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), analysis=False, legacy=False)
        (root / 'docs' / 'notes').mkdir(parents=True)
        md = root / 'docs' / 'notes' / 'notes.md'
        md.write_text('---\ntitle: T\n---\n\n# Body\n\nbodytext\n\n# More {.appendix}\n\nappendixtext\n',
                      encoding='utf-8')
        proc = subprocess.Popen([sys.executable, str(ROOT / 'bin' / 'octavo'), 'preview-server'],
                                cwd=str(root), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, text=True, encoding='utf-8',
                                env=dict(os.environ, OCTAVO_RUST=str(RustBinary.binary())))
        self.addCleanup(proc.stdout.close)
        self.addCleanup(proc.stdin.close)
        self.addCleanup(proc.kill)
        proc.stdin.write(json.dumps({'id': 1, 'doc': 'notes', 'to': 'typst'}) + '\n')
        proc.stdin.write('{"quit": true}\n')          # 答えのあとの仕事を済ませてから止まる
        proc.stdin.flush()
        got = json.loads(proc.stdout.readline())
        self.assertTrue(got['ok'], got)
        self.assertEqual(proc.wait(60), 0)

        def text(pdf):
            return subprocess.run(['pdftotext', '-enc', 'UTF-8', str(pdf), '-'], capture_output=True,
                                  text=True, encoding='utf-8').stdout

        out = root / 'build' / 'pdf'
        self.assertIn('appendixtext', text(got['results'][0]['compiled']))     # プレビューは1冊
        self.assertIn('bodytext', text(out / 'notes.pdf'))
        self.assertNotIn('appendixtext', text(out / 'notes.pdf'))
        self.assertIn('appendixtext', text(out / 'notes-appendix.pdf'))

    def builds_on_request_and_again_after_an_edit(self, env):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(), analysis=False, legacy=False)
        (root / 'docs' / 'talk').mkdir(parents=True)
        md = root / 'docs' / 'talk' / 'talk.md'
        md.write_text('---\ntitle: T\noutputs: [pdf, slides]\n---\n\n# One\n\n## A\n\n- alpha\n',
                      encoding='utf-8')
        proc = subprocess.Popen([sys.executable, str(ROOT / 'bin' / 'octavo'), 'preview-server'],
                                cwd=str(root), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, text=True, encoding='utf-8',
                                env=dict(os.environ, **env))
        self.addCleanup(proc.stdout.close)
        self.addCleanup(proc.stdin.close)
        self.addCleanup(proc.kill)

        def ask(i, to):
            proc.stdin.write(json.dumps({'id': i, 'doc': 'talk', 'to': to}) + '\n')
            proc.stdin.flush()
            while True:
                got = json.loads(proc.stdout.readline())
                if got.get('id') == i and 'results' in got:
                    return got

        def text(pdf):
            return subprocess.run(['pdftotext', '-enc', 'UTF-8', pdf, '-'], capture_output=True,
                                  text=True, encoding='utf-8').stdout

        for to in ('typst', 'typst-slides'):
            got = ask(1 if to == 'typst' else 2, to)
            self.assertTrue(got['ok'], got)
            self.assertIn('alpha', text(got['results'][0]['compiled']))
        md.write_text(md.read_text(encoding='utf-8').replace('alpha', 'omega'), encoding='utf-8')
        for i, to in ((3, 'typst'), (4, 'typst-slides')):
            got = ask(i, to)
            self.assertTrue(got['ok'], got)
            pdf = got['results'][0]['compiled']
            self.assertIn('omega', text(pdf))
            self.assertNotIn('alpha', text(pdf))
        got = ask(5, 'nonesuch')
        self.assertFalse(got['ok'])
        # 入りきらないスライドは、答えたあとに「（続き）」へ分けて組み直し、updated で知らせる
        md.write_text(md.read_text(encoding='utf-8').replace(
            '- omega\n', ''.join(f'- item {n} with some words to fill the line\n' for n in range(40))),
            encoding='utf-8')
        got = ask(6, 'typst-slides')
        self.assertTrue(got['ok'], got)
        pdf = got['results'][0]['compiled']
        if env.get('OCTAVO_RUST') != 'off':
            # Rust の Typst は組み直しを頼まれて組むので、組み直したことを確かに知らせる
            # （typst watch は書き込みに気づくのが遅れると知らせそこなう。PDF は同じになる）
            later = json.loads(proc.stdout.readline())
            self.assertEqual((later.get('event'), later.get('id')), ('updated', 6), later)
        for _ in range(100):
            if '続き' in text(pdf):
                break
            time.sleep(0.2)
        self.assertIn('続き', text(pdf))
        self.assertIn('item 39', text(pdf))
        proc.stdin.write('{"quit": true}\n')
        proc.stdin.flush()
        self.assertEqual(proc.wait(20), 0)


class ContinuationMemo(unittest.TestCase):
    """見つけた分け目を覚えておき、次に組むときは探し直さずに同じ結果にする。"""

    @unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
    def test_the_second_build_reuses_the_cuts_and_gives_the_same_deck(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d, docs=(), analysis=False, legacy=False)
            (d / 'docs' / 'talk').mkdir(parents=True)
            items = '\n'.join(f'- 項目 {i}' for i in range(30))
            md = d / 'docs' / 'talk' / 'talk.md'
            md.write_text(f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 長い\n\n{items}\n'
                          '\n## 次\n\n- 一つ\n', encoding='utf-8')
            typ = d / 'build' / 'slides' / 'talk.typ'
            memo = d / 'build' / 'slides' / 'talk.octavo-cuts.json'

            def build_it():
                cfg = config.load(d / 'octavo.toml')
                res = build.build_one(cfg, cfg.document('talk'), 'typst-slides',
                                      citations=False, offline=True, do_compile=True)
                self.assertTrue(res.ok, '\n'.join(res.report))
                return '\n'.join(res.report), typ.read_text(encoding='utf-8')

            first_report, first = build_it()
            self.assertIn('長い（続き）', first_report)
            self.assertTrue(memo.is_file())
            from octavo.backends import typst_slides
            calls = []
            real = typst_slides._measure
            with unittest.mock.patch.object(typst_slides, '_measure',
                                   side_effect=lambda *a: calls.append(1) or real(*a)):
                second_report, second = build_it()
            self.assertEqual(second, first)
            self.assertEqual(calls, [])                  # 測り直していない
            self.assertIn('長い（続き）', second_report)  # 分けたことは今までどおり知らせる
            # 中身が変われば、覚えた分け目は使わずに探し直す
            md.write_text(md.read_text(encoding='utf-8').replace('- 項目 3\n', '- 項目 3\n- 足した\n'),
                          encoding='utf-8')
            _, third = build_it()
            memo.unlink()
            _, fresh = build_it()
            self.assertEqual(third, fresh)
        finally:
            shutil.rmtree(d, ignore_errors=True)


class MigrateSyntax(unittest.TestCase):
    """octavo migrate --syntax: 前からの書き方を今の書き方へ（出力が変わらないときだけ）。"""

    OLD = ded("""
        ---
        title: 講義
        outputs: [pdf, slides]
        ---

        ::: {.session #week1 title="第1回 はじめに" date="2026-10-02"}
        :::

        # 節

        ## 1枚目

        ::: {.handout-only}
        プリントだけ
        :::

        - [プリントの言い方]{.handout-only}[スライドの言い方]{.slides-only}

        ::: {.slide title="区切った1枚"}
        :::

        - 中身

        ::: {.slide .no-title}
        :::

        - 題なし

        ::: {.slide}
        :::

        - 続き

        ```markdown
        ::: {.handout-only}
        :::
        ```

        <!-- ::: {.slide}
        ::: -->
        """)

    def test_each_old_form_has_its_new_form(self):
        pl = syntax.plan(Path('x.md'), self.OLD, True, '')
        out = pl.text
        self.assertIn('\\session{第1回 はじめに} {#week1 date="2026-10-02"}', out)
        self.assertIn('::: {.no-slides}\nプリントだけ', out)
        self.assertIn('[プリントの言い方]{.no-slides}[スライドの言い方]{.slides-only}', out)
        self.assertIn('\\newslide{区切った1枚}', out)
        self.assertIn('\\newslide{}', out)
        self.assertIn('\\newslide\n', out)
        self.assertIn('```markdown\n::: {.handout-only}\n:::\n```', out)     # コードの中はそのまま
        self.assertIn('<!-- ::: {.slide}\n::: -->', out)                     # コメントの中も
        self.assertNotIn('{.session', out)

    def test_handout_only_stays_when_the_rule_says_so(self):
        pl = syntax.plan(Path('x.md'), self.OLD, False, 'why')
        self.assertIn('::: {.handout-only}\nプリントだけ', pl.text)
        self.assertIn('why', [w for _, w in pl.left])

    def test_the_line_endings_are_kept(self):
        d = Path(tempfile.mkdtemp())
        try:
            f = d / 'x.md'
            syntax.write_like(f, 'a\nb\n', b'old\r\nfile\r\n')
            self.assertEqual(f.read_bytes(), b'a\r\nb\r\n')
            syntax.write_like(f, 'a\nb\n', b'old\nfile\n')
            self.assertEqual(f.read_bytes(), b'a\nb\n')
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_a_marker_it_cannot_write_on_one_line_is_left(self):
        src = '::: {.session #a .extra}\n:::\n\n# x\n'
        pl = syntax.plan(Path('x.md'), src, True, '')
        self.assertEqual(pl.text, src)
        self.assertEqual(len(pl.left), 1)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_rewrites_only_when_the_outputs_stay_the_same(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d, docs=(), analysis=False, legacy=False)
            (d / 'docs' / 'notes').mkdir(parents=True)
            src = d / 'docs' / 'notes' / 'notes.md'
            src.write_text(self.OLD, encoding='utf-8')
            cfg = config.load(d / 'octavo.toml')
            with contextlib.redirect_stdout(io.StringIO()) as out:
                rc = syntax.run(cfg, allow_dirty=True)
            self.assertEqual(rc, 0, out.getvalue())
            self.assertIn('\\newslide{区切った1枚}', src.read_text(encoding='utf-8'))
            # 出力が変わるなら元に戻す
            src.write_text(self.OLD, encoding='utf-8')
            calls = iter([{'a': b'1'}, {'a': b'2'}, {'a': b'1'}])
            with unittest.mock.patch.object(syntax, '_build', lambda *a: next(calls)), \
                    contextlib.redirect_stdout(io.StringIO()):
                rc = syntax.run(config.load(d / 'octavo.toml'), allow_dirty=True)
            self.assertEqual(rc, 1)
            self.assertEqual(src.read_text(encoding='utf-8'), self.OLD)
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_handout_rule_follows_the_outputs(self):
        d = Path(tempfile.mkdtemp())
        try:
            make_project(d, docs=(), analysis=False, legacy=False)
            for name, outs in (('a', '[pdf, slides]'), ('b', '[pdf, word]'),
                               ('c', '[pdf, poster]')):
                (d / 'docs' / name).mkdir(parents=True)
                (d / 'docs' / name / f'{name}.md').write_text(
                    f'---\ntitle: x\noutputs: {outs}\n---\n\n# x\n', encoding='utf-8')
            cfg = config.load(d / 'octavo.toml')
            self.assertTrue(syntax.handout_rule(cfg, cfg.document('a'))[0])
            # Word も作る文書でも、.no-slides なら .handout-only と同じ（Word にも出る）
            self.assertTrue(syntax.handout_rule(cfg, cfg.document('b'))[0])
            # ポスターには .no-slides だけが出るので、書き換えない
            self.assertFalse(syntax.handout_rule(cfg, cfg.document('c'))[0])
        finally:
            shutil.rmtree(d, ignore_errors=True)


class SlideLevelSetting(unittest.TestCase):
    """slide_level（1枚になる見出しの段）と slide_deeper_headings（それより深い見出し）。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('slides', 'talk'),), example=False, legacy=False)
        self.src = self.root / 'docs' / 'talk' / 'talk.md'

    def deck(self, front: str) -> str:
        if not pandocrun.at_least(3, 1):
            self.skipTest('pandoc 3.1 以上が要る')
        self.src.write_text(f'---\ntitle: x\noutputs: [slides]\n{front}---\n\n'
                            '# 節\n\n## 1枚\n\n本文。\n\n### 深い見出し\n\n本文。\n', encoding='utf-8')
        cfg = config.load(self.root / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('talk'), 'typst-slides', citations=False, offline=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        return r.outputs[0].read_text(encoding='utf-8')

    def test_by_default_the_manuscript_decides(self):
        typ = self.deck('')
        self.assertIn('slide-level: 2,', typ)
        self.assertIn('=== 深い見出し', typ)              # 1枚の中の小見出し

    def test_the_level_can_be_set(self):
        typ = self.deck('slide_level: 3\n')
        self.assertIn('slide-level: 3,', typ)
        self.assertIn('=== 深い見出し', typ)              # これが1枚の題

    def test_deeper_headings_can_be_slides_of_their_own(self):
        typ = self.deck('slide_deeper_headings: slide\n')
        self.assertIn('slide-level: 2,', typ)
        self.assertIn('== 深い見出し', typ)
        self.assertNotIn('=== 深い見出し', typ)

    def test_deeper_headings_to_slides_leaves_code_alone(self):
        src = '## 1枚\n\n#### 深い {#sec-x}\n\n```\n#### コード\n```\n'
        out = md.deeper_headings_to_slides(src, 2)
        self.assertIn('\n## 深い {#sec-x}\n', out)
        self.assertIn('#### コード', out)

    def test_beamer_takes_the_same_level(self):
        cfg = config.load(self.root / 'octavo.toml')
        ctx = Ctx(cfg=cfg, backend=be.get('beamer'), out_dir=self.root, profile='slides')
        ctx.shift_headings = -1                       # `#` のない原稿（`##` が最上位）
        self.assertIn(f'--slide-level={cfg["beamer_slide_level"]}', be.get('beamer').pandoc_args(ctx))
        cfg._v['slide_level'] = 3
        self.assertIn('--slide-level=2', be.get('beamer').pandoc_args(ctx))

    def test_a_wrong_value_is_refused(self):
        p = self.root / 'octavo.toml'
        text = p.read_text(encoding='utf-8')
        for bad in ('slide_level = 0', 'slide_level = true', 'slide_level = "3"',
                    'slide_deeper_headings = "box"'):
            p.write_text(bad + '\n' + text, encoding='utf-8')
            with self.assertRaises(SystemExit), contextlib_redirect():
                config.load(p)


class MigrateRules(unittest.TestCase):
    """octavo migrate --rules: AGENTS.md の Octavo の節を今の版に。"""

    def test_sections_are_replaced_and_the_rest_kept(self):
        d = Path(tempfile.mkdtemp()) / 'proj'
        try:
            make_project(d, docs=(('slides', 'talk'),), analysis=False, legacy=False)
            agents = d / 'AGENTS.md'
            now = agents.read_text(encoding='utf-8')
            self.assertEqual(scaffold.rules_update(d)[3], [])        # もう今の版
            old = ('自分の前置き\n\n' + now.replace('.pdf-only', '.handout-only')
                   + '\n<!-- octavo:section mine -->\n自分の節\n')
            agents.write_text(old, encoding='utf-8')
            p, before, after, changed = scaffold.rules_update(d)
            self.assertEqual(changed, ['slides'])
            self.assertTrue(after.startswith('自分の前置き'))
            self.assertIn('自分の節', after)
            self.assertNotIn('.handout-only', after)
        finally:
            shutil.rmtree(d.parent, ignore_errors=True)

    def test_only_a_section_octavo_shipped_counts_as_an_update(self):
        """サイドバーの数: 前の版のままの節は「更新できる」、手を入れた節は数えずに知らせる。"""
        from octavo import cli, rules_known
        d = Path(tempfile.mkdtemp()) / 'proj'
        self.addCleanup(shutil.rmtree, d.parent, ignore_errors=True)
        make_project(d, docs=(('slides', 'talk'),), analysis=False, legacy=False)
        agents = d / 'AGENTS.md'
        agents.write_text(agents.read_text(encoding='utf-8').replace('.pdf-only', '.handout-only'),
                          encoding='utf-8')
        cfg = config.load(d / 'octavo.toml')

        def pending():
            with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
                updates, notes = cli.pending_updates(cfg)
            return [u['key'] for u in updates], notes

        keys, notes = pending()                     # どの版とも違う = 手を入れた
        self.assertNotIn('rules', keys)
        self.assertEqual(len(notes), 1)
        self.assertIn('slides', notes[0])
        # 同じ中身を Octavo が出したことにすると、更新できるものに数える
        text = agents.read_text(encoding='utf-8')
        start = text.index('<!-- octavo:section slides -->')
        nxt = text.find('<!-- octavo:section', start + 1)
        mark = scaffold.section_fingerprint(text[start:nxt if nxt >= 0 else len(text)], d.name)
        with unittest.mock.patch.dict(rules_known.KNOWN,
                                      {'en/slides': set(rules_known.KNOWN['en/slides']) | {mark}}):
            self.assertEqual(pending(), (['rules'], []))

    def test_a_japanese_section_octavo_shipped_is_replaced_by_the_english_one(self):
        """日本語の版で作ったプロジェクト: 手を入れていない節は「更新できる」に数え、英語の版に差し替える。"""
        from octavo import cli, rules_known
        d = Path(tempfile.mkdtemp()) / 'proj'
        self.addCleanup(shutil.rmtree, d.parent, ignore_errors=True)
        make_project(d, docs=(('slides', 'talk'),), analysis=False, legacy=False)
        agents = d / 'AGENTS.md'
        text = agents.read_text(encoding='utf-8')
        start = text.index('<!-- octavo:section slides -->')
        old_ja = '<!-- octavo:section slides -->\n# スライドと講義ノート\n\n前の日本語の版\n'
        agents.write_text(text[:start] + old_ja, encoding='utf-8')
        mark = scaffold.section_fingerprint(old_ja, d.name)
        cfg = config.load(d / 'octavo.toml')
        with unittest.mock.patch.dict(rules_known.KNOWN, {'ja/slides': {mark}}), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            updates, notes = cli.pending_updates(cfg)
            self.assertEqual(scaffold.rules_edited(d), [])
        self.assertEqual([u['key'] for u in updates], ['rules'])
        self.assertEqual(notes, [])
        self.assertIn('# Slides and lecture notes', scaffold.rules_update(d)[2])

    def test_a_new_project_section_is_known(self):
        """今のひな型の節は rules_known.KNOWN にある（ひな型を変えたら、ここが足し忘れを見つける）。"""
        from octavo import rules_known
        for lang in ('ja', 'en'):              # どちらの言語のプロジェクトも、節は英語の版
            d = Path(tempfile.mkdtemp()) / 'proj'
            self.addCleanup(shutil.rmtree, d.parent, ignore_errors=True)
            make_project(d, docs=(('slides', 'talk'), ('paper', 'pp')), lang=lang, legacy=False)
            text = (d / 'AGENTS.md').read_text(encoding='utf-8')
            marks = list(scaffold.SECTION_LINE.finditer(text))
            self.assertTrue(marks)
            for i, m in enumerate(marks):
                end = marks[i + 1].start() if i + 1 < len(marks) else len(text)
                self.assertIn(scaffold.section_fingerprint(text[m.start():end], d.name),
                              rules_known.KNOWN[f'en/{m.group(1)}'],
                              f'{lang}/{m.group(1)}: 今の版が rules_known.KNOWN にない')

    @unittest.skipUnless(shutil.which('git') and (ROOT / '.git').exists(), 'git の履歴がない')
    def test_every_section_octavo_shipped_is_known(self):
        """ひな型の節を変えたら、変える前の版のハッシュ値を rules_known.KNOWN に足す。足し忘れると、
        その版で作ったプロジェクトの節が「手を入れてある」と見なされ、更新できると数えられない。"""
        from octavo import rules_known
        # 浅い clone（公開リポジトリの CI は最新の commit だけを取る）には、消した ja の履歴が無い
        shallow = subprocess.run(['git', 'rev-parse', '--is-shallow-repository'], cwd=ROOT, capture_output=True,
                                 text=True, encoding='utf-8').stdout.strip() == 'true'
        # 日本語の版（templates/claude/ja/）はもう無いが、それで作ったプロジェクトのために履歴を見る
        for lang in ('ja', 'en'):
            ever = subprocess.run(['git', 'log', '--format=', '--name-only', '--', f'templates/claude/{lang}/'],
                                  cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
            stems = sorted({Path(n).stem for n in ever if n.endswith('.md')})
            if not stems and shallow:
                continue
            self.assertTrue(stems, lang)
            for stem in stems:
                path = f'templates/claude/{lang}/{stem}.md'
                log = subprocess.run(['git', 'log', '--format=%H', '--name-only', '--', path],
                                     cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
                for commit, was in zip(log[::2], log[1::2]):
                    blob = subprocess.run(['git', 'show', f'{commit}:{was}'], cwd=ROOT,
                                          capture_output=True)
                    if blob.returncode:                # その版で消した
                        continue
                    mark = scaffold.section_fingerprint(scaffold.render(blob.stdout.decode('utf-8'), {}, True))
                    self.assertIn(mark, rules_known.KNOWN[f'{lang}/{stem}'],
                                  f'{path} の {commit[:8]} の版が rules_known.KNOWN にない')


class MigrateHelper(unittest.TestCase):
    """octavo migrate --helper: 分析のヘルパーを今の版に。手を入れたコピーには触らない。"""

    OLD = b'# an older octavo.R\nov_value <- function(...) NULL\n'

    def setUp(self):
        from octavo import helpers
        self.helpers = helpers
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False)
        self.r = self.root / 'analysis' / 'octavo.R'
        self.now = self.r.read_bytes()
        known = unittest.mock.patch.dict(
            helpers.KNOWN, {'octavo.R': helpers.KNOWN['octavo.R'] | {helpers.fingerprint(self.OLD)}})
        known.start()
        self.addCleanup(known.stop)

    def same(self, data: bytes) -> str:
        """改行の違いを除いた中身（Windows ではひな型が CRLF で取り出され、置き換えは前のファイルの改行に従う）。"""
        return self.helpers.fingerprint(data)

    def run_it(self, **kw):
        out = io.StringIO()
        cfg = config.load(self.root / 'octavo.toml')
        with contextlib.redirect_stdout(out), unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            rc = self.helpers.run(cfg, **kw)
        return rc, out.getvalue()

    def states(self):
        return {h.name: h.state for h in self.helpers.status(config.load(self.root / 'octavo.toml'))}

    def test_a_new_project_has_the_current_helper(self):
        self.assertEqual(self.states(), {'octavo.R': 'current', 'octavo_helper.py': 'unused'})
        rc, said = self.run_it()
        self.assertEqual(rc, 0)
        self.assertIn('already the current version', said)
        self.assertNotIn('octavo_helper.py', said)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))

    def test_a_copy_octavo_shipped_is_replaced(self):
        self.r.write_bytes(self.OLD)
        self.assertEqual(self.states()['octavo.R'], 'old')
        rc, said = self.run_it(dry_run=True)
        self.assertEqual(rc, 0)
        self.assertIn('would be replaced', said)
        self.assertEqual(self.r.read_bytes(), self.OLD)                  # --dry-run は変えない
        rc, said = self.run_it()
        self.assertEqual(rc, 0)
        self.assertIn('analysis/octavo.R: replaced', said)
        self.assertIn('octavo analysis run', said)
        self.assertNotIn('results/', said)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))

    def test_windows_line_endings_are_recognised_and_kept(self):
        self.r.write_bytes(self.OLD.replace(b'\n', b'\r\n'))
        self.assertEqual(self.states()['octavo.R'], 'old')
        self.run_it()
        got = self.r.read_bytes()
        self.assertEqual(got.replace(b'\r\n', b'\n'), self.now.replace(b'\r\n', b'\n'))
        self.assertEqual(got.count(b'\r\n'), got.count(b'\n'))

    def test_an_edited_copy_is_left_and_reported(self):
        mine = self.now + b'\nmy_own <- function() 1\n'
        self.r.write_bytes(mine)
        self.assertEqual(self.states()['octavo.R'], 'edited')
        rc, said = self.run_it()
        self.assertEqual(rc, 0)
        self.assertIn('left as it is', said)
        self.assertIn('octavo.R', said.split('to compare:')[1])          # 見比べる今の版の場所
        self.assertEqual(self.r.read_bytes(), mine)
        self.assertNotIn('octavo analysis run', said)

    def test_a_missing_helper_is_put_back_only_where_an_analysis_uses_it(self):
        self.r.unlink()
        self.assertEqual(self.states(), {'octavo.R': 'missing', 'octavo_helper.py': 'unused'})
        rc, said = self.run_it()
        self.assertIn('put back', said)
        self.assertNotIn('octavo analysis run', said)                    # 前の版で作った結果はない
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))
        self.assertFalse((self.root / 'analysis' / 'octavo_helper.py').exists())

    def test_the_python_helper_too(self):
        scaffold.new(self.root / 'octavo.toml', 'analysis', 'py', quiet=True, engine='python')
        py = self.root / 'analysis' / 'octavo_helper.py'
        now = py.read_bytes()
        self.assertEqual(self.states()['octavo_helper.py'], 'current')
        old = b'# older\n'
        with unittest.mock.patch.dict(self.helpers.KNOWN, {'octavo_helper.py': {self.helpers.fingerprint(old)}}):
            py.write_bytes(old)
            rc, said = self.run_it()
        self.assertIn('analysis/octavo_helper.py: replaced', said)
        self.assertEqual(self.same(py.read_bytes()), self.same(now))

    def test_a_copy_from_before_assets_says_where_the_outputs_go_now(self):
        self.r.write_bytes(self.OLD)
        with unittest.mock.patch.object(self.helpers, 'WROTE_TO_RESULTS', {self.helpers.fingerprint(self.OLD)}):
            _, said = self.run_it(dry_run=True)
        self.assertIn('results/', said)

    def test_a_project_without_an_analysis_has_nothing_to_update(self):
        root = make_project(self.d / 'q', docs=(('paper', 'pp'),), legacy=False, analysis=False, example=False)
        out = io.StringIO()
        with contextlib.redirect_stdout(out), unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            self.assertEqual(self.helpers.run(config.load(root / 'octavo.toml')), 0)
        self.assertIn('no analysis', out.getvalue())
        self.assertFalse(list((root / 'analysis').glob('octavo*')))

    def test_the_command_and_the_list_of_updates(self):
        from octavo import cli

        def call(*argv):
            out = io.StringIO()
            args = cli.make_parser().parse_args(['migrate', *argv, '-c', str(self.root / 'octavo.toml')])
            with contextlib.redirect_stdout(out), unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
                rc = args.func(args)
            return rc, out.getvalue()

        self.assertEqual(json.loads(call('--json')[1]), {'updates': [], 'notes': []})
        self.r.write_bytes(self.OLD)
        got = json.loads(call('--json')[1])
        self.assertEqual([(u['key'], u['args'], u['detail']) for u in got['updates']],
                         [('helper', ['--helper'], 'octavo.R')])
        self.assertEqual(self.r.read_bytes(), self.OLD)                  # 一覧は何も変えない
        self.assertIn('octavo migrate --helper', call()[1])              # 引数なしでも気づける
        self.assertEqual(call('--helper')[0], 0)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))
        self.assertEqual(json.loads(call('--json')[1])['updates'], [])
        # 手を入れたコピーは「更新できるもの」には数えず、そう知らせる
        self.r.write_bytes(self.now + b'# mine\n')
        got = json.loads(call('--json')[1])
        self.assertEqual(got['updates'], [])
        self.assertIn('analysis/octavo.R', got['notes'][0])

    @unittest.skipUnless(shutil.which('git') and (ROOT / '.git').exists(), 'git の履歴がない')
    def test_every_version_octavo_shipped_is_known(self):
        """ひな型を変えたら、変える前の版のハッシュ値を helpers.KNOWN に足す。足し忘れると、
        その版で作ったプロジェクトのヘルパーが「手を入れてある」と見なされて更新されない。"""
        for name, (_, template) in self.helpers.HELPERS.items():
            path = 'templates/' + template
            now = self.helpers.fingerprint((ROOT / path).read_bytes())
            log = subprocess.run(['git', 'log', '--follow', '--format=%H', '--name-only', '--', path],
                                 cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
            for commit, was in zip(log[::2], log[1::2]):
                if Path(was).name != name:          # 名前を変える前（galley.R など）は別のファイル
                    continue
                blob = subprocess.run(['git', 'show', f'{commit}:{was}'], cwd=ROOT, capture_output=True).stdout
                mark = self.helpers.fingerprint(blob)
                self.assertTrue(mark == now or mark in self.helpers.KNOWN[name],
                                f'{name} の {commit[:8]} の版（{mark}）が helpers.KNOWN にない')


# =====================================================================
class OneSentencePerLine(unittest.TestCase):
    """原稿の1文1行: 文の途中の改行を見つけ（octavo check lint）、つなぐ（octavo fmt）。"""

    TEXT = ('---\ntitle: x\n---\n\n# 見出し\n\n'
            '一つ目の文です。二つ目の文で、\n途中で折り返している。「かぎ。の中」は切らない。\n'
            'English text that is wrapped\nacross lines. Another one.\n\n'
            '- 項目は長くて\n  続きがある。\n- 次\n\n'
            '| a | b |\n|---|---|\n| 1 | 2 |\n\n```r\nx <- 1\ny\n```\n\n'
            '結論である。[@a]\n次の文。\n行末に空白2つ  \n強制改行は残す。\n')

    def test_the_breaks_in_the_middle_of_a_sentence_are_found(self):
        from octavo import rewrap
        lines = [w.line for w in rewrap.wrapped(self.TEXT)]
        self.assertEqual(lines, [7, 9, 12])

    def test_joining_and_splitting(self):
        from octavo import rewrap
        out = rewrap.rewrap(self.TEXT)
        self.assertIn('一つ目の文です。\n二つ目の文で、途中で折り返している。\n「かぎ。の中」は切らない。', out)
        self.assertIn('English text that is wrapped across lines. Another one.', out)
        self.assertIn('- 項目は長くて続きがある。\n- 次', out)
        self.assertIn('```r\nx <- 1\ny\n```', out)                  # コードは触らない
        self.assertIn('| a | b |\n|---|---|\n| 1 | 2 |', out)         # 表も
        self.assertIn('結論である。[@a]\n次の文。', out)              # 文末の引用の後ろで切れている
        self.assertIn('行末に空白2つ  \n強制改行は残す。', out)         # 強制改行はつながない
        self.assertEqual(rewrap.rewrap(out), out)                    # 2度かけても変わらない
        self.assertEqual(rewrap.wrapped(out), [])

    def test_no_split_only_joins(self):
        from octavo import rewrap
        out = rewrap.rewrap(self.TEXT, split=False)
        self.assertIn('一つ目の文です。二つ目の文で、途中で折り返している。', out)

    def test_lint_reports_them_and_fmt_rewrites(self):
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = make_project(d / 'p', docs=(('paper', 'pp'),), legacy=False, example=False)
        src = p / 'docs/pp/pp.md'
        src.write_text(src.read_text(encoding='utf-8') + '\n本文が長くて、\n折り返している。\n',
                       encoding='utf-8')
        cfg = config.load(p / 'octavo.toml')
        self.assertEqual(len(lint.wrap_issues(cfg)), 1)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(['fmt', '-c', str(p / 'octavo.toml')])
        self.assertEqual(code, 0)
        self.assertIn('--apply', out.getvalue())
        self.assertIn('折り返している。', src.read_text(encoding='utf-8').split('\n本文が長くて、')[1])
        with contextlib.redirect_stdout(io.StringIO()):
            code = cli.main(['fmt', '--apply', '--allow-dirty', '-c', str(p / 'octavo.toml')])
        self.assertEqual(code, 0)
        self.assertIn('本文が長くて、折り返している。', src.read_text(encoding='utf-8'))
        self.assertEqual(lint.wrap_issues(config.load(p / 'octavo.toml')), [])


class TableHelperGroups(unittest.TestCase):
    """ov_table(): 群の見出し・字下げ・左揃えの注・size・空の見出し（Python 版。R 版は AnalysisEndToEnd 側）。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def table(self, **kw):
        args = ', '.join(f'{k}={v!r}' for k, v in kw.items())
        r = run_helper(self.d, 'ov_table({"": ["a","b","c"], "x": [1,2,3]}, "g", ' + args + ')')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return {e: (self.d / f'assets/tables/g.{e}').read_text(encoding='utf-8')
                for e in ('typ', 'tex', 'md')}

    def test_an_empty_heading_is_not_empty_stars(self):
        got = self.table()
        self.assertNotIn('[**]', got['typ'])
        self.assertIn('[], [*x*]', got['typ'])
        self.assertIn('#set par(justify: false)', got['typ'])

    def test_groups_span_the_columns_and_indent_the_rows(self):
        got = self.table(groups={'Demand': 0, 'Hiring': 2}, notes='Note.', size=9.5)
        self.assertIn('table.cell(colspan: 2, align: left)[*Demand*]', got['typ'])
        self.assertIn('[#h(1em)a]', got['typ'])
        self.assertIn('#set text(size: 9.5pt)', got['typ'])
        self.assertIn('align(left, text(size: 8.07pt)[Note.])', got['typ'])
        self.assertIn('\\multicolumn{2}{l}{\\textbf{Hiring}}', got['tex'])
        self.assertIn('\\fontsize{9.5}', got['tex'])
        self.assertIn('| **Demand** |', got['md'])

    def test_a_group_outside_the_rows_is_refused(self):
        r = run_helper(self.d, 'ov_table({"": ["a"], "x": [1]}, "g", groups={"G": 5})')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('groups', r.stderr)

    @unittest.skipUnless(shutil.which('Rscript'), 'R が要る')
    def test_the_r_helper_writes_the_same_tables(self):
        r = run_helper(self.d, 'ov_table({"": ["a","b","c"], "x": [1.5,2.0,3.0]}, "g", '
                               'groups={"Demand": 0, "Hiring": 2}, notes="Note.", size=9.5)')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        rd = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, rd, ignore_errors=True)
        # R の文字列に Windows のパス（\\U…）をそのまま入れると読めない。区切りは / にする
        script = (f'Sys.setenv(OCTAVO_ROOT="{rd.as_posix()}")\n'
                  f'source("{(paths.templates_dir() / "analysis/common/analysis/octavo.R").as_posix()}")\n'
                  'df <- data.frame(a = c("a","b","c"), x = c(1.5,2,3), stringsAsFactors = FALSE)\n'
                  'names(df)[1] <- ""\n'
                  'ov_table(df, "g", notes = "Note.", groups = c(Demand = 1, Hiring = 3), size = 9.5)\n')
        r = subprocess.run(['Rscript', '-e', script], capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for e in ('typ', 'tex', 'md'):
            a = (self.d / f'assets/tables/g.{e}').read_text(encoding='utf-8').split('\n', 1)[1]
            b = (rd / f'assets/tables/g.{e}').read_text(encoding='utf-8').split('\n', 1)[1]
            self.assertEqual(a.replace('2.000', '2').replace('3.000', '3').replace('1.500', '1.5'),
                             b.replace('2.000', '2').replace('3.000', '3').replace('1.500', '1.5'), e)


class CompileFailureText(unittest.TestCase):
    def test_the_error_comes_before_the_warnings(self):
        out = ('warning: unknown font family: hiragino mincho pron\n  ┌─ main.typ:1:1\n'
               'error: file not found (searched at appendix.typ)\n  ┌─ main.typ:9:12\n  │\n'
               '9 │ #include "appendix.typ"\n  │          ^^^^^^^^^^^^^^\n\n'
               'warning: unknown font family: yu mincho\n')
        got = build.compile_failure(out)
        self.assertTrue(got.startswith('error: file not found'))
        self.assertNotIn('hiragino', got)

    def test_without_an_error_the_tail_and_no_font_warnings(self):
        out = 'some tex log\n' * 3 + 'warning: unknown font family: x\nlast line'
        got = build.compile_failure(out)
        self.assertIn('last line', got)
        self.assertNotIn('unknown font family', got)


class LanguagePerDocument(unittest.TestCase):
    """lang を原稿の冒頭に書けば、その文書だけ別の言語で組まれる。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def test_the_derived_defaults_follow_the_manuscripts_language(self):
        p = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False, example=False)
        src = p / 'docs/pp/pp.md'
        src.write_text(src.read_text(encoding='utf-8').replace('outputs: [pdf]',
                                                              'outputs: [pdf]\nlang: en-US\n'
                                                              'reference-section-title: Works cited'),
                       encoding='utf-8')
        cfg = config.load(p / 'octavo.toml')
        self.assertEqual(cfg['csl_locale'], 'ja-JP')                    # プロジェクトは日本語
        view = cfg.for_document(cfg.document('pp'))
        self.assertEqual(view['lang'], 'en')
        self.assertEqual(view['csl_locale'], 'en-US')
        self.assertEqual(view['latex_documentclass'], 'article')
        self.assertEqual(view['reference_section_title'], 'Works cited')   # 書いたものが勝つ

    def test_a_value_written_in_the_config_is_not_replaced(self):
        p = make_project(self.d / 'p', docs=(('paper', 'pp'),), legacy=False, example=False)
        cfgp = add_config(p / 'octavo.toml', csl_locale='ja-JP')
        src = p / 'docs/pp/pp.md'
        src.write_text(src.read_text(encoding='utf-8').replace('outputs: [pdf]', 'outputs: [pdf]\nlang: en'),
                       encoding='utf-8')
        cfg = config.load(cfgp)
        self.assertEqual(cfg.for_document(cfg.document('pp'))['csl_locale'], 'ja-JP')

    def test_new_paper_takes_a_language(self):
        p = make_project(self.d / 'p', docs=(), legacy=False, example=False)
        cfgp = p / 'octavo.toml'
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(scaffold.new(cfgp, 'paper', 'enp', lang='en', appendix=True, tex=True), 0)
        text = (p / 'docs/enp/enp.md').read_text(encoding='utf-8')
        self.assertIn('lang: en', text)
        self.assertIn('# Abstract', text)
        self.assertIn('Additional', (p / 'docs/enp/appendix.md').read_text(encoding='utf-8'))
        self.assertIn('English paper', (p / 'docs/enp/main.typ').read_text(encoding='utf-8'))
        self.assertIn('English-primary', (p / 'docs/enp/main.tex').read_text(encoding='utf-8'))
        # 同じ文書に後から足すときは、原稿の lang で選ぶ（--lang なしでも英語）
        (p / 'docs/enp/main.tex').unlink()
        with contextlib.redirect_stdout(io.StringIO()):
            scaffold.new(cfgp, 'paper', 'enp', tex=True)
        self.assertIn('English-primary', (p / 'docs/enp/main.tex').read_text(encoding='utf-8'))
        # プロジェクトと同じ言語なら lang は書き足さない
        with contextlib.redirect_stdout(io.StringIO()):
            scaffold.new(cfgp, 'paper', 'jap')
        self.assertNotIn('lang:', (p / 'docs/jap/jap.md').read_text(encoding='utf-8'))


class Inputs(unittest.TestCase):
    """ほかのプロジェクトやフォルダーのデータを、名前を付けた入力として使う。"""

    DEPS = "['prep:data/derived/panel.csv']"

    def setUp(self):
        self.top = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.top, ignore_errors=True)
        cache = unittest.mock.patch.dict(os.environ, {'XDG_CACHE_HOME': str(self.top / 'cache')})
        cache.start()
        self.addCleanup(cache.stop)
        for name in [k for k in os.environ if k.startswith('OCTAVO_INPUT_')]:
            self.addCleanup(os.environ.__setitem__, name, os.environ.pop(name))
        self.prep = self.top / 'prep'
        (self.prep / 'data' / 'derived').mkdir(parents=True)
        (self.prep / 'data' / 'derived' / 'panel.csv').write_text('a\n1\n', encoding='utf-8')
        (self.prep / 'data' / 'derived' / 'unused.csv').write_text('z\n', encoding='utf-8')
        self.d = self.top / 'use'
        (self.d / 'analysis').mkdir(parents=True)
        (self.d / 'data' / 'raw').mkdir(parents=True)
        (self.d / 'data' / 'derived').mkdir()
        (self.d / 'data' / 'raw' / 'own.csv').write_text('b\n2\n', encoding='utf-8')
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'analysis' / 'model.qmd').write_text('---\ntitle: m\n---\n', encoding='utf-8')

    def cfg(self, deps=None, inputs="{'prep': '../prep'}", more=''):
        write_config(self.d, 
            "CONFIG = {'lang': 'en', 'inputs': " + inputs + ",\n"
            " 'analysis': [{'src': 'analysis/model.qmd', 'deps': " + (deps or self.DEPS) + "}],\n"
            + more + "}\n", encoding='utf-8')
        return config.load(self.d / 'octavo.toml')

    def cli(self, *argv):
        from octavo import cli
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), \
                unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            try:
                code = cli.main([*argv, '--config', str(self.d / 'octavo.toml')])
            except SystemExit as e:
                code = e.code
        return code, out.getvalue(), err.getvalue()

    # -- 何にも当たらない deps ------------------------------------------
    def test_deps_that_match_nothing_are_named(self):
        cfg = self.cfg("['data/raw/own.csv', 'data/raw/typo.csv', 'data/raw/nope*.csv', "
                       "'data/derived/*', 'data/gone/*', 'other:x.csv', 'prep:data/derived/zz.csv']")
        got = {(d, why) for _, d, why in analysis.unmatched(cfg)}
        self.assertEqual(got, {('data/raw/typo.csv', 'nothing'), ('data/raw/nope*.csv', 'nothing'),
                               ('data/gone/*', 'nothing'), ('other:x.csv', 'no-input'),
                               ('prep:data/derived/zz.csv', 'nothing')})

    def test_everything_in_an_empty_folder_is_not_a_complaint(self):
        """作ったばかりのプロジェクトのひな型は `data/derived/*` を見張っている。"""
        cfg = self.cfg("['data/raw/*', 'data/derived/*']")
        self.assertEqual(analysis.unmatched(cfg), [])

    def test_check_and_the_status_say_which(self):
        cfg = self.cfg("['data/raw/typo.csv']")
        row = next(i for i in audit.collect(cfg) if i.label == 'analysis inputs')
        self.assertFalse(row.ok)
        self.assertFalse(row.fatal)
        self.assertIn('data/raw/typo.csv', row.lines[0])
        code, out, _ = self.cli('analysis')
        self.assertIn('data/raw/typo.csv: matches no file', out)
        unit = analysis.status_json(cfg)['units'][0]
        self.assertEqual(unit['unmatched'], [{'dep': 'data/raw/typo.csv', 'why': 'nothing'}])

    def test_a_missing_input_folder_is_named(self):
        cfg = self.cfg(inputs="{'prep': '../nowhere'}")
        self.assertEqual([(d, why) for _, d, why in analysis.unmatched(cfg)],
                         [('prep:data/derived/panel.csv', 'no-folder')])
        code, out, _ = self.cli('data', 'inputs')
        self.assertEqual(code, 1)
        self.assertIn('OCTAVO_INPUT_PREP', out)

    # -- 宣言と場所 -------------------------------------------------------
    def test_a_dep_in_an_input_is_watched(self):
        cfg = self.cfg()
        u = analysis.units(cfg)[0]
        self.assertEqual([p.resolve() for p in u.deps],
                         [(self.prep / 'data/derived/panel.csv').resolve()])
        self.assertEqual(u.unmatched, ())
        before = u.digest()
        (self.prep / 'data/derived/panel.csv').write_text('a\n9\n', encoding='utf-8')
        self.assertNotEqual(analysis.units(cfg)[0].digest(), before)

    def test_the_environment_moves_an_input(self):
        other = self.top / 'elsewhere'
        (other / 'data' / 'derived').mkdir(parents=True)
        (other / 'data' / 'derived' / 'panel.csv').write_text('a\n', encoding='utf-8')
        cfg = self.cfg()
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(other)}):
            from octavo import inputs
            got = inputs.declared(cfg)['prep']
            self.assertEqual(got.path, other.resolve())
            self.assertTrue(got.from_env)
            self.assertEqual(analysis._env(cfg)['OCTAVO_INPUT_PREP'], str(other.resolve()))
        self.assertEqual(analysis._env(cfg)['OCTAVO_INPUT_PREP'], str(self.prep.resolve()))

    def test_a_copy_inside_the_project_comes_first(self):
        """再現パッケージの形。設定の `../prep` がそこにあっても、中の写しを読む。"""
        (self.d / 'inputs' / 'prep').mkdir(parents=True)
        from octavo import inputs
        self.assertEqual(inputs.declared(self.cfg())['prep'].path,
                         (self.d / 'inputs' / 'prep').resolve())

    def test_names_that_could_be_a_drive_are_refused(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            self.cfg(inputs="{'c': '../prep'}")
        from octavo import inputs
        self.assertEqual(inputs.split('C:/data/x.csv', {}), (None, 'C:/data/x.csv'))
        self.assertEqual(inputs.split('prep:data/x.csv', {'prep': 1}), ('prep', 'data/x.csv'))
        self.assertEqual(inputs.split('prep:data/x.csv', {}), ('?prep', 'data/x.csv'))

    def test_the_cli_prints_one_folder_for_the_helper(self):
        self.cfg()
        code, out, _ = self.cli('data', 'inputs', 'prep')
        self.assertEqual((code, Path(out.strip())), (0, self.prep.resolve()))
        code, _, err = self.cli('data', 'inputs', 'nope')
        self.assertEqual(code, 1)
        self.assertIn('nope', err)
        code, out, _ = self.cli('data', 'inputs', '--json')
        row = json.loads(out)['inputs'][0]
        self.assertEqual((row['name'], row['exists'], row['project'], row['env']),
                         ('prep', True, False, 'OCTAVO_INPUT_PREP'))

    def test_a_stale_analysis_in_the_other_project_is_reported_not_run(self):
        (self.prep / 'analysis').mkdir()
        (self.prep / 'analysis' / 'clean.qmd').write_text('---\ntitle: c\n---\n', encoding='utf-8')
        write_config(self.prep, 
            "CONFIG = {'lang': 'en', 'analysis': ['analysis/*.qmd']}\n", encoding='utf-8')
        self.cfg()
        with unittest.mock.patch('octavo.analysis.render') as render:
            code, out, _ = self.cli('analysis')
        render.assert_not_called()
        self.assertIn('analysis/clean.qmd there has changed', out)

    # -- 記録 -------------------------------------------------------------
    def test_the_record_holds_only_the_input_files_in_deps(self):
        cfg = self.cfg()
        n, p = dataset.write(cfg)
        doc = json.loads(p.read_text(encoding='utf-8'))
        self.assertEqual(n, 2)
        self.assertEqual(doc['inputs']['prep']['path'], '../prep')
        self.assertEqual(list(doc['inputs']['prep']['files']), ['data/derived/panel.csv'])
        self.assertEqual(dataset.compare(cfg), [])
        (self.prep / 'data/derived/panel.csv').write_text('a\n1\n2\n', encoding='utf-8')
        self.assertEqual([(x.kind, x.path) for x in dataset.compare(cfg)],
                         [('changed', 'prep:data/derived/panel.csv')])
        code, out, _ = self.cli('data', 'status')
        self.assertEqual(code, 1)
        self.assertIn('prep:data/derived/panel.csv', out)

    @unittest.skipUnless(shutil.which('git'), 'git がない')
    def test_the_commit_of_the_other_project_is_recorded(self):
        def git(*a):
            subprocess.run(['git', '-C', str(self.prep), '-c', 'user.name=t', '-c', 'user.email=t@example.com',
                            *a], check=True, capture_output=True)
        git('init', '-q')
        (self.prep / 'README.md').write_text('x\n', encoding='utf-8')
        git('add', 'README.md')
        git('commit', '-q', '-m', 'one')
        cfg = self.cfg()
        _, p = dataset.write(cfg)
        row = json.loads(p.read_text(encoding='utf-8'))['inputs']['prep']
        self.assertRegex(row['commit'], r'^[0-9a-f]{40}$')
        self.assertNotIn('modified', row)

    def test_derived_data_can_be_left_out_of_the_record(self):
        (self.d / 'data' / 'derived' / 'made.csv').write_text('m\n', encoding='utf-8')
        cfg = self.cfg()
        dataset.write(cfg)                        # 派生データも入った記録
        self.assertIn('derived/made.csv', dataset.read(cfg)[1])
        cfg = self.cfg(more=" 'data_hash_derived': False,\n")
        (self.d / 'data' / 'derived' / 'made.csv').write_text('changed\n', encoding='utf-8')
        self.assertEqual(dataset.compare(cfg), [])       # 古い記録の derived/ も比べない
        self.assertEqual(sorted(dataset.scan(cfg)), ['raw/own.csv'])

    def test_check_does_not_reread_files_that_have_not_changed(self):
        cfg = self.cfg()
        dataset.write(cfg)
        with unittest.mock.patch('octavo.dataset.sha256', wraps=dataset.sha256) as read:
            self.assertEqual(dataset.compare(cfg, fast=True), [])
            self.assertEqual(read.call_count, 0)
            (self.d / 'data' / 'raw' / 'own.csv').write_text('b\n2\n3\n', encoding='utf-8')
            self.assertEqual([x.path for x in dataset.compare(cfg, fast=True)], ['raw/own.csv'])
            self.assertEqual(read.call_count, 1)
            dataset.compare(cfg)                  # octavo data status は全部読む
            self.assertEqual(read.call_count, 3)

    # -- ヘルパー ---------------------------------------------------------
    def test_the_python_helper_finds_the_file(self):
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.prep)}):
            r = run_helper(self.d, 'print(ov_input("prep", "data/derived/panel.csv"))\n'
                                   'print(ov_input("prep"))\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([Path(x) for x in r.stdout.split()],
                         [(self.prep / 'data/derived/panel.csv').resolve(), self.prep.resolve()])
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.prep)}):
            r = run_helper(self.d, 'ov_input("prep", "data/derived/zz.csv")\n')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("has no data/derived/zz.csv", r.stderr)
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.top / 'nowhere')}):
            r = run_helper(self.d, 'ov_input("prep")\n')
        self.assertIn('OCTAVO_INPUT_PREP', r.stderr)

    def test_the_python_helper_reads_a_copy_in_the_package(self):
        (self.d / 'inputs' / 'prep').mkdir(parents=True)
        (self.d / 'inputs' / 'prep' / 'x.csv').write_text('x\n', encoding='utf-8')
        r = run_helper(self.d, 'print(ov_input("prep", "x.csv"))\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Path(r.stdout.strip()), (self.d / 'inputs/prep/x.csv').resolve())

    @unittest.skipUnless(shutil.which('Rscript'), 'R がない')
    def test_the_r_helper_finds_the_file(self):
        helper = ROOT / 'templates' / 'analysis' / 'common' / 'analysis' / 'octavo.R'
        code = (f'source("{helper.as_posix()}"); cat(ov_input("prep", "data/derived/panel.csv"), "\\n"); '
                'cat(tryCatch(ov_input("prep", "zz.csv"), error = function(e) conditionMessage(e)), "\\n"); '
                'cat(tryCatch(ov_input("other"), error = function(e) conditionMessage(e)), "\\n")')
        env = {**os.environ, 'OCTAVO_ROOT': str(self.d), 'OCTAVO_INPUT_PREP': str(self.prep),
               'PATH': os.pathsep.join(p for p in os.environ.get('PATH', '').split(os.pathsep)
                                       if not (Path(p) / 'octavo').exists()
                                       or Path(shutil.which('Rscript')).parent == Path(p))}
        r = subprocess.run(['Rscript', '-e', code], cwd=str(self.d), env=env, capture_output=True,
                           text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.strip().split('\n')
        self.assertEqual(Path(lines[0].strip()).resolve(), (self.prep / 'data/derived/panel.csv').resolve())
        self.assertIn('has no zz.csv', lines[1])
        self.assertIn('OCTAVO_INPUT_OTHER', lines[2])

    # -- 再現パッケージ ---------------------------------------------------
    def test_the_package_takes_input_files_only_when_asked(self):
        (self.prep / 'analysis').mkdir()
        (self.prep / 'analysis' / 'clean.qmd').write_text('---\ntitle: c\n---\n', encoding='utf-8')
        (self.prep / 'data' / 'HASHES.json').write_text('{"files": {}}\n', encoding='utf-8')
        write_config(self.prep, 
            "CONFIG = {'lang': 'en', 'analysis': ['analysis/*.qmd']}\n", encoding='utf-8')
        cfg = self.cfg()
        dataset.write(cfg)
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_LANG': 'en'}):
            res = bundle.replication(cfg, self.top / 'without')
            out = self.top / 'without'
            self.assertFalse((out / 'inputs/prep/data/derived/panel.csv').exists())
            self.assertTrue((out / 'inputs/prep/analysis/clean.qmd').is_file())
            self.assertTrue((out / 'inputs/prep/data/HASHES.json').is_file())
            self.assertIn('prep', json.loads((out / 'data/HASHES.json').read_text(encoding='utf-8'))['inputs'])
            self.assertTrue(any('--with-raw-data' in line and 'prep' in line for line in res.report), res.report)
            self.assertIn('inputs/prep/', (out / 'README.md').read_text(encoding='utf-8'))
            bundle.replication(cfg, self.top / 'with', with_raw=True)
        out = self.top / 'with'
        self.assertTrue((out / 'inputs/prep/data/derived/panel.csv').is_file())
        self.assertFalse((out / 'inputs/prep/data/derived/unused.csv').exists())
        # パッケージの中では、入力は中の写し
        from octavo import inputs
        self.assertEqual(inputs.declared(config.load(out / 'octavo.toml'))['prep'].path,
                         (out / 'inputs/prep').resolve())

    def test_standalone_reads_the_copy_by_a_plain_path(self):
        from octavo import standalone
        dirs = {'values': 'assets/values', 'figures': 'assets/figures', 'tables': 'assets/tables'}

        def conv(lang, code):
            return standalone.convert(f'---\ntitle: t\n---\n\n```{{{lang}}}\n{code}\n```\n', dirs, 1,
                                      lambda name: '').text
        self.assertIn('read.csv(file.path("..", "inputs", "prep", "data", "derived", "panel.csv"))',
                      conv('r', 'd <- read.csv(ov_input("prep", "data/derived/panel.csv"))'))
        self.assertIn('Path("..") / "inputs" / "prep" / "x.csv"',
                      conv('python', 'd = pd.read_csv(ov_input("prep", "x.csv"))'))
        self.assertIn('ov_input(which, "x.csv")', conv('r', 'd <- read.csv(ov_input(which, "x.csv"))'))


class DataTrack(unittest.TestCase):
    def test_a_file_under_data_is_let_through_gitignore(self):
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = make_project(d / 'p', docs=(), legacy=False, example=False)
        (p / 'data/raw/sub').mkdir(parents=True, exist_ok=True)
        (p / 'data/raw/x.csv').write_text('a,b\n', encoding='utf-8')
        (p / 'data/raw/sub/y.csv').write_text('c\n', encoding='utf-8')
        with contextlib.redirect_stdout(io.StringIO()):
            code = cli.main(['data', 'track', 'data/raw/x.csv', 'data/raw/sub/y.csv',
                             '-c', str(p / 'octavo.toml')])
        self.assertEqual(code, 0)
        gi = (p / '.gitignore').read_text(encoding='utf-8').split('\n')
        for want in ('!data/raw/x.csv', '!data/raw/sub/', 'data/raw/sub/*', '!data/raw/sub/y.csv'):
            self.assertIn(want, gi)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(['data', 'track', 'data/raw/x.csv',
                                       '-c', str(p / 'octavo.toml')]), 0)
        self.assertEqual(gi.count('!data/raw/x.csv'), 1)             # 2度書かない
        if shutil.which('git'):
            subprocess.run(['git', 'init', '-q'], cwd=str(p), check=True)
            for f in ('data/raw/x.csv', 'data/raw/sub/y.csv'):
                r = subprocess.run(['git', 'check-ignore', '-q', f], cwd=str(p))
                self.assertEqual(r.returncode, 1, f)             # 除外されていない
            (p / 'data/raw/z.csv').write_text('z\n', encoding='utf-8')
            self.assertEqual(subprocess.run(['git', 'check-ignore', '-q', 'data/raw/z.csv'],
                                            cwd=str(p)).returncode, 0)

    def test_a_file_outside_data_is_refused(self):
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = make_project(d / 'p', docs=(), legacy=False, example=False)
        (p / 'notes.txt').write_text('x', encoding='utf-8')
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cli.main(['data', 'track', 'notes.txt',
                                       '-c', str(p / 'octavo.toml')]), 1)


@unittest.skipUnless(HAVE_PANDOC and shutil.which('typst'), 'pandoc と typst が要る')
class AppendixAfterReferences(unittest.TestCase):
    """講義ノートの付録: 本文→参考文献→付録（A-1 から）。別の PDF にもなる。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.p = make_project(self.d / 'p', docs=(('lecture', 'lec'),), legacy=False, example=True)
        self.src = self.p / 'docs/lec/lec.md'
        self.src.write_text(self.src.read_text(encoding='utf-8')
                            + '\n# 追加の資料 {.appendix}\n\n付録の本文です [@yamada2020]。\n', encoding='utf-8')

    def build(self, *front):
        text = self.src.read_text(encoding='utf-8')
        for line in front:
            text = text.replace('\noutputs:', f'\n{line}\noutputs:', 1)
        self.src.write_text(text, encoding='utf-8')
        cfg = config.load(self.p / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('lec'), 'typst', citations=False, offline=True,
                            do_compile=True)
        self.assertTrue(r.ok, '\n'.join(r.report))
        return cfg, r

    def text(self, pdf):
        return subprocess.run(['pdftotext', '-enc', 'UTF-8', '-layout', str(pdf), '-'],
                              capture_output=True, text=True, encoding='utf-8').stdout

    def pages(self, pdf):
        out = subprocess.run(['pdfinfo', str(pdf)], capture_output=True, text=True).stdout
        return int(re.search(r'Pages:\s+(\d+)', out).group(1))

    @unittest.skipUnless(shutil.which('pdftotext') and shutil.which('pdfinfo'), 'poppler が要る')
    def test_the_appendix_is_a_pdf_of_its_own_with_its_own_page_numbers(self):
        cfg, r = self.build()
        main = r.compiled
        app = main.with_name('lec-appendix.pdf')
        self.assertTrue(app.is_file(), r.report)
        self.assertIn('追加の資料', self.text(app))
        self.assertNotIn('追加の資料', self.text(main.with_suffix('.pdf')).split('目次')[-1][-400:])
        self.assertIn('A-1', self.text(app))
        # 本文のほうは付録を含まない
        self.assertNotIn('付録の本文です', self.text(main))

    @unittest.skipUnless(shutil.which('pdftotext'), 'poppler が要る')
    def test_one_pdf_when_not_separate(self):
        cfg, r = self.build('appendix_separate: false')
        self.assertFalse(r.compiled.with_name('lec-appendix.pdf').exists())
        text = self.text(r.compiled)
        self.assertIn('付録の本文です', text)
        self.assertIn('A-1', text)

    def body_of(self, r):
        typ = r.outputs[0].read_text(encoding='utf-8')
        return typ[typ.index('#show: octavo-crossref-rules.with('):]

    def test_the_old_order_is_kept_by_a_setting(self):
        self.src.write_text(self.src.read_text(encoding='utf-8').replace(
            '\noutputs:', '\nappendix_after_references: false\noutputs:', 1), encoding='utf-8')
        cfg = config.load(self.p / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('lec'), 'typst', citations=True, offline=True)
        body = self.body_of(r)
        self.assertLess(body.index('#show: octavo-appendix'), body.index('<refs>'))
        self.assertFalse(r.compiled)

    def test_the_references_are_placed_before_the_appendix(self):
        cfg = config.load(self.p / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('lec'), 'typst', citations=True, offline=True)
        body = self.body_of(r)
        self.assertLess(body.index('<refs>'), body.index('#show: octavo-appendix'))
        self.assertEqual(body.count('<refs>'), 1)             # 末尾に2つ目を作らない

    def test_no_references_heading_when_nothing_is_cited(self):
        self.src.write_text(re.sub(r'\[?@\w+\]?', 'x', self.src.read_text(encoding='utf-8')),
                            encoding='utf-8')
        cfg = config.load(self.p / 'octavo.toml')
        r = build.build_one(cfg, cfg.document('lec'), 'typst', citations=True, offline=True)
        self.assertNotIn('<refs>', self.body_of(r))


class SlideNumbering(unittest.TestCase):
    """スライドは節の番号を出さないので、図表は通し番号（プリントも作るなら、その番号に合わせる）。"""

    def make(self, outputs):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = make_project(d / 'p', docs=(('slides', 'talk'),), legacy=False, example=False)
        src = p / 'docs/talk/talk.md'
        text = src.read_text(encoding='utf-8').replace('outputs: [slides]', f'outputs: [{outputs}]')
        src.write_text(text, encoding='utf-8')
        return config.load(p / 'octavo.toml')

    def test_a_deck_alone_counts_straight_through(self):
        cfg = self.make('slides')
        doc = cfg.document('talk')
        ctx = Ctx(cfg=cfg, backend=be.get('typst-slides'), out_dir=Path('.'), profile=doc.profile,
                  document=doc)
        self.assertEqual(ctx.numbering_mode(), 'document')

    def test_numbers_set_in_the_config_win(self):
        cfg = self.make('slides')
        cfg._v['crossref_numbering'] = 'section'
        doc = cfg.document('talk')
        ctx = Ctx(cfg=cfg, backend=be.get('typst-slides'), out_dir=Path('.'), profile=doc.profile,
                  document=doc)
        self.assertEqual(ctx.numbering_mode(), 'section')

    def test_numbered_slides_keep_the_old_default(self):
        cfg = self.make('slides')
        cfg._v['slides_numbering'] = '1.1'
        doc = cfg.document('talk')
        ctx = Ctx(cfg=cfg, backend=be.get('typst-slides'), out_dir=Path('.'), profile=doc.profile,
                  document=doc)
        self.assertEqual(ctx.numbering_mode(), 'section')

    def test_the_crossref_rules_skip_captionless_figures(self):
        text = (paths.templates_dir() / 'typst/crossref.typ').read_text(encoding='utf-8')
        self.assertIn('it.caption == none and not it.has("label")', text)


class PriorworkConnection(unittest.TestCase):
    def test_the_json_says_which_collections_connect_the_project(self):
        from octavo import cli
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = make_project(d / 'p', docs=(), legacy=False, example=False)
        cfgp = add_config(p / 'octavo.toml', zotero_collection='Main', zotero_linked=['A', 'B'])
        out = io.StringIO()
        with contextlib.redirect_stdout(out), unittest.mock.patch.dict(
                os.environ, {'HOME': str(d), 'ZOTERO_API_KEY': '', 'ZOTERO_USER_ID': ''}):
            cli.main(['priorwork', '--json', '-c', str(cfgp)])
        got = json.loads(out.getvalue())['connection']
        self.assertEqual(got['main'], ['Main'])
        self.assertEqual(got['linked'], ['A', 'B'])
        self.assertFalse(got['zotero_key'])
        self.assertFalse(got['inbox_exists'])


class TidierProject(unittest.TestCase):
    """文献は literature/ にまとめる。writing は notes/writing/（前からの writing/ も読む）。"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def test_a_new_project_keeps_the_bib_in_literature(self):
        scaffold.init(self.d / 'p', quiet=True)
        self.assertTrue((self.d / 'p/literature/literature.bib').is_file())
        self.assertFalse((self.d / 'p/literature.bib').exists())
        cfg = config.load(self.d / 'p/octavo.toml')
        self.assertEqual(Path(cfg['bib_file']).relative_to(cfg.root).as_posix(), 'literature/literature.bib')

    def test_an_older_project_keeps_working_with_the_bib_at_the_root(self):
        p = make_project(self.d / 'p', docs=(), example=False)           # legacy: ルートの literature.bib
        (p / 'octavo.toml').write_text(
            (p / 'octavo.toml').read_text(encoding='utf-8').replace("    'bib_file': 'literature.bib',      #", "    #"),
            encoding='utf-8')
        cfg = config.load(p / 'octavo.toml')
        self.assertEqual(Path(cfg['bib_file']), (p / 'literature.bib').resolve())    # 既定のまま

    def test_writing_in_notes_wins_over_the_older_folder(self):
        from octavo import writing
        root = self.d / 'p'
        for where, text in (('writing', '## old\n'), ('notes/writing', '## new\n## more\n')):
            f = root / where / 'rules' / 'style.md'
            f.parent.mkdir(parents=True)
            f.write_text(text, encoding='utf-8')
        (root / 'writing/rules/legacy.md').write_text('## only old\n', encoding='utf-8')
        with unittest.mock.patch.object(writing, 'user_dir', lambda: self.d / 'nowhere'):
            got = writing.collect(root)['rules']
        by = {Path(r['path']).name: r for r in got}
        self.assertEqual(set(by), {'style.md', 'legacy.md'})
        self.assertEqual(by['style.md']['entries'], 2)                    # notes/writing/ のほう
        self.assertIn('notes', by['style.md']['path'])


class ClaudeMdSize(unittest.TestCase):
    """開発用の申し送り（CLAUDE.md）は今の状態だけを持ち、履歴は DECISIONS.md に置く。

    肥大すると毎回の読み込みが重くなるので、上限を超えたら整理する（リリースごとに見直す）。
    公開用ツリーにはどちらのファイルも無いので、そのときは飛ばす。
    """
    LIMIT = 800

    @unittest.skipUnless((ROOT / 'CLAUDE.md').exists(), '開発用の checkout ではない')
    def test_claude_md_stays_small(self):
        n = len((ROOT / 'CLAUDE.md').read_text(encoding='utf-8').splitlines())
        self.assertLessEqual(n, self.LIMIT,
                             f'CLAUDE.md is {n} lines: move history to DECISIONS.md and tidy it')

    @unittest.skipUnless((ROOT / 'CLAUDE.md').exists() and (ROOT / '.git').exists() and shutil.which('git'),
                         '開発用の git の checkout ではない')
    def test_the_history_is_not_published(self):
        out = subprocess.run(['git', '-C', str(ROOT), 'check-attr', 'export-ignore', '--',
                              'CLAUDE.md', 'DECISIONS.md'],
                             capture_output=True, text=True, encoding='utf-8', check=True).stdout
        self.assertEqual([l for l in out.splitlines() if not l.endswith(': set')], [])


if __name__ == '__main__':
    unittest.main(verbosity=2)
