# -*- coding: utf-8 -*-
"""bundle, replication, release, review."""
from __future__ import annotations

import io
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

from suite.common import AUTHOR, ded, HAVE_PANDOC, ROOT, rust_octavo, RustMoved, RustSubmitPlay


class Bundle(unittest.TestCase):
    """Repack a paper's LaTeX output and assets for journal submission."""

    MAIN_TEX = (
        '% \\input{xxx}\n'
        '\\newcommand{\\inputtable}[1]{\\IfFileExists{#1.tex}{\\input{#1}}{}}\n'
        '\\IfFileExists{abstract.tex}{\\input{abstract.tex}}{}\n'
        '\\input{body}\n'
    )

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        (self.root / 'docs' / 'paper').mkdir(parents=True)
        (self.root / 'literature').mkdir()
        (self.root / 'assets' / 'figures').mkdir(parents=True)
        (self.root / 'assets' / 'tables').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "ja"\nbib_file = "literature/literature.bib"\n\n'
            '[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        (self.root / 'docs' / 'paper' / 'paper.md').write_text(
            '---\ntitle: P\noutputs: [tex]\n---\n\nBody.\n', encoding='utf-8')
        (self.root / 'docs' / 'paper' / 'main.tex').write_text(self.MAIN_TEX, encoding='utf-8')
        (self.root / 'literature' / 'literature.bib').write_text(
            '@article{yamada2020, author={Yamada}, title={T}, date={2020}}\n', encoding='utf-8')
        (self.root / 'assets' / 'figures' / 'trend.pdf').write_bytes(b'%PDF')
        (self.root / 'assets' / 'tables' / 'summary.tex').write_text(
            '\\begin{table}\\end{table}\n', encoding='utf-8')
        self.tex_out = self.root / 'build' / 'tex' / 'paper'
        self.tex_out.mkdir(parents=True)
        (self.tex_out / 'main.tex').write_text(self.MAIN_TEX, encoding='utf-8')
        (self.tex_out / 'body.tex').write_text(
            '\\includegraphics[width=1.0\\textwidth]{../../../assets/figures/trend.pdf}\n'
            '\\inputtable{../../../assets/tables/summary}\n', encoding='utf-8')
        (self.tex_out / 'abstract.tex').write_text('要旨。\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_paths_are_flattened_and_assets_collected(self):
        dest = self.d / 'out'
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(dest))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        names = {p.name for p in dest.iterdir() if p.is_file()}
        self.assertLessEqual({'body.tex', 'trend.pdf', 'summary.tex', 'literature.bib'}, names)
        body = (dest / 'body.tex').read_text(encoding='utf-8')
        self.assertIn('{trend.pdf}', body)
        self.assertIn('{summary}', body)
        self.assertNotIn('../../', body)

    def test_main_tex_does_not_overwrite_the_flattened_body(self):
        """\\input{body} in main.tex must not overwrite the rewritten body.tex."""
        dest = self.d / 'out'
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(dest))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn('../../', (dest / 'body.tex').read_text(encoding='utf-8'))

    def test_macro_definitions_and_comments_are_not_followed(self):
        """\\newcommand definitions and comment lines in main.tex are ignored."""
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(self.d / 'out'))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn('xxx', r.stdout)
        self.assertNotIn('#1', r.stdout)

    def test_optional_include_may_be_absent(self):
        """\\IfFileExists{abstract.tex} in main.tex is optional."""
        (self.tex_out / 'abstract.tex').unlink()
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(self.d / 'out'))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_missing_reference_is_reported(self):
        (self.root / 'assets' / 'figures' / 'trend.pdf').unlink()
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(self.d / 'out'))
        self.assertEqual(r.returncode, 1)
        self.assertIn('[missing]', r.stdout)
        self.assertIn('trend.pdf', r.stdout)

    def test_which_paper_to_bundle(self):
        r = self.run_octavo('bundle', '--to', 'latex', '--dir', '--out', str(self.d / 'one'))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        (self.root / 'docs' / 'second').mkdir(parents=True)
        (self.root / 'docs' / 'second' / 'second.md').write_text(
            '---\ntitle: S\noutputs: [tex]\n---\n\nBody.\n', encoding='utf-8')
        (self.root / 'docs' / 'second' / 'main.tex').write_text('\\input{body}\n', encoding='utf-8')
        (self.root / 'docs' / 'talk').mkdir(parents=True)
        (self.root / 'docs' / 'talk' / 'talk.md').write_text(
            '---\ntitle: T\noutputs: [slides]\n---\n\n## Slide\n', encoding='utf-8')
        sec_out = self.root / 'build' / 'tex' / 'second'
        sec_out.mkdir(parents=True)
        (sec_out / 'body.tex').write_text('Second.\n', encoding='utf-8')
        # Two papers require naming one explicitly.
        r2 = self.run_octavo('bundle', '--to', 'latex', '--dir', '--out', str(self.d / 'two'))
        self.assertEqual(r2.returncode, 1)
        self.assertIn('more than one paper', r2.stderr)
        r3 = self.run_octavo('bundle', 'second', '--to', 'latex', '--dir', '--out', str(self.d / 'three'))
        self.assertEqual(r3.returncode, 0, r3.stdout + r3.stderr)
        self.assertEqual((self.d / 'three' / 'body.tex').read_text(encoding='utf-8'), 'Second.\n')

    def test_no_build_output_is_reported_not_raised(self):
        shutil.rmtree(self.tex_out)
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--dir', '--out', str(self.d / 'out'))
        self.assertEqual(r.returncode, 1)
        self.assertIn('no output at', r.stdout)


