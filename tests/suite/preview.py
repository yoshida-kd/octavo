# -*- coding: utf-8 -*-
"""The preview server."""
from __future__ import annotations

import hashlib
import json
import os
import random
import re
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from suite.common import HAVE_PANDOC, Made, make_project, pdf_text, pdf_words, rust_octavo, RustPlay
from suite.building import RustBuildCommand
from suite.building import TypstWithoutPandoc


class PreviewBeforeSaving(unittest.TestCase):
    """The preview server builds the text the editor has, not saved yet (`texts`): what auto-save shows first."""

    def test_the_text_of_the_editor(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        exe = rust_octavo()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve() / 'p'
            md = root / 'docs' / 'lec' / 'lec.md'
            md.parent.mkdir(parents=True)
            (root / 'octavo.toml').write_text('lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
            text = '---\ntitle: T\noutputs: [pdf, slides]\n---\n\n# One\n\nsaved words\n'
            md.write_text(text, encoding='utf-8')
            new = text.replace('saved', 'unsaved')
            asks = [{'texts': {str(md): new}}, {}, {'texts': {str(md): new.replace('\n', '\r\n')}}, {'texts': {str(root / 'no.md'): 'x'}},
                    # what only Python could answer is not answered from the older file
                    {'texts': {str(md): new}, 'to': 'odd'}]
            lines = ''.join(json.dumps({'id': i, 'doc': 'lec', 'to': 'typst-slides', **a}) + '\n' for i, a in enumerate(asks))
            env = {**os.environ, 'OCTAVO_LANG': 'en'}
            typ, seen = root / 'build' / 'slides' / 'lec.typ', []
            proc = subprocess.Popen([str(exe), 'preview-server'], cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    stderr=subprocess.DEVNULL, text=True, encoding='utf-8')
            for line in lines.splitlines():
                proc.stdin.write(line + '\n')
                proc.stdin.flush()
                while True:
                    a = json.loads(proc.stdout.readline())
                    if 'event' not in a:
                        break
                seen.append((a['id'], a['ok'], a.get('draft'), 'unsaved words' in typ.read_text(encoding='utf-8')))
            proc.communicate('{"quit": true}\n', timeout=60)
            self.assertEqual(seen[:4], [(0, True, True, True), (1, True, None, False), (2, True, True, True), (3, True, None, False)])
            self.assertEqual(seen[4][:3], (4, False, False))
            self.assertEqual(md.read_text(encoding='utf-8'), text)


class LaidOutAgain(unittest.TestCase):
    """The resident Typst starts from the last layout (rust/src/relayout.rs): what comes out must be what a fresh one
    makes, whatever was changed between; and the pages in view come before the whole PDF (`near`)."""

    HEAD = ('#set page(height: 200pt, numbering: "1 / 1", header: context [#counter(page).display() of #counter(page).final().first(): '
            '#query(selector(heading).before(here())).map(h => h.body).join[, ]])\n#set heading(numbering: "1.1")\n#outline()\n')

    def test_the_same_as_from_nothing(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        exe, d = rust_octavo(), Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        typ, rng = d / 'x.typ', random.Random(3)
        parts = [f'= Part {i} <p{i}>\n' + 'Words of it. ' * 30 + f'See @p{(i * 7 + 3) % 12} on #context locate(<p{i}>).page().\n'
                 for i in range(12)]

        def start():
            p = subprocess.Popen([str(exe), 'typst-server'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL, text=True, encoding='utf-8')
            self.addCleanup(p.stdout.close)
            return p

        def ask(p, pdf):
            p.stdin.write(json.dumps({'root': str(d), 'main': str(typ), 'pdf': str(d / pdf), 'cwd': str(d)}) + '\n')
            p.stdin.flush()
            a = json.loads(p.stdout.readline())
            data = re.sub(rb'/(CreationDate|ModDate)\s*\([^)]*\)|/ID\s*\[[^]]*\]|<xmp:\w+Date>[^<]*|<xmpMM:\w+>[^<]*', b'',
                          (d / pdf).read_bytes()) if a['ok'] else b''
            return a['ok'], a['output'], a['pages'], hashlib.sha256(data).hexdigest()

        warm, seen = start(), set()
        for n in range(25):
            now = list(parts)
            for _ in range(rng.randint(1, 3)):
                i = rng.randrange(len(now))
                what = rng.choice(('words', 'gone', 'new', 'break', 'swap'))
                if what == 'words':
                    now[i] += 'More words. ' * rng.randint(1, 60)
                elif what == 'gone' and rng.random() < 0.5:
                    del now[i]                    # and with it a label others refer to: an error, said the same way
                elif what == 'new':
                    now.insert(i, '== New one\nText.\n')
                elif what == 'break':
                    now[i] += '#pagebreak()\n'
                else:
                    now[i], now[0] = now[0], now[i]
            typ.write_text(self.HEAD + '\n'.join(now), encoding='utf-8')
            fresh = start()
            got, want = ask(warm, 'warm.pdf'), ask(fresh, 'fresh.pdf')
            fresh.communicate('{"quit": true}\n', timeout=60)
            self.assertEqual(got, want, n)
            seen.add(got[0])
        warm.communicate('{"quit": true}\n', timeout=60)
        self.assertEqual(seen, {True, False})

    def test_the_pages_in_view_come_first(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve() / 'p'
            md = root / 'docs' / 'a' / 'a.md'
            md.parent.mkdir(parents=True)
            (root / 'octavo.toml').write_text('lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
            text = '---\ntitle: T\noutputs: [pdf]\n---\n\n' + '\n\n\\newpage\n\n'.join(f'# Part {i}\n\nwords' for i in range(6))
            proc = subprocess.Popen([str(rust_octavo()), 'preview-server'], cwd=root, stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding='utf-8',
                                    env={**os.environ, 'OCTAVO_LANG': 'en'})

            def ask(**more):
                md.write_text(text + f'\n\n{len(events)}\n', encoding='utf-8')
                proc.stdin.write(json.dumps({'id': len(events), 'doc': 'a', 'to': 'typst', **more}) + '\n')
                proc.stdin.flush()
                before = []
                while True:
                    m = json.loads(proc.stdout.readline())
                    if m.get('event') == 'pages':
                        before.append(m)
                    elif 'event' not in m:
                        events.append(before)
                        return m
            events = []
            pdf = Path(ask()['results'][0]['compiled'])
            pages = len(re.findall(rb'/Type\s*/Page\b', pdf.read_bytes()))
            self.assertGreaterEqual(pages, 6)
            ask(near={'from': 2, 'to': 3, 'pages': pages})
            ask(near={'from': pages, 'to': pages + 1, 'pages': pages + 1})  # a page that is gone: only the whole
            ask()
            proc.communicate('{"quit": true}\n', timeout=60)
            self.assertEqual([len(e) for e in events], [0, 1, 0, 0])
            import base64
            first = events[1][0]
            import zlib
            data = zlib.decompress(base64.b64decode(first['packed'], validate=True), -15)
            self.assertEqual((first['id'], first['from'], first['pages']), (1, 2, pages))
            self.assertTrue(data.startswith(b'%PDF'))
            self.assertEqual(len(re.findall(rb'/Type\s*/Page\b', data)), 2)


class WordsAtOnce(unittest.TestCase):
    """While someone types, the preview server makes the pages in view alone (`quick`, rust/src/quick.rs): only when words
    changed, and then the very pages the whole document has; a whole layout stops for the next key (`yields`)."""

    TEXT = ('---\ntitle: T\noutputs: [pdf]\nsessions: true\n---\n\n' + '\n'.join(
        f'# Part {i}\n\nWords of part {i} that say what it is about.[^n{i}]\n\n[^n{i}]: A note on part {i} here.\n\n'
        f'- one thing in part {i}\n- another thing in part {i}\n\n'
        f'::: {{.case #case-c{i}}}\nThe case of part {i} is told here.\n:::\n\nSee @case-c{i} and @case-c{(i + 1) % 6}.\n\n'
        + ('\\newpage\n\n' if i % 2 else '') for i in range(6)))

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve() / 'p'
        self.md = root / 'docs' / 'a' / 'a.md'
        self.md.parent.mkdir(parents=True)
        (root / 'octavo.toml').write_text('lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        self.md.write_text(self.TEXT, encoding='utf-8')
        self.proc = subprocess.Popen([str(rust_octavo()), 'preview-server'], cwd=root, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding='utf-8',
                                     env={**os.environ, 'OCTAVO_LANG': 'en'})
        self.addCleanup(self.proc.stdout.close)
        self.addCleanup(self.proc.communicate, '{"quit": true}\n', timeout=60)
        self.n = 0
        self.say()
        whole = self.answer()[0]['results'][0]
        self.pages = len(re.findall(rb'/Type\s*/Page\b', Path(whole['compiled']).read_bytes()))

    def say(self, **more):
        self.n += 1
        if 'text' in more:
            more['texts'] = {str(self.md): more.pop('text')}
        if 'at' in more:
            page = more.pop('at')
            more['near'] = {'from': page, 'to': page + 1, 'pages': self.pages}
        self.proc.stdin.write(json.dumps({'id': self.n, 'doc': 'a', 'to': self.TO, **more}) + '\n')
        self.proc.stdin.flush()

    def answer(self):
        import base64
        import zlib
        pages = None
        while True:
            m = json.loads(self.proc.stdout.readline())
            if m.get('event') == 'pages':
                fresh, last = zlib.decompress(base64.b64decode(m['packed']), -15), getattr(self, 'last', b'')
                if 'parts' in m:                                           # what differs from the last
                    got, used = b'', 0
                    for at, n in m['parts']:
                        got += fresh[used:used + n] if at < 0 else last[at:at + n]
                        used += n if at < 0 else 0
                    self.assertEqual(used, len(fresh))
                    fresh = got
                self.assertEqual(len(fresh), m['size'])
                self.last, self.event = fresh, m
                pages = re.sub(rb'/(CreationDate|ModDate)\s*\([^)]*\)|/ID\s*\[[^]]*\]|<xmp:\w+Date>[^<]*|<xmpMM:\w+>[^<]*|'
                               rb'(?<=\n)\d{10} \d{5} [fn]|startxref\s+\d+|/Length \d+', b'', fresh)
            elif 'event' not in m:
                return m, pages

    def ready(self, **view):
        """The server gets ready for the next words after it has answered, until someone is waiting: asked for the pages in
        view without a text, it answers once it is ready. (A wait of 0.3 s was too short for a deck on the CI's Windows.)"""
        self.say(quick=True, **view)
        self.assertTrue(self.answer()[0]['quick'])

    def drawn(self, pdf):
        """What is on the pages, without what an export writes about itself."""
        return re.findall(rb'>>\nstream\n(q .*?)\nendstream', pdf, re.S)

    def test_the_pages_the_whole_has(self):
        first = 3                                                          # after the title and the table of contents
        for old, new in (('Words of part 1 that', 'Words of part 1, all of them, that'), ('one thing in part 1', 'one good thing in part 1'),
                         ('The case of part 1 is', 'The odd case of part 1 is'), ('A note on part 1', 'A short note on part 1')):
            now = self.TEXT.replace(old, new)
            page = next((p for p in range(first, self.pages) if self.shows(p, now)), None)
            self.assertIsNotNone(page, old)
            self.say(text=now, at=page, quick=True)
            said, quick = self.answer()
            self.assertEqual((said['quick'], quick is not None), (True, True), old)
            self.say(text=now, at=page)
            _, whole = self.answer()
            self.assertTrue(self.drawn(quick))
            self.assertEqual(self.drawn(quick), self.drawn(whole), old)
            self.say(text=self.TEXT)
            self.answer()

    def shows(self, page, now):
        self.say(text=self.TEXT, at=page)
        self.answer()
        self.ready(at=page)                                                # someone looks at the page before typing
        self.say(text=now, at=page, quick=True)
        return self.answer()[0]['quick']

    TO = 'typst'
    HARD = ('---\ntitle: T\noutputs: [pdf]\nsessions: true\n---\n\n' + '\n'.join(
        f'# Part {i}\n\n## Opening of {i}\n\nWords of part {i}. See @fig-a{i} and @tbl-t{i}.\n\n'
        f'![A curve for part {i}](dot.svg){{#fig-a{i} width=20%}}\n\n::: {{.figure-note}}\nSource of the curve in {i}.\n:::\n\n'
        f'![A plain picture for {i}](dot.svg){{#fig-b{i} width=20%}}\n\n'
        f'| Name | Value |\n|---|---|\n| first row of {i} | 1 |\n| second row of {i} | 2 |\n\n: The table for part {i} {{#tbl-t{i}}}\n\n'
        f'\\newpage\n\n## Closing of {i}\n\nLast words of part {i}.\n' for i in range(4)))

    def test_headings_captions_tables_and_notes(self):
        """What has a number or stands inside something of the template's: the numbers, too, are those the whole has."""
        (self.md.parent / 'dot.svg').write_text('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>',
                                                encoding='utf-8')
        type(self).TEXT, plain = self.HARD, self.TEXT
        self.addCleanup(setattr, type(self), 'TEXT', plain)
        self.say(text=self.HARD)
        self.pages = len(re.findall(rb'/Type\s*/Page\b', Path(self.answer()[0]['results'][0]['compiled']).read_bytes()))
        for old, new in (('## Opening of 2', '## Opening, at last, of 2'), ('## Closing of 1', '## Closing words of 1'),
                         ('A curve for part 2', 'A steep curve for part 2'), ('Source of the curve in 2', 'Source of the steep curve in 2'),
                         ('A plain picture for 1', 'A very plain picture for 1'), ('The table for part 2', 'The long table for part 2'),
                         ('second row of 2', 'second and last row of 2'), ('Last words of part 1', 'Last few words of part 1')):
            now = self.HARD.replace(old, new)
            self.assertNotEqual(now, self.HARD)
            page = next((p for p in range(3, self.pages) if self.shows(p, now)), None)
            self.assertIsNotNone(page, old)
            self.say(text=now, at=page, quick=True)
            _, quick = self.answer()
            self.say(text=now, at=page)
            self.assertEqual(self.drawn(quick), self.drawn(self.answer()[1]), old)

    def test_the_head_of_a_slide_says_what_the_heading_says(self):
        """The section's name at the top of its slides: on the slide changed and on the next one in view."""
        deck = ('---\ntitle: T\noutputs: [slides]\nslide_level: 2\n---\n\n' + '\n'.join(
            f'# Topic {i}\n\nOpening words of topic {i}.\n\n## First of {i}\n\n- one in {i}\n\n## Second of {i}\n\n- two in {i}\n' for i in range(4)))
        self.TO = 'typst-slides'
        self.md.write_text(deck, encoding='utf-8')
        self.say(text=deck)
        self.pages = len(re.findall(rb'/Type\s*/Page\b', Path(self.answer()[0]['results'][0]['compiled']).read_bytes()))
        held = 0
        for page in range(2, self.pages):
            for old, new in (('# Topic 2', '# Topic, a long one, 2'), ('## First of 1', '## First and best of 1')):
                self.say(text=deck, at=page)
                self.answer()
                self.ready(at=page)
                now = deck.replace(old, new, 1)
                self.say(text=now, at=page, quick=True)
                said, quick = self.answer()
                if said['quick']:
                    held += 1
                    self.say(text=now, at=page)
                    self.assertEqual(self.drawn(quick), self.drawn(self.answer()[1]), (old, page))
        self.assertGreater(held, 3)

    def test_the_same_words_in_code_are_left_alone(self):
        """Words the source has as text and in a formula, or in a formula alone."""
        (self.md.parent / 'dot.svg').write_text('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>',
                                                encoding='utf-8')
        text = self.HARD.replace('Words of part 1.', 'Words of part 1. With $q x$ in it.')
        self.say(text=text)
        self.pages = len(re.findall(rb'/Type\s*/Page\b', Path(self.answer()[0]['results'][0]['compiled']).read_bytes()))
        self.assertGreater(self.pages, 4)
        for page in range(3, self.pages):
            self.say(text=text, at=page)
            self.answer()
            self.ready(at=page)
            self.say(text=text.replace('$q x$', '$qa x$'), at=page, quick=True)
            self.assertFalse(self.answer()[0]['quick'])

    def test_only_what_was_typed_and_what_differs(self):
        """An edit in place of the text, and the pages as what differs from those the viewer has (`known`)."""
        page = next(p for p in range(3, self.pages) if self.shows(p, self.TEXT.replace('Words of part 1 that', 'Words of part 1, that')))
        text = '\U0001f600' + self.TEXT.replace('about.', 'about 𠮷.')                 # two units each in UTF-16
        text = text.replace('\U0001f600---', '---')
        self.say(text=text, at=page, n=7)
        self.answer()
        near = {'from': page, 'to': page + 1, 'pages': self.pages}
        self.ready(near=near)
        known, base, now = self.event['seq'], 7, text
        for k, word in enumerate(('odd ', 'very ', 'quite ')):
            i = now.index('𠮷', now.index('part 1 that')) - len('about ')
            at = len(now[:i].encode('utf-16-le')) // 2
            self.say(edit={'path': str(self.md), 'base': base, 'n': base + 1, 'at': at, 'cut': 0, 'add': word}, near=near, known=known, quick=True)
            now, base = now[:i] + word + now[i:], base + 1
            said, pages = self.answer()
            self.assertEqual((said['quick'], self.event['base']), (True, known))
            self.assertLess(len(self.event['packed']), 6000)
            known = self.event['seq']
            (band,) = self.event['bands'].values()                         # a line or two of one page
            self.assertTrue(0 < band[0] < band[1] < 1 and band[1] - band[0] < 0.3, band)
        self.say(text=now, near=near)
        self.assertEqual(self.drawn(pages), self.drawn(self.answer()[1]))
        # another text than the one the server has: to be sent whole
        self.say(edit={'path': str(self.md), 'base': 99, 'n': 100, 'at': 0, 'cut': 0, 'add': 'x'}, near=near, quick=True)
        self.assertEqual(self.answer()[0], {'id': self.n, 'quick': False, 'held': False})

    def test_a_page_more_than_before(self):
        now = self.TEXT.replace('Words of part 1 that', 'Words of part 1, ' + 'told at length, ' * 700 + 'that')
        page = next(p for p in range(3, self.pages) if self.shows(p, now.replace('told at length, ' * 700, '')))
        for near in ({'from': page, 'to': page}, {'from': page - 1, 'to': page}):
            self.say(text=self.TEXT, near={**near, 'pages': self.pages})
            self.answer()
            self.ready(near={**near, 'pages': self.pages})
            self.say(text=now, near={**near, 'pages': self.pages}, quick=True)
            said, quick = self.answer()
            self.assertTrue(said['quick'], near)
            self.say(text=now, near={**near, 'pages': self.pages})
            whole, drawn = self.answer()
            self.assertGreater(len(re.findall(rb'/Type\s*/Page\b', Path(whole['results'][0]['compiled']).read_bytes())), self.pages)
            self.assertEqual(self.drawn(quick), self.drawn(drawn))

    def test_anything_else_waits_for_the_whole(self):
        self.say(text=self.TEXT, at=3)
        self.answer()
        for old, new in (('Words of part 0', '*Words* of part 0'), ('# Part 0', '# Part 0 {.x}'), ('- one thing in part 0', 'one thing in part 0'),
                         ('See @case-c0', 'See @case-c1'), ('about.[^n0]', 'about.\n\nMore.[^n0]')):
            self.say(text=self.TEXT.replace(old, new, 1), at=3, quick=True)
            self.assertEqual(self.answer(), ({'id': self.n, 'quick': False}, None), new)

    def test_the_pages_that_come_into_view(self):
        """Asked for without a text: as they are, for the next ones to be sent as what differs from them."""
        self.say(at=4, quick=True)
        said, pages = self.answer()
        self.assertEqual((said['quick'], pages.startswith(b'%PDF')), (True, True))
        self.assertNotIn(b'/FlateDecode', pages)                           # so that little differs from one key to the next

    def test_a_whole_layout_stops_for_the_next_key(self):
        now = self.TEXT.replace('Words of part 4 that', 'Words of part 4, more, that')
        self.say(text=now, yields=True)
        self.say(text=now)
        first, second = self.answer()[0], self.answer()[0]
        # (it may be done before the second is read)
        self.assertTrue(first.get('dropped') or first['ok'], first)
        self.assertTrue(second['ok'])
        self.assertIn('part 4, more, that', (self.md.parents[2] / 'build' / 'pdf' / 'a.typ').read_text(encoding='utf-8'))
        self.assertEqual(self.md.read_text(encoding='utf-8'), self.TEXT)


class PreviewLinePositions(unittest.TestCase):
    """The preview's Rust octavo tells where each manuscript line went in the PDF (marks that are
    Typst comments, read back from the glyphs' sources), so the preview follows the cursor without
    searching text. The marks change nothing in the layout."""

    def test_each_marked_line_is_on_its_page_and_the_pdf_is_unchanged(self):
        if not (shutil.which('cargo') and HAVE_PANDOC and shutil.which('pdftotext')):
            self.skipTest('cargo, pandoc と pdftotext が要る')
        exe = rust_octavo()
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
        exe = rust_octavo()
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
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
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


class PreviewCli(Made):
    """What the extension reads by `--json`: which document a file is, and where its PDF went. It breaks without a word when the
    shape changes, so the shape itself is held."""
    NEW = (('paper', 'paper', '--example', '--appendix'), ('slides', 'slides', '--example'), ('lecture', '講義', '--example'))

    def documents(self):
        return {d['name']: d for d in json.loads(self.octavo('documents', '--json').stdout)['documents']}

    def test_documents_json_lists_every_manuscript(self):
        got = self.documents()
        self.assertEqual(set(got), {'paper', 'slides', '講義'})
        self.assertEqual(got['paper']['profile'], 'paper')
        self.assertEqual(Path(got['paper']['src']).name, 'paper.md')
        self.assertEqual(Path(got['paper']['appendix']).name, 'appendix.md')
        self.assertTrue(Path(got['paper']['src']).is_absolute())

    def test_a_lecture_carries_its_sessions_with_line_numbers(self):
        lec = self.documents()['講義']
        self.assertTrue(lec['split_slides'])
        self.assertGreater(len(lec['parts']), 1)
        lines = Path(lec['src']).read_text(encoding='utf-8').split('\n')
        for part in lec['parts']:
            self.assertTrue(part['name'].startswith('講義-'))
            self.assertTrue(lines[part['start_line'] - 1].startswith('# '))
            self.assertGreaterEqual(part['end_line'], part['start_line'])
        # the session is found from the cursor's line, so there is no gap between two
        for a, b in zip(lec['parts'], lec['parts'][1:]):
            self.assertEqual(a['end_line'] + 1, b['start_line'])

    def test_a_lecture_says_whether_it_can_be_cut_into_handouts(self):
        """Only markers (`::: {.session}`) can be cut at: without them the extension offers no handouts per session."""
        got = self.documents()
        self.assertFalse(got['講義']['handouts'])
        src = Path(got['講義']['src'])
        text = src.read_text(encoding='utf-8')
        at = text.index('\n# ')
        src.write_text(text[:at] + '\n\n::: {.session #one}\n:::\n' + text[at:], encoding='utf-8')
        self.assertEqual({n: d['handouts'] for n, d in self.documents().items()}, {'paper': False, 'slides': False, '講義': True})

    def test_build_json_says_where_the_pdf_is(self):
        got = self.build('slides', 'slides', '--compile')
        self.assertEqual((got['doc'], got['target'], got['ok']), ('slides', 'typst-slides', True))
        self.assertTrue(Path(got['compiled']).is_file() and Path(got['compiled']).is_absolute())
        self.assertEqual([Path(x).name for x in got['outputs']], ['slides.typ'])

    def test_build_json_reports_a_failure(self):
        self.write('slides', '---\noutputs: [slides]\n---\n\n## A\n\n```{=typst}\n#no-such-thing\n```\n')
        got = self.build('slides', 'slides', '--compile', code=1)
        self.assertFalse(got['ok'])
        self.assertIsNone(got['compiled'])
        self.assertIn('no-such-thing', '\n'.join(got['report']))

    def test_build_json_says_pandoc_is_needed_when_it_is_missing(self):
        """A Word output without pandoc: the extension reads `needs` and offers to fetch it."""
        self.write('w', '---\ntitle: W\noutputs: [word]\n---\n\nText.\n')
        r = TypstWithoutPandoc._without_pandoc(
            [str(rust_octavo()), 'build', 'w', '--json', '--no-analysis', '--offline'],
            cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=self.env())
        got = json.loads(r.stdout.strip().split('\n')[-1])
        self.assertFalse(got['ok'])
        self.assertEqual(got['needs'], ['pandoc'])
        # nothing missing: no `needs`
        r = self.octavo('build', 'slides', '--to', 'slides', '--json', '--no-analysis', '--offline')
        self.assertNotIn('needs', json.loads(r.stdout.strip().split('\n')[-1]))


class PreviewServer(Made):
    """octavo preview-server: builds when asked, answers with the PDF, and with the new one after an edit."""

    def start(self):
        proc = subprocess.Popen([str(rust_octavo()), 'preview-server'], cwd=self.root, stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding='utf-8', env=self.env())
        self.addCleanup(proc.stdout.close)
        self.addCleanup(proc.stdin.close)
        self.addCleanup(proc.kill)
        return proc

    def ask(self, proc, i, doc, to):
        proc.stdin.write(json.dumps({'id': i, 'doc': doc, 'to': to}) + '\n')
        proc.stdin.flush()
        while True:
            got = json.loads(proc.stdout.readline())
            if got.get('id') == i and 'results' in got:
                return got

    @unittest.skipUnless(shutil.which('pdftotext'), 'pdftotext is required')
    def test_the_appendix_is_cut_off_after_the_answer(self):
        """One PDF for the viewer; the two real ones (the body, the appendix) follow from what is in memory."""
        self.write('notes', '---\ntitle: T\n---\n\n# Body\n\nbodytext\n\n# More {.appendix}\n\nappendixtext\n')
        proc = self.start()
        got = self.ask(proc, 1, 'notes', 'typst')
        self.assertTrue(got['ok'], got)
        proc.stdin.write('{"quit": true}\n')                               # the work after the answer is done first
        proc.stdin.flush()
        self.assertEqual(proc.wait(60), 0)
        out = self.root / 'build' / 'pdf'
        self.assertIn('appendixtext', pdf_text(got['results'][0]['compiled']))
        self.assertIn('bodytext', pdf_text(out / 'notes.pdf'))
        self.assertNotIn('appendixtext', pdf_text(out / 'notes.pdf'))
        self.assertIn('appendixtext', pdf_text(out / 'notes-appendix.pdf'))

    @unittest.skipUnless(shutil.which('pdftotext'), 'pdftotext is required')
    def test_builds_on_request_and_again_after_an_edit(self):
        md = self.write('talk', '---\ntitle: T\noutputs: [pdf, slides]\n---\n\n# One\n\n## A\n\n- alpha\n')
        proc = self.start()
        for i, to in ((1, 'typst'), (2, 'typst-slides')):
            got = self.ask(proc, i, 'talk', to)
            self.assertTrue(got['ok'], got)
            self.assertIn('alpha', pdf_text(got['results'][0]['compiled']))
        md.write_text(md.read_text(encoding='utf-8').replace('alpha', 'omega'), encoding='utf-8')
        for i, to in ((3, 'typst'), (4, 'typst-slides')):
            got = self.ask(proc, i, 'talk', to)
            self.assertTrue(got['ok'], got)
            text = pdf_text(got['results'][0]['compiled'])
            self.assertIn('omega', text)
            self.assertNotIn('alpha', text)
        self.assertFalse(self.ask(proc, 5, 'talk', 'nonesuch')['ok'])
        # a slide too full is cut into continuation slides after the answer, and `updated` says so
        md.write_text(md.read_text(encoding='utf-8').replace(
            '- omega\n', ''.join(f'- item {n} with some words to fill the line\n' for n in range(40))), encoding='utf-8')
        got = self.ask(proc, 6, 'talk', 'typst-slides')
        self.assertTrue(got['ok'], got)
        later = json.loads(proc.stdout.readline())
        self.assertEqual((later.get('event'), later.get('id')), ('updated', 6), later)
        text = pdf_text(got['results'][0]['compiled'])
        self.assertIn('続き', text)
        self.assertIn('item 39', text)
        proc.stdin.write('{"quit": true}\n')
        proc.stdin.flush()
        self.assertEqual(proc.wait(20), 0)
