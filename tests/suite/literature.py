# -*- coding: utf-8 -*-
"""Zotero and Priorwork."""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from suite.common import newer_argparse, ROOT, rust_octavo, RustZoteroPlay


class ZoteroCollectionSetting(unittest.TestCase):
    """`zotero_collection`: `octavo bib pull` reads the collection from config."""

    RAW = [
        {'key': 'P', 'data': {'name': 'Make or buy', 'parentCollection': False}, 'meta': {'numItems': 2}},
        {'key': 'T', 'data': {'name': 'Theory', 'parentCollection': 'P'}, 'meta': {'numItems': 1}},
        {'key': 'M', 'data': {'name': 'Methods', 'parentCollection': 'P'}, 'meta': {'numItems': 0}},
        {'key': 'Q', 'data': {'name': 'Another', 'parentCollection': False}, 'meta': {'numItems': 0}},
        {'key': 'Q2', 'data': {'name': 'Theory', 'parentCollection': 'Q'}, 'meta': {'numItems': 0}},
    ]

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'docs' / 'paper').mkdir(parents=True)
        (self.root / 'literature').mkdir()
        self.path = self.root / 'octavo.toml'
        self.path.write_text(
            'lang = "en"\nbib_file = "literature/literature.bib"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        (self.root / 'docs' / 'paper' / 'paper.md').write_text(
            '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\n\nHello.\n', encoding='utf-8'
        )
        self.home = self.d / 'home'
        self.home.mkdir()
        self.shared = self.d / 'shared' / 'env'

    def run_octavo(self, *args, reply=None, env=None, stdin='') -> subprocess.CompletedProcess:
        import http.server
        import threading

        server = None
        closed = 'http://127.0.0.1:9'
        if reply is not None:
            class Handler(http.server.BaseHTTPRequestHandler):
                def log_message(self, *a):
                    pass

                def do_GET(self):
                    code, extra, body = reply(self.path, {k.lower(): v for k, v in self.headers.items()})
                    raw = body.encode('utf-8') if isinstance(body, str) else body
                    self.send_response(code)
                    for k, v in {'Content-Length': str(len(raw)), **extra}.items():
                        self.send_header(k, v)
                    self.end_headers()
                    self.wfile.write(raw)

            server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
            threading.Thread(target=server.serve_forever, kwargs={'poll_interval': 0.02}, daemon=True).start()
            addr = f'http://127.0.0.1:{server.server_address[1]}'
        else:
            addr = None

        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('ZOTERO_', 'XDG_', 'OCTAVO_')) and not k.lower().endswith('_proxy')
        }
        e.update(
            HOME=str(self.home),
            USERPROFILE=str(self.home),
            XDG_CONFIG_HOME=str(self.home / '.config'),
            XDG_CACHE_HOME=str(self.home / '.cache'),
            REFOLIO_CONFIG=str(self.shared),
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
            OCTAVO_TEST_ZOTERO_LOCAL=f'{addr}/local' if addr else closed,
            OCTAVO_TEST_ZOTERO_WEB=f'{addr}/web' if addr else closed,
        )
        if env:
            e.update(env)
        try:
            return subprocess.run(
                [str(rust_octavo()), *args],
                cwd=self.root,
                input=stdin,
                capture_output=True,
                text=True,
                encoding='utf-8',
                env=e,
            )
        finally:
            if server is not None:
                server.shutdown()
                server.server_close()

    def test_pull_uses_the_collection_in_the_config(self):
        cols = [
            *self.RAW,
            {'key': 'O', 'data': {'name': 'Other', 'parentCollection': False}},
            {'key': 'A', 'data': {'name': 'A', 'parentCollection': False}},
            {'key': 'AB', 'data': {'name': 'B', 'parentCollection': 'A'}},
            {'key': 'C', 'data': {'name': 'C', 'parentCollection': False}},
        ]
        seen = []

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps(cols)
            if path.startswith('/local/api/users/0/'):
                seen.append(path.split('?')[0])
                items = [{'key': 'I1', 'data': {}, 'biblatex': '@article{a2020,\n title={A}}'}]
                return 200, {'Total-Results': '1'}, json.dumps(items)
            return 404, {}, ''

        cfg = lambda: {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--json').stdout)['settings']}
        self.assertIsNone(cfg()['zotero_collection'])

        r = self.run_octavo('bib', 'pull', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(seen, ['/local/api/users/0/items/top'])

        r = self.run_octavo('config', 'set', 'zotero_collection', 'Make or buy')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('\nzotero_collection = "Make or buy"\n', self.path.read_text(encoding='utf-8'))
        self.assertEqual(cfg()['zotero_collection'], 'Make or buy')

        seen.clear()
        r = self.run_octavo('bib', 'pull', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(seen, [f'/local/api/users/0/collections/{k}/items/top' for k in ('P', 'M', 'T')])

        seen.clear()
        r = self.run_octavo('bib', 'pull', '--collection', 'Other', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(seen, ['/local/api/users/0/collections/O/items/top'])

        r = self.run_octavo('config', 'set', 'zotero_collection', 'Make or buy; Surveys / Outsourcing')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(cfg()['zotero_collection'], ['Make or buy', 'Surveys / Outsourcing'])

        r = self.run_octavo('config', 'set', 'zotero_collection', '["A / B", "C"]')
        self.assertEqual(r.returncode, 0, r.stderr)
        seen.clear()
        r = self.run_octavo('bib', 'pull', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(seen, [f'/local/api/users/0/collections/{k}/items/top' for k in ('AB', 'C')])

    def test_pull_takes_the_subcollections_too(self):
        bibs = {
            'P': [{'key': 'I1', 'data': {}, 'biblatex': '@article{a2020,\n title={A}}'}],
            'T': [{'key': 'I2', 'data': {}, 'biblatex': '@article{b2021,\n title={B}}'},
                  {'key': 'I1', 'data': {}, 'biblatex': '@article{a2020,\n title={A}}'}],
            'M': [],
        }

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps(self.RAW)
            m = re.match(r'/local/api/users/0/collections/(\w+)/items/top\?', path)
            if m:
                rows = bibs[m.group(1)]
                return 200, {'Total-Results': str(len(rows))}, json.dumps(rows)
            return 404, {}, ''

        r = self.run_octavo('bib', 'pull', '--collection', 'Make or buy', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        text = (self.root / 'literature' / 'literature.bib').read_text(encoding='utf-8')
        self.assertEqual(re.findall(r'@article\{(\w+)', text), ['a2020', 'b2021'])
        self.assertIn('Make or buy', r.stdout)

    def test_several_collections_are_merged(self):
        bibs = {
            'T': [{'key': 'I2', 'data': {}, 'biblatex': '@article{b2021,\n title={B}}'}],
            'Q': [{'key': 'I3', 'data': {}, 'biblatex': '@article{c2022,\n title={C}}'},
                  {'key': 'I1', 'data': {}, 'biblatex': '@article{a2020,\n title={A}}'}],
            'Q2': [],
        }

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps(self.RAW)
            m = re.match(r'/local/api/users/0/collections/(\w+)/items/top\?', path)
            if m:
                rows = bibs[m.group(1)]
                return 200, {'Total-Results': str(len(rows))}, json.dumps(rows)
            return 404, {}, ''

        self.run_octavo('config', 'set', 'zotero_collection', '["Make or buy / Theory", "Another"]')
        r = self.run_octavo('bib', 'pull', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        text = (self.root / 'literature' / 'literature.bib').read_text(encoding='utf-8')
        self.assertEqual(re.findall(r'@article\{(\w+)', text), ['c2022', 'a2020', 'b2021'])

    def test_the_web_api_when_zotero_is_not_here(self):
        items = [
            {'key': 'I1', 'biblatex': '@article{smith_title_2020,\n title={A}}',
             'data': {'extra': 'Citation Key: smith2020'}},
            {'key': 'I2', 'biblatex': '@book{doe_book_2019,\n title={B}}',
             'data': {'citationKey': 'doe2019'}},
            {'key': 'I3', 'biblatex': '@article{roe_x_2018,\n title={C}}', 'data': {}},
            {'key': 'N1', 'data': {'itemType': 'note'}},
        ]
        calls = []

        def reply(path, headers):
            if path.startswith('/local/'):
                return 404, {}, ''
            if headers.get('zotero-api-key') != 'k' or not path.startswith('/web/users/42/'):
                return 403, {}, 'Forbidden'
            base = path.split('?')[0][len('/web/users/42'):]
            calls.append(base)
            if base == '/collections':
                return 200, {'Total-Results': str(len(self.RAW))}, json.dumps(self.RAW)
            rows = items if base == '/collections/T/items/top' else []
            return 200, {'Total-Results': str(len(rows))}, json.dumps(rows)

        creds = {'ZOTERO_API_KEY': 'k', 'ZOTERO_USER_ID': '42'}
        r_cols = self.run_octavo('bib', 'collections', '--json', reply=reply, env=creds)
        self.assertEqual(r_cols.returncode, 0, r_cols.stderr)
        self.assertEqual([c['path'] for c in json.loads(r_cols.stdout)['collections']][:2],
                         ['Another', 'Another / Theory'])

        r = self.run_octavo('bib', 'pull', '--collection', 'Make or buy', reply=reply, env=creds)
        self.assertEqual(r.returncode, 0, r.stderr)
        text = (self.root / 'literature' / 'literature.bib').read_text(encoding='utf-8')
        self.assertEqual(re.findall(r'@\w+\{(\w+)', text), ['smith2020', 'doe2019', 'roe_x_2018'])
        self.assertIn('1 entry has no pinned', r.stdout)
        self.assertIn('/collections/M/items/top', calls)

        r_no_creds = self.run_octavo('bib', 'pull', '--collection', 'Make or buy', reply=reply)
        self.assertNotEqual(r_no_creds.returncode, 0)

    def test_better_bibtex_failing_does_not_switch_to_other_keys(self):
        """When Better BibTeX fails, stop instead of falling back to the local API (keys would change).
        An empty collection is not a failure."""
        fell_back = []

        def reply(path, _headers):
            if path in ('/local/connector/ping', '/local/better-bibtex/cayw?probe=probe'):
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps(self.RAW)
            if path.startswith('/local/api/users/0/collections/'):
                fell_back.append(path)
                return 200, {'Total-Results': '0'}, '[]'
            if path.startswith('/local/better-bibtex/'):
                if 'Methods' in path or '/M.' in path:
                    return 200, {}, ''
                if 'Theory' in path or '/T.' in path:
                    return 404, {}, 'not found'
                return 200, {}, '@article{a2020,\n title={A}}\n'
            return 404, {}, ''

        r = self.run_octavo('bib', 'pull', '--collection', 'Make or buy', reply=reply)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('Better BibTeX', r.stderr)
        self.assertEqual(fell_back, [])

        (self.root / 'literature' / 'literature.bib').write_text('@article{x,\n title={X}}\n', encoding='utf-8')
        out = self.root / 'empty.bib'
        r2 = self.run_octavo('bib', 'pull', '--collection', 'Make or buy / Methods',
                             '--out', str(out), reply=reply)
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertEqual(out.read_text(encoding='utf-8'), '')
        self.assertIn('Better BibTeX', r2.stdout)

    def test_the_local_api_reads_every_page_with_pinned_keys(self):
        """Paginate using Total-Results even when a page has fewer than 100 items, keeping pinned keys."""
        pages = {
            0: [{'key': f'K{i}', 'data': {'citationKey': f'pin{i}'},
                 'biblatex': f'@article{{zot{i},\n title={{T}}}}'} for i in range(60)],
            60: [{'key': 'K60', 'data': {}, 'biblatex': '@book{zot60,\n title={B}}'}],
        }
        seen = []

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps([self.RAW[0]])
            if path.startswith('/local/api/users/0/collections/P/items/top?'):
                seen.append(path)
                start = int(re.search(r'start=(\d+)', path).group(1))
                return 200, {'Total-Results': '61'}, json.dumps(pages.get(start, []))
            return 404, {}, ''

        r = self.run_octavo('bib', 'pull', '--collection', 'Make or buy', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(seen), 2)
        self.assertTrue(all('/items/top?' in u and 'include=data,biblatex' in u for u in seen))
        text = (self.root / 'literature' / 'literature.bib').read_text(encoding='utf-8')
        keys = re.findall(r'@\w+\{(\w+)', text)
        self.assertEqual(keys[:2] + keys[-1:], ['pin0', 'pin1', 'zot60'])
        self.assertEqual(len(keys), 61)

    def test_a_busy_zotero_is_tried_again(self):
        calls = []

        def busy(_path, _headers):
            calls.append(1)
            if len(calls) < 3:
                return 429, {'Retry-After': '0'}, 'busy'
            return 200, {'Total-Results': '0'}, '[]'

        creds = {'ZOTERO_API_KEY': 'k', 'ZOTERO_USER_ID': '42'}
        r = self.run_octavo('bib', 'collections', '--source', 'web', '--json', reply=busy, env=creds)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(calls), 3)

        calls.clear()

        def refused(_path, _headers):
            calls.append(1)
            return 403, {}, 'Forbidden'

        r2 = self.run_octavo('bib', 'collections', '--source', 'web', '--json', reply=refused, env=creds)
        self.assertNotEqual(r2.returncode, 0)
        self.assertEqual(len(calls), 1)  # 403 is not retried

    def test_an_empty_answer_does_not_empty_the_bib(self):
        bib_path = self.root / 'literature' / 'literature.bib'
        bib_path.write_text('@article{a2020,\n title={A}}\n', encoding='utf-8')

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/items/top?'):
                return 200, {'Total-Results': '0'}, '[]'
            return 404, {}, ''

        r = self.run_octavo('bib', 'pull', reply=reply)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('a2020', bib_path.read_text(encoding='utf-8'))

    def test_login_keeps_the_key_out_of_the_project(self):
        # Fallback to ~/.config/octavo/zotero.env when the shared file is absent.
        old = self.home / '.config' / 'octavo' / 'zotero.env'
        old.parent.mkdir(parents=True)
        old.write_text('ZOTERO_API_KEY=old\nZOTERO_USER_ID=7\n', encoding='utf-8')
        empty_bin = self.d / 'empty-bin'
        empty_bin.mkdir()
        r_doc = self.run_octavo('doctor', '--json', env={'PATH': str(empty_bin)})
        self.assertEqual(r_doc.returncode, 0, r_doc.stderr)
        self.assertEqual(json.loads(r_doc.stdout)['shared']['zotero'],
                         {'ZOTERO_API_KEY': 'old', 'ZOTERO_USER_ID': 'old'})

        # login updates only the two keys in the shared file, preserving other lines and comments.
        self.shared.parent.mkdir(parents=True)
        self.shared.write_text('# mine\nOPENALEX_MAILTO=a@example.org\nZOTERO_API_KEY=x\n', encoding='utf-8')
        if os.name != 'nt':
            self.shared.chmod(0o600)
        seen_keys = []

        def reply(path, headers):
            if path.startswith('/web/users/'):
                seen_keys.append(headers.get('zotero-api-key'))
                return 200, {'Total-Results': '0'}, '[]'
            return 404, {}, ''

        r_login = self.run_octavo('bib', 'login', '--user-id', '42', stdin=' secret \n', reply=reply)
        self.assertEqual(r_login.returncode, 0, r_login.stderr)
        self.assertEqual(seen_keys[-1], 'secret')
        self.assertEqual(self.shared.read_text(encoding='utf-8'),
                         '# mine\nOPENALEX_MAILTO=a@example.org\nZOTERO_API_KEY=secret\nZOTERO_USER_ID=42\n')
        self.assertEqual(old.read_text(encoding='utf-8'), 'ZOTERO_API_KEY=old\nZOTERO_USER_ID=7\n')

        r_doc2 = self.run_octavo('doctor', '--json', env={'PATH': str(empty_bin)})
        self.assertEqual(json.loads(r_doc2.stdout)['shared']['zotero']['ZOTERO_API_KEY'], 'file')

        # Environment variable overrides the file.
        r_env = self.run_octavo('bib', 'collections', '--source', 'web', '--json',
                                reply=reply, env={'ZOTERO_API_KEY': 'env'})
        self.assertEqual(r_env.returncode, 0, r_env.stderr)
        self.assertEqual(seen_keys[-1], 'env')

        # A freshly created shared file gets mode 600 on Unix.
        fresh = self.d / 'fresh' / 'env'
        r_fresh = self.run_octavo('bib', 'login', '--user-id', '1', stdin='k\n',
                                  reply=reply, env={'REFOLIO_CONFIG': str(fresh)})
        self.assertEqual(r_fresh.returncode, 0, r_fresh.stderr)
        if os.name != 'nt':
            self.assertEqual(fresh.stat().st_mode & 0o777, 0o600)

    def test_collections_as_json(self):
        raw = [{'key': 'A', 'data': {'name': 'A', 'parentCollection': False}, 'meta': {'numItems': 1}}]

        def reply(path, _headers):
            if path == '/local/connector/ping':
                return 200, {}, 'ok'
            if path.startswith('/local/api/users/0/collections?'):
                return 200, {}, json.dumps(raw)
            return 404, {}, ''

        r = self.run_octavo('bib', 'collections', '--json', reply=reply)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertTrue(got['ok'])
        self.assertEqual(len(got['collections']), 1)
        col = got['collections'][0]
        self.assertEqual((col['key'], col['name'], col['parent'], col['path'], col['depth'], col['items']),
                         ('A', 'A', '', 'A', 0, 1))


class ZoteroTidy(unittest.TestCase):
    """octavo bib tidy: sort main collection by manuscript sections against a local mock Zotero API."""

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
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        import http.server
        import threading
        import urllib.parse
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'papers/mypaper').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "ja"\nbib_file = "literature.bib"\n\n'
            '[documents.papers]\nsrc = "papers/*/paper.md"\nprofile = "paper"\ntargets = ["typst"]\n',
            encoding='utf-8',
        )
        (self.root / 'literature.bib').write_text('', encoding='utf-8')
        self.src = self.root / 'papers/mypaper/paper.md'
        self.src.write_text(
            '---\ntitle: 論文\n---\n\n# Abstract\n\nSummary.\n\n# はじめに {#sec-intro}\n\n'
            'As @kept and @wanted [-@nowhere] say, unlike @ghost.\n',
            encoding='utf-8',
        )
        self.items = {'M': [self.item('A', 'kept', ['M']), self.item('B', 'stale', ['M', 'S']),
                            self.item('C', 'loose', ['M'], pinned=False)],
                      'MS': [self.item('D', 'kept2', ['MS'])],
                      'S': [self.item('B', 'stale', ['M', 'S']), self.item('E', 'wanted', ['S'])]}
        self.items['top'] = [*self.items['M'], *self.items['MS'], *self.items['S'],
                             self.item('F', 'nowhere', [])]
        self.cols = [dict(c) for c in self.COLS]
        self.patches = []
        self.created = []
        self.removed = []
        self.renamed = []
        self.reads = []
        self.deleted = []
        self.refuse_write = False
        case = self

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def reply(self, status, body, total=None):
                data = (json.dumps(body) if not isinstance(body, str) else body).encode('utf-8')
                self.send_response(status)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                if total is not None:
                    self.send_header('Total-Results', str(total))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                u = urllib.parse.urlsplit(self.path)
                path = u.path.removeprefix('/users/42')
                qs = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
                since = int(qs['since']) if 'since' in qs else None
                case.reads.append((path, since))
                if path == '/deleted':
                    return self.reply(200, {'items': case.deleted}, 0)
                if path == '/items/top' and since is not None:
                    got = [it for it in case.items['top'] if it['version'] > since]
                    return self.reply(200, got, len(got))
                if path == '/collections':
                    return self.reply(200, case.cols, len(case.cols))
                if path == '/items':
                    want = qs.get('itemKey', '').split(',')
                    got = list({it['key']: it for it in case.items['top'] if it['key'] in want}.values())
                    return self.reply(200, got, len(got))
                if path == '/items/top':
                    got = case.items['top']
                    return self.reply(200, got, len(got))
                got = case.items.get(path.split('/')[2], [])
                return self.reply(200, got, len(got))

            def do_POST(self):
                req = json.loads(self.rfile.read(int(self.headers.get('Content-Length', '0'))).decode('utf-8'))
                if case.refuse_write:
                    case.created.append((req[0]['name'], req[0]['parentCollection']))
                    return self.reply(403, {'error': 'no write access'})
                case.created.append((req[0]['name'], req[0]['parentCollection']))
                key = f'N{len(case.created)}'
                return self.reply(200, {'successful': {'0': {'key': key}}})

            def do_PATCH(self):
                u = urllib.parse.urlsplit(self.path)
                path = u.path.removeprefix('/users/42')
                req = json.loads(self.rfile.read(int(self.headers.get('Content-Length', '0'))).decode('utf-8'))
                ver = int(self.headers.get('If-Unmodified-Since-Version', '0'))
                if case.refuse_write:
                    return self.reply(403, {'error': 'no write access'})
                if path.startswith('/items/'):
                    case.patches.append((path.split('/')[-1], ver, req))
                elif path.startswith('/collections/'):
                    case.renamed.append((path.split('/')[-1], ver, req['name']))
                return self.reply(200, '')

            def do_DELETE(self):
                u = urllib.parse.urlsplit(self.path)
                path = u.path.removeprefix('/users/42')
                ver = int(self.headers.get('If-Unmodified-Since-Version', '0'))
                if case.refuse_write:
                    return self.reply(403, {'error': 'no write access'})
                case.removed.append((path.split('/')[-1], ver))
                return self.reply(200, '')

        self.server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
        threading.Thread(target=self.server.serve_forever, kwargs={'poll_interval': 0.02}, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.web_url = f'http://127.0.0.1:{self.server.server_port}'

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = {k: v for k, v in os.environ.items() if not k.lower().endswith('_proxy')}
        env.update(
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
            OCTAVO_TEST_ZOTERO_WEB=self.web_url,
            ZOTERO_API_KEY='k',
            ZOTERO_USER_ID='42',
            XDG_CACHE_HOME=str(self.d / 'cache'),
            REFOLIO_CONFIG=str(self.d / 'shared/env'),
        )
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def run_cli(self, *extra, write=None, main='Paper', linked='Survey', cwd: Path | None = None):
        root = cwd or self.root
        if main is not None:
            self.assertEqual(self.run_octavo('config', 'set', 'zotero_collection', main, cwd=root).returncode, 0)
        if linked is not None:
            self.assertEqual(self.run_octavo('config', 'set', 'zotero_linked', linked, cwd=root).returncode, 0)
        if write is not None:
            self.assertEqual(self.run_octavo('config', 'set', 'zotero_write', str(write).lower(), cwd=root).returncode, 0)
        r = self.run_octavo('bib', 'tidy', '--json', *extra, cwd=root)
        return r.returncode, json.loads(r.stdout.strip().splitlines()[-1])

    def record_path(self):
        return self.root / 'zotero-collections.json'

    def record(self):
        return json.loads(self.record_path().read_text(encoding='utf-8'))

    def test_collection_names_follow_the_main_manuscript(self):
        """Uncited collection name follows the first manuscript's language, not project lang."""
        root = self.d / 'en-proj'
        (root / 'docs/pp').mkdir(parents=True)
        (root / 'octavo.toml').write_text(
            'lang = "en"\nbib_file = "literature.bib"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        (root / 'literature.bib').write_text('', encoding='utf-8')
        (root / 'docs/pp/pp.md').write_text(
            '---\ntitle: 論文\nlang: ja\noutputs: [pdf]\n---\n\n# はじめに\n\n@kept\n',
            encoding='utf-8',
        )
        code, got = self.run_cli(cwd=root)
        self.assertEqual(code, 0, got)
        self.assertIn('Paper / 非引用文献', got['create'])

    def test_the_plan(self):
        code, got = self.run_cli()
        self.assertEqual(code, 0)
        self.assertEqual(got['main'], 'Paper')
        intro = 'Paper / 02 はじめに'
        self.assertEqual([(x['key'], x['from'], x['where'], x['to']) for x in got['add']],
                         [('wanted', 'Survey', 'linked', [intro])])
        self.assertEqual([(x['key'], x['to']) for x in got['sort']], [('kept', [intro])])
        self.assertEqual([(x['key'], x['to']) for x in got['uncited']],
                         [('kept2', ['Paper / 非引用文献']), ('stale', ['Paper / 非引用文献'])])
        self.assertNotIn('remove', got)
        self.assertEqual([x['key'] for x in got['unpinned']], ['loose'])
        self.assertEqual(got['not_found'], ['ghost', 'nowhere'])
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
        """A collection is fetched whole once; later runs only read library changes and deletions."""
        self.src.write_text('---\ntitle: T\n---\n\n# はじめに\n\n@kept @wanted\n', encoding='utf-8')
        code, first = self.run_cli()
        self.assertEqual(code, 0, first)
        self.assertEqual([x['key'] for x in first['add']], ['wanted'])
        self.assertIn(('/collections/S/items/top', None), self.reads)
        self.items['top'] = [it for it in self.items['top'] if it['key'] != 'E']
        g = self.item('G', 'newone', ['S'])
        g['version'] = g['data']['version'] = 9
        self.items['top'].append(g)
        self.deleted = ['E']
        self.reads.clear()
        self.src.write_text('---\ntitle: T\n---\n\n# はじめに\n\n@kept @wanted @newone\n', encoding='utf-8')
        code, second = self.run_cli(main=None, linked=None)
        self.assertEqual(code, 0, second)
        self.assertEqual(sorted(self.reads), [('/collections', None), ('/deleted', 7), ('/items/top', 7)])
        self.assertEqual([x['key'] for x in second['add']], ['newone'])
        self.assertEqual(second['not_found'], ['wanted'])

    def test_priorwork_marks_are_found_by_doi_and_near_keys_suggested(self):
        """@PRIORWORK:<DOI> matches by DOI in linked collections; near keys are suggested."""
        self.src.write_text(self.src.read_text(encoding='utf-8').replace(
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
        code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 0, got)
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
        self.assertIn(('E', 7, {'collections': ['S', intro]}), self.patches)
        self.assertIn(('A', 7, {'collections': [intro]}), self.patches)
        self.assertIn(('B', 7, {'collections': ['S', uncited]}), self.patches)
        self.assertIn(('D', 7, {'collections': ['MS', uncited]}), self.patches)
        self.assertTrue(all(set(d) == {'collections'} for _, _, d in self.patches))
        self.assertEqual(self.record()['made'], {'N1': 'Paper / 02 はじめに', 'N2': 'Paper / 非引用文献'})
        self.assertEqual(got['created'], ['Paper / 02 はじめに', 'Paper / 非引用文献'])

    def test_an_entry_cited_in_two_sections_goes_in_both(self):
        self.src.write_text(self.src.read_text(encoding='utf-8').replace(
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
        """Empty collections are deleted only when Octavo created them and no --keys filter is given."""
        self.cols += [{'key': 'OLD', 'version': 3, 'data': {'name': '02 前の題', 'parentCollection': 'M'}},
                      {'key': 'MINE', 'version': 4, 'data': {'name': '自分の', 'parentCollection': 'M'}}]
        self.items['OLD'] = [self.item('A', 'kept', ['OLD'])]
        self.items['M'] = [self.items['OLD'][0]]
        self.items['MS'] = []
        self.items['top'] = [self.items['OLD'][0], *self.items['S']]
        self.record_path().write_text(json.dumps({'made': {'OLD': 'Paper / 02 前の題', 'GONE': 'Paper / x'}}), encoding='utf-8')
        code, got = self.run_cli()
        self.assertEqual(got['delete'], ['Paper / 02 前の題'])
        code, got = self.run_cli('--apply', '--keys', 'kept', write=True)
        self.assertEqual(self.removed, [])
        self.patches.clear(), self.created.clear()
        code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 0, got)
        self.assertEqual(self.removed, [('OLD', 3)])
        self.assertEqual(got['deleted'], ['Paper / 02 前の題'])
        self.assertNotIn('OLD', self.record()['made'])
        self.assertNotIn('GONE', self.record()['made'])

    def test_a_renumbered_section_is_renamed_not_made_again(self):
        """A renumbered section created by Octavo is renamed in place rather than recreated."""
        _, got = self.run_cli()
        want = [c for c in got['create'] if 'はじめに' in c][0].split(' / ')[-1]
        self.cols += [{'key': 'OLD', 'version': 3, 'data': {'name': '09 はじめに', 'parentCollection': 'M'}}]
        self.items['OLD'] = [self.item('A', 'kept', ['OLD'])]
        self.items['M'] = [self.items['OLD'][0]]
        self.items['MS'] = []
        self.items['top'] = [self.items['OLD'][0], *self.items['S']]
        shutil.rmtree(self.d / 'cache', ignore_errors=True)
        self.record_path().write_text(json.dumps({'made': {'OLD': 'Paper / 09 はじめに'}}), encoding='utf-8')
        code, got = self.run_cli()
        self.assertEqual(got['rename'], [{'from': 'Paper / 09 はじめに', 'to': f'Paper / {want}'}])
        self.assertNotIn(f'Paper / {want}', got['create'])
        self.assertEqual(got['delete'], [])
        code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 0, got)
        self.assertEqual(self.renamed, [('OLD', 3, want)])
        self.assertEqual(self.record()['made']['OLD'], f'Paper / {want}')
        self.assertNotIn(('A', 7, {'collections': ['OLD']}), self.patches)

    def test_apply_only_the_keys_given(self):
        code, got = self.run_cli('--apply', '--keys', 'wanted', write=True)
        self.assertEqual(got['done'], ['wanted'])
        self.assertEqual([p[0] for p in self.patches], ['E'])
        self.assertEqual(self.created, [('02 はじめに', 'M')])

    def test_a_read_only_key_stops_at_once(self):
        self.refuse_write = True
        code, got = self.run_cli('--apply', write=True)
        self.assertEqual(code, 1)
        self.assertEqual((got['done'], len(got['failed']), len(self.created), self.patches), ([], 1, 1, []))
        self.assertIn('write', got['failed'][0]['why'].lower())

    def test_checkbib_points_at_tidy_for_a_missing_key(self):
        (self.root / 'literature.bib').write_text('@article{kept,\n author={A, B}, title={T}, year={2020}}\n',
                                                  encoding='utf-8')
        r1 = self.run_octavo('checkbib')
        self.assertNotIn('bib tidy', r1.stdout)
        self.assertEqual(self.run_octavo('config', 'set', 'zotero_collection', 'Paper').returncode, 0)
        r2 = self.run_octavo('checkbib')
        self.assertIn('bib tidy', r2.stdout)

    def test_no_main_collection(self):
        code, got = self.run_cli(main=None, linked='Survey')
        self.assertEqual(code, 1)
        self.assertFalse(got['ok'])
        self.assertIn('zotero_collection', got['error'])


class PriorworkHandoff(unittest.TestCase):
    """Priorwork inbox (literature/priorwork/) contract with tests/handoff*.json and tests/request.json."""

    TEXT = ('# Previous research\n\n@card1994 found no fall, unlike @PRIORWORK:10.1/neum [p. 5] '
            'and [@{PRIORWORK:10.1002/(sici)1099}].\n')

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'docs' / 'mypaper').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "ja"\nbib_file = "literature/literature.bib"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        (self.root / 'docs' / 'mypaper' / 'mypaper.md').write_text(
            '---\ntitle: P\noutputs: [pdf]\n---\n\n# はじめに {#sec-intro}\n\nText.\n', encoding='utf-8'
        )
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

    def run_octavo(self, *args, env=None) -> subprocess.CompletedProcess:
        u = self.d / 'u'
        u.mkdir(exist_ok=True)
        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('OCTAVO_', 'XDG_', 'ZOTERO_'))
        }
        e.update(
            HOME=str(u),
            USERPROFILE=str(u),
            XDG_CONFIG_HOME=str(self.d / 'conf'),
            XDG_CACHE_HOME=str(self.d / 'cache'),
            REFOLIO_CONFIG=str(self.d / 'shared' / 'env'),
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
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

    def put_cards(self):
        cards = (ROOT / 'tests' / 'handoff-cards.json').read_text(encoding='utf-8')
        self.assertEqual(json.loads(cards)['format'], 'priorwork-cards')
        (self.inbox / self.manifest['cards']).write_text(cards, encoding='utf-8')

    def test_the_inbox_is_not_a_manuscript(self):
        (self.inbox / 'notes.md').write_text('# x\n', encoding='utf-8')
        r = self.run_octavo('documents', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        srcs = [d['src'] for d in json.loads(r.stdout)['documents']]
        self.assertFalse(any('literature' in s for s in srcs), srcs)
        r_pw = self.run_octavo('priorwork', 'list', '--json')
        self.assertEqual(r_pw.returncode, 0, r_pw.stderr)
        self.assertEqual(Path(json.loads(r_pw.stdout)['inbox']).resolve(), self.inbox.resolve())

    def test_reading_the_manifest(self):
        (row,) = json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys']
        self.assertEqual((row['survey'], row['kind'], row['lang']), ('20261028_mw', 'draft', 'en'))
        self.assertEqual((row['marks'], row['resolvable'], row['edited']), (2, 0, False))
        self.assertEqual((row['citations'], row['not_in_bib']), (2, 1))
        self.assertEqual((row['collection'], row['collection_in']), ('Minimum wages / Survey', None))
        self.assertEqual(row['warnings'], [])
        # Manual edits are detected via sha256.
        (self.inbox / '20261028_mw.md').write_text(self.TEXT + 'more\n', encoding='utf-8')
        self.assertTrue(json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys'][0]['edited'])

    def test_a_newer_version_is_read_with_a_warning(self):
        m = dict(self.manifest, version=2, extra='new')
        (self.inbox / '20261028_mw.json').write_text(json.dumps(m), encoding='utf-8')
        (row,) = json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys']
        self.assertEqual(row['survey'], '20261028_mw')
        self.assertTrue(row['warnings'])

    def test_resolve_by_doi_and_still_not_edited(self):
        with open(self.root / 'literature' / 'literature.bib', 'a', encoding='utf-8') as fh:
            fh.write('\n@article{neumark2007,\n title={MW}, doi={10.1/NEUM}, year={2007}}\n')
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8') + '\nAs [@PRIORWORK:10.1/neum] shows.\n', encoding='utf-8')
        dry = json.loads(self.run_octavo('priorwork', 'resolve', '--dry-run', '--json').stdout)
        self.assertEqual(dry['replaced'], 2)
        r = self.run_octavo('priorwork', 'resolve')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('[@neumark2007]', src.read_text(encoding='utf-8'))
        text = (self.inbox / '20261028_mw.md').read_text(encoding='utf-8')
        self.assertIn('unlike @neumark2007 [p. 5]', text)
        self.assertIn('@{PRIORWORK:10.1002/(sici)1099}', text)  # missing DOI stays untouched
        (row,) = json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys']
        self.assertFalse(row['edited'])  # resolving does not count as a manual edit
        self.assertEqual(row['marks'], 1)

    def test_link_adds_the_collection_to_zotero_linked(self):
        r = self.run_octavo('priorwork', 'link', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['added'], ['Minimum wages / Survey'])
        cfg = {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--json').stdout)['settings']}
        self.assertEqual(cfg['zotero_linked'], 'Minimum wages / Survey')
        r2 = self.run_octavo('priorwork', 'link', '--json')
        self.assertEqual(json.loads(r2.stdout)['added'], [])

    def test_the_sidebar_reads_only_fields_the_cli_writes(self):
        ts = (ROOT / 'vscode-extension' / 'src' / 'sidebar.ts').read_text(encoding='utf-8')
        body = re.search(r'export interface Survey \{(.*?)\n\}', ts, re.S).group(1)
        fields = set(re.findall(r'(\w+)\??:', body))
        (row,) = json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys']
        self.assertLessEqual(fields, set(row), fields - set(row))

    def test_cards_by_key_and_after_resolve_by_doi(self):
        self.put_cards()
        got = json.loads(self.run_octavo('priorwork', 'cards').stdout)['cards']
        self.assertEqual(got['card1994'][0]['evidence'], 'fulltext')
        self.assertEqual(got['card1994'][0]['fields']['findings'], 'No fall in employment (p. 792)')
        self.assertEqual(got['PRIORWORK:10.1/neum'][0]['label'], 'Neumark & Wascher (2007)')
        with open(self.root / 'literature' / 'literature.bib', 'a', encoding='utf-8') as fh:
            fh.write('\n@article{neumark2007,\n title={MW}, doi={10.1/NEUM}, year={2007}}\n')
        got2 = json.loads(self.run_octavo('priorwork', 'cards').stdout)['cards']
        self.assertEqual(got2['neumark2007'][0]['survey'], '20261028_mw')  # also indexed by resolved key
        (row,) = json.loads(self.run_octavo('priorwork', 'list', '--json').stdout)['surveys']
        self.assertTrue(row['cards'].endswith('20261028_mw.cards.json'))

    def test_checkbib_notes_papers_not_read_in_full(self):
        self.put_cards()
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}\n', '# はじめに {#sec-intro}\n\nAs @card1994 and @PRIORWORK:10.1/neum.\n'),
            encoding='utf-8')
        got = json.loads(self.run_octavo('checkbib', '--json').stdout)
        self.assertEqual(got['unchecked'], [['PRIORWORK:10.1/neum', 'abstract', '20261028_mw']])

    def test_a_request_goes_to_the_workspace_and_its_answer_comes_back(self):
        ws = self.d / 'pw'
        (ws / '.priorwork').mkdir(parents=True)
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        r = self.run_octavo('priorwork', 'ask', '--workspace', str(ws),
                            '--kind', 'start', '--text', 'Read it.', '--manuscript', str(src), '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        path = Path(json.loads(r.stdout)['path'])
        mine = json.loads(path.read_text(encoding='utf-8'))
        fixture = json.loads((ROOT / 'tests' / 'request.json').read_text(encoding='utf-8'))
        self.assertEqual(set(mine), set(fixture))  # priorwork-request version 1 schema
        self.assertEqual((mine['status'], mine['from'], mine['kind']), ('open', 'octavo', 'start'))
        self.assertEqual(mine['id'], path.stem)
        # Priorwork writes back the outcome; requests for other projects are filtered out.
        mine.update(status='done', survey='20261028_mw', done_at='2026-10-28T13:00:00')
        path.write_text(json.dumps(mine), encoding='utf-8')
        other = dict(fixture, project='/elsewhere')
        (path.parent / 'x.json').write_text(json.dumps(other), encoding='utf-8')
        r_req = self.run_octavo('priorwork', 'requests', '--workspace', str(ws), '--json')
        self.assertEqual(r_req.returncode, 0, r_req.stderr)
        (got,) = json.loads(r_req.stdout)['requests']
        self.assertEqual((got['status'], got['survey']), ('done', '20261028_mw'))
        self.assertNotEqual(self.run_octavo('priorwork', 'requests', '--workspace', str(self.d), '--json').returncode, 0)

    def test_the_extension_reads_only_fields_the_cli_writes(self):
        def fields(ts_file, name):
            ts = (ROOT / 'vscode-extension' / 'src' / ts_file).read_text(encoding='utf-8')
            body = re.search(r'export interface ' + name + r' \{(.*?)\n\}', ts, re.S).group(1)
            return set(re.findall(r'(\w+)\??:', body))
        self.put_cards()
        card = json.loads(self.run_octavo('priorwork', 'cards').stdout)['cards']['card1994'][0]
        self.assertLessEqual(fields('cards.ts', 'Card'), set(card))
        ws = self.d / 'pw'
        (ws / '.priorwork').mkdir(parents=True)
        self.assertEqual(self.run_octavo('priorwork', 'ask', '--workspace', str(ws),
                                         '--kind', 'other', '--text', 'x', '--json').returncode, 0)
        (q,) = json.loads(self.run_octavo('priorwork', 'requests', '--workspace', str(ws), '--json').stdout)['requests']
        self.assertLessEqual(fields('sidebar.ts', 'PriorworkRequest'), set(q))

    def test_checkbib_tells_priorwork_marks_apart(self):
        src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        src.write_text(src.read_text(encoding='utf-8').replace(
            '# はじめに {#sec-intro}\n',
            '# はじめに {#sec-intro}\n\nSee @PRIORWORK:10.1/neum, [@{PRIORWORK:10.1002/(sici)1099}] and @nokey.\n'),
            encoding='utf-8')
        got = json.loads(self.run_octavo('checkbib', '--json').stdout)
        self.assertEqual(sorted(got['priorwork']), ['PRIORWORK:10.1/neum', 'PRIORWORK:10.1002/(sici)1099'])
        self.assertIn('nokey', got['missing'])
        r_text = self.run_octavo('checkbib')
        self.assertIn('octavo priorwork resolve', r_text.stdout)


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
                   'OCTAVO_TEST_ZOTERO_WEB': f'{web}/web', 'OCTAVO_TEST_ZOTERO_LOCAL': f'{web}/local'}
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


class PriorworkConnection(unittest.TestCase):
    def test_the_json_says_which_collections_connect_the_project(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        p = d / 'p'
        p.mkdir()
        (p / 'octavo.toml').write_text(
            'lang = "en"\nzotero_collection = "Main"\nzotero_linked = ["A", "B"]\n',
            encoding='utf-8',
        )
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   HOME=str(d), USERPROFILE=str(d), REFOLIO_CONFIG=str(d / 'env'),
                   ZOTERO_API_KEY='', ZOTERO_USER_ID='')
        r = subprocess.run([str(rust_octavo()), 'priorwork', '--json'], cwd=p,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)['connection']
        self.assertEqual(got['main'], ['Main'])
        self.assertEqual(got['linked'], ['A', 'B'])
        self.assertFalse(got['zotero_key'])
        self.assertFalse(got['inbox_exists'])
