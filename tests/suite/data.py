# -*- coding: utf-8 -*-
"""octavo data and inputs."""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from suite.common import ROOT, rust_octavo, RustSubmitPlay
from suite.analysis import run_helper


class DataFingerprint(unittest.TestCase):
    """data/HASHES.json records the exact data used for the analysis."""

    NOTE_JA = (
        'octavo data hash が作る。data/ は git に入らないので、'
        'これが「そのとき使ったデータ」の唯一の記録になる。'
    )
    NOTE_EN = (
        'Written by octavo data hash. data/ is not in git, '
        'so this is the only record of the data that was used.'
    )

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        (self.d / 'data' / 'raw').mkdir(parents=True)
        (self.d / 'data' / 'derived').mkdir()
        (self.d / 'data' / 'raw' / 'survey.csv').write_text('a,b\n1,2\n', encoding='utf-8')
        (self.d / 'data' / 'derived' / 'clean.csv').write_text('a\n1\n', encoding='utf-8')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CACHE_HOME=str(self.d / '.cache'))
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_scan_finds_files_and_skips_dotfiles(self):
        (self.d / 'data' / '.DS_Store').write_text('x', encoding='utf-8')
        r = self.run_octavo('data', 'hash')
        self.assertEqual(r.returncode, 0, r.stderr)
        doc = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))
        self.assertEqual(sorted(doc['files']), ['derived/clean.csv', 'raw/survey.csv'])

    def test_record_then_no_drift(self):
        r = self.run_octavo('data', 'hash')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('2 files', r.stdout)
        self.assertTrue((self.d / 'data' / 'HASHES.json').is_file())
        s = self.run_octavo('data', 'status')
        self.assertEqual(s.returncode, 0, s.stderr)
        self.assertIn('No drift', s.stdout)

    def test_the_note_is_english_but_an_older_japanese_one_is_kept(self):
        """Shared manifests use English, while an existing Japanese note is preserved."""
        self.assertEqual(self.run_octavo('data', 'hash').returncode, 0)
        p = self.d / 'data' / 'HASHES.json'
        self.assertEqual(json.loads(p.read_text(encoding='utf-8'))['_note'], self.NOTE_EN)
        body = json.loads(p.read_text(encoding='utf-8'))
        body['_note'] = self.NOTE_JA
        p.write_text(json.dumps(body, ensure_ascii=False), encoding='utf-8')
        self.assertEqual(self.run_octavo('data', 'hash').returncode, 0)
        self.assertEqual(json.loads(p.read_text(encoding='utf-8'))['_note'], self.NOTE_JA)

    def test_manifest_is_not_counted_as_data(self):
        self.assertEqual(self.run_octavo('data', 'hash').returncode, 0)
        doc = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))
        self.assertNotIn('HASHES.json', doc['files'])
        s = self.run_octavo('data', 'status')
        self.assertEqual(s.returncode, 0, s.stderr)
        self.assertIn('No drift', s.stdout)

    def test_changed_file_is_caught(self):
        self.assertEqual(self.run_octavo('data', 'hash').returncode, 0)
        (self.d / 'data' / 'raw' / 'survey.csv').write_text('a,b\n9,9\n', encoding='utf-8')
        s = self.run_octavo('data', 'status')
        self.assertEqual(s.returncode, 1)
        self.assertIn('[contents differ] raw/survey.csv', s.stdout)

    def test_missing_and_untracked_are_caught(self):
        self.assertEqual(self.run_octavo('data', 'hash').returncode, 0)
        (self.d / 'data' / 'raw' / 'survey.csv').unlink()
        (self.d / 'data' / 'raw' / 'new.csv').write_text('x\n', encoding='utf-8')
        s = self.run_octavo('data', 'status')
        self.assertEqual(s.returncode, 1)
        self.assertIn('[recorded but gone] raw/survey.csv', s.stdout)
        self.assertIn('[not recorded] raw/new.csv', s.stdout)

    def test_no_record_means_no_drift(self):
        s = self.run_octavo('data', 'status')
        self.assertEqual(s.returncode, 0, s.stderr)
        self.assertIn('Nothing recorded yet', s.stdout)
        c = self.run_octavo('check', '--json')
        item = {i['label']: i for i in json.loads(c.stdout)['items']}['data fingerprints']
        self.assertEqual(item['lines'], [])
        self.assertIn('nothing recorded', item['detail'])


