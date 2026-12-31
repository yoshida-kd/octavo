# -*- coding: utf-8 -*-
"""The .bib, citation styles, reference lists."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import tomllib
import unittest
from pathlib import Path

import twin
from suite.common import (
    BIB, ded, HAVE_PANDOC, Made, pdf_text, pdf_words, ROOT, rust_octavo, RustPlay, usual_style,
)


class BibTeX(unittest.TestCase):
    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.dir = Path(tempfile.mkdtemp()).resolve()
        self.p = self.dir / 'lit.bib'
        self.p.write_text(BIB, encoding='utf-8')
        (self.dir / 'draft.md').write_text('@smith2003 @exampleorg2011 @yamada2020 @noyear\n',
                                           encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.dir,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_accepted_as_octavo_toml_writes_it(self):
        for line, others in (('yamada2020 = { "no page range or DOI" = "紀要" }', True),
                             ('yamada2020 = { "ページも DOI もない" = "紀要" }', True),
                             ('yamada2020 = "紀要"', False)):
            (self.dir / 'octavo.toml').write_text(
                'bib_file = "lit.bib"\n[bib_accepted]\n' + line + '\n', encoding='utf-8')
            r = self.run_octavo('checkbib', '--json')
            self.assertEqual(r.returncode, 0, r.stderr)
            data = json.loads(r.stdout)
            acc = {(x['key'], x['issue']): x['reason'] for x in data['accepted']}
            self.assertEqual(acc.get(('yamada2020', 'no page range or DOI')), '紀要', line)
            self.assertNotIn(('noyear', 'no page range or DOI'), acc)
            self.assertEqual(any(x['key'] == 'yamada2020' for x in data['problems']), others, line)

    def test_the_older_settings_keep_every_comment(self):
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
        d = self.dir / 'old-comments'
        d.mkdir()
        (d / 'octavo.config.py').write_text(old, encoding='utf-8')
        r = self.run_octavo('migrate', '--toml', cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        doc = (d / 'octavo.toml').read_text(encoding='utf-8')
        self.assertEqual(tomllib.loads(doc), {
            'lang': 'ja',
            'documents': {'papers': {'src': 'papers/*/paper.md', 'targets': ['typst']}},
            'analysis': [{'src': 'analysis/a.qmd', 'manual': True}, {'src': 'analysis/b.qmd'}],
        })
        for c in ('about documents', 'about papers', 'where', 'first', 'in a list', 'after papers',
                  'at the end of documents', 'a loose note', 'a sample', '---- analysis', 'shared data',
                  'slow', 'the second', 'last'):
            self.assertEqual(len(re.findall('# ' + re.escape(c) + '$', doc, re.M)), 1, c + '\n' + doc)
        self.assertIn('# shared data\n[[analysis]]  # slow\nsrc = "analysis/a.qmd"', doc)
        self.assertIn('# the second\n[[analysis]]\nsrc = "analysis/b.qmd"', doc)
        # Commented sample stays before the first table so uncommenting keeps it top-level.
        self.assertLess(doc.index('figure_dir = "figs"'), doc.index('\n[documents.papers]'))

    def test_accepted_moves_from_the_older_settings(self):
        d = self.dir / 'old-accepted'
        d.mkdir()
        (d / 'octavo.config.py').write_text(
            "CONFIG = {'bib_accepted': {('a1', 'no publisher'): 'x', ('a1', 'no author'): 'y'}}\n",
            encoding='utf-8')
        r = self.run_octavo('migrate', '--toml', cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        loaded = tomllib.loads((d / 'octavo.toml').read_text(encoding='utf-8'))
        self.assertEqual(loaded['bib_accepted'], {'a1': {'no publisher': 'x', 'no author': 'y'}})
        self.assertEqual(self.run_octavo('config', '--json', cwd=d).returncode, 0)

    def test_clean_drops_noise_only(self):
        (self.dir / 'octavo.toml').write_text('bib_file = "lit.bib"\n', encoding='utf-8')
        out = self.dir / 'clean.bib'
        r = self.run_octavo('bib', 'clean', '--out', str(out))
        self.assertEqual(r.returncode, 0, r.stderr)
        t = out.read_text(encoding='utf-8')
        self.assertNotIn('file =', t)
        self.assertNotIn('abstract =', t)
        self.assertIn('title = {Report}', t)
        self.assertEqual(self.p.read_text(encoding='utf-8'), BIB)   # original untouched
        (self.dir / 'octavo.toml').write_text('bib_file = "clean.bib"\n', encoding='utf-8')
        r2 = self.run_octavo('checkbib', '--json')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertEqual(json.loads(r2.stdout)['entry_count'], 4)


class CSL(unittest.TestCase):
    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_csl(self, *args, exe=None, cache=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CACHE_HOME=str(cache or (self.d / 'empty-cache')))
        return subprocess.run([str(exe or rust_octavo()), 'csl', *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_find_local_prefers_project(self):
        (self.d / 'octavo.toml').write_text('lang = "en"\ncsl = "apa"\n', encoding='utf-8')
        (self.d / 'csl').mkdir()
        f = self.d / 'csl' / 'apa.csl'
        f.write_text('<style><title>APA</title></style>', encoding='utf-8')
        cache = self.d / 'cache'
        (cache / 'octavo' / 'csl').mkdir(parents=True)
        (cache / 'octavo' / 'csl' / 'apa.csl').write_text(
            '<style><title>Cached</title></style>', encoding='utf-8')
        r = self.run_csl('which', cache=cache)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        lines = [l.strip() for l in r.stdout.splitlines() if l.strip()]
        self.assertEqual(Path(lines[0]).resolve(), f.resolve())
        self.assertEqual(lines[1], 'APA')

    def test_chicago_falls_back_to_pandoc_default(self):
        # Run outside the repo clone so a repo-local csl/chicago-author-date.csl is not picked up.
        (self.d / 'octavo.toml').write_text('lang = "en"\ncsl = "chicago-author-date"\n',
                                            encoding='utf-8')
        exe = rust_octavo()
        if (ROOT / 'csl' / 'chicago-author-date.csl').is_file():
            relocated = self.d / exe.name
            try:
                os.link(exe, relocated)
            except OSError:
                shutil.copy2(exe, relocated)
            exe = relocated
        r = self.run_csl('which', exe=exe)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("pandoc's built-in chicago-author-date", r.stdout)


class CheckbibReport(unittest.TestCase):
    """`octavo checkbib --json` output shape and exit codes."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'draft.md').write_text(
            '# t\n\n@smith2003 と @missingkey1234 を引く。\n', encoding='utf-8')
        (self.d / 'literature.bib').write_text(BIB, encoding='utf-8')
        (self.d / 'octavo.toml').write_text(
            'draft = "draft.md"\nbib_file = "literature.bib"\n', encoding='utf-8')

    def checkbib_json(self) -> tuple[int, dict]:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'checkbib', '--json'], cwd=self.d,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return r.returncode, json.loads(r.stdout)

    def test_collect_shape_and_exit_code(self):
        code, data = self.checkbib_json()
        self.assertEqual(code, 1)
        self.assertEqual(data['entry_count'], 4)
        self.assertIn('smith2003', data['entries'])
        self.assertEqual(data['entries']['smith2003']['year'], '2003')
        self.assertIn('missingkey1234', data['missing'])
        self.assertNotIn('smith2003', data['missing'])
        self.assertEqual(len(data['missing']) + len(data['problems']), 1)
        roundtrip = json.loads(json.dumps(data, ensure_ascii=False))
        self.assertEqual(roundtrip['missing'], data['missing'])
        self.assertEqual(set(roundtrip['entries']), set(data['entries']))

        (self.d / 'draft.md').write_text('@smith2003\n', encoding='utf-8')
        code2, data2 = self.checkbib_json()
        self.assertEqual(code2, 0)
        self.assertEqual(data2['missing'], [])


