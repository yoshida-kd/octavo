# -*- coding: utf-8 -*-
"""Slides, scripts, lectures and posters."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import twin
from suite.common import ded, HAVE_PANDOC, Made, make_project, pdf_words, ROOT, rust_octavo, RustPlay


class SlideMarks(unittest.TestCase):
    """Slide breaks and slide titles (`::: {.slide}`, `{.same-slide}`, `{slide-title=...}`)."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_a_deck_that_cites_nothing_has_no_references_slide(self):
        (self.d / 'lectures').mkdir()
        (self.d / 'literature.bib').write_text('', encoding='utf-8')
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\nbib_file = "literature.bib"\n\n[documents.notes]\n'
            'src = "lectures/notes.md"\nprofile = "handout"\n'
            'targets = ["typst", "typst-slides"]\nsplit_slides = true\n',
            encoding='utf-8')
        (self.d / 'lectures' / 'notes.md').write_text(ded("""
            # 第1回 {#one}

            ## 節

            ### 1枚目

            本文。
            """), encoding='utf-8')
        r = self.run_octavo('build', 'notes-one', '--to', 'typst-slides',
                            '--no-analysis', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = Path(res['outputs'][0]).read_text(encoding='utf-8')
        self.assertNotIn('{#refs}', typ)
        self.assertNotIn('参考文献', typ.split('#let octavo')[0] + typ.split('\n= ', 1)[-1])

    def test_a_session_takes_its_slide_title(self):
        (self.d / 'lectures').mkdir()
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\n\n[documents.notes]\nsrc = "lectures/notes.md"\n'
            'profile = "handout"\ntargets = ["typst", "typst-slides"]\nsplit_slides = true\n',
            encoding='utf-8')
        (self.d / 'lectures' / 'notes.md').write_text(
            '# 第1回 とても長い題 {#first slide-title="第1回"}\n\n本文\n', encoding='utf-8')
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        lec = next(d for d in json.loads(r.stdout)['documents'] if d['name'] == 'notes')
        self.assertEqual([(p['key'], p['title']) for p in lec['parts']], [('first', '第1回')])


