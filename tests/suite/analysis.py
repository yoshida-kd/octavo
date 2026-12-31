# -*- coding: utf-8 -*-
"""The .qmd files, the R and Python helpers, environments."""
from __future__ import annotations

import ast
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from suite.common import HAVE_QUARTO, HAVE_R, HAVE_UV, ROOT, rust_octavo, RustPlay


class AnalysisHeader(unittest.TestCase):
    def test_the_qmd_header_takes_the_author_from_meta(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(d / '.xdg'))
        exe = str(rust_octavo())
        r = subprocess.run([exe, 'init', str(d / 'p'), '--lang', 'ja'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        cp = d / 'p' / 'octavo.toml'
        text = cp.read_text(encoding='utf-8').replace(
            'author = "著者名"\n', 'author = "著者名"\naffiliation = "所属"\nemail = "a@example.org"\n')
        cp.write_text(text, encoding='utf-8')
        r = subprocess.run([exe, 'new', 'analysis', 'model', '-c', str(cp)],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        qmd = (d / 'p' / 'analysis' / 'model.qmd').read_text(encoding='utf-8')
        self.assertIn('title: "model"', qmd)
        self.assertIn('  - name: "著者名"\n    affiliation: "所属"\n    email: "a@example.org"', qmd)
        self.assertIn('date-modified: today', qmd)
        self.assertIn('embed-resources: true', qmd)
        self.assertIn('lang: ja', qmd)
        self.assertNotIn('@@', qmd)


class RPackageCheckCli(unittest.TestCase):
    """`octavo analysis missing|install <qmd>`: used by the extension on open/save of a .qmd."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        self.bin = self.d / 'bin'
        self.bin.mkdir()
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        exe = str(rust_octavo())
        r = subprocess.run([exe, 'init', str(self.root), '--lang', 'en'],
                           cwd=self.d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = subprocess.run([exe, 'new', 'analysis', 'analysis', '-c', str(self.root / 'octavo.toml')],
                           cwd=self.d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        if os.name == 'nt':
            (self.bin / 'Rscript.cmd').write_text(
                '@echo off\r\n'
                'findstr /c:"OCTAVO-MISSING" "%~1" >nul && (echo OCTAVO-MISSING: quanteda.textplots & exit /b 0)\r\n'
                'echo OCTAVO-INSTALLED: x\r\n'
                'echo OCTAVO-FAILED:\r\n', encoding='utf-8')
        else:
            fake = self.bin / 'Rscript'
            fake.write_text(
                '#!/bin/sh\n'
                'if grep -q OCTAVO-MISSING "$1"; then\n'
                '  echo "OCTAVO-MISSING: quanteda.textplots"\n'
                'else\n'
                '  echo "OCTAVO-INSTALLED: x"\n'
                '  echo "OCTAVO-FAILED:"\n'
                'fi\n', encoding='utf-8')
            fake.chmod(0o755)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *args):
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   PATH=f'{self.bin}{os.pathsep}{os.environ["PATH"]}')
        r = subprocess.run([str(rust_octavo()), 'analysis', *args, '--json',
                            '-c', str(self.root / 'octavo.toml')],
                           cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)
        return r.returncode, json.loads(r.stdout.strip().splitlines()[-1])

    def test_missing_lists_what_the_qmd_uses(self):
        code, got = self.run_cli('missing', 'analysis/analysis.qmd')
        self.assertEqual((code, got['ok'], got['missing'], got['renv']),
                         (0, True, ['quanteda.textplots'], False))
        # Fields read by the VS Code extension (rpackages.ts).
        ts = (ROOT / 'vscode-extension' / 'src' / 'rpackages.ts').read_text(encoding='utf-8')
        for field in ('ok', 'renv', 'missing', 'installed', 'failed', 'error'):
            self.assertIn(f'{field}', ts)

    def test_install_needs_renv(self):
        code, got = self.run_cli('install', 'analysis/analysis.qmd')
        self.assertEqual(code, 1)
        self.assertIn('octavo env', got['error'])
        (self.root / 'renv').mkdir()
        (self.root / 'renv' / 'activate.R').write_text('', encoding='utf-8')
        code, got = self.run_cli('install', 'analysis/analysis.qmd')
        self.assertEqual((code, got['installed']), (0, ['x']))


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

    def test_a_build_that_stops_after_the_analysis_says_why(self):
        # a template that is not UTF-8: the Rust octavo finds that out only after the analysis ran
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'project'
        self.project(root, {'a.qmd': 'one', 'm.qmd': '---\ntitle: m\noctavo:\n  manual: true\n---\n'},
                     files={'docs/paper/paper.md': '---\ntitle: P\noutputs: [pdf]\n---\n\nx\n',
                            'templates/typst/crossref.typ': b'\xff'})
        (d / 'quarto').write_text(self.QUARTO, encoding='utf-8')
        (d / 'quarto').chmod(0o755)
        env = dict(os.environ, PATH=f'{d}{os.pathsep}{os.environ["PATH"]}', FAKE_LOG=str(d / 'log'),
                   OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(self.exe), 'build', '--json', '--force-analysis', '--offline'], cwd=root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual((r.returncode, r.stdout), (1, ''), r.stderr)
        self.assertIn('crossref.typ', r.stderr)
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


class AnalysisUnits(unittest.TestCase):
    """Registering .qmd units and checking staleness."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'analysis').mkdir()
        (self.d / 'data').mkdir()
        for n in ('one.qmd', 'two.qmd'):
            (self.d / 'analysis' / n).write_text('---\n---\n', encoding='utf-8')
        (self.d / 'data' / 'x.csv').write_text('a,b\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, extra_toml: str, *args, env: dict | None = None) -> subprocess.CompletedProcess:
        (self.d / 'octavo.toml').write_text('lang = "ja"\n' + extra_toml, encoding='utf-8')
        e = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        if env:
            e.update(env)
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=e)

    def test_glob_expands_to_every_qmd(self):
        r = self.run_octavo('analysis = ["analysis/*.qmd"]\n', 'analysis', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        units = json.loads(r.stdout)['units']
        self.assertEqual([Path(u['src']).name for u in units], ['one.qmd', 'two.qmd'])

    def test_dict_form_carries_deps(self):
        toml = '[[analysis]]\nsrc = "analysis/one.qmd"\ndeps = ["data/*.csv"]\n'
        r = self.run_octavo(toml, 'analysis', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        units = json.loads(r.stdout)['units']
        self.assertEqual(len(units), 1)
        self.assertEqual(units[0]['deps'], 1)

    def test_common_deps_apply_to_all(self):
        toml = 'analysis = ["analysis/*.qmd"]\nanalysis_deps = ["data/*.csv"]\n'
        r = self.run_octavo(toml, 'analysis', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        units = json.loads(r.stdout)['units']
        self.assertEqual(len(units), 2)
        self.assertTrue(all(u['deps'] == 1 for u in units))

    def test_bad_entry_exits(self):
        r = self.run_octavo('analysis = [123]\n', 'analysis', '--json')
        self.assertNotEqual(r.returncode, 0)

    def test_non_list_analysis_exits(self):
        r = self.run_octavo('analysis = "analysis/one.qmd"\n', 'analysis', '--json')
        self.assertNotEqual(r.returncode, 0)

    def test_stale_until_stamped_then_fresh(self):
        toml = 'analysis = ["analysis/one.qmd"]\n'
        r1 = self.run_octavo(toml, 'analysis', '--json')
        self.assertTrue(json.loads(r1.stdout)['units'][0]['stale'])
        r_mark = self.run_octavo(toml, 'analysis', 'mark-fresh', 'one')
        self.assertEqual(r_mark.returncode, 0, r_mark.stderr)
        r2 = self.run_octavo(toml, 'analysis', '--json')
        self.assertFalse(json.loads(r2.stdout)['units'][0]['stale'])

    def test_touching_a_dependency_makes_it_stale(self):
        toml = '[[analysis]]\nsrc = "analysis/one.qmd"\ndeps = ["data/*.csv"]\n'
        newest = max((self.d / 'analysis' / 'one.qmd').stat().st_mtime,
                     (self.d / 'data' / 'x.csv').stat().st_mtime)
        (self.d / 'assets' / 'values').mkdir(parents=True)
        (self.d / 'assets' / 'values' / '.analysis-stamp.json').write_text(
            json.dumps({'analysis/one.qmd': {'newest': newest}}), encoding='utf-8')
        r1 = self.run_octavo(toml, 'analysis', '--json')
        self.assertFalse(json.loads(r1.stdout)['units'][0]['stale'])
        later = time.time() + 10
        os.utime(self.d / 'data' / 'x.csv', (later, later))
        r2 = self.run_octavo(toml, 'analysis', '--json')
        self.assertTrue(json.loads(r2.stdout)['units'][0]['stale'])

    def test_a_new_time_with_the_same_contents_is_not_stale(self):
        """Switching git branches updates mtime without changing contents."""
        toml = '[[analysis]]\nsrc = "analysis/one.qmd"\ndeps = ["data/*.csv"]\n'
        self.assertEqual(self.run_octavo(toml, 'analysis', 'mark-fresh', 'one').returncode, 0)
        later = time.time() + 10
        os.utime(self.d / 'analysis' / 'one.qmd', (later, later))
        r1 = self.run_octavo(toml, 'analysis', '--json')
        self.assertFalse(json.loads(r1.stdout)['units'][0]['stale'])
        (self.d / 'data' / 'x.csv').write_text('a,b\n1,2\n', encoding='utf-8')
        os.utime(self.d / 'data' / 'x.csv', (later + 1, later + 1))
        r2 = self.run_octavo(toml, 'analysis', '--json')
        self.assertTrue(json.loads(r2.stdout)['units'][0]['stale'])

    def test_mark_fresh_records_without_running(self):
        toml = 'analysis = ["analysis/*.qmd"]\n'
        empty = self.d / 'no-bin'
        empty.mkdir()
        r = self.run_octavo(toml, 'analysis', 'mark-fresh', 'one', env={'PATH': str(empty)})
        self.assertEqual(r.returncode, 0, r.stderr)
        r_st = self.run_octavo(toml, 'analysis', '--json')
        units = {u['key']: u for u in json.loads(r_st.stdout)['units']}
        self.assertFalse(units['analysis/one.qmd']['stale'])
        self.assertTrue(units['analysis/two.qmd']['stale'])
        stamp = json.loads((self.d / 'assets' / 'values' / '.analysis-stamp.json').read_text(encoding='utf-8'))
        self.assertIn('marked_at', stamp['analysis/one.qmd'])

    def test_stamp_lives_in_values_dir(self):
        toml = 'values_dir = "custom_vals"\nanalysis = ["analysis/one.qmd"]\n'
        r = self.run_octavo(toml, 'analysis', 'mark-fresh', 'one')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((self.d / 'custom_vals' / '.analysis-stamp.json').is_file())

    def test_run_without_quarto_warns_but_succeeds(self):
        empty = self.d / 'no-bin'
        empty.mkdir()
        r = self.run_octavo('analysis = ["analysis/one.qmd"]\n', 'analysis', 'run',
                            env={'PATH': str(empty)})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('no quarto', r.stdout)

    def test_missing_qmd_is_reported(self):
        r = self.run_octavo('analysis = ["analysis/nope.qmd"]\n', 'analysis', 'run')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('not found', r.stdout)

    def test_hidden_files_are_not_watched(self):
        (self.d / 'data' / '.DS_Store').write_text('x', encoding='utf-8')
        toml = 'analysis = ["analysis/one.qmd"]\nanalysis_deps = ["data/*"]\n'
        r = self.run_octavo(toml, 'analysis', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['units'][0]['deps'], 1)
        self.assertEqual(self.run_octavo(toml, 'analysis', 'mark-fresh', 'one').returncode, 0)
        later = time.time() + 10
        (self.d / 'data' / '.DS_Store').write_text('changed', encoding='utf-8')
        os.utime(self.d / 'data' / '.DS_Store', (later, later))
        r2 = self.run_octavo(toml, 'analysis', '--json')
        self.assertFalse(json.loads(r2.stdout)['units'][0]['stale'])


class QmdOnly(unittest.TestCase):
    """Projects with only .qmd files and no manuscripts."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        (self.root / 'analysis').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "ja"\nanalysis = ["analysis/*.qmd"]\n\n[documents.docs]\nsrc = "docs/*/"\n',
            encoding='utf-8')
        (self.root / 'analysis' / 'mine.qmd').write_text(
            '---\ntitle: mine\nformat: html\n---\n\n```{r}\n1 + 1\n```\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_no_manuscript_is_not_fatal_when_there_is_a_qmd(self):
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        items = json.loads(r.stdout)['items']
        row = next(i for i in items if i['label'] == 'manuscript')
        self.assertTrue(row['ok'])
        self.assertFalse([i for i in items if i['fatal'] and not i['ok']])
        # No environment record check when no values are written.
        self.assertFalse([i for i in items if i['label'] == 'environment record'])

    def test_no_manuscript_and_no_qmd_is_still_fatal(self):
        (self.root / 'analysis' / 'mine.qmd').unlink()
        r = self.run_octavo('check', '--json')
        self.assertEqual(r.returncode, 1)
        items = json.loads(r.stdout)['items']
        row = next(i for i in items if i['label'] == 'manuscript')
        self.assertFalse(row['ok'])
        self.assertTrue(row['fatal'])

    def test_build_ends_cleanly(self):
        r = self.run_octavo('build', '--no-analysis')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_quarto_output_stays_out_of_the_replication_package(self):
        a = self.root / 'analysis'
        (a / 'mine.html').write_text('<html></html>', encoding='utf-8')
        (a / 'mine_files').mkdir()
        (a / 'mine_files' / 'x.png').write_bytes(b'')
        (a / 'notes.pdf').write_bytes(b'%PDF')          # not a .qmd render output
        dest = self.d / 'rep'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        names = sorted(p.relative_to(dest).as_posix() for p in (dest / 'analysis').rglob('*') if p.is_file())
        self.assertEqual(names, ['analysis/mine.qmd', 'analysis/notes.pdf'])

    def test_quarto_working_folders_are_ignored_at_any_depth(self):
        lines = (ROOT / 'templates' / 'project' / 'en' / 'gitignore').read_text(
            encoding='utf-8').splitlines()
        self.assertIn('.quarto/', lines)
        self.assertNotIn('/.quarto/', lines)
        self.assertIn('analysis/*.html', lines)


class SystemLibraries(unittest.TestCase):
    """System libraries loaded by R packages on Linux (doctor and syslib notes are tested in Rust)."""

    def test_setup_installs_glpk(self):
        text = (ROOT / 'setup.sh').read_text(encoding='utf-8')
        loop = text[text.index('RPKGS=(r-base r-base-dev)'):]
        loop = loop[:loop.index('done')]
        self.assertIn('libglpk-dev', loop)


class OctavoRFromEitherFolder(unittest.TestCase):
    """The first .qmd chunk loads octavo.R whether run from analysis/ (render) or the project root."""

    def setup_chunk(self, qmd: Path) -> str:
        text = qmd.read_text(encoding='utf-8')
        start = text.index('```{r}')
        body = text[start:text.index('```', start + 6)]
        return '\n'.join(ln for ln in body.splitlines()[1:] if not ln.startswith('#'))

    def test_every_template_looks_in_both(self):
        for lang in ('ja', 'en'):
            for rel in ('analysis.qmd', 'example/analysis.qmd'):
                code = self.setup_chunk(ROOT / 'templates' / 'manuscripts' / lang / rel)
                self.assertIn('file.exists("octavo.R")', code, (lang, rel))
                self.assertIn('file.path("analysis", "octavo.R")', code, (lang, rel))

    @unittest.skipUnless(HAVE_R, 'R が要る')
    def test_it_loads_from_the_project_folder_and_from_analysis(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'p'
        env_oct = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                       XDG_CONFIG_HOME=str(d / '.xdg'))
        exe = str(rust_octavo())
        r = subprocess.run([exe, 'init', str(root), '--lang', 'ja'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env_oct)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = subprocess.run([exe, 'new', 'analysis', 'analysis', '-c', str(root / 'octavo.toml')],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env_oct)
        self.assertEqual(r.returncode, 0, r.stderr)
        qmd = next((root / 'analysis').glob('*.qmd'))
        script = d / 'chunk.R'
        script.write_text(self.setup_chunk(qmd) + '\ncat("OV", exists("ov_value"), "\\n")\n',
                          encoding='utf-8')
        env = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
        for cwd in (root, root / 'analysis'):
            r = subprocess.run(['Rscript', '--vanilla', str(script)], cwd=str(cwd), env=env,
                               capture_output=True, text=True, encoding='utf-8')
            self.assertIn('OV TRUE', r.stdout, (cwd, r.stderr))


class ValuesOutsideARender(unittest.TestCase):
    """Outside a Quarto render, ov_value() prints the value and writes no JSON file."""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')

    def values(self):
        return sorted(p.name for p in (self.d / 'assets' / 'values').glob('*.json')) \
            if (self.d / 'assets' / 'values').is_dir() else []

    def run_py_helper(self, code: str, qmd: str = '') -> subprocess.CompletedProcess:
        (self.d / 'analysis').mkdir(exist_ok=True)
        shutil.copy(ROOT / 'templates' / 'analysis/python/analysis/octavo_helper.py',
                    self.d / 'analysis' / 'octavo_helper.py')
        env = {**os.environ, 'OCTAVO_ROOT': str(self.d), 'QUARTO_DOCUMENT_FILE': qmd, 'PYTHONUTF8': '1'}
        for k in ('OCTAVO_VALUES_DIR', 'OCTAVO_FIGURE_DIR', 'OCTAVO_TABLE_DIR', 'OCTAVO_VALUES_NAME'):
            env.pop(k, None)
        return subprocess.run([sys.executable, '-c',
                               'import sys; sys.path.insert(0, "analysis")\n'
                               'from octavo_helper import *\n' + code],
                              cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')

    def test_python_shows_the_value_and_writes_nothing(self):
        r = self.run_py_helper('ov_value("n_obs", 12)', qmd='')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('n_obs = 12', r.stdout)
        self.assertEqual(self.values(), [])
        # Under Quarto it writes a JSON named after the .qmd.
        self.run_py_helper('ov_value("n_obs", 12)', qmd='model.qmd')
        self.assertEqual(self.values(), ['model.json'])

    @unittest.skipUnless(HAVE_R, 'R が要る')
    def test_r_shows_the_value_and_writes_nothing(self):
        helper = (ROOT / 'templates' / 'analysis/common/analysis/octavo.R').as_posix()
        env = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
        r = subprocess.run(['Rscript', '--vanilla', '-e',
                            f'source("{helper}"); ov_value("n_obs", 12L)'],
                           cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('n_obs = 12', r.stderr)
        self.assertEqual(self.values(), [])
        # Passing a name via options(octavo.values = ...) writes it.
        subprocess.run(['Rscript', '--vanilla', '-e',
                        f'options(octavo.values = "model"); source("{helper}"); ov_value("n_obs", 12L)'],
                       cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(self.values(), ['model.json'])


class MissingRPackages(unittest.TestCase):
    """Installing missing R packages when an analysis fails, using stand-in quarto and Rscript."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        (self.root / 'analysis').mkdir(parents=True)
        (self.root / 'renv').mkdir()
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        self.qmd = self.root / 'analysis' / 'a.qmd'
        self.qmd.write_text('---\ntitle: a\n---\n\n```{r}\nlibrary(praise)\n```\n', encoding='utf-8')
        (self.root / 'renv' / 'activate.R').write_text('', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, quarto_py: str = '', rscript_py: str = '', uv_py: str = '') -> subprocess.CompletedProcess:
        bin_ = self.d / '.fake-bin'
        if bin_.exists():
            shutil.rmtree(bin_)
        bin_.mkdir()
        shebang = (f'#!{sys.executable}\n'
                   if ' ' not in sys.executable and len(sys.executable) < 100
                   else '#!/usr/bin/env python3\n')
        for name, body in (('quarto', quarto_py), ('Rscript', rscript_py), ('uv', uv_py)):
            if not body:
                continue
            if os.name == 'nt':
                sc = bin_ / f'{name}.py'
                sc.write_text(body, encoding='utf-8')
                (bin_ / f'{name}.cmd').write_text(f'@"{sys.executable}" "{sc}" %*\r\n', encoding='utf-8')
            else:
                p = bin_ / name
                p.write_text(shebang + body, encoding='utf-8')
                p.chmod(0o755)
        home = self.d / 'home'
        home.mkdir(exist_ok=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   PATH=f'{bin_}{os.pathsep}{os.environ.get("PATH", "")}',
                   HOME=str(home), USERPROFILE=str(home))
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_installs_and_runs_again(self):
        qlog = self.d / 'q.log'
        rlog = self.d / 'r.log'
        quarto = (
            'import pathlib, sys\n'
            f'p = pathlib.Path({str(qlog)!r})\n'
            'n = len(p.read_text(encoding="utf-8").splitlines()) if p.exists() else 0\n'
            'with open(p, "a", encoding="utf-8") as f: f.write("call\\n")\n'
            'if n == 0: print("first-boom"); sys.exit(1)\n'
        )
        rscript = (
            'import pathlib\n'
            f'with open({str(rlog)!r}, "a", encoding="utf-8") as f: f.write("r\\n")\n'
            'print("OCTAVO-INSTALLED: praise")\n'
            'print("OCTAVO-FAILED:")\n'
        )
        r = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(len(rlog.read_text(encoding='utf-8').splitlines()), 1)
        self.assertEqual(len(qlog.read_text(encoding='utf-8').splitlines()), 2)
        self.assertNotIn('first-boom', r.stdout)
        self.assertIn('praise', r.stdout)

    def test_nothing_missing_keeps_the_first_failure(self):
        qlog = self.d / 'q.log'
        quarto = (
            'import sys\n'
            f'with open({str(qlog)!r}, "a", encoding="utf-8") as f: f.write("call\\n")\n'
            'print("first-boom"); sys.exit(1)\n'
        )
        rscript = 'print("OCTAVO-INSTALLED:")\nprint("OCTAVO-FAILED:")\n'
        r = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(len(qlog.read_text(encoding='utf-8').splitlines()), 1)
        self.assertIn('first-boom', r.stdout)

    def test_what_cannot_be_installed_is_named(self):
        quarto = 'import sys; sys.exit(1)\n'
        rscript = 'print("OCTAVO-INSTALLED:")\nprint("OCTAVO-FAILED: nothere")\n'
        r = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r.returncode, 1)
        self.assertIn('renv::install("nothere")', r.stdout)

    def test_python_and_no_renv_are_left_alone(self):
        rlog = self.d / 'r.log'
        quarto = 'import sys; sys.exit(1)\n'
        rscript = f'open({str(rlog)!r}, "w", encoding="utf-8").write("called")\n'
        self.qmd.write_text('```{python}\nimport x\n```\n', encoding='utf-8')
        r1 = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r1.returncode, 1)
        self.assertFalse(rlog.exists())
        self.qmd.write_text('```{r}\nlibrary(x)\n```\n', encoding='utf-8')
        (self.root / 'renv' / 'activate.R').unlink()
        r2 = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r2.returncode, 1)
        self.assertFalse(rlog.exists())
        self.assertIn('octavo env', r2.stdout)

    def test_a_failure_says_to_look_at_compiling_and_shows_the_end_of_the_output(self):
        quarto = 'import sys; sys.exit(1)\n'
        rscript = (
            'print("line 1")\n'
            'print("ERROR: compilation failed for package \'igraph\'")\n'
            'print("OCTAVO-FAILED: quanteda.textplots")\n'
        )
        r = self.run_octavo('analysis', 'run', quarto_py=quarto, rscript_py=rscript)
        self.assertEqual(r.returncode, 1)
        self.assertNotIn('not on CRAN?', r.stdout)
        self.assertIn("compilation failed for package 'igraph'", r.stdout)
        if sys.platform.startswith('linux'):
            self.assertIn('compiling it from source', r.stdout)
            self.assertIn('libglpk-dev', r.stdout)
        else:
            self.assertNotIn('libglpk-dev', r.stdout)

    @unittest.skipUnless(HAVE_R, 'R is required')
    def test_an_unset_cran_means_ready_made_packages_on_linux(self):
        """Capture octavo_repos() emitted by octavo env and run it with Rscript (offline stub)."""
        captured = self.d / 'captured.R'
        rscript = (
            'import pathlib, sys\n'
            f'pathlib.Path({str(captured)!r}).write_text(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"), encoding="utf-8")\n'
        )
        r = self.run_octavo('env', rscript_py=rscript, uv_py='pass\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        full = captured.read_text(encoding='utf-8')
        m = re.search(r'octavo_repos <- function\(\) \{.*?\n\}', full, re.S)
        self.assertIsNotNone(m, full)
        r_repos = m.group(0) + '\n'

        def choose(prefix: str) -> str:
            sc = self.d / 'choose.R'
            sc.write_text(prefix + r_repos + 'cat(octavo_repos()[["CRAN"]], "\\n")\n', encoding='utf-8')
            res = subprocess.run(['Rscript', '--vanilla', str(sc)], capture_output=True,
                                 text=True, encoding='utf-8')
            self.assertEqual(res.returncode, 0, res.stderr)
            return res.stdout.strip()

        up = 'curlGetHeaders <- function(...) structure(character(), status = 200L)\n'
        down = 'curlGetHeaders <- function(...) stop("offline")\n'
        self.assertEqual(choose(down), 'https://cloud.r-project.org')
        self.assertEqual(choose(up + 'options(repos = c(CRAN = "https://example.org/cran"))\n'),
                         'https://example.org/cran')
        if sys.platform.startswith('linux'):
            self.assertEqual(choose(up), 'https://packagemanager.posit.co/cran/latest')


class ProseOnly(unittest.TestCase):
    """Distinguishing prose-only edits from code or input changes in octavo analysis prose."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'analysis').mkdir(parents=True)
        (self.root / 'assets' / 'values').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        self.q = self.root / 'analysis' / 'analysis.qmd'
        self.q.write_text('---\ntitle: A\n---\n\nProse.\n\n```{r}\nx <- 1\n```\n\nInline `r x`.\n\n```r\nshown\n```\n',
                          encoding='utf-8')

    def run_octavo(self, *args, quarto_mode: str = 'fail') -> subprocess.CompletedProcess:
        bin_ = self.d / '.fake-bin'
        bin_.mkdir(exist_ok=True)
        cache_dir = self.root / 'analysis' / 'analysis_cache'
        val_file = self.root / 'assets' / 'values' / 'analysis.json'
        bodies = {
            'fail': 'import sys; sys.stderr.write("must not render\\n"); sys.exit(99)\n',
            'cache': f'import pathlib; pathlib.Path({str(cache_dir)!r}).mkdir(exist_ok=True)\n',
            'ok': 'pass\n',
            'shrink': f'import pathlib; pathlib.Path({str(val_file)!r}).write_text(\'{{"b": 2}}\', encoding="utf-8")\n',
        }
        body = bodies[quarto_mode]
        if os.name == 'nt':
            sc = bin_ / 'quarto.py'
            sc.write_text(body, encoding='utf-8')
            (bin_ / 'quarto.cmd').write_text(f'@"{sys.executable}" "{sc}" %*\r\n', encoding='utf-8')
        else:
            shebang = (f'#!{sys.executable}\n'
                       if ' ' not in sys.executable and len(sys.executable) < 100
                       else '#!/usr/bin/env python3\n')
            q = bin_ / 'quarto'
            q.write_text(shebang + body, encoding='utf-8')
            q.chmod(0o755)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   PATH=f'{bin_}{os.pathsep}{os.environ.get("PATH", "")}')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_prose_and_shown_code_are_not_code(self):
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        for old, new in (('Prose.', 'Other words.'), ('shown', 'also shown')):
            self.q.write_text(self.q.read_text(encoding='utf-8').replace(old, new), encoding='utf-8')
            r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='ok')
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(json.loads(r.stdout)['status'], 'rendered', old)

    def test_inline_code_and_the_front_matter_are_code(self):
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        orig = self.q.read_text(encoding='utf-8')
        for old, new in (('`r x`', '`r x + 1`'), ('title: A', 'title: B')):
            self.q.write_text(orig.replace(old, new), encoding='utf-8')
            r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(json.loads(r.stdout)['status'], 'needs-run', old)

    def test_a_changed_input_counts(self):
        dep = self.root / 'dep.csv'
        dep.write_text('1', encoding='utf-8')
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\n[[analysis]]\nsrc = "analysis/analysis.qmd"\ndeps = ["dep.csv"]\n',
            encoding='utf-8')
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        dep.write_text('2', encoding='utf-8')
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'needs-run')

    def test_nothing_is_rendered_without_kept_results(self):
        self.q.write_text(self.q.read_text(encoding='utf-8').replace('Prose.', 'Other words.'), encoding='utf-8')
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'needs-run')

    def test_an_unchanged_file_is_not_rendered(self):
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'skipped')

    def test_a_code_change_is_not_rendered(self):
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        self.q.write_text(self.q.read_text(encoding='utf-8').replace('x <- 1', 'x <- 2'), encoding='utf-8')
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'needs-run')

    def test_a_chunk_that_never_caches_is_not_rendered(self):
        self.q.write_text(self.q.read_text(encoding='utf-8').replace('x <- 1', '#| cache: false\nx <- 1'),
                          encoding='utf-8')
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        self.q.write_text(self.q.read_text(encoding='utf-8').replace('Prose.', 'Other words.'), encoding='utf-8')
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'needs-run')

    def test_a_chunk_that_ran_anyway_cannot_shrink_the_values(self):
        self.assertEqual(self.run_octavo('analysis', 'run', '--keep-cache', quarto_mode='cache').returncode, 0)
        self.q.write_text(self.q.read_text(encoding='utf-8').replace('Prose.', 'Other words.'), encoding='utf-8')
        val_file = self.root / 'assets' / 'values' / 'analysis.json'
        val_file.write_text('{"a": 1, "b": 2}', encoding='utf-8')
        r = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', quarto_mode='shrink')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)['status'], 'rendered')
        self.assertEqual(val_file.read_text(encoding='utf-8'), '{"a": 1, "b": 2}')
        st = json.loads(self.run_octavo('analysis', '--json', quarto_mode='fail').stdout)
        self.assertTrue(st['units'][0]['stale'])

    def test_replication_leaves_out_the_cache_and_carries_the_package_records(self):
        cache = self.root / 'analysis' / 'analysis_cache'
        cache.mkdir()
        (cache / 'x.rdb').write_text('x', encoding='utf-8')
        (self.root / 'renv.lock').write_text('{}', encoding='utf-8')
        (self.root / 'requirements.txt').write_text('pandas', encoding='utf-8')
        out = self.d / 'out'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(out), quarto_mode='fail')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse((out / 'analysis' / 'analysis_cache').exists())
        self.assertTrue((out / 'renv.lock').is_file())
        self.assertTrue((out / 'requirements.txt').is_file())


@unittest.skipUnless(HAVE_QUARTO and HAVE_R, 'Quarto と R が要る')
class AnalysisEndToEnd(unittest.TestCase):
    """Run octavo.R for real through Quarto via the Rust octavo binary."""

    @classmethod
    def run_octavo(cls, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(cls.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or cls.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    @classmethod
    def setUpClass(cls):
        if not shutil.which('cargo'):
            raise unittest.SkipTest('cargo is required')
        cls.d = Path(tempfile.mkdtemp()).resolve()
        cls.root = cls.d / 'p'
        r = cls.run_octavo('init', str(cls.root), '--lang', 'ja', '--example', cwd=cls.d)
        if r.returncode != 0:
            raise AssertionError(r.stdout + r.stderr)
        # Remove shipped placeholders so we confirm the .qmd actually wrote them.
        (cls.root / 'assets' / 'values' / 'analysis.json').unlink()
        for ext in ('.pdf', '.png'):
            (cls.root / 'assets' / 'figures' / f'trend{ext}').unlink()
        cls.run_res = cls.run_octavo('analysis', 'run', '--force')

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    def test_render_succeeded(self):
        self.assertEqual(self.run_res.returncode, 0, self.run_res.stdout + self.run_res.stderr)
        self.assertIn('analysis/analysis.qmd', self.run_res.stdout)

    def _verify_project(self, chunk):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'p'
        r = self.run_octavo('init', str(root), '--lang', 'ja', '--example', cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        q = root / 'analysis' / 'analysis.qmd'
        q.write_text(q.read_text(encoding='utf-8') + f'\n```{{r}}\n{chunk}\n```\n', encoding='utf-8')
        return d, root, q

    def test_verify_runs_the_package_not_the_project(self):
        # Relies on a script outside the replication package.
        d, root, _ = self._verify_project('source("../scripts/util.R")\nov_value("twice", double_it(2))')
        (root / 'scripts').mkdir()
        (root / 'scripts' / 'util.R').write_text('double_it <- function(x) x * 2\n', encoding='utf-8')
        r = self.run_octavo('analysis', 'run', '--force', cwd=root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = self.run_octavo('bundle', '--replication', '--dir', '--out', str(d / 'out'), '--verify', cwd=root)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        out = res.stdout + res.stderr
        self.assertIn('[verify] failed: analysis/analysis.qmd', out)
        self.assertIn('util.R', out)

    def test_verify_says_when_only_the_raw_data_is_missing(self):
        d, root, _ = self._verify_project('r <- read.csv("../data/raw/in.csv")\nov_value("rows", nrow(r))')
        (root / 'data' / 'raw').mkdir(parents=True, exist_ok=True)
        (root / 'data' / 'raw' / 'in.csv').write_text('a\n1\n2\n', encoding='utf-8')
        r = self.run_octavo('analysis', 'run', '--force', cwd=root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = self.run_octavo('bundle', '--replication', '--dir', '--out', str(d / 'out'), '--verify', cwd=root)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        lines = (res.stdout + res.stderr).splitlines()
        self.assertTrue(any('data/raw' in line and '[verify]' in line for line in lines), lines)
        self.assertFalse((d / 'out' / 'data' / 'raw' / 'in.csv').exists())

    def test_verify_runs_the_rewritten_package_too(self):
        d, root, _ = self._verify_project('ov_value("two", 2L)')
        r = self.run_octavo('analysis', 'run', '--force', cwd=root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = self.run_octavo('bundle', '--replication', '--dir', '--out', str(d / 'out'),
                              '--standalone', '--verify', cwd=root)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        lines = (res.stdout + res.stderr).splitlines()
        self.assertTrue(any('.qmd' in line and ('rewritten' in line or '書き換えた' in line) for line in lines), lines)

    def test_verify_with_only_manual_analyses_does_not_pass(self):
        d, root, q = self._verify_project('ov_value("two", 2L)')
        q.write_text(q.read_text(encoding='utf-8').replace('---\n', '---\noctavo:\n  manual: true\n', 1), encoding='utf-8')
        res = self.run_octavo('bundle', '--replication', '--dir', '--out', str(d / 'out'), '--verify', cwd=root)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn('[verify]', res.stdout + res.stderr)

    def test_verify_catches_a_translation_that_changes_a_value(self):
        code = 'ov_value("checked", nchar("日本語"))'
        d, root, _ = self._verify_project(code)
        r = self.run_octavo('analysis', 'run', '--force', cwd=root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        before = sorted(p.name for p in root.iterdir())
        res = self.run_octavo('bundle', '--replication', '--out', str(d / 'same.zip'),
                              '--lang', 'en', '--verify', cwd=root)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        lines = (res.stdout + res.stderr).splitlines()
        self.assertTrue(any('values' in line or '数値' in line for line in lines), lines)
        table = root / 'analysis' / 'replication' / 'analysis.en.json'
        got = json.loads(table.read_text(encoding='utf-8'))
        got['code'][code] = 'ov_value("checked", nchar("Japanese"))'
        table.write_text(json.dumps(got, ensure_ascii=False), encoding='utf-8')
        res = self.run_octavo('bundle', '--replication', '--out', str(d / 'differs.zip'),
                              '--lang', 'en', '--verify', cwd=root)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn('checked', res.stdout + res.stderr)
        self.assertEqual(before, sorted(p.name for p in root.iterdir()))

    def test_a_prose_edit_reaches_the_html_without_running_the_code(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = d / 'p'
        self.assertEqual(self.run_octavo('init', str(root), '--lang', 'ja', '--example', cwd=d).returncode, 0)
        q = root / 'analysis' / 'analysis.qmd'
        count = root / 'runs.txt'
        q.write_text(q.read_text(encoding='utf-8')
                     + f'\n```{{r}}\ncat("x\\n", file = "{count.as_posix()}", append = TRUE)\n```\n\nOriginal prose.\n',
                     encoding='utf-8')
        r = self.run_octavo('analysis', 'run', '--force', '--keep-cache', cwd=root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        val_path = root / 'assets' / 'values' / 'analysis.json'
        before = val_path.read_bytes()
        q.write_text(q.read_text(encoding='utf-8').replace('Original prose.', 'Changed prose.'), encoding='utf-8')
        p = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', cwd=root)
        self.assertEqual(p.returncode, 0, p.stderr)
        got = json.loads(p.stdout)
        self.assertEqual(got['status'], 'rendered', got['message'])
        self.assertIn('Changed prose', q.with_suffix('.html').read_text(encoding='utf-8'))
        self.assertEqual(len(count.read_text(encoding='utf-8').splitlines()), 1)
        self.assertEqual(val_path.read_bytes(), before)
        st = json.loads(self.run_octavo('analysis', '--json', cwd=root).stdout)
        self.assertFalse(st['units'][0]['stale'])
        self.assertEqual((root / 'analysis' / 'analysis_cache' / '.gitignore').read_text(encoding='utf-8'), '*\n')
        # After a plain run (without --keep-cache), prose rebuild refuses to reuse old cache.
        q.write_text(q.read_text(encoding='utf-8').replace('Changed prose.', 'Again.'), encoding='utf-8')
        self.assertEqual(self.run_octavo('analysis', 'run', '--force', cwd=root).returncode, 0)
        q.write_text(q.read_text(encoding='utf-8').replace('Again.', 'Once more.'), encoding='utf-8')
        p = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json', cwd=root)
        self.assertEqual(json.loads(p.stdout)['status'], 'needs-run')

    def test_the_standalone_package_runs_without_the_helper(self):
        dest = self.d / 'standalone'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest), '--standalone')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for p in sorted((dest / 'assets').rglob('*')):
            if p.is_file():
                p.unlink()
        clean = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
        got = subprocess.run([shutil.which('quarto'), 'render', str(dest / 'analysis' / 'analysis.qmd')],
                             env=clean, capture_output=True, text=True, encoding='utf-8')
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
            f'source("{(self.root / "analysis" / "octavo.R").as_posix()}")\n'
            f'source("{(snippets / "format_p.R").as_posix()}")\n'
            f'source("{(snippets / "tint.R").as_posix()}")\n'
            'for (p in c(0.5, 0.0004, 0.042, NA)) stopifnot(identical(format_p(p), ov_pval(p)))\n'
            'stopifnot(identical(tint("#0072B2", 0.3), ov_tint("#0072B2", 0.3)))\n', encoding='utf-8')
        got = subprocess.run(['Rscript', str(script)], capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(got.returncode, 0, got.stderr)

    def test_values_were_written(self):
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual(got['warnings'], [])
        vals = got['values']
        self.assertIn('n_obs', vals)
        # Integers get thousands separators; floats default to 3 decimal places.
        self.assertEqual(vals['n_obs']['text'], '1,523')
        self.assertEqual(vals['n_obs']['note'], '分析に使った観測数')
        self.assertRegex(vals['coef_x']['text'], r'^-?\d+\.\d{3}$')
        raw = json.loads((self.root / 'assets' / 'values' / 'analysis.json').read_text(encoding='utf-8'))
        self.assertIsInstance(raw['coef_x']['value'], float)

    def test_session_was_recorded(self):
        raw = json.loads((self.root / 'assets' / 'values' / 'analysis.json').read_text(encoding='utf-8'))
        one = raw['_session']
        self.assertEqual(one['engine'], 'R')
        self.assertTrue(one['version'])
        self.assertIsInstance(one['packages'], dict)

    def test_figure_written_in_both_extensions(self):
        for ext in ('.pdf', '.png'):
            p = self.root / 'assets' / 'figures' / f'trend{ext}'
            self.assertTrue(p.is_file(), p)
            self.assertGreater(p.stat().st_size, 500)

    def test_table_written_for_latex_and_typst(self):
        tdir = self.root / 'assets' / 'tables'
        tex = (tdir / 'summary.tex').read_text(encoding='utf-8')
        typ = (tdir / 'summary.typ').read_text(encoding='utf-8')
        md_ = (tdir / 'summary.md').read_text(encoding='utf-8')
        # Table contents only; caption and label (#tbl-summary) live in the manuscript.
        self.assertIn(r'\toprule', tex)
        self.assertNotIn(r'\caption', tex)
        self.assertNotIn(r'\label', tex)
        self.assertIn('#table(', typ)
        self.assertIn('table.hline()', typ)
        self.assertNotIn('#figure', typ)
        self.assertIn('| 変数 |', md_)                          # for Word
        chk = {i['label']: i for i in json.loads(self.run_octavo('check', '--json').stdout)['items']}
        self.assertNotIn('assets/tables/summary.typ', chk['placeholder figures and tables']['lines'])

    def test_the_shipped_draft_resolves_completely(self):
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertTrue(got['referenced'])
        self.assertEqual(got['missing'], [])

    def test_check_finds_nothing_fatal(self):
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        bad = [i['label'] for i in json.loads(r.stdout)['items'] if not i['ok'] and i['fatal']]
        self.assertEqual(bad, [])


class StaleRPackages(unittest.TestCase):
    """Packages built for an older R are reported by doctor (parser and rebuild command are in Rust tests)."""

    @unittest.skipIf(os.name == 'nt', 'uses sh stand-in for Rscript')
    def test_doctor_says_how_to_rebuild_but_the_extension_is_not_asked_to_set_up(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        (d / 'home').mkdir()
        log = d / 'r.log'
        fake = d / 'bin' / 'Rscript'
        fake.write_text(
            '#!/bin/sh\n'
            f'printf "%s\\n" "$*" >> "{log}"\n'
            'case "$*" in\n'
            '  *--version*) echo "Rscript (R) version 4.6.1";;\n'
            '  *NeedsCompilation*) printf "/usr/local/lib/R/site-library\\t51\\t4.3\\tFALSE\\n";;\n'
            '  *renv*) printf "TRUE";;\n'
            '  *normalizePath*) printf "TRUE\\n/home/u/R/lib\\nTRUE\\n";;\n'
            '  *OCTAVO-REPOS*) printf "OCTAVO-REPOS: @CRAN@\\n";;\n'
            'esac\n', encoding='utf-8')
        fake.chmod(0o755)
        env = dict(os.environ, PATH=f'{d / "bin"}{os.pathsep}{os.environ["PATH"]}',
                   HOME=str(d / 'home'), REFOLIO_CONFIG=str(d / 'shared.env'),
                   OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', TYPST_IGNORE_SYSTEM_FONTS='1')
        exe = str(rust_octavo())
        out = subprocess.run([exe, 'doctor'], cwd=d, env=env, capture_output=True,
                             text=True, encoding='utf-8').stdout
        j = subprocess.run([exe, 'doctor', '--json'], cwd=d, env=env, capture_output=True,
                           text=True, encoding='utf-8')
        self.assertEqual(j.returncode, 0, j.stderr)
        data = json.loads(j.stdout)
        # Stale probe runs with --vanilla so it inspects R's own libraries even inside renv.
        self.assertIn('--vanilla', log.read_text(encoding='utf-8'))
        self.assertIn('51 packages built for an older R (4.3) do not load', out)
        self.assertIn("update.packages(lib.loc='/usr/local/lib/R/site-library'", out)
        self.assertFalse(data['tools']['r_packages']['ok'])
        # Extension setup cannot fix stale R packages, so analysis omits r_packages.
        self.assertNotIn('r_packages', data['analysis'])


class ProjectEnv(unittest.TestCase):
    """`octavo env`: stand-ins for uv and Rscript record the arguments they are called with."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        exe = str(rust_octavo())
        for argv in (['init', str(self.root), '--lang', 'en'],
                     ['new', 'analysis', 'analysis', '-c', str(self.root / 'octavo.toml')]):
            r = subprocess.run([exe, *argv], cwd=self.d, capture_output=True, text=True,
                               encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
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
                         + (f'/bin/cat "$1" >> "{self.log}"\n' if n == 'Rscript' else ''),
                         encoding='utf-8')
            f.chmod(0o755)

    def run_env(self) -> subprocess.CompletedProcess:
        # Restrict PATH to self.bin so the machine's real uv and Rscript are hidden.
        env = dict(os.environ, PATH=str(self.bin), OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), 'env', '-c', str(self.root / 'octavo.toml')],
                              cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)

    def calls(self) -> list:
        return self.log.read_text(encoding='utf-8').splitlines() if self.log.exists() else []

    @unittest.skipIf(os.name == 'nt', 'uses sh stand-ins')
    def test_venv_then_renv(self):
        self.fake('uv', 'Rscript')
        r = self.run_env()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        calls = self.calls()
        self.assertTrue(calls[0].startswith('uv venv '), calls)
        # Template requirements.txt has only comments, so nothing is pip-installed.
        self.assertFalse(any(' pip install ' in c for c in calls), calls)
        r_text = self.log.read_text(encoding='utf-8').split('Rscript ', 1)[1]
        for s in ('renv::init(', 'renv::restore(', '"knitr"', '"rmarkdown"', 'renv::snapshot('):
            self.assertIn(s, r_text)

    @unittest.skipIf(os.name == 'nt', 'uses sh stand-ins')
    def test_requirements_are_installed_into_the_venv(self):
        self.fake('uv')
        with open(self.root / 'requirements.txt', 'a', encoding='utf-8') as fh:
            fh.write('pandas==2.3.1\n')
        (self.root / '.venv').mkdir()
        r = self.run_env()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual([c.split()[:4] for c in self.calls()],
                         [['uv', 'pip', 'install', '-r']])

    def test_nothing_to_do_it_with(self):
        r = self.run_env()
        self.assertEqual(r.returncode, 1)
        self.assertIn('octavo setup', r.stdout + r.stderr)


HELPER_PY = ROOT / 'templates' / 'analysis/python/analysis/octavo_helper.py'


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
    """analysis/octavo_helper.py (Python counterpart of octavo.R), stdlib-only part."""

    HELPER = ROOT / 'templates' / 'analysis/python/analysis/octavo_helper.py'

    def setUp(self):
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_py_helper(self, d: Path, code: str, qmd: str = 'a.qmd') -> subprocess.CompletedProcess:
        (d / 'analysis').mkdir(exist_ok=True)
        shutil.copy(self.HELPER, d / 'analysis' / 'octavo_helper.py')
        env = {**os.environ, 'OCTAVO_ROOT': str(d), 'QUARTO_DOCUMENT_FILE': qmd, 'PYTHONUTF8': '1'}
        for k in ('OCTAVO_VALUES_DIR', 'OCTAVO_FIGURE_DIR', 'OCTAVO_TABLE_DIR', 'OCTAVO_VALUES_NAME'):
            env.pop(k, None)
        return subprocess.run([sys.executable, '-c',
                               'import sys; sys.path.insert(0, "analysis")\n'
                               'from octavo_helper import *\n' + code],
                              cwd=str(d), env=env, capture_output=True, text=True, encoding='utf-8')

    def run_ok(self, code, **kw):
        r = self.run_py_helper(self.d, code, **kw)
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
        self.assertIsInstance(doc['whole']['value'], float)       # 2.0 stays float
        self.assertIn('"value": 2.0', raw)
        self.assertIs(doc['flag']['value'], True)
        self.assertEqual(doc['missing']['value'], 'NA')
        self.assertEqual(doc['name']['value'], '日本語')          # not escaped as \uXXXX
        self.assertEqual(doc['p']['value'], '< .001')
        self.assertEqual(doc['q']['value'], '.042')
        self.assertEqual(doc['n_obs']['note'], 'N')
        self.assertEqual(doc['_session']['engine'], 'Python')
        self.assertFalse(raw.startswith('\ufeff'))                # no BOM

    def test_the_values_file_is_named_after_the_qmd(self):
        self.run_ok('ov_value("x", 1)', qmd='02-model.qmd')
        self.assertTrue((self.d / 'assets/values/02-model.json').is_file())

    def test_the_values_file_is_read_by_octavo(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        p = self.d / 'p'
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        exe = str(rust_octavo())
        self.assertEqual(subprocess.run([exe, 'init', str(p), '--lang', 'ja'],
                                        cwd=self.d, capture_output=True, text=True,
                                        encoding='utf-8', env=env).returncode, 0)
        r = self.run_py_helper(p, 'ov_value("n_obs", 1523)\nov_value("coef_x", 0.34192)',
                               qmd='analysis.qmd')
        self.assertEqual(r.returncode, 0, r.stderr)
        v = subprocess.run([exe, 'values', '--json'], cwd=p, capture_output=True,
                           text=True, encoding='utf-8', env=env)
        self.assertEqual(v.returncode, 0, v.stderr)
        got = json.loads(v.stdout)
        self.assertEqual(got['warnings'], [])
        self.assertEqual(got['values']['n_obs']['text'], '1,523')
        self.assertEqual(got['values']['coef_x']['text'], '0.342')

    def test_a_bad_name_or_a_vector_is_refused(self):
        r = self.run_py_helper(self.d, 'ov_value("1bad", 1)')
        self.assertNotEqual(r.returncode, 0)
        r = self.run_py_helper(self.d, 'ov_value("many", [1, 2])')
        self.assertIn('exactly one value', r.stderr)

    def test_tables_are_contents_only_in_three_formats(self):
        self.run_ok('ov_table([["term", "est", "n"], ["x & y", 0.5, 10], ["z_1", 1.25, 20]],'
                    ' "summary", notes="注: 5%")')
        d = self.d / 'assets/tables'
        tex = (d / 'summary.tex').read_text(encoding='utf-8')
        typ = (d / 'summary.typ').read_text(encoding='utf-8')
        md_ = (d / 'summary.md').read_text(encoding='utf-8')
        self.assertIn(r'\toprule', tex)
        self.assertIn(r'x \& y & 0.500 & 10', tex)                # floats 3 dp, ints as is
        self.assertNotIn(r'\caption', tex)                        # caption lives in the manuscript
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
        """For the same table, R ov_table() and Python ov_table() write identical bodies."""
        self.run_ok('ov_table([["term", "est", "n"], ["x & y", 0.5, 10], ["z_1", 1.25, 20]],'
                    ' "t", notes="Note: 5%")')
        r_dir = self.d / 'r'
        r_dir.mkdir()
        code = ('source("%s")\nSys.setenv(OCTAVO_TABLE_DIR = "%s")\n'
                'tab <- data.frame(term = c("x & y", "z_1"), est = c(0.5, 1.25), n = c(10L, 20L))\n'
                'ov_table(tab, "t", notes = "Note: 5%%")\n'
                % ((ROOT / 'templates' / 'analysis/common/analysis/octavo.R').as_posix(),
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
        r = self.run_py_helper(self.d, 'ov_palette(9)')
        self.assertNotEqual(r.returncode, 0)

    def test_the_helper_has_no_third_party_import_at_the_top(self):
        tree = ast.parse(self.HELPER.read_text(encoding='utf-8'))
        top = {n.module.split('.')[0] if isinstance(n, ast.ImportFrom) else a.name.split('.')[0]
               for n in tree.body if isinstance(n, (ast.Import, ast.ImportFrom))
               for a in (n.names if isinstance(n, ast.Import) else [n])}
        self.assertLessEqual(top, set(sys.stdlib_module_names) | {'__future__'}
                             if hasattr(sys, 'stdlib_module_names') else top)


@unittest.skipUnless(HAVE_QUARTO and HAVE_UV, 'needs Quarto and uv')
class PythonAnalysisEndToEnd(unittest.TestCase):
    """Run a Python .qmd for real through Quarto via the Rust octavo binary."""

    @classmethod
    def run_octavo(cls, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(cls.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or cls.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    @classmethod
    def setUpClass(cls):
        if not shutil.which('cargo'):
            raise unittest.SkipTest('cargo is required')
        cls.d = Path(tempfile.mkdtemp()).resolve()
        cls.root = cls.d / 'p'
        r = cls.run_octavo('init', str(cls.root), '--lang', 'en', '--example',
                           '--with', 'analysis', '--engine', 'python', cwd=cls.d)
        if r.returncode != 0:
            raise AssertionError(r.stdout + r.stderr)
        # Remove shipped placeholders so we confirm the .qmd actually wrote them.
        (cls.root / 'assets' / 'values' / 'analysis.json').unlink()
        for ext in ('.pdf', '.png'):
            (cls.root / 'assets' / 'figures' / f'trend{ext}').unlink()
        env_res = cls.run_octavo('env')
        if env_res.returncode != 0:
            raise unittest.SkipTest('could not set up .venv (offline?)')
        cls.run_res = cls.run_octavo('analysis', 'run', '--force')

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.d, ignore_errors=True)

    def test_render_succeeded(self):
        self.assertEqual(self.run_res.returncode, 0, self.run_res.stdout + self.run_res.stderr)

    def test_a_prose_edit_reaches_the_html_without_running_the_code(self):
        q = self.root / 'analysis' / 'analysis.qmd'
        count = self.root / 'runs.txt'
        q.write_text(q.read_text(encoding='utf-8')
                     + f'\n```{{python}}\nopen("{count.as_posix()}", "a").write("x\\n")\n```\n\nOriginal prose.\n',
                     encoding='utf-8')
        r = self.run_octavo('analysis', 'run', '--force', '--keep-cache')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        val_path = self.root / 'assets' / 'values' / 'analysis.json'
        before = val_path.read_bytes()
        q.write_text(q.read_text(encoding='utf-8').replace('Original prose.', 'Changed prose.'), encoding='utf-8')
        p = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json')
        self.assertEqual(p.returncode, 0, p.stderr)
        got = json.loads(p.stdout)
        self.assertEqual(got['status'], 'rendered', got['message'])
        self.assertIn('Changed prose', q.with_suffix('.html').read_text(encoding='utf-8'))
        self.assertEqual(len(count.read_text(encoding='utf-8').splitlines()), 1)
        self.assertEqual(val_path.read_bytes(), before)
        st = json.loads(self.run_octavo('analysis', '--json').stdout)
        self.assertFalse(st['units'][0]['stale'])
        self.assertEqual((self.root / 'analysis' / '.jupyter_cache' / '.gitignore').read_text(encoding='utf-8'), '*\n')
        q.write_text(q.read_text(encoding='utf-8').replace('Changed prose.', 'Again.'), encoding='utf-8')
        self.assertEqual(self.run_octavo('analysis', 'run', '--force').returncode, 0)
        q.write_text(q.read_text(encoding='utf-8').replace('Again.', 'Once more.'), encoding='utf-8')
        p = self.run_octavo('analysis', 'prose', 'analysis/analysis.qmd', '--json')
        self.assertEqual(json.loads(p.stdout)['status'], 'needs-run')

    def test_the_standalone_package_runs_without_the_helper(self):
        dest = self.d / 'standalone'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest), '--standalone')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for p in sorted((dest / 'assets').rglob('*')):
            if p.is_file():
                p.unlink()
        venv_py = self.root / '.venv' / ('Scripts/python.exe' if os.name == 'nt' else 'bin/python')
        clean = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_')}
        clean['QUARTO_PYTHON'] = str(venv_py)
        got = subprocess.run([shutil.which('quarto'), 'render', str(dest / 'analysis' / 'analysis.qmd')],
                             env=clean, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(got.returncode, 0, got.stderr)
        self.assertFalse((dest / 'analysis' / 'octavo_helper.py').exists())
        html = (dest / 'analysis' / 'analysis.html').read_text(encoding='utf-8')
        self.assertIn('n_obs: 1523', html)
        for ext in ('.pdf', '.png'):
            self.assertGreater((dest / 'assets' / 'figures' / f'trend{ext}').stat().st_size, 500)
        self.assertGreater((dest / 'assets' / 'tables' / 'summary.csv').stat().st_size, 5)

    def test_values_figure_and_table_were_written(self):
        r = self.run_octavo('values', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual(got['warnings'], [])
        vals = got['values']
        self.assertEqual(vals['n_obs']['text'], '1,523')
        self.assertRegex(vals['coef_x']['text'], r'^-?\d+\.\d{3}$')
        raw = json.loads((self.root / 'assets' / 'values' / 'analysis.json').read_text(encoding='utf-8'))
        self.assertEqual(raw['_session']['engine'], 'Python')
        for ext in ('.pdf', '.png'):
            self.assertGreater((self.root / 'assets' / 'figures' / f'trend{ext}').stat().st_size, 500)
        for ext in ('.tex', '.typ', '.md'):
            self.assertTrue((self.root / 'assets' / 'tables' / f'summary{ext}').is_file())


class TableHelperGroups(unittest.TestCase):
    """ov_table(): group headings, indentation, left-aligned notes, size, empty headings."""

    HELPER = ROOT / 'templates' / 'analysis/python/analysis/octavo_helper.py'

    def setUp(self):
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_py_helper(self, code: str) -> subprocess.CompletedProcess:
        (self.d / 'analysis').mkdir(exist_ok=True)
        shutil.copy(self.HELPER, self.d / 'analysis' / 'octavo_helper.py')
        env = {**os.environ, 'OCTAVO_ROOT': str(self.d), 'QUARTO_DOCUMENT_FILE': 'a.qmd', 'PYTHONUTF8': '1'}
        for k in ('OCTAVO_VALUES_DIR', 'OCTAVO_FIGURE_DIR', 'OCTAVO_TABLE_DIR', 'OCTAVO_VALUES_NAME'):
            env.pop(k, None)
        return subprocess.run([sys.executable, '-c',
                               'import sys; sys.path.insert(0, "analysis")\n'
                               'from octavo_helper import *\n' + code],
                              cwd=str(self.d), env=env, capture_output=True, text=True, encoding='utf-8')

    def table(self, **kw):
        args = ', '.join(f'{k}={v!r}' for k, v in kw.items())
        r = self.run_py_helper('ov_table({"": ["a","b","c"], "x": [1,2,3]}, "g", ' + args + ')')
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
        r = self.run_py_helper('ov_table({"": ["a"], "x": [1]}, "g", groups={"G": 5})')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('groups', r.stderr)

    @unittest.skipUnless(shutil.which('Rscript'), 'R が要る')
    def test_the_r_helper_writes_the_same_tables(self):
        r = self.run_py_helper('ov_table({"": ["a","b","c"], "x": [1.5,2.0,3.0]}, "g", '
                               'groups={"Demand": 0, "Hiring": 2}, notes="Note.", size=9.5)')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        rd = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, rd, ignore_errors=True)
        # Forward slashes so Windows paths are not escaped inside R string literals.
        script = (f'Sys.setenv(OCTAVO_ROOT="{rd.as_posix()}")\n'
                  f'source("{(ROOT / "templates/analysis/common/analysis/octavo.R").as_posix()}")\n'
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
