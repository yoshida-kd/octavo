# -*- coding: utf-8 -*-
"""octavo check, lint and values, and small commands."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

import twin
from suite.common import ded, newer_argparse, ROOT, rust_octavo, RustMoved


class Values(unittest.TestCase):
    """Values from analysis substituted into {{...}} placeholders."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        (self.d / 'assets' / 'values').mkdir(parents=True)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, text: str, *args, values_obj=None) -> subprocess.CompletedProcess:
        (self.d / 'draft.md').write_text(text, encoding='utf-8')
        if values_obj is not None:
            (self.d / 'assets' / 'values' / 'a.json').write_text(
                json.dumps(values_obj, ensure_ascii=False), encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_missing_value_is_left_in_place_and_reported(self):
        r = self.run_octavo('{{n_obs}} と {{nope}}\n', 'build', '--to', 'pdf',
                            '--no-analysis', '--no-citations', '--offline', '--json',
                            values_obj={'n_obs': 12})
        self.assertEqual(r.returncode, 0, r.stderr)
        report = json.loads(r.stdout)['results'][0]['report']
        body = (self.d / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
        self.assertIn('12 と {{nope}}', body)
        self.assertTrue(any('nope' in line and '[warning]' in line for line in report), report)
        r_val = self.run_octavo('{{n_obs}} と {{nope}}\n', 'values', '--json')
        self.assertEqual(r_val.returncode, 1)
        self.assertEqual(json.loads(r_val.stdout)['missing'], ['nope'])

    def test_referenced_collects_names(self):
        r = self.run_octavo('{{a}} と {{b:.2f}} と {{a}}\n', 'values', '--json',
                            values_obj={'a': 1, 'b': 2.0})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(set(json.loads(r.stdout)['referenced']), {'a', 'b'})

    def test_referenced_ignores_code(self):
        r = self.run_octavo('`{{a}}` と {{b}}\n', 'values', '--json', values_obj={'b': 2})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(set(json.loads(r.stdout)['referenced']), {'b'})

    def test_missing_inside_code_is_not_reported(self):
        r = self.run_octavo('`{{nope}}`\n', 'values', '--json', values_obj={})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['missing'], [])
        r_build = self.run_octavo('`{{nope}}`\n', 'build', '--to', 'pdf',
                                  '--no-analysis', '--no-citations', '--offline', '--json')
        report = json.loads(r_build.stdout)['results'][0]['report']
        self.assertFalse(any('nope' in line for line in report), report)


class ValuesInPreprocess(unittest.TestCase):
    """Values are substituted into both body and abstract during build."""

    def test_body_and_abstract_both_get_values(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'assets' / 'values').mkdir(parents=True)
        (d / 'assets' / 'values' / 'a.json').write_text(
            '{"n_obs": 1523, "coef": 0.342}', encoding='utf-8')
        (d / 'draft.md').write_text(ded("""
            ---
            title: 題
            ---

            ## 要旨

            標本 {{n_obs}} 件の分析。

            ## 1. はじめに

            係数は {{coef}}（{{coef:.1f}}）だった。
            """), encoding='utf-8')
        (d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'build', 'paper', '--to', 'typst',
                            '--no-analysis', '--no-citations', '--offline', '--json'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        out_dir = Path(res['outputs'][0]).parent
        body = (out_dir / 'body.typ').read_text(encoding='utf-8')
        abstract = (out_dir / 'abstract.typ').read_text(encoding='utf-8')
        self.assertIn('係数は 0.342（0.3）だった', body)
        self.assertIn('標本 1,523 件', abstract)
        self.assertNotIn('{{', body)
        self.assertTrue(any(line.startswith('[values]') for line in res['report']), res['report'])


class Lint(unittest.TestCase):
    """Detect hand-typed numbers that look like analysis results."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def lint(self, text: str, extra_toml: str = '', appendix: str | None = None) -> subprocess.CompletedProcess:
        (self.d / 'draft.md').write_text(text, encoding='utf-8')
        if appendix is not None:
            (self.d / 'appendix.md').write_text(appendix, encoding='utf-8')
            extra_toml += 'appendix = "appendix.md"\n'
        (self.d / 'octavo.toml').write_text('lang = "ja"\n' + extra_toml, encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), 'lint'], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_conventional_constants_pass(self):
        r = self.lint('有意水準 0.05、臨界値 1.96 を用いる。\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('found nothing', r.stdout)

    def test_accepted_from_config_passes(self):
        r_plain = self.lint('理論値は 2.25 である。\n')
        self.assertEqual(r_plain.returncode, 1)
        self.assertIn('2.25', r_plain.stdout)
        r_acc = self.lint('理論値は 2.25 である。\n', extra_toml='lint_accepted = ["2.25"]\n')
        self.assertEqual(r_acc.returncode, 0, r_acc.stdout + r_acc.stderr)

    def test_collect_walks_appendix_too(self):
        r = self.lint('本文 0.342\n', appendix='付録 0.811\n')
        self.assertEqual(r.returncode, 1)
        self.assertIn('draft.md', r.stdout)
        self.assertIn('0.342', r.stdout)
        self.assertIn('appendix.md', r.stdout)
        self.assertIn('0.811', r.stdout)


class ValuesDiff(unittest.TestCase):
    """Compare manuscript numbers after re-estimation or against a git tag."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'assets' / 'values').mkdir(parents=True)
        (self.d / 'analysis').mkdir()
        (self.d / 'analysis' / 'a.qmd').write_text('---\ntitle: a\n---\n', encoding='utf-8')
        (self.d / 'octavo.toml').write_text(
            'lang = "ja"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        self.bin = self.d / 'bin'
        self.bin.mkdir()
        if os.name == 'nt':
            (self.bin / 'quarto.cmd').write_text('@exit /b 0\r\n', encoding='utf-8')
        else:
            q = self.bin / 'quarto'
            q.write_text('#!/bin/sh\nexit 0\n', encoding='utf-8')
            q.chmod(0o755)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, with_quarto: bool = False) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        if with_quarto:
            env['PATH'] = f'{self.bin}{os.pathsep}{env.get("PATH", "")}'
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def write(self, obj: dict) -> None:
        (self.d / 'assets' / 'values' / 'a.json').write_text(
            json.dumps(obj), encoding='utf-8')

    def snapshot(self) -> None:
        r = self.run_octavo('analysis', 'run', '--force', with_quarto=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_no_snapshot_yet(self):
        r = self.run_octavo('values', '--diff')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('nothing to compare with', r.stdout)

    def test_changed_added_removed(self):
        self.write({'n_obs': 1523, 'coef': 0.342, 'old': 1.0})
        self.snapshot()
        self.write({'n_obs': 1608, 'coef': 0.342, 'new': 2.0})
        r = self.run_octavo('values', '--diff')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('compared with', r.stdout)
        self.assertRegex(r.stdout, r'n_obs\s+1,523\s+->\s+1,608')
        self.assertIn('added 1:', r.stdout)
        self.assertIn('  new\n', r.stdout)
        self.assertIn('gone 1:', r.stdout)
        self.assertIn('  old\n', r.stdout)
        self.assertNotIn('coef', r.stdout)

    def test_change_below_the_printed_precision_is_not_a_change(self):
        """Values that still format as 0.342 are not reported as changed."""
        self.write({'coef': 0.34219})
        self.snapshot()
        self.write({'coef': 0.34211})
        r = self.run_octavo('values', '--diff')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('none of the numbers the text prints have changed', r.stdout)

    def test_diff_against_a_git_tag(self):
        """Compare current values against a submitted git tag."""
        if not shutil.which('git'):
            self.skipTest('git is required')

        def git(*args):
            subprocess.run(['git', *args], cwd=self.d, capture_output=True, check=True)

        self.write({'n_obs': 1523, 'coef': 0.342, 'dropped': 1.0})
        git('init', '-q')
        git('config', 'user.email', 'a@b')
        git('config', 'user.name', 't')
        git('add', '-A')
        git('commit', '-qm', 'v1')
        git('tag', 'v1-submitted')
        self.write({'n_obs': 1608, 'coef': 0.342, 'added': 2.0})

        r = self.run_octavo('values', '--diff', 'v1-submitted')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('compared with git v1-submitted', r.stdout)
        self.assertRegex(r.stdout, r'n_obs\s+1,523\s+->\s+1,608')
        self.assertIn('added 1:', r.stdout)
        self.assertIn('  added\n', r.stdout)
        self.assertIn('gone 1:', r.stdout)
        self.assertIn('  dropped\n', r.stdout)

    def test_unknown_git_ref_is_reported_not_raised_silently(self):
        if not shutil.which('git'):
            self.skipTest('git is required')
        subprocess.run(['git', 'init', '-q'], cwd=self.d, capture_output=True, check=True)
        r = self.run_octavo('values', '--diff', 'no-such-tag')
        self.assertEqual(r.returncode, 1)
        self.assertIn('cannot compare with git', r.stderr)
        self.assertIn('no-such-tag', r.stderr)

    def test_snapshot_is_not_read_as_a_values_file(self):
        self.write({'n_obs': 1})
        self.snapshot()
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertEqual(set(data['values']), {'n_obs'})
        self.assertEqual(data['warnings'], [])


class Audit(unittest.TestCase):
    """Checks combined by octavo check."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        r = subprocess.run([str(rust_octavo()), 'init', str(self.d / 'p'), '--example'],
                           cwd=self.d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.root = self.d / 'p'
        self.paper = self.root / 'docs' / 'example-paper' / 'example-paper.md'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def items(self) -> dict:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'check', '--json'], cwd=self.root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return {i['label']: i for i in json.loads(r.stdout)['items']}

    def test_a_fresh_project_is_fatal_only_for_the_placeholder_values(self):
        bad = [label for label, i in self.items().items() if not i['ok'] and i['fatal']]
        self.assertEqual(bad, ['placeholder values'])

    def test_real_values_clear_the_placeholder_item(self):
        (self.root / 'assets' / 'values' / 'analysis.json').write_text(
            '{"_generated": "2026-09-18 10:00:00", "n_obs": 1523, '
            '"coef_x": 0.342, "p_x": "< .001"}', encoding='utf-8')
        got = self.items()
        self.assertTrue(got['placeholder values']['ok'])
        self.assertEqual([label for label, i in got.items() if not i['ok'] and i['fatal']], [])

    def test_template_leftovers_are_a_warning(self):
        item = self.items()['template leftovers']
        self.assertFalse(item['ok'])
        self.assertFalse(item['fatal'])
        self.assertTrue(any('example-paper.md' in l for l in item['lines']))
        self.paper.write_text('\n'.join(l for l in self.paper.read_text(encoding='utf-8')
                                        .splitlines() if 'octavo:example' not in l),
                              encoding='utf-8')
        left = self.items()['template leftovers']['lines']
        self.assertFalse(any('example-paper.md' in l for l in left))

    def test_a_mark_named_in_prose_is_not_a_mark(self):
        self.paper.write_text('Blocks marked `octavo:example` are examples.\n', encoding='utf-8')
        left = self.items()['template leftovers']['lines']
        self.assertFalse(any('example-paper.md' in l for l in left))

    def test_placeholder_figures_are_a_warning(self):
        item = self.items()['placeholder figures and tables']
        self.assertFalse(item['ok'])
        self.assertFalse(item['fatal'])
        self.assertIn('assets/figures/trend.png', item['lines'])
        self.assertIn('assets/tables/summary.typ', item['lines'])
        for ext in ('.png', '.pdf'):
            (self.root / 'assets' / 'figures' / f'trend{ext}').write_bytes(b'real figure')
        after = self.items()['placeholder figures and tables']['lines']
        self.assertEqual([x for x in after if x.startswith('assets/figures/')], [])

    def test_missing_figure_is_fatal(self):
        (self.root / 'assets' / 'figures' / 'trend.pdf').unlink()
        item = self.items()['figure files']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])

    def test_missing_citation_key_is_fatal(self):
        self.paper.write_text(self.paper.read_text(encoding='utf-8').replace('@yamada2020', '@nosuch2020'),
                              encoding='utf-8')
        item = self.items()['citation keys']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])

    def test_unresolved_value_is_fatal(self):
        self.paper.write_text(self.paper.read_text(encoding='utf-8') + '\n{{nope}}\n', encoding='utf-8')
        item = self.items()['{{…}} in the text']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])

    def test_raw_numbers_are_a_warning_not_fatal(self):
        self.paper.write_text(self.paper.read_text(encoding='utf-8') + '\n係数は 0.342 だった。\n',
                              encoding='utf-8')
        item = self.items()['hand-typed numbers']
        self.assertFalse(item['ok'])
        self.assertFalse(item['fatal'])

    def test_a_missing_analysis_table_is_fatal(self):
        self.assertTrue(self.items()['table files']['ok'])
        (self.root / 'assets' / 'tables' / 'summary.typ').unlink()
        item = self.items()['table files']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])
        self.assertTrue(any(line.endswith('summary.typ') for line in item['lines']))

    def test_a_reference_to_no_label_is_fatal(self):
        self.assertTrue(self.items()['cross-references']['ok'])
        self.paper.write_text(self.paper.read_text(encoding='utf-8').replace('@fig-trend', '@fig-gone'),
                              encoding='utf-8')
        item = self.items()['cross-references']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])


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
        # as installed: in a clone the styles would go into its own csl/
        (d / 'lib' / 'octavo' / 'bin').mkdir(parents=True)
        shutil.copytree(ROOT / 'templates', d / 'lib' / 'octavo' / 'templates')
        exe = d / 'lib' / 'octavo' / 'bin' / self.exe.name
        shutil.copy2(self.exe, exe)
        toml = 'csl = "{}"\n\n[documents.docs]\nsrc = "docs/*/"\n'
        for lang in ('en', 'ja'):
            root = d / lang
            root.mkdir(parents=True)
            env = dict(os.environ, OCTAVO_LANG=lang, OCTAVO_TEST_CSL_SOURCES=' '.join(sources), HOME=str(root),
                       XDG_CACHE_HOME=str(root / 'cache'), XDG_CONFIG_HOME=str(root / 'config'))
            out = []
            for args in (['list'], ['get', 'apa7'], ['get', 'ieee.csl'], ['get', 'nature'], ['get', 'orphan'], ['get', 'page'],
                         ['get', 'round'], ['get', 'nothing'], ['list'], ['list', 'x'], *[
                             ['which', name] for name in ('apa', 'nature', 'chicago', 'own.csl', 'own', 'theirs', '')]):
                if args[0] == 'which':
                    (root / 'octavo.toml').write_text(toml.format(args.pop()), encoding='utf-8')
                    (root / 'csl').mkdir(exist_ok=True)
                    (root / 'own.csl').write_text(style('Own'), encoding='utf-8')
                    (root / 'csl' / 'theirs.csl').write_text('no title', encoding='utf-8')
                r = subprocess.run([str(exe), 'csl', *args], cwd=root, env=env, capture_output=True, text=True, encoding='utf-8')
                out.append((args, r.returncode, r.stdout.replace(str(root), '<root>'), r.stderr.replace(str(root), '<root>')))
            out += [(p.name, p.read_bytes()) for p in sorted((root / 'cache').rglob('*.csl'))]
            self.assertIn('HTTP Error 500', str(out))
            twin.check(self, out, [(at, '<styles>'), (d, '<d>')])