class EmptySections(unittest.TestCase):
    """見出しだけの節は題だけの1枚になる。わざと落とした節（.pdf-only など）は出ない。Rust と Python で同じ。"""

    SESSIONS = {
        'outline': ('# A\n\n## B\n\n## C\n', ['B', 'C']),
        'one': ('# A\n<!-- later -->\n', ['A']),
        'slide': ('# A\n\n## B\n\n### S\n\n- x\n\n## C\n\n# D\n\ntext\n', ['S', 'C', 'D']),
        'dropped': ('# A\n\n### S\n\n- x\n\n## H\n\n::: {.pdf-only}\nx\n:::\n\n::: {.pdf-only}\n## I\n:::\n', ['S']),
        'code': ('# A\n\n### S\n\n```\n# no\n# no\n```\n', ['S'])}

    def titles(self, extra: str = '') -> dict:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p', docs=(), example=False, analysis=False, legacy=False)
        md = d / 'p' / 'docs' / 'lec' / 'lec.md'
        md.parent.mkdir(parents=True)
        md.write_text('---\ntitle: T\noutputs: [pdf, slides]\nsessions: true\n' + extra + '---\n\n' + ''.join(
            f'\\session{{{k}}} {{#{k}}}\n\n{text}\n' for k, (text, _) in self.SESSIONS.items()), encoding='utf-8')
        self.root, self.out = d / 'p', d / 'p' / 'build' / 'slides'
        self.build()
        self.texts = {k: (self.out / f'lec-slides-{k}.typ').read_text(encoding='utf-8') for k in self.SESSIONS}
        return {k: re.findall(r'(?m)^=== (.+)$', t) for k, t in self.texts.items()}

    def build(self) -> None:
        env = dict(os.environ, OCTAVO_LANG='en')
        r = subprocess.run([str(rust_octavo()), 'build', '--to', 'typst-slides', '--offline', '--no-citations', '--no-analysis'],
                           cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_a_section_with_nothing_in_it_is_a_slide(self):
        want = {k: titles for k, (_, titles) in self.SESSIONS.items()}
        self.assertEqual(self.titles(), want)
        twin.check(self, self.texts)

    def test_with_section_slides_the_section_is_there_already(self):
        got = self.titles('slides_section_slides: true\n')
        self.assertEqual(got['outline'], [])
        self.assertNotIn('octavo-empty-section', self.texts['outline'])

    def test_the_remembered_cuts_stay(self):
        self.titles()
        for name in ('lec-slides-one.octavo-cuts.json', 'lec-slides-gone.octavo-cuts.json'):
            (self.out / name).write_text('{}', encoding='utf-8')
        self.build()
        self.assertEqual([p.name for p in self.out.glob('*.octavo-cuts.json')], ['lec-slides-one.octavo-cuts.json'])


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

    def build(self, root: Path) -> str:
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        env = dict(os.environ, OCTAVO_LANG='en')
        r = subprocess.run([str(rust_octavo()), 'build', '--compile', '--no-analysis', '--offline', '--json'], cwd=root,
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
        root = self.project('talk', self.TALK)
        f = root / 'build' / 'slides' / 'talk.pdfpc'
        self.assertIn('speaker notes for presenter programs: build/slides/talk.pdfpc',
                      self.build(root))
        first = f.read_bytes()
        got = json.loads(first.decode('utf-8'))
        # the title page is page 1; exactly the schema's keys (it allows no other)
        self.assertEqual(got, {'pdfpcFormat': 2, 'disableMarkdown': False, 'pages': [
            {'idx': 2, 'label': '3', 'overlay': 0, 'note': self.NOTE}]})
        self.assertNotIn(b'\r', first)

        # changed by a presenter program: left alone, and said so
        f.write_text(first.decode('utf-8').replace('Say', 'Shout'), encoding='utf-8')
        self.assertIn('was changed after Octavo wrote it', self.build(root))
        self.assertIn('Shout', f.read_text(encoding='utf-8'))
        # deleted: written again
        f.unlink()
        self.build(root)
        self.assertEqual(f.read_bytes(), first)
        # no notes any more: the file goes
        md = root / 'docs' / 'talk' / 'talk.md'
        md.write_text('---\ntitle: Talk\noutputs: [slides]\n---\n\n## One\n\nText.\n',
                      encoding='utf-8')
        self.build(root)
        self.assertEqual([p.name for p in f.parent.iterdir() if 'pdfpc' in p.name], [])

    def test_the_preview_writes_them_and_still_shows_a_split_slide(self):
        # the notes' pages are read after the screen was told: read before, the split (which moves
        # the last note to the next page) would no longer be seen as a change
        if not (shutil.which('cargo') and shutil.which('pdftotext')):
            self.skipTest('cargo と pdftotext が要る')
        exe = str(rust_octavo())
        text = ('---\ntitle: Talk\nlang: en\noutputs: [slides]\n---\n\n## Long\n\n::: notes\nat the top\n:::\n\n'
                + '\n'.join(f'- item {i}' for i in range(30)) + '\n\n::: notes\nat the end\n:::\n\nLast.\n')
        ask = json.dumps({'id': 1, 'doc': 'talk', 'to': 'typst-slides'}) + '\n{"quit": true}\n'
        root = self.project('talk', text)
        r = subprocess.run([exe, 'preview-server'], input=ask, cwd=root, capture_output=True,
                           text=True, encoding='utf-8', timeout=300,
                           env=dict(os.environ, OCTAVO_LANG='en'))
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
        root = self.project('sample', (here / 'pdfpc-sample.md').read_text(encoding='utf-8'))
        self.build(root)
        self.assertEqual(
            json.loads((root / 'build' / 'slides' / 'sample.pdfpc').read_text(encoding='utf-8')),
            json.loads((here / 'pdfpc-sample.pdfpc').read_text(encoding='utf-8')))

    def test_the_sessions_of_a_lecture_in_japanese(self):
        text = ('---\ntitle: 講義\noutputs: [slides]\n---\n\n\\session{第1回} {#w1}\n\n# 導入\n\n'
                '## 一枚目\n\n本文\n\n::: notes\n@smith2003 と [@smith2003] を話す。@sec-b も。\n:::\n\n'
                '\\session{第2回} {#w2}\n\n# 続き\n\n## 二枚目 {#sec-b}\n\n本文\n\n'
                '::: notes\n二回目\n:::\n')
        root = self.project('lec', text)
        self.build(root)
        out = root / 'build' / 'slides'
        got = {p.name: p.read_text(encoding='utf-8') for p in out.glob('*.pdfpc')}
        self.assertEqual(sorted(got), ['lec-slides-w1.pdfpc', 'lec-slides-w2.pdfpc'])
        note = json.loads(got['lec-slides-w1.pdfpc'])['pages'][0]['note']
        self.assertEqual(note, 'Smith・Taylor（2003） と （Smith・Taylor 2003） を話す。第2.1節 も。')
        self.assertNotIn('@', note)
        # a session renamed: its old file goes, unless it was changed
        (out / 'lec-slides-w2.pdfpc').write_text('mine', encoding='utf-8')
        md = root / 'docs' / 'lec' / 'lec.md'
        md.write_text(text.replace('{#w1}', '{#x1}').replace('{#w2}', '{#x2}'), encoding='utf-8')
        self.build(root)
        self.assertEqual(sorted(p.name for p in out.glob('*.pdfpc')),
                         ['lec-slides-w2.pdfpc', 'lec-slides-x1.pdfpc', 'lec-slides-x2.pdfpc'])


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

        def one(mode: str) -> str:
            root = d / mode
            self.project(root, {}, 'bib_file = "l.bib"\n', files={
                'docs/paper/paper.md': self.HEAD.replace('{more}', '') + self.BODY, 'l.bib': self.BIB,
                'figures/dag.typ': 'A drawing\n', 'tables/one.csv': 'n,v\na,1\n'})
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe),
                       TYPST_IGNORE_SYSTEM_FONTS='1')
            ask = json.dumps({'id': 1, 'doc': 'paper', 'to': 'typst-poster'}) + '\n{"quit": true}\n'
            r = subprocess.run([str(self.exe), 'preview-server'], input=ask, cwd=root, env=env, capture_output=True, text=True, encoding='utf-8',
                               timeout=120)
            a = next(x for x in map(json.loads, r.stdout.splitlines()) if x.get('id') == 1 and 'results' in x)
            self.assertTrue(a['ok'], a)
            return twin.words(pdf_words(Path(a['results'][0]['compiled'])))
        self.assertIn('Results', twin.check(self, one('rust')))


class LectureSplit(unittest.TestCase):
    """Splitting a lecture manuscript into one slide deck per `#` session."""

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

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_sessions_and_their_keys(self):
        (self.d / 'lectures').mkdir()
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\n\n[documents.lec]\nsrc = "lectures/lec.md"\nprofile = "handout"\n'
            'targets = ["typst", "typst-slides"]\nsplit_slides = true\n', encoding='utf-8')
        (self.d / 'lectures' / 'lec.md').write_text(self.SRC, encoding='utf-8')
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        lec = next(d for d in json.loads(r.stdout)['documents'] if d['name'] == 'lec')
        self.assertEqual([(p['key'], p['title']) for p in lec['parts']],
                         [('01', '第1回'), ('second', '第2回')])

    def test_run_builds_the_handout_once_and_slides_per_session(self):
        root = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(root), cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'lecture', '講義', '--example', cwd=root).returncode, 0)
        r1 = self.run_octavo('build', '講義', '--no-analysis', '--no-citations', '--offline',
                             '--json', cwd=root)
        self.assertEqual(r1.returncode, 0, r1.stdout + r1.stderr)
        self.assertEqual([(x['doc'], x['target']) for x in json.loads(r1.stdout)['results']],
                         [('講義', 'typst'), ('講義-01', 'typst-slides'), ('講義-02', 'typst-slides')])
        r2 = self.run_octavo('build', '講義-02', '--to', 'typst-slides',
                             '--no-analysis', '--no-citations', '--offline', '--json', cwd=root)
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertEqual([(x['doc'], x['target']) for x in json.loads(r2.stdout)['results']],
                         [('講義-02', 'typst-slides')])