class RustData(RustSubmitPlay):
    """`octavo data` and `octavo values --diff`, answered by the Rust octavo itself."""

    FILES = {'data/raw/survey.csv': 'a,b\n1,2\n', 'data/raw/a-b/x.csv': 'x', 'data/raw/a/y.csv': 'y' * 1500,
             'data/raw/日本 語.csv': 'j', 'data/raw/empty.csv': '', 'data/raw/.hidden/z': 'z', 'data/.DS_Store': 'x',
             'data/derived/clean.csv': 'c\n', 'data/raw/README.md': '# raw\n'}
    HASH, STATUS = ['data', 'hash'], ['data', 'status']

    @staticmethod
    def same_time(root: Path):
        p = root / 'data/HASHES.json'
        text = p.read_bytes().decode('utf-8')
        assert re.search(r'"_recorded": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d"', text), text
        p.write_bytes(re.sub(r'"_recorded": "[^"]*"', '"_recorded": "2026-01-02T03:04:05"', text).encode('utf-8'))

    @staticmethod
    def keep_cache(root: Path):
        """The kept hashes, put into the project so that they are compared."""
        name = hashlib.sha256(str(root).encode('utf-8')).hexdigest()[:16]
        text = (Path(os.environ['XDG_CACHE_HOME']) / 'octavo/hashes' / f'{name}.json').read_text(encoding='utf-8')
        (root / 'kept.json').write_text(re.sub(r'\d{19}', 'NS', text), encoding='utf-8')

    def test_record_and_compare(self):
        for lang in ('en', 'ja'):
            self.play([['data'], self.HASH, self.same_time, self.keep_cache, self.STATUS, ['data', '-c', 'octavo.toml'],
                       self.write('data/raw/survey.csv', 'a,b\n' + '9' * 1234567), self.remove('data/raw/a/y.csv'),
                       self.write('data/raw/new.csv', 'n'), self.STATUS, self.keep_cache, ['check'],
                       ['data', 'status', 'ignored', '--json'], self.HASH, self.same_time, self.STATUS],
                      lang, qmds={}, files=self.FILES)
        self.assertIn('8 -> 1,234,571 bytes', self.last[0][4][2])
        self.assertNotIn('.hidden', self.last[2]['data/HASHES.json'])

    def test_the_record_has_odd_contents(self):
        good = {'files': {'raw/survey.csv': {'sha256': 'x'}}, '_recorded': 5}
        note = re.search(r'const NOTE_JA: &str =\s*"(.*?)";', (ROOT / 'rust/src/dataset.rs').read_text(encoding='utf-8'), re.S)[1]
        ja = json.dumps({'_note': note, 'files': {}}, ensure_ascii=False)
        for text in ('{', '[]', '{"files": []}', '{"files": {}, "inputs": {"p": 1, "q": {"files": {}}}}', b'\xff',
                     json.dumps(good), json.dumps({**good, 'inputs': {'gone': {'files': {'a': {}}, 'commit': 'abc',
                                                                               'modified': True}}})):
            self.play([self.STATUS, self.HASH, self.same_time], qmds={},
                      files={'data/raw/survey.csv': 'a\r\nb', 'data/HASHES.json': text})
        self.play([self.HASH, self.same_time], qmds={}, files={'data/raw/s.csv': 'a', 'data/HASHES.json': ja})
        self.assertIn('octavo data hash が作る', self.last[2]['data/HASHES.json'])

    def test_no_data_and_derived_left_out(self):
        self.play([['data'], self.HASH, self.same_time, ['data']], qmds={})
        self.play([['data'], self.HASH, self.same_time, ['data']], qmds={}, files=self.FILES,
                  config='data_hash_derived = false\n')

    def test_a_linked_folder_is_not_gone_into(self):
        out = self.folder()
        (out / 'far.csv').write_text('far', encoding='utf-8')
        link = lambda root: (os.symlink(out, root / 'data/raw/link'), os.symlink(out / 'far.csv', root / 'data/raw/f.csv'))
        self.play([link, ['data'], ['check'], self.HASH, self.same_time], qmds={}, files={'data/raw/s.csv': 'a'})
        self.assertNotIn('link', self.last[2]['data/HASHES.json'])

    def test_inputs(self):
        cfg = '[inputs]\nprep = "other"\nlist = "~/none"\npacked = "../nowhere"\n'
        qmds = {'a.qmd': '---\ntitle: a\noctavo:\n  deps: ["prep:d/*.csv", "list:q.csv"]\n---\n'}
        files = {'other/d/one.csv': '1', 'other/d/two.csv': '22', 'other/unused.csv': 'u', 'data/raw/r.csv': 'r',
                 'inputs/packed/x': 'x'}
        show = ['data', 'inputs']
        for lang in ('en', 'ja'):
            self.play([show, [*show, '--json'], [*show, 'prep'], [*show, 'zzz'], self.HASH, self.same_time, self.STATUS,
                       self.write('other/d/one.csv', '3'), self.write('other/d/three.csv', '3'), self.STATUS],
                      lang, qmds=qmds, files=files, config=cfg)
            self.play([show, [*show, '--json']], lang, {'OCTAVO_INPUT_PREP': ' elsewhere '}, qmds=qmds, files=files,
                      config=cfg)
            self.play([show, [*show, '--json'], [*show, 'prep']], lang, qmds={})

    def test_an_input_that_is_a_project_in_git(self):
        other = self.folder()
        self.project(other / 'p', {'b.qmd': 'one'})
        self.repository(other / 'p')
        self.commit()(other / 'p')
        cfg = f'[inputs]\nprep = "{other / "p"}"\n'
        text = (other / 'p/octavo.toml').read_text(encoding='utf-8')
        put = lambda more: lambda root: (other / 'p/octavo.toml').write_text(text + more, encoding='utf-8')
        for lang in ('en', 'ja'):
            self.play([put(''), ['data', 'inputs'], ['data', 'inputs', '--json'], put('# more\n'), ['data', 'inputs'], self.HASH,
                       self.same_time, self.STATUS], lang, machine=('git',), config=cfg,
                      qmds={'a.qmd': '---\ntitle: a\noctavo:\n  deps: ["prep:analysis/b.qmd"]\n---\n'})
        self.assertIn('"modified": true', self.last[2]['data/HASHES.json'])
        self.assertIn('analysis/b.qmd', self.last[0][0][2])

    def test_track(self):
        gi = 'build/\ndata/raw/*\n!data/raw/README.md\ndata/derived/*\n\n*.log\n'
        t = ['data', 'track']
        for lang in ('en', 'ja'):
            for ignore in (gi, gi.replace('\n', '\r\n'), '', '*.csv\n', None):
                files = dict(self.FILES, **{'data/raw/a/b/c.csv': 'c', 'notes.txt': 'n'})
                if ignore is not None:
                    files['.gitignore'] = ignore
                self.play([self.repository, t, [*t, 'data/raw/survey.csv', 'data/raw/a/b/c.csv'],
                           [*t, 'data/raw/survey.csv'], [*t, 'data/derived/clean.csv', 'notes.txt', '../x', 'data/raw/no'],
                           [*t, 'data/raw/日本 語.csv']], lang, machine=('git',), qmds={}, files=files)
            self.play([[*t, 'data/raw/survey.csv']], lang, qmds={}, files=self.FILES)          # no git
        self.play([lambda root: (root / 'sub').mkdir(), [*t, 'data/raw/survey.csv', '-c', 'octavo.toml']], qmds={},
                  files=self.FILES)

    VALUES = {'a_n': 1523, 'x': 0.3419, 'same': 'text', 'fmt': {'value': 0.5, 'fmt': '.1f'}, '_session': {'r': 1}, 'gone': 1}

    def test_values_diff(self):
        now = {**self.VALUES, 'a_n': 1600, 'x': 0.34191, 'fmt': {'value': 0.57, 'fmt': '.1f'}, '新しい': [1, 2.5, 'x']}
        del now['gone']
        put = lambda v: self.write('assets/values/a.json', json.dumps(v))
        diff = ['values', '--diff']
        prev = 'assets/values/.values-prev.json'
        same_time = lambda root: self.write(prev, re.sub(r'\d{4}-\d\d-\d\dT[\d:]+', '2026-01-02T03:04:05',
                                                         (root / prev).read_text(encoding='utf-8')))(root)
        for lang in ('en', 'ja'):
            self.play([diff, self.RUN, same_time, diff, self.repository, self.commit(), self.git('tag', 'v1'), put(now), diff,
                       [*diff, 'v1'], ['values', '--diff=v1', '--unused', '--json'], [*diff, 'v9'], put(self.VALUES),
                       [*diff, 'HEAD'], ['values']], lang, machine=('git',),
                      qmds={'b.qmd': 'one'}, files={'assets/values/a.json': json.dumps(self.VALUES)})
            self.assertIn('1,523  ->  1,600', self.last[0][4][2])
            files = {'assets/values/a.json': '{"n": 1}'}
            self.play([[*diff, 'HEAD']], lang, machine=('git',), qmds={}, files=files)        # no repository
            self.play([[*diff, 'HEAD']], lang, qmds={}, files=files)             # no git
        out = self.folder()
        self.play([self.repository, self.commit(), [*diff, 'HEAD']], machine=('git',), qmds={},
                  config=f'values_dir = "{out}"\n')


