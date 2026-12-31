# -*- coding: utf-8 -*-
"""octavo.toml, front matter, documents and their outputs."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path

from suite.common import ded, HAVE_PANDOC, Made, newer_argparse, ROOT, rust_octavo, RustMoved


class ConfigAndDocuments(unittest.TestCase):
    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, toml_text: str, *args) -> subprocess.CompletedProcess:
        (self.d / 'octavo.toml').write_text(toml_text, encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_documents_autodetected(self):
        for n in ('draft.md', 'slides.md', 'handout.md'):
            (self.d / n).write_text('# x\n', encoding='utf-8')
        r = self.run_octavo('', 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = {d['name']: d for d in json.loads(r.stdout)['documents']}
        self.assertEqual(set(docs), {'paper', 'slides', 'handout'})
        self.assertEqual(docs['slides']['profile'], 'slides')
        self.assertEqual(docs['handout']['targets'], ['typst'])

    def test_documents_explicit(self):
        (self.d / 'a.md').write_text('# x\n', encoding='utf-8')
        toml = '[documents."講義"]\nsrc = "a.md"\nprofile = "handout"\ntargets = ["latex", "beamer"]\n'
        r = self.run_octavo(toml, 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = {d['name']: d for d in json.loads(r.stdout)['documents']}
        self.assertEqual(docs['講義']['targets'], ['latex', 'beamer'])
        self.assertEqual(Path(docs['講義']['src']).resolve(), (self.d / 'a.md').resolve())

    def test_documents_glob(self):
        (self.d / 'lectures').mkdir()
        for n in ('lecture01', 'lecture02', 'lecture03'):
            (self.d / 'lectures' / f'{n}.md').write_text('# x\n', encoding='utf-8')
        toml = ('[documents."講義*"]\nsrc = "lectures/*.md"\nprofile = "handout"\n'
                'targets = ["latex", "beamer"]\n')
        r = self.run_octavo(toml, 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = {d['name']: d for d in json.loads(r.stdout)['documents']}
        self.assertEqual(sorted(docs), ['講義lecture01', '講義lecture02', '講義lecture03'])
        self.assertEqual(docs['講義lecture02']['profile'], 'handout')
        self.assertEqual(docs['講義lecture02']['targets'], ['latex', 'beamer'])

    def test_glob_name_is_what_the_star_matched(self):
        """Folder-based papers take their name from the folder matched by the glob star."""
        for n in ('mypaper', 'another'):
            (self.d / 'papers' / n).mkdir(parents=True)
            (self.d / 'papers' / n / 'paper.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'papers' / 'mypaper' / 'appendix.md').write_text('# A\n', encoding='utf-8')
        toml = ('[documents.papers]\nsrc = "papers/*/paper.md"\n'
                'appendix = "papers/*/appendix.md"\nprofile = "paper"\n')
        r = self.run_octavo(toml, 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = {d['name']: d for d in json.loads(r.stdout)['documents']}
        self.assertEqual(sorted(docs), ['another', 'mypaper'])
        self.assertEqual(Path(docs['mypaper']['appendix']).resolve(),
                         (self.d / 'papers' / 'mypaper' / 'appendix.md').resolve())
        self.assertIsNone(docs['another']['appendix'])

    def test_a_glob_with_no_manuscript_yet_is_quiet(self):
        toml = '[documents.slides]\nsrc = "slides/*.md"\nprofile = "slides"\n'
        r = self.run_octavo(toml, 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['documents'], [])
        self.assertEqual(r.stderr, '')

    def test_same_name_from_two_globs_exits(self):
        for sub in ('slides', 'lectures'):
            (self.d / sub).mkdir()
            (self.d / sub / 'x.md').write_text('# x\n', encoding='utf-8')
        toml = ('[documents.slides]\nsrc = "slides/*.md"\nprofile = "slides"\n\n'
                '[documents.lectures]\nsrc = "lectures/*.md"\nprofile = "handout"\n')
        self.assertNotEqual(self.run_octavo(toml, 'documents', '--json').returncode, 0)

    def test_split_sessions_are_documents_by_name(self):
        (self.d / 'lectures').mkdir()
        (self.d / 'lectures' / 'n.md').write_text(
            '# A\n\n## x\n\n# B {#bee}\n\n## y\n\n# C\n', encoding='utf-8')
        toml = ('[documents.lectures]\nsrc = "lectures/*.md"\nprofile = "handout"\n'
                'targets = ["typst", "typst-slides"]\nsplit_slides = true\n')
        r = self.run_octavo(toml, 'documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = json.loads(r.stdout)['documents']
        self.assertEqual([d['name'] for d in docs], ['n'])      # sessions are not top-level docs
        self.assertEqual([p['name'] for p in docs[0]['parts']], ['n-01', 'n-bee', 'n-03'])
        r_bee = self.run_octavo(toml, 'build', 'n-bee', '--to', 'slides',
                                '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_bee.returncode, 0, r_bee.stderr)
        self.assertEqual(json.loads(r_bee.stdout)['results'][0]['doc'], 'n-bee')
        # Session 2 is named {#bee}, so n-02 does not exist.
        r_bad = self.run_octavo(toml, 'build', 'n-02', '--to', 'slides',
                                '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertNotEqual(r_bad.returncode, 0)

    def test_bad_profile_exits(self):
        (self.d / 'a.md').write_text('x', encoding='utf-8')
        toml = '[documents.x]\nsrc = "a.md"\nprofile = "nope"\n'
        self.assertNotEqual(self.run_octavo(toml, 'documents', '--json').returncode, 0)

    def test_bad_lang_exits(self):
        self.assertNotEqual(self.run_octavo('lang = "fr"\n', 'config', '--json').returncode, 0)


class Registry(unittest.TestCase):
    @staticmethod
    def tables() -> dict:
        return json.loads((ROOT / 'rust' / 'src' / 'config' / 'tables.json').read_text(encoding='utf-8'))

    def test_all_backends_present(self):
        self.assertEqual(set(self.tables()['backends']),
                         {'latex', 'typst', 'beamer', 'typst-slides', 'typst-slides-handout',
                          'typst-notes', 'typst-poster', 'docx'})

    def test_default_targets_and_unknown_target_exits(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(d / '.xdg'))
        exe = str(rust_octavo())
        root = d / 'p'
        for argv in (['init', str(root), '--lang', 'en'],
                     ['new', 'paper', 'art', '-c', str(root / 'octavo.toml')],
                     ['new', 'slides', 'deck', '-c', str(root / 'octavo.toml')]):
            r = subprocess.run([exe, *argv], cwd=d, capture_output=True, text=True,
                               encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
        r = subprocess.run([exe, 'documents', '--json'], cwd=root, capture_output=True,
                           text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = {doc['name']: doc['targets'] for doc in json.loads(r.stdout)['documents']}
        self.assertEqual(docs['art'], ['typst'])
        self.assertEqual(docs['deck'], ['typst-slides'])
        for bad in ('epub', 'html', 'revealjs'):
            r = subprocess.run([exe, 'build', 'art', '--to', bad, '--no-analysis', '--offline'],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertNotEqual(r.returncode, 0, bad)
            self.assertIn('output', (r.stdout + r.stderr).lower(), (bad, r.stdout, r.stderr))

    def test_every_backend_has_an_out_dir(self):
        t = self.tables()
        self.assertEqual(set(t['backends']) - set(t['defaults']['out_dirs']), set())

    def test_the_vscode_target_list_is_in_sync(self):
        """The extension's target picker list must stay in sync with outputs in tables.json."""
        t = self.tables()
        src = (ROOT / 'vscode-extension' / 'src' / 'extension.ts').read_text(encoding='utf-8')
        listed = set(re.findall(r"\{ id: '([\w-]+)'", src))
        self.assertEqual(listed, set(t['outputs']))
        self.assertEqual(set(t['outputs'].values()), set(t['backends']))

    def test_figure_ext_defaults(self):
        attrs = self.tables()['backend_attrs']
        self.assertEqual(attrs['latex']['default_figure_ext'], '.pdf')
        self.assertEqual(attrs['docx']['default_figure_ext'], '.png')