class BibRekey(unittest.TestCase):
    """octavo bib rekey FILE: update citation keys across manuscripts and notes from a rename record."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        (self.root / 'docs/paper').mkdir(parents=True)
        (self.root / 'literature').mkdir()
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\nbib_file = "literature/literature.bib"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        (self.root / 'docs/paper/paper.md').write_text('---\ntitle: T\noutputs: [pdf]\n---\n\n# Intro\n', encoding='utf-8')
        (self.root / 'literature/literature.bib').write_text('', encoding='utf-8')
        self.record = self.d / 'zotero-keys.json'
        self.record.write_text(json.dumps({'renamed': [
            {'key': 'A1', 'title': 'x', 'old': 'smith2009a', 'new': 'smith2009', 'at': '2026-12-21'},
            {'key': 'B2', 'title': 'y', 'old': 'lee2010b', 'new': 'lee2010', 'at': '2026-12-21'},
        ]}), encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *extra):
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'bib', 'rekey', *extra], cwd=self.root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        return r.returncode, r.stdout + r.stderr

    def test_command_rewrites_manuscripts_and_notes(self):
        doc = self.root / 'docs/paper/paper.md'
        doc.write_text(doc.read_text(encoding='utf-8') + '\nSee @smith2009a and [@lee2010b].\n', encoding='utf-8')
        (self.root / 'notes').mkdir(exist_ok=True)
        note = self.root / 'notes/n.md'
        note.write_text('memo @lee2010b\r\n', encoding='utf-8', newline='')
        before = doc.read_text(encoding='utf-8')
        code, out = self.run_cli(str(self.record), '--dry-run')
        self.assertEqual(code, 0, out)
        self.assertEqual(doc.read_text(encoding='utf-8'), before)
        code, out = self.run_cli(str(self.record))
        self.assertEqual(code, 0, out)
        self.assertIn('See @smith2009 and [@lee2010].', doc.read_text(encoding='utf-8'))
        self.assertEqual(note.read_bytes(), b'memo @lee2010\r\n')
        self.assertIn('octavo bib pull', out)

    def test_bib_entries_only_with_the_flag(self):
        bib_p = self.root / 'literature/literature.bib'
        bib_p.write_text('@article{smith2009a,\n  title={A}\n}\n\n@book{lee2010b,\n  title={B}\n}\n'
                         '@book{lee2010,\n  title={C}\n}\n', encoding='utf-8')
        self.run_cli(str(self.record))
        self.assertIn('@article{smith2009a,', bib_p.read_text(encoding='utf-8'))
        code, out = self.run_cli(str(self.record), '--bib')
        self.assertEqual(code, 0, out)
        text = bib_p.read_text(encoding='utf-8')
        self.assertIn('@article{smith2009,', text)
        self.assertIn('@book{lee2010b,', text)
        self.assertIn('lee2010b', out)

    def test_needs_a_file(self):
        code, out = self.run_cli()
        self.assertEqual(code, 2)
        self.assertIn('usage:', out.lower())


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
        """What each page says; those of an appendix apart are in self.appendix."""
        def one(mode: str) -> tuple:
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            root = d / 'p'
            self.project(root, {}, 'bib_file = "l.bib"\n', files={
                'docs/lec/lec.md': (self.HEAD if head is None else head) + body, 'l.bib': self.BIB})
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', OCTAVO_RUST=str(self.exe),
                       TYPST_IGNORE_SYSTEM_FONTS='1')
            r = subprocess.run([str(self.exe), 'build', 'lec', '--compile', '--json'], cwd=root, env=env, capture_output=True,
                               text=True, encoding='utf-8')
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            return tuple([' '.join(p.split()) for p in pdf_words(f).split('\f')[:-1]] if f.exists() else []
                         for f in (root / 'build/pdf/lec.pdf', root / 'build/pdf/lec-appendix.pdf'))
        self.made, self.appendix = twin.check(self, one('rust'))
        return self.made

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

    def test_each_section_of_the_appendix_does_too(self):
        body = ('\\session{One} {#w1}\n\n# Alpha\n\nText.\n\n# Beta\n\nText.\n\n# Extra {.appendix}\n\nMore.\n\n'
                '## Within\n\nx\n\n# Second\n\nEven more.\n\n# Third {.appendix}\n\nThe last.\n')
        for front, pages in (('', [['A', 'Extra', 'Within'], ['B', 'Second'], ['C', 'Third']]),
                             ('pagebreak: none\n', [['A', 'Extra', 'Within', 'B', 'Second', 'C', 'Third']]),
                             ('pagebreak: section\n', [['A', 'Extra', 'Within'], ['B', 'Second'], ['C', 'Third']])):
            for apart in ('false', 'true'):
                self.pages(body, self.HEAD.replace('outputs', f'appendix_separate: {apart}\n{front}outputs'))
                made = self.appendix if apart == 'true' else [p for p in self.made if re.search(r'A-\d+$', p)]
                self.assertEqual(len(made), len(pages), (front, apart, made))
                for page, words in zip(made, pages):
                    for w in words:
                        self.assertIn(w, page.split())

    def test_without_sessions_it_already_did(self):
        # every `#` starts a page there, the reference list's heading among them
        pages = self.pages('# Alpha\n\nText [@a2020].\n', '---\ntitle: L\noutputs: [pdf]\n---\n\n')
        self.assertEqual([p.split()[0] for p in pages], ['L', '1', 'References'])


class SlideBibliography(unittest.TestCase):
    """slides_bibliography: slide / off / sheet (separate A4 references sheet) / both."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(self.root), '--example', cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'lecture', 'notes', '--example').returncode, 0)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_none_in_the_front_matter_means_off(self):
        src = self.root / 'docs' / 'notes' / 'notes.md'
        text = src.read_text(encoding='utf-8')
        for value, want in (('none', 'off'), ('sheet', 'sheet'), ('true', 'slide')):
            src.write_text(text.replace('---\n', f'---\nslides_bibliography: {value}\n', 1),
                           encoding='utf-8')
            r = self.run_octavo('config', '--doc', 'notes', '--json')
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            rows = {row['key']: row['value'] for row in json.loads(r.stdout)['settings']}
            self.assertEqual(rows['slides_bibliography'], want)
        src.write_text(text.replace('---\n', '---\nslides_bibliography: maybe\n', 1), encoding='utf-8')
        r_bad = self.run_octavo('config', '--doc', 'notes', '--json')
        self.assertNotEqual(r_bad.returncode, 0)
        self.assertIn('slides_bibliography', r_bad.stdout + r_bad.stderr)

    def test_a_sheet_is_made_beside_the_deck(self):
        src = self.root / 'docs' / 'notes' / 'notes.md'
        src.write_text(src.read_text(encoding='utf-8').replace('---\n', '---\nslides_bibliography: sheet\n', 1),
                       encoding='utf-8')
        r = self.run_octavo('build', 'notes-02', '--to', 'typst-slides',
                            '--compile', '--no-analysis', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        compiled = Path(res['compiled']).resolve()
        sheet = compiled.with_name(compiled.stem + '-references.pdf')
        self.assertTrue(sheet.is_file(), res['report'])
        self.assertIn(sheet, [Path(p).resolve() for p in res['outputs']])
        if shutil.which('pdftotext'):
            deck = subprocess.run(['pdftotext', '-enc', 'UTF-8', str(compiled), '-'],
                                  capture_output=True, text=True, encoding='utf-8').stdout
            self.assertNotIn('参考文献', deck)
        # Switching back to slide removes the separate sheet.
        src.write_text(src.read_text(encoding='utf-8').replace('slides_bibliography: sheet', 'slides_bibliography: slide'),
                       encoding='utf-8')
        r2 = self.run_octavo('build', 'notes-02', '--to', 'typst-slides',
                             '--compile', '--no-analysis', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertFalse(sheet.exists())


class CitationsByLanguage(unittest.TestCase):
    """Japanese documents format English works by CSL and Japanese (langid) works in Japanese."""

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

    # APA-like style (& between two authors, comma before year); inline so CI needs no cache.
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

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'literature.bib').write_text(self.BIB, encoding='utf-8')
        (self.d / 'csl').mkdir()
        (self.d / 'csl' / 'apa.csl').write_text(self.APA_LIKE, encoding='utf-8')
        (self.d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        (self.d / 'draft.md').write_text('[@yamada2020]\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, toml_text: str | None = None,
                   draft: str | None = None) -> subprocess.CompletedProcess:
        if toml_text is not None:
            (self.d / 'octavo.toml').write_text(toml_text, encoding='utf-8')
        if draft is not None:
            (self.d / 'draft.md').write_text(draft, encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_only_japanese_documents_use_the_filter(self):
        cases = (
            ('lang = "ja"\ncsl = "apa"\n', True),
            ('lang = "en"\ncsl = "apa"\n', False),
            ('lang = "ja"\ncsl = "apa"\ncitations_by_language = false\n', False),
            ('lang = "ja"\ncsl = "apa"\ncsl_locale = "en-US"\n', False),
        )
        for toml_text, want_ja in cases:
            with self.subTest(toml_text=toml_text.strip()):
                r = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                                    toml_text=toml_text, draft='[@yamada2020]。\n')
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                body = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
                self.assertEqual('「日本語論文の例」' in body, want_ja, body)
                self.assertEqual('山田・田中, 2020' in body, want_ja, body)

    def test_japanese_entries_do_not_depend_on_the_style(self):
        r = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                            toml_text='lang = "ja"\ncsl = "apa"\n',
                            draft='[@yamada2020]、[@sato2018]、[@kato2015]、[@ito2021]。\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        out = out.replace('--', '–').replace('/\\/', '//')
        self.assertIn('山田・田中, 2020', out)
        self.assertIn('佐藤ほか, 2018', out)
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12: 1–20.', out)
        self.assertIn('加藤五郎（2015）「論文集の章」中村六郎編『論文集の名前』見本出版, 10–20.', out)
        self.assertIn('伊藤七子（2021）「号と DOI」『見本学会誌』3（2）: 5–9.', out)
        self.assertIn('https://doi.org/10.1234/abcd', out)
        self.assertNotIn('山田太郎.', out)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_the_form_of_japanese_works_can_be_chosen_and_gated(self):
        text = '[@yamada2020]、[@sato2018]、[@kato2015]、[@ito2021]。\n'
        r = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                            toml_text='lang = "ja"\njapanese_citation_form = "fullwidth"\n', draft=text)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        out = out.replace('--', '–').replace('/\\/', '//')
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12巻、1–20頁。', out)
        self.assertIn('佐藤一郎・鈴木次郎・高橋三郎・伊藤四郎（2018）『日本語の本』見本出版。', out)
        self.assertIn('加藤五郎（2015）「論文集の章」中村六郎編『論文集の名前』見本出版、10–20頁。', out)
        self.assertIn('伊藤七子（2021）「号と DOI」『見本学会誌』3巻2号、5–9頁。', out)
        self.assertIn('https://doi.org/10.1234/abcd', out)

        r2 = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                             toml_text='lang = "ja"\njapanese_citation_form = "period"\n', draft=text)
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        out2 = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8').replace('--', '–')
        self.assertIn('山田太郎・田中花子．2020．「日本語論文の例」『見本学会誌』12巻、1–20頁。', out2)
        self.assertIn('山田・田中 2020', out2)

        # Form is ignored when citations_by_language is turned off.
        r3 = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                             toml_text='lang = "ja"\njapanese_citation_form = "period"\ncitations_by_language = false\n',
                             draft=text)
        self.assertEqual(r3.returncode, 0, r3.stdout + r3.stderr)
        out3 = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertNotIn('山田太郎・田中花子．2020．', out3)

    def test_the_samples_are_made_from_the_forms(self):
        r = self.run_octavo('config', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        row = next(x for x in json.loads(r.stdout)['settings'] if x['key'] == 'japanese_citation_form')
        self.assertEqual(dict(zip(row['choices'], row['samples'])), {
            'standard': '山田太郎・田中花子（2020）「題」『誌名』12（3）: 1–20.',
            'fullwidth': '山田太郎・田中花子（2020）「題」『誌名』12巻3号、1–20頁。',
            'period': '山田太郎・田中花子．2020．「題」『誌名』12巻3号、1–20頁。',
        })

    def test_a_project_adds_a_form_and_changes_a_part(self):
        toml = ded("""
            lang = "ja"
            japanese_citation_form = "mine"

            [japanese_citation_forms.mine]
            base = "fullwidth"
            head = "{author}［{year}］"

            [japanese_citation_forms.standard]
            stop = ""
            """)
        r = self.run_octavo('config', '--json', toml_text=toml)
        self.assertEqual(r.returncode, 0, r.stderr)
        row = next(x for x in json.loads(r.stdout)['settings'] if x['key'] == 'japanese_citation_form')
        self.assertEqual(row['choices'], ['standard', 'fullwidth', 'period', 'mine'])
        self.assertEqual(len(row['samples']), 4)
        samples = dict(zip(row['choices'], row['samples']))
        self.assertEqual(samples['mine'], '山田太郎・田中花子［2020］「題」『誌名』12巻3号、1–20頁。')
        self.assertTrue(samples['standard'].endswith('1–20'))

        self.assertEqual(self.run_octavo('config', 'set', 'japanese_citation_form', 'period').returncode, 0)
        self.assertNotEqual(self.run_octavo('config', 'set', 'japanese_citation_form', 'nenpo').returncode, 0)

    def test_invalid_or_unknown_forms_are_refused(self):
        bad_forms = (
            ('[japanese_citation_forms.x]\nhead = "{author}"\n', 'lacks'),
            ('[japanese_citation_forms.x]\nbase = "nope"\n', 'nope'),
            ('[japanese_citation_forms.x]\nbase = "standard"\nheading = ""\n', 'heading'),
            ('[japanese_citation_forms.x]\nbase = "standard"\nstop = "{year}"\n', '{year}'),
            ('[japanese_citation_forms.x]\nbase = "y"\n[japanese_citation_forms.y]\nbase = "x"\n',
             'its own base'),
        )
        for extra, says in bad_forms:
            with self.subTest(says=says):
                r = self.run_octavo('config', '--json', toml_text='lang = "ja"\n' + extra)
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(says, r.stderr)
        r_unk = self.run_octavo('config', '--json', toml_text='lang = "ja"\njapanese_citation_form = "nenpo"\n')
        self.assertNotEqual(r_unk.returncode, 0)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_the_filter_uses_the_parts_it_is_given(self):
        toml = ded("""
            lang = "ja"
            japanese_citation_form = "mine"

            [japanese_citation_forms.mine]
            base = "fullwidth"
            head = "{author}［{year}］"
            book_title = "〈{title}〉"
            pages_sep = " "
            """)
        r = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                            toml_text=toml, draft='[@yamada2020]、[@sato2018]、[@ito2021]。\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        out = out.replace('--', '–').replace('/\\/', '//')
        self.assertIn('山田太郎・田中花子［2020］「日本語論文の例」『見本学会誌』12巻 1–20頁。', out)
        self.assertIn('〈日本語の本〉見本出版。', out)
        self.assertIn('『見本学会誌』3巻2号 5–9頁。', out)
        self.assertIn('https://doi.org/10.1234/abcd', out)
        self.assertIn('山田・田中 2020', out)
        r_cfg = self.run_octavo('config', '--json')
        row = next(x for x in json.loads(r_cfg.stdout)['settings'] if x['key'] == 'japanese_citation_form')
        self.assertEqual(dict(zip(row['choices'], row['samples']))['mine'],
                         '山田太郎・田中花子［2020］「題」『誌名』12巻3号 1–20頁。')

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_each_work_in_its_own_language(self):
        r = self.run_octavo('build', '--to', 'pdf', '--no-analysis', '--offline', '--json',
                            toml_text='lang = "ja"\n',
                            draft='@smith2003、[@yamada2020]、@sato2018。\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        out = out.replace('--', '–').replace('/\\/', '//')
        self.assertIn('Smith et al. (#link(<ref-smith2003>)[2003])', out)
        self.assertIn('山田・田中 2020', out)
        self.assertIn('佐藤ほか (#link(<ref-sato2018>)[2018])', out)
        self.assertIn('Ann Taylor, Bob Brown, and Carl Green. 2003.', out)
        self.assertIn('“An Example Article.”', out)
        self.assertIn('山田太郎・田中花子（2020）「日本語論文の例」『見本学会誌』12: 1–20.', out)
        self.assertIn('伊藤四郎（2018）『日本語の本』見本出版.', out)
        self.assertNotIn('年', out)
        self.assertNotIn('ほか (2003', out)


@unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
class CitationCache(Made):
    """LaTeX and Word, whose citations pandoc sets: the last result is used again while the citations are the same (citecache.lua)."""

    def test_the_last_result_is_used_only_for_the_same_citations(self):
        for lang in ('ja', 'en'):
            with self.subTest(lang):
                self.root = self.d / lang
                self.octavo('init', str(self.root), '--lang', lang, cwd=self.d)
                self.octavo('new', 'paper', 'paper', '--example', '--tex')
                src = self.root / 'docs' / 'paper' / 'paper.md'
                first = self.made('paper', 'latex')
                self.assertNotIn('octavo-cite', first)
                (kept,) = (self.root / 'build').rglob('.*.octavo-cites.json')
                self.assertEqual(self.made('paper', 'latex'), first)
                # that it was used shows when what is kept says something else
                text = kept.read_text(encoding='utf-8')
                self.assertIn('2020', text)
                kept.write_text(text.replace('2020', '2999'), encoding='utf-8')
                self.assertIn('2999', self.made('paper', 'latex'))
                # other citations: not used
                body = src.read_text(encoding='utf-8')
                key = re.findall(r'@(\w+\d{4})', re.sub(r'<!--.*?-->', '', body, flags=re.S))[-1]
                at = body.rindex('@' + key) + len(key) + 1
                src.write_text(body[:at] + ', p. 77' + body[at:], encoding='utf-8')
                changed = self.made('paper', 'latex')
                self.assertIn('77', changed)
                self.assertNotIn('2999', changed)
                kept.unlink()
                self.assertEqual(self.made('paper', 'latex'), changed)


class AppendixAfterReferences(Made):
    """The appendix of lecture notes: body, references, appendix (from A-1). It is a PDF of its own, too."""

    def notes(self, front='', cite='[@yamada2020]'):
        self.write('lec', f'---\ntitle: 題\noutputs: [pdf]\nsessions: true\n{front}---\n\n# 第1回\n\n本文です{cite}。\n\n'
                          f'# 追加の資料 {{.appendix}}\n\n付録の本文です{cite}。\n')
        usual_style(self.root)
        (self.root / 'literature').mkdir(exist_ok=True)
        (self.root / 'literature' / 'literature.bib').write_text(
            '@article{yamada2020,\n author={山田, 太郎},\n title={見本},\n journal={誌},\n year={2020},\n langid={japanese}}\n', encoding='utf-8')

    def body(self, *more):
        typ = self.made('lec', 'typst', *more)
        return typ[typ.index('#show: octavo-crossref-rules.with('):]

    @unittest.skipUnless(shutil.which('pdftotext'), 'pdftotext is required')
    def test_the_appendix_is_a_pdf_of_its_own_with_its_own_page_numbers(self):
        self.notes()
        main = Path(self.build('lec', 'typst', '--compile')['compiled'])
        app = pdf_text(main.with_name('lec-appendix.pdf'), '-layout')
        self.assertIn('付録の本文です', app)
        self.assertIn('A-1', app)
        text = pdf_text(main, '-layout')
        self.assertIn('本文です', text)
        self.assertNotIn('付録の本文です', text)
        self.notes('appendix_separate: false\n')
        main = Path(self.build('lec', 'typst', '--compile')['compiled'])
        self.assertFalse(main.with_name('lec-appendix.pdf').exists())
        text = pdf_text(main, '-layout')
        self.assertIn('付録の本文です', text)
        self.assertIn('A-1', text)

    def test_the_references_are_placed_before_the_appendix(self):
        self.notes()
        body = self.body()
        self.assertLess(body.index('<refs>'), body.index('#show: octavo-appendix'))
        self.assertEqual(body.count('<refs>'), 1)                              # no second one at the end
        self.notes('appendix_after_references: false\n')                       # the older order, by a setting
        body = self.body()
        self.assertLess(body.index('#show: octavo-appendix'), body.index('<refs>'))
        self.notes(cite='')                                                    # nothing cited: no heading for it
        self.assertNotIn('<refs>', self.body())