class Inputs(unittest.TestCase):
    """Named inputs from other projects or folders."""

    DEPS = ['prep:data/derived/panel.csv']

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.top = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.top, ignore_errors=True)
        for name in [k for k in os.environ if k.startswith('OCTAVO_INPUT_')]:
            self.addCleanup(os.environ.__setitem__, name, os.environ.pop(name))
        self.prep = self.top / 'prep'
        (self.prep / 'data' / 'derived').mkdir(parents=True)
        (self.prep / 'data' / 'derived' / 'panel.csv').write_text('a\n1\n', encoding='utf-8')
        (self.prep / 'data' / 'derived' / 'unused.csv').write_text('z\n', encoding='utf-8')
        self.d = self.top / 'use'
        (self.d / 'analysis').mkdir(parents=True)
        (self.d / 'data' / 'raw').mkdir(parents=True)
        (self.d / 'data' / 'derived').mkdir()
        (self.d / 'data' / 'raw' / 'own.csv').write_text('b\n2\n', encoding='utf-8')
        (self.d / 'draft.md').write_text('# x\n', encoding='utf-8')
        (self.d / 'analysis' / 'model.qmd').write_text('---\ntitle: m\n---\n', encoding='utf-8')

    def write_cfg(self, deps=None, inputs: dict | None = None, more: str = '') -> None:
        deps_json = json.dumps(self.DEPS if deps is None else deps)
        inps = {'prep': '../prep'} if inputs is None else inputs
        inp_lines = '\n'.join(f'{k} = {json.dumps(v)}' for k, v in inps.items())
        text = (
            'lang = "en"\n'
            f'{more}'
            f'\n[inputs]\n{inp_lines}\n'
            f'\n[[analysis]]\nsrc = "analysis/model.qmd"\ndeps = {deps_json}\n'
        )
        (self.d / 'octavo.toml').write_text(text, encoding='utf-8')

    def cli(self, *argv, cwd: Path | None = None, extra_env: dict | None = None) -> tuple[int, str, str]:
        env = {k: v for k, v in os.environ.items() if not k.startswith('OCTAVO_INPUT_')}
        env.update(OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off', XDG_CACHE_HOME=str(self.top / 'cache'))
        if extra_env:
            env.update(extra_env)
        r = subprocess.run([str(rust_octavo()), *argv], cwd=cwd or self.d,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        return r.returncode, r.stdout, r.stderr

    # -- unmatched deps ---------------------------------------------------
    def test_deps_that_match_nothing_are_named(self):
        self.write_cfg(['data/raw/own.csv', 'data/raw/typo.csv', 'data/raw/nope*.csv',
                        'data/derived/*', 'data/gone/*', 'other:x.csv', 'prep:data/derived/zz.csv'])
        code, out, err = self.cli('analysis', '--json')
        self.assertEqual(code, 0, err)
        got = {(u['dep'], u['why']) for u in json.loads(out)['units'][0]['unmatched']}
        self.assertEqual(got, {('data/raw/typo.csv', 'nothing'), ('data/raw/nope*.csv', 'nothing'),
                               ('data/gone/*', 'nothing'), ('other:x.csv', 'no-input'),
                               ('prep:data/derived/zz.csv', 'nothing')})

    def test_everything_in_an_empty_folder_is_not_a_complaint(self):
        """A fresh project's template watches data/derived/* without complaining."""
        self.write_cfg(['data/raw/*', 'data/derived/*'])
        code, out, err = self.cli('analysis', '--json')
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads(out)['units'][0]['unmatched'], [])

    def test_check_and_the_status_say_which(self):
        self.write_cfg(['data/raw/typo.csv'])
        _, chk_out, _ = self.cli('check', '--json')
        row = next(i for i in json.loads(chk_out)['items'] if i['label'] == 'analysis inputs')
        self.assertFalse(row['ok'])
        self.assertFalse(row['fatal'])
        self.assertIn('data/raw/typo.csv', row['lines'][0])
        _, out, _ = self.cli('analysis')
        self.assertIn('data/raw/typo.csv: matches no file', out)
        _, jout, _ = self.cli('analysis', '--json')
        self.assertEqual(json.loads(jout)['units'][0]['unmatched'],
                         [{'dep': 'data/raw/typo.csv', 'why': 'nothing'}])

    def test_a_missing_input_folder_is_named(self):
        self.write_cfg(inputs={'prep': '../nowhere'})
        _, jout, _ = self.cli('analysis', '--json')
        self.assertEqual(json.loads(jout)['units'][0]['unmatched'],
                         [{'dep': 'prep:data/derived/panel.csv', 'why': 'no-folder'}])
        code, out, _ = self.cli('data', 'inputs')
        self.assertEqual(code, 1)
        self.assertIn('OCTAVO_INPUT_PREP', out)

    # -- declaration and resolution ---------------------------------------
    def test_a_dep_in_an_input_is_watched(self):
        self.write_cfg()
        code, _, err = self.cli('analysis', 'mark-fresh', 'analysis/model.qmd')
        self.assertEqual(code, 0, err)
        _, before_out, _ = self.cli('analysis', '--json')
        unit = json.loads(before_out)['units'][0]
        self.assertEqual(unit['unmatched'], [])
        self.assertFalse(unit['stale'])
        (self.prep / 'data/derived/panel.csv').write_text('a\n9\n', encoding='utf-8')
        _, after_out, _ = self.cli('analysis', '--json')
        self.assertTrue(json.loads(after_out)['units'][0]['stale'])

    def test_the_environment_moves_an_input(self):
        other = self.top / 'elsewhere'
        (other / 'data' / 'derived').mkdir(parents=True)
        (other / 'data' / 'derived' / 'panel.csv').write_text('a\n', encoding='utf-8')
        self.write_cfg()
        code, out, err = self.cli('data', 'inputs', '--json',
                                  extra_env={'OCTAVO_INPUT_PREP': str(other)})
        self.assertEqual(code, 0, err)
        row = json.loads(out)['inputs'][0]
        self.assertEqual(Path(row['path']).resolve(), other.resolve())
        self.assertTrue(row['from_env'])
        # Also verify the child process environment passed to quarto.
        tools = self.top / 'bin'
        tools.mkdir()
        seen = self.top / 'seen-env.txt'
        if os.name == 'nt':
            (tools / 'quarto.cmd').write_text(f'@echo %OCTAVO_INPUT_PREP%>"{seen}"\r\n', encoding='utf-8')
        else:
            q = tools / 'quarto'
            q.write_text(f'#!/bin/sh\nprintf "%s" "$OCTAVO_INPUT_PREP" > "{seen}"\n', encoding='utf-8')
            q.chmod(0o755)
        path_env = f'{tools}{os.pathsep}{os.environ.get("PATH", "")}'
        code, _, err = self.cli('analysis', 'run', '--force',
                                extra_env={'PATH': path_env, 'OCTAVO_INPUT_PREP': str(other)})
        self.assertEqual(code, 0, err)
        self.assertEqual(Path(seen.read_text(encoding='utf-8').strip()).resolve(), other.resolve())
        code, _, err = self.cli('analysis', 'run', '--force', extra_env={'PATH': path_env})
        self.assertEqual(code, 0, err)
        self.assertEqual(Path(seen.read_text(encoding='utf-8').strip()).resolve(), self.prep.resolve())

    def test_a_copy_inside_the_project_comes_first(self):
        """Replication package layout: an in-project copy takes precedence over ../prep."""
        (self.d / 'inputs' / 'prep').mkdir(parents=True)
        self.write_cfg()
        code, out, err = self.cli('data', 'inputs', 'prep')
        self.assertEqual(code, 0, err)
        self.assertEqual(Path(out.strip()).resolve(), (self.d / 'inputs' / 'prep').resolve())

    def test_names_that_could_be_a_drive_are_refused(self):
        self.write_cfg(inputs={'c': '../prep'})
        code, _, err = self.cli('data', 'inputs')
        self.assertEqual(code, 1)
        self.assertIn('two or more letters', err)
        # Drive-letter paths are treated as plain paths, not named inputs.
        self.write_cfg(deps=['C:/data/x.csv', 'prep:data/derived/panel.csv', 'other:data/x.csv'])
        code, out, err = self.cli('analysis', '--json')
        self.assertEqual(code, 0, err)
        got = {(u['dep'], u['why']) for u in json.loads(out)['units'][0]['unmatched']}
        self.assertEqual(got, {('C:/data/x.csv', 'nothing'), ('other:data/x.csv', 'no-input')})

    def test_the_cli_prints_one_folder_for_the_helper(self):
        self.write_cfg()
        code, out, err = self.cli('data', 'inputs', 'prep')
        self.assertEqual(code, 0, err)
        self.assertEqual(Path(out.strip()).resolve(), self.prep.resolve())
        code, _, err = self.cli('data', 'inputs', 'nope')
        self.assertEqual(code, 1)
        self.assertIn('nope', err)
        code, out, err = self.cli('data', 'inputs', '--json')
        self.assertEqual(code, 0, err)
        row = json.loads(out)['inputs'][0]
        self.assertEqual((row['name'], row['exists'], row['project'], row['env']),
                         ('prep', True, False, 'OCTAVO_INPUT_PREP'))

    def test_a_stale_analysis_in_the_other_project_is_reported_not_run(self):
        (self.prep / 'analysis').mkdir()
        (self.prep / 'analysis' / 'clean.qmd').write_text('---\ntitle: c\n---\n', encoding='utf-8')
        (self.prep / 'octavo.toml').write_text('lang = "en"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        self.write_cfg()
        tools = self.top / 'bin'
        tools.mkdir()
        ran = self.top / 'quarto-ran'
        if os.name == 'nt':
            (tools / 'quarto.cmd').write_text(
                f'@if "%1"=="render" (echo ran>"{ran}" & exit /b 1)\r\n@echo 1.5.0\r\n', encoding='utf-8')
        else:
            q = tools / 'quarto'
            q.write_text(f'#!/bin/sh\nif [ "$1" = render ]; then echo ran > "{ran}"; exit 1; fi\necho 1.5.0\n',
                         encoding='utf-8')
            q.chmod(0o755)
        code, out, err = self.cli('analysis',
                                  extra_env={'PATH': f'{tools}{os.pathsep}{os.environ.get("PATH", "")}'})
        self.assertEqual(code, 0, err)
        self.assertFalse(ran.exists())
        self.assertIn('analysis/clean.qmd there has changed', out)

    # -- fingerprints -----------------------------------------------------
    def test_the_record_holds_only_the_input_files_in_deps(self):
        self.write_cfg()
        code, out, err = self.cli('data', 'hash')
        self.assertEqual(code, 0, err)
        self.assertIn('2 files', out)
        doc = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))
        self.assertEqual(doc['inputs']['prep']['path'], '../prep')
        self.assertEqual(list(doc['inputs']['prep']['files']), ['data/derived/panel.csv'])
        code, _, err = self.cli('data', 'status')
        self.assertEqual(code, 0, err)
        (self.prep / 'data/derived/panel.csv').write_text('a\n1\n2\n', encoding='utf-8')
        code, out, _ = self.cli('data', 'status')
        self.assertEqual(code, 1)
        self.assertIn('[contents differ] prep:data/derived/panel.csv', out)

    @unittest.skipUnless(shutil.which('git'), 'git is required')
    def test_the_commit_of_the_other_project_is_recorded(self):
        def git(*a):
            subprocess.run(['git', '-C', str(self.prep), '-c', 'user.name=t', '-c', 'user.email=t@example.com',
                            *a], check=True, capture_output=True)
        git('init', '-q')
        (self.prep / 'README.md').write_text('x\n', encoding='utf-8')
        git('add', 'README.md')
        git('commit', '-q', '-m', 'one')
        self.write_cfg()
        code, _, err = self.cli('data', 'hash')
        self.assertEqual(code, 0, err)
        row = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))['inputs']['prep']
        self.assertRegex(row['commit'], r'^[0-9a-f]{40}$')
        self.assertNotIn('modified', row)

    def test_derived_data_can_be_left_out_of_the_record(self):
        (self.d / 'data' / 'derived' / 'made.csv').write_text('m\n', encoding='utf-8')
        self.write_cfg()
        self.assertEqual(self.cli('data', 'hash')[0], 0)
        doc = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))
        self.assertIn('derived/made.csv', doc['files'])
        self.write_cfg(more='data_hash_derived = false\n')
        (self.d / 'data' / 'derived' / 'made.csv').write_text('changed\n', encoding='utf-8')
        code, out, _ = self.cli('data', 'status')
        self.assertEqual(code, 0, out)
        self.assertIn('No drift', out)
        self.assertEqual(self.cli('data', 'hash')[0], 0)
        doc2 = json.loads((self.d / 'data' / 'HASHES.json').read_text(encoding='utf-8'))
        self.assertEqual(sorted(doc2['files']), ['raw/own.csv'])

    def test_check_does_not_reread_files_that_have_not_changed(self):
        self.write_cfg()
        self.assertEqual(self.cli('data', 'hash')[0], 0)
        cache_files = list((self.top / 'cache' / 'octavo' / 'hashes').glob('*.json'))
        self.assertEqual(len(cache_files), 1)
        cache_file = cache_files[0]
        cached = json.loads(cache_file.read_text(encoding='utf-8'))
        own_key = str((self.d / 'data' / 'raw' / 'own.csv').resolve())
        real_sha = cached[own_key][2]
        # Poison cached digest without changing size/mtime: octavo check trusts the cache.
        cached[own_key][2] = '0' * 64
        cache_file.write_text(json.dumps(cached), encoding='utf-8')
        _, chk_out, _ = self.cli('check', '--json')
        item = {i['label']: i for i in json.loads(chk_out)['items']}['data fingerprints']
        self.assertEqual(item['lines'], ['[contents differ] raw/own.csv'])
        # Changing the file size causes check to re-read and refresh the cache entry.
        (self.d / 'data' / 'raw' / 'own.csv').write_text('b\n2\n3\n', encoding='utf-8')
        _, chk_out2, _ = self.cli('check', '--json')
        item2 = {i['label']: i for i in json.loads(chk_out2)['items']}['data fingerprints']
        self.assertEqual(item2['lines'], ['[contents differ] raw/own.csv'])
        refreshed = json.loads(cache_file.read_text(encoding='utf-8'))
        self.assertNotEqual(refreshed[own_key][2], '0' * 64)
        # Restore content and poison cache again: octavo data status always re-reads all files.
        (self.d / 'data' / 'raw' / 'own.csv').write_text('b\n2\n', encoding='utf-8')
        st = (self.d / 'data' / 'raw' / 'own.csv').stat()
        refreshed[own_key] = [st.st_size, st.st_mtime_ns, '0' * 64]
        cache_file.write_text(json.dumps(refreshed), encoding='utf-8')
        code, status_out, _ = self.cli('data', 'status')
        self.assertEqual(code, 0, status_out)
        self.assertEqual(json.loads(cache_file.read_text(encoding='utf-8'))[own_key][2], real_sha)

    # -- helpers ----------------------------------------------------------
    def test_the_python_helper_finds_the_file(self):
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.prep)}):
            r = run_helper(self.d, 'print(ov_input("prep", "data/derived/panel.csv"))\n'
                                   'print(ov_input("prep"))\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([Path(x).resolve() for x in r.stdout.split()],
                         [(self.prep / 'data/derived/panel.csv').resolve(), self.prep.resolve()])
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.prep)}):
            r = run_helper(self.d, 'ov_input("prep", "data/derived/zz.csv")\n')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("has no data/derived/zz.csv", r.stderr)
        with unittest.mock.patch.dict(os.environ, {'OCTAVO_INPUT_PREP': str(self.top / 'nowhere')}):
            r = run_helper(self.d, 'ov_input("prep")\n')
        self.assertIn('OCTAVO_INPUT_PREP', r.stderr)

    def test_the_python_helper_reads_a_copy_in_the_package(self):
        (self.d / 'inputs' / 'prep').mkdir(parents=True)
        (self.d / 'inputs' / 'prep' / 'x.csv').write_text('x\n', encoding='utf-8')
        r = run_helper(self.d, 'print(ov_input("prep", "x.csv"))\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Path(r.stdout.strip()).resolve(), (self.d / 'inputs/prep/x.csv').resolve())

    @unittest.skipUnless(shutil.which('Rscript'), 'R is required')
    def test_the_r_helper_finds_the_file(self):
        helper = ROOT / 'templates' / 'analysis' / 'common' / 'analysis' / 'octavo.R'
        code = (f'source("{helper.as_posix()}"); cat(ov_input("prep", "data/derived/panel.csv"), "\\n"); '
                'cat(tryCatch(ov_input("prep", "zz.csv"), error = function(e) conditionMessage(e)), "\\n"); '
                'cat(tryCatch(ov_input("other"), error = function(e) conditionMessage(e)), "\\n")')
        env = {**os.environ, 'OCTAVO_ROOT': str(self.d), 'OCTAVO_INPUT_PREP': str(self.prep),
               'PATH': os.pathsep.join(p for p in os.environ.get('PATH', '').split(os.pathsep)
                                       if not (Path(p) / 'octavo').exists()
                                       or Path(shutil.which('Rscript')).parent == Path(p))}
        r = subprocess.run(['Rscript', '-e', code], cwd=str(self.d), env=env, capture_output=True,
                           text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.strip().split('\n')
        self.assertEqual(Path(lines[0].strip()).resolve(), (self.prep / 'data/derived/panel.csv').resolve())
        self.assertIn('has no zz.csv', lines[1])
        self.assertIn('OCTAVO_INPUT_OTHER', lines[2])

    # -- replication package ----------------------------------------------
    def test_the_package_takes_input_files_only_when_asked(self):
        (self.prep / 'analysis').mkdir()
        (self.prep / 'analysis' / 'clean.qmd').write_text('---\ntitle: c\n---\n', encoding='utf-8')
        (self.prep / 'data' / 'HASHES.json').write_text('{"files": {}}\n', encoding='utf-8')
        (self.prep / 'octavo.toml').write_text('lang = "en"\nanalysis = ["analysis/*.qmd"]\n', encoding='utf-8')
        self.write_cfg()
        self.assertEqual(self.cli('data', 'hash')[0], 0)
        without = self.top / 'without'
        code, report, err = self.cli('bundle', '--replication', '--dir', '--out', str(without))
        self.assertEqual(code, 0, report + err)
        self.assertFalse((without / 'inputs/prep/data/derived/panel.csv').exists())
        self.assertTrue((without / 'inputs/prep/analysis/clean.qmd').is_file())
        self.assertTrue((without / 'inputs/prep/data/HASHES.json').is_file())
        self.assertIn('prep', json.loads((without / 'data/HASHES.json').read_text(encoding='utf-8'))['inputs'])
        self.assertTrue(any('--with-raw-data' in line and 'prep' in line for line in report.splitlines()), report)
        self.assertIn('inputs/prep/', (without / 'README.md').read_text(encoding='utf-8'))
        with_raw = self.top / 'with'
        code, out2, err2 = self.cli('bundle', '--replication', '--dir', '--out', str(with_raw), '--with-raw-data')
        self.assertEqual(code, 0, out2 + err2)
        self.assertTrue((with_raw / 'inputs/prep/data/derived/panel.csv').is_file())
        self.assertFalse((with_raw / 'inputs/prep/data/derived/unused.csv').exists())
        # Inside the package, the input resolves to the bundled copy.
        code, inp_out, inp_err = self.cli('data', 'inputs', 'prep', cwd=with_raw)
        self.assertEqual(code, 0, inp_err)
        self.assertEqual(Path(inp_out.strip()).resolve(), (with_raw / 'inputs/prep').resolve())


class DataTrack(unittest.TestCase):
    """octavo data track lets chosen files under data/ through .gitignore."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.p = self.d / 'p'
        r = self.run_octavo('init', str(self.p), cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.p,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_a_file_under_data_is_let_through_gitignore(self):
        (self.p / 'data/raw/sub').mkdir(parents=True, exist_ok=True)
        (self.p / 'data/raw/x.csv').write_text('a,b\n', encoding='utf-8')
        (self.p / 'data/raw/sub/y.csv').write_text('c\n', encoding='utf-8')
        r = self.run_octavo('data', 'track', 'data/raw/x.csv', 'data/raw/sub/y.csv')
        self.assertEqual(r.returncode, 0, r.stderr)
        gi = (self.p / '.gitignore').read_text(encoding='utf-8').splitlines()
        for want in ('!data/raw/x.csv', '!data/raw/sub/', 'data/raw/sub/*', '!data/raw/sub/y.csv'):
            self.assertIn(want, gi)
        r2 = self.run_octavo('data', 'track', 'data/raw/x.csv')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        gi2 = (self.p / '.gitignore').read_text(encoding='utf-8').splitlines()
        self.assertEqual(gi2.count('!data/raw/x.csv'), 1)          # not written twice
        if shutil.which('git'):
            subprocess.run(['git', 'init', '-q'], cwd=self.p, check=True)
            for f in ('data/raw/x.csv', 'data/raw/sub/y.csv'):
                chk = subprocess.run(['git', 'check-ignore', '-q', f], cwd=self.p)
                self.assertEqual(chk.returncode, 1, f)             # not ignored
            (self.p / 'data/raw/z.csv').write_text('z\n', encoding='utf-8')
            self.assertEqual(subprocess.run(['git', 'check-ignore', '-q', 'data/raw/z.csv'],
                                            cwd=self.p).returncode, 0)

    def test_a_file_outside_data_is_refused(self):
        (self.p / 'notes.txt').write_text('x', encoding='utf-8')
        r = self.run_octavo('data', 'track', 'notes.txt')
        self.assertEqual(r.returncode, 1)
        self.assertIn('not under data/raw or data/derived', r.stderr)
