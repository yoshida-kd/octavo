# -*- coding: utf-8 -*-
"""octavo ai."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

import twin
from suite.common import ROOT, rust_octavo, RustSubmitPlay
from suite.extension import PreviewContract
from suite.writing import RustRevise


class AITasks(unittest.TestCase):
    """octavo ai: send set tasks to an OpenAI-compatible endpoint and write answers beside manuscripts."""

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

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        import http.server
        import threading
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'docs' / 'pp').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8'
        )
        self.src = self.root / 'docs' / 'pp' / 'pp.md'
        self.src.write_text(
            '---\ntitle: Paper\noutputs: [pdf]\n---\n\n'
            '# Introduction {#sec-intro}\n\nIntro text.\n\n'
            '# Analysis {#sec-analysis}\n\nAnalysis text.\n',
            encoding='utf-8',
        )
        (self.root / 'docs' / 'pp' / 'appendix.md').write_text('# Appendix\n\nExtra.\n', encoding='utf-8')
        self.bin = self.d / 'empty-bin'
        self.bin.mkdir()
        self.seen = []
        seen = self.seen

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def reply(self, body):
                data = json.dumps(body).encode('utf-8')
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                self.reply({'data': [{'id': 'fake'}]})

            def do_POST(self):
                req = json.loads(self.rfile.read(int(self.headers['Content-Length'])).decode('utf-8'))
                seen.append((self.path, {k.lower(): v for k, v in self.headers.items()}, req))
                c = req['messages'][1]['content']
                self.reply({'choices': [{'message': {'content': 'image' if isinstance(c, list) else 'text'}}]})

        self.server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
        threading.Thread(target=self.server.serve_forever, kwargs={'poll_interval': 0.02}, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.url = f'http://127.0.0.1:{self.server.server_port}/v1'

    def run_octavo(self, *args, env=None, fake_refolio=None) -> subprocess.CompletedProcess:
        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('OCTAVO_', 'XDG_')) and not k.lower().endswith('_proxy')
        }
        home = self.d / 'home'
        home.mkdir(exist_ok=True)
        e.update(
            HOME=str(home),
            USERPROFILE=str(home),
            XDG_CONFIG_HOME=str(self.d / 'conf'),
            XDG_CACHE_HOME=str(self.d / 'cache'),
            REFOLIO_CONFIG=str(self.d / 'shared' / 'env'),
            OCTAVO_AI_URL=self.url,
            OCTAVO_AI_MODEL='fake',
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
            OCTAVO_DATSPIN_PLACES='off',
            PATH=str(self.bin),
        )
        if fake_refolio is not None:
            rbin = self.d / 'refolio-bin'
            rbin.mkdir(exist_ok=True)
            log = self.d / 'refolio.log'
            if os.name == 'nt':
                script = rbin / 'refolio.py'
                script.write_text(self.FAKE_REFOLIO, encoding='utf-8')
                (rbin / 'refolio.cmd').write_text(f'@"{sys.executable}" "{script}" %*\r\n', encoding='utf-8')
            else:
                shebang = (f'#!{sys.executable}\n'
                           if ' ' not in sys.executable and len(sys.executable) < 100
                           else '#!/usr/bin/env python3\n')
                exe = rbin / 'refolio'
                exe.write_text(shebang + self.FAKE_REFOLIO, encoding='utf-8')
                exe.chmod(0o755)
            e['PATH'] = f'{rbin}{os.pathsep}{e["PATH"]}'
            e['FAKE_LOG'] = str(log)
            e['FAKE_MODE'] = fake_refolio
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

    def test_proofreading_and_revising_take_the_writing_rules(self):
        rules = self.root / 'notes/writing/mine/rules/style.md'
        rules.parent.mkdir(parents=True)
        rules.write_text('## Short\nRule: Keep it short.\nFlag: xyz\n\n## Whole\nScope: document\n'
                         'Stage: revise\nRule: The conclusion answers the question.\n', encoding='utf-8')
        r = self.run_octavo('ai', 'run', 'proofread', str(self.src))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        sent = self.seen[-1][2]['messages'][1]['content']
        self.assertTrue(sent.startswith('# Rules to check'))
        self.assertIn('<!-- rule: mine/style#short -->', sent)
        self.assertNotIn('Flag:', sent)
        self.assertIn('The conclusion answers', sent)
        n = len(self.seen)
        r2 = self.run_octavo('ai', 'run', 'revise', str(self.src), '--json')
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertEqual(len(self.seen) - n, 2)  # sentence/paragraph pass, then whole-document pass
        out_path = Path(json.loads(r2.stdout)['output'])
        self.assertEqual(out_path.read_text(encoding='utf-8').count('=== pass '), 2)
        self.assertNotIn('Keep it short', self.seen[-1][2]['messages'][1]['content'])

    def test_the_bundled_tasks_and_one_added_by_the_project(self):
        r = self.run_octavo('ai', 'list', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        tasks = {x['name']: x for x in json.loads(r.stdout)['tasks']}
        self.assertLessEqual({'proofread', 'summarize', 'ocr'}, set(tasks))
        (self.root / 'templates/ai').mkdir(parents=True)
        (self.root / 'templates/ai/tone.md').write_text(
            '---\ntitle: Tone\ninput: [text]\noutput: notes/ai/{name}.tone.md\n---\nCheck the tone.\n',
            encoding='utf-8',
        )
        r2 = self.run_octavo('ai', 'list', '--json')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        got = {x['name']: x for x in json.loads(r2.stdout)['tasks']}['tone']
        self.assertEqual((got['title'], got['inputs'], got['layer']), ('Tone', ['text'], 'project'))
        r3 = self.run_octavo('ai', 'run', 'tone', str(self.src))
        self.assertEqual(r3.returncode, 0, r3.stderr)
        self.assertEqual(self.seen[-1][2]['messages'][0]['content'], 'Check the tone.')

    def test_a_section_is_sent_and_the_answer_written_beside_nothing_it_owns(self):
        before = self.src.read_text(encoding='utf-8')
        r = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--section', 'sec-intro', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out_path = Path(json.loads(r.stdout)['output']).resolve()
        self.assertEqual(out_path, (self.root / 'notes/ai/pp.sec-intro.proofread.md').resolve())
        text = out_path.read_text(encoding='utf-8')
        self.assertTrue(text.startswith('<!-- octavo ai: '))
        self.assertIn('text', text)
        path, headers, req = self.seen[-1]
        self.assertEqual(path, '/v1/chat/completions')
        self.assertEqual(req['model'], 'fake')
        self.assertIn('{#sec-intro}', req['messages'][1]['content'])
        self.assertNotIn('{#sec-analysis}', req['messages'][1]['content'])
        self.assertNotIn('authorization', headers)
        self.assertEqual(self.src.read_text(encoding='utf-8'), before)
        # Overwriting its own marked output succeeds without --force.
        r2 = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--section', 'sec-intro')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        r3 = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--section', 'sec-nowhere')
        self.assertNotEqual(r3.returncode, 0)

    def test_it_never_writes_over_a_manuscript_or_a_file_of_yours(self):
        r = self.run_octavo('ai', 'run', 'proofread', str(self.src),
                            '--out', str(self.root / 'docs/pp/appendix.md'))
        self.assertNotEqual(r.returncode, 0)
        mine = self.root / 'notes/ai/pp.proofread.md'
        mine.parent.mkdir(parents=True)
        mine.write_text('my own notes\n', encoding='utf-8')
        r2 = self.run_octavo('ai', 'run', 'proofread', str(self.src))
        self.assertNotEqual(r2.returncode, 0)
        self.assertEqual(mine.read_text(encoding='utf-8'), 'my own notes\n')
        r3 = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--force', '--json')
        self.assertEqual(r3.returncode, 0, r3.stdout + r3.stderr)
        self.assertEqual(Path(json.loads(r3.stdout)['output']).resolve(), mine.resolve())

    def test_lines_only(self):
        r = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--lines', '2-3')
        self.assertEqual(r.returncode, 0, r.stderr)
        want = '\n'.join(self.src.read_text(encoding='utf-8').split('\n')[1:3])
        self.assertEqual(self.seen[-1][2]['messages'][1]['content'], want)

    def test_an_image_goes_as_an_image_and_private_files_stay_on_this_machine(self):
        img = self.root / 'refs/private/scan.png'
        img.parent.mkdir(parents=True)
        img.write_bytes((ROOT / 'rust' / 'src' / 'placeholder_trend.png').read_bytes())
        r = self.run_octavo('ai', 'run', 'ocr', str(img), '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(Path(json.loads(r.stdout)['output']).resolve(), img.with_suffix('.md').resolve())
        content = self.seen[-1][2]['messages'][1]['content']
        self.assertTrue(content[0]['image_url']['url'].startswith('data:image/png;base64,'))
        # Private files are refused for a remote endpoint.
        r_far = self.run_octavo('ai', 'run', 'ocr', str(img), '--force',
                                env={'OCTAVO_AI_URL': 'http://far.invalid/v1'})
        self.assertNotEqual(r_far.returncode, 0)
        self.assertIn('refs/private', r_far.stdout + r_far.stderr)      # told why, not only that it did not get there
        # Task that does not accept images.
        r_bad = self.run_octavo('ai', 'run', 'proofread', str(img))
        self.assertNotEqual(r_bad.returncode, 0)

    def test_the_key_comes_only_from_the_environment(self):
        r = self.run_octavo('ai', 'run', 'proofread', str(self.src), '--force', env={'OCTAVO_AI_KEY': 'k-123'})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.seen[-1][1].get('authorization'), 'Bearer k-123')

    def test_check_and_the_cli(self):
        r = self.run_octavo('ai', 'check', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual((got['ok'], got['models'], got['local'], got['error']), (True, ['fake'], True, None))
        r_other = self.run_octavo('ai', 'check', '--json', env={'OCTAVO_AI_MODEL': 'other'})
        self.assertIn('other', json.loads(r_other.stdout)['error'])
        r_sum = self.run_octavo('ai', 'run', 'summarize', str(self.src), '--json')
        self.assertEqual(r_sum.returncode, 0, r_sum.stderr)
        got = json.loads(r_sum.stdout)
        self.assertTrue(got['ok'])
        self.assertEqual(Path(got['output']).name, 'pp.summary.md')
        r_list = self.run_octavo('ai', 'list', '--json')
        self.assertEqual(r_list.returncode, 0, r_list.stderr)
        listed = json.loads(r_list.stdout)
        self.assertIn('ocr', {x['name'] for x in listed['tasks']})
        ts = ROOT / 'vscode-extension/src/ai.ts'
        self.assertLessEqual(PreviewContract.fields(self, 'AITask', ts), set(listed['tasks'][0]))
        self.assertLessEqual(PreviewContract.fields(self, 'AIRunReport', ts), set(got))

    def test_no_ai_set(self):
        no_ai = {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''}
        self.assertNotEqual(self.run_octavo('ai', 'run', 'proofread', str(self.src), env=no_ai).returncode, 0)
        r = self.run_octavo('ai', 'check', '--json', env=no_ai)
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(json.loads(r.stdout)['ok'])

    def test_a_bad_address_in_the_config_is_refused(self):
        (self.root / 'octavo.toml').write_text(
            'ai_url = "localhost:11434"\nlang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8',
        )
        self.assertNotEqual(self.run_octavo('config', '--json').returncode, 0)

    @unittest.skipUnless(shutil.which('pdftoppm') and shutil.which('typst'), 'pdftoppm / typst not installed')
    def test_the_pages_of_a_pdf_go_one_by_one(self):
        pdf = self.d / 'two.pdf'
        typ = self.d / 'two.typ'
        typ.write_text('One\n#pagebreak()\nTwo\n', encoding='utf-8')
        subprocess.run(['typst', 'compile', str(typ), str(pdf)], check=True, capture_output=True)
        # Expose pdftoppm without letting any installed refolio intercept the PDF.
        pdftoppm = Path(shutil.which('pdftoppm'))
        if os.name == 'nt':
            (self.bin / 'pdftoppm.cmd').write_text(f'@"{pdftoppm}" %*\r\n', encoding='utf-8')
        else:
            (self.bin / 'pdftoppm').symlink_to(pdftoppm)
        out = self.d / 'two.md'
        r = self.run_octavo('ai', 'run', 'ocr', str(pdf), '--out', str(out))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        text = out.read_text(encoding='utf-8')
        self.assertIn('=== page 1 ===', text)
        self.assertIn('=== page 2 ===', text)

    def test_transcribing_a_pdf_goes_to_refolio_with_the_local_ai_octavo_chose(self):
        pdf = self.root / 'refs/scan.pdf'
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')
        out = self.d / 'scan.md'
        r = self.run_octavo('ai', 'run', 'ocr', str(pdf), '--out', str(out), fake_refolio='ok')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        args = [json.loads(x) for x in (self.d / 'refolio.log').read_text(encoding='utf-8').splitlines()][-1]
        self.assertEqual(args[0], 'text')
        self.assertEqual(Path(args[1]).resolve(), pdf.resolve())
        self.assertEqual(args[2:5], ['--json', '--engine', 'auto'])
        self.assertEqual(args[5:], ['--ai-url', self.url, '--ai-model', 'fake', '--ai-allow', '', 'timeout=600'])
        text = out.read_text(encoding='utf-8')
        self.assertIn('| refolio (layer 1, ndlocr 1) |', text.splitlines()[0])
        self.assertIn('=== page 1 ===\n\nFirst', text)
        self.assertIn('=== page 2 ===\n\nSecond', text)
        self.assertEqual(self.seen, [])

    def test_a_private_pdf_and_an_ai_elsewhere_use_ndlocr_only(self):
        priv = self.root / 'refs/private/scan.pdf'
        priv.parent.mkdir(parents=True, exist_ok=True)
        priv.write_bytes(b'%PDF-1.4 not really a pdf\n')
        r = self.run_octavo('ai', 'run', 'ocr', str(priv), fake_refolio='ok',
                            env={'OCTAVO_AI_URL': 'https://api.example.org/v1', 'OCTAVO_AI_MODEL': 'm'})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = self.d / 'refolio.log'
        calls = lambda: [json.loads(x) for x in log.read_text(encoding='utf-8').splitlines()]
        self.assertEqual(calls()[-1][3:], ['--engine', 'ndlocr', 'timeout='])
        # Without any configured AI, ocr still succeeds via refolio alone.
        pub = self.root / 'refs/scan.pdf'
        pub.write_bytes(b'%PDF-1.4 not really a pdf\n')
        r2 = self.run_octavo('ai', 'run', 'ocr', str(pub), '--force', fake_refolio='ok',
                             env={'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''})
        self.assertEqual(r2.returncode, 0, r2.stdout + r2.stderr)
        self.assertEqual(calls()[-1][3:], ['--engine', 'auto', 'timeout='])

    def test_a_scanned_pdf_is_read_by_refolio_before_a_summary(self):
        pdf = self.root / 'refs/scan.pdf'
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')
        r = self.run_octavo('ai', 'run', 'summarize', str(pdf), '--json', fake_refolio='ok')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        calls = [json.loads(x) for x in (self.d / 'refolio.log').read_text(encoding='utf-8').splitlines()]
        self.assertEqual(calls[-1][4], 'auto')
        self.assertIn('First', self.seen[-1][2]['messages'][1]['content'])
        out_path = Path(json.loads(r.stdout)['output'])
        self.assertIn('| fake |', out_path.read_text(encoding='utf-8').splitlines()[0])

    def test_without_refolio_or_with_an_old_one(self):
        pdf = self.root / 'refs/scan.pdf'
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')
        self.assertNotEqual(self.run_octavo('ai', 'run', 'summarize', str(pdf)).returncode, 0)
        r = self.run_octavo('ai', 'run', 'summarize', str(pdf), fake_refolio='old')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('0.1.6', r.stderr)

    DATSPIN = textwrap.dedent("""\
        import json, os, sys
        from pathlib import Path
        a = sys.argv[1:]
        with open(os.environ['FAKE_LOG'], 'a', encoding='utf-8') as fh:
            fh.write(json.dumps(a) + '\\n')
        if a[0] == 'pictures':
            pages = a[a.index('--pages') + 1].split(',') if '--pages' in a else ['1', '2', '3']
            for n in pages:
                Path(a[2], f'page-{int(n):04}.png').write_bytes(b'\\x89PNG ' + n.encode())
            print(json.dumps({'event': 'result', 'src': a[1], 'pages': len(pages), 'pictures': []}))
        elif os.environ.get('FAKE_MODE') == 'no-ocr' and a[a.index('--engine') + 1] != 'layer':
            print(json.dumps({'event': 'error', 'message': 'pages 2: no words', 'without_text': [2]}))
            sys.exit(1)
        else:
            read = os.environ.get('FAKE_MODE') != 'no-ocr'
            print(json.dumps({'event': 'progress', 'stage': 'ndlocr', 'done': 1, 'total': 1}))
            print(json.dumps({'event': 'result', 'src': a[1], 'pages': 3, 'engines': {'1': 'layer', '2': 'ndlocr' if read else 'layer', '3': 'layer'},
                              'out': None, 'text': '=== page 1 ===\\n\\nFirst\\n\\n=== page 2 ===\\n\\n' + ('Second' if read else '')
                              + '\\n\\n=== page 3 ===\\n\\nThird\\n'}))
        """)

    def datspin(self, *args, mode='ok', **env):
        """octavo with a stand-in for datspin-scan in the PATH: (what it did, what was asked of the tool)"""
        there, log = self.d / 'datspin-bin', self.d / 'datspin.log'
        there.mkdir(exist_ok=True)
        log.unlink(missing_ok=True)
        script = there / 'datspin.py'
        script.write_text(self.DATSPIN, encoding='utf-8')
        if os.name == 'nt':
            (there / 'datspin-scan.cmd').write_text(f'@"{sys.executable}" "{script}" %*\r\n', encoding='utf-8')
        else:
            exe = there / 'datspin-scan'
            exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{script}" "$@"\n', encoding='utf-8')
            exe.chmod(0o755)
        r = self.run_octavo(*args, env={'PATH': str(there), 'FAKE_LOG': str(log), 'FAKE_MODE': mode, **env})
        return r, [json.loads(x) for x in log.read_text(encoding='utf-8').splitlines()] if log.is_file() else []

    def a_scan(self, where='refs/scan.pdf'):
        pdf = self.root / where
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')
        return pdf

    def test_datspin_scan_reads_a_scan_by_itself(self):
        pdf, out = self.a_scan(), self.d / 'scan.md'
        for env in ({}, {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''}):
            r, calls = self.datspin('ai', 'run', 'ocr', str(pdf), '--out', str(out), '--force', **env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual([c[:1] + c[2:] for c in calls], [['text', '--json', '--engine', 'auto']])        # told of no AI
            text = out.read_text(encoding='utf-8')
            self.assertIn('| datspin-scan (layer 2, ndlocr 1) |', text.splitlines()[0])
            self.assertIn('=== page 2 ===\n\nSecond', text)
        self.assertEqual(self.seen, [])
        # before a summary, and a private file with the AI elsewhere
        r, _ = self.datspin('ai', 'run', 'summarize', str(pdf))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('Second', self.seen[-1][2]['messages'][1]['content'])
        r, calls = self.datspin('ai', 'run', 'ocr', str(self.a_scan('refs/private/scan.pdf')), OCTAVO_AI_URL='https://api.example.org/v1')
        self.assertEqual((r.returncode, len(calls)), (0, 1), r.stdout + r.stderr)

    def test_the_ai_reads_only_the_pages_without_words(self):
        """No OCR beside datspin-scan: this machine's AI is asked for those pages, and nothing goes elsewhere."""
        pdf, out = self.a_scan(), self.d / 'scan.md'
        r, calls = self.datspin('ai', 'run', 'ocr', str(pdf), '--out', str(out), mode='no-ocr')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual([c[0] for c in calls], ['text', 'text', 'pictures'])
        self.assertEqual(calls[2][-2:], ['--pages', '2'])
        self.assertEqual(len(self.seen), 1)
        text = out.read_text(encoding='utf-8')
        self.assertIn('| datspin-scan (layer 2), fake |', text.splitlines()[0])
        self.assertRegex(text, r'(?s)page 1 ===\n\nFirst\n\n=== page 2 ===\n\n\S.*\n\n=== page 3 ===\n\nThird')
        self.seen.clear()
        for args, env in (((pdf, 'ocr'), {'OCTAVO_AI_URL': '', 'OCTAVO_AI_MODEL': ''}), ((pdf, 'summarize'), {}),
                          ((self.a_scan('refs/private/scan.pdf'), 'ocr'), {'OCTAVO_AI_URL': 'https://api.example.org/v1'})):
            r, calls = self.datspin('ai', 'run', args[1], str(args[0]), '--force', mode='no-ocr', **env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn('Datspin PDF OCR', r.stderr)
            self.assertEqual((len(calls), self.seen), (1, []))

    def test_pages_as_pictures_without_poppler(self):
        r, calls = self.datspin('ai', 'run', 'ocr', str(self.a_scan()), OCTAVO_AI_URL='http://127.0.0.1:1/v1', OCTAVO_AI_MODEL='m', mode='no-ocr')
        self.assertNotEqual(r.returncode, 0)                                              # (no AI answers there)
        self.assertEqual([c[0] for c in calls], ['text', 'text', 'pictures'])

    def test_refolio_only_where_there_is_no_datspin_scan(self):
        r, calls = self.datspin('ai', 'run', 'ocr', str(self.a_scan()), '--dry-run')
        self.assertEqual((r.returncode, calls), (0, []))
        r, _ = self.datspin('doctor', '--json')
        self.assertIn('datspin-scan', json.loads(r.stdout)['shared']['scans'])
        r = self.run_octavo('doctor', '--json', fake_refolio='ok')
        self.assertIn('refolio', json.loads(r.stdout)['shared']['scans'])

    def test_an_error_from_refolio_is_reported(self):
        pdf = self.root / 'refs/scan.pdf'
        pdf.parent.mkdir(parents=True, exist_ok=True)
        pdf.write_bytes(b'%PDF-1.4 not really a pdf\n')
        out = self.d / 'x.md'
        r = self.run_octavo('ai', 'run', 'ocr', str(pdf), '--out', str(out), fake_refolio='error')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('no text layer', r.stderr)
        self.assertFalse(out.exists())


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
        self.HIDE = tuple((f'{at}:{self.server.server_port}', at + ':PORT') for at in ('127.0.0.1', 'localhost'))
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
        starts = [i for i, x in enumerate(self.seen) if x == 'start'] + [len(self.seen)]
        runs = [self.seen[a + 1:b] for a, b in zip(starts, starts[1:])]     
        self.sent = twin.check(self, runs[0], self.HIDE)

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

    def test_an_address_read_two_ways_is_refused(self):
        d = self.folder()
        self.project(d / 'p', {}, files=self.FILES)
        for more in ({'OCTAVO_AI_URL': 'http://localhost@ai.invalid/v1'}, {'OCTAVO_AI_KEY': 'a b'}):
            env = {**os.environ, **self.env, 'OCTAVO_LANG': 'en', **more}
            r = subprocess.run([str(self.exe), *self.run_('summarize', 'refs/private/s.md')], cwd=d / 'p', env=env,
                               capture_output=True, text=True, encoding='utf-8')
            self.assertEqual((r.returncode, r.stdout), (1, ''))
            self.assertIn('could not be done', r.stderr)
            self.assertNotIn('a b', r.stderr)
        self.assertEqual(self.seen, [])

    def test_through_a_proxy(self):
        import http.client
        import http.server
        import socket
        import threading
        port, through = self.server.server_port, []

        class P(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_CONNECT(self):                       # the Rust octavo asks for a way through
                through.append(self.path.split(':')[0])
                far = socket.create_connection(('127.0.0.1', port))
                self.send_response(200)
                self.end_headers()
                def pump(a, b):
                    try:
                        while data := a.recv(65536):
                            b.sendall(data)
                        b.shutdown(socket.SHUT_WR)
                    except OSError:
                        pass
                back = threading.Thread(target=pump, args=(far, self.connection), daemon=True)
                back.start()
                pump(self.connection, far)
                back.join(5)
                far.close()
                self.close_connection = True

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), P)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        proxy = f'http://127.0.0.1:{server.server_port}'
        away = {'OCTAVO_AI_URL': 'http://ai.invalid/v1', 'http_proxy': proxy, 'no_proxy': ''}
        runs = 1
        self.ask([self.run_('summarize', 'notes/a.md')], env=away)
        self.assertEqual((len(self.sent), through), (1, ['ai.invalid'] * runs))
        # an AI on this machine is reached directly, private files or not
        self.ask([self.run_('summarize', 'refs/private/s.md')], env={'http_proxy': 'http://127.0.0.1:1', 'no_proxy': ''})
        self.assertEqual((len(self.sent), len(through)), (1, runs))
        # and private files do not go through a proxy to another
        self.ask([self.run_('summarize', 'refs/private/s.md')], env=away)
        self.assertEqual((len(self.sent), len(through)), (0, runs))

    def test_a_proxy_it_cannot_use(self):
        d = self.folder()
        self.project(d / 'p', {}, files=self.FILES)
        env = {**os.environ, **self.env, 'OCTAVO_LANG': 'en', 'OCTAVO_AI_URL': 'http://ai.invalid/v1', 'no_proxy': '',
               'http_proxy': 'socks5://me:hush@127.0.0.1:1'}
        r = subprocess.run([str(self.exe), *self.run_('summarize', 'notes/a.md')], cwd=d / 'p', env=env,
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn('the proxy in http_proxy', r.stdout + r.stderr)
        self.assertNotIn('hush', r.stdout + r.stderr)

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