class DocSettings(unittest.TestCase):
    """Per-document settings in YAML front matter override project settings."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        self.run_octavo('init', str(self.root), cwd=self.d)
        self.run_octavo('new', 'paper', 'mine')
        self.run_octavo('new', 'slides', 'deck')
        self.paper = self.root / 'docs' / 'mine' / 'mine.md'
        self.deck = self.root / 'docs' / 'deck' / 'deck.md'

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def config_rows(self, doc=None) -> dict:
        args = ['config', '--json'] if doc is None else ['config', '--doc', doc, '--json']
        r = self.run_octavo(*args)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return {row['key']: row for row in json.loads(r.stdout)['settings']}

    def test_the_front_matter_is_read_with_types(self):
        self.paper.write_text(
            '---\ntitle: T\ncsl: apa\nword_limit: 8,000\ntargets: [typst, docx]\n'
            'slides_section_slides: true\ntypst_slides_accent: none\n---\n\nbody\n',
            encoding='utf-8')
        rows = self.config_rows('mine')
        self.assertEqual(rows['csl']['value'], 'apa')
        self.assertEqual(rows['word_limit']['value'], 8000)
        self.assertEqual(rows['outputs']['value'], ['pdf', 'word'])
        self.assertNotIn('title', rows)
        self.deck.write_text(
            '---\ntitle: D\noutputs: [slides]\nslides_section_slides: true\n'
            'typst_slides_accent: none\n---\n\n## S\n', encoding='utf-8')
        drows = self.config_rows('deck')
        self.assertIs(drows['slides_section_slides']['value'], True)
        self.assertIsNone(drows['slides_accent']['value'])
        for bad, reason in (('word_limit: many', 'word_limit'),
                            ('targets: [html]', 'html'),
                            ('slides_section_slides: maybe', 'slides_section_slides')):
            self.paper.write_text(f'---\n{bad}\n---\n', encoding='utf-8')
            r = self.run_octavo('config', '--doc', 'mine', '--json')
            self.assertNotEqual(r.returncode, 0, bad)
            self.assertIn(reason, r.stdout + r.stderr)

    def test_a_document_overrides_the_project_and_only_itself(self):
        self.assertEqual(self.run_octavo('config', 'set', 'word_limit', '10000').returncode, 0)
        self.assertEqual(self.run_octavo('config', '--doc', 'mine', 'set', 'word_limit', '8000').returncode, 0)
        self.assertEqual(self.run_octavo('config', '--doc', 'mine', 'set', 'csl', 'apa').returncode, 0)
        self.assertEqual(self.run_octavo('config', '--doc', 'mine', 'set', 'targets', 'typst,docx').returncode, 0)
        mine = self.config_rows('mine')
        proj = self.config_rows()
        deck = self.config_rows('deck')
        self.assertEqual((mine['word_limit']['value'], mine['csl']['value']), (8000, 'apa'))
        self.assertEqual({k for k, v in mine.items() if v.get('explicit')},
                         {'word_limit', 'csl', 'outputs'})
        self.assertEqual(proj['word_limit']['value'], 10000)
        self.assertEqual(deck['csl']['value'], proj['csl']['value'])
        docs = json.loads(self.run_octavo('documents', '--json').stdout)['documents']
        doc_mine = next(d for d in docs if d['name'] == 'mine')
        self.assertEqual(doc_mine['targets'], ['typst', 'docx'])
        # Other front-matter lines stay intact; length check sees the document limit.
        head = self.paper.read_text(encoding='utf-8').split('---')[1]
        self.assertIn('title:', head)
        self.assertIn('outputs: [pdf, word]', head)
        self.paper.write_text(f'---{head}---\n\n# Intro\n\n' + 'word ' * 8100 + '\n',
                              encoding='utf-8')
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        len_item = next(i for i in chk['items'] if i['label'] == 'length')
        self.assertFalse(len_item['ok'])
        self.assertTrue(any('8,000' in line for line in len_item['lines']), len_item)
        # Unsetting reverts to the project value.
        self.assertEqual(self.run_octavo('config', '--doc', 'mine', 'unset', 'word_limit').returncode, 0)
        self.assertEqual(self.config_rows('mine')['word_limit']['value'], 10000)

    def test_what_can_be_set_depends_on_the_kind(self):
        paper = self.config_rows('mine')
        deck = self.config_rows('deck')
        self.assertIn('word_limit', paper)
        self.assertNotIn('slides_aspect', paper)
        self.assertIn('slides_aspect', deck)
        self.assertNotIn('word_limit', deck)
        self.assertTrue({'csl', 'outputs'} <= set(paper) & set(deck))
        for args, why in (
            (('config', '--doc', 'deck', 'set', 'word_limit', '5'), 'word_limit'),
            (('config', '--doc', 'deck', 'set', 'slides_aspect', '5-4'), '16-9'),
            (('config', 'set', 'targets', 'typst'), 'document'),
        ):
            r = self.run_octavo(*args)
            self.assertNotEqual(r.returncode, 0, args)
            self.assertTrue(why in (r.stdout + r.stderr).lower(), (args, r.stdout + r.stderr))
        row = self.config_rows()['csl']
        self.assertEqual(row['kind'], 'suggest')
        self.assertIn('apa', row['choices'])

    def test_a_manuscript_without_front_matter_gets_one(self):
        self.deck.write_text('## Only a slide\n', encoding='utf-8')
        r = self.run_octavo('config', '--doc', 'deck', 'set', 'slides_aspect', '4-3')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.deck.read_text(encoding='utf-8'),
                         '---\nslides_aspect: 4-3\n---\n\n## Only a slide\n')
        # Multi-line YAML values are refused without editing the file.
        multi = '---\ntargets:\n  - typst-slides\n---\n'
        self.deck.write_text(multi, encoding='utf-8')
        r2 = self.run_octavo('config', '--doc', 'deck', 'set', 'targets', 'docx')
        self.assertNotEqual(r2.returncode, 0)
        self.assertTrue((r2.stdout + r2.stderr).strip())
        self.assertEqual(self.deck.read_text(encoding='utf-8'), multi)

    def test_the_build_uses_the_document_settings(self):
        r_set = self.run_octavo('config', '--doc', 'deck', 'set', 'slides_aspect', '4-3')
        self.assertEqual(r_set.returncode, 0, r_set.stdout + r_set.stderr)
        r = self.run_octavo('build', 'deck', '--to', 'typst-slides',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        typ = Path(res['outputs'][0]).read_text(encoding='utf-8')
        self.assertIn('aspect: "4-3"', typ)
        self.assertTrue(any('slides_aspect: 4-3' in line for line in res['report']), res['report'])


class SharedSettings(unittest.TestCase):
    """Settings file shared by Octavo, Priorwork, and Refolio (~/.config/refolio/env)."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.home = self.d / 'home'
        self.home.mkdir()
        self.file = self.d / 'env'
        self.empty_bin = self.d / 'empty-bin'
        self.empty_bin.mkdir()
        self.root = self.d / 'p'
        (self.root / 'docs' / 'pp').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8'
        )
        (self.root / 'docs' / 'pp' / 'pp.md').write_text('---\ntitle: P\n---\n\n# A\n\nHi.\n', encoding='utf-8')

    def run_octavo(self, *args, env=None) -> subprocess.CompletedProcess:
        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('OCTAVO_', 'ZOTERO_', 'XDG_')) and not k.lower().endswith('_proxy')
        }
        e.update(
            HOME=str(self.home),
            USERPROFILE=str(self.home),
            XDG_CONFIG_HOME=str(self.home / '.config'),
            XDG_CACHE_HOME=str(self.home / '.cache'),
            REFOLIO_CONFIG=str(self.file),
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
            OCTAVO_AI_URL='',
            OCTAVO_AI_MODEL='',
            OCTAVO_TEST_ZOTERO_LOCAL='http://127.0.0.1:9',
            OCTAVO_TEST_ZOTERO_WEB='http://127.0.0.1:9',
            PATH=str(self.empty_bin),
        )
        if env:
            e.update(env)
        return subprocess.run(
            [str(rust_octavo()), *args],
            cwd=self.root,
            capture_output=True,
            text=True,
            encoding='utf-8',
            env=e,
        )

    def test_where_the_file_is(self):
        r = self.run_octavo('doctor', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Path(json.loads(r.stdout)['shared']['path']).resolve(), self.file.resolve())
        r2 = self.run_octavo('doctor', '--json',
                             env={'REFOLIO_CONFIG': '', 'XDG_CONFIG_HOME': str(self.d / 'xdg')})
        self.assertEqual(r2.returncode, 0, r2.stderr)
        want = (self.d / 'xdg' if sys.platform.startswith('linux') else self.home / '.config') / 'refolio' / 'env'
        self.assertEqual(Path(json.loads(r2.stdout)['shared']['path']).resolve(), want.resolve())

    @unittest.skipIf(os.name == 'nt', 'POSIX permissions')
    def test_a_file_others_can_read_is_warned_about(self):
        self.file.write_text('ZOTERO_API_KEY=k\nZOTERO_USER_ID=1\nAI_URL=http://127.0.0.1:9/v1\n',
                             encoding='utf-8')
        self.file.chmod(0o644)
        # bib collections --source web calls sharedenv::load twice in one process but warns only once.
        r = self.run_octavo('bib', 'collections', '--source', 'web', '--json')
        self.assertEqual(r.stderr.count('can be read by other users'), 1)

    def test_ai_settings_come_after_the_environment_and_the_project(self):
        import http.server
        import threading
        seen = []

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                seen.append({k.lower(): v for k, v in self.headers.items()})
                data = json.dumps({'data': [{'id': 'shared'}]}).encode('utf-8')
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
        threading.Thread(target=server.serve_forever, kwargs={'poll_interval': 0.02}, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        url = f'http://127.0.0.1:{server.server_port}/v1'

        self.file.write_text(
            f'AI_URL={url}\nAI_MODEL=shared\nAI_TIMEOUT=30\nAI_ALLOW=gpu.lab.invalid, other\n'
            'OCTAVO_AI_KEY=from-file\nAI_KEY=from-file\n',
            encoding='utf-8',
        )
        if os.name != 'nt':
            self.file.chmod(0o600)

        r = self.run_octavo('ai', 'check', '--json', env={'AI_URL': 'http://bare-env.invalid/v1', 'OCTAVO_AI_KEY': ''})
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual((got['url'], got['model']), (url, 'shared'))
        self.assertEqual(got['from'], {'url': 'file', 'model': 'file', 'timeout': 'file', 'allow': 'file'})
        self.assertNotIn('authorization', seen[-1])  # key in shared file is ignored

        # Project settings beat the shared file, and ai_allow replaces rather than merges.
        (self.root / 'octavo.toml').write_text(
            'ai_url = "http://lab.invalid:8000/v1"\nai_allow = ["lab.invalid"]\nai_timeout = 99\n'
            'lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        r2 = self.run_octavo('ai', 'check', '--json')
        got2 = json.loads(r2.stdout)
        self.assertEqual((got2['url'], got2['model'], got2['local']), ('http://lab.invalid:8000/v1', 'shared', True))
        self.assertEqual(got2['from'], {'url': 'config', 'model': 'file', 'timeout': 'config', 'allow': 'config'})
        # gpu.lab.invalid from the shared file is no longer allowed once the project sets ai_allow.
        r3 = self.run_octavo('ai', 'check', '--json', env={'OCTAVO_AI_URL': 'http://gpu.lab.invalid:8000/v1'})
        got3 = json.loads(r3.stdout)
        self.assertEqual((got3['url'], got3['local'], got3['from']['url']),
                         ('http://gpu.lab.invalid:8000/v1', False, 'env'))

    def test_doctor_says_where_settings_come_from_without_the_values(self):
        self.file.write_text('ZOTERO_API_KEY=secret-value\nAI_URL=http://localhost:9/v1\n', encoding='utf-8')
        if os.name != 'nt':
            self.file.chmod(0o600)
        env = {'ZOTERO_API_KEY': '', 'ZOTERO_USER_ID': '5'}
        r_json = self.run_octavo('doctor', '--json', env=env)
        self.assertEqual(r_json.returncode, 0, r_json.stderr)
        got = json.loads(r_json.stdout)['shared']
        r_text = self.run_octavo('doctor', env=env)
        self.assertEqual(got['zotero'], {'ZOTERO_API_KEY': 'file', 'ZOTERO_USER_ID': 'env'})
        self.assertEqual((got['exists'], got['ai']['AI_URL'], got['ai']['AI_MODEL']), (True, True, False))
        self.assertNotIn('secret-value', r_json.stdout + r_text.stdout)
        self.assertIn('ZOTERO_API_KEY: the shared file', r_text.stdout)


class ConfEdit(unittest.TestCase):
    """octavo config: single-line edits of octavo.toml, preserving comments and rejecting bad values."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--with', 'slides=deck', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.path = self.root / 'octavo.toml'
        self.orig = self.path.read_text(encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_set_then_unset_restores_the_file_exactly(self):
        self.assertEqual(self.run_octavo('config', 'set', 'word_limit', '8000').returncode, 0)
        self.assertEqual(self.run_octavo('config', 'set', 'slides_numbering', '1.1').returncode, 0)
        self.assertIn('\nword_limit = 8000\nslides_numbering = "1.1"\n', self.path.read_text(encoding='utf-8'))
        rows = {r['key']: r['value'] for r in json.loads(self.run_octavo('config', '--json').stdout)['settings']}
        self.assertEqual(rows['word_limit'], 8000)
        self.assertEqual(self.run_octavo('config', 'unset', 'word_limit').returncode, 0)
        self.assertEqual(self.run_octavo('config', 'unset', 'slides_numbering').returncode, 0)
        self.assertEqual(self.path.read_text(encoding='utf-8'), self.orig)

    def test_an_existing_line_keeps_its_comment(self):
        self.assertIn('slides_aspect = "16-9"', self.orig)
        r = self.run_octavo('config', 'set', 'slides_aspect', '4-3')
        self.assertEqual(r.returncode, 0, r.stderr)
        text = self.path.read_text(encoding='utf-8')
        line = next(l for l in text.split('\n') if l.startswith('slides_aspect'))
        old = next(l for l in self.orig.split('\n') if l.startswith('slides_aspect'))
        self.assertIn('"4-3"', line)
        self.assertEqual(line.split('#', 1)[1:], old.split('#', 1)[1:])

    def test_the_old_python_file_is_not_edited_and_what_to_do_is_said(self):
        old = self.path.with_name('octavo.config.py')
        text = "CONFIG = {\n    'lang': 'ja',  # language\n}\n"
        old.write_text(text, encoding='utf-8')
        self.path.unlink()
        r = self.run_octavo('config', 'set', 'lang', 'en')
        self.assertEqual(r.returncode, 1)
        self.assertIn('octavo migrate --toml', r.stderr.splitlines()[-1])
        self.assertEqual(old.read_text(encoding='utf-8'), text)

    def test_a_bad_value_leaves_the_file_alone(self):
        for key, raw, word in (('slides_accent', 'blue', 'slides_accent'),
                               ('slides_aspect', '5-4', 'slides_aspect'),
                               ('word_limit', 'many', 'whole number'),
                               ('lang', 'fr', 'lang')):
            r = self.run_octavo('config', 'set', key, raw)
            self.assertEqual(r.returncode, 1, key)
            self.assertIn(word, r.stderr, key)
            self.assertEqual(self.path.read_text(encoding='utf-8'), self.orig, key)

    def test_keys_that_are_not_offered_are_refused(self):
        r = self.run_octavo('config', 'set', 'documents', '{}')
        self.assertEqual(r.returncode, 1)
        self.assertIn('cannot be changed', r.stderr)

    def test_a_multi_line_value_is_not_touched(self):
        text = self.orig.replace('lang = "ja"', 'lang = """\nja"""')
        self.assertEqual(tomllib.loads(text)['lang'], 'ja')
        self.path.write_text(text, encoding='utf-8')
        r = self.run_octavo('config', 'set', 'lang', 'en')
        self.assertEqual(r.returncode, 1)
        self.assertIn('several lines', r.stderr)
        self.assertEqual(self.path.read_text(encoding='utf-8'), text)

    def test_show_marks_what_is_written_and_what_is_default(self):
        r = self.run_octavo('config', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        settings = json.loads(r.stdout)['settings']
        rows = {row['key']: row for row in settings}
        self.assertTrue(rows['lang']['explicit'])
        self.assertFalse(rows['word_limit']['explicit'])
        self.assertEqual(rows['slides_running_header']['value'], True)
        self.assertGreater(len(settings), 10)


class TomlSettings(unittest.TestCase):
    """Settings live in octavo.toml; octavo.config.py is read with a note and migrated via --toml."""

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
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def old(self, text=None) -> Path:
        p = self.d / 'octavo.config.py'
        p.write_text(text or self.OLD, encoding='utf-8')
        return p

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_the_old_file_is_still_read_with_a_note(self):
        self.old()
        r = self.run_octavo('config', '--json', '-c', str(self.d))
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        rows = {s['key']: s['value'] for s in got['settings']}
        self.assertIsNone(rows['slides_accent'])
        self.assertEqual(r.stderr.count('octavo migrate --toml'), 1)
        self.assertEqual(Path(got['config']).name, 'octavo.config.py')

    def test_migrate_keeps_the_values_and_the_comments(self):
        self.old()
        before = {s['key']: s['value'] for s in json.loads(
            self.run_octavo('config', '--json', '-c', str(self.d)).stdout)['settings']}
        r = self.run_octavo('migrate', '--toml', '-c', str(self.d))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.d / 'octavo.config.py').exists())
        text = (self.d / 'octavo.toml').read_text(encoding='utf-8')
        self.assertIn('# My project', text)
        self.assertIn('bib_file = "literature.bib"  # from Zotero', text)
        self.assertIn('# csl = "apa"', text)
        self.assertIn('slides_accent = "none"', text)
        self.assertIn('typst_slides_accent -> slides_accent', r.stdout)
        self.assertIn('[documents.docs]', text)
        self.assertIn('[[analysis]]', text)
        self.assertEqual(tomllib.loads(text)['analysis'][0]['manual'], True)
        after = {s['key']: s['value'] for s in json.loads(
            self.run_octavo('config', '--json', '-c', str(self.d)).stdout)['settings']}
        self.assertEqual(after, before)
        self.assertEqual(self.run_octavo('migrate', '--toml', '-c', str(self.d)).returncode, 0)

    def test_dry_run_changes_nothing(self):
        self.old()
        r = self.run_octavo('migrate', '--toml', '--dry-run', '-c', str(self.d))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('[meta]', r.stdout)
        self.assertFalse((self.d / 'octavo.toml').exists())
        self.assertTrue((self.d / 'octavo.config.py').exists())

    def test_computed_values_are_refused_with_what_to_do(self):
        self.old("import os\nBASE = 'lit'\nCONFIG = {\n    'bib_file': BASE + '/x.bib',  # joined\n}\n")
        for command in (['migrate', '--toml'], ['documents']):
            r = self.run_octavo(*command, '-c', str(self.d))
            self.assertEqual(r.returncode, 1)
            self.assertIn('computes its values', r.stderr)
            self.assertIn('octavo-kit==0.8.11 octavo migrate --toml', r.stderr)
        self.assertFalse((self.d / 'octavo.toml').exists())

    def test_the_sidebar_is_told_there_is_something_to_update(self):
        self.old()
        r = self.run_octavo('migrate', '--json', '-c', str(self.d))
        self.assertEqual(r.returncode, 0, r.stderr)
        keys = [p['key'] for p in json.loads(r.stdout)['updates']]
        self.assertIn('config', keys)

    def test_the_examples_are_valid_settings_with_the_same_keys(self):
        got = {}
        for lang, name in (('en', 'config.example.toml'), ('ja', 'config.example.ja.toml')):
            p = ROOT / name
            d = self.d / lang
            d.mkdir()
            shutil.copy(p, d / 'octavo.toml')
            r = self.run_octavo('config', '--json', cwd=d)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertNotIn('unknown', r.stderr.lower(), lang)
            got[lang] = sorted(tomllib.loads(p.read_text(encoding='utf-8')))
            rows = {s['key']: s['value'] for s in json.loads(r.stdout)['settings']}
            self.assertTrue(rows['lang'])
        self.assertEqual(got['en'], got['ja'])


class MultipleSources(unittest.TestCase):
    """Manuscript plus appendix, and analysis split across multiple .qmd files."""

    MANUAL = ('[[analysis]]\nsrc = "analysis/01-clean.qmd"\nmanual = true\n\n'
              '[[analysis]]\nsrc = "analysis/02-model.qmd"\n')

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'draft.md').write_text('# 本文 {{a}}\n', encoding='utf-8')
        (self.d / 'appendix.md').write_text('# 付録 {{b}} @tanaka2019\n', encoding='utf-8')
        (self.d / 'analysis').mkdir()
        (self.d / 'assets' / 'values').mkdir(parents=True)
        for n in ('01-clean', '02-model'):
            (self.d / 'analysis' / f'{n}.qmd').write_text('---\n---\n', encoding='utf-8')
            (self.d / 'assets' / 'values' / f'{n}.json').write_text('{}', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, extra_toml: str = '', appendix: bool = True,
                   fake_quarto: bool = False, env: dict | None = None) -> subprocess.CompletedProcess:
        head = 'lang = "ja"\n' + ('appendix = "appendix.md"\n' if appendix else '')
        (self.d / 'octavo.toml').write_text(head + extra_toml, encoding='utf-8')
        e = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        if fake_quarto:
            bin_ = self.d / '.fake-bin'
            bin_.mkdir(exist_ok=True)
            log = self.d / '.quarto-log.txt'
            body = (
                'import os, pathlib, sys\n'
                'if len(sys.argv) > 1 and sys.argv[1] == "--version":\n'
                '    print("9.9.9"); sys.exit(0)\n'
                'stem = pathlib.Path(sys.argv[2]).stem\n'
                f'with open({str(log)!r}, "a", encoding="utf-8") as f:\n'
                '    f.write(stem + "\\n")\n'
                'touch = os.environ.get("OCTAVO_TEST_TOUCH")\n'
                'if stem == "01-clean" and touch:\n'
                '    pathlib.Path(touch).write_text("b\\n", encoding="utf-8")\n'
            )
            if os.name == 'nt':
                script = bin_ / 'quarto.py'
                script.write_text(body, encoding='utf-8')
                (bin_ / 'quarto.cmd').write_text(
                    f'@"{sys.executable}" "{script}" %*\r\n', encoding='utf-8')
            else:
                shebang = (f'#!{sys.executable}\n'
                           if ' ' not in sys.executable and len(sys.executable) < 100
                           else '#!/usr/bin/env python3\n')
                q = bin_ / 'quarto'
                q.write_text(shebang + body, encoding='utf-8')
                q.chmod(0o755)
            e['PATH'] = f'{bin_}{os.pathsep}{e.get("PATH", "")}'
        if env:
            e.update(env)
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=e)

    def test_sources_include_the_appendix(self):
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        doc = json.loads(r.stdout)['documents'][0]
        self.assertEqual(doc['name'], 'paper')
        self.assertEqual(Path(doc['src']).resolve(), (self.d / 'draft.md').resolve())
        self.assertEqual(Path(doc['appendix']).resolve(), (self.d / 'appendix.md').resolve())

    def test_main_typ_is_compiled_after_the_appendix(self):
        # main.typ includes appendix.typ, so compiling before appendix.typ is written would fail.
        (self.d / 'draft.md').write_text('# Body\n\nText.\n', encoding='utf-8')
        (self.d / 'appendix.md').write_text('# Extra\n\nAppendix text.\n', encoding='utf-8')
        (self.d / 'main.typ').write_text('#include "body.typ"\n#include "appendix.typ"\n',
                                         encoding='utf-8')
        r = self.run_octavo('build', '--to', 'pdf', '--appendix', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json',
                            extra_toml='appendix_separate = false\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        results = json.loads(r.stdout)['results']
        self.assertEqual(len(results), 2)
        self.assertIsNone(results[0]['compiled'])
        self.assertTrue(results[1]['ok'])
        self.assertTrue(Path(results[1]['compiled']).is_file())

    def test_compile_main_only_where_it_has_one_way_to_run(self):
        (self.d / 'draft.md').write_text('# Body\n\nText.\n', encoding='utf-8')
        r = self.run_octavo('build', '--to', 'pdf', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json',
                            appendix=False)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIsNone(json.loads(r.stdout)['results'][0]['compiled'])
        (self.d / 'main.typ').write_text('#include "body.typ"\n', encoding='utf-8')
        r2 = self.run_octavo('build', '--to', 'pdf', '--compile',
                             '--no-analysis', '--no-citations', '--offline', '--json',
                             appendix=False)
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        compiled = json.loads(r2.stdout)['results'][0]['compiled']
        self.assertIsNotNone(compiled)
        self.assertTrue(Path(compiled).is_file())
        if HAVE_PANDOC:
            (self.d / 'main.tex').write_text(
                '\\documentclass{article}\\begin{document}\\input{body}\\end{document}\n',
                encoding='utf-8')
            r3 = self.run_octavo('build', '--to', 'tex', '--compile',
                                 '--no-analysis', '--no-citations', '--offline', '--json',
                                 appendix=False)
            self.assertEqual(r3.returncode, 0, r3.stdout + r3.stderr)
            self.assertIsNone(json.loads(r3.stdout)['results'][0]['compiled'])

    def test_typst_compile_can_read_figures_above_out_dir(self):
        # Typst needs --root raised above out_dir so body.typ can read assets/figures.
        (self.d / 'draft.md').write_text('# Body\n\n![fig](assets/figures/fig.png)\n',
                                         encoding='utf-8')
        (self.d / 'main.typ').write_text('#include "body.typ"\n', encoding='utf-8')
        (self.d / 'assets' / 'figures').mkdir(parents=True)
        (self.d / 'assets' / 'figures' / 'fig.png').write_bytes(
            (ROOT / 'rust' / 'src' / 'placeholder_trend.png').read_bytes())
        r = self.run_octavo('build', '--to', 'pdf', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json',
                            appendix=False, extra_toml='[figure_ext]\ntypst = ".png"\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertTrue(Path(res['compiled']).is_file())
        self.assertTrue(any('--root ../../..' in line for line in res['report']), res['report'])

    def test_typst_root_survives_a_symlinked_folder(self):
        # Like /var -> /private/var on macOS: symlinked out_dir must not push --root up to /.
        link_parent = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, link_parent, ignore_errors=True)
        link = link_parent / 'via-link'
        try:
            link.symlink_to(self.d, target_is_directory=True)
        except OSError:
            self.skipTest('cannot create symlink')
        (self.d / 'draft.md').write_text('# Body\n\n![fig](assets/figures/fig.png)\n',
                                         encoding='utf-8')
        (self.d / 'main.typ').write_text('#include "body.typ"\n', encoding='utf-8')
        (self.d / 'assets' / 'figures').mkdir(parents=True)
        (self.d / 'assets' / 'figures' / 'fig.png').write_bytes(
            (ROOT / 'rust' / 'src' / 'placeholder_trend.png').read_bytes())
        out_via_link = (link / 'build' / 'pdf').as_posix()
        r = self.run_octavo('build', '--to', 'pdf', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json',
                            appendix=False,
                            extra_toml=(f'[figure_ext]\ntypst = ".png"\n'
                                        f'[out_dirs]\ntypst = "{out_via_link}"\n'))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertTrue(any('--root ../../..' in line for line in res['report']), res['report'])

    def test_sources_skip_missing_files(self):
        (self.d / 'appendix.md').unlink()
        (self.d / 'assets' / 'values' / '01-clean.json').write_text('{"a": 1}', encoding='utf-8')
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['referenced'], {'a': ['paper']})
        r_bib = self.run_octavo('checkbib', '--json')
        self.assertEqual(r_bib.returncode, 0, r_bib.stderr)
        self.assertEqual(json.loads(r_bib.stdout)['cited'], [])

    def test_appendix_values_are_counted_as_referenced(self):
        """octavo values must include {{...}} referenced in the appendix."""
        r = self.run_octavo('values', '--json')
        self.assertEqual(set(json.loads(r.stdout)['referenced']), {'a', 'b'})

    def test_appendix_citations_are_checked(self):
        (self.d / 'literature.bib').write_text(
            '@book{tanaka2019, title={X}, date={2019}}\n', encoding='utf-8')
        r = self.run_octavo('checkbib', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertIn('appendix.md', data['cited_by_doc'])
        self.assertIn('tanaka2019', data['cited'])

    def test_config_order_is_the_run_order(self):
        """Explicitly listed .qmd files run in config order."""
        r = self.run_octavo('analysis', '--json',
                            extra_toml='analysis = ["analysis/02-model.qmd", "analysis/01-clean.qmd"]\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([u['key'] for u in json.loads(r.stdout)['units']],
                         ['analysis/02-model.qmd', 'analysis/01-clean.qmd'])

    def test_glob_runs_in_name_order(self):
        r = self.run_octavo('analysis', '--json', extra_toml='analysis = ["analysis/*.qmd"]\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([u['key'] for u in json.loads(r.stdout)['units']],
                         ['analysis/01-clean.qmd', 'analysis/02-model.qmd'])

    def test_orphan_results_are_found(self):
        r = self.run_octavo('values', '--json', extra_toml='analysis = ["analysis/*.qmd"]\n')
        self.assertEqual(json.loads(r.stdout)['orphans'], [])
        (self.d / 'assets' / 'values' / 'old.json').write_text('{}', encoding='utf-8')
        r2 = self.run_octavo('values', '--json', extra_toml='analysis = ["analysis/*.qmd"]\n')
        self.assertEqual(json.loads(r2.stdout)['orphans'], ['old.json'])

    def test_no_orphans_reported_without_analysis(self):
        """Without configured analysis, files in assets/values/ are hand-placed and not orphans."""
        (self.d / 'assets' / 'values' / 'manual.json').write_text('{}', encoding='utf-8')
        r = self.run_octavo('values', '--json')
        self.assertEqual(json.loads(r.stdout)['orphans'], [])

    def test_values_from_several_files_merge(self):
        (self.d / 'assets' / 'values' / '01-clean.json').write_text('{"a": 1}', encoding='utf-8')
        (self.d / 'assets' / 'values' / '02-model.json').write_text('{"b": 2.5}', encoding='utf-8')
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertEqual(set(data['values']), {'a', 'b'})
        self.assertEqual(data['values']['a']['source'], '01-clean.json')
        self.assertEqual(data['warnings'], [])

    def test_a_later_qmd_is_run_in_the_same_pass(self):
        """When an earlier .qmd updates a dependency, a later .qmd runs in the same pass."""
        data_dir = self.d / 'data'
        data_dir.mkdir()
        clean_csv = data_dir / 'clean.csv'
        clean_csv.write_text('a\n', encoding='utf-8')
        extra = ('[[analysis]]\nsrc = "analysis/01-clean.qmd"\n\n'
                 '[[analysis]]\nsrc = "analysis/02-model.qmd"\ndeps = ["data/*.csv"]\n')
        r_mark = self.run_octavo('analysis', 'mark-fresh',
                                 'analysis/01-clean.qmd', 'analysis/02-model.qmd',
                                 extra_toml=extra)
        self.assertEqual(r_mark.returncode, 0, r_mark.stderr)
        # Only 01-clean becomes stale; rendering it rewrites data/clean.csv.
        (self.d / 'analysis' / '01-clean.qmd').write_text('---\n---\nupdated\n', encoding='utf-8')
        r = self.run_octavo('analysis', 'run', extra_toml=extra, fake_quarto=True,
                            env={'OCTAVO_TEST_TOUCH': str(clean_csv)})
        self.assertEqual(r.returncode, 0, r.stderr)
        ran = (self.d / '.quarto-log.txt').read_text(encoding='utf-8').splitlines()
        self.assertEqual(ran, ['01-clean', '02-model'])

    def test_build_skips_a_manual_qmd_and_says_so(self):
        """Slow manual .qmd files are not run automatically during build."""
        r = self.run_octavo('build', '--to', 'pdf', '--no-citations', '--offline',
                            extra_toml=self.MANUAL, fake_quarto=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        ran = (self.d / '.quarto-log.txt').read_text(encoding='utf-8').splitlines()
        self.assertEqual(ran, ['02-model'])
        self.assertIn('01-clean', r.stdout)
        self.assertIn('manual', r.stdout)

    def test_analysis_run_includes_manual_ones(self):
        r = self.run_octavo('analysis', 'run', extra_toml=self.MANUAL, fake_quarto=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        ran = (self.d / '.quarto-log.txt').read_text(encoding='utf-8').splitlines()
        self.assertEqual(ran, ['01-clean', '02-model'])

    def test_a_named_qmd_runs_even_when_fresh(self):
        r_mark = self.run_octavo('analysis', 'mark-fresh',
                                 'analysis/01-clean.qmd', 'analysis/02-model.qmd',
                                 extra_toml=self.MANUAL)
        self.assertEqual(r_mark.returncode, 0, r_mark.stderr)
        log = self.d / '.quarto-log.txt'
        for name in ('analysis/02-model.qmd', '02-model.qmd', '02-model'):
            if log.exists():
                log.unlink()
            r = self.run_octavo('analysis', 'run', name, extra_toml=self.MANUAL, fake_quarto=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(log.read_text(encoding='utf-8').splitlines(), ['02-model'], name)
        r_bad = self.run_octavo('analysis', 'run', 'nope', extra_toml=self.MANUAL, fake_quarto=True)
        self.assertNotEqual(r_bad.returncode, 0)

    def test_status_json_carries_manual_and_stale(self):
        empty = self.d / 'no-bin'
        empty.mkdir()
        r = self.run_octavo('analysis', '--json', extra_toml=self.MANUAL,
                            env={'PATH': str(empty)})
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        rows = {row['key']: row for row in got['units']}
        self.assertTrue(rows['analysis/01-clean.qmd']['manual'])
        self.assertFalse(rows['analysis/02-model.qmd']['manual'])
        self.assertEqual(got['stale'], 2)
        self.assertIsNone(got['quarto'])

    def test_manual_must_be_a_bool(self):
        r = self.run_octavo('analysis', '--json',
                            extra_toml='[[analysis]]\nsrc = "a.qmd"\nmanual = "yes"\n')
        self.assertNotEqual(r.returncode, 0)


class RustSettingsWords(RustMoved):
    """What is wrong with the settings, said by the Rust octavo itself (config/mod.rs, jaforms.rs) in the
    Python CLI's words, whatever the command."""

    BASE = 'lang = "en"\n@@\n[documents.docs]\nsrc = "docs/*/"\n'
    WRONG = ['lang = "fr"', 'crossref_numbering = "x"', 'ai_url = "localhost"', 'ai_timeout = 0', 'ai_timeout = "1"',
             'revise_sentence_words = -1', 'revise_sentence_chars = true', 'ai_allow = "a"', 'ai_private = [1]',
             'typst_citations = "x"', 'slides_aspect = "1-1"', 'slides_numbering = 3', 'hyphenated_initials = "no"',
             'hyphenated_initials_by_entry = {a = "x"}', 'first_section = -1', 'first_section = 1.5',
             'slides_bibliography = "x"', 'japanese_citation_form = "mine"', 'slide_level = 7', 'slide_level = true',
             'slide_deeper_headings = 1', 'slides_select = "x"', 'poster_select = "none"', 'poster_orientation = "up"',
             'poster_size = "c9"', 'poster_grid = "many"', 'poster_rows = [1]', 'pagebreak = "x"', 'fontsize = "11"',
             'slides_accent = "red"', 'out_dirs = {x = "a", b = "c"}', 'figure_ext = {x = ".a"}', 'analysis = "a.qmd"',
             'lint_accepted = {a = 1}', 'inputs = ["a"]', 'inputs = {a = "b", "1x" = "c", prep = " ", ok = "../ok"}']
    WARNED = ['no_such = 1\nanother = 2', 'typst_slides_aspect = "4-3"', 'meta = {date = 2026-01-02}', 'word_limit = 1e3']

    def test_each_setting(self):
        for lang in ('en', 'ja'):
            steps = []
            for text in self.WRONG + self.WARNED:
                base = self.BASE.replace('lang = "en"\n', '') if text.startswith('lang') else self.BASE
                steps += [self.put('octavo.toml', base.replace('@@', text)), ['config', 'show', 'lang']]
            self.play(steps, lang)
            self.assertEqual(self.outputs().count('{key}'), 0)

    def test_the_documents(self):
        steps = []
        for text in ('[documents.a]\ntitle = "x"', '[documents.a]\nsrc = "a.md"\nprofile = "x"',
                     '[documents.a]\nsrc = "a.md"\noutputs = ["pdf", "x", "y"]', '[documents]\na = 1',
                     '[documents.a]\nsrc = "docs/*/"\n[documents.b]\nsrc = "docs/*/*.md"', ''):
            steps += [self.put('octavo.toml', text + '\n'), ['documents'], ['build', '--no-analysis']]
        self.play(steps)

    def test_the_top_of_a_manuscript(self):
        for lang in ('en', 'ja'):
            steps = []
            for text in ('outputs: [pdf, x]', 'outputs: []', 'targets: nothing', 'word_limit: many', 'toc: maybe',
                         'outputs: [pdf]\ntargets: [slides]', 'slides_accent: red', 'poster_grid: 0x1'):
                steps += [self.put('docs/paper/paper.md', f'---\n{text}\n---\n\n# A\n\nText.\n'),
                          ['documents'], ['build', '--no-analysis', '--offline', '--to', 'pdf']]
            self.play(steps, lang)

    def test_for_every_command(self):
        steps = [self.put('octavo.toml', self.BASE.replace('@@', 'fontsize = "11"'))]
        steps += [[*c.split()] for c in (
            'build', 'build --json', 'documents --json', 'check', 'check --json', 'lint', 'checkbib', 'values',
            'analysis', 'analysis run', 'analysis --json', 'outline', 'writing', 'revise paper', 'bundle', 'data status',
            'extract paper --session w1', 'fmt paper', 'translation', 'new slides talk', 'env', 'migrate',
            'config set lang ja', 'ai list', 'priorwork', 'watch')]
        self.play([*steps, ['build', '-c', 'nowhere'], ['documents', '--config', 'docs']])

    def test_no_such_document(self):
        self.play([['build', 'x'], ['outline', 'x'], ['writing', '--for', 'x'], ['revise', 'x'], ['config', '--doc', 'x'],
                   ['extract', 'x', '--session', 'a'], ['translation', 'x'], ['bundle', 'x']])

    def test_forms_of_japanese_works(self):
        ja = 'csl_locale = "ja-JP"\n'
        good = ja + 'japanese_citation_form = "mine"\n[japanese_citation_forms.mine]\nbase = "period"\nstop = "!"\n'
        shipped = (ROOT / 'templates/citations/japanese-forms.json').read_text(encoding='utf-8')
        own = json.dumps({'house': json.loads(shipped)['standard']})
        bib = '@book{sato2010, author={佐藤, 花子}, title={本}, publisher={社}, year={2010}, langid={japanese}}\n'
        files = {'docs/paper/paper.md': '# A\n\n[@sato2010]\n', 'literature.bib': bib,
                 'csl/chicago-author-date.csl': (ROOT / 'tests' / 'plain.csl').read_text(encoding='utf-8')}
        for lang in ('en', 'ja'):
            steps = [self.put('octavo.toml', self.BASE.replace('@@', good)), ['config', 'show'], ['config', '--json'],
                     ['build', '--no-analysis', '--offline', '--to', 'pdf']]
            for spec in ('a = 1', 'a = {base = "a"}', 'a = {base = "x"}', 'a = {stop = "."}', 'standard = {end = "."}',
                         'standard = {stop = 1}', 'standard = {pages = "{page}"}', 'standard = {stop = "{x}"}',
                         'standard = {stop = "!"}'):
                steps += [self.put('octavo.toml', self.BASE.replace('@@', f'{ja}[japanese_citation_forms]\n{spec}\n')),
                          ['config', '--json']]
            steps += [self.put('octavo.toml', self.BASE.replace('@@', ja)),
                      self.put('templates/citations/japanese-forms.json', own), ['config', 'show', 'lang'],
                      self.put('octavo.toml', self.BASE.replace('@@', ja + 'japanese_citation_form = "house"')),
                      ['config', '--json'], ['build', '--no-analysis', '--offline', '--to', 'pdf']]
            self.play(steps, lang, files=files)

    def test_a_project_on_the_older_settings_file(self):
        old = "CONFIG = {\n    'lang': 'en',\n    'csl': 'apa',  # a style\n    'gone': 1,\n    'handout_font': 'X',\n" \
              "    'documents': {'docs': {'src': 'docs/*/'}},\n}\n"
        steps = [lambda root: (root / 'octavo.toml').unlink(), self.put('octavo.config.py', old)]
        steps += [c.split() for c in ('config', 'config --json', 'documents', 'documents --json', 'values', 'lint', 'outline',
                                      'build --no-analysis --no-citations --offline --to pdf', 'check', 'migrate --json')]
        for lang in ('en', 'ja'):
            self.play(steps, lang)
        self.assertIn('前の形の設定ファイル', self.outputs())

    def test_the_older_settings_file_without_python(self):
        if not shutil.which('cargo') or os.name == 'nt':
            self.skipTest('cargo が要る')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()                                        # a PATH without Python
        env = {'HOME': str(d), 'PATH': str(d / 'bin'), 'OCTAVO_LANG': 'en'}
        exe = d / 'octavo'
        shutil.copy(rust_octavo(), exe)
        for text, args, said in (("CONFIG = {'lang': 'en'}\n", ['config', 'set', 'csl', 'apa'], 'reads but does not change'),
                                 ("CONFIG = dict(lang='en')\n", ['documents'], 'write the values out')):
            (d / 'octavo.config.py').write_text(text, encoding='utf-8')
            r = subprocess.run([str(exe), *args], cwd=d, env=env, capture_output=True, text=True, encoding='utf-8')
            self.assertEqual(r.returncode, 1, r.stderr)
            self.assertIn(said, r.stderr)

    def test_what_is_no_toml(self):
        # the TOML reader's own words are not Python's
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en')
        for text, said in ((b'lang = "en"\nx = \n', 'is not valid TOML: .*line 2, column'), (b'a = "\xff"', 'is not UTF-8 text')):
            (d / 'octavo.toml').write_bytes(text)
            r = subprocess.run([str(rust_octavo()), 'documents'], cwd=d, env=env, capture_output=True, text=True,
                               encoding='utf-8')
            self.assertEqual((r.returncode, r.stdout), (1, ''))
            self.assertRegex(r.stderr, said)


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


class OutputsAndDocs(unittest.TestCase):
    """Documents live under docs/<name>/<name>.md with front-matter outputs and sessions."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--lang', 'ja', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for kind, name in (('paper', 'mine'), ('lecture', 'course'), ('slides', 'talk')):
            rn = self.run_octavo('new', kind, name)
            self.assertEqual(rn.returncode, 0, rn.stdout + rn.stderr)
        self.cfgp = self.root / 'octavo.toml'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def write(self, name: str, text: str) -> Path:
        p = self.root / 'docs' / name / f'{name}.md'
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')
        return p

    def test_new_writes_into_docs_with_what_it_makes(self):
        for name in ('mine', 'course', 'talk'):
            self.assertTrue((self.root / 'docs' / name / f'{name}.md').is_file(), name)
        self.assertTrue((self.root / 'docs' / 'mine' / 'main.typ').is_file())
        for old in ('papers', 'slides', 'lectures'):
            self.assertFalse((self.root / old).exists(), old)
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        docs = json.loads(r.stdout)['documents']
        got = {d['name']: (d['outputs'], d['profile'], d['sessions']) for d in docs}
        self.assertEqual(got, {'mine': (['pdf'], 'paper', False),
                               'course': (['pdf', 'slides'], 'handout', True),
                               'talk': (['slides'], 'slides', False)})
        head = (self.root / 'docs' / 'course' / 'course.md').read_text(encoding='utf-8').split('---')[1]
        self.assertIn('outputs: [pdf, slides]', head)
        self.assertIn('sessions: true', head)

    def test_a_folder_without_its_manuscript_is_not_a_document(self):
        (self.root / 'docs' / 'notes').mkdir()
        (self.root / 'docs' / 'notes' / 'scratch.md').write_text('# x\n', encoding='utf-8')
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn('notes', [d['name'] for d in json.loads(r.stdout)['documents']])

    def test_outputs_take_the_output_names_and_the_old_format_names(self):
        p = self.write('wp', '---\noutputs: [pdf, word, script]\n---\n\n# A\n')
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        wp = next(d for d in json.loads(r.stdout)['documents'] if d['name'] == 'wp')
        self.assertEqual(wp['targets'], ['typst', 'docx', 'typst-notes'])
        self.assertEqual(wp['outputs'], ['pdf', 'word', 'script'])

        p.write_text('---\ntargets: [typst, docx]\n---\n\n# A\n', encoding='utf-8')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertEqual(wp['outputs'], ['pdf', 'word'])

        p.write_text('---\noutputs: [slides]\ntargets: [docx]\n---\n', encoding='utf-8')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertEqual(wp['outputs'], ['slides'])

        for bad in ('[html]', '[pdf, flyer]'):
            p.write_text(f'---\noutputs: {bad}\n---\n', encoding='utf-8')
            self.assertNotEqual(self.run_octavo('documents', '--json').returncode, 0)

        # Default output when omitted is pdf.
        p.write_text('# A\n', encoding='utf-8')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertEqual(wp['outputs'], ['pdf'])

        rb = self.run_octavo('build', 'mine', '--to', 'pdf,slides,typst',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(rb.returncode, 0, rb.stdout + rb.stderr)
        self.assertEqual([x['target'] for x in json.loads(rb.stdout)['results']],
                         ['typst', 'typst-slides'])
        self.assertNotEqual(
            self.run_octavo('build', 'mine', '--to', 'flyer',
                            '--no-analysis', '--no-citations', '--offline', '--json').returncode, 0)

    def test_the_layout_decides_paper_or_handout(self):
        self.write('wp', '# A\n')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertEqual(wp['profile'], 'handout')
        (self.root / 'docs' / 'wp' / 'main.typ').write_text('', encoding='utf-8')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertEqual(wp['profile'], 'paper')

    def test_session_markers_make_a_document_of_sessions(self):
        self.write('wp', '# A\n\n```\n::: {.session #x}\n:::\n```\n')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertFalse(wp['sessions'])

        self.write('wp', '::: {.session #x}\n:::\n\n# A\n')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertTrue(wp['sessions'])
        self.assertEqual([p['name'] for p in wp['parts']], ['wp-x'])

        self.write('wp', '---\nsessions: false\n---\n\n::: {.session #x}\n:::\n')
        wp = next(d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']
                  if d['name'] == 'wp')
        self.assertFalse(wp['sessions'])

    def test_contents_and_abstract_follow_sessions_in_the_builtin_layout(self):
        self.write('wp', '# 要旨\n\n短い要旨。\n\n# A\n\n本文。\n')
        self.write('course', '---\noutputs: [pdf]\nsessions: true\n---\n\n# 要旨\n\n本文。\n')
        r = self.run_octavo('build', 'wp', 'course', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        by_doc = {x['doc']: x for x in json.loads(r.stdout)['results']}
        wp_typ = (self.root / 'build' / 'pdf' / 'wp.typ').read_text(encoding='utf-8')
        course_typ = (self.root / 'build' / 'pdf' / 'course.typ').read_text(encoding='utf-8')
        self.assertIn('toc: false', wp_typ)
        self.assertNotIn('= 要旨', wp_typ)
        self.assertTrue(any(p.endswith('abstract.typ') for p in by_doc['wp']['outputs']))
        self.assertIn('短い要旨', (self.root / 'build' / 'pdf' / 'abstract.typ').read_text(encoding='utf-8'))
        self.assertIn('toc: true', course_typ)
        self.assertIn('= 要旨', course_typ)
        self.assertFalse(any(p.endswith('abstract.typ') for p in by_doc['course']['outputs']))

        self.write('wp', '---\ntoc: true\n---\n\n# A\n')
        r2 = self.run_octavo('build', 'wp', '--to', 'pdf',
                             '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertIn('toc: true', (self.root / 'build' / 'pdf' / 'wp.typ').read_text(encoding='utf-8'))

    def test_a_single_heading_is_a_section_not_a_title(self):
        (self.root / 'docs' / 'mine' / 'mine.md').write_text(
            '---\ntitle: T\n---\n\nLead.\n\n# Only\n\n## Sub\n', encoding='utf-8')
        r = self.run_octavo('build', 'mine', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        body = (self.root / 'build' / 'pdf' / 'mine' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('= Only', body)
        self.assertIn('Lead.', body)

    def test_output_names_choose_what_is_kept(self):
        self.write('wp', ded("""
            ---
            outputs: [pdf, word, script]
            ---

            ## S

            ::: {.pdf-only}
            PDF-ONLY
            :::

            ::: {.word-only}
            WORD-ONLY
            :::

            ::: {.script-only}
            ::: notes
            SCRIPT-ONLY
            :::
            :::
            """))
        targets = 'pdf,script,word' if HAVE_PANDOC else 'pdf,script'
        r = self.run_octavo('build', 'wp', '--to', targets,
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        pdf_typ = (self.root / 'build' / 'pdf' / 'wp.typ').read_text(encoding='utf-8')
        self.assertIn('PDF-ONLY', pdf_typ)
        self.assertNotIn('WORD-ONLY', pdf_typ)
        script_typ = (self.root / 'build' / 'script' / 'wp-notes.typ').read_text(encoding='utf-8')
        self.assertIn('SCRIPT-ONLY', script_typ)
        self.assertNotIn('PDF-ONLY', script_typ)
        if HAVE_PANDOC:
            plain = subprocess.run(['pandoc', str(self.root / 'build' / 'word' / 'wp.docx'), '-t', 'plain'],
                                   capture_output=True, text=True, encoding='utf-8').stdout
            self.assertIn('WORD-ONLY', plain)
            self.assertNotIn('PDF-ONLY', plain)

    def test_newpage_becomes_each_outputs_page_break(self):
        self.write('wp', 'a\n\n\\newpage\n\nb\n\n\\clearpage\n\n```\n\\newpage\n```\n')
        targets = 'pdf,slides,tex,word' if HAVE_PANDOC else 'pdf,slides'
        r = self.run_octavo('build', 'wp', '--to', targets,
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        typ = (self.root / 'build' / 'pdf' / 'wp.typ').read_text(encoding='utf-8')
        body = typ.split('#show: octavo-crossref-rules.with(')[1]
        self.assertEqual(body.count('#pagebreak()'), 2)
        self.assertIn('\\newpage', body)
        slides = (self.root / 'build' / 'slides' / 'wp.typ').read_text(encoding='utf-8')
        slides_body = slides.split('#show: octavo-crossref-rules.with(')[1]
        self.assertNotIn('#pagebreak()', slides_body)
        self.assertNotIn('newpage', slides_body.split('```')[0])
        if HAVE_PANDOC:
            tex = (self.root / 'build' / 'tex' / 'wp.tex').read_text(encoding='utf-8')
            self.assertIn('\\clearpage', tex)
            with zipfile.ZipFile(self.root / 'build' / 'word' / 'wp.docx') as z:
                xml = z.read('word/document.xml').decode('utf-8')
            self.assertIn('w:type="page"', xml)

    def test_newslide_in_one_line(self):
        self.write('wp', ded("""
            ---
            lang: en
            ---

            ## First

            a

            \\newslide

            b

            \\newslide{Other}

            c

            \\newslide{}

            d
            """))
        r = self.run_octavo('build', 'wp', '--to', 'slides,pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        slides = (self.root / 'build' / 'slides' / 'wp.typ').read_text(encoding='utf-8')
        self.assertIn('First (cont.)', slides)
        self.assertIn('Other', slides)
        self.assertIn('#octavo-untitled-slide()', slides)
        pdf = (self.root / 'build' / 'pdf' / 'wp.typ').read_text(encoding='utf-8')
        self.assertNotIn('newslide', pdf)
        self.assertNotIn('(cont.)', pdf)
        self.assertNotIn('#octavo-untitled-slide()', pdf)

    def test_renamed_keys_are_still_read(self):
        self.cfgp.write_text(
            'typst_slides_accent = "none"\nhandout_fontsize = "12pt"\n'
            + self.cfgp.read_text(encoding='utf-8'), encoding='utf-8')
        r = self.run_octavo('config', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        vals = {x['key']: x['value'] for x in json.loads(r.stdout)['settings']}
        self.assertIsNone(vals['slides_accent'])
        self.assertEqual(vals['fontsize'], '12pt')

        self.assertEqual(self.run_octavo('config', 'set', 'slides_accent', '#123456').returncode, 0)
        text = self.cfgp.read_text(encoding='utf-8')
        self.assertIn('slides_accent = "#123456"', text)
        self.assertNotIn('typst_slides_accent', text)

        talk = self.root / 'docs' / 'talk' / 'talk.md'
        talk.write_text('---\noutputs: [slides]\ntypst_slides_aspect: 4-3\n---\n\n## A\n',
                        encoding='utf-8')
        r_doc = self.run_octavo('config', '--doc', 'talk', '--json')
        self.assertEqual(r_doc.returncode, 0, r_doc.stderr)
        doc_vals = {x['key']: x['value'] for x in json.loads(r_doc.stdout)['settings']}
        self.assertEqual(doc_vals['slides_aspect'], '4-3')
        r_build = self.run_octavo('build', 'talk', '--to', 'slides',
                                  '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r_build.returncode, 0, r_build.stdout + r_build.stderr)
        self.assertFalse(any('not a setting' in line
                             for line in json.loads(r_build.stdout)['results'][0]['report']))

        self.assertEqual(self.run_octavo('config', 'set', '--doc', 'talk', 'slides_aspect', '16-9').returncode, 0)
        talk_text = talk.read_text(encoding='utf-8')
        self.assertIn('slides_aspect: 16-9', talk_text)
        self.assertNotIn('typst_slides_aspect', talk_text)

    def test_every_kind_builds_from_docs(self):
        r = self.run_octavo('build', '--compile', '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        results = json.loads(r.stdout)['results']
        self.assertTrue(all(x['ok'] for x in results), [x['report'] for x in results if not x['ok']])
        names = {(x['doc'], x['target']) for x in results}
        self.assertTrue({('mine', 'typst'), ('course', 'typst'), ('talk', 'typst-slides')} <= names)
        self.assertTrue((self.root / 'build' / 'pdf' / 'mine' / 'body.typ').is_file())
        self.assertTrue((self.root / 'build' / 'pdf' / 'mine.pdf').is_file())
        self.assertTrue((self.root / 'build' / 'pdf' / 'course.typ').is_file())


class LanguagePerDocument(Made):
    """`lang` at the top of a manuscript sets that document alone in another language."""

    def shown(self):
        rows = json.loads(self.octavo('config', '--doc', 'pp', '--json').stdout)['settings']
        return {r['key']: r['value'] for r in rows}

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_the_derived_defaults_follow_the_manuscripts_language(self):
        front = '---\ntitle: T\noutputs: [tex]\n{}---\n\n# A\n\n[@yamada2020]\n'
        self.octavo('new', 'paper', 'pp', '--example')
        shutil.rmtree(self.root / 'docs' / 'pp')
        self.write('pp', front.format(''))
        self.assertRegex(self.made('pp', 'latex'), r'\\documentclass[^{]*\{(ltjsarticle|jlreq)')
        self.assertEqual(self.shown()['lang'], 'ja')
        self.write('pp', front.format('lang: en-US\nreference-section-title: Works cited\n'))
        tex = self.made('pp', 'latex')
        self.assertRegex(tex, r'\\documentclass[^{]*\{article\}')
        self.assertIn('Works cited', tex)                                      # what is written wins
        self.assertEqual(self.shown()['lang'], 'en')
        self.assertEqual(json.loads(self.octavo('config', '--json').stdout)['settings'][0]['value'], 'ja')   # the project's own

    def test_a_value_written_in_the_settings_is_not_replaced(self):
        """The language the citations are set in: the manuscript's, unless the settings name one."""
        self.octavo('new', 'paper', 'pp', '--example')
        shutil.rmtree(self.root / 'docs' / 'pp')
        self.write('pp', '---\ntitle: T\noutputs: [pdf]\nlang: en\n---\n\n# A\n\n[@yamada2020]\n')
        english = self.made('pp', 'typst')
        self.settings('csl_locale = "ja-JP"')
        self.assertNotEqual(self.made('pp', 'typst'), english)

    def test_new_paper_takes_a_language(self):
        self.octavo('new', 'paper', 'enp', '--lang', 'en', '--appendix', '--tex')
        d = self.root / 'docs' / 'enp'
        text = (d / 'enp.md').read_text(encoding='utf-8')
        self.assertIn('lang: en', text)
        self.assertIn('# Abstract', text)
        self.assertIn('Additional', (d / 'appendix.md').read_text(encoding='utf-8'))
        self.assertIn('English paper', (d / 'main.typ').read_text(encoding='utf-8'))
        self.assertIn('English-primary', (d / 'main.tex').read_text(encoding='utf-8'))
        # added to later: the manuscript's `lang` decides (no --lang)
        (d / 'main.tex').unlink()
        self.octavo('new', 'paper', 'enp', '--tex')
        self.assertIn('English-primary', (d / 'main.tex').read_text(encoding='utf-8'))
        # the project's own language is not written
        self.octavo('new', 'paper', 'jap')
        self.assertNotIn('lang:', (self.root / 'docs' / 'jap' / 'jap.md').read_text(encoding='utf-8'))
