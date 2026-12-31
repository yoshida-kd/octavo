# -*- coding: utf-8 -*-
"""octavo build: conversion, cross-references, figures and tables."""
from __future__ import annotations

import difflib
import gzip
import importlib.util
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
import zipfile
from pathlib import Path

import twin
from suite.common import (
    add_config, ded, HAVE_PANDOC, Made, make_project, pdf_words, ROOT, rust_octavo, RustMoved, RustPlay,
    usual_style,
)
from suite.settings import RustConfigSet
from suite.submitting import RustExtract


class TheoremBlocksBuilt(unittest.TestCase):
    """Built theorem blocks across Typst handout, slides, LaTeX, Word, and extract."""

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

    BASE_TOML = ('lang = "ja"\n\n[documents.notes]\nsrc = "lectures/notes.md"\n'
                 'profile = "handout"\ntargets = ["typst", "typst-slides"]\n'
                 'split_slides = true\n')

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'lectures').mkdir()
        (self.d / 'lectures' / 'notes.md').write_text(self.BODY, encoding='utf-8')
        (self.d / 'octavo.toml').write_text(self.BASE_TOML, encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_typst_handout_and_compile(self):
        r = self.run_octavo('build', 'notes', '--to', 'typst', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = Path(res['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('first-section: 0', typ)
        self.assertIn('#octavo-theorem("case", [論点], lang: "ja", title: [なぜか])[', typ)
        self.assertIn('] <question-why>', typ)
        self.assertIn('numbered: false', typ)
        self.assertIn('#octavo-session("first", title: "第1回")', typ)
        self.assertIn('#show: octavo-appendix', typ)
        self.assertIn('#octavo-restate(word: [論点], lang: "ja", target: <question-why>, '
                      'number: "1.1"', typ)
        # Session markers force page breaks, so top headings do not add their own.
        self.assertIn('pagebreak: none', typ)
        compiled = Path(res['compiled'])
        self.assertTrue(compiled.is_file())
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(compiled), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('論点 1.1', text)
            self.assertIn('ガイダンス', text)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_latex_handout(self):
        r = self.run_octavo('build', 'notes', '--to', 'latex',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        tex = Path(res['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('\\begin{question}[なぜか]\\label{question-why}', tex)
        self.assertIn('\\newtheorem{question}[case]{論点}', tex)
        self.assertIn('\\setcounter{section}{-1}', tex)
        self.assertIn('\\appendix', tex)
        self.assertIn('論点\\ref{question-why}', tex)

    def test_session_deck_numbers_and_appendix_heading(self):
        r = self.run_octavo('build', 'notes-first', '--to', 'typst-slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = Path(res['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('#show: octavo-appendix.with(heading-numbering: none, page-numbers: false)', typ)
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(res['compiled']), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('論点 1.1', text)
            self.assertIn('2026 年 10 月 8 日', text)
            self.assertIn('論点集', text)
            self.assertNotIn('0.1', text)
        (self.d / 'octavo.toml').write_text('slides_numbering = "1.1"\n' + self.BASE_TOML,
                                            encoding='utf-8')
        r2 = self.run_octavo('build', 'notes-first', '--to', 'typst-slides',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        typ2 = Path(json.loads(r2.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('#show: octavo-appendix.with(page-numbers: false)\n', typ2)

    def test_session_outputs_name_what_they_are(self):
        """Session slides/scripts use <doc>-slides-<key> / <doc>-notes-<key>."""
        out = self.d / 'build' / 'slides'
        out.mkdir(parents=True, exist_ok=True)
        legacy = out / 'notes-first.pdf'
        stale = out / 'notes-slides-gone.pdf'
        legacy.write_bytes(b'old')
        stale.write_bytes(b'old')
        r = self.run_octavo('build', 'notes', '--to', 'typst-slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertEqual(Path(res['outputs'][0]).name, 'notes-slides-first.typ')
        self.assertFalse(legacy.exists())
        self.assertFalse(stale.exists())
        self.assertTrue((out / 'notes-slides-first.typ').is_file())

        r_notes = self.run_octavo('build', 'notes-first', '--to', 'typst-notes',
                                  '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_notes.returncode, 0, r_notes.stdout + r_notes.stderr)
        self.assertEqual(Path(json.loads(r_notes.stdout)['results'][0]['outputs'][0]).name,
                         'notes-notes-first.typ')

        (self.d / 'deck.md').write_text('## Slide\n\nBody.\n', encoding='utf-8')
        (self.d / 'octavo.toml').write_text(
            self.BASE_TOML + '\n[documents.deck]\nsrc = "deck.md"\nprofile = "slides"\n'
            'targets = ["typst-slides", "typst-notes"]\n', encoding='utf-8')
        r_deck = self.run_octavo('build', 'deck', '--to', 'slides,script',
                                 '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_deck.returncode, 0, r_deck.stdout + r_deck.stderr)
        names = {x['target']: Path(x['outputs'][0]).name for x in json.loads(r_deck.stdout)['results']}
        self.assertEqual(names, {'typst-slides': 'deck.typ', 'typst-notes': 'deck-notes.typ'})

    def test_extract_cuts_sessions_and_reports_json(self):
        r = self.run_octavo('extract', 'notes', '--json', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout.strip().splitlines()[-1])
        self.assertTrue(res['ok'])
        self.assertEqual([m['key'] for m in res['made']], ['first', 'A'])
        table = json.loads(Path(res['table']).read_text(encoding='utf-8'))
        s = table['sessions'][0]
        self.assertEqual(s['key'], 'first')
        self.assertGreater(s['first'], table['body'] - 1)
        self.assertEqual(s['shown_first'], str(s['first'] - table['body'] + 1))
        first_pdf = Path(res['made'][0]['pdf'])
        self.assertTrue(first_pdf.is_file())
        self.assertEqual(first_pdf.name, 'notes-first.pdf')

        r_bad = self.run_octavo('extract', 'notes', '--json', '--offline', '-s', 'nope')
        self.assertNotEqual(r_bad.returncode, 0)
        bad = json.loads(r_bad.stdout.strip().splitlines()[-1])
        self.assertFalse(bad['ok'])
        self.assertIn('nope', bad['error'])

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_word_writes_the_numbers(self):
        r = self.run_octavo('build', 'notes', '--to', 'docx',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        docx = Path(json.loads(r.stdout)['results'][0]['outputs'][0])
        text = subprocess.run(['pandoc', str(docx), '-t', 'plain'], capture_output=True,
                              text=True, encoding='utf-8').stdout
        self.assertIn('論点1.1（なぜか）', text)
        self.assertIn('付録A', text)

    def test_theorem_envs_in_the_config_does_not_crash_the_build(self):
        (self.d / 'octavo.toml').write_text(
            self.BASE_TOML + '\n[theorem_envs]\ncase = "事例"\nnb = "注意"\n', encoding='utf-8')
        r = self.run_octavo('build', 'notes', '--to', 'typst',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('#octavo-theorem',
                      Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8'))
        if HAVE_PANDOC:
            r2 = self.run_octavo('build', 'notes', '--to', 'latex',
                                 '--no-analysis', '--no-citations', '--offline', '--json')
            self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
            self.assertIn('\\begin{question}',
                          Path(json.loads(r2.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8'))

    def test_a_paper_body_imports_the_block_functions(self):
        (self.d / 'paper.md').write_text('::: {.case #case-a}\nx\n:::\n', encoding='utf-8')
        (self.d / 'octavo.toml').write_text(
            self.BASE_TOML + '\n[documents.paper]\nsrc = "paper.md"\nprofile = "paper"\n',
            encoding='utf-8')
        r = self.run_octavo('build', 'paper', '--to', 'typst',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        body = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertTrue(body.startswith('#import "crossref.typ": octavo-theorem'))


@unittest.skipUnless(os.environ.get('CI') and sys.platform in ('darwin', 'win32'), 'for the macOS and Windows of the CI')
class FontNames(unittest.TestCase):
    """The fonts of the layouts are seen by Typst on a Mac and on Windows under the names Octavo writes (after setup.sh / setup.ps1)."""

    def test_the_usual_fonts_are_seen(self):
        src = (ROOT / 'rust' / 'src' / 'build' / 'layout.rs').read_text(encoding='utf-8')
        lists = re.findall(r'const FONT_(?:SERIF|SANS): .*?= \((.*?)\);', src, re.S)
        self.assertEqual(len(lists), 2)
        want = set(re.findall(r'"([^"]+)"', ' '.join(lists)))
        if sys.platform == 'darwin':
            want -= {'Yu Mincho', 'Yu Gothic'}
        else:                       # (Yu Mincho comes with the Japanese language features only)
            want -= {'Hiragino Mincho ProN', 'Hiragino Kaku Gothic ProN', 'Yu Mincho', 'Noto Serif CJK JP', 'Noto Sans CJK JP'}
        seen = subprocess.run([str(rust_octavo()), 'typst-fonts'], capture_output=True, text=True, encoding='utf-8').stdout
        self.assertEqual(sorted(want - {x.strip() for x in seen.splitlines()}), [])


class FontsByLanguage(unittest.TestCase):
    """What the Rust octavo would fetch where the system has no font: by the language of the project (rust/src/fontget.rs)."""

    def test_only_what_the_project_needs(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        exe = str(rust_octavo())
        with tempfile.TemporaryDirectory() as tmp:
            env = {**os.environ, 'TYPST_IGNORE_SYSTEM_FONTS': '1', 'XDG_CACHE_HOME': str(Path(tmp) / 'cache'), 'LOCALAPPDATA': str(Path(tmp) / 'cache'),
                   'HOME': tmp, 'OCTAVO_LANG': 'en'}
            env.pop('TYPST_FONT_PATHS', None)

            def run(root, *args):
                return subprocess.run([exe, *args], cwd=root, env=env, check=True, capture_output=True, text=True, encoding='utf-8').stdout

            ja = ['Inter', 'BIZ UDGothic', 'BIZ UDMincho']
            for lang, wanted in (('en', ['Inter']), ('ja', ja)):
                run(tmp, 'init', lang, '--lang', lang)
                root = Path(tmp) / lang
                run(root, 'new', 'paper', 'x')
                run(root, 'template', 'copy', 'handout/handout.typ')     # it has Japanese in it
                self.assertEqual(json.loads(run(root, 'font-cache'))['missing'], wanted, lang)
            root = Path(tmp) / 'en'
            fig = root / 'figures' / 'f.typ'
            fig.parent.mkdir(exist_ok=True)
            fig.write_text('#set text(font: "New Computer Modern")\nx\n', encoding='utf-8')
            self.assertEqual(json.loads(run(root, 'font-cache'))['missing'], ['Inter', 'New Computer Modern'])
            md = root / 'docs' / 'x' / 'x.md'
            md.write_text(md.read_text(encoding='utf-8') + '\n図\n', encoding='utf-8')
            self.assertEqual(json.loads(run(root, 'font-cache'))['missing'], [*ja, 'New Computer Modern'])
            # outside a project: all the layouts use
            self.assertEqual(json.loads(run(tmp, 'font-cache'))['missing'], ja)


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
        exe = rust_octavo()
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


class RustBuildCommand(unittest.TestCase):
    """`octavo build --json`: the answer, the files and the PDFs of a lecture and a paper, as recorded."""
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
            RustBuildCommand.LECTURE.replace('@@ITEMS@@', items), encoding='utf-8')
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
                files[rel] = twin.words(pdf_words(p))
        return files

    def test_the_same_results_files_and_pdfs_as_python(self):
        self.same_as_python('en')

    def test_the_same_report_in_japanese(self):
        # the report lines are a person's text: in Japanese when the display language is
        self.same_as_python('ja')

    def same_as_python(self, lang: str):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        exe = rust_octavo()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        args = ['build', '--compile', '--json', '--no-analysis', '--offline']

        def one(mode: str) -> tuple:
            root = self.project(d / mode)
            env = dict(os.environ, OCTAVO_RUST=str(exe), OCTAVO_LANG=lang, TYPST_IGNORE_SYSTEM_FONTS='1')
            for _ in range(2):          # the second build reuses what the first kept
                code, out, err = self.run_build([str(exe), *args], root, env)
                self.assertEqual(code, 0, out + err)
            return json.loads(out), self.snapshot(root)
        _, files = twin.check(self, one('rust'), [(d, '<d>')])
        self.assertIn('build/slides/lec-slides-w1.pdf', files)
        self.assertIn('build/pdf/paper.pdf', files)

    def test_settings_that_are_computed_are_refused_with_what_to_do(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        exe = rust_octavo()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = self.project(d / 'p')
        (root / 'octavo.toml').unlink()
        (root / 'octavo.config.py').write_text("CONFIG = dict(lang='en')\n", encoding='utf-8')
        for extra in ([], ['--json'], ['--to', 'word']):
            argv = [str(exe), 'build', '--compile', '--no-analysis', '--offline', *extra]
            code, _, err = self.run_build(argv, root, dict(os.environ, OCTAVO_LANG='en'))
            self.assertEqual(code, 1, extra)
            self.assertIn('write the values out', err)


class RustThroughPandoc(unittest.TestCase):
    """LaTeX, Beamer and Word from the Rust octavo (`build/pandoc_out.rs`, `prepare/tex.rs`): the
    same files and the same words as the Python CLI. pandoc converts in both; latexmk is a stand-in."""

    TEXT = """---
title: 題 & "quote"
subtitle: Sub
author: 佐藤 花子
date: 2026-10-14
@@FRONT@@
---

\\newcommand{\\R}{\\mathbb{R}}

@@ABSTRACT@@# はじめに {#sec-intro}

本文 [@smith2003; @sato2010, p. 3] と \\poscite{smith2003}。@fig-a と [-@fig-a]、@tbl-t、@eq-e、@question-q、
@sec-more を参照。値は {{n_obs}}。

![図の題 100% & _x_](../../assets/figures/fig-a.pdf){#fig-a}

::: {.figure-note}
出典: 何か。
:::

![二つ目](../../assets/figures/none.pdf){#fig-b width=50%}

: 表の題 $x$ & y {#tbl-t}

: 無い表 {#tbl-gone}

| a | b |
|---|---|
| 1 | 2 |

: 手で書いた表 {#tbl-hand}

::: {.figure-note}
注。
:::

$$ E = mc^2 $$ {#eq-e}

$$ a = b $$

::: {.question #question-q title="問い 50%"}
答えは何か。
:::

::: {.aside}
- 箇条から始まる
:::

\\newpage

## 深い見出し {#sec-more .on-slides}

::: {.slides-only}
スライドだけ。
:::

::: {.no-anonymous}
謝辞。
:::

::: notes
話すこと。
:::

::: {.restate #question-q}
:::

::: {.list-of .question .titles}
:::

### さらに

$\\R$ と続く。[^1]

[^1]: 脚注。

| x | y |
|---|---|
| 1 | 2 |
"""
    INLINE_APPENDIX = """
# 付録 {.appendix #sec-app}

@eq-f と @sec-app を。

$$ c = d $$ {#eq-f}

## 付録の節

おわり。
"""
    APPENDIX = """# 追加 {#sec-extra}

@sec-intro と @fig-a と @fig-x。

![付録の図](../../assets/figures/fig-a.pdf){#fig-x}
"""
    MAIN = '\\input{flags}\n\\input{crossref}\n% \\input{appendix}\n\\input{abstract}\\input{body}\n'
    BIB = ('@article{smith2003, author={Smith, Jean-Paul and Doe, Ann}, title={On things}, '
           'journal={J. of X}, year={2003}, volume={1}, pages={1--2}}\n'
           '@book{sato2010, author={佐藤, 花子}, title={本}, publisher={社}, year={2010}, langid={japanese}}\n')
    ALL = 'outputs: [tex, beamer, word]'

    def setUp(self):
        if not (shutil.which('cargo') and HAVE_PANDOC):
            self.skipTest('cargo と pandoc が要る')
        if os.name == 'nt':
            self.skipTest('the stand-ins are shell scripts')
        self.exe = rust_octavo()
        self.dir = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.bin = self.dir / 'bin'
        self.bin.mkdir()

    def stand_in(self, name: str, text: str) -> Path:
        p = self.bin / name
        p.write_text('#!/bin/sh\n' + text, encoding='utf-8')
        p.chmod(0o755)
        return p

    def project(self, dest: Path, front: str = ALL, paper: bool = False, main: str = '',
                lang: str = 'ja', text: str = '', **config) -> Path:
        root = make_project(dest, docs=(), analysis=False, legacy=False, example=False, lang=lang)
        for rel, body in (('assets/figures/fig-a.pdf', 'x'), ('assets/values/v.json', '{"n_obs": 1523}'),
                          ('assets/tables/t.tex', '% 注釈\n\\begin{tabular}{l}表\\end{tabular}\n'),
                          ('assets/tables/t.md', '| 列 |\n|----|\n| 1 |\n'),
                          ('literature/literature.bib', self.BIB)):
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            (root / rel).write_text(body, encoding='utf-8')
        add_config(root / 'octavo.toml', **config)
        d = root / 'docs' / 'd'
        d.mkdir(parents=True)
        body = text or self.TEXT + ('' if paper else self.INLINE_APPENDIX)
        (d / 'd.md').write_text(body.replace('@@FRONT@@', front).replace(
            '@@ABSTRACT@@', '# 要旨\n\n短い要旨 [@smith2003] と @fig-a。\n\n' if paper else ''), encoding='utf-8')
        if paper:
            (d / 'appendix.md').write_text(self.APPENDIX, encoding='utf-8')
        if main:
            (d / 'main.tex').write_text(main, encoding='utf-8')
        return root

    def snapshot(self, root: Path) -> dict:
        files = {}
        for p in sorted((root / 'build').rglob('*')):
            rel = p.relative_to(root).as_posix()
            if not p.is_file() or '.octavo-' in p.name:
                continue
            if p.suffix != '.docx':
                files[rel] = p.read_text(encoding='utf-8', errors='replace').replace(str(root), '<root>')
                continue
            with zipfile.ZipFile(p) as z:
                for n in z.namelist():
                    data = z.read(n)
                    if n == 'docProps/core.xml':        # when it was made
                        data = re.sub(rb'<dcterms:\w+ [^>]*>[^<]*', b'', data)
                    files[f'{rel}!{n}'] = data
        return files

    def compare(self, *args, display: str = 'en', code: int = 0, json_out: bool = True,
                path: str | None = None, **kw) -> dict:
        search = path or f'{self.bin}{os.pathsep}{os.environ["PATH"]}'

        def one(mode: str) -> dict:
            root = self.project(self.dir / mode / 'project', **kw)
            env = dict(os.environ, OCTAVO_LANG=display, PATH=search)
            r = subprocess.run([str(self.exe), 'build', '--no-analysis', '--offline', *(['--json'] if json_out else []), *args],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, code, r.stdout + r.stderr)
            got = {'stdout': r.stdout.replace(str(root), '<root>'),
                   'stderr': r.stderr.replace(str(root), '<root>'), **self.snapshot(root)}
            shutil.rmtree(root)
            return got
        got = one('rust')
        # a Word file says nothing of the machine it was made on, in its properties neither
        for name in got:
            if '.docx!' in name:
                for word in (str(ROOT), str(self.dir), str(Path.home()), 'octavo-', '.csl'):
                    self.assertNotIn(word.encode(), got[name], name)
        return twin.check(self, got, [(self.dir, '<d>')])

    def test_a_handout_a_deck_and_a_word_file(self):
        got = self.compare()
        tex = got['build/tex/d.tex']
        self.assertIn('\\begin{question}[問い 50\\%]\\label{question-q}', tex)
        self.assertIn('\\dotfill p.~\\pageref{question-q}', tex)       # not the unknown \\dotfillp
        self.assertIn('\\begin{equation}', tex)
        self.assertIn('\\begin{frame}', got['build/beamer/d.tex'])
        self.assertIn('build/word/d.docx!word/document.xml', got)

    def test_for_a_person_in_japanese(self):
        self.compare(display='ja', json_out=False)

    def test_in_english_and_anonymous(self):
        self.compare('--anonymous', front=self.ALL + '\nlang: en', lang='en')

    def test_the_settings_of_each_output(self):
        self.compare('--no-citations', crossref_numbering='document', first_section=0, pagebreak='section', toc=True,
                     latex_fontsize='12pt', latex_classoptions=['twoside'], beamer_theme='metropolis',
                     beamer_notes=True, beamer_toc=True, beamer_warn_lines=3, slide_level=2,
                     docx_track_changes_ready=True, slides_select='marked')
        self.compare(beamer_figure_captions=False, slide_deeper_headings='slide')

    def test_a_paper_with_its_main_tex(self):
        paper = dict(paper=True, front='outputs: [tex, word]')
        got = self.compare(main=self.MAIN, **paper)
        self.assertIn('\\anonymousfalse', got['build/tex/d/flags.tex'])
        self.assertIn('build/tex/d/abstract.tex', got)
        self.compare(main=self.MAIN.replace('% ', ''), **paper)          # the appendix in the same PDF
        self.compare(**paper)                                            # no main.tex yet

    def test_a_lecture_gets_a_deck_per_session(self):
        text = RustBuildCommand.LECTURE.replace('@@ITEMS@@', '- 項目').replace(
            'outputs: [pdf, slides, script]', self.ALL + '\nsessions: true')
        self.assertIn('build/beamer/d-slides-w1.tex', self.compare(text=text))

    def test_typesetting_with_latexmk(self):
        self.stand_in('latexmk', 'for a; do f=$a; done\necho pdf > "${f%.tex}.pdf"\n')
        self.assertIn('build/tex/d.pdf', self.compare('--compile'))
        self.compare('--compile', paper=True, main=self.MAIN, json_out=False)     # main.tex: the author's
        self.stand_in('latexmk', 'echo "the log"\necho bad >&2\nexit 12\n')
        self.assertIn('bad', self.compare('--compile', code=1)['stdout'])

    def test_what_is_converted_by_pandoc_whole(self):
        # TeX the Rust reader does not know: the Typst output goes through pandoc
        text = '---\ntitle: T\noutputs: [pdf]\n---\n\n# A\n\nText $\\mathbin{\\unknown} x$ [@smith2003].\n'
        self.assertIn('build/pdf/d.typ', self.compare(text=text))
        env = dict(os.environ, OCTAVO_LANG='en', PATH=str(self.bin))
        root = self.project(self.dir / 'alone', text=text)
        r = subprocess.run([str(self.exe), 'build', '--no-analysis', '--offline', '--json'], cwd=root, env=env,
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(json.loads(r.stdout).get('needs'), ['pandoc'], r.stdout + r.stderr)

    def test_without_pandoc_it_says_what_is_needed(self):
        got = self.compare(code=1, path=str(self.bin))
        self.assertEqual(json.loads(got['stdout'])['needs'], ['pandoc'])
        self.compare(code=1, path=str(self.bin), json_out=False)


class RustSelftest(unittest.TestCase):
    """What `octavo selftest` and `octavo reference-docx` say, as recorded."""

    def said(self, *args, lang: str = 'en') -> tuple:
        if not (shutil.which('cargo') and HAVE_PANDOC):
            self.skipTest('cargo と pandoc が要る')
        exe, d = rust_octavo(), Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        def one(mode: str) -> tuple:
            cwd = d / mode
            cwd.mkdir()
            env = dict(os.environ, OCTAVO_LANG=lang)
            r = subprocess.run([str(exe), *args], cwd=cwd, capture_output=True, text=True, encoding='utf-8', env=env)
            said = re.sub(r'\S*octavo-selftest-[^\s/\\]+', '<tmp>', r.stdout)
            # the size: the time in it is packed; on Windows the Python version ends its lines with CRLF
            said = re.sub(r'(\(|\.docx  \()[\d,]+(?= bytes\))' if os.name == 'nt' else r'(\.docx  \()[\d,]+', r'\1N', said)
            return r.returncode, said, r.stderr, sorted(p.name for p in cwd.iterdir())
        return twin.check(self, one('rust'), [(d, '<d>')])

    def test_selftest(self):
        for lang in ('en', 'ja'):
            rust = self.said('selftest', '--offline', '--csl', '', lang=lang)
            self.assertIn('[ok]', rust[1])
            self.assertNotIn('[NG]', rust[1])
        self.said('selftest', '--offline', '--csl', '', '--to', 'word,pdf')

    def test_reference_docx(self):
        self.assertEqual(self.said('reference-docx', 'look.docx')[3], ['look.docx'])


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

        def one(mode: str) -> tuple:
            root = d / mode
            self.project(root, {}, files=self.files())
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe),
                       TYPST_IGNORE_SYSTEM_FONTS='1')
            proc = subprocess.Popen([str(self.exe), 'preview-server'], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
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
            return ([[a.get('ok'), a.get('error', '').replace(str(root), '<root>')] for a in answers],
                    twin.words(words), twin.words(words2))
        got = twin.check(self, one('rust'), [(d, '<d>')])
        self.assertEqual([a[0] for a in got[0]], [True, True, False])
        self.assertIn('gamma', got[2])


class RustConversion(unittest.TestCase):
    """ビルドの Markdown -> Typst は Rust の octavo（mdconvert.py）、引用だけ pandoc。
    出るものは、文書全体を pandoc に通したときと同じ。使えないときは None（pandoc に戻る）。"""

    ARGS = ['-f', 'markdown+raw_attribute+east_asian_line_breaks', '-t', 'typst-citations',
            '--wrap=preserve', '--top-level-division=section', '--shift-heading-level-by=-1',
            '--lua-filter', '/x/citecache.lua', '--lua-filter', '/x/japanese.lua',
            '--bibliography', 'a.bib', '--csl', 'c.csl', '-M', 'lang=ja-JP',
            '--resource-path', 'a:b']

    def test_builds_give_pandocs_text(self):
        """The .typ files as recorded from whole documents through pandoc."""
        if not shutil.which('cargo'):
            self.skipTest('cargo がない')
        exe = rust_octavo()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        def one(mode: str) -> dict:
            files = {}
            for lang in ('ja', 'en'):
                root = make_project(d / mode / lang, docs=(('paper', 'paper'), ('slides', 'talk')),
                                    lang=lang, legacy=False)
                src = root / 'docs' / 'talk' / 'talk.md'
                # 冒頭の nocite: は本文の末尾の YAML ブロックになる（書誌は pandoc が足す）
                src.write_text(src.read_text(encoding='utf-8').replace(
                    '---\n', '---\nnocite: "@yamada2020"\n', 1), encoding='utf-8')
                env = dict(os.environ, OCTAVO_LANG='en')
                for _ in range(2):          # the second uses the citations kept
                    r = subprocess.run([str(exe), 'build', '--offline', '--no-analysis'], cwd=root,
                                       capture_output=True, text=True, encoding='utf-8', env=env)
                    self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                files.update({f'{lang}/{p.relative_to(root).as_posix()}': p.read_text(encoding='utf-8')
                              for p in (root / 'build').rglob('*.typ')})
            return files
        files = twin.check(self, one('rust'), [(d, '<d>')])
        self.assertIn('ja/build/pdf/paper/body.typ', files)
        self.assertIn('en/build/slides/talk.typ', files)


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
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        if os.name == 'nt':
            self.skipTest('PATH の差し替えにシンボリックリンクを使う')
        exe = str(rust_octavo())

        def one(name: str) -> dict:
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            root = make_project(d / 'p', docs=(), analysis=False, legacy=False, example=True)
            (root / 'docs' / 'm').mkdir(parents=True)
            (root / 'docs' / 'm' / 'm.md').write_text(self.MD, encoding='utf-8')
            opts = ['build', '--no-analysis', '--offline', '--json']
            env = dict(os.environ, OCTAVO_LANG='en')
            r = TypstWithoutPandoc._without_pandoc([exe, *opts, '--compile'], cwd=root, capture_output=True, text=True,
                                                   encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertTrue(json.loads(r.stdout)['ok'], r.stdout)
            files = {p.relative_to(root).as_posix(): p.read_text(encoding='utf-8')
                     for p in (root / 'build').rglob('*.typ')}
            self.assertTrue((root / 'build' / 'slides' / 'm.pdf').is_file())
            return files
        got = twin.check(self, one('rust'))
        self.assertEqual(sorted(got), ['build/pdf/m.typ', 'build/slides/m.typ'])
        text = got['build/pdf/m.typ']
        self.assertIn('The mean $bb(E) [Y]$ &', text)       # the words after a comment are kept
        self.assertNotIn('expectation', text)               # the remark behind a definition is not


class TypstWithoutPandoc(unittest.TestCase):
    """Typst のビルド（octavo build / preview-server）は、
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
                if not any(e.stem.lower() == 'pandoc' for e in entries):
                    out.append(d)
                    continue
                if os.name == 'nt':                       # its installer gives it a folder of its own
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

    def test_typst_builds_without_pandoc_match_pandoc(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if os.name == 'nt':
            self.skipTest('PATH の差し替えにシンボリックリンクを使う')
        exe = rust_octavo()
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        opts = dict(capture_output=True, text=True, encoding='utf-8')

        for label, lang, ja_filter in (('en', 'en', False), ('ja-with-lua', 'ja', True), ('ja-no-lua', 'ja', False)):
            def one(mode: str) -> dict:
                root = self._setup_project(d / f'{label}-{mode}' / 'proj', lang, ja_filter=ja_filter)
                cmd = ['build', '--no-analysis', '--offline', '--compile']
                env = dict(os.environ, OCTAVO_LANG='en', TYPST_IGNORE_SYSTEM_FONTS='1')
                r = self._without_pandoc([str(exe), *cmd], cwd=root, env=env, **opts)
                self.assertEqual(r.returncode, 0, f'{label}/{mode}:\n{r.stdout}\n{r.stderr}')
                return {p.relative_to(root).as_posix():
                        p.read_text(encoding='utf-8') if p.suffix == '.typ' else twin.words(pdf_words(p))
                        for p in sorted((root / 'build').rglob('*')) if p.suffix in ('.typ', '.pdf')}
            files = twin.check(self, one('rust'), [(d, '<d>')])
            self.assertIn('build/pdf/paper/main.pdf', files)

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
        exe = str(rust_octavo())
        for argv in ([exe],):
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            env = dict(os.environ, OCTAVO_RUST=exe, OCTAVO_LANG='en')

            def run(*args, cwd):
                return self._without_pandoc([*argv, *args], cwd=cwd, capture_output=True, text=True,
                                            encoding='utf-8', env=env)
            # doctor --json reports Typst targets ready without pandoc, but Word / LaTeX / Beamer not
            r = run('doctor', '--json', cwd=d)
            self.assertEqual(r.returncode, 0, r.stderr)
            report = json.loads(r.stdout)
            self.assertFalse(report['tools']['pandoc']['ok'])
            if report['tools']['typst_cjk']['ok']:
                for tname in ('typst', 'typst-slides', 'typst-slides-handout', 'typst-notes', 'typst-poster'):
                    self.assertTrue(report['formats'][tname], (tname, report['formats']))
            for tname in ('docx', 'latex', 'beamer'):
                self.assertFalse(report['formats'][tname], (tname, report['formats']))

            # Word / LaTeX, and a formula md2typst refuses in a Typst output: "pandoc not found"
            root = self._setup_project(d / 'fallback', 'en', ja_filter=False)
            paper = root / 'docs' / 'paper' / 'paper.md'
            for target in ('docx', 'latex', 'typst'):
                if target == 'typst':
                    paper.write_text(paper.read_text(encoding='utf-8').replace(
                        '# Conclusion {#sec-conclusion}\n',
                        '# Conclusion {#sec-conclusion}\n\n$\\unknowncommand{x}$\n', 1), encoding='utf-8')
                r = run('build', 'paper', '--to', target, '--no-analysis', '--offline', cwd=root)
                self.assertNotEqual(r.returncode, 0, (argv, target))
                self.assertIn('pandoc not found', r.stdout + r.stderr, (argv, target))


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


class RustWatch(RustMoved):
    """`octavo watch` in the Rust octavo: what is saved is built again, until Ctrl-C."""

    def watch(self, args, changes, lang='en', end=signal.SIGINT, **kw):
        """`octavo watch` runs while `changes` (steps of `play`) are made one by one; what it said
        after each, how it ended and what is in the folder."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        for name, text in (('quarto', self.QUARTO), ('Rscript', self.RSCRIPT)):
            (d / 'bin' / name).write_text(text, encoding='utf-8')
            (d / 'bin' / name).chmod(0o755)
        for name in ('sh', 'env', 'grep', 'sort', 'basename', 'dirname', 'cat', 'touch', 'mkdir', 'uname'):
            os.symlink(shutil.which(name), d / 'bin' / name)
        root = d / 'project'
        self.project(root, **{'qmds': {}, **kw})
        env = dict(os.environ, PATH=str(d / 'bin'), HOME=str(d), OCTAVO_LANG=lang, OCTAVO_RUST=str(self.exe),
                   XDG_CONFIG_HOME='', XDG_CACHE_HOME='', FAKE_LOG=str(d / 'log'), PYTHONUNBUFFERED='1',
                   OCTAVO_FONTS_FETCH='off')
        out, err = d / 'out', d / 'err'
        said = lambda: out.read_text(encoding='utf-8')
        with out.open('wb') as fo, err.open('wb') as fe:
            p = subprocess.Popen([str(self.exe), 'watch', *args], cwd=root, env=env, stdout=fo, stderr=fe, start_new_session=True)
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
        return (code, left, mask(said()), mask(err.read_text(encoding='utf-8')), built)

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
            twin.check(self, got)
            self.assertEqual(got[0], 0)
            self.assertEqual(got[2].count('\n--- '), 7, got)

    def test_options_and_a_failed_analysis(self):
        paper = 'docs/paper/paper.md'
        got = self.watch(['paper', '--to', 'pdf', '--compile', '--no-citations'], [
            self.later(paper, self.PAPER.format('@none2020')), self.later('analysis/a.qmd', 'FAIL-ALWAYS'),
            self.later('analysis/a.qmd', '---\ntitle: a\n---\n'), self.later(paper, self.PAPER.format('```{=typst}\n#no()\n```'))],
            qmds={'a.qmd': 'one'})
        twin.check(self, got)
        got = self.watch(['--no-analysis', '--appendix'], [self.later('docs/paper/appendix.md', '# More\n\nx\n')],
                         qmds={'a.qmd': 'one'}, files={'docs/paper/appendix.md': '# More\n'})
        twin.check(self, got)

    def test_how_it_ends(self):
        for args, more in ((['nothing'], {}), ([], {'config': 'word_limit = 5\n'})):
            for lang in ('en', 'ja'):
                got = self.watch(args, [], lang, end=signal.SIGTERM, **more)
                twin.check(self, got)
        self.assertEqual(got[:2], (-signal.SIGTERM, False))


class MathMacros(unittest.TestCase):
    """Math macros defined once are expanded across body, abstract, appendix, and sessions."""

    def test_body_abstract_appendix_and_sessions_all_expand(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'p'
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(d / '.xdg'))
        run = lambda *a, cwd=root: subprocess.run(
            [str(rust_octavo()), *a], cwd=cwd, capture_output=True, text=True,
            encoding='utf-8', env=env)
        self.assertEqual(run('init', str(root), cwd=d).returncode, 0)
        self.assertEqual(run('new', 'paper', 'paper', '--example', '--appendix').returncode, 0)
        self.assertEqual(run('new', 'lecture', 'lec', '--example').returncode, 0)

        # Paper: macro defined before first heading, plus one inside a code fence (ignored).
        paper = root / 'docs' / 'paper' / 'paper.md'
        text = paper.read_text(encoding='utf-8')
        at = text.index('\n# ')
        text = (text[:at]
                + '\n\n\\newcommand{\\E}{\\mathbb{E}}\n'
                + '\\DeclareMathOperator{\\Cov}{Cov}\n\n'
                + '```latex\n\\newcommand{\\Shown}{only an example}\n```\n'
                + text[at:])
        text = re.sub(r'(\n# (?:要旨|Abstract)\s*\n+)', r'\1要旨で $\\E[y]$。\n\n', text, count=1)
        text = re.sub(r'(\n# はじめに[^\n]*\n)', r'\1\n本文で $\\E[x]$ と $\\Cov(x, y)$。\n', text, count=1)
        paper.write_text(text, encoding='utf-8')
        (root / 'docs' / 'paper' / 'appendix.md').write_text(
            '## 付録A．補足\n\n付録で $\\E[z]$。\n', encoding='utf-8')

        # Lecture: macro defined before first `#` must reach every split session deck.
        lec = root / 'docs' / 'lec' / 'lec.md'
        text = lec.read_text(encoding='utf-8')
        at = text.index('\n# ')
        text = text[:at] + '\n\n\\newcommand{\\E}{\\mathbb{E}}\n' + text[at:]
        lec.write_text(re.sub(r'(\n# [^\n]*\n)', r'\1\n回で $\\E[w]$。\n', text), encoding='utf-8')

        targets = [('typst', '.typ', root / 'build' / 'pdf' / 'paper')]
        if HAVE_PANDOC:
            targets.append(('latex', '.tex', root / 'build' / 'tex' / 'paper'))
        for tgt, ext, out in targets:
            for extra in ([], ['--appendix']):
                r = run('build', 'paper', '--to', tgt, *extra,
                        '--no-analysis', '--no-citations', '--offline', '--json')
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertTrue(json.loads(r.stdout)['results'][0]['ok'], r.stdout)
            for part in ('body', 'abstract', 'appendix'):
                built = (out / (part + ext)).read_text(encoding='utf-8')
                self.assertIn('bb(E)' if tgt == 'typst' else '\\mathbb{E}', built, part + ext)
                self.assertNotIn('\\newcommand{\\E}', built, part + ext)

        r_lec = run('build', 'lec', '--to', 'typst-slides',
                    '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_lec.returncode, 0, r_lec.stdout + r_lec.stderr)
        results = json.loads(r_lec.stdout)['results']
        self.assertTrue(results)
        for res in results:
            self.assertTrue(res['ok'], res['report'])
            deck = Path(res['outputs'][0]).read_text(encoding='utf-8')
            self.assertIn('bb(E)', deck, res['doc'])


class CrossRefs(unittest.TestCase):
    """Cross-reference numbering in Word, appendix reference resolution, and check diagnostics."""

    SRC = ded("""
        ---
        title: 論文
        outputs: [word]
        ---

        ## はじめに {#sec-intro}

        @sec-analysisで述べる。推移は@fig-trendに、式は[-@eq-model]。

        ![推移](../../assets/figures/trend.png){#fig-trend}

        ![](../../assets/figures/bare.png)

        $$
        y = x
        $$

        ## 分析 {#sec-analysis}

        ### 細目 {#sec-detail}

        | a | b |
        |---|---|
        | 1 | 2 |

        : 記述統計 {#tbl-desc}

        $$
        y = a + b x
        $$ {#eq-model}

        ![キャプションだけの図](../../assets/figures/x.png)

        ## 補足 {.unnumbered}

        ```markdown
        ![見本](assets/figures/code.png){#fig-code}  と @fig-nowhere は数えない
        ```
        """)

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(self.root), '--example', cwd=self.d).returncode, 0)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_word_gets_numbers_written_in(self):
        paper = self.root / 'docs' / 'example-paper' / 'example-paper.md'
        paper.write_text(self.SRC, encoding='utf-8')
        # Ensure placeholder images exist so pandoc can embed them.
        figs = self.root / 'assets' / 'figures'
        for name in ('bare.png', 'x.png'):
            shutil.copy2(figs / 'trend.png', figs / name)

        r = self.run_octavo('build', 'example-paper', '--to', 'docx',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        docx = Path(json.loads(r.stdout)['results'][0]['outputs'][0])
        plain = subprocess.run(['pandoc', str(docx), '-t', 'plain'],
                               capture_output=True, text=True, encoding='utf-8').stdout
        with zipfile.ZipFile(docx) as z:
            xml = z.read('word/document.xml').decode('utf-8')
        # Default for paper is straight-through document numbering.
        self.assertIn('1. はじめに', plain)
        self.assertIn('2.1\u3000細目', plain)
        self.assertIn('図1\u3000推移', plain)
        self.assertIn('表1\u3000記述統計', plain)
        self.assertIn('(1)', plain)
        self.assertIn('第2節', plain)
        self.assertIn('w:anchor="sec-analysis"', xml)

        # crossref_numbering = "section" numbers within sections.
        cfgp = self.root / 'octavo.toml'
        cfgp.write_text('crossref_numbering = "section"\n' + cfgp.read_text(encoding='utf-8'),
                        encoding='utf-8')
        r2 = self.run_octavo('build', 'example-paper', '--to', 'docx',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        docx2 = Path(json.loads(r2.stdout)['results'][0]['outputs'][0])
        plain2 = subprocess.run(['pandoc', str(docx2), '-t', 'plain'],
                                capture_output=True, text=True, encoding='utf-8').stdout
        self.assertIn('図1.1\u3000推移', plain2)
        self.assertIn('表2.1\u3000記述統計', plain2)
        self.assertIn('(2.1)', plain2)

    def test_appendix_labels_resolve_natively_only_when_main_includes_the_appendix(self):
        paper = self.root / 'docs' / 'example-paper' / 'example-paper.md'
        text = paper.read_text(encoding='utf-8')
        paper.write_text(text.replace('# おわりに', '付録は@tbl-definitionsを見る。\n\n# おわりに', 1),
                         encoding='utf-8')
        # Default (appendix_separate = true): appendix label is known, rendered as text not #ref.
        r1 = self.run_octavo('build', 'example-paper', '--to', 'typst',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r1.returncode, 0, r1.stdout + r1.stderr)
        body1 = (self.root / 'build' / 'pdf' / 'example-paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('表A1', body1)
        self.assertNotIn('#ref(<tbl-definitions>)', body1)
        # With appendix_separate = false, main includes appendix.typ so native #ref is emitted.
        cfgp = self.root / 'octavo.toml'
        cfgp.write_text('appendix_separate = false\n' + cfgp.read_text(encoding='utf-8'),
                        encoding='utf-8')
        r2 = self.run_octavo('build', 'example-paper', '--to', 'typst',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        body2 = (self.root / 'build' / 'pdf' / 'example-paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('#ref(<tbl-definitions>)', body2)

    def test_check_reports_missing_duplicate_and_unused(self):
        paper = self.root / 'docs' / 'example-paper' / 'example-paper.md'
        paper.write_text(ded("""
            ## はじめに {#sec-intro}

            @fig-nowhere を見る。

            ![A](a.png){#fig-a}

            ![B](b.png){#fig-a}
            """), encoding='utf-8')
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        items = {i['label']: i for i in json.loads(r.stdout)['items']}
        xr = items['cross-references']
        self.assertFalse(xr['ok'])
        self.assertTrue(any('@fig-nowhere' in l for l in xr['lines']), xr['lines'])
        self.assertTrue(any('#fig-a' in l for l in xr['lines']), xr['lines'])
        unused = items['unused labels']
        self.assertFalse(unused['ok'])
        self.assertTrue(any('example-paper.md' in l and '#fig-a' in l for l in unused['lines']),
                        unused['lines'])


class EndToEnd(unittest.TestCase):
    """End-to-end builds across Typst, LaTeX, Beamer, Word, and bundle."""

    @classmethod
    def setUpClass(cls):
        if not shutil.which('cargo'):
            raise unittest.SkipTest('cargo is required')
        cls.d = Path(tempfile.mkdtemp()).resolve()
        cls.root = cls.d / 'p'
        cls.env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                       XDG_CONFIG_HOME=str(cls.d / '.xdg'))
        r = cls._run('init', str(cls.root), '--example', cwd=cls.d)
        assert r.returncode == 0, r.stdout + r.stderr
        for kind, name in (('slides', 'slides'), ('lecture', '講義')):
            r = cls._run('new', kind, name, '--example')
            assert r.returncode == 0, r.stdout + r.stderr

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    @classmethod
    def _run(cls, *args, cwd=None) -> subprocess.CompletedProcess:
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or cls.root,
                              capture_output=True, text=True, encoding='utf-8', env=cls.env)

    def build_one(self, doc, target, *, citations=False, compile_=False) -> dict:
        args = ['build', doc, '--to', target, '--no-analysis', '--offline', '--json']
        if not citations:
            args.append('--no-citations')
        if compile_:
            args.append('--compile')
        r = self._run(*args)
        self.assertIn(r.returncode, (0, 1), r.stdout + r.stderr)
        return json.loads(r.stdout)['results'][0]

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_latex_beamer_and_docx_outputs(self):
        # Paper to LaTeX (body, crossref, abstract, no YAML leak, no example marks).
        res = self.build_one('example-paper', 'latex')
        self.assertTrue(res['ok'], res['report'])
        self.assertTrue(any('octavo new paper example-paper --tex' in line for line in res['report']),
                        res['report'])
        out_dir = self.root / 'build' / 'tex' / 'example-paper'
        tex = (out_dir / 'body.tex').read_text(encoding='utf-8')
        self.assertIn(r'\section{はじめに}\label{sec-intro}', tex)
        self.assertIn(r'\includegraphics', tex)
        self.assertIn(r'第\ref{sec-intro}節', tex)
        self.assertIn(r'図\ref{fig-trend}', tex)
        self.assertIn(r'表\ref{tbl-summary}', tex)
        self.assertIn(r'\caption{記述統計}\label{tbl-summary}', tex)
        self.assertIn(r'\begin{equation}', tex)
        self.assertNotIn('title:', tex)
        self.assertNotIn('octavo:example', tex)
        crossref_tex = (out_dir / 'crossref.tex').read_text(encoding='utf-8')
        self.assertNotIn(r'\counterwithin{figure}{section}', crossref_tex)
        self.assertIn(r'\renewcommand{\thefigure}{A\arabic{figure}}', crossref_tex)
        self.assertTrue((out_dir / 'abstract.tex').is_file())

        # Bibliography heading in LaTeX with citations.
        res_cite = self.build_one('example-paper', 'latex', citations=True)
        self.assertTrue(res_cite['ok'], res_cite['report'])
        self.assertIn(r'\section*{参考文献}', (out_dir / 'body.tex').read_text(encoding='utf-8'))

        # Handout is standalone; Beamer drops handout-only blocks.
        res_h = self.build_one('講義', 'latex')
        self.assertTrue(res_h['ok'], res_h['report'])
        htex = (self.root / 'build' / 'tex' / '講義.tex').read_text(encoding='utf-8')
        self.assertIn(r'\begin{document}', htex)
        self.assertIn('ltjsarticle', htex)
        self.assertIn('プリントにだけ出る', htex)
        self.assertNotIn('スライドにだけ出る', htex)

        res_b = self.build_one('講義', 'beamer')
        self.assertTrue(res_b['ok'], res_b['report'])
        btex = Path(res_b['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn(r'\begin{frame}', btex)
        self.assertIn('スライドにだけ出る', btex)
        self.assertNotIn('プリントにだけ出る', btex)

        # Word output written.
        res_w = self.build_one('example-paper', 'docx')
        self.assertTrue(res_w['ok'], res_w['report'])
        docx = self.root / 'build' / 'word' / 'example-paper.docx'
        self.assertTrue(docx.is_file())
        self.assertGreater(docx.stat().st_size, 4000)

    def test_typst_compiles_csl_citations_session_titles_and_bundle(self):
        usual_style(self.root)
        # Compile all Typst outputs with citations enabled.
        for doc, target in (('example-paper', 'typst'),
                            ('講義', 'typst'),
                            ('講義', 'typst-slides'),
                            ('講義-02', 'typst-slides'),
                            ('slides', 'typst-slides')):
            r = self._run('build', doc, '--to', target, '--compile',
                          '--no-analysis', '--offline', '--json')
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            for res in json.loads(r.stdout)['results']:
                self.assertTrue(res['ok'], res['report'])
                self.assertIsNotNone(res['compiled'], res['report'])
                self.assertTrue(Path(res['compiled']).is_file())
                for out in res['outputs']:
                    if out.endswith('.typ'):
                        self.assertNotIn('octavo:example', Path(out).read_text(encoding='utf-8'), out)

        # CSL citations formatted, bibliography heading is a level-1 heading.
        body_typ = (self.root / 'build' / 'pdf' / 'example-paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertNotIn('#cite(', body_typ)
        self.assertIn('2020', body_typ)
        self.assertIn('#heading(level: 1, numbering: none)[参考文献]', body_typ)
        self.assertNotIn('\n参考文献\n', body_typ)

        # Session deck has its own title and subtitle and excludes session 1.
        s2_typ = (self.root / 'build' / 'slides' / '講義-slides-02.typ').read_text(encoding='utf-8')
        self.assertIn('title: [第2回 タイトル（見本）]', s2_typ)
        self.assertIn('subtitle: [講義の見本]', s2_typ)
        self.assertIn('具体例', s2_typ)
        self.assertNotIn('今日の狙い', s2_typ)

        # Fresh paper bundles without gaps.
        sub = self.d / 'sub'
        rb = self._run('bundle', 'example-paper', '--to', 'typst', '--dir', '--out', str(sub))
        self.assertEqual(rb.returncode, 0, rb.stdout + rb.stderr)
        self.assertLessEqual({'main.typ', 'body.typ', 'trend.pdf'},
                             {p.name for p in sub.iterdir()})

    def test_a_missing_citation_does_not_stop_the_pdf(self):
        usual_style(self.root)
        src = self.root / 'docs' / 'example-paper' / 'example-paper.md'
        before = src.read_text(encoding='utf-8')
        self.addCleanup(src.write_text, before, encoding='utf-8')
        text = before.replace('{#sec-intro}\n', '{#sec-intro}\n\n本文 [@nosuchkey2099] と。\n', 1)
        text = text.replace('ここに要旨を書く。', 'ここに要旨 [@nosuchkey2098] を書く。', 1)
        src.write_text(text, encoding='utf-8')
        res = self.build_one('example-paper', 'typst', citations=True, compile_=True)
        self.assertTrue(res['ok'], res['report'])
        self.assertIsNotNone(res['compiled'], res['report'])
        self.assertTrue(Path(res['compiled']).is_file())
        self.assertTrue(any('nosuchkey2099' in l and '.bib' in l for l in res['report']), res['report'])

    def test_uncaptioned_figure_path_rebased_and_unreachable_reported(self):
        src = self.root / 'docs' / 'slides' / 'slides.md'
        original = src.read_text(encoding='utf-8')
        self.addCleanup(src.write_text, original, encoding='utf-8')
        src.write_text('---\ntitle: 図\noutputs: [slides]\n---\n\n## 図だけ\n\n'
                       '![](../../assets/figures/trend.png)\n', encoding='utf-8')
        res = self.build_one('slides', 'typst-slides')
        self.assertTrue(res['ok'], res['report'])
        typ = (self.root / 'build' / 'slides' / 'slides.typ').read_text(encoding='utf-8')
        self.assertIn('../../assets/figures/trend.pdf', typ)
        self.assertFalse(any('not reachable from the output' in line for line in res['report']),
                         res['report'])

        src.write_text('---\ntitle: 図\noutputs: [slides]\n---\n\n## 図だけ\n\n'
                       '![](../../assets/figures/typo/trend.png)\n', encoding='utf-8')
        res_bad = self.build_one('slides', 'typst-slides')
        self.assertTrue(any('not reachable from the output' in line for line in res_bad['report']),
                        res_bad['report'])

    def test_japanese_after_a_crossref_survives_and_compiles(self):
        src = self.root / 'docs' / 'example-paper' / 'example-paper.md'
        original = src.read_text(encoding='utf-8')
        self.addCleanup(src.write_text, original, encoding='utf-8')
        src.write_text(
            '---\ntitle: T\noutputs: [pdf]\n---\n\n'
            '## Abstract\n\n要旨。\n\n'
            '## はじめに {#sec-intro}\n\n本文。\n\n'
            '## 分析\n\n@sec-introで述べたとおり、推移を@fig-trendに示す。\n\n'
            '![推移](../../assets/figures/trend.png){#fig-trend}\n',
            encoding='utf-8')
        res = self.build_one('example-paper', 'typst', compile_=True)
        self.assertTrue(res['ok'], res['report'])
        self.assertTrue(Path(res['compiled']).is_file())
        typ = (self.root / 'build' / 'pdf' / 'example-paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('#ref(<sec-intro>)で述べたとおり', typ)
        self.assertIn('#ref(<fig-trend>)に示す', typ)

    def test_missing_source_is_reported_not_raised(self):
        tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        (tmp / 'octavo.toml').write_text(
            'lang = "en"\n\n[documents.nope]\nsrc = "nope.md"\nprofile = "paper"\n', encoding='utf-8')
        r = self._run('build', 'nope', '--to', 'typst', '--no-analysis', '--no-citations',
                      '--offline', '--json', cwd=tmp)
        self.assertNotEqual(r.returncode, 0)
        res = json.loads(r.stdout)['results'][0]
        self.assertFalse(res['ok'])
        self.assertIn('no manuscript at', '\n'.join(res['report']))


class TypstFigures(unittest.TestCase):
    """figures/<name>.typ drawn into assets/figures/ (.pdf and .png) by octavo build."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name).resolve()
        self.root = self.d / 'proj'
        self.run_octavo('init', str(self.root), '--lang', 'ja', cwd=self.d)
        self.run_octavo('new', 'paper', 'mypaper')
        self.figs = self.root / 'figures'
        self.out = self.root / 'assets' / 'figures'

    def tearDown(self):
        self.tmp.cleanup()

    def run_octavo(self, *args, cwd=None, extra_env=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'), **(extra_env or {}))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def check_items(self) -> dict:
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return {i['label']: i for i in json.loads(r.stdout)['items']}

    def test_new_figure_writes_a_typ_that_needs_drawing(self):
        r = self.run_octavo('new', 'figure', 'dag.typ')       # extension is optional
        self.assertEqual(r.returncode, 0, r.stderr)
        text = (self.figs / 'dag.typ').read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertIn('#fig-dag', text)
        self.assertIn('#let diagram(', text)
        items = self.check_items()
        self.assertFalse(items['figures drawn in Typst']['ok'])
        self.assertFalse(items['figures drawn in Typst']['fatal'])
        self.assertTrue(any('figures/dag.typ' in ln for ln in items['template leftovers']['lines']))

    def test_an_english_project_gets_the_english_template(self):
        en = self.d / 'en'
        self.assertEqual(self.run_octavo('init', str(en), '--lang', 'en', cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'figure', 'flow', cwd=en).returncode, 0)
        text = (en / 'figures' / 'flow.typ').read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertNotRegex(text, r'[぀-ヿ]')
        self.assertIn('"Inter"', text)

    def test_a_figure_from_the_analysis_is_not_overwritten(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'trend.png').write_bytes(b'png')
        r = self.run_octavo('new', 'figure', 'trend')
        self.assertEqual(r.returncode, 1)
        self.assertIn('trend.png', r.stderr)
        self.assertFalse((self.figs / 'trend.typ').exists())

    def test_the_rust_octavo_draws_them_without_the_typst_command(self):
        self.assertEqual(self.run_octavo('new', 'figure', 'dag').returncode, 0)
        empty_bin = self.d / 'empty-bin'
        empty_bin.mkdir()
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline',
                            extra_env={'PATH': str(empty_bin)})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue((self.out / 'dag.pdf').read_bytes().startswith(b'%PDF'))
        self.assertTrue((self.out / 'dag.png').read_bytes().startswith(b'\x89PNG'))

    def test_no_row_without_typst_figures(self):
        self.assertNotIn('figures drawn in Typst', self.check_items())

    def test_draws_pdf_and_png_and_stops_on_an_error(self):
        self.assertEqual(self.run_octavo('new', 'figure', 'dag').returncode, 0)
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.out / 'dag.pdf').read_bytes()[:5], b'%PDF-')
        self.assertEqual((self.out / 'dag.png').read_bytes()[:4], b'\x89PNG')
        self.assertTrue(self.check_items()['figures drawn in Typst']['ok'])
        (self.figs / 'broken.typ').write_text('#undefined-thing\n', encoding='utf-8')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 1)
        combined = r.stdout + r.stderr
        self.assertIn('figures/broken.typ', combined)
        self.assertIn('undefined-thing', combined)


class HandTables(unittest.TestCase):
    """tables/<name>.csv converted to .typ/.tex/.md in assets/tables/ by octavo build."""

    GROUPED = ',2020年,,2024年,\n地域,人数,割合,人数,割合\n北部,120,0.31,135,0.33\n'

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name).resolve()
        self.root = self.d / 'proj'
        self.run_octavo('init', str(self.root), '--lang', 'ja', cwd=self.d)
        self.run_octavo('new', 'paper', 'mypaper')
        self.src = self.root / 'tables'
        self.out = self.root / 'assets' / 'tables'

    def tearDown(self):
        self.tmp.cleanup()

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def check_items(self) -> dict:
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return {i['label']: i for i in json.loads(r.stdout)['items']}

    def write(self, name, text, encoding='utf-8'):
        self.src.mkdir(exist_ok=True)
        (self.src / f'{name}.csv').write_bytes(text.encode(encoding))

    def test_shift_jis_from_excel_is_read(self):
        self.write('sjis', '項目,内容\n見本,日本語\n', encoding='cp932')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('Shift_JIS', r.stdout)
        self.assertIn('"日本語"', (self.out / 'sjis.typ').read_text(encoding='utf-8'))

    def test_new_table_then_build_makes_three_files(self):
        r = self.run_octavo('new', 'table', 'compare.csv')       # extension is optional
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.src / 'compare.csv').read_text(encoding='utf-8').splitlines()[0],
                         '項目,内容')
        self.assertFalse(self.check_items()['tables made by hand']['ok'])
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for ext in ('.typ', '.tex', '.md'):
            self.assertTrue((self.out / f'compare{ext}').is_file(), ext)
        self.assertTrue(self.check_items()['tables made by hand']['ok'])
        # Replication bundle includes the original CSV at the same relative path.
        rep = self.d / 'rep'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(rep))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue((rep / 'tables' / 'compare.csv').is_file())

    def test_an_english_project_gets_the_english_template(self):
        en = self.d / 'en'
        self.assertEqual(self.run_octavo('init', str(en), '--lang', 'en', cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'table', 'compare', cwd=en).returncode, 0)
        self.assertNotRegex((en / 'tables' / 'compare.csv').read_text(encoding='utf-8'),
                            r'[぀-ヿ]')

    def test_a_table_from_the_analysis_is_not_overwritten(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'summary.typ').write_text(
            '// octavo.R の ov_table() が作ったファイル。手で直さない。\n#table()\n',
            encoding='utf-8')
        r = self.run_octavo('new', 'table', 'summary')
        self.assertEqual(r.returncode, 1)
        self.assertIn('summary.typ', r.stderr)
        self.assertFalse((self.src / 'summary.csv').exists())
        # Hand-placing the CSV still stops the build and fails check as fatal.
        self.write('summary', 'a,b\n1,2\n')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 1)
        self.assertIn('summary', r.stdout + r.stderr)
        item = self.check_items()['tables made by hand']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])

    def test_a_placeholder_table_may_be_replaced(self):
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / 'summary.typ').write_text('// octavo:placeholder 仮の表\n#table()\n',
                                              encoding='utf-8')
        self.write('summary', 'a,b\n1,2\n')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('tables/summary.csv', (self.out / 'summary.typ').read_text(encoding='utf-8'))

    def test_no_row_without_hand_tables(self):
        self.assertNotIn('tables made by hand', self.check_items())

    def test_a_bad_csv_stops_the_build(self):
        self.write('empty', '\n\n')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 1)
        self.assertIn('tables/empty.csv', r.stdout + r.stderr)

    @unittest.skipUnless(shutil.which('typst'), 'needs typst')
    def test_the_typst_file_compiles(self):
        self.write('grouped', self.GROUPED)
        self.write('long', '観点,制度A,制度B\n目的,"' + 'とても長い説明の文章' * 5
                   + '\n二行目",短い\n')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        doc = self.root / 'doc.typ'
        doc.write_text('#figure(include "assets/tables/grouped.typ", kind: table)\n'
                       '#figure(include "assets/tables/long.typ", kind: table)\n',
                       encoding='utf-8')
        r = subprocess.run(['typst', 'compile', str(doc)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipUnless(HAVE_PANDOC, 'needs pandoc')
    def test_the_manuscript_places_it_by_its_caption_line(self):
        self.write('compare', '観点,A\n目的,@nocite *x*\n')
        paper = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        paper.write_text(paper.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}',
            '# はじめに {#sec-intro}\n\n@tbl-compare を見る。\n\n: 比較 {#tbl-compare}\n'),
            encoding='utf-8')
        r = self.run_octavo('build', 'mypaper', '--to', 'typst,docx', '--no-analysis',
                            '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        results = json.loads(r.stdout)['results']
        for res in results:
            self.assertTrue(res['ok'], res['report'])
            self.assertFalse([l for l in res['report'] if 'missing' in l or 'がない' in l],
                             res['report'])
        typ_out = Path(next(res['outputs'][0] for res in results if res['target'] == 'typst'))
        self.assertIn('assets/tables/compare.typ', typ_out.read_text(encoding='utf-8'))


@unittest.skipUnless(HAVE_PANDOC and shutil.which('lualatex') and shutil.which('latexmk'),
                     'pandoc・LuaLaTeX・latexmk が要る（公開の CI には TeX がない）')
class LaTeXCompiles(Made):
    """The LaTeX outputs typeset for real (paper, handout, Beamer): the first time TeX was there, all three stopped."""

    def test_paper_handout_and_beamer_typeset(self):
        for lang in ('ja', 'en'):
            self.root = self.d / lang
            self.octavo('init', str(self.root), '--lang', lang, cwd=self.d)
            for args in (('paper', 'paper', '--tex'), ('lecture', 'notes'), ('slides', 'talk')):
                self.octavo('new', *args, '--example')
            for name, to in (('notes', 'latex'), ('talk', 'beamer')):
                got = self.build(name, to, '--compile')
                self.assertTrue(got['compiled'] and Path(got['compiled']).is_file(), f'{lang} {name}: ' + '\n'.join(got['report'][-8:]))
            # a paper's main.tex is the author's: typeset by hand
            out = Path(self.build('paper', 'latex')['outputs'][0]).parent
            run = subprocess.run(['latexmk', '-lualatex', '-interaction=nonstopmode', '-halt-on-error', 'main.tex'], cwd=out,
                                 capture_output=True, text=True, encoding='utf-8', errors='replace')
            log = out / 'main.log'
            log = log.read_text(encoding='utf-8', errors='replace') if log.is_file() else run.stdout
            self.assertTrue((out / 'main.pdf').is_file(),
                            f'{lang} paper: ' + '\n'.join(x for x in log.split('\n') if x.startswith('!'))[:800])
