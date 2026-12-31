# -*- coding: utf-8 -*-
"""Writing rules, revising, locked text, translations."""
from __future__ import annotations

import json
import os
import random
import re
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

from suite.common import ded, ROOT, rust_octavo, RustWriting
from suite.extension import PreviewContract
from suite.submitting import RustReview


class Translations(unittest.TestCase):
    """Language versions docs/<name>/<name>.<lang>.md: registered as variants and tracked per section."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--with', 'paper=pp', '--example', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.cfgp = self.root / 'octavo.toml'
        self.main = self.root / 'docs/pp/pp.md'

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def add(self, lang='en'):
        r = self.run_octavo('new', 'paper', 'pp', '--lang', lang, '--example')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_new_with_another_language_adds_the_version_beside_it(self):
        self.add('en')
        other = self.root / 'docs/pp/pp.en.md'
        self.assertTrue(other.is_file())
        self.assertTrue((self.root / 'docs/pp/appendix.en.md').is_file())
        self.assertIn('lang: en', other.read_text(encoding='utf-8'))
        docs = {d['name']: d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']}
        doc = docs['pp.en']
        self.assertEqual((doc['translation_of'], doc['lang']), ('pp', 'en'))
        self.assertEqual(Path(doc['appendix']).resolve(), (self.root / 'docs/pp/appendix.en.md').resolve())
        cfg_en = {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--doc', 'pp.en', '--json').stdout)['settings']}
        cfg_ja = {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--doc', 'pp', '--json').stdout)['settings']}
        self.assertEqual(cfg_en['lang'], 'en')
        self.assertEqual(cfg_en['reference_section_title'], 'References')
        self.assertEqual(cfg_ja['lang'], 'ja')
        rb = self.run_octavo('build', 'pp.en', '--to', 'pdf', '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(rb.returncode, 0, rb.stdout + rb.stderr)
        out = Path(json.loads(rb.stdout)['results'][0]['outputs'][0]).resolve()
        self.assertEqual(out.parent, (self.root / 'build/pdf/pp.en').resolve())

    def test_the_main_manuscript_can_be_english(self):
        root = self.d / 'q'
        self.assertEqual(self.run_octavo('init', str(root), '--lang', 'en', '--with', 'paper=pp', '--example', cwd=self.d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'pp', '--lang', 'ja', cwd=root).returncode, 0)
        docs = {d['name']: d for d in json.loads(self.run_octavo('documents', '--json', cwd=root).stdout)['documents']}
        self.assertEqual(docs['pp.ja']['translation_of'], 'pp')
        cfg_ja = {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--doc', 'pp.ja', '--json', cwd=root).stdout)['settings']}
        self.assertEqual(cfg_ja['reference_section_title'], '参考文献')

    def test_outputs_are_inherited_and_the_language_settings_are_not(self):
        text = re.sub(r'(?m)^outputs:.*\n', '', self.main.read_text(encoding='utf-8'))
        self.main.write_text(text.replace('---\n', '---\noutputs: [pdf, word]\nchar_limit: 20000\n', 1),
                             encoding='utf-8')
        self.add('en')
        docs = {d['name']: d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']}
        self.assertEqual(docs['pp.en']['outputs'], ['pdf', 'word'])
        cfg_en = {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--doc', 'pp.en', '--json').stdout)['settings']}
        self.assertIsNone(cfg_en['char_limit'])

    def test_status_mark_and_a_later_change(self):
        self.add('en')
        r1 = self.run_octavo('translation', 'pp', '--json')
        r2 = self.run_octavo('translation', 'pp.en', '--json')
        self.assertEqual((r1.returncode, r2.returncode), (0, 0))
        d1, d2 = json.loads(r1.stdout), json.loads(r2.stdout)
        self.assertEqual((d1['main'], d1['other']), (d2['main'], d2['other']))
        rows = d1['sections']
        self.assertTrue(rows)
        self.assertTrue(all(r['state'] == 'unsynced' for r in rows))
        rm = self.run_octavo('translation', 'pp', '--mark')
        self.assertEqual(rm.returncode, 0, rm.stderr)
        self.assertIn(f'{len(rows)} sections', rm.stdout)
        self.assertTrue((self.root / 'docs/pp/translation.json').is_file())
        synced = json.loads(self.run_octavo('translation', 'pp', '--json').stdout)['sections']
        self.assertTrue(all(r['state'] == 'synced' for r in synced))
        text = self.main.read_text(encoding='utf-8')
        i = text.index('{#sec-intro}')
        j = text.index('\n', i)
        self.main.write_text(text[:j + 1] + '\n加えた文。[@newkey] と {{n_new}} と @fig-new。\n' + text[j + 1:],
                             encoding='utf-8')
        rows = {r['key']: r for r in json.loads(self.run_octavo('translation', 'pp', '--json').stdout)['sections']}
        self.assertEqual(rows['sec-intro']['state'], 'main-changed')
        self.assertEqual(rows['sec-intro']['differs']['cites'], {'main_only': ['newkey'], 'other_only': []})
        self.assertEqual(rows['sec-intro']['differs']['values'], {'main_only': ['n_new'], 'other_only': []})
        self.assertEqual(rows['sec-intro']['differs']['refs'], {'main_only': ['fig-new'], 'other_only': []})
        self.assertEqual(rows['sec-analysis']['state'], 'synced')
        items = {i['label']: i for i in json.loads(self.run_octavo('check', '--json').stdout)['items']}
        self.assertTrue(any('sec-intro' in line for line in items['other languages']['lines']))
        rp = self.run_octavo('translation', 'pp', '--print', 'sec-intro')
        self.assertEqual(rp.returncode, 0, rp.stderr)
        self.assertIn('加えた文', rp.stdout)
        self.assertIn('--mark sec-intro', rp.stdout)
        self.assertEqual(self.run_octavo('translation', 'pp', '--mark', 'sec-intro').returncode, 0)
        rows = {r['key']: r for r in json.loads(self.run_octavo('translation', 'pp', '--json').stdout)['sections']}
        self.assertEqual(rows['sec-intro']['state'], 'synced')
        bad = self.run_octavo('translation', 'pp', '--mark', 'sec-nowhere')
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn('sec-nowhere', bad.stderr)

    def test_a_section_in_one_manuscript_only(self):
        self.add('en')
        other = self.root / 'docs/pp/pp.en.md'
        other.write_text(other.read_text(encoding='utf-8') + '\n# Extra {#sec-extra-en}\n\nMore.\n',
                         encoding='utf-8')
        rows = {r['key']: r for r in json.loads(self.run_octavo('translation', 'pp', '--json').stdout)['sections']}
        self.assertEqual(rows['sec-extra-en']['state'], 'only-other')

    def test_the_cli_and_its_json(self):
        self.add('en')
        r = self.run_octavo('translation', 'pp.en', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual((got['main'], got['other'], got['lang']), ('pp', 'pp.en', 'en'))
        ts = (ROOT / 'vscode-extension/src/translation.ts').read_text(encoding='utf-8')
        fields = PreviewContract.fields(self, 'TranslationReport', ROOT / 'vscode-extension/src/translation.ts')
        self.assertLessEqual(fields, set(got))
        sec = got['sections'][0]
        self.assertLessEqual(PreviewContract.fields(self, 'TranslationSection',
                                                    ROOT / 'vscode-extension/src/translation.ts')
                             - {'main_only', 'other_only'}, set(sec))
        self.assertTrue(all(set(v) == {'main_only', 'other_only'} for s in got['sections']
                            for v in s['differs'].values()))
        side = next(s['main'] for s in got['sections'] if s['main'])
        self.assertLessEqual(PreviewContract.fields(self, 'TranslationSide',
                                                    ROOT / 'vscode-extension/src/translation.ts'), set(side))
        self.assertIn("'translation'", ts)
        docs = {d['name']: d for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']}
        self.assertEqual((docs['pp.en']['translation_of'], docs['pp.en']['lang']), ('pp', 'en'))
        self.assertIsNone(docs['pp']['translation_of'])

    def test_a_figure_in_the_manuscripts_language_and_both_build(self):
        self.add('en')
        fig = self.root / 'assets/figures'
        (fig / 'trend.en.pdf').write_bytes((fig / 'trend.pdf').read_bytes())
        r = self.run_octavo('build', 'pp', 'pp.en', '--to', 'pdf', '--compile',
                            '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        en_typ = (self.root / 'build/pdf/pp.en/body.typ').read_text(encoding='utf-8')
        ja_typ = (self.root / 'build/pdf/pp/body.typ').read_text(encoding='utf-8')
        self.assertIn('trend.en.pdf', en_typ)
        self.assertIn('trend.pdf', ja_typ)
        self.assertNotIn('trend.en.pdf', ja_typ)
        self.assertTrue((self.root / 'build/pdf/pp.pdf').is_file())
        self.assertTrue((self.root / 'build/pdf/pp.en.pdf').is_file())


class WritingRules(unittest.TestCase):
    """octavo writing: listing of writing rules and phrase bank files."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        self.root.mkdir()
        (self.root / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        self.home = self.d / 'conf'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def put(self, base, rel, text):
        p = base / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def test_project_files_override_the_users(self):
        rule = '---\ntitle: 文体\nlang: ja\napplies: [paper]\n---\n\n## 一文一義\n\n規則: …\n\n## 受け身\n\n規則: …\n'
        self.put(self.home / 'octavo/writing', 'rules/style.md', '## 古い\n')
        self.put(self.home / 'octavo/writing', 'phrases/review.md', '## 流れ\n\n- 〈現象〉は…\n')
        self.put(self.root / 'writing', 'rules/style.md', rule)
        self.put(self.root / 'writing', 'rules/README.md', '# これは数えない\n')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.home))
        r = subprocess.run([str(rust_octavo()), 'writing', '--json'], cwd=self.root,
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual([(f['title'], f['where'], f['entries'], f['applies']) for f in got['rules']],
                         [('文体', 'project', 2, ['paper'])])
        self.assertEqual([(f['where'], f['entries']) for f in got['phrases']], [('user', 1)])


class WritingPacks(unittest.TestCase):
    """octavo writing packs: layering (extends, config, front matter), sections, writing_off, --print."""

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
        self.home = self.d / 'conf'
        w = self.home / 'octavo' / 'writing'
        self._put(w / 'academic-en' / 'pack.md', '---\ntitle: General\n---\n')
        self._put(w / 'academic-en' / 'rules' / 'core.md',
                  '---\ntitle: Core\nlang: en\n---\n\n## One claim per sentence\n\nRule: one.\n\n'
                  '```\n## not an entry\n```\n\n## Active voice\n\nRule: active.\n')
        self._put(w / 'academic-en' / 'rules' / 'slides.md',
                  '---\napplies: [slides]\n---\n\n## Short bullets\n\nRule: short.\n')
        self._put(w / 'academic-en' / 'rules' / 'ja.md', '---\nlang: ja\n---\n\n## 一文一義\n\n規則: …\n')
        self._put(w / 'academic-en' / 'phrases' / 'intro.md',
                  '---\nsection: introduction\n---\n\n## Gap\n\n- Little is known about 〈x〉.\n')
        self._put(w / 'polisci' / 'pack.md', '---\nextends: academic-en\nsections: [case-selection]\n---\n')
        self._put(w / 'polisci' / 'rules' / 'causal.md', '## Causal words\n\nRule: careful.\n')
        self._put(w / 'polisci' / 'phrases' / 'results.md',
                  '---\nsection: [results, discussion]\n---\n\n## Effect\n\n- A one-unit increase …\n')
        self._put(w / 'polisci' / 'phrases' / 'cases.md',
                  '---\nsection: case-selection\n---\n\n## Picking\n\n- We select …\n')
        self._put(w / 'apsr' / 'rules' / 'house.md', '## APSR\n\nRule: apsr.\n')
        self._put(self.root / 'notes' / 'writing' / 'rules' / 'mine.md', '## Mine\n\nRule: mine.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Introduction\n\nText.\n\n'
                            '# Data and Methods\n\nText.\n\n# Results\n\n## Main table\n\n'
                            'Text.\n\n# Robustness {.appendix}\n\nText.\n', encoding='utf-8')

    def _put(self, p: Path, text: str):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        u = self.d / 'u'
        u.mkdir(exist_ok=True)
        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('OCTAVO_', 'XDG_'))
        }
        e.update(
            HOME=str(u),
            USERPROFILE=str(u),
            XDG_CONFIG_HOME=str(self.home),
            XDG_CACHE_HOME=str(self.d / 'cache'),
            REFOLIO_CONFIG=str(self.d / 'shared' / 'env'),
            OCTAVO_LANG='en',
            OCTAVO_FONTS_FETCH='off',
        )
        return subprocess.run(
            [str(rust_octavo()), *args],
            cwd=cwd or self.root,
            capture_output=True,
            text=True,
            encoding='utf-8',
            env=e,
        )

    def test_without_a_choice_every_pack_is_used_extends_first_local_last(self):
        r = self.run_octavo('writing', '--for', 'mypaper', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        sel = json.loads(r.stdout)
        self.assertEqual(sel['packs'], ['academic-en', 'apsr', 'polisci', 'local'])
        used = [f['id'] for f in sel['files'] if f['used']]
        self.assertEqual(used, ['academic-en/core', 'apsr/house', 'polisci/causal', 'local/mine'])
        skipped = {f['id']: f['skipped'] for f in sel['files'] if not f['used']}
        self.assertEqual(skipped, {'academic-en/slides': 'applies', 'academic-en/ja': 'lang',
                                   'academic-en/intro': 'section', 'polisci/results': 'section',
                                   'polisci/cases': 'section'})

    def test_the_project_and_the_manuscript_choose_the_manuscript_wins(self):
        self.assertEqual(self.run_octavo('config', 'set', 'writing', 'apsr').returncode, 0)
        sel = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)
        self.assertEqual(sel['packs'], ['apsr', 'local'])
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('lang: en\n', 'lang: en\nwriting: [polisci]\n'),
                            encoding='utf-8')
        sel2 = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)
        self.assertEqual(sel2['packs'], ['academic-en', 'polisci', 'local'])  # extends comes before child
        self.assertTrue(sel2['chosen_here'])
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('lang: en\n', 'lang: en\nwriting_off: [x]\n'),
                            encoding='utf-8')
        sel3 = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)
        self.assertIn('nothing', ' '.join(sel3['warnings']))

    def test_items_turned_off_in_the_project_and_the_manuscript_add_up(self):
        self.assertEqual(self.run_octavo('config', 'set', 'writing_off', 'academic-en/core#active-voice').returncode, 0)
        self.src.write_text(
            self.src.read_text(encoding='utf-8').replace('lang: en\n', 'lang: en\nwriting_off: [local/mine]\n'),
            encoding='utf-8',
        )
        r = self.run_octavo('writing', '--for', 'mypaper', '--print', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        sel = json.loads(r.stdout)
        self.assertEqual(sel['off'], ['academic-en/core#active-voice', 'local/mine'])
        self.assertNotIn('local/mine', [f['id'] for f in sel['files'] if f['used']])
        text = sel['text']
        self.assertIn('One claim per sentence', text)
        self.assertNotIn('Active voice', text)
        self.assertIn('## not an entry', text)  # fenced code stays part of the preceding entry
        self.assertEqual(sel['warnings'], [])

    def test_a_section_brings_its_phrases_and_the_order_is_general_first(self):
        r = self.run_octavo('writing', '--for', 'mypaper', '--section', 'results', '--print', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        sel = json.loads(r.stdout)
        used = [f['id'] for f in sel['files'] if f['used']]
        self.assertIn('polisci/results', used)
        self.assertNotIn('academic-en/intro', used)
        r_case = self.run_octavo('writing', '--for', 'mypaper', '--section', 'case-selection', '--json')
        self.assertIn('polisci/cases', [f['id'] for f in json.loads(r_case.stdout)['files'] if f['used']])
        text = sel['text']
        self.assertLess(text.index('One claim'), text.index('Causal words'))
        self.assertLess(text.index('Causal words'), text.index('Mine'))
        self.assertLess(text.index('Mine'), text.index('A one-unit increase'))  # phrases follow rules
        self.assertNotEqual(self.run_octavo('writing', '--for', 'mypaper', '--section', 'resluts').returncode, 0)

    def test_unknown_sections_in_files_are_reported(self):
        self._put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'typo.md',
                  '---\nsection: resluts\n---\n\n## X\n')
        r = self.run_octavo('writing', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertTrue(any('resluts' in w for w in got['warnings']))
        self.assertEqual([p['name'] for p in got['packs']], ['academic-en', 'apsr', 'polisci', 'local'])
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        row = next(i for i in chk['items'] if i['label'] == 'writing rules')
        self.assertFalse(row['ok'])
        self.assertFalse(row['fatal'])

    def test_the_cli_reads_the_file_and_line(self):
        text = self.src.read_text(encoding='utf-8')
        n = text.split('\n').index('# Results') + 3
        r = self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--print', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual((got['doc'], got['section'], got['heading']), ('mypaper', 'results', 'Results'))
        self.assertIn('A one-unit increase', got['text'])
        for k in ('packs', 'chosen', 'chosen_here', 'sections', 'off', 'files', 'warnings'):
            self.assertIn(k, got)
        f = got['files'][0]
        for k in ('id', 'pack', 'kind', 'path', 'title', 'used', 'skipped', 'items', 'where'):
            self.assertIn(k, f)
        self.assertLessEqual({'title', 'slug', 'line', 'id', 'off', 'aliases', 'stage', 'scope', 'sections',
                              'skipped'}, set(f['items'][0]))

    def test_the_extension_reads_keys_the_cli_writes(self):
        ts = ROOT / 'vscode-extension' / 'src' / 'writing.ts'
        fields = lambda name: PreviewContract.fields(self, name, ts)
        r = self.run_octavo('writing', '--for', 'mypaper', '--all', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertLessEqual(fields('WritingReport') - {'text'}, set(got) | {'heading'})
        self.assertLessEqual(fields('WritingFile'), set(got['files'][0]))
        self.assertLessEqual(fields('WritingItem'), set(got['files'][0]['items'][0]))
        r2 = self.run_octavo('writing', '--json')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        packs = json.loads(r2.stdout)
        self.assertLessEqual(fields('PacksReport'), set(packs))
        self.assertLessEqual(fields('PackInfo'), set(packs['packs'][0]))

    def test_config_and_front_matter_take_lists(self):
        cfg = lambda: {s['key']: s['value'] for s in json.loads(self.run_octavo('config', '--json').stdout)['settings']}
        self.assertEqual(self.run_octavo('config', 'set', 'writing', 'academic-en, polisci').returncode, 0)
        self.assertEqual(cfg()['writing'], ['academic-en', 'polisci'])
        self.assertEqual(self.run_octavo('config', 'unset', 'writing').returncode, 0)
        self.assertIsNone(cfg()['writing'])
        self.assertEqual(self.run_octavo('config', 'set', '--doc', 'mypaper', 'writing', 'apsr;polisci').returncode, 0)
        self.assertIn('writing: [apsr, polisci]', self.src.read_text(encoding='utf-8'))
        self.assertEqual(json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)['packs'],
                         ['apsr', 'academic-en', 'polisci', 'local'])
        self.assertEqual(self.run_octavo('config', 'set', '--doc', 'mypaper', 'writing', 'none').returncode, 0)
        self.assertEqual(json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)['packs'],
                         ['academic-en', 'apsr', 'polisci', 'local'])

    def test_the_older_flat_files_still_work(self):
        got = json.loads(self.run_octavo('writing', '--json').stdout)
        self.assertEqual([(f['pack'], f['title']) for f in got['rules'] if f['pack'] == 'local'],
                         [('local', 'mine')])

    def test_a_missing_extends_is_reported_even_without_a_choice(self):
        w = self.home / 'octavo' / 'writing'
        self._put(w / 'polisci' / 'pack.md', '---\nextends: [academic-en, nosuch]\n---\n')
        got = json.loads(self.run_octavo('writing', '--json').stdout)
        self.assertTrue(any('nosuch' in x for x in got['warnings']), got['warnings'])
        sel = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)
        self.assertTrue(any('nosuch' in x for x in sel['warnings']))

    def test_writing_off_takes_a_file_name_alone(self):
        self.src.write_text(
            self.src.read_text(encoding='utf-8').replace('lang: en\n', 'lang: en\nwriting_off: [causal]\n'),
            encoding='utf-8',
        )
        sel = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--json').stdout)
        self.assertNotIn('polisci/causal', [f['id'] for f in sel['files'] if f['used']])
        self.assertFalse(any('names nothing' in x for x in sel['warnings']), sel['warnings'])

    def test_a_kind_comes_only_from_files_this_manuscript_uses(self):
        """Kinds from files filtered out by lang/applies or writing_off are not picked."""
        w = self.home / 'octavo' / 'writing'
        self._put(w / 'polisci' / 'phrases' / 'talk.md',
                  '---\napplies: [slides]\n---\n\n## Opening\n\n- Today 〈x〉.\n')
        r = self.run_octavo('writing', '--for', 'mypaper',
                            '--kind', 'polisci/talk#opening', '--kind', 'polisci/results#effect', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        sel = json.loads(r.stdout)
        self.assertEqual(sel['paragraph_kinds'], ['polisci/results#effect'])
        self.assertTrue(any('not used for this manuscript' in x for x in sel['warnings']), sel['warnings'])
        self.src.write_text(
            self.src.read_text(encoding='utf-8').replace('lang: en\n', 'lang: en\nwriting_off: [polisci/results#effect]\n'),
            encoding='utf-8',
        )
        r2 = self.run_octavo('writing', '--for', 'mypaper', '--kind', 'results#effect', '--json')
        self.assertEqual(json.loads(r2.stdout)['paragraph_kinds'], [])

    def test_the_outline_marks_a_kind_this_manuscript_does_not_use(self):
        self.src.write_text(
            '---\ntitle: T\nlang: en\nwriting_off: [polisci/results]\n---\n\n'
            '# Results\n\n<!-- para: polisci/results#effect | c -->\nText.\n\n'
            '<!-- para: nosuch#x | c -->\nText.\n',
            encoding='utf-8',
        )
        r = self.run_octavo('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)[0]
        self.assertEqual([row['problems'] for row in got['paragraphs']], [['unused-kind'], ['unknown-kind']])


class WritingFlags(unittest.TestCase):
    """Rule Flag: patterns (places to reread) and --section-only."""

    setUp = WritingPacks.setUp
    _put = WritingPacks._put
    run_octavo = WritingPacks.run_octavo

    def flagged(self):
        w = self.home / 'octavo' / 'writing' / 'polisci' / 'rules'
        self._put(w / 'causal.md',
                  '## Causal words\n\nRule: "effect" for a causal estimate only.\n'
                  'Flag: \\beffects?\\b\nFlag: `^(Moreover|Additionally),`\n\n'
                  '## Broken\n\nRule: x.\nFlag: (unclosed\n\n'
                  '```\nFlag: in-code\n```\n\n## Off\n\nRule: y.\n検出: 効果\n')
        self._put(w / 'results.md', '---\nsection: results\n---\n\n## Significant\n\n'
                                    'Rule: statistical only.\nFlag: (?i)\\bsignificant(ly)?\\b\n')
        self.src.write_text(
            '---\ntitle: The effect of X\nlang: en\n---\n\n# Introduction\n\n'
            'The effect is large.\nMoreover, it is significant.\nIt is, moreover, robust.\n'
            'See `effect` and {{effect_size}} and [@effect2020] and @fig-effect.\n'
            '<!-- the effect\nof effects -->\n\n```\neffect <- 1\n```\n\n'
            '## The effect {#sec-effect}\n\nNo hit: [a link](effect.html){.effect}.\n\n'
            '# Results\n\nSignificantly more. 効果がある。\n', encoding='utf-8')

    def test_flags_list_the_lines_rule_by_rule(self):
        self.flagged()
        r = self.run_octavo('writing', '--for', 'mypaper', '--flags', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        rules = {x['id']: [(h['line'], h['match']) for h in x['hits']] for x in got['rules']}
        lines = self.src.read_text(encoding='utf-8').split('\n')
        at = lambda text: lines.index(text) + 1
        self.assertEqual(rules, {
            # Ignore front matter, code, values, citations, labels, comments, headings, link URLs.
            'polisci/causal#causal-words': [(at('The effect is large.'), 'effect'),
                                            (at('Moreover, it is significant.'), 'Moreover,')],
            'polisci/causal#off': [(at('Significantly more. 効果がある。'), '効果')],
            # Section-scoped rule matches only inside that section.
            'polisci/results#significant': [(at('Significantly more. 効果がある。'), 'Significantly')]})
        self.assertEqual(got['count'], 4)
        self.assertEqual(len(got['warnings']), 1)  # broken regex warns and continues
        self.assertIn('Broken', got['warnings'][0])
        r_text = self.run_octavo('writing', '--for', 'mypaper', '--flags')
        self.assertIn('Causal words  (polisci/causal#causal-words) — 2', r_text.stdout)
        self.assertIn('The effect is large.', r_text.stdout)
        self.assertIn('Broken', r_text.stderr)
        # Turned-off rule flags are skipped.
        self.assertEqual(self.run_octavo('config', 'set', 'writing_off', 'polisci/causal#off').returncode, 0)
        r_off = self.run_octavo('writing', '--for', 'mypaper', '--flags', '--json')
        self.assertNotIn('polisci/causal#off', [x['id'] for x in json.loads(r_off.stdout)['rules']])

    def test_check_counts_them_without_failing(self):
        self.flagged()
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        items = {i['label']: i for i in chk['items']}
        row = items['places to reread']
        self.assertTrue(row['ok'])  # informational even under --strict
        self.assertIn('4 lines match', row['detail'])
        self.assertIn('octavo revise mypaper', row['detail'])
        rules = items['writing rules']
        self.assertFalse(rules['ok'])  # broken Flag warns
        self.assertIn('Broken', rules['detail'])

    def test_nothing_flagged_says_so(self):
        r = self.run_octavo('writing', '--for', 'mypaper', '--flags')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('no line matches', r.stdout)
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        self.assertFalse([i for i in chk['items'] if i['label'] == 'places to reread'])

    def test_a_heading_that_names_no_section_is_reported(self):
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\nBefore any heading.\n\n'
                            '# A Title With No Hint\n\nText.\n\n# Results\n\nText.\n', encoding='utf-8')
        lines = self.src.read_text(encoding='utf-8').split('\n')
        n = lines.index('# A Title With No Hint') + 3
        r = self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--print')
        self.assertIn('"A Title With No Hint" names no section', r.stderr)
        self.assertIn('--section NAME', r.stderr)
        self.assertIn('names no section', r.stdout.split('\n# ')[0])
        r_json = self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--json')
        self.assertIn('names no section', json.loads(r_json.stdout)['no_section'])
        # Silent when --section is explicit, under a matched heading, or before any heading.
        for extra in (['--line', str(n), '--section', 'results'], ['--line', str(len(lines) - 1)],
                      ['--line', '6']):
            r_ok = self.run_octavo('writing', '--file', str(self.src), *extra, '--json')
            self.assertIsNone(json.loads(r_ok.stdout)['no_section'], extra)
            self.assertEqual(r_ok.stderr, '')

    def test_section_only_leaves_out_what_is_always_read(self):
        full = self.run_octavo('writing', '--for', 'mypaper', '--section', 'results', '--print').stdout
        only = self.run_octavo('writing', '--for', 'mypaper', '--section', 'results',
                               '--section-only', '--print').stdout
        self.assertIn('Rule: careful.', full)
        self.assertIn('## Effect', full)
        self.assertNotIn('Rule: careful.', only)
        self.assertNotIn('Rule: one.', only)
        self.assertIn('## Effect', only)
        self.assertIn('only the files for this section', only)
        self.assertLess(len(only), len(full))
        got = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--section', 'results',
                                         '--section-only', '--json').stdout)
        self.assertTrue(got['section_only'])
        self.assertEqual({f['skipped'] for f in got['files'] if f['section'] == ['all'] and not f['excluded']},
                         {'always'})
        n = self.src.read_text(encoding='utf-8').split('\n').index('## Main table') + 3
        only2 = self.run_octavo('writing', '--file', str(self.src), '--line', str(n),
                                '--section-only', '--print').stdout
        self.assertIn('## Effect', only2)
        r_bad = self.run_octavo('writing', '--for', 'mypaper', '--section-only', '--print')
        self.assertEqual(r_bad.returncode, 2)
        self.assertIn('--section-only needs the section', r_bad.stderr)