class ReplicationLanguage(unittest.TestCase):
    """Replication package language: list Japanese lines and apply translations to copies only."""
    QMD = ('---\ntitle: "題"\n---\n\n本文です。\n\n```{r}\n# 準備\nx <- 1  # 説明\n'
           'y <- d[d$k == "本会議", ]\n```\n')
    JA_RE = re.compile(r'[\u3000-\u30ff\u3400-\u9fff\uff00-\uffef]')

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--with', 'analysis', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        (self.root / 'assets' / 'tables').mkdir(parents=True, exist_ok=True)
        self.q = self.root / 'analysis' / 'analysis.qmd'
        self.q.write_text(self.QMD, encoding='utf-8')
        self.table = self.root / 'analysis' / 'replication' / 'analysis.en.json'
        self.n = 0

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def package(self, *args) -> tuple[Path, str]:
        self.n += 1
        out = self.d / f'out{self.n}'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(out), *args)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return out, r.stdout

    def text(self, out: Path, rel: str = 'analysis/analysis.qmd') -> str:
        return (out / rel).read_text(encoding='utf-8')

    def test_english_is_the_default_and_ja_translates_nothing(self):
        out_ja, _ = self.package('--lang', 'ja')
        self.assertIn('再現用パッケージ', self.text(out_ja, 'README.md'))
        self.assertFalse(self.table.exists())
        out_en, _ = self.package()
        self.assertIn('Replication package', self.text(out_en, 'README.md'))
        self.assertIn('本文です', self.text(out_en))
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文です。'], '')

    def test_scripts_are_listed_for_translation_too(self):
        script = self.root / 'analysis' / 'tools.R'
        script.write_text('# 準備\nx <- "本会議"\ny <- 1  # 説明\n', encoding='utf-8')
        self.package()
        path = self.root / 'analysis' / 'replication' / 'tools.R.en.json'
        table = json.loads(path.read_text(encoding='utf-8'))
        self.assertEqual(sorted(table['comments']), ['# 準備', 'y <- 1  # 説明'])
        self.assertEqual(list(table['code']), ['x <- "本会議"'])
        table['comments']['# 準備'] = '# Setup'
        path.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        out, _ = self.package()
        self.assertIn('# Setup', self.text(out, 'analysis/tools.R'))
        self.assertIn('# 準備', script.read_text(encoding='utf-8'))

    def test_the_helpers_the_package_ships_are_in_english(self):
        out, _ = self.package()
        for rel in ('analysis/octavo.R',):
            self.assertIsNone(self.JA_RE.search(self.text(out, rel)), rel)
        for p in ('common/analysis/octavo.R', 'python/analysis/octavo_helper.py'):
            text = (ROOT / 'templates' / 'analysis' / p).read_text(encoding='utf-8')
            self.assertIsNone(self.JA_RE.search(text), p)

    def test_an_older_japanese_helper_is_listed_unless_standalone_removes_it(self):
        helper = self.root / 'analysis' / 'octavo.R'
        helper.write_text(helper.read_text(encoding='utf-8') + '# 古い説明\n', encoding='utf-8')
        path = self.root / 'analysis' / 'replication' / 'octavo.R.en.json'
        self.q.write_text('Text.\n\n```{r}\nov_value("n", 1)\n```\n', encoding='utf-8')
        self.package('--standalone')
        self.assertFalse(path.exists())
        self.package()
        self.assertIn('# 古い説明', path.read_text(encoding='utf-8'))

    def test_settings_lose_their_japanese_comments_but_keep_working(self):
        config_file = self.root / 'octavo.toml'
        original = config_file.read_text(encoding='utf-8')
        config_file.write_text('# 日本語の説明\nslides_accent = "#ffffff"  # 色\n' + original
                               + '\n[inputs]\nprep = "../調査"  # 前の調査\n', encoding='utf-8')
        out, _ = self.package()
        got = self.text(out, 'octavo.toml')
        self.assertNotIn('日本語の説明', got)
        self.assertNotIn('前の調査', got)
        self.assertIn('slides_accent = "#ffffff"\n', got)
        self.assertIn('prep = "../調査"', got)
        self.assertEqual(tomllib.loads(got)['slides_accent'], '#ffffff')
        self.assertIn('日本語の説明', config_file.read_text(encoding='utf-8'))
        table = self.root / 'analysis' / 'replication' / 'package.en.json'
        filled = json.loads(table.read_text(encoding='utf-8'))
        filled['code']['prep = "../調査"'] = 'prep = "../survey"'
        table.write_text(json.dumps(filled, ensure_ascii=False), encoding='utf-8')
        out2, _ = self.package()
        self.assertIn('prep = "../survey"', self.text(out2, 'octavo.toml'))

    def test_notes_octavo_wrote_become_english_and_the_rest_is_reported(self):
        tables = self.root / 'assets' / 'tables'
        (tables / 'old.typ').write_text('// octavo.R の ov_table() が作ったファイル。手で直さない。\n#table()\n',
                                        encoding='utf-8')
        (tables / 'hand.md').write_text('<!-- octavo が hand.csv から作ったファイル。手で直さない（hand.csv を直す）。 -->\n\n| a |\n',
                                        encoding='utf-8')
        (tables / 'label.md').write_text('| 都道府県 |\n', encoding='utf-8')
        requirements = self.root / 'requirements.txt'
        requirements.write_text('# 説明\npandas==2.0  # 表\n', encoding='utf-8')
        out, said = self.package()
        self.assertEqual(self.text(out, 'requirements.txt'), 'pandas==2.0\n')
        self.assertIn('# 説明', requirements.read_text(encoding='utf-8'))
        self.assertIn('Written by ov_table() in octavo.R', self.text(out, 'assets/tables/old.typ'))
        self.assertIn('Written by octavo from hand.csv', self.text(out, 'assets/tables/hand.md'))
        report = '\n'.join(l for l in said.splitlines() if '[translation]' in l)
        self.assertIn('label.md (1)', report)
        self.assertNotIn('old.typ', report)
        hashes = json.loads(self.text(out, 'data/HASHES.json'))
        self.assertIsNone(self.JA_RE.search(hashes['_note']))

    def test_translated_lines_reach_only_the_package(self):
        out, _ = self.package('--lang', 'en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文です。'], '')
        self.assertIn('本文です', self.text(out))          # untranslated lines stay as is
        table['prose']['本文です。'] = 'The text.'
        table['comments']['# 準備'] = '# Setup'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        out2, _ = self.package('--lang', 'en')
        got = self.text(out2)
        self.assertIn('The text.', got)
        self.assertIn('\n# Setup\n', got)
        self.assertIn('"本会議"', got)                     # data-matching strings stay when left blank
        self.assertEqual(self.q.read_text(encoding='utf-8'), self.QMD)
        self.assertFalse((out2 / 'analysis' / 'replication').exists())

    def test_a_changed_line_comes_back_as_to_do(self):
        self.package('--lang', 'en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        table['prose']['本文です。'] = 'The text.'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        self.q.write_text(self.QMD.replace('本文です。', '本文を直した。'), encoding='utf-8')
        out, said = self.package('--lang', 'en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        self.assertEqual(table['prose']['本文を直した。'], '')
        self.assertIn('本文を直した。', self.text(out))
        self.assertTrue(any('1' in line and 'replication/analysis.en.json' in line and '.qmd' in line
                            for line in said.splitlines()))

    def test_the_translation_goes_in_before_the_helpers_come_out(self):
        self.q.write_text('Text.\n\n```{r}\n# 準備\nov_value("n", 1)\n```\n', encoding='utf-8')
        self.package('--lang', 'en')
        table = json.loads(self.table.read_text(encoding='utf-8'))
        table['comments']['# 準備'] = '# Setup'
        self.table.write_text(json.dumps(table, ensure_ascii=False), encoding='utf-8')
        out, _ = self.package('--lang', 'en', '--standalone')
        got = self.text(out)
        self.assertIn('# Setup', got)
        self.assertNotIn('ov_value', got)

    def test_only_a_replication_package_has_a_language(self):
        r1 = self.run_octavo('bundle', '--lang', 'en')
        self.assertEqual(r1.returncode, 1)
        self.assertIn('--replication', r1.stderr)
        r2 = self.run_octavo('bundle', '--verify')
        self.assertEqual(r2.returncode, 1)
        self.assertIn('--replication', r2.stderr)

    def test_a_broken_translation_file_stops_with_its_name(self):
        self.table.parent.mkdir(parents=True)
        for text in ('{', '[]', '{"prose": 1}'):
            self.table.write_text(text, encoding='utf-8')
            r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(self.d / 'broken-out'), '--lang', 'en')
            self.assertEqual(r.returncode, 1, text)
            self.assertRegex(r.stderr, r'cannot read .*analysis\.en\.json: ', text)


class BundleOutput(unittest.TestCase):
    """Bundle output never overwrites files or folders Octavo did not create."""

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
        (self.root / 'analysis' / 'analysis.qmd').write_text(
            '---\ntitle: a\n---\n\n```{r}\n1 + 1\n```\n', encoding='utf-8')
        (self.root / 'assets' / 'values' / 'analysis.json').write_text('{"n": 1}\n', encoding='utf-8')

    def package(self, *args, tools: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        if tools is not None:
            env['PATH'] = f'{tools}{os.pathsep}{env.get("PATH", "")}'
        return subprocess.run([str(rust_octavo()), 'bundle', '--replication', *args],
                              cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)

    def mine(self, rel: str) -> Path:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('mine', encoding='utf-8')
        return path

    def test_the_default_zip_leaves_a_folder_of_the_same_name(self):
        kept = self.mine('replication/notes.txt')
        r = self.package()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')
        self.assertTrue(zipfile.is_zipfile(self.root / 'replication.zip'))

    def test_a_zip_named_after_a_project_folder_leaves_that_folder(self):
        kept = self.mine('data/mine.csv')
        r = self.package('--out', 'data.zip')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')
        self.assertTrue((self.root / 'analysis' / 'analysis.qmd').is_file())

    def test_the_project_and_what_holds_it_cannot_be_the_output(self):
        for out in ('.', '..', str(self.root)):
            r = self.package('--dir', '--out', out)
            self.assertEqual(r.returncode, 1, out)
            self.assertIn('holds this project', r.stderr)
        self.assertTrue((self.root / 'octavo.toml').is_file())

    def test_a_folder_octavo_did_not_write_is_refused(self):
        kept = self.mine('rep/notes.txt')
        r = self.package('--dir', '--out', 'rep')
        self.assertEqual(r.returncode, 1)
        self.assertIn('rep', r.stderr)
        self.assertIn('files Octavo did not write', r.stderr)
        self.assertEqual(kept.read_text(encoding='utf-8'), 'mine')

    def test_octavos_own_folder_is_made_again_until_something_is_added(self):
        self.assertEqual(self.package('--dir', '--out', 'rep').returncode, 0)
        stale = self.root / 'rep' / 'README.md'
        stale.write_text('old', encoding='utf-8')
        self.assertEqual(self.package('--dir', '--out', 'rep').returncode, 0)
        self.assertNotEqual(stale.read_text(encoding='utf-8'), 'old')
        kept = self.mine('rep/added.txt')
        r = self.package('--dir', '--out', 'rep')
        self.assertEqual(r.returncode, 1)
        self.assertIn('files Octavo did not write', r.stderr)
        self.assertTrue(kept.is_file())

    def test_a_file_that_is_not_a_zip_is_not_overwritten(self):
        cfg_file = self.root / 'octavo.toml'
        before = cfg_file.read_bytes()
        r = self.package('--out', 'octavo.toml')
        self.assertEqual(r.returncode, 1)
        self.assertIn('not a zip', r.stderr)
        self.assertEqual(cfg_file.read_bytes(), before)
        r2 = self.package('--dir', '--out', 'octavo.toml')
        self.assertEqual(r2.returncode, 1)
        self.assertIn('is a file', r2.stderr)

    def test_a_zip_is_replaced_and_no_work_folder_is_left(self):
        self.assertEqual(self.package().returncode, 0)
        self.assertEqual(self.package().returncode, 0)
        self.assertFalse((self.root / 'replication').exists())

    def test_a_failed_verify_makes_no_zip_and_says_why(self):
        tools = self.d / 'bin'
        tools.mkdir()
        if os.name == 'nt':
            (tools / 'quarto.cmd').write_text('@exit /b 1\r\n', encoding='utf-8')
        else:
            q = tools / 'quarto'
            q.write_text('#!/bin/sh\nexit 1\n', encoding='utf-8')
            q.chmod(0o755)
        r = self.package('--verify', tools=tools)
        self.assertEqual(r.returncode, 1)
        self.assertFalse((self.root / 'replication.zip').exists())
        self.assertIn('--verify', r.stdout)
        self.assertNotIn('anonymis', r.stdout)


class ReplicationSteps(unittest.TestCase):
    """Setup and run steps generated in the replication package README."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'analysis').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        (self.root / 'analysis' / 'analysis.qmd').write_text(
            '---\ntitle: a\n---\n\n```{r}\nx <- 1\n```\n', encoding='utf-8')
        (self.root / 'analysis' / 'fetch.qmd').write_text(
            '---\ntitle: f\noctavo:\n  manual: true\n---\n\n```{r}\nx <- 1\n```\n', encoding='utf-8')

    def readme(self, *args) -> str:
        out = self.d / 'out'
        shutil.rmtree(out, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'bundle', '--replication', '--dir',
                            '--out', str(out), *args],
                           cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return (out / 'README.md').read_text(encoding='utf-8')

    def test_a_manual_analysis_is_shown_apart_and_not_in_the_steps(self):
        for args in ((), ('--standalone',)):
            text = self.readme(*args)
            self.assertNotIn('@@', text)
            self.assertIn('    quarto render analysis/analysis.qmd', text)
            self.assertNotIn('quarto render analysis/fetch.qmd', text)
            self.assertIn('- `analysis/fetch.qmd`', text)
            self.assertNotIn('analysis/*.qmd', text)

    def test_the_recorded_versions_can_be_restored(self):
        self.assertNotIn('renv::restore', self.readme())
        (self.root / 'renv.lock').write_text('{}', encoding='utf-8')
        text = self.readme()
        self.assertLess(text.index('renv::activate()'), text.index('renv::restore(prompt = FALSE)'))
        self.assertNotIn('pip install', text)

    def test_quarto_settings_travel_with_the_package(self):
        (self.root / '_quarto.yml').write_text('project:\n  type: default\n', encoding='utf-8')
        self.readme()
        self.assertTrue((self.d / 'out' / '_quarto.yml').is_file())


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

    def test_one_session_by_its_name(self):
        for args in (['extract', 'lec-w2'], ['build', 'lec-w2', '--to', 'pdf', '--sessions']):
            self.play([[*args, '--offline']], files=self.FILES)
            self.assertIn('build/handouts/lec-w2.pdf', self.last[2])
            self.assertNotIn('build/handouts/lec-w1.pdf', self.last[2])

    def test_the_sections_of_the_appendix(self):
        text = (self.LECTURE + '\n# 試験 {.appendix}\n\nExam.\n\n' + self.PAGE + '\n\n# A "report" {.appendix #sec-report}\n\nDo it.\n\n'
                '## Within\n\nx\n\n# Apart {.unnumbered}\n\ny\n\n# Last {#w1}\n\nz\n')
        files = {**self.FILES, 'docs/lec/lec.md': text}
        for lang in ('en', 'ja'):
            self.play([['extract', 'lec', '--offline'], self.raw('build/pdf/lec.pages.json'), ['extract', 'lec', '--offline', '--json'],
                       ['extract', 'lec', '-s', 'report', '--cover', '--offline'], ['extract', 'lec', '-s', 'w2,A', '--offline'],
                       ['extract', 'lec', '-s', 'B', '--offline'], ['build', 'lec', '--to', 'pdf', '--sessions', '--offline']], lang, files=files)
        for name in ('w1', 'w2', 'A', 'report', 'w2+A'):
            self.assertIn(f'build/handouts/lec-{name}.pdf', self.last[2])
        table = json.loads(self.noted['rust'][0][0])
        self.assertEqual([(s['key'], s['title'], s['shown_first'], s['shown_last']) for s in table['appendix']],
                         [('A', '試験', 'A-1', 'A-2'), ('report', 'A "report"', 'A-3', 'A-4'), ('w1', 'Last', 'A-5', 'A-5')])
        self.play([['extract', 'lec', '--offline']], files={**files, 'docs/lec/lec.md': text.replace('sessions:', 'pagebreak: none\nsessions:')})
        self.assertNotIn('build/handouts/lec-A.pdf', self.last[2])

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


@unittest.skipUnless(shutil.which('git'), 'git is required')
class GitHubRelease(unittest.TestCase):
    """octavo release: tag a milestone version and upload freshly built PDFs to GitHub Release.

    Uses a local bare repository as origin and a stand-in gh script; never touches the network.
    """

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.proj = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(self.proj), '--with', 'analysis', cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'mypaper').returncode, 0)
        (self.proj / 'assets' / 'values').mkdir(parents=True, exist_ok=True)
        (self.proj / 'assets' / 'values' / 'analysis.json').write_text(
            '{"n_obs": 1523, "coef_x": 0.342, "se_x": 0.081, "p_x": "< .001"}\n',
            encoding='utf-8')
        # Mark analysis fresh so preflight sees up-to-date results.
        self.assertEqual(self.run_octavo('analysis', 'mark-fresh', 'analysis/analysis.qmd').returncode, 0)
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.email', 't@example.org')
        self.git('config', 'user.name', 't')
        self.git('add', '-A')
        self.git('commit', '-qm', 'first')
        subprocess.run(['git', 'init', '-q', '--bare', str(self.d / 'remote.git')], check=True)
        self.git('remote', 'add', 'origin', str(self.d / 'remote.git'))

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None, tools: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        if tools is not None:
            env['PATH'] = f'{tools}{os.pathsep}{env.get("PATH", "")}'
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.proj,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def git(self, *args) -> str:
        return subprocess.run(['git', '-C', str(self.proj), *args], check=True,
                              capture_output=True, text=True, encoding='utf-8').stdout

    def test_a_clean_project_passes(self):
        r = self.run_octavo('release', 'mypaper', 'v1-submitted', '--dry-run', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('tag mypaper-v1-submitted', r.stdout)
        self.assertIn('dry run', r.stdout)

    def test_every_problem_is_listed_at_once(self):
        """All preflight problems are reported together rather than one by one."""
        self.git('tag', 'mypaper-v1')
        (self.proj / 'docs' / 'mypaper' / 'mypaper.md').write_text('changed\n', encoding='utf-8')
        (self.proj / 'assets' / 'values' / 'analysis.json').write_text(
            '{"_placeholder": "x", "n_obs": 1}\n', encoding='utf-8')
        r = self.run_octavo('release', 'mypaper', 'v1', '--dry-run', '--offline')
        self.assertEqual(r.returncode, 1)
        self.assertIn('mypaper-v1', r.stderr)
        self.assertIn('docs/mypaper/mypaper.md', r.stderr)
        self.assertIn('placeholder', r.stderr)

    def test_a_stale_analysis_is_refused(self):
        qmd = self.proj / 'analysis' / 'analysis.qmd'
        qmd.write_text(qmd.read_text(encoding='utf-8') + '\n', encoding='utf-8')
        self.git('commit', '-qam', 'edit the analysis')
        r = self.run_octavo('release', 'mypaper', 'v1', '--dry-run', '--offline')
        self.assertEqual(r.returncode, 1)
        self.assertIn('analysis/analysis.qmd', r.stderr)

    def test_bad_labels_and_unknown_documents(self):
        r1 = self.run_octavo('release', 'mypaper', 'v1 submitted', '--dry-run', '--offline')
        self.assertEqual(r1.returncode, 1)
        self.assertIn('cannot be a git tag name', r1.stderr)
        r2 = self.run_octavo('release', 'nope', 'v1', '--dry-run', '--offline')
        self.assertEqual(r2.returncode, 1)
        self.assertIn('nope', r2.stderr)

    def test_outside_git(self):
        # On Windows .git contains read-only files; make them writable before removing.
        def writable(f, p, _):
            os.chmod(p, 0o700)
            f(p)
        kw = {'onexc': writable} if sys.version_info >= (3, 12) else {'onerror': writable}
        shutil.rmtree(self.proj / '.git', **kw)
        r = self.run_octavo('release', 'mypaper', 'v1', '--dry-run', '--offline')
        self.assertEqual(r.returncode, 1)
        self.assertIn('not a git repository', r.stderr)

    @unittest.skipIf(os.name == 'nt', 'gh stand-in is a shell script')
    def test_release_tags_pushes_and_uploads_the_fresh_pdf(self):
        bin_ = self.d / 'bin'
        bin_.mkdir()
        log = self.d / 'gh.log'
        gh = bin_ / 'gh'
        gh.write_text('#!/bin/sh\nif [ "$1" = auth ]; then exit 0; fi\n'
                      'printf "%s\\n" "$@" >> ' + str(log) + '\n'
                      'for a in "$@"; do case "$a" in *.pdf) cp "$a" ' + str(self.d) + '/;; esac; done\n',
                      encoding='utf-8')
        gh.chmod(0o755)
        r = self.run_octavo('release', 'mypaper', 'v1', '--offline', tools=bin_)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        calls = log.read_text(encoding='utf-8')
        self.assertIn('release', calls)
        self.assertIn('mypaper-v1', calls)
        self.assertTrue((self.d / 'mypaper-v1.pdf').read_bytes().startswith(b'%PDF'))
        remote_tags = subprocess.run(['git', '-C', str(self.d / 'remote.git'), 'tag'],
                                     capture_output=True, text=True, encoding='utf-8').stdout.split()
        self.assertEqual(remote_tags, ['mypaper-v1'])
        # Building leaves the working tree clean because build/ is gitignored.
        self.assertEqual(self.git('status', '--porcelain'), '')


class Anonymous(unittest.TestCase):
    """Build and bundle checks for blind review (--anonymous)."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        (self.root / 'docs' / 'paper').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "ja"\nbib_file = "literature.bib"\n\n'
            f'[meta]\nauthor = "{AUTHOR}"\ninstitute = "所属"\n\n'
            '[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        self.paper = self.root / 'docs' / 'paper' / 'paper.md'
        self.paper.write_text(ded("""
            ---
            title: 題
            outputs: [pdf, tex, word]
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
        (self.root / 'docs' / 'paper' / 'main.typ').write_text('#include "body.typ"\n', encoding='utf-8')
        (self.root / 'docs' / 'paper' / 'main.tex').write_text('\\input{body}\n', encoding='utf-8')
        (self.root / 'literature.bib').write_text('', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_acknowledgements_are_dropped_only_when_anonymous(self):
        for anon, want_ack, want_mask in ((False, True, False), (True, False, True)):
            extra = ['--anonymous'] if anon else []
            r = self.run_octavo('build', 'paper', '--to', 'typst', '--no-analysis',
                                '--no-citations', '--offline', '--json', *extra)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            body = (self.root / 'build' / 'pdf' / 'paper' / 'body.typ').read_text(encoding='utf-8')
            self.assertEqual('謝辞: 科研費' in body, want_ack)
            self.assertEqual('謝辞は査読後' in body, want_mask)

    def test_title_metadata_is_dropped(self):
        for anon, expected in ((False, True), (True, False)):
            extra = ['--anonymous'] if anon else []
            r = self.run_octavo('build', 'paper', '--to', 'typst', '--no-analysis',
                                '--no-citations', '--offline', '--json', *extra)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            meta = (self.root / 'build' / 'pdf' / 'paper' / 'article.typ').read_text(encoding='utf-8')
            self.assertEqual(AUTHOR in meta, expected)
            self.assertIn('題', meta)
            if HAVE_PANDOC:
                rd = self.run_octavo('build', 'paper', '--to', 'docx', '--no-analysis',
                                     '--no-citations', '--offline', '--json', *extra)
                self.assertEqual(rd.returncode, 0, rd.stdout + rd.stderr)
                docx = Path(json.loads(rd.stdout)['results'][0]['outputs'][0])
                with zipfile.ZipFile(docx) as z:
                    xml = re.sub(r'<[^>]+>', '', z.read('word/document.xml').decode('utf-8'))
                    core = z.read('docProps/core.xml').decode('utf-8')
                self.assertEqual(AUTHOR in xml, expected)
                self.assertEqual(AUTHOR in core, expected)
                self.assertIn('題', xml)

    def test_flags_file_contents(self):
        for anon, want in ((True, 'true'), (False, 'false')):
            extra = ['--anonymous'] if anon else []
            r = self.run_octavo('build', 'paper', '--to', 'typst', '--no-analysis',
                                '--no-citations', '--offline', '--json', *extra)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            typ = (self.root / 'build' / 'pdf' / 'paper' / 'flags.typ').read_text(encoding='utf-8')
            self.assertIn(f'#let anonymous = {want}', typ)
            if HAVE_PANDOC:
                rl = self.run_octavo('build', 'paper', '--to', 'latex', '--no-analysis',
                                     '--no-citations', '--offline', '--json', *extra)
                self.assertEqual(rl.returncode, 0, rl.stdout + rl.stderr)
                tex = (self.root / 'build' / 'tex' / 'paper' / 'flags.tex').read_text(encoding='utf-8')
                self.assertIn(f'\\anonymous{want}', tex)

    def test_self_citations_are_found(self):
        self.paper.write_text('@sato2023 と @yamada2020。\n', encoding='utf-8')
        (self.root / 'literature.bib').write_text(
            '@article{sato2023, author={' + AUTHOR + '}, title={X}, date={2023}}\n'
            '@article{yamada2020, author={山田 太郎}, title={Y}, date={2020}}\n',
            encoding='utf-8')
        r = self.run_octavo('check', '--anonymous', '--json')
        item = {i['label']: i for i in json.loads(r.stdout)['items']}['self-citations']
        self.assertEqual(item['lines'], ['sato2023'])

    def test_bundle_flags_an_unguarded_author_name(self):
        out = self.root / 'build' / 'tex' / 'paper'
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'main.tex').write_text('\\author{' + AUTHOR + '}\n', encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymoustrue\n', encoding='utf-8')
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--anonymous',
                            '--dir', '--out', str(self.d / 'sub'))
        self.assertEqual(r.returncode, 1)
        self.assertIn('is still in', r.stdout)

    def test_bundle_accepts_a_guarded_author_name(self):
        out = self.root / 'build' / 'tex' / 'paper'
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'main.tex').write_text(
            '\\ifanonymous\\author{[匿名]}\\else\\author{' + AUTHOR + '}\\fi\n',
            encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymoustrue\n', encoding='utf-8')
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--anonymous',
                            '--dir', '--out', str(self.d / 'sub'))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('does not reach the typeset output', r.stdout)

    def test_bundle_refuses_when_the_build_was_not_anonymous(self):
        out = self.root / 'build' / 'tex' / 'paper'
        out.mkdir(parents=True, exist_ok=True)
        (out / 'body.tex').write_text('本文\n', encoding='utf-8')
        (out / 'flags.tex').write_text('\\anonymousfalse\n', encoding='utf-8')
        r = self.run_octavo('bundle', 'paper', '--to', 'latex', '--anonymous',
                            '--dir', '--out', str(self.d / 'sub'))
        self.assertEqual(r.returncode, 1)
        self.assertIn('no sign this was built anonymously', r.stdout)


class SubmissionChecks(unittest.TestCase):
    """Submission length limits and replication package contents."""

    BASE_TOML = (
        'lang = "ja"\n'
        'bib_file = "literature.bib"\n'
        'analysis = ["analysis/*.qmd"]\n\n'
        '[documents.paper]\n'
        'src = "papers/paper/paper.md"\n'
        'profile = "paper"\n\n'
        '[documents.talk]\n'
        'src = "slides/talk.md"\n'
        'profile = "slides"\n'
    )

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        for rel in ('papers/paper', 'slides', 'analysis', 'assets/values',
                    'assets/figures', 'assets/tables', 'data/raw', 'data/derived', 'figures'):
            (self.root / rel).mkdir(parents=True)
        (self.root / 'papers/paper/paper.md').write_text(
            '---\ntitle: Paper\n---\n\n'
            '::: {.abstract}\nThis is a paper abstract with more than five chars.\n:::\n\n'
            '# Introduction\n\nOne two three four five six seven eight words.\n',
            encoding='utf-8')
        (self.root / 'slides/talk.md').write_text(
            '---\ntitle: Talk\n---\n\n## Slide\n\nOne two three four five six seven.\n',
            encoding='utf-8')
        (self.root / 'analysis/analysis.qmd').write_text(
            '---\ntitle: a\n---\n\n```{r}\n1 + 1\n```\n', encoding='utf-8')
        (self.root / 'analysis/octavo.R').write_text('# helper\n', encoding='utf-8')
        (self.root / 'assets/values/analysis.json').write_text('{"n": 1}\n', encoding='utf-8')
        (self.root / 'assets/figures/trend.png').write_bytes(b'png')
        (self.root / 'assets/tables/summary.typ').write_text('#table()\n', encoding='utf-8')
        (self.root / 'literature.bib').write_text('@article{a, title={T}}\n', encoding='utf-8')
        (self.root / 'octavo.toml').write_text(self.BASE_TOML, encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, extra_toml: str = '') -> subprocess.CompletedProcess:
        if extra_toml:
            (self.root / 'octavo.toml').write_text(extra_toml + '\n' + self.BASE_TOML, encoding='utf-8')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_no_limits_means_no_item(self):
        r = self.run_octavo('check', '--json')
        labels = [i['label'] for i in json.loads(r.stdout)['items']]
        self.assertNotIn('length', labels)

    def test_exceeding_a_limit_is_fatal(self):
        r = self.run_octavo('check', '--json', extra_toml='word_limit = 5')
        item = {i['label']: i for i in json.loads(r.stdout)['items']}['length']
        self.assertFalse(item['ok'])
        self.assertTrue(item['fatal'])

    def test_limits_apply_to_papers_only(self):
        """Submission limits check papers and do not fail on slide decks."""
        r = self.run_octavo('check', '--json', extra_toml='word_limit = 5')
        lines = {i['label']: i for i in json.loads(r.stdout)['items']}['length']['lines']
        self.assertTrue(any('paper' in line for line in lines))
        self.assertFalse(any('talk' in line for line in lines))

    def test_within_a_limit_is_ok(self):
        r = self.run_octavo('check', '--json', extra_toml='word_limit = 100000')
        item = {i['label']: i for i in json.loads(r.stdout)['items']}['length']
        self.assertTrue(item['ok'])

    def test_abstract_is_measured_separately(self):
        r = self.run_octavo('check', '--json', extra_toml='abstract_char_limit = 5')
        lines = {i['label']: i for i in json.loads(r.stdout)['items']}['length']['lines']
        self.assertTrue([line for line in lines if 'abstract' in line])

    def test_replication_package_contents(self):
        (self.root / 'data' / 'derived' / 'clean.csv').write_text('a\n1\n', encoding='utf-8')
        dest = self.d / 'rep'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        names = {p.relative_to(dest).as_posix() for p in dest.rglob('*') if p.is_file()}
        for want in ('analysis/analysis.qmd', 'assets/values/analysis.json', 'data/HASHES.json',
                     'data/derived/clean.csv', 'analysis/octavo.R', 'README.md', 'literature.bib'):
            self.assertIn(want, names)

    def test_replication_keeps_the_project_layout(self):
        (self.root / 'figures' / 'dag.typ').write_text('#box[]', encoding='utf-8')
        dest = self.d / 'rep2'
        r = self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        names = {p.relative_to(dest).as_posix() for p in dest.rglob('*') if p.is_file()}
        self.assertIn('figures/dag.typ', names)
        self.assertTrue(any(n.startswith('assets/figures/') for n in names), names)
        self.assertTrue(any(n.startswith('assets/tables/') for n in names), names)

    def test_raw_data_is_excluded_unless_asked(self):
        (self.root / 'data' / 'raw' / 'survey.csv').write_text('a\n1\n', encoding='utf-8')
        a, b = self.d / 'a', self.d / 'b'
        self.assertEqual(self.run_octavo('bundle', '--replication', '--dir', '--out', str(a)).returncode, 0)
        self.assertNotIn('survey.csv', {p.name for p in a.rglob('*') if p.is_file()})
        self.assertEqual(self.run_octavo('bundle', '--replication', '--dir', '--out', str(b),
                                         '--with-raw-data').returncode, 0)
        self.assertIn('survey.csv', {p.name for p in b.rglob('*') if p.is_file()})

    def test_replication_readme_mentions_the_session(self):
        dest = self.d / 'c'
        self.assertEqual(self.run_octavo('bundle', '--replication', '--dir', '--out', str(dest)).returncode, 0)
        text = (dest / 'README.md').read_text(encoding='utf-8')
        self.assertNotIn('@@', text)
        self.assertIn('octavo data status', text)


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

    def test_what_it_cannot_read_is_refused(self):
        d = self.folder()
        good = self.docx(self.BODY, how=0)
        for name, data in (('xml', self.docx('<w:p>')), ('crc', good.replace(b'untouched', b'untouchxd'))):
            (d / 'x.docx').write_bytes(data)
            r = subprocess.run([str(self.exe), 'review', 'x.docx'], cwd=d, capture_output=True, text=True,
                               encoding='utf-8', env=dict(os.environ, OCTAVO_LANG='en'))
            self.assertEqual((r.returncode, r.stdout), (1, ''), name)
            self.assertIn('could not be done', r.stderr)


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
        size = lambda x: (type(x)(size(y) for y in x) if isinstance(x, (tuple, list)) else
                          {k: size(v) for k, v in x.items()} if isinstance(x, dict) else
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

    def test_latex(self):
        tex = {'build/tex/paper/main.tex': '\\newif\\ifanonymous\n\\input{flags}\n% \\input{no} 佐藤 花子\n'
                                           '\\newcommand{\\inputtable}[1]{\\input{#1}}\n\\IfFileExists{x.tex}{\\input{x}}{}\n'
                                           '\\input{body}\\include{gone} 50\\% \\input{abstract}\n',
               'build/tex/paper/body.tex': '\\includegraphics[width=1in]{../../../assets/figures/b.pdf}\n'
                                           '\\inputtable{../../../assets/tables/t}\\includegraphics{../../../assets/figures/図 1.pdf}\n',
               'build/tex/paper/abstract.tex': 'By Hanako Sato.\n',
               'build/tex/paper/flags.tex': '\\newif\\ifanonymous\n\\anonymoustrue\n', 'assets/tables/t.tex': 'a & b\n',
               'build/beamer/talk.tex': '\\includegraphics{../../assets/figures/b.pdf}\n'}
        guarded = tex['build/tex/paper/main.tex'] + '\\ifanonymous\\else 佐藤 花子\\fi\n'
        for lang in ('en', 'ja'):
            self.pack([[*self.B, '--to', 'tex', '--dir'], [*self.B, '--to', 'latex', '--anonymous', '--dir'],
                       lambda root: (root / 'build/tex/paper/main.tex').write_text(guarded, encoding='utf-8'), [*self.B, '--to', 'tex', '--anonymous', '--dir', '--out', 'a'],
                       [*self.B, 'talk', '--to', 'beamer', '--dir'], [*self.B, '--to', 'pdf,tex'], [*self.B, '--to', 'all'],
                       [*self.B, '--to', 'x']], lang, files=tex)
            self.assertIn('\\includegraphics[width=1in]{b.pdf}', self.last[2]['submission-paper/body.tex'])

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
    test_nothing_of_yours_is_removed = test_latex = None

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
        for more in ([], ['--dir']):                      # a broken translation file
            r = subprocess.run([str(self.exe), *self.R, *more], cwd=d / 'p', capture_output=True, text=True, encoding='utf-8',
                               env={**os.environ, 'OCTAVO_LANG': 'en'})
            self.assertEqual((r.returncode, r.stdout), (1, ''))
            self.assertRegex(r.stderr, r'cannot read .*a\.en\.json')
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


class Standalone(unittest.TestCase):
    """octavo bundle --replication --standalone (helper removal and snippet parity)."""

    @staticmethod
    def snippet(name: str) -> str:
        return (ROOT / 'templates' / 'replication' / 'standalone' / name).read_text(encoding='utf-8')

    def run_octavo(self, cwd: Path, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(cwd.parent / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd,
                              capture_output=True, text=True, encoding='utf-8', env=env)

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
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            root = base / 'p'
            self.assertEqual(self.run_octavo(base, 'init', str(root), '--example').returncode, 0)
            before = (root / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8')
            out = base / 'out'
            r = self.run_octavo(root, 'bundle', '--replication', '--standalone', '--dir', '--out', str(out))
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual((root / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8'), before)
            self.assertTrue((root / 'analysis' / 'octavo.R').is_file())
            self.assertFalse((out / 'analysis' / 'octavo.R').exists())
            self.assertFalse((out / 'octavo.toml').exists())
            self.assertNotRegex((out / 'analysis' / 'analysis.qmd').read_text(encoding='utf-8'), r'\bov_|octavo')
            self.assertNotIn('octavo', (out / 'README.md').read_text(encoding='utf-8').lower())
            self.assertTrue(any(p.is_file() for p in out.rglob('*')))

    def test_a_script_that_uses_the_helper_keeps_it(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            root = base / 'p'
            self.assertEqual(self.run_octavo(base, 'init', str(root), '--example').returncode, 0)
            (root / 'analysis' / 'more.R').write_text('ov_value("a", 1)\n', encoding='utf-8')
            out = base / 'out'
            r = self.run_octavo(root, 'bundle', '--replication', '--standalone', '--dir', '--out', str(out))
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertTrue((out / 'analysis' / 'octavo.R').is_file())
            self.assertTrue((out / 'octavo.toml').is_file())

    def test_standalone_needs_replication(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            root = base / 'p'
            self.assertEqual(self.run_octavo(base, 'init', str(root), '--example').returncode, 0)
            r = self.run_octavo(root, 'bundle', '--standalone')
            self.assertEqual(r.returncode, 1)
            self.assertIn('--standalone goes with --replication', r.stderr)