class HandoutSlides(unittest.TestCase):
    """slides-handout: .screen-only stays on projected slides, .no-screen on handout decks."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'docs' / 'talk').mkdir(parents=True)
        (self.d / 'docs' / 'notes').mkdir(parents=True)
        (self.d / 'octavo.toml').write_text('lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n',
                                            encoding='utf-8')
        (self.d / 'docs' / 'talk' / 'talk.md').write_text(
            '---\ntitle: Talk\noutputs: [slides, slides-handout, pdf]\n---\n\n'
            '## S\n\nA [answer]{.screen-only}[blank]{.no-screen}.\n\n'
            '::: {.slides-only}\nboth\n:::\n', encoding='utf-8')
        (self.d / 'docs' / 'notes' / 'notes.md').write_text(
            '---\ntitle: Notes\noutputs: [pdf, slides-handout]\nsessions: true\n---\n\n'
            '# One\n\n## A\n\nx\n\n# Two\n\n## B\n\ny\n', encoding='utf-8')

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_what_each_deck_keeps_and_where_handouts_go(self):
        r = self.run_octavo('build', 'talk', '--to', 'slides,slides-handout,pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        by_target = {x['target']: Path(x['outputs'][0]) for x in json.loads(r.stdout)['results']}
        got = {t: p.read_text(encoding='utf-8') for t, p in by_target.items()}
        self.assertIn('answer', got['typst-slides'])
        self.assertNotIn('blank', got['typst-slides'])
        self.assertIn('blank', got['typst-slides-handout'])
        self.assertNotIn('answer', got['typst-slides-handout'])
        self.assertIn('both', got['typst-slides-handout'])
        self.assertNotIn('answer', got['typst'])
        # Handout deck goes to build/slides-handout/ with -handout stem.
        self.assertEqual(by_target['typst-slides-handout'].resolve(),
                         (self.d / 'build' / 'slides-handout' / 'talk-handout.typ').resolve())
        r2 = self.run_octavo('build', 'notes-02', '--to', 'slides-handout',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        out2 = Path(json.loads(r2.stdout)['results'][0]['outputs'][0]).resolve()
        self.assertEqual(out2,
                         (self.d / 'build' / 'slides-handout' / 'notes-slides-handout-02.typ').resolve())


class TypstSlides(unittest.TestCase):
    """Slides built directly with Typst."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        (self.d / 'slides.md').write_text('# 節\n\n## 枠\n\n本文\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_figures_with_and_without_caption(self):
        (self.d / 'slides.md').write_text(ded("""
            ## Captioned

            ![推移の説明](assets/figures/trend.png){#fig-trend}

            ## Bare

            ![](assets/figures/trend.png)
            """), encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        part1, part2 = typ.split('Bare', 1)
        self.assertIn('image("', part1)
        self.assertIn('#figure(', part1)
        self.assertIn('caption: [推移の説明]', part1)
        self.assertIn('<fig-trend>', part1)
        self.assertIn('image("', part2)
        self.assertNotIn('#figure(', part2)

    def test_cjk_notice_ignores_template_rules_and_comments(self):
        """English decks must not trigger [CJK] from template branches, crossref rules, or comments."""
        (self.d / 'octavo.toml').write_text('lang = "en"\n', encoding='utf-8')
        (self.d / 'slides.md').write_text(
            '# Title\n\n```{=typst}\n// 手で直さない\n```\n', encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        report = json.loads(r.stdout)['results'][0]['report']
        self.assertFalse(any('CJK' in line for line in report), report)

        (self.d / 'slides.md').write_text('# 見出し\n', encoding='utf-8')
        r2 = self.run_octavo('build', 'slides', '--to', 'slides',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        report2 = json.loads(r2.stdout)['results'][0]['report']
        self.assertTrue(any('CJK' in line for line in report2), report2)

    def test_slide_options_and_numbering_rules_order(self):
        r = self.run_octavo('build', 'slides', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('numbering: none', typ)
        self.assertIn('section-slides: false', typ)
        self.assertIn('accent: rgb("#0e2f92")', typ)
        self.assertIn('running-header: true', typ)
        # Crossref show rules must follow the slide heading show rule so sections are counted.
        self.assertLess(typ.index('#show heading: it =>'),
                        typ.index('#show: octavo-crossref-rules.with('))
        self.assertIn('section: auto', typ)
        self.assertIn('count-unnumbered: true', typ)

        (self.d / 'octavo.toml').write_text('lang = "ja"\nslides_accent = "none"\n', encoding='utf-8')
        r_plain = self.run_octavo('build', 'slides', '--to', 'slides',
                                  '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_plain.returncode, 0, r_plain.stdout + r_plain.stderr)
        typ_plain = Path(json.loads(r_plain.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('accent: none', typ_plain)

        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\nslides_numbering = "1.1"\nslides_section_slides = true\n'
            'slides_accent = "#0e2f92"\nslides_running_header = true\n', encoding='utf-8')
        r_opt = self.run_octavo('build', 'slides', '--to', 'slides',
                                '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_opt.returncode, 0, r_opt.stdout + r_opt.stderr)
        typ_opt = Path(json.loads(r_opt.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('numbering: "1.1"', typ_opt)
        self.assertIn('section-slides: true', typ_opt)
        self.assertIn('accent: rgb("#0e2f92")', typ_opt)
        self.assertIn('running-header: true', typ_opt)

    def test_the_template_keys_the_restyling_off_the_accent(self):
        tmpl = (ROOT / 'templates' / 'slides' / 'typst-slides.typ').read_text(encoding='utf-8')
        self.assertIn('#let styled = octavo.accent != none', tmpl)
        self.assertRegex(tmpl, r'#set list\([^)]*indent: 1\.1em')
        self.assertNotRegex(tmpl.split('#let styled')[1].split('#set list')[0], r'marker:')

    def test_bad_slide_options_are_refused(self):
        for key, bad in (('slides_accent', '"blue"'), ('slides_accent', '"#ZZZ"'),
                         ('slides_numbering', '3'), ('slides_aspect', '"16:9"')):
            with self.subTest(f'{key}={bad}'):
                (self.d / 'octavo.toml').write_text(f'lang = "ja"\n{key} = {bad}\n', encoding='utf-8')
                self.assertNotEqual(self.run_octavo('config', '--json').returncode, 0)

    def test_lecture_keeps_slide_blocks_and_drops_notes(self):
        (self.d / 'handout.md').write_text(ded("""
            # 回

            ## 枠

            ::: {.slides-only}
            スライドにだけ出る
            :::

            ::: {.handout-only}
            プリントにだけ出る
            :::

            ::: notes
            発表者ノートの中身
            :::
            """), encoding='utf-8')
        r = self.run_octavo('build', 'handout', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('スライドにだけ出る', typ)
        self.assertNotIn('プリントにだけ出る', typ)
        self.assertNotIn('発表者ノートの中身', typ)
        if HAVE_PANDOC:
            r_b = self.run_octavo('build', 'handout', '--to', 'beamer',
                                  '--no-analysis', '--no-citations', '--offline', '--json')
            self.assertEqual(r_b.returncode, 0, r_b.stdout + r_b.stderr)
            tex = Path(json.loads(r_b.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
            self.assertIn('\\note{', tex)
            self.assertIn('発表者ノートの中身', tex)

    def test_meta_is_escaped_and_anonymous_drops_the_author(self):
        (self.d / 'slides.md').write_text(ded("""
            ---
            title: 題 [仮] #1
            author: [山田, 田中]
            date: 2026
            ---

            # 節

            ## 枠

            本文
            """), encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides', '--anonymous',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        block = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('title: [題 \\[仮\\] \\#1]', block)
        self.assertIn('author: none', block)
        self.assertIn('slide-level: 2', block)
        self.assertIn('font: ((name: "Inter", covers: "latin-in-cjk"), '
                      '"BIZ UDGothic", "Noto Sans CJK JP", "Hiragino Kaku Gothic ProN", '
                      '"Yu Gothic", )', block)

    def test_a_configured_font_list_is_used_as_is(self):
        (self.d / 'octavo.toml').write_text('lang = "ja"\nslides_font = ["Noto Sans CJK JP"]\n',
                                            encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        block = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('font: ("Noto Sans CJK JP", )', block)

    def test_the_paper_layout_uses_the_same_fonts_as_the_handout(self):
        """Paper fonts are written to article.typ, not hardcoded in main.typ."""
        (self.d / 'draft.md').write_text('# Intro\n\nBody.\n', encoding='utf-8')
        r = self.run_octavo('build', 'paper', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        article = (self.d / 'build' / 'pdf' / 'paper' / 'article.typ').read_text(encoding='utf-8')
        for name in ('Libertinus Serif', 'BIZ UDMincho', 'Noto Serif CJK JP',
                     'Hiragino Mincho ProN', 'Yu Mincho', 'Yu Gothic'):
            self.assertIn(f'"{name}"', article)
        for lang in ('ja', 'en'):
            text = (ROOT / 'templates' / 'paper' / lang / 'main.typ').read_text(encoding='utf-8')
            self.assertNotIn('#set text(font', text)

    def test_the_handout_template_gets_the_font_list(self):
        (self.d / 'handout.md').write_text('# 節\n\n本文。\n', encoding='utf-8')
        r = self.run_octavo('build', 'handout', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        font = typ.split('  font: ')[1].split('\n')[0]
        self.assertIn('BIZ UDGothic', font)
        self.assertNotIn('Mincho', font)
        self.assertIn('head-font: ((name: "Inter"', typ)

    def test_theorem_helpers_are_defined_before_first_use(self):
        tmpl = (ROOT / 'templates' / 'slides' / 'typst-slides.typ').read_text(encoding='utf-8')
        for name in ('theorem-counter', 'theorem-section', 'theorem(', 'labeled(',
                     'case(body)', 'question(body)', 'aside(body)', 'nb(body)',
                     'memo(body)', 'smallgray('):
            self.assertIn(name, tmpl)
        self.assertLess(tmpl.index('#let theorem-counter'),
                        tmpl.index('#show heading: it =>'))
        self.assertIn('theorem-counter.update(0)', tmpl)
        self.assertIn('theorem-section.step()', tmpl)

    def test_theorem_helpers_compile_and_reset_per_section(self):
        (self.d / 'slides.md').write_text(ded("""
            # 第1部

            ## はじめに

            本文。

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
            """), encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertIsNotNone(res['compiled'], res['report'])
        self.assertTrue(Path(res['compiled']).is_file())

    def test_a_captioned_figure_stays_on_its_slide(self):
        """A captioned figure after body text fits in the remaining slide height without spilling."""
        (self.d / 'assets' / 'figures').mkdir(parents=True)
        (self.d / 'assets' / 'figures' / 'trend.png').write_bytes(
            (ROOT / 'rust' / 'src' / 'placeholder_trend.png').read_bytes())
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\n\n[figure_ext]\ntypst-slides = ".png"\n', encoding='utf-8')
        (self.d / 'slides.md').write_text(ded("""
            ---
            title: 題
            ---

            ## 結果

            本文が1行ある。推移は@fig-trend。

            ![推移](assets/figures/trend.png){#fig-trend}

            ## まとめ

            おわり
            """), encoding='utf-8')
        r = self.run_octavo('build', 'slides', '--to', 'slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        pdf = Path(res['compiled']).read_bytes()
        # Title slide + 結果 + まとめ = 3 pages (spilling would make 4).
        self.assertEqual(len(re.findall(rb'/Type\s*/Page(?!s)', pdf)), 3)


class TypstNotes(unittest.TestCase):
    """Speaker script (typst-notes): where `::: notes` blocks go."""

    SRC = ded("""
        ## スライドの題

        - 項目

        ::: notes
        ここで*例*を出す。
        :::
    """)

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\n\n[documents.deck]\nsrc = "deck.md"\nprofile = "slides"\n'
            'targets = ["typst-slides", "typst-notes"]\n', encoding='utf-8')
        (self.d / 'deck.md').write_text(self.SRC, encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_slides_drop_notes_and_mark_their_positions(self):
        (self.d / 'deck.md').write_text(self.SRC + '\n::: notes\n2つ目\n:::\n', encoding='utf-8')
        r = self.run_octavo('build', 'deck', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        body = typ.split('#show: octavo-crossref-rules.with(', 1)[1]
        self.assertNotIn('例', body)
        self.assertNotIn('2つ目', body)
        self.assertNotIn('#octavo-note[', body)
        self.assertIn('#metadata(0) <octavo-note-at>', body)
        self.assertIn('#metadata(1) <octavo-note-at>', body)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_beamer_still_gets_the_div_itself(self):
        r = self.run_octavo('build', 'deck', '--to', 'beamer',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        tex = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('\\note{', tex)
        self.assertIn('例', tex)
        self.assertNotIn('octavo-note', tex)

    def test_a_figure_is_capped_so_the_note_fits_on_the_page(self):
        (self.d / 'deck.md').write_text(ded("""
            ## 題

            ::: notes
            ![推移](assets/figures/trend.png){#fig-trend}
            :::
            """), encoding='utf-8')
        r = self.run_octavo('build', 'deck', '--to', 'script',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        body = typ.split('#show: octavo-crossref-rules.with(', 1)[1]
        self.assertIn('height: 5cm', body)
        self.assertNotIn('1fr', body)

    def test_the_two_templates_define_the_same_helpers(self):
        """Both slide and script templates must define the same manuscript helpers."""
        def helpers(name):
            text = (ROOT / 'templates' / name).read_text(encoding='utf-8')
            body = '\n'.join(l for l in text.split('\n') if not l.lstrip().startswith('//'))
            return set(re.findall(r'^#let ([\w-]+)', body, re.M))
        slides = helpers('slides/typst-slides.typ')
        notes = helpers('slides/typst-notes.typ')
        self.assertEqual(slides - notes, set())
        self.assertEqual(notes - slides, {'octavo-note', 'octavo-script'})

    def test_helpers_are_defined_before_the_show_rule(self):
        text = (ROOT / 'templates' / 'slides' / 'typst-notes.typ').read_text(encoding='utf-8')
        show = text.index('#show heading: it =>')
        for name in ('octavo-note', 'case', 'question', 'aside', 'nb', 'memo', 'octavo-untitled-slide'):
            self.assertLess(text.index(f'#let {name}'), show, name)

    def test_a_real_script_pdf_comes_out(self):
        """Script with both speaker notes and theorem helpers compiles end to end."""
        (self.d / 'deck.md').write_text(self.SRC + ded("""

            ## 台本を試す

            - 見せる中身

            ```{=typst}
            #case[○○の場合]
            ```

            ::: notes
            ここは**話すだけ**。板書しない。
            :::
            """), encoding='utf-8')
        r = self.run_octavo('build', 'deck', '--to', 'script', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        compiled = Path(res['compiled'])
        self.assertTrue(compiled.is_file())
        self.assertEqual(compiled.name, 'deck-notes.pdf')
        out_typ = Path(res['outputs'][0])
        self.assertIn('#octavo-script(', out_typ.read_text(encoding='utf-8'))
        pages = json.loads((out_typ.parent / 'deck.notes.json').read_text(encoding='utf-8'))
        self.assertTrue((self.d / 'build' / 'slides' / 'deck.pdf').is_file())
        self.assertEqual(pages['pages'][-1], pages['count'])
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(compiled), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('話すだけ', text)
            self.assertIn('台本を試す', text)

    def test_the_script_keeps_only_the_notes(self):
        (self.d / 'deck.md').write_text(
            '## 題\n\n見せる\n\n::: notes\n話す[^a]\n:::\n\n- 項目\n\n'
            '  ::: notes\n  - 字下げ\n  :::\n\n[^a]: 脚注\n', encoding='utf-8')
        r = self.run_octavo('build', 'deck', '--to', 'script',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        body = typ.split('#show: octavo-crossref-rules.with(', 1)[1]
        self.assertNotIn('見せる', body)
        self.assertIn('話す', body)
        self.assertIn('\n- 字下げ', body)
        self.assertIn('脚注', body)
        self.assertIn('#octavo-script(json("deck.notes.json")', body)
        self.assertEqual(body.count('\n][\n'), 1)


class Poster(unittest.TestCase):
    """Posters (outputs: [poster]): scaffolding, front-matter validation, and overflow reporting."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(self.root), cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'poster', 'post').returncode, 0)
        self.src = self.root / 'docs' / 'post' / 'post.md'

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_new_poster_is_a_poster_document(self):
        docs = json.loads(self.run_octavo('documents', '--json').stdout)['documents']
        doc = next(d for d in docs if d['name'] == 'post')
        self.assertEqual((doc['outputs'], doc['profile']), (['poster'], 'poster'))
        self.assertIn('<!-- octavo:section poster -->',
                      (self.root / 'AGENTS.md').read_text(encoding='utf-8'))
        # Legacy projects without docs/ refuse `octavo new poster`.
        old = self.d / 'old'
        old.mkdir()
        (old / 'octavo.toml').write_text('lang = "en"\n', encoding='utf-8')
        r = self.run_octavo('new', 'poster', 'x', cwd=old)
        self.assertEqual(r.returncode, 1)
        self.assertIn('docs/', r.stdout + r.stderr)

    def test_mismatched_poster_rows_is_refused(self):
        self.src.write_text('---\noutputs: [poster]\nposter_rows: [1, 2]\n---\n\n# A\n',
                            encoding='utf-8')
        r = self.run_octavo('config', '--doc', 'post', '--json')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('poster_rows', r.stdout + r.stderr)

    def test_it_typesets_and_reports_an_overflow(self):
        self.src.write_text('---\ntitle: T\noutputs: [poster]\nqr: https://example.org\n---\n\n'
                            '# Short\n\nx\n\n# Long\n\n' + 'word ' * 4000 + '\n', encoding='utf-8')
        r = self.run_octavo('build', 'post', '--to', 'typst-poster', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertTrue((self.root / 'build' / 'poster' / 'post.pdf').is_file())
        self.assertTrue((self.root / 'build' / 'poster' / 'post-qr.svg').is_file())
        self.assertTrue(any('Long' in l and 'overflow' in l for l in res['report']), res['report'])
        self.assertFalse(any('Short' in l and 'overflow' in l for l in res['report']), res['report'])


class MarkedSelection(unittest.TestCase):
    """slides_select: marked — emit only blocks marked .on-slides."""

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

    def test_the_setting_is_checked_and_read_per_document(self):
        src = self.root / 'docs' / 'lec' / 'lec.md'
        src.parent.mkdir(parents=True)
        src.write_text('---\noutputs: [pdf, slides]\nsessions: true\nslides_select: marked\n---\n\n'
                       '# One\n\n## A\n\n### S {.on-slides}\n\nx\n\n# Two\n\n## B\n\ny\n',
                       encoding='utf-8')
        r = self.run_octavo('build', 'lec', '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        results = {(x['doc'], x['target']): x for x in json.loads(r.stdout)['results']}
        # Handout keeps unmarked sections; slides skip unmarked session 02.
        handout = Path(results[('lec', 'typst')]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('Two', handout)
        self.assertTrue(any('02' in l and '.on-slides' in l
                            for l in results[('lec-02', 'typst-slides')]['report']),
                        results[('lec-02', 'typst-slides')]['report'])
        # Invalid slides_select value is refused with a reason.
        src.write_text('---\nslides_select: some\n---\n', encoding='utf-8')
        r_bad = self.run_octavo('config', '--doc', 'lec', '--json')
        self.assertNotEqual(r_bad.returncode, 0)
        self.assertIn('slides_select', r_bad.stdout + r_bad.stderr)

    def test_a_deck_of_marked_parts_names_what_it_left_out_by_number(self):
        src = self.root / 'docs' / 't' / 't.md'
        src.parent.mkdir(parents=True)
        src.write_text('---\noutputs: [slides]\nslides_select: marked\n---\n\n# A\n\n## One\n\n'
                       '![Trend](../../assets/figures/trend.png){#fig-trend}\n\n'
                       '## Two {.on-slides}\n\nSee @fig-trend.\n', encoding='utf-8')
        r = self.run_octavo('build', 't', '--to', 'typst-slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = (self.root / 'build' / 'slides' / 't.typ').read_text(encoding='utf-8')
        self.assertNotIn('trend.pdf', typ)
        self.assertNotIn('<fig-trend>', typ.split('#let octavo')[0] + typ.split('= Two')[-1])


class FixedNumbers(unittest.TestCase):
    """Lecture decks keep the handout's figure/table/equation numbers."""

    def test_a_deck_keeps_the_handout_numbers(self):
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
        self.assertEqual(run('init', str(root), '--example', cwd=d).returncode, 0)
        src = root / 'docs' / 'c' / 'c.md'
        src.parent.mkdir(parents=True)
        src.write_text('---\noutputs: [pdf, slides]\nsessions: true\n---\n\n# W\n\n## A\n\n'
                       '::: {.pdf-only}\n![Only handout](../../assets/figures/trend.png)\n:::\n\n'
                       '### S\n\n![Both](../../assets/figures/trend.png){#fig-both}\n\n'
                       'See @fig-both.\n', encoding='utf-8')
        r = run('build', 'c-01', '--to', 'typst-slides', '--compile',
                '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = (root / 'build' / 'slides' / 'c-slides-01.typ').read_text(encoding='utf-8')
        self.assertIn('"fig-both": "1.2"', typ)
        if shutil.which('pdftotext'):
            text = subprocess.run(['pdftotext', str(root / 'build' / 'slides' / 'c-slides-01.pdf'), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('1.2', text)
            self.assertNotIn('1.1', text)


class LectureRequests(unittest.TestCase):
    """Lecture-notes features: conditionals, div lint, figure notes, untitled/empty sessions, qmd settings."""

    BASE_TOML = ('lang = "ja"\n\n[documents.lec]\nsrc = "lectures/lec.md"\n'
                 'profile = "handout"\ntargets = ["typst", "typst-slides"]\n'
                 'split_slides = true\n')

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'lectures').mkdir()
        self.notes = self.d / 'lectures' / 'lec.md'
        self.notes.write_text('# 回\n\n本文。\n', encoding='utf-8')
        (self.d / 'octavo.toml').write_text(self.BASE_TOML, encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_conditional_blocks_and_fenced_code(self):
        self.notes.write_text(ded("""
            # 回

            ## 枠

            - 親.

              ::: {.handout-only}
              - プリントだけ
              :::

              ::: {.slides-only}
              - スライドだけ
              :::

            ::: {.slide-only}
            SLIDE-ALIAS
            :::

            ```
            ::: {.slides-only}
            CODE-FENCE
            :::
            ```
            """), encoding='utf-8')
        r = self.run_octavo('build', 'lec', '--to', 'pdf,slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        pdf = (self.d / 'build' / 'pdf' / 'lec.typ').read_text(encoding='utf-8')
        self.assertIn('プリントだけ', pdf)
        self.assertNotIn('スライドだけ', pdf)
        self.assertNotIn('SLIDE-ALIAS', pdf)
        self.assertIn('::: {.slides-only}\nCODE-FENCE\n:::', pdf)
        slides = (self.d / 'build' / 'slides' / 'lec-slides-01.typ').read_text(encoding='utf-8')
        self.assertNotIn('プリントだけ', slides)
        self.assertIn('スライドだけ', slides)
        self.assertIn('SLIDE-ALIAS', slides)
        self.assertIn('::: {.slides-only}\nCODE-FENCE\n:::', slides)

    def test_lint_reports_blocks_pandoc_will_not_read(self):
        self.notes.write_text(ded("""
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
            """), encoding='utf-8')
        r = self.run_octavo('lint')
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn('4 ::: blocks', r.stdout)
        self.assertIn('put a blank line before the opening :::', r.stdout)
        self.assertIn('did you mean .slides-only?', r.stdout)
        self.assertIn('did you mean .handout-only?', r.stdout)
        self.assertNotIn('whatever-only', r.stdout)

    def test_no_lint_marks_and_phrases(self):
        (self.d / 'octavo.toml').write_text('lint_accepted = ["中間40%"]\n' + self.BASE_TOML,
                                            encoding='utf-8')
        self.notes.write_text(ded("""
            成績: 中間40%, 期末[60%]{.no-lint}, 演習 30%.

            ::: {.no-lint}
            出席 10%
            :::
            """), encoding='utf-8')
        r = self.run_octavo('lint')
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn('1 looks like a hand-typed number', r.stdout)
        self.assertIn('1: 30%   [percentage]', r.stdout)
        for skipped in ('40%   [', '60%   [', '10%   ['):
            self.assertNotIn(skipped, r.stdout)

    def test_a_misspelt_setting_is_named(self):
        self.notes.write_text('---\ntitle: x\nfirst-section-number: 0\nfont: y\n---\n# a\n',
                              encoding='utf-8')
        r = self.run_octavo('build', 'lec', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        report = json.loads(r.stdout)['results'][0]['report']
        typos = [line for line in report if 'not a setting' in line]
        self.assertEqual(len(typos), 1, report)
        self.assertIn('first-section-number', typos[0])
        self.assertIn('first_section', typos[0])

    def test_a_figure_note_stays_with_its_figure(self):
        (self.d / 'figures').mkdir()
        (self.d / 'figures' / 'trend.typ').write_text('#rect(width: 4cm, height: 2cm)\n', encoding='utf-8')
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
        r = self.run_octavo('build', 'lec', '--to', 'pdf,slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        results = {x['target']: x for x in json.loads(r.stdout)['results']}
        self.assertTrue(results['typst']['ok'], results['typst']['report'])
        pdf_typ = Path(results['typst']['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('#octavo-figure-group[', pdf_typ)
        self.assertIn('../../assets/figures/trend.pdf', pdf_typ)
        self.assertTrue(results['typst-slides']['ok'], results['typst-slides']['report'])
        slides_typ = Path(results['typst-slides']['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('#octavo-figure-group(size: 0.62em, h => [', slides_typ)
        self.assertIn('#octavo-untitled-slide()', slides_typ)
        self.assertNotIn('図のスライド', slides_typ)
        self.assertNotIn('[^t]', slides_typ)

    def test_no_title_and_no_lint_are_not_conditions(self):
        """`no-title` and `no-lint` are not output conditions; `no-title` applies only to slides."""
        self.notes.write_text(ded("""
            # 回

            ## 節

            ### 図だけ {.no-title}

            本文

            ::: {.slide .no-title}
            :::

            more [40%]{.no-lint}
            """), encoding='utf-8')
        r = self.run_octavo('build', 'lec', '--to', 'pdf,slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        slides = (self.d / 'build' / 'slides' / 'lec-slides-01.typ').read_text(encoding='utf-8')
        self.assertEqual(slides.count('#octavo-untitled-slide()'), 2)
        self.assertNotIn('図だけ', slides)
        self.assertIn('40%', slides)
        pdf = (self.d / 'build' / 'pdf' / 'lec.typ').read_text(encoding='utf-8')
        self.assertIn('図だけ', pdf)
        self.assertNotIn('#octavo-untitled-slide()', pdf)
        r_lint = self.run_octavo('lint')
        self.assertEqual(r_lint.returncode, 0, r_lint.stdout + r_lint.stderr)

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
        out = self.d / 'build' / 'slides'
        out.mkdir(parents=True, exist_ok=True)
        for name in ('lec-01.typ', 'lec-01.pdf', 'lec-two.typ', 'other.pdf'):
            (out / name).write_text('x', encoding='utf-8')
        r = self.run_octavo('build', 'lec', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        rs = json.loads(r.stdout)['results']
        self.assertEqual([x['doc'] for x in rs], ['lec-one', 'lec-two'])
        self.assertIn('nothing in it', '\n'.join(rs[1]['report']))
        self.assertEqual(sorted(p.name for p in out.iterdir()), ['lec-slides-one.typ', 'other.pdf'])

    def test_a_titled_marker_keeps_the_slides_at_the_third_level(self):
        """A titled session marker keeps slides at level 3 even when `#` remains."""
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
        r = self.run_octavo('build', 'lec-week1', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('slide-level: 3,', typ)
        self.assertIn('=== 教科書', typ)

    def test_a_slide_figure_leaves_only_its_captions_height(self):
        self.notes.write_text('# 回\n\n## 枠\n\n![推移](../assets/figures/x.png){#fig-x}\n',
                              encoding='utf-8')
        r = self.run_octavo('build', 'lec-01', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        body = typ.split('#show: octavo-crossref-rules.with(', 1)[1]
        self.assertIn('measure(figure(box(width: 100%, height: 0pt), caption: [推移])', body)
        self.assertIn('height: size.height - used', body)
        self.assertNotIn('3em', body)

    def test_a_qmd_says_it_runs_by_hand(self):
        (self.d / 'analysis').mkdir()
        (self.d / 'analysis' / '00-fetch.qmd').write_text(
            '---\ntitle: x\noctavo:\n  manual: true\n  deps:\n    - "data/raw/*"\n'
            'format: html\n---\n', encoding='utf-8')
        (self.d / 'data' / 'raw').mkdir(parents=True)
        (self.d / 'data' / 'raw' / 'a.csv').write_text('x', encoding='utf-8')
        (self.d / 'octavo.toml').write_text('analysis = ["analysis/*.qmd"]\n' + self.BASE_TOML,
                                            encoding='utf-8')
        r = self.run_octavo('analysis', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        u = next(u for u in json.loads(r.stdout)['units'] if u['key'] == 'analysis/00-fetch.qmd')
        self.assertTrue(u['manual'])

        # Explicit entry overrides the glob's per-file setting and is counted once.
        (self.d / 'octavo.toml').write_text(
            self.BASE_TOML + '\n[[analysis]]\nsrc = "analysis/*.qmd"\n\n'
            '[[analysis]]\nsrc = "analysis/00-fetch.qmd"\nmanual = false\n', encoding='utf-8')
        r2 = self.run_octavo('analysis', '--json')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        us = [u for u in json.loads(r2.stdout)['units'] if u['key'] == 'analysis/00-fetch.qmd']
        self.assertEqual(len(us), 1)
        self.assertFalse(us[0]['manual'])


class SlideBreaksAndChecks(unittest.TestCase):
    """Dashes directly under ATX headings and automatic overflow splitting."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'docs' / 'talk').mkdir(parents=True)
        (self.d / 'octavo.toml').write_text('lang = "ja"\n\n[documents.docs]\nsrc = "docs/*/"\n',
                                            encoding='utf-8')

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_a_dash_under_a_heading_is_not_its_underline(self):
        (self.d / 'docs' / 'talk' / 'talk.md').write_text(
            '---\ntitle: 題\noutputs: [slides]\n---\n\n'
            '### 官吏との対比\n- \n\n### みなし公務員\n- \n', encoding='utf-8')
        r = self.run_octavo('build', 'talk', '--to', 'typst-slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('== みなし公務員', typ)
        self.assertNotIn('\\#', typ)

    def test_a_slide_that_runs_over_is_reported(self):
        items = '\n'.join(f'- 項目 {i}' for i in range(30))
        (self.d / 'docs' / 'talk' / 'talk.md').write_text(
            f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 短い\n\n- 一つ\n\n'
            f'## 長い\n\n{items}\n', encoding='utf-8')
        r = self.run_octavo('build', 'talk', '--to', 'typst-slides', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        text = '\n'.join(res['report'])
        self.assertIn('長い（続き）', text)
        self.assertNotIn('短い', text)
        self.assertNotIn('runs over', text)
        typ = (self.d / 'build' / 'slides' / 'talk.typ').read_text(encoding='utf-8')
        self.assertIn('[長い（続き）]', typ)
        self.assertNotIn('octavo-at', typ)


class ContinuationSlides(unittest.TestCase):
    """Overflowing slides split cleanly so nested items move whole."""

    def test_a_nested_item_running_over_moves_whole(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'docs' / 'talk').mkdir(parents=True)
        (d / 'octavo.toml').write_text('lang = "ja"\n\n[documents.docs]\nsrc = "docs/*/"\n',
                                       encoding='utf-8')
        items = '\n'.join(f'- 項目 {i}\n  - 入れ子 {i}' for i in range(9))
        case = '事例の本文。' * 25
        (d / 'docs' / 'talk' / 'talk.md').write_text(
            f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 長い\n\n'
            f'::: {{.case #case-x title="題"}}\n{case}\n:::\n\n{items}\n\n## 次\n\n- 一つ\n',
            encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'build', 'talk', '--to', 'typst-slides',
                            '--compile', '--no-analysis', '--no-citations', '--offline', '--json'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertNotIn('runs over', '\n'.join(res['report']))
        typ = (d / 'build' / 'slides' / 'talk.typ').read_text(encoding='utf-8')
        parts = typ.split('[長い（続き）]')
        self.assertGreaterEqual(len(parts), 2)
        for part in parts[1:-1]:
            self.assertGreaterEqual(part.count('\n- 項目'), 2, part[:200])


class ContinuationMemo(Made):
    """The breaks found for a slide too full are kept: the next build does not search again, and gives the same deck."""

    def test_the_second_build_reuses_the_cuts_and_gives_the_same_deck(self):
        items = '\n'.join(f'- 項目 {i}' for i in range(30))
        md = self.write('talk', f'---\ntitle: 題\noutputs: [slides]\n---\n\n# 節\n\n## 長い\n\n{items}\n\n## 次\n\n- 一つ\n')
        memo = self.root / 'build' / 'slides' / 'talk.octavo-cuts.json'

        def build():
            got = self.build('talk', 'slides', '--compile')
            return '\n'.join(got['report']), Path(got['outputs'][0]).read_text(encoding='utf-8')

        report, first = build()
        self.assertIn('長い（続き）', report)
        kept = memo.read_bytes()
        report, second = build()
        self.assertEqual(second, first)
        self.assertIn('長い（続き）', report)                       # told as before
        # they were used, not found again: a break moved by hand stays where it was put
        moved = re.sub(r'\d+(?=[^\d]*$)', lambda m: str(int(m[0]) - 3), kept.decode('utf-8'))
        self.assertNotEqual(moved.encode('utf-8'), kept)
        memo.write_text(moved, encoding='utf-8')
        self.assertNotEqual(build()[1], first)
        memo.write_bytes(kept)
        # another text: searched for again, as if nothing were kept
        md.write_text(md.read_text(encoding='utf-8').replace('- 項目 3\n', '- 項目 3\n- 足した\n'), encoding='utf-8')
        third = build()[1]
        memo.unlink()
        self.assertEqual(build()[1], third)


class SlideLevelSetting(Made):
    """slide_level (the headings that make a slide) and slide_deeper_headings (those below it)."""

    def deck(self, front='', body='# 節\n\n## 1枚\n\n本文。\n\n### 深い見出し\n\n本文。\n', to='slides'):
        self.write('talk', f'---\ntitle: x\noutputs: [slides]\n{front}---\n\n{body}')
        return self.made('talk', to)

    def test_the_level_and_what_is_deeper(self):
        typ = self.deck()                                                    # the manuscript decides
        self.assertIn('slide-level: 2,', typ)
        self.assertIn('\n=== 深い見出し', typ)
        typ = self.deck('slide_level: 3\n')
        self.assertIn('slide-level: 3,', typ)
        self.assertIn('\n=== 深い見出し', typ)
        typ = self.deck('slide_deeper_headings: slide\n')
        self.assertIn('slide-level: 2,', typ)
        self.assertIn('\n== 深い見出し', typ)
        self.assertNotIn('=== 深い見出し', typ)

    def test_deeper_headings_to_slides_leaves_code_alone(self):
        typ = self.deck('slide_deeper_headings: slide\n',
                        '# 節\n\n## 1枚\n\na\n\n#### 深い {#sec-x}\n\n```\n#### コード\n```\n')
        self.assertIn('\n== 深い\n<sec-x>', typ)
        self.assertIn('\n#### コード', typ)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_beamer_takes_the_same_level(self):
        body = '## 節\n\n### 枠\n\n本文。\n\n#### 下\n\n本文。\n'                # no `#`: `##` is the top
        tex = self.deck('', body, 'beamer')
        self.assertIn('\\begin{frame}{枠}', tex)
        self.assertNotIn('\\begin{frame}{下}', tex)
        self.assertIn('\\begin{frame}{下}', self.deck('slide_level: 4\n', body, 'beamer'))

    def test_a_wrong_value_is_refused(self):
        for bad in ('slide_level = 0', 'slide_level = true', 'slide_level = "3"', 'slide_deeper_headings = "box"'):
            self.settings(bad)
            self.assertIn(bad.split()[0], self.octavo('documents', code=1).stderr, bad)


class SlideNumbering(Made):
    """Slides show no section numbers, so their figures count straight through (as in the handout, if there is one)."""

    def test_how_a_deck_counts(self):
        self.write('talk', '---\ntitle: T\noutputs: [slides]\n---\n\n# One\n\n## A\n\n::: {.question #question-a}\nx\n:::\n')

        def by_section():
            rules = re.search(r'#show: octavo-crossref-rules\.with\(.*', self.made('talk', 'slides'))[0]
            return re.search(r'within: (\w+)', rules)[1]

        self.assertEqual(by_section(), 'false')
        self.settings('crossref_numbering = "section"')
        self.assertEqual(by_section(), 'true')
        self.settings('slides_numbering = "1.1"')                              # numbered slides keep the old way
        self.assertEqual(by_section(), 'true')

    def test_the_crossref_rules_skip_captionless_figures(self):
        text = (ROOT / 'templates' / 'typst' / 'crossref.typ').read_text(encoding='utf-8')
        self.assertIn('it.caption == none and not it.has("label")', text)