class WritingRevise(unittest.TestCase):
    """octavo revise, rule fields (Id/Stage/Scope/Section/Replaces/Count), pack check, harvest, secondary kinds."""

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
        self.w = self.root / 'notes' / 'writing'
        self._put(self.w / 'base' / 'pack.md', '---\ntitle: Base\n---\n')
        self._put(self.w / 'base' / 'rules' / 'style.md',
                  '---\ntitle: Style\n---\n\n'
                  '## Doubled hedges\nId: hedges\nStage: revise\nRule: Cut one of two hedges.\n'
                  'Bad: This may possibly hold.\nGood: This may hold.\nFlag: (?i)\\bmay possibly\\b\n'
                  'Count: `(?i)\\b(may|might|perhaps)\\b` per paragraph > 2\n\n'
                  '## Ends on the point\nScope: last-sentence\nRule: The last sentence states the point.\n'
                  'Flag: ^However\\b\n\n'
                  '## Significant\nStage: lookup\nRule: Statistical only.\nFlag: \\bsignificant\\b\n\n'
                  '## Results only\nSection: results\nRule: Report the estimate first.\n\n'
                  '## Old name\nRule: Parent rule.\n')
        self._put(self.w / 'child' / 'pack.md', '---\nextends: base\n---\n')
        self._put(self.w / 'child' / 'rules' / 'house.md',
                  '## House version\nReplaces: base/style#old-name\nRule: Child rule.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self._write('Regression discontinuity (RDD) is used here.\n'
                    'This may possibly hold, and it might perhaps be so, or may not.\n'
                    'However the data are thin.\n\n'
                    'This study uses RDD.\nThis study is short.\nThis study is done.\n')

    def _put(self, p: Path, text: str):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def _write(self, intro, results='We find a significant effect.\n'):
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Introduction\n\n' + intro
                            + '\n# Results\n\n' + results, encoding='utf-8')

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        u = self.d / 'u'
        u.mkdir(exist_ok=True)
        e = {
            k: v for k, v in os.environ.items()
            if not k.startswith(('OCTAVO_', 'XDG_'))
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
        return subprocess.run(
            [str(rust_octavo()), *args],
            cwd=cwd or self.root,
            capture_output=True,
            text=True,
            encoding='utf-8',
            env=e,
        )

    def test_drafting_leaves_out_revise_rules_and_unmatched_lookups(self):
        out = self.run_octavo('writing', '--for', 'mypaper', '--section', 'introduction', '--print').stdout
        self.assertNotIn('Doubled hedges', out)    # Stage: revise
        self.assertNotIn('Results only', out)      # Section: results
        self.assertNotIn('Old name', out)          # replaced by child
        self.assertIn('House version', out)
        self.assertNotIn('Statistical only', out)  # lookup unmatched in introduction
        self.assertNotIn('Flag:', out)
        self.assertNotIn('Scope:', out)
        self.assertIn('Ends on the point', out)
        out2 = self.run_octavo('writing', '--for', 'mypaper', '--section', 'results', '--print').stdout
        self.assertIn('Results only', out2)
        self.assertIn('Statistical only', out2)

    def test_a_stable_id_and_the_old_slug_as_an_alias(self):
        sel = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--all', '--json').stdout)
        items = {i['id']: i for f in sel['files'] for i in f['items']}
        self.assertIn('base/style#hedges', items)
        self.assertEqual(items['base/style#hedges']['aliases'], ['doubled-hedges'])
        self.assertEqual(self.run_octavo('config', 'set', 'writing_off', 'style#doubled-hedges').returncode, 0)
        sel2 = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--all', '--json').stdout)
        self.assertEqual(sel2['warnings'], [])
        self.assertTrue(next(i for f in sel2['files'] for i in f['items'] if i['id'] == 'base/style#hedges')['off'])

    def test_revise_lists_rules_counts_scopes_and_builtin_checks(self):
        line = lambda s: self.src.read_text(encoding='utf-8').split('\n').index(s) + 1
        got = json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)
        rows = {(f['rule'], f['line']) for f in got['findings']}
        hedge = line('This may possibly hold, and it might perhaps be so, or may not.')
        self.assertIn(('base/style#hedges', hedge), rows)
        self.assertIn(('base/style#ends-on-the-point', line('However the data are thin.')), rows)
        self.assertIn(('base/style#significant', line('We find a significant effect.')), rows)
        self.assertIn(('octavo/repeated-opening', line('This study is done.')), rows)
        counts = [f for f in got['findings'] if f['check'] == 'count']
        self.assertEqual(len(counts), 1)
        self.assertIn('4 matches', counts[0]['note'])
        self.assertFalse(any(f['rule'] == 'octavo/abbreviation' for f in got['findings']))
        # Undefined abbreviation, long sentence, and terms.csv variant.
        self._write('This study uses RDD.\nA regression discontinuity design (RDD) follows, and it is the '
                    'design we use for every one of the many cases that we have in the sample here.\n'
                    'We use the dataset.\n')
        self._put(self.root / 'notes' / 'writing' / 'terms.csv', 'en,ja,variants\ndata set,データ,dataset\n')
        toml = self.root / 'octavo.toml'
        toml.write_text('revise_sentence_words = 20\n' + toml.read_text(encoding='utf-8'), encoding='utf-8')
        got2 = {f['rule']: f for f in json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)['findings']}
        self.assertEqual(got2['octavo/abbreviation']['line'], line('This study uses RDD.'))
        self.assertIn('octavo/long-sentence', got2)
        self.assertEqual(got2['octavo/term-variant']['match'], 'dataset')

    def test_japanese_endings_and_openings(self):
        self._write('本稿は分析である。結果は明確である。意味は大きいである。\n\n'
                    'また、一つ目。\n\nまた、二つ目。\n\nまた、三つ目。\n')
        got = json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)['findings']
        self.assertTrue(any(f['rule'] == 'octavo/repeated-ending' and f['match'] == 'ある' for f in got))
        self.assertTrue(any(f['rule'] == 'octavo/repeated-opening' and f['match'] == 'また、' for f in got))

    def test_passes_are_recorded_and_judged(self):
        line = lambda s: self.src.read_text(encoding='utf-8').split('\n').index(s) + 1
        self.assertEqual(self.run_octavo('revise', 'mypaper').returncode, 0)  # pass 1
        got = json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)
        self.assertTrue(all(f['state'] == 'seen' for f in got['findings']))
        rep = next(f for f in got['findings'] if f['rule'] == 'octavo/repeated-opening')
        r_fine = self.run_octavo('revise', 'mypaper', '--fine', rep['key'][:6])
        self.assertEqual(r_fine.returncode, 0, r_fine.stderr)
        self.assertNotIn(rep['key'], [f['key'] for f in json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)['findings']])
        self.assertIn(rep['key'], [f['key'] for f in json.loads(self.run_octavo('revise', 'mypaper', '--json', '--all').stdout)['findings']])
        # Editing a paragraph marks its resolved findings fixed while keeping untouched ones seen.
        text = self.src.read_text(encoding='utf-8').replace(
            'This may possibly hold, and it might perhaps be so, or may not.', 'This holds.')
        self.src.write_text(text, encoding='utf-8')
        got2 = json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)
        self.assertEqual(got2['changed'], 1)
        states = {f['rule']: f['state'] for f in got2['findings']}
        self.assertEqual(states['base/style#ends-on-the-point'], 'seen')
        self.assertNotIn('base/style#hedges', states)
        self.assertEqual(self.run_octavo('revise', 'mypaper').returncode, 0)
        r_verd = self.run_octavo('revise', 'mypaper', '--verdict', 'base/style#hedges',
                                 str(line('This holds.')), 'fine', '--note', 'one hedge is fine')
        self.assertEqual(r_verd.returncode, 0, r_verd.stderr)
        rows = {x['rule']: x for x in json.loads(self.run_octavo('writing', '--stats', '--json').stdout)['rules']}
        self.assertEqual((rows['base/style#hedges']['found'], rows['base/style#hedges']['fixed'],
                          rows['base/style#hedges']['fine']), (2, 2, 1))
        self.assertEqual(rows['octavo/repeated-opening']['fine'], 1)
        rec = json.loads((self.src.parent / 'revise.json').read_text(encoding='utf-8'))
        self.assertEqual(len(rec['mypaper']['passes']), 2)
        self.assertEqual(self.run_octavo('revise', 'mypaper', '--verdict', 'x', 'abc', 'fine').returncode, 2)

    def test_print_hands_over_rules_and_only_the_changed_paragraphs(self):
        out = self.run_octavo('revise', 'mypaper', '--print').stdout
        self.assertIn('<!-- rule: base/style#hedges -->', out)
        self.assertIn('Doubled hedges', out)
        self.assertNotIn('Old name', out)
        self.assertIn('| However the data are thin.', out)
        self.assertIn('Places Octavo found', out)
        out2 = self.run_octavo('revise', 'mypaper', '--print').stdout
        self.assertIn('| However the data are thin.', out2)  # unchanged passes are skipped in diff
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('This study is done.', 'It is done.'),
                            encoding='utf-8')
        out3 = self.run_octavo('revise', 'mypaper', '--print', '--section', 'introduction').stdout
        self.assertIn('| It is done.', out3)
        self.assertNotIn('| However the data', out3)
        got = json.loads(self.run_octavo('revise', 'mypaper', '--print', '--json', '--no-record').stdout)
        self.assertEqual(got['passes'][0]['scope'], 'text')

    def test_the_pack_check_tries_each_flag_on_its_examples(self):
        self._put(self.w / 'base' / 'rules' / 'bad.md',
                  '## Misses\nRule: x.\nFlag: \\bnever\\b\nBad: it happens\nGood: it never happens\n\n'
                  '## Wrong\nStage: later\nScope: page\nStage: lookup\nReplaces: nowhere#x\nCount: oops\n')
        r = self.run_octavo('writing', '--check', '--json')
        self.assertEqual(r.returncode, 1)
        found = json.loads(r.stdout)['findings']
        text = [(x['id'], x['level'], x['problem']) for x in found]
        self.assertIn(('base/bad#misses', 'problem', 'the Flag misses the Bad example: it happens'), text)
        self.assertIn(('base/bad#misses', 'note', 'the Flag matches the Good example: it never happens'), text)
        wrong = [p for i, _, p in text if i == 'base/bad#wrong']
        self.assertEqual(len(wrong), 5, wrong)
        # Standalone pack-dir checks outside the project.
        r_dir = self.run_octavo('writing', '--check', '--pack-dir', str(self.w), '--json', cwd=self.d)
        self.assertEqual(r_dir.returncode, 1)
        self.assertEqual(json.loads(r_dir.stdout)['packs'], ['base', 'child'])
        r_child = self.run_octavo('writing', '--check', '--pack-dir', str(self.w / 'child'), cwd=self.d)
        self.assertEqual(r_child.returncode, 1)
        self.assertIn('Replaces base/style#old-name', r_child.stdout)
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        rows = {i['label']: i for i in chk['items']}
        self.assertIn('octavo writing --check', rows['writing rules']['detail'])

    def test_secondary_kinds(self):
        self._put(self.w / 'base' / 'phrases' / 'results.md',
                  '## Main\n- We find 〈x〉.\nContains: the estimate\n\n## Robust\n- The result holds.\n'
                  'Contains: the check\n')
        self._write('Text.\n', '<!-- para: base/results#main + base/results#robust | It holds -->\n'
                               'We find a big effect.\n')
        plan = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs'][-1]
        self.assertEqual((plan['kind'], plan['also']), ('base/results#main', ['base/results#robust']))
        n = self.src.read_text(encoding='utf-8').split('\n').index('We find a big effect.') + 1
        out = self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--print').stdout
        self.assertIn('We find 〈x〉', out)
        self.assertIn('The result holds', out)
        out2 = self.run_octavo('outline', 'mypaper', '--paragraphs', '--contains').stdout
        self.assertIn('base/results#main + base/results#robust', out2)
        self.assertIn('the check', out2)

    def test_the_extension_reads_keys_the_cli_writes(self):
        ts = ROOT / 'vscode-extension/src/revise.ts'
        got = json.loads(self.run_octavo('revise', 'mypaper', '--json').stdout)
        self.assertLessEqual(PreviewContract.fields(self, 'ReviseReport', ts), set(got))
        self.assertLessEqual(PreviewContract.fields(self, 'ReviseFinding', ts), set(got['findings'][0]))
        self.assertIn("'revise', doc, '--json'", ts.read_text(encoding='utf-8'))

    @unittest.skipUnless(shutil.which('git'), 'git is not installed')
    def test_harvest_pairs_the_revised_sentences(self):
        git_env = {**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'HOME': str(self.d), 'USERPROFILE': str(self.d)}
        run = lambda *a: subprocess.run(['git', '-C', str(self.root), *a], capture_output=True, check=True, env=git_env)
        run('init', '-q')
        run('add', '-A')
        run('-c', 'user.email=a@b', '-c', 'user.name=a', 'commit', '-qm', 'draft')
        self.src.write_text(self.src.read_text(encoding='utf-8').replace('This study is short.', 'It is short.'),
                            encoding='utf-8')
        r = self.run_octavo('writing', '--harvest', 'HEAD', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([(p['before'], p['after']) for p in json.loads(r.stdout)['pairs']],
                         [('This study is short.', 'It is short.')])
        r_text = self.run_octavo('writing', '--harvest', 'HEAD')
        self.assertIn('- Before: This study is short.', r_text.stdout)
        self.assertEqual(self.run_octavo('writing', '--harvest', 'no-such-ref').returncode, 2)


@unittest.skipUnless(shutil.which('git'), 'git is not installed')
class WritingPackVersions(unittest.TestCase):
    """writing: ['name@ref']: read a writing pack from its git tag."""

    def setUp(self):
        if not (shutil.which('cargo') and shutil.which('git')):
            self.skipTest('cargo and git are required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        (self.root / 'docs/mypaper').mkdir(parents=True)
        (self.root / 'octavo.toml').write_text(
            'lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        self.repo = self.d / 'packs'
        self.put(self.repo / 'base/pack.md', '---\ntitle: Base\n---\n')
        self.put(self.repo / 'base/rules/style.md', '## Short\nRule: Old base rule.\n')
        self.put(self.repo / 'house/pack.md', '---\nextends: base@v1\n---\n')
        self.put(self.repo / 'house/rules/house.md', '## House\nRule: Old house rule.\n')
        self.git('init', '-q')
        self.commit('v1')
        self.git('tag', 'base@v1')
        self.git('tag', 'v1')
        self.put(self.repo / 'base/rules/style.md', '## Short\nRule: New base rule.\n')
        self.put(self.repo / 'house/rules/house.md', '## House\nRule: New house rule.\n')
        self.commit('v2')
        self.git('tag', 'base@v2')
        (self.d / 'conf/octavo').mkdir(parents=True)
        try:
            (self.d / 'conf/octavo/writing').symlink_to(self.repo, target_is_directory=True)
        except OSError:
            shutil.copytree(self.repo, self.d / 'conf/octavo/writing')
        self.src = self.root / 'docs/mypaper/mypaper.md'

    def put(self, p, text):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')

    def git(self, *args):
        subprocess.run(['git', '-C', str(self.repo), *args], check=True, capture_output=True)

    def commit(self, msg):
        self.git('add', '-A')
        self.git('-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-qm', msg)

    def run_octavo(self, *args):
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / 'conf'), XDG_CACHE_HOME=str(self.d / 'cache'))
        return subprocess.run([str(rust_octavo()), *args], cwd=self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def uses(self, writing):
        self.src.write_text(f'---\ntitle: T\nlang: en\nwriting: {writing}\n---\n\n# Introduction\n\nText.\n',
                            encoding='utf-8')
        self.n = getattr(self, 'n', 0) + 1
        os.utime(self.src, (1_700_000_000 + self.n, 1_700_000_000 + self.n))
        r = self.run_octavo('writing', '--for', 'mypaper', '--print')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout, r.stderr

    def test_a_pinned_pack_is_read_from_its_tag(self):
        out, err = self.uses('[base@v1]')
        self.assertIn('Old base rule.', out)
        self.assertNotIn('New base rule.', out)
        self.assertIn('base@v1', out)
        self.assertEqual(err, '')
        out, _ = self.uses('[base@v2]')
        self.assertIn('New base rule.', out)
        out, _ = self.uses('[base]')
        self.assertIn('New base rule.', out)

    def test_a_plain_tag_and_a_pin_in_extends(self):
        out, _ = self.uses('[house@v1]')
        self.assertIn('Old house rule.', out)
        self.assertIn('Old base rule.', out)
        out, _ = self.uses('[base@v2, house@v1]')
        self.assertIn('New base rule.', out)
        self.assertIn('Old house rule.', out)

    def test_a_missing_version_uses_nothing_and_says_so(self):
        out, err = self.uses('[base@v9]')
        self.assertNotIn('base rule', out)
        self.assertIn('no version v9', err)

    def test_the_project_layers_over_a_pinned_pack(self):
        self.put(self.root / 'notes/writing/base/rules/local.md', '## Local\nRule: Project rule.\n')
        out, _ = self.uses('[base@v1]')
        self.assertIn('Old base rule.', out)
        self.assertIn('Project rule.', out)

    def test_the_listing_shows_the_versions(self):
        cfgp = self.root / 'octavo.toml'
        cfgp.write_text('writing = ["base@v1"]\n' + cfgp.read_text(encoding='utf-8'), encoding='utf-8')
        r = self.run_octavo('writing', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        packs = {p['name']: p for p in json.loads(r.stdout)['packs']}
        self.assertEqual(packs['base']['versions'], ['v1', 'v2'])
        self.assertEqual(packs['base']['pin'], 'v1')
        self.assertTrue(packs['base']['commit'])


class ParagraphPlan(unittest.TestCase):
    """Paragraph plan: <!-- para: kind | claim -->, octavo writing --kind / --line, outline --paragraphs."""

    setUp = WritingPacks.setUp
    _put = WritingPacks._put
    run_octavo = WritingPacks.run_octavo

    PLAN = ('---\ntitle: T\nlang: en\n---\n\n# Results\n\n## Main table\n\n'
            '<!-- para: polisci/results#effect | The effect is large -->\n'
            'For example, the effect is large. It is e.g. bigger than X.\n\n'
            '<!-- para: cases#picking |\n  We picked well -->\n'
            'For example, we picked well.\n'
            '<!-- para: results#efect | joined -->\nJoined text.\n\n'
            '<!-- para: | a claim, no kind yet -->\n\n'
            'Unmarked paragraph. Second.\n\n- a list item\n\n'
            '```\n<!-- para: x#y | in code -->\n```\n')

    def write_plan(self):
        self._put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md',
                  '---\nsection: [results, discussion]\n---\n\n## Effect\n\nWhen: an estimate.\n'
                  '- Open: Table 〈2〉 reports 〈X〉.\n- Body: For example, 〈X〉.\n'
                  '- Close: This is consistent with 〈H1〉.\n\n## Other\n\n- Body: Other.\n')
        self.src = self.root / 'docs' / 'mypaper' / 'mypaper.md'
        self.src.write_text(self.PLAN, encoding='utf-8')
        return self.PLAN.split('\n')

    def test_the_mark_on_the_line_picks_only_that_kind(self):
        lines = self.write_plan()
        n = lines.index('<!-- para: polisci/results#effect | The effect is large -->') + 2
        r = self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--print', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual(got['section'], 'results')
        self.assertEqual(got['paragraph_kinds'], ['polisci/results#effect'])
        self.assertEqual(got['paragraph']['claim'], 'The effect is large')
        self.assertIn('## Effect', got['text'])
        self.assertNotIn('## Other', got['text'])
        self.assertIn('Rule: careful.', got['text'])
        self.assertIn('most sentences need none', got['text'])
        item = next(i for f in got['files'] for i in f['items'] if i.get('picked'))
        self.assertEqual([x['position'] for x in item['lines']], ['open', 'body', 'close'])
        self.assertEqual(item['when'], 'an estimate.')
        # Kind from another section's phrase file.
        out = self.run_octavo('writing', '--file', str(self.src), '--line',
                              str(lines.index('For example, we picked well.') + 1), '--print').stdout
        self.assertIn('## Picking', out)
        self.assertNotIn('## Effect', out)
        # Unmarked paragraph falls back to the section's phrases.
        out2 = self.run_octavo('writing', '--file', str(self.src), '--line',
                               str(lines.index('Unmarked paragraph. Second.') + 1), '--print').stdout
        self.assertIn('## Effect', out2)
        self.assertIn('## Other', out2)

    def test_kind_names_kinds_and_a_typo_is_reported(self):
        self.write_plan()
        got = json.loads(self.run_octavo('writing', '--for', 'mypaper', '--kind', 'results#efect', '--json').stdout)
        self.assertEqual(got['paragraph_kinds'], [])
        self.assertIn('results#effect', ' '.join(got['warnings']))
        out = self.run_octavo('writing', '--for', 'mypaper', '--kind', 'intro#gap',
                              '--kind', 'polisci/results#other', '--print').stdout
        self.assertIn('## Gap', out)
        self.assertIn('## Other', out)
        self.assertNotIn('## Effect', out)

    def test_outline_lists_the_plan_and_marks_problems(self):
        self.write_plan()
        r = self.run_octavo('outline', 'mypaper', '--paragraphs', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        doc = json.loads(r.stdout)[0]
        rows = [(x['kind'], x['problems']) for x in doc['paragraphs']]
        self.assertEqual(rows, [('polisci/results#effect', []), ('cases#picking', []),
                                ('results#efect', ['unknown-kind', 'joined']),
                                ('', ['no-kind', 'no-text']), (None, ['no-kind'])])
        self.assertIn('results#effect', doc['paragraphs'][2]['near'])
        self.assertEqual(doc['paragraphs'][0]['first_sentence'], 'For example, the effect is large.')
        # "For example, 〈X〉." appears twice under the same heading.
        self.assertEqual([(x['id'], len(x['lines'])) for x in doc['repeats']],
                         [('polisci/results#effect', 2)])
        text = self.run_octavo('outline', 'mypaper', '--paragraphs').stdout
        self.assertIn('[unknown kind]', text)
        self.assertIn('claim: The effect is large', text)

    def test_frames_count_only_in_their_own_section(self):
        self.write_plan()
        self._put(self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'abstract.md',
                  '---\nsection: abstract\n---\n\n## State the finding\n\n'
                  '- Body: The 〈results / findings〉 〈show / suggest〉 that 〈X〉.\n')
        self.src.write_text('---\ntitle: T\nlang: en\n---\n\n# Hypotheses\n\n'
                            'The results show that it rose. The results show that it fell.\n\n'
                            '# Results\n\nFor example, A.\n\nFor example, B.\n', encoding='utf-8')
        got = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['repeats']
        self.assertEqual([(x['id'], x['section']) for x in got], [('polisci/results#effect', 'results')])

    def test_the_same_kind_is_noted_only_from_the_third_in_a_row(self):
        self.write_plan()
        mark = '<!-- para: polisci/results#effect | c -->\nText {}.\n\n'
        self.src.write_text('# Results\n\n' + ''.join(mark.format(i) for i in range(3)), encoding='utf-8')
        rows = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual([x['problems'] for x in rows], [[], [], ['same-kind']])

    def test_a_kind_that_says_repeat_is_not_noted(self):
        self.write_plan()
        f = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md'
        f.write_text(f.read_text(encoding='utf-8').replace('When: an estimate.\n',
                                                           'When: an estimate.\nRepeat: yes\n'),
                     encoding='utf-8')
        mark = '<!-- para: polisci/results#effect | c -->\nText {}.\n\n'
        self.src.write_text('# Results\n\n' + ''.join(mark.format(i) for i in range(4)), encoding='utf-8')
        rows = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual([x['problems'] for x in rows], [[], [], [], []])

    def test_a_continuation_mark_takes_the_kind_above_it(self):
        self.write_plan()
        self.src.write_text(
            '# Results\n\n<!-- para: + -->\nNothing above.\n\n## Main\n\n'
            '<!-- para: polisci/results#effect | c -->\nFirst, a.\n\n'
            '<!-- para: + -->\nSecond, b.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n'
            '<!-- para: + | and the table shows it -->\nAfter the table.\n\n'
            '<!-- para: polisci/results#effect | c -->\nAgain.\n\n'
            '<!-- para: polisci/results#effect | c -->\nThird of the kind.\n', encoding='utf-8')
        rows = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual([(x['kind'], x['continues'], x['problems']) for x in rows], [
            ('', True, ['continues-nothing']),                      # does not cross headings
            ('polisci/results#effect', False, []),
            ('polisci/results#effect', True, []),
            ('polisci/results#effect', True, []),                   # crosses tables, not counted for same-kind
            ('polisci/results#effect', False, []),
            ('polisci/results#effect', False, ['same-kind'])])
        self.assertEqual(rows[3]['claim'], 'and the table shows it')
        text = self.run_octavo('outline', 'mypaper', '--paragraphs').stdout
        self.assertIn('+ polisci/results#effect', text)
        self.assertIn('[continues nothing', text)
        # Writing command at that line inherits the continued kind.
        n = self.src.read_text(encoding='utf-8').split('\n').index('Second, b.') + 1
        got = json.loads(self.run_octavo('writing', '--file', str(self.src), '--line', str(n), '--json').stdout)
        self.assertEqual(got['paragraph_kinds'], ['polisci/results#effect'])

    def test_a_marked_quotation_is_a_paragraph(self):
        self.write_plan()
        self.src.write_text(
            '# Results\n\n> An unmarked quotation.\n\n'
            '<!-- para: polisci/results#other | H1 -->\n> **H1.** More X, more output.\n> It holds. Always.\n',
            encoding='utf-8')
        rows = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual([(x['kind'], x['problems'], x['first_sentence']) for x in rows],
                         [('polisci/results#other', [], '**H1.** More X, more output.')])

    def test_a_section_whose_phrases_are_sentences_asks_for_no_kind(self):
        self.write_plan()
        w = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases'
        self._put(w / 'abstract.md', '---\nsection: abstract\nentries: sentences\n---\n\n'
                                     '## Open with the question\n\n- We examine 〈X〉.\n')
        self.src.write_text('# Abstract\n\nWe examine it.\n\n# Results\n\nNo mark here.\n',
                            encoding='utf-8')
        rows = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual([(x['heading'], x['problems']) for x in rows],
                         [('Abstract', []), ('Results', ['no-kind'])])
        # If another phrase file defines paragraph kinds for the same section, no-kind applies again.
        self._put(w / 'abstract2.md', '---\nsection: abstract\n---\n\n## A kind\n\n- Body: x y z.\n')
        rows2 = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]['paragraphs']
        self.assertEqual(rows2[0]['problems'], ['no-kind'])

    def test_contains_is_listed_under_each_paragraph_and_lines_narrow(self):
        self.write_plan()
        f = self.home / 'octavo' / 'writing' / 'polisci' / 'phrases' / 'results.md'
        f.write_text(f.read_text(encoding='utf-8').replace(
            'When: an estimate.\n', 'When: an estimate.\nContains: the estimate; what it means\n'),
            encoding='utf-8')
        self.src.write_text('# Results\n\n<!-- para: polisci/results#effect | a -->\nOne.\n\n'
                            '<!-- para: polisci/results#effect | b -->\nTwo.\n\n'
                            '<!-- para: polisci/results#effect | c -->\nThree.\n<!-- ask: n? -->\n',
                            encoding='utf-8')
        self.assertNotIn('contains:', self.run_octavo('outline', 'mypaper', '--paragraphs').stdout)
        text = self.run_octavo('outline', 'mypaper', '--paragraphs', '--contains').stdout
        self.assertEqual(text.count('contains: the estimate; what it means'), 3)
        got = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--lines', '9-', '--json').stdout)[0]
        # Line filtering preserves same-kind counts computed on the whole manuscript.
        self.assertEqual([(x['line'], x['problems'], x['contains']) for x in got['paragraphs']],
                         [(9, ['same-kind'], 'the estimate; what it means')])
        self.assertEqual(len(got['asks']), 1)
        got2 = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--lines', '3-7', '--json').stdout)[0]
        self.assertEqual([x['line'] for x in got2['paragraphs']], [3, 6])
        self.assertEqual(got2['asks'], [])
        self.assertEqual(self.run_octavo('outline', 'mypaper', '--paragraphs', '--lines', 'x').returncode, 2)
        self.assertEqual(self.run_octavo('outline', 'mypaper', '--contains').returncode, 2)

    def test_questions_for_the_author_are_listed(self):
        self.write_plan()
        self.src.write_text('# Results\n\nText.\n<!-- ask: What was N in 2019?\n  The data stop in 2018. -->\n\n'
                            '```\n<!-- ask: in code -->\n```\n', encoding='utf-8')
        got = json.loads(self.run_octavo('outline', 'mypaper', '--paragraphs', '--json').stdout)[0]
        self.assertEqual(got['asks'],
                         [{'line': 4, 'text': 'What was N in 2019? The data stop in 2018.'}])
        text = self.run_octavo('outline', 'mypaper', '--paragraphs').stdout
        self.assertIn('question for the author at line 4', text)
        chk = json.loads(self.run_octavo('check', '--json').stdout)
        row = next(i for i in chk['items'] if i['label'] == 'questions for the author')
        self.assertFalse(row['ok'])
        self.assertFalse(row['fatal'])
        self.assertIn('mypaper.md:4', row['lines'][0])

    def test_the_marks_never_reach_the_output(self):
        self.write_plan()
        r = self.run_octavo('build', 'mypaper', '--to', 'pdf', '--no-analysis', '--no-citations', '--offline', '--json')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        out = Path(json.loads(r.stdout)['results'][0]['outputs'][0])
        body = out.read_text(encoding='utf-8')
        self.assertIn('the effect is large', body)
        self.assertNotIn('para: polisci', body)
        self.assertNotIn('picked well -->', body)


class RustFmtAndOutline(RustWriting):
    """`octavo fmt` and `octavo outline`, answered by the Rust octavo itself."""

    BROKEN = ('---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro {#sec-intro}\n\nA sentence that is\nbroken in two.\n'
              'And one, e.g. this, that\n  goes on [@key]\n\n一つめの文。二つめの文（中。に）。 [@a2020] 三つめ。「かぎ。」四つめ\nは続く。\n\n'
              '- item goes\n  on here\n- next。文。\n\n1. one\n   more\n\n> quoted\nlazy\n\n```r\na\nb。c\n```\n\n$$\nx\ny\n$$\n\n'
              '<!-- a comment\nthat goes on\n-->\n\n| a | b |\n|---|---|\n\nhard break  \nhere\\\nand `code。here`。終わり\n\n'
              '::: {.note}\ninside a\nblock\n:::\n\n: Caption\nafter\n\nEnds (here).\nA “quote.”\nNext… \nmore①\n②と\nx\n')
    JA = ('# 見出し\n\nこれは文で\nabc と\nつながる。１番。Ａ。b。*強調。*次。\n\n全角　空白　　\nの後\n')

    def test_fmt(self):
        files = {self.PAPER: self.BROKEN, 'docs/paper/appendix.md': self.JA,
                 'docs/日本語/日本語.md': self.JA.replace('\n', '\r\n'), 'docs/fine/fine.md': '# H\n\nFine.\n',
                 'docs/empty/empty.md': ''}
        for lang in ('en', 'ja'):
            self.play([['fmt'], ['fmt', 'paper'], ['fmt', 'fine'], ['fmt', 'paper', 'empty', '--no-split'],
                       ['fmt', 'nothing', 'another', 'paper'], ['fmt', '--apply', '日本語'], ['fmt'],
                       self.commit(), self.swap(self.PAPER, 'And one', 'And two'), ['fmt', '--apply'],
                       ['fmt', '--apply', '--no-split', '--allow-dirty'], ['fmt', '--apply', '--allow-dirty'], ['fmt']],
                      lang, files=files)
            self.assertIn('\r\n', self.last[1]['project/docs/日本語/日本語.md'][1])
            self.assertIn('--- ' + self.PAPER, self.last[0][0][2])

    def test_a_long_manuscript_is_compared_as_difflib_does(self):
        # in 200 lines or more, what is there often (empty lines) begins no match
        rng = random.Random(5)
        body = ''.join(rng.choice(['one\ntwo.\n', '\n', 'same line.\n', 'また。次。\n', 'x y z\n\n', '- a\n  b\n'])
                       for _ in range(260))
        self.play([['fmt'], ['fmt', '--no-split']], files={self.PAPER: '# H\n\n' + body})

    def test_fmt_without_git(self):
        self.play([['fmt', '--apply']], tools=(), files={self.PAPER: self.BROKEN}, refused=True)
        self.play([['fmt']], tools=(), files={self.PAPER: self.BROKEN})

    PLAN = ('---\ntitle: P\noutputs: [pdf]\n---\n\nBefore any heading we show that it grows.\n\n# Introduction {#sec-intro}\n\n'
            '<!-- para: phrases#opening | It opens -->\nWe show that the gap is wide [@a2020]. More of it.\nAnd more.\n\n'
            '<!-- PARA: + | goes on -->\n> We show that nothing moved. Not at all.\n\nNo mark here; see Fig. 2. Next.\n\n'
            '<!-- para: + -->\n\n## Data\n\n<!-- para: + -->\nNothing above.\n<!-- para: phrases#opning | typo\n over two lines -->\nJoined here.\n\n'
            '<!-- para: phrases#opening + phrases#closing + phrases#nosuch | Mixed -->\n- a list\n- of two\n\n<!-- para: phrases#old-name -->\n一つめ。二つめ。\n続き\n\n'
            '# Results\n\n<!-- para: phrases#main -->\nA.\n\n<!-- para: phrases#main -->\nB is larger than C, and so on.\n\n<!-- para: phrases#main -->\nD is smaller than E, and so on.\n\n'
            '<!-- para: phrases#calm -->\nF.\n\n<!-- para: phrases#calm -->\nG.\n\n<!-- para: phrases#calm -->\nH.\n\n<!-- para: | no kind yet -->\nI.\n\n'
            '```\n<!-- para: phrases#main -->\n<!-- ask: not this -->\n```\n\n$$\n# not a heading\n$$ {#eq-x}\n\n$$ a $$\n\n'
            '<!-- ask: Which  year? -->\nText <!-- ask: and\nthis --> goes <!-- ask: twice --> on.\n\n![Fig](x.png){#fig-x}\n\n'
            '# Abstract\n\nOne sentence. Two.\n\n# What Is Said {.appendix}\n\n<!-- para: slides#slidesy -->\nSaid.\n\n<!-- para: phrases#offed -->\nOff.\n\n<!-- para: unended\n')
    PHRASES = ('---\ntitle: Phrases\n---\n\n## Opening\n\nWhen: at the start\nContains: the question; the answer\n'
               '- Open: We show that 〈X〉.\n- show that 〈X〉\n- 〈A〉 is 〈larger / smaller〉 than 〈B〉\n\n## Closing\n\n場面: 終わり\nContains: the end\n'
               '- Close: In sum, 〈X〉 / To conclude, 〈Y〉.\n- 続く〈何か〉ことを示す。\n\n## New name\nAlias: old name\n\n## Main\n\n## Calm\nRepeat: Yes.\n\n## Offed\n- so on\n')

    def test_outline(self):
        files = {self.PAPER: self.PLAN, 'docs/paper/appendix.md': '# More\n\nWe show that A. We show that B.\n',
                 'docs/deck/deck.md': '---\noutputs: [slides]\n---\n\n# One {#sec-one}\n\n##### deep\n\n## Two #\n\ntext\n\n# References\n',
                 'notes/writing/phrases/phrases.md': self.PHRASES,
                 'notes/writing/phrases/slides.md': '---\napplies: slides\n---\n\n## Slidesy\n',
                 'notes/writing/phrases/abstract.md': '---\nsection: abstract\nentries: sentences\n---\n\n## First\n- One sentence\n'}
        p = ['outline', '--paragraphs']
        for lang in ('en', 'ja'):
            self.play([['outline'], ['outline', 'deck'], ['outline', 'nothing'], ['outline', '--json'], p, [*p, '--json'],
                       [*p, 'paper', '--contains'], [*p, '--lines', '20-40'], [*p, '--lines', ' 30 - ', '--json'],
                       [*p, '--lines=33'], [*p, '--lines', 'x'], ['outline', '--contains'], ['outline', '--lines', '3']],
                      lang, files=files, config='writing_off = ["phrases#offed"]\n')
            self.assertIn('[no kind]' if lang == 'en' else '[種類なし]', self.last[0][4][2])
            for word in ('the third', 'larger', 'twice') if lang == 'en' else ():
                self.assertIn(word, self.last[0][4][2].split('== paper')[1])
        # no pack at all, and CRLF
        self.play([p, [*p, '--json'], ['outline']], files={self.PAPER: self.PLAN.replace('\n', '\r\n')})


class RustTranslation(RustWriting):
    """`octavo translation`, and `octavo check` with a manuscript in two languages."""

    JA = ('---\ntitle: 論文\nabstract: 要旨。\noutputs: [pdf]\n---\n\nはじめの文。\n\n# 序論 {#sec-intro}\n\n図は@fig-aで[@key2020]、{{n_obs}}件。\n\n'
          '## 小節\n\n文。 [-@tbl-b]\n\n## 小節2 ##\n\n![図](x.png){#fig-a}\n\n# 方法\n\n```\n# コード @fig-no\n```\n\n## 節\n\n`{{no}}` 文\n\n'
          '# 終わり {#終わり}\n\nここまで。\n\n# 参考文献\n')
    EN = ('---\ntitle: Paper\n---\n\n# Introduction {#sec-intro}\n\nSee @fig-b and [@other]. We have {{n}} rows.\n\n'
          '## Sub\n\nText [-@tbl-b].\n\n# Methods\n\nText.\n\n# Extra {#sec-extra}\n\nMore.\n')
    FILES = {'docs/paper/paper.md': JA, 'docs/paper/paper.en.md': EN, 'docs/paper/appendix.md': '# 付録 {#sec-app}\n\n文。\n',
             'docs/paper/appendix.en.md': '# Appendix {#sec-app}\n\nText [@a].\n', 'docs/alone/alone.md': '# One\n\nText.\n',
             'docs/talk/talk.md': '---\noutputs: [slides]\n---\n\n# A\n', 'docs/talk/talk.ja.md': '# い\n\n文\n'}
    T = ['translation']

    def test_the_sections_side_by_side(self):
        t = self.T
        for lang in ('en', 'ja'):
            self.play([t, [*t, '--json'], [*t, 'paper'], [*t, 'paper.en', '--json'], [*t, 'paper', '--print', 'sec-intro'],
                       [*t, 'paper.en', '--print', 'sec-extra'], [*t, 'paper', '--print', 'appendix:sec-app'],
                       [*t, 'paper', '--print', 'none'], [*t, 'alone'], [*t, 'talk'], [*t, 'nothing'], [*t, 'paper', '--lang', 'ja'],
                       ['check'], ['check', '--json'],
                       [*t, 'paper', '--mark', 'sec-intro', 'h1.1'], [*t, 'paper', '--mark', 'sec-extra', 'zzz'], [*t, 'paper'],
                       self.swap('docs/paper/paper.md', 'はじめの', '最初の'), self.swap('docs/paper/paper.md', '件。', '件だ。  '),
                       self.swap('docs/paper/paper.en.md', 'Text.\n\n# Extra', 'Words.\n\n# Extra'), t, [*t, 'paper'],
                       ['check'], [*t, '--mark', 'k1'], [*t, 'paper', '--mark'], [*t, 'paper'], ['check', '--strict'],
                       self.swap('docs/paper/paper.en.md', '# Extra {#sec-extra}', '# Extra'), [*t, 'paper.en', '--mark', 'sec-intro', 'sec-intro'],
                       [*t, 'paper', '--print', 'h1.2'], [*t, 'paper', '--json']],
                      lang, files={**self.FILES, 'notes/writing/terms.csv': '\nja,en\n議員,legislator\n\n'})
            self.assertIn('sec-intro', self.last[1]['project/docs/paper/translation.json'][1])

    def test_no_pair_and_three_languages(self):
        for lang in ('en', 'ja'):
            self.play([self.T, [*self.T, '--json'], [*self.T, 'paper'], ['check']], lang,
                      files={self.PAPER: self.EN}, config='[theorem_envs]\nclaim = "Claim"\n')
            self.play([self.T, [*self.T, 'paper'], [*self.T, 'paper', '--lang=en'], [*self.T, 'paper', '--lang', 'ja', '--mark'],
                       ['check']], lang, files={'docs/paper/paper.md': '# A\n\n@claim-x\n', 'docs/paper/paper.en.md': '# B\n', 'docs/paper/paper.ja.md': ''},
                      config='[theorem_envs]\nclaim = "Claim"\n')

    def test_records_that_are_not_ours(self):
        name = 'docs/paper/translation.json'
        for text in ('', '[]', '{"en": {"sec-intro": 1, "old": {"main": "x"}, "h1.1": {"main": "x", "other": 2}}, "de": {"a": [1, 2.5]}}',
                     '\ufeff{}', '{"en": '):
            self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark', 'sec-intro']], files={**self.FILES, name: text})
        self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark']],
                  files={k: v.replace('\n', '\r\n') for k, v in self.FILES.items()})

    def test_what_is_refused(self):
        files = {**self.FILES, 'docs/paper/paper.md': '---\ntitle: [a, b]\n---\n\n# A\n'}
        self.play([[*self.T, 'paper'], [*self.T, 'paper', '--mark']],
                  files=files, refused=True)


class RustWritingPacks(RustWriting):
    """`octavo writing`: packs in layers, for a manuscript and a line, checked, counted, from a version in git."""

    CORE = ('---\ntitle: Core\nstage: draft\n---\n\nRead these.\n\n## Be clear\nId: clear\nRule: be clear\n'
            'Flag: `(?i)\\bvery\\b`\nFlag: (?<!not )really\n検出: とても(?!も)\nGood: a clear one\nBad: "a very long one"\n'
            'Bad:\n- it is unclear\n> とても長い\n\n## Count them\nCount: \\b[A-Z]\\w+ly\\b per sentence > 1\nCount: `、` per paragraph >= 3\n'
            'Count: (?P<w>\\bthe\\b) per section ≥ 2\nCount: nonsense\nScope: paragraph\nStage: both\n\n## Late rule ##\nStage: revise\nRule: later\n\n'
            '## Look up\nStage: lookup\nFlag: [ぁ-ん]{2}Tokyo|\\bdata is\\b\nAlias: older, Other Name\n\n## Never read\nStage: lookup\n\n'
            '## Twice\nId: clear\n\n## Twice\n\n## Twice\nReplaces: core#gone; core#twice\nStage: odd\nScope: odd\nSection: nowhere\n\n'
            '```\n## Not an entry\nFlag: x\n```\n\n## ① 仮説 の 節\nSection: results, theory\nScope: last-sentence\nFlag: \\w+²\nGood: x² here\n\n'
            '## Broken\nFlag: (unclosed\nFlag: [a\nFlag: *x\nFlag: (?<=a|bc)d\nFlag: \\p{L}\nCount: a{3,1} per section > 1\n')
    CHILD = ('---\ntitle: 子\nlang: en\nsection: [introduction, own-part]\n---\n\n## Clearer\nReplaces: base/core#clear\nRule: x\nFlag: \\bclear\\b\n'
             'Good: be clear\n\n## Off here\nFlag: \\btext\\b\n')
    PHRASES = ('---\ntitle: Frames\nsection: introduction\n---\n\n## Opening\nWhen: first\n場面: 初め\nContains: it\n- Open: We show 〈X〉.\n'
               '* so we go\n\n## Second\nRepeat: yes\n\n## 終わり\nId: end\nAlias: the end\n- おわりに\n')
    HOME = {'.config/octavo/writing/base/pack.md': '---\ntitle: Base pack\nsections: own-part\n---\n\nFor all.\nStill.\n\nMore.\n',
            '.config/octavo/writing/base/rules/core.md': CORE, '.config/octavo/writing/base/rules/README.md': '## No\n',
            '.config/octavo/writing/base/phrases/frames.md': PHRASES,
            '.config/octavo/writing/base/phrases/ja.md': '---\nlang: ja\n---\n\n## 日本語\n',
            '.config/octavo/writing/.hidden/pack.md': '', '.config/octavo/writing/nopack/x.md': 'x'}
    FILES = {'notes/writing/child/pack.md': '---\nextends: base, missing\nsections: [design-2, own part]\n---\n',
             'notes/writing/child/rules/intro.md': CHILD,
             'notes/writing/child/rules/slides.md': '---\napplies: [slides, poster]\nsection: unheard\n---\n\n## S\nFlag: a\n',
             'notes/writing/child/rules/empty.md': 'No entries, only text.\n',
             'notes/writing/child/rules/results.md': '---\nsection: results\n---\nJust text for results.\n',
             'writing/rules/loose.md': '## Loose\n規則: ゆるい\nFlag: \\bin fact\\b\n', 'writing/child/phrases/more.md': '## More\n- and more\n',
             'docs/paper/paper.md': (
                 '---\ntitle: P\noutputs: [pdf, slides]\n---\n\nThe text is very, very long; the data is here.\n\n# Introduction\n\n'
                 '<!-- para: base/frames#opening + second | A claim -->\nIt is really clear. Not not really. In fact so.\n\n'
                 '<!-- very\nvery --> a very late one\n\nSee `very` and [very](very.md) {{very}} [@very; -@really] @very {.very} but '
                 + 'padding words ' * 9 + 'then very at the end of a long line of text ' + 'and on ' * 12 + '\n\n```\nvery\n```\n\n$$\nvery\n$$\n\n$$ very $$\n\n'
                 '# Adding Capacity {#sec-results}\n\nx² とてもTokyo。ですTokyo。\n\n## Odd heading\n\nThe text.\n\n# Design Two {#sec-design-2}\n\nThe data is.\n\n# Ünknown words\n\n<!-- para: nosuch -->\nHere.\n'),
             'docs/paper/appendix.md': '# More\n\nA very late appendix, really.\n',
             'docs/talk/talk.md': '---\noutputs: [slides]\nwriting: [child, nothing]\nwriting_off: child/intro#off-here\n---\n\n# A\n\nIn fact.\n',
             'docs/study/study.md': '---\nsessions: true\nlang: ja\nwriting: []\n---\n\n# 一\n\nとても。\n'}
    CONFIG = 'writing_off = ["core#count-them", "nothing/here", "ja", "frames#the-end"]\n'
    W = ['writing']

    def test_the_lists(self):
        w, of = self.W, [*self.W, '--for', 'paper']
        for lang in ('en', 'ja'):
            self.play([w, [*w, '--json'], of, [*of, '--json'], [*of, '--all'], [*of, '--section', 'results'], [*of, '--section', 'own-part', '--json'],
                       [*of, '--section', 'nope'], [*of, '--section-only'], [*of, '--section-only', '--section=introduction'],
                       [*w, '--for', 'talk'], [*w, '--for', 'study', '--json'], [*w, '--for', 'zzz'], [*w, '--for', 'study-1'], [*w, '--section', 'theory'],
                       [*w, '--print'], [*w, '--docx', 'x', '--line', '0']], lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
            self.play([w, [*w, '--json'], [*w, '--check'], [*w, '--for', 'paper'], [*w, '--for', 'paper', '--print']], lang)      # no packs at all

    def test_what_the_ai_reads(self):
        of = [*self.W, '--for', 'paper', '--print']
        at = [*self.W, '--file', self.PAPER, '--print', '--line']
        for lang in ('en', 'ja'):
            self.play([of, [*of, '--json'], [*of, '--all'], [*of, '--section', 'introduction', '--section-only'], [*at, '6'], [*at, '8'], [*at, '11'],
                       [*at, '11', '--json'], [*at, '11', '--kind', 'frames#end'], [*at, '45', '--section-only'], [*at, '49', '--json'],
                       [*at, '53'], [*at, '56'], [*at, '56', '--json'], [*at, '999'], [*at, '4', '--all'],
                       [*self.W, '--file', 'docs/paper/appendix.md', '--line', '3', '--json'], ('docs', [*self.W, '-c', '..', '--file', 'paper/../paper/paper.md', '--line', '9']),
                       [*of, '--kind', 'base/frames#opening, frames#second', '--kind', 'frames#the-end;frames#opning nothing', '--kind', 'ja#日本語'],
                       [*of, '--kind', 'zzz'], [*of, '--kind', ' '], [*self.W, '--file', 'README.md'], [*self.W, '--file', '<root>/docs/talk/talk.md']],
                      lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
        self.assertIn('Rule: x', self.last[0][6][2])

    def test_check_flags(self):
        f = [*self.W, '--flags']
        for lang in ('en', 'ja'):
            self.play([[*self.W, '--check'], [*self.W, '--check', '--json'], [*f, '--for', 'paper'], [*f, '--for', 'paper', '--json'],
                       [*f, '--file', 'docs/paper/appendix.md'], [*f, '--file', self.PAPER, '--json'], [*f, '--file', self.PAPER, '--for', 'talk'],
                       [*f, '--for', 'talk'], f, ['check'], ['check', '--json'],
                       [*self.W, '--check', '--pack-dir', '../home/.config/octavo/writing'], ('notes', [*self.W, '--check', '--pack-dir', 'writing/child/', '--json']),
                       [*self.W, '--check', '--pack-dir', 'none', '--pack-dir=./notes/writing', '--pack-dir', '../home/.config/octavo/writing/base'],
                       ('notes/writing/child', [*self.W, '--check', '--pack-dir', '.']), [*self.W, '--pack-dir', 'x']],
                      lang, files=self.FILES, home=self.HOME, config=self.CONFIG)
        self.assertIn('look-behind requires fixed-width pattern', self.last[0][0][2])
        # only what is worth a note, and CRLF
        good = {'notes/writing/rules/a.md': '## One\r\nFlag: one\r\nGood: this one\r\nBad: one\r\n', self.PAPER: '# A\r\n\r\nThis one.\r\n'}
        self.play([[*self.W, '--check'], [*self.W, '--check', '--json'], [*f, '--for', 'paper']], files=good)

    def test_versions(self):
        home = '../home/.config/octavo/writing'
        name = '.config/octavo/writing/base/rules/core.md'
        edit = lambda root: self.put('base/rules/core.md', '## Now\nFlag: now\n')(root / home)
        later = [self.commit(at=home), self.sh('tag', 'base@v1', at=home), self.sh('tag', 'v0', at=home), edit,
                 lambda root: self.put('base/rules/deep/x.md', 'no part')(root / home), self.sh('add', '-A', at=home),
                 self.sh('commit', '-q', '-m', 'two', at=home), self.sh('tag', 'base@v10', at=home), self.sh('tag', 'base@v2', at=home)]
        all_ = [self.W, [*self.W, '--json'], [*self.W, '--for', 'paper'], [*self.W, '--for', 'paper', '--json'],
                [*self.W, '--for', 'paper', '--print'], [*self.W, '--for', 'paper', '--flags'], ['revise', 'paper', '--json'],
                ['check'], [*self.W, '--check']]
        for lang, pins in (('en', '"base@v1", "child"'), ('ja', '"child", "base@v0"'), ('en', '"base@v9", "nope@v1"'), ('ja', '"base@v1", "base@v2"')):
            self.play([*later, *all_], lang, files=self.FILES, home=self.HOME, config=f'writing = [{pins}]\n')
        self.assertTrue(any('.cache/octavo/writing/base-' in n for n in self.last[1]))
        # a version asked for by a pack, and a pack with its own repository
        files = {**self.FILES, 'notes/writing/child/pack.md': '---\nextends: base@v1\n---\n'}
        own = [self.commit(at='notes/writing/child'), self.sh('tag', 'v3', at='notes/writing/child')]
        self.play([*later, *own, *all_], files=files, home=self.HOME, config='writing = ["child@v3"]\n')
        self.play([*later, *all_], files=files, home=self.HOME)
        self.play(all_, files=files, home=self.HOME, tools=(), config='writing = ["base@v1"]\n')      # no git
        self.play(all_, files=files, home=self.HOME, config='writing = ["base@v1"]\n')                # no repository
        self.assertEqual(self.HOME[name], self.CORE)

    def test_harvest_with_a_coauthors_docx(self):
        docx = RustReview.docx(RustReview.BODY, RustReview.COMMENTS)
        files = {**self.FILES, 'back 返.docx': docx, 'bad.docx': 'not a zip'}
        h = [*self.W, '--harvest', 'HEAD', '--docx']
        for lang in ('en', 'ja'):
            self.play([self.commit(), self.swap(self.PAPER, 'It is really clear', 'It is clear'), [*h, 'back 返.docx'], [*h, './back 返.docx', '--json'],
                       [*h, 'bad.docx'], [*h, 'none.docx'], lambda root: [p.unlink() for p in root.glob('*.docx')]], lang, files=files, home=self.HOME)
        self.assertIn('田中', self.last[0][0][2])

    def test_harvest(self):
        h = [*self.W, '--harvest']
        text = '# A\n\nOne is here.\nTwo is there.\nThree.\n\nSame   line.\n\nFour goes.\nFive.\n\n| a |\n'
        new = '# B\n\nOne was here.\nTwo was there.\nThree.\n\nSame line.\n\nFour went, and five.\n\n| b |\nSix.\n'
        for lang in ('en', 'ja'):
            self.play([[*h, 'HEAD'], self.commit(), [*h, 'HEAD'], self.put(self.PAPER, new), self.put('docs/new/new.md', '# N\n\nx\n'),
                       self.put('docs/日本/日本.md', '# い\n\n直した文。\n'), [*h, 'HEAD'], [*h, 'HEAD', '--json'], [*h, 'HEAD', '--for', 'paper'],
                       [*h, 'HEAD', '--for', 'nothing'], [*h, 'nosuch'], [*h, 'nosuch', '--json']],
                      lang, files={self.PAPER: text, 'docs/日本/日本.md': '# い\n\n前の文。\n'})
            self.play([[*h, 'HEAD']], lang, tools=())
        self.assertEqual(self.last[0][0][1], 2)
        self.play([[*h, 'HEAD', '--docx', 'x.docx']])

    def test_patterns_it_does_not_read(self):
        # Python would still use them; here each is left out with a word, and the other rules go on
        for flag in ('(?x) a b', r'(\w)(?(1)a|b)', '[[a]', r'\N{DASH}'):
            d = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, d, ignore_errors=True)
            self.project(d / 'p', {}, files={'notes/writing/rules/a.md': f'## One\nFlag: {flag}\n\n## Two\nFlag: Text\n',
                                             'docs/paper/paper.md': '# A\n\nText.\n'})
            env = dict(os.environ, OCTAVO_LANG='en')
            r = subprocess.run([str(self.exe), 'writing', '--for', 'paper', '--flags'], cwd=d / 'p', env=env, capture_output=True,
                               text=True, encoding='utf-8')
            self.assertIn('Octavo does not read it', r.stdout + r.stderr, flag)
            self.assertIn('Two', r.stdout, r.stderr)
        self.play([[*self.W, '--section', '']], refused=True)


class RustRevise(RustWriting):
    """`octavo revise`: what is found, what is recorded, and what the AI is given."""

    RULES = {'notes/writing/rules/r.md': (
        '## Very\nFlag: (?i)\\bvery\\b\n\n## First\nScope: first-sentence\nFlag: \\bThis\\b\n\n## Last\nScope: last-sentence\nFlag: [。.]$|\\bend\\b\n\n'
        '## Words\nCount: \\bthe\\b per sentence > 1\nCount: 、 per paragraph > 2\nCount: (?i)however per section >= 2\n\n## Look\nStage: lookup\nFlag: \\bdata is\\b\n\n'
        '## Section wide\nScope: section\nSection: introduction\nStage: revise\n\n## All of it\nScope: document\n\n## Off\nFlag: a\n'
        + ''.join(f'\n## Rule {i}\nRule: number {i}\nId: r{i}\n' for i in range(9)) + '\n## Broken\nFlag: (a\n'),
        'notes/writing/phrases/p.md': '## Kind\n- We find that 〈X〉\n\n## Other\n',
        'notes/writing/terms.csv': '\ufeffen,ja, Variants \nlegislator,議員,"lawmaker; MP"\nturnout,投票率,voter turnout|turn-out\nlast,,,\n議席,議席,席 / 議席数\n'}
    LONG = 'This sentence goes ' + 'on and on ' * 20 + 'to its end.'
    PAPER_TEXT = (
        '---\ntitle: P\noutputs: [pdf]\n---\n\nThis is very short. However, however. The turnout was low; the voter turnout of the MP.\n\n# Introduction {#sec-intro}\n\n'
        '<!-- para: p#kind | We say it -->\nWe find that A, 12.5% of it. We find that B. However, the\nlawmaker said the RDD holds.\nThe data is here.\n\n'
        '<!-- para: p#nokind -->\n<!-- ask: which? -->\n\nThe regression discontinuity design (RDD) is used. The RDDs too. The end\n\n' + LONG + '\n\n'
        '- The list item, very long\n- another one\n\n> The quoted\n> words. End.\n\n| a | very |\n\n![very](x.png)\n\n```\nvery\n```\n\n'
        '# 結果\n\nそう言える。また言える。まだ言える。これも言える。\n\nまた、一つ、二つ、三つ。\n\nまた、次。席が増えた。\n\nまた、最後。GDP（国内総生産）と`very`。\n' + '長' * 101 + '。\n\n'
        '$x = very$ and [very](very) {.very}\n')
    FILES = {**RULES, 'docs/paper/paper.md': PAPER_TEXT, 'docs/paper/appendix.md': '# More\n\nA very late GDP.\n\nNothing.\n',
             'docs/paper/paper.ja.md': '# 序論 {#sec-intro}\n\n文。\n\n# 別\n\n議員。\n', 'docs/bare/bare.md': '# A\n\nPlain.\n', 'docs/empty/empty.md': ''}
    CONFIG = 'writing_off = ["r#off"]\n'
    R = ['revise', 'paper']

    def test_the_list_and_the_passes(self):
        r = self.R
        for lang in ('en', 'ja'):
            self.play([[*r, '--json'], r, r, [*r, '--json'], [*r, '--no-record', '--lines', '9-20'], [*r, '--section', 'introduction', '--json'],
                       [*r, '--file', 'docs/paper/appendix.md'], [*r, '--file', './docs/paper/none.md', '--no-record'], [*r, '--print', '--no-record'],
                       self.swap(self.PAPER, 'very short', 'short'), self.swap(self.PAPER, 'まだ言える', 'まだ言う'), [*r, '--print'], [*r, '--print', '--json', '--all'],
                       [*r, '--print', '--pass', '2', '--no-record'], [*r, '--print', '--pass', '9'], [*r, '--print', '--pass', '0'], r, [*r, '--all'],
                       self.swap(self.PAPER, 'lawmaker', 'legislator'), r,
                       self.swap(self.PAPER, 'The data is', 'The data are'), r, r,
                       ['writing', '--stats'], ['writing', '--stats', '--json'], ['writing', '--stats', '--for', 'bare'], ['writing', '--stats', '--for', 'x'],
                       ['revise', 'paper.ja'], ['revise', 'paper.ja', '--json'], ['revise', 'bare'], ['revise', 'bare', '--print'], ['revise', 'empty'],
                       ['revise', 'empty', '--print'], ['revise', 'nothing'], [*r, '--section', 'nope'], [*r, '--lines', 'abc'], [*r, '--lines', '5-', '--json'],
                       ['writing', '--stats']], lang, files=self.FILES, config=self.CONFIG)
            rules = {f['rule'] for f in json.loads(self.last[0][0][2])['findings']}
            for rule in ('local/r#very', 'local/r#words', 'local/r#look', 'octavo/long-sentence', 'octavo/repeated-ending', 'octavo/repeated-opening',
                         'octavo/abbreviation', 'octavo/term-variant', 'outline/unknown-kind', 'outline/repeated-frame', 'ask', 'lint/percent', 'lint/wrapped'):
                self.assertIn(rule, rules)

    def test_decisions(self):
        # the keys are the same in both languages but where a note is part of them
        self.play([[*self.R, '--json']], files=self.FILES, config=self.CONFIG)
        keys = [(f['rule'], f['key']) for f in json.loads(self.last[0][0][2])['findings']]
        one = next(k for r, k in keys if r == 'local/r#very')
        two = [k for r, k in keys if r == 'local/r#last'][:2]
        shared = next(k for _, k in keys if sum(x.startswith(k[:1]) for _, x in keys) > 1)[:1]
        r = self.R
        v = [*r, '--verdict', 'local/r#r1', '11', 'fine']
        self.play([[*r, '--fine', one[:7]], r, [*r, '--fine', *two, '--json'], [*r, '--fine', one, 'zzz'], [*r, '--fine', shared], r, [*r, '--all'],
                   v, [*v, '--note', 'too long, "said" the AI'], [*r, '--verdict', 'x', '12', 'fixed', '--json'], [*r, '--verdict', 'x', '1', 'fine'],
                   [*r, '--verdict', 'x', 'y', 'fine'], [*r, '--verdict', 'x', '11', 'good'], [*r, '--verdict', 'x', '3', 'fine', '--file', 'docs/paper/appendix.md'],
                   [*r, '--fine', two[0], '--verdict', 'x', '9999', 'fine'], [*r, '--print'], [*r, '--print', '--all', '--lines', '9-30'],
                   self.swap(self.PAPER, 'We find that A', 'We find that C'), r, r, ['writing', '--stats'], [*r, '--json']],
                  files=self.FILES, config=self.CONFIG)
        self.assertIn('Already judged fine', self.last[0][15][2])

    def test_the_title_and_the_abstract(self):
        rules = {'notes/writing/rules/t.md': '---\nsection: [introduction, abstract]\n---\n\n## A title\nRule: says what it is\n\n'
                                             '## Whole\nScope: document\nRule: one claim\n\n## Only results\nSection: results\nRule: x\n'}
        body = '---\n\n# Introduction\n\nOne here.\n\n# Results\n\nTwo here.\n'
        r, w = [*self.R, '--print'], ['writing', '--for', 'paper', '--print', '--line']
        for front in ('title: Two Posts\nabstract: |\n  First.\n\n  Second: more.\n\noutputs: [pdf]\nsubtitle: "And: one"\n',
                      'outputs: [pdf]\ntitle: Alone\n', 'outputs: [pdf]\n'):
            for lang in ('en', 'ja'):
                self.play([['check'], ['check', '--strict'], [*w, '2'], [*w, '3'], [*w, '5'], r, [*r, '--section', 'abstract'],
                           [*r, '--section', 'introduction', '--all'], [*r, '--section', 'results', '--all'],
                           [*r, '--lines', '1-3', '--all'], ['check'], self.swap(self.PAPER, 'Two here.', 'Two there.'),
                           ['check'], ['check', '--json']], lang, files={**rules, self.PAPER: '---\n' + front + body})
                self.assertNotIn('Traceback', str(self.last))
        # nothing at the top, or a top that does not end
        for text in ('# Introduction\n\nOne.\n', '---\ntitle: x\n\n# Introduction\n\nOne.\n'):
            self.play([r, [*w, '2']], files={**rules, self.PAPER: text})

    def test_other_records_and_settings(self):
        name = 'docs/paper/revise.json'
        for text in ('', '{}', '{"paper": {}, "other": {"x": [1.50, null, "é"]}}', '{"paper": {"passes": [], "verdicts": {"k": {"verdict": "fine", "check": "ai", "para": "p"}}}}', '{"pa'):
            self.play([self.R, ['writing', '--stats']], files={**self.FILES, name: text}, config=self.CONFIG)
        self.play([self.R], files={**self.FILES, name: '[]'}, refused=True)
        self.play([self.R, [*self.R, '--print']], files={k: v.replace('\n', '\r\n') for k, v in self.FILES.items()},
                  config='revise_sentence_words = 5\nrevise_sentence_chars = 0\n')

    def test_what_is_refused(self):
        for args in ([*self.R, '--fine', ''],):
            self.play([args], files=self.FILES, refused=True)


class Locks(unittest.TestCase):
    """`octavo lock` (rust/src/locks.rs): settled text is marked and recorded, a change is noticed and undone."""

    TEXT = ded("""
        ---
        title: 題
        outputs: [pdf]
        csl: apa
        abstract: |
          要旨の文。
          もう一文。
        ---

        # 序論 {#sec-a}

        最初の段落。 二文目 [@smith2003]。

        <!-- para: | 主張 -->
        二つめの段落 {{n_obs}} 件。

        - 項目

        - 項目2

        ## 節の中

        節の文章。

        # 結論

        終わり。
        """)

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        self.exe = rust_octavo()
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / 'octavo.toml').write_text('[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        self.p = self.d / 'docs' / 'a' / 'a.md'
        self.p.parent.mkdir(parents=True)
        self.p.write_text(self.TEXT, encoding='utf-8')

    def run_(self, *args, code=0, lang='en'):
        r = subprocess.run([str(self.exe), *args], cwd=self.d, capture_output=True, text=True, encoding='utf-8',
                           env={**os.environ, 'OCTAVO_LANG': lang})
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        return r.stdout

    def lock(self, *args, **kw):
        return json.loads(self.run_('lock', 'a', *args, '--json', **kw))

    def line(self, text: str) -> str:
        return str(next(i for i, ln in enumerate(self.read().split('\n'), 1) if text in ln))

    def read(self) -> str:
        return self.p.read_text(encoding='utf-8')

    def edit(self, a: str, b: str):
        t = self.read()
        self.assertIn(a, t)
        self.p.write_text(t.replace(a, b, 1), encoding='utf-8')

    def states(self) -> list:
        return [x['state'] for x in self.lock()['locks']]

    def test_a_paragraph(self):
        got = self.lock('--line', self.line('二つめ'))
        i = got['added'][0]
        self.assertIn(f'<!-- lock: {i} -->\n<!-- para: | 主張 -->\n二つめ', self.read())
        self.assertEqual(self.lock('--line', self.line('二つめ'))['added'], [i])          # already locked
        self.assertEqual(self.states(), ['same'])
        locked = self.read()
        # no change: line breaks, comments, what stands around it, its place
        self.edit('段落 {{n_obs}}', '段落\n{{n_obs}}')
        self.edit('<!-- para: | 主張 -->', '<!-- para: | 別の主張 -->')
        self.edit('最初の段落。', '書き直した段落。')
        self.assertEqual(self.states(), ['same'])
        self.edit('二つめの段落', '二番目の段落')
        self.assertEqual(self.states(), ['changed'])
        self.run_('lock', '--check', code=1)
        self.lock('--restore', i)
        self.assertIn('二つめの段落', self.read())
        self.assertIn('書き直した段落。', self.read())
        self.assertEqual(self.states(), ['same'])
        self.run_('lock', '--check')
        # accepted: the new wording is what is locked
        self.edit('二つめの段落', '二番目の段落')
        self.assertEqual(self.lock('--accept', i)['changed'], 0)
        self.assertIn('二番目の段落', (self.p.parent / 'locks.json').read_text(encoding='utf-8'))
        # unlocked: neither mark nor record is left
        self.lock('--unlock', i)
        self.assertNotIn('lock', self.read())
        self.assertFalse((self.p.parent / 'locks.json').exists())
        self.assertNotEqual(locked, self.read())

    def test_unlocking_leaves_the_file_as_it_was(self):
        for args in (['--line', '12'], ['--line', '12', '--section'], ['--document']):
            i = self.lock(*args)['added'][0]
            self.assertNotEqual(self.read(), self.TEXT)
            self.lock('--unlock', i)
            self.assertEqual(self.read(), self.TEXT, args)
        self.p.write_bytes(self.TEXT.replace('\n', '\r\n').encode('utf-8'))
        i = self.lock('--line', '12')['added'][0]
        self.assertNotIn(b'\n', self.p.read_bytes().replace(b'\r\n', b''))
        self.lock('--unlock', i)
        self.assertEqual(self.p.read_bytes(), self.TEXT.replace('\n', '\r\n').encode('utf-8'))

    def test_what_an_assistant_may_do_to_it(self):
        i = self.lock('--line', self.line('二つめ'))['added'][0]
        locked, mark = self.read(), f'<!-- lock: {i} -->\n'
        self.edit(mark, '')                                              # the mark alone
        self.assertEqual(self.states(), ['unmarked'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit(mark, '')                                              # the mark, and the text rewritten
        self.edit('二つめの段落 {{n_obs}} 件。', 'まるで違う文章。')
        self.assertEqual(self.states(), ['gone'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.assertNotIn('まるで違う文章', self.read())                 # it took the place of the rewritten one
        self.p.write_text(locked, encoding='utf-8')
        self.edit('二つめの段落 {{n_obs}} 件。', '二つめの\n\n段落 {{n_obs}} 件。')      # split in two
        self.assertEqual(self.states(), ['changed'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit('- 項目\n', mark + '二つめの段落 {{n_obs}} 件。\n\n- 項目\n')       # copied, with its mark
        self.assertEqual(self.states(), ['same', 'new'])
        self.p.write_text(locked, encoding='utf-8')
        self.edit(self.read()[self.read().index('# 序論'):], '# 別\n')           # everything around it gone too
        self.assertEqual(self.states(), ['gone'])
        self.lock('--restore', i)
        self.assertEqual(self.states(), ['same'])
        self.edit(self.read()[self.read().index('<!-- lock'):], '')
        self.assertEqual(self.lock('--accept', i)['locks'], [])                  # let go
        self.assertIn('no lock zzzz', subprocess.run([str(self.exe), 'lock', '--accept', 'zzzz'], cwd=self.d, text=True,
                      capture_output=True, encoding='utf-8', env={**os.environ, 'OCTAVO_LANG': 'en'}).stderr)

    def test_a_section_and_a_document(self):
        s = self.lock('--line', self.line('最初の'), '--section')
        row = s['locks'][0]
        self.assertEqual((row['scope'], row['excerpt'][:4], row['end_line']), ('section', '# 序論', int(self.line('節の文章'))))
        self.edit('終わり。', '終わりの文。')                                   # another section
        self.assertEqual(self.states(), ['same'])
        self.edit('節の文章。', '節の文章。足した。')                           # an addition inside it
        self.assertEqual(self.states(), ['changed'])
        self.lock('--restore', row['id'])
        self.assertEqual(self.states(), ['same'])
        (self.p.parent / 'appendix.md').write_text('# 付録\n\n中身。\n', encoding='utf-8')
        got = self.lock('--document')
        self.assertEqual(len(got['added']), 2)
        self.assertEqual([x['scope'] for x in got['locks']], ['document', 'section', 'document'])
        self.edit('csl: apa', 'csl: chicago-author-date')                       # a setting is no text
        self.assertEqual(self.states(), ['same'] * 3)
        self.edit('  もう一文。', '  違う一文。')
        self.assertEqual(self.states(), ['changed', 'same', 'same'])
        self.lock('--restore', got['locks'][0]['id'])
        self.assertEqual(self.states(), ['same'] * 3)
        self.assertIn('csl: chicago-author-date', self.read())
        self.edit('節の文章。', '')                                              # both that hold it
        self.assertEqual(self.states(), ['changed', 'changed', 'same'])
        self.lock('--restore', got['locks'][0]['id'])
        self.assertEqual(self.states(), ['same'] * 3)

    def test_marks_written_by_hand(self):
        self.edit('終わり。', '<!-- lock -->\n終わり。\n\n```\n<!-- lock -->\n```')
        self.assertEqual(self.states(), ['new'])
        self.lock('--line', self.line('終わり。'))
        self.assertEqual(self.states(), ['same'])
        self.assertEqual(self.read().count('lock'), 2)
        # a paragraph copied with its mark: the copy gets an id of its own
        mark = re.search(r'<!-- lock: \w+ -->\n終わり。\n', self.read()).group(0)
        self.edit(mark, mark + '\n' + mark)
        self.assertEqual(self.states(), ['same', 'new'])
        self.lock('--line', str(len(self.read()[:self.read().rindex('終わり。')].split('\n'))))
        self.assertEqual(self.states(), ['same', 'same'])

    def test_a_moved_manuscript_takes_its_locks_along(self):
        (self.d / 'octavo.toml').write_text(
            '[documents.papers]\nsrc = "papers/*/paper.md"\nprofile = "paper"\n', encoding='utf-8')
        p = self.d / 'papers' / 'b' / 'paper.md'
        p.parent.mkdir(parents=True)
        p.write_text('---\ntitle: B\n---\n\n# A\n\n![x](../../figures/x.png)\n\n文章。\n', encoding='utf-8')
        for n in ('7', '9'):
            self.run_('lock', 'b', '--line', n if n == '7' else '10')
        self.run_('migrate', '--docs', '--allow-dirty')
        self.assertFalse(p.parent.exists())
        got = json.loads(self.run_('lock', 'b', '--json'))['locks']
        self.assertEqual([(x['state'], x['file']) for x in got], [('same', 'docs/b/b.md')] * 2)

    def test_the_others_leave_it_alone(self):
        self.lock('--line', self.line('二つめ'))
        # check says so; a revision proposes nothing for it
        for lang, head in (('en', 'locked text'), ('ja', 'ロックした文章')):
            r = subprocess.run([str(self.exe), 'check', '--json'], cwd=self.d, capture_output=True, text=True, encoding='utf-8',
                               env={**os.environ, 'OCTAVO_LANG': lang})
            item = next(i for i in json.loads(r.stdout)['items'] if i['label'] == head)
            self.assertTrue(item['ok'], item)
        out = self.run_('revise', 'a', '--print', '--no-record')
        self.assertIn('最初の段落', out)
        self.assertNotIn('二つめの段落', out)
        # renamed citation keys are no change, a changed one is
        self.lock('--line', self.line('最初の'))
        (self.d / 'keys.json').write_text('{"smith2003": "smithExample2003"}', encoding='utf-8')
        subprocess.run([str(self.exe), 'bib', 'rekey', 'keys.json'], cwd=self.d, capture_output=True)
        self.assertIn('smithExample2003', self.read())
        self.assertEqual(self.states(), ['same', 'same'])
        self.edit('smith', 'jones')
        self.assertIn('changed', self.states())


class WordReview(unittest.TestCase):
    """Read tracked changes and comments from a returned .docx via octavo review."""

    W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def make(self, body: str, comments: str = '') -> Path:
        p = self.d / 'back.docx'
        with zipfile.ZipFile(p, 'w') as z:
            z.writestr('word/document.xml',
                       f'<?xml version="1.0"?><w:document {self.W}><w:body>'
                       f'{body}</w:body></w:document>')
            if comments:
                z.writestr('word/comments.xml',
                           f'<?xml version="1.0"?><w:comments {self.W}>'
                           f'{comments}</w:comments>')
        return p

    def run_octavo(self, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_insertion_and_deletion(self):
        p = self.make(
            '<w:p><w:r><w:t>係数は 0.342</w:t></w:r>'
            '<w:ins w:id="1" w:author="田中" w:date="2026-09-05T10:11:00Z">'
            '<w:r><w:t>（有意）</w:t></w:r></w:ins>'
            '<w:del w:id="2" w:author="田中"><w:r><w:delText>。以上。</w:delText>'
            '</w:r></w:del></w:p>')
        r = self.run_octavo('review', str(p), '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        paras = json.loads(r.stdout)
        self.assertEqual(len(paras), 1)
        kinds = [(c['kind'], c['text']) for c in paras[0]['changes']]
        self.assertEqual(kinds, [('ins', '（有意）'), ('del', '。以上。')])
        # Context reflects the accepted text: insertions kept, deletions removed.
        self.assertEqual(paras[0]['context'], '係数は 0.342（有意）')

    def test_comment_is_attached_to_its_paragraph(self):
        p = self.make(
            '<w:p><w:commentRangeStart w:id="7"/><w:r><w:t>先行研究</w:t></w:r>'
            '<w:commentRangeEnd w:id="7"/>'
            '<w:r><w:commentReference w:id="7"/></w:r></w:p>',
            '<w:comment w:id="7" w:author="田中" w:date="2026-09-05T10:20:00Z">'
            '<w:p><w:r><w:t>Sato (2021) にも触れては</w:t></w:r></w:p>'
            '</w:comment>')
        r = self.run_octavo('review', str(p), '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        paras = json.loads(r.stdout)
        self.assertEqual([c['kind'] for c in paras[0]['changes']], ['comment'])
        self.assertEqual(paras[0]['changes'][0]['text'], 'Sato (2021) にも触れては')

    def test_a_comment_is_not_reported_twice(self):
        p = self.make(
            '<w:p><w:commentRangeStart w:id="1"/><w:r><w:t>x</w:t></w:r>'
            '<w:commentRangeEnd w:id="1"/>'
            '<w:r><w:commentReference w:id="1"/></w:r></w:p>',
            '<w:comment w:id="1" w:author="A"><w:p><w:r><w:t>note</w:t></w:r>'
            '</w:p></w:comment>')
        r = self.run_octavo('review', str(p), '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(json.loads(r.stdout)[0]['changes']), 1)

    def test_untouched_paragraphs_are_skipped(self):
        p = self.make('<w:p><w:r><w:t>触っていない</w:t></w:r></w:p>')
        r = self.run_octavo('review', str(p), '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout), [])

    def test_authors_are_counted(self):
        p = self.make(
            '<w:p><w:ins w:id="1" w:author="田中"><w:r><w:t>a</w:t></w:r></w:ins>'
            '<w:ins w:id="2" w:author="佐藤"><w:r><w:t>b</w:t></w:r></w:ins></w:p>')
        r = self.run_octavo('review', str(p))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('田中: 1', r.stdout)
        self.assertIn('佐藤: 1', r.stdout)

    def test_a_non_docx_is_reported_not_raised(self):
        bad = self.d / 'x.docx'
        bad.write_text('not a zip', encoding='utf-8')
        r = self.run_octavo('review', str(bad))
        self.assertEqual(r.returncode, 1)
        self.assertIn('cannot read', r.stdout)
        self.assertIn('not a zip', r.stdout)
        r_json = self.run_octavo('review', str(bad), '--json')
        self.assertEqual(r_json.returncode, 1)
        self.assertIn('not a zip', r_json.stderr)


class OneSentencePerLine(unittest.TestCase):
    """One sentence per line: octavo check lint reports mid-sentence breaks and octavo fmt joins them."""

    TEXT = ('---\ntitle: x\n---\n\n# 見出し\n\n'
            '一つ目の文です。二つ目の文で、\n途中で折り返している。「かぎ。の中」は切らない。\n'
            'English text that is wrapped\nacross lines. Another one.\n\n'
            '- 項目は長くて\n  続きがある。\n- 次\n\n'
            '| a | b |\n|---|---|\n| 1 | 2 |\n\n```r\nx <- 1\ny\n```\n\n'
            '結論である。[@a]\n次の文。\n行末に空白2つ  \n強制改行は残す。\n')

    def project(self, text: str):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'octavo.toml').write_text('lang = "ja"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        src = d / 'docs/pp/pp.md'
        src.parent.mkdir(parents=True)
        src.write_text(text, encoding='utf-8')
        return d, src

    def run_octavo(self, cwd: Path, *args) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_the_breaks_in_the_middle_of_a_sentence_are_found(self):
        d, _ = self.project(self.TEXT)
        r = self.run_octavo(d, 'check', 'lint')
        self.assertEqual(r.returncode, 1)
        lines = [int(m.group(1)) for m in re.finditer(r'^\s+(\d+):', r.stdout, re.M)]
        self.assertEqual(lines, [7, 9, 12])

    def test_joining_and_splitting(self):
        d, src = self.project(self.TEXT)
        r = self.run_octavo(d, 'fmt', '--apply', '--allow-dirty')
        self.assertEqual(r.returncode, 0, r.stderr)
        out = src.read_text(encoding='utf-8')
        self.assertIn('一つ目の文です。\n二つ目の文で、途中で折り返している。\n「かぎ。の中」は切らない。', out)
        self.assertIn('English text that is wrapped across lines. Another one.', out)
        self.assertIn('- 項目は長くて続きがある。\n- 次', out)
        self.assertIn('```r\nx <- 1\ny\n```', out)
        self.assertIn('| a | b |\n|---|---|\n| 1 | 2 |', out)
        self.assertIn('結論である。[@a]\n次の文。', out)
        self.assertIn('行末に空白2つ  \n強制改行は残す。', out)
        r2 = self.run_octavo(d, 'fmt', '--apply', '--allow-dirty')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertEqual(src.read_text(encoding='utf-8'), out)
        self.assertEqual(self.run_octavo(d, 'check', 'lint').returncode, 0)

    def test_no_split_only_joins(self):
        d, src = self.project(self.TEXT)
        r = self.run_octavo(d, 'fmt', '--no-split', '--apply', '--allow-dirty')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('一つ目の文です。二つ目の文で、途中で折り返している。', src.read_text(encoding='utf-8'))

    def test_lint_reports_them_and_fmt_rewrites(self):
        d, src = self.project('---\ntitle: T\n---\n\n# はじめに\n\n本文が長くて、\n折り返している。\n')
        r_lint = self.run_octavo(d, 'check', 'lint')
        self.assertEqual(r_lint.returncode, 1)
        self.assertIn('1 line breaks in the middle of a sentence', r_lint.stdout)
        r_dry = self.run_octavo(d, 'fmt')
        self.assertEqual(r_dry.returncode, 0, r_dry.stderr)
        self.assertIn('--apply', r_dry.stdout)
        self.assertIn('折り返している。', src.read_text(encoding='utf-8').split('\n本文が長くて、')[1])
        r_apply = self.run_octavo(d, 'fmt', '--apply', '--allow-dirty')
        self.assertEqual(r_apply.returncode, 0, r_apply.stderr)
        self.assertIn('本文が長くて、折り返している。', src.read_text(encoding='utf-8'))
        self.assertEqual(self.run_octavo(d, 'check', 'lint').returncode, 0)
