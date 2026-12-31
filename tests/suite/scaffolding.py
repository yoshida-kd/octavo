# -*- coding: utf-8 -*-
"""octavo init and new, and the templates."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from suite.common import ALL_KINDS, ded, ROOT, rust_octavo


class Placeholders(unittest.TestCase):
    """Placeholder figures written for example projects and selftest fixtures."""

    def test_placeholder_png_and_pdf_are_valid(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(d / '.xdg'))
        r = subprocess.run([str(rust_octavo()), 'init', str(d / 'p'), '--example'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        figs = d / 'p' / 'assets' / 'figures'
        png = (figs / 'trend.png').read_bytes()
        self.assertEqual(png[:8], b'\x89PNG\r\n\x1a\n')
        self.assertIn(b'IHDR', png[:32])
        self.assertTrue(png.rstrip().endswith(b'IEND\xaeB`\x82'))

        pdf = (figs / 'trend.pdf').read_bytes()
        self.assertTrue(pdf.startswith(b'%PDF-'))
        self.assertTrue(pdf.rstrip().endswith(b'%%EOF'))
        start = int(pdf.split(b'startxref')[1].split()[0])
        self.assertEqual(pdf[start:start + 4], b'xref')
        table = pdf[start:].split(b'\n')[3:8]      # after xref / 0 N / free entry
        for i, line in enumerate(table, start=1):
            off = int(line.split()[0])
            self.assertEqual(pdf[off:off + 5], f'{i} 0 o'.encode())

    def test_selftest_fixtures_are_coherent(self):
        selftest_dir = ROOT / 'rust' / 'src' / 'selftest'
        draft = (selftest_dir / 'draft.md').read_text(encoding='utf-8')
        bib_text = (selftest_dir / 'literature.bib').read_text(encoding='utf-8')
        self.assertIn('\\poscite{smith2003}', draft)
        self.assertIn('@smith2003', bib_text.replace('@article{', '@'))
        for key in ('smith2003', 'yamada2020', 'exampleorg2011'):
            self.assertIn(key, bib_text)


class ProjectScaffold(unittest.TestCase):
    """octavo init creates the project tree and octavo new adds manuscripts and analyses."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_init_makes_the_research_tree_and_no_manuscript(self):
        d = self.d / 'p'
        r = self.run_octavo('init', str(d))
        self.assertEqual(r.returncode, 0, r.stderr)
        for rel in ('figures/.gitkeep', 'literature/literature.bib',
                    'octavo.toml', 'AGENTS.md', 'CLAUDE.md', 'README.md', '.gitignore'):
            self.assertTrue((d / rel).exists(), rel)
        for rel in ('draft.md', 'appendix.md', 'papers', 'slides', 'lectures', 'build',
                    'analysis', 'data', 'tables', 'results', 'requirements.txt'):
            self.assertFalse((d / rel).exists(), rel)
        docs = json.loads(self.run_octavo('documents', '--json', cwd=d).stdout)['documents']
        self.assertEqual(docs, [])

    def test_init_writes_nothing_to_delete_later(self):
        """By default init writes no examples, placeholder values/figures, or notes/refs."""
        for lang in ('ja', 'en'):
            d = self.d / f'bare-{lang}'
            self.assertEqual(self.run_octavo('init', str(d), '--lang', lang).returncode, 0)
            for rel in ('results', 'assets/figures/trend.png', 'assets/figures/trend.pdf',
                        'assets/tables/summary.typ', 'notes', 'refs'):
                self.assertFalse((d / rel).exists(), rel)
            for f in d.rglob('*'):
                if f.is_file() and f.name != 'AGENTS.md':
                    text = f.read_text(encoding='utf-8', errors='replace')
                    self.assertNotIn('octavo:example', text, f)
                    self.assertNotIn('@article', text, f)
                    self.assertNotIn('set.seed', text, f)
            self.assertLess(len((d / 'README.md').read_text(encoding='utf-8').splitlines()), 20)
            items = {i['label']: i for i in json.loads(
                self.run_octavo('check', '--json', cwd=d).stdout)['items']}
            self.assertTrue(items['template leftovers']['ok'])

    def test_new_writes_only_headings(self):
        d = self.d / 'proj'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis').returncode, 0)
        for kind, name in ALL_KINDS:
            self.assertEqual(self.run_octavo('new', kind, name, cwd=d).returncode, 0)
        for rel in ('docs/paper/paper.md', 'docs/slides/slides.md', 'docs/講義/講義.md'):
            text = (d / rel).read_text(encoding='utf-8')
            self.assertNotIn('octavo:example', text, rel)
            self.assertNotIn('{{', text, rel)
            self.assertNotIn('<!--', text, rel)
            self.assertRegex(text, r'\n#{1,2} ', rel)
        docs = {doc['name']: doc for doc in json.loads(
            self.run_octavo('documents', '--json', cwd=d).stdout)['documents']}
        self.assertEqual([p['name'] for p in docs['講義']['parts']], ['講義-01'])
        self.assertFalse((d / 'docs/paper/appendix.md').exists())
        self.assertFalse((d / 'docs/paper/main.tex').exists())
        self.assertTrue((d / 'docs/paper/main.typ').is_file())
        self.assertIsNone(docs['paper']['appendix'])

    def test_appendix_and_tex_can_be_added_to_an_existing_paper(self):
        d = self.d / 'proj'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'paper=mypaper').returncode, 0)
        paper = d / 'docs/mypaper/mypaper.md'
        paper.write_text('# 書きかけ\n', encoding='utf-8')
        r = self.run_octavo('new', 'paper', 'mypaper', '--appendix', '--tex', cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(paper.read_text(encoding='utf-8'), '# 書きかけ\n')
        self.assertTrue((d / 'docs/mypaper/appendix.md').is_file())
        self.assertTrue((d / 'docs/mypaper/main.tex').is_file())
        docs = {doc['name']: doc for doc in json.loads(
            self.run_octavo('documents', '--json', cwd=d).stdout)['documents']}
        self.assertEqual(Path(docs['mypaper']['appendix']).resolve(),
                         (d / 'docs/mypaper/appendix.md').resolve())
        r_bad = self.run_octavo('new', 'slides', 'deck', '--appendix', cwd=d)
        self.assertEqual(r_bad.returncode, 1)
        self.assertFalse((d / 'docs/deck/deck.md').exists())

    def test_init_example_is_a_whole_example(self):
        d = self.d / 'demo'
        r = self.run_octavo('init', str(d), '--example')
        self.assertEqual(r.returncode, 0, r.stderr)
        for rel in ('assets/values/analysis.json', 'assets/figures/trend.png', 'assets/figures/trend.pdf',
                    'assets/tables/summary.typ', 'docs/example-paper/example-paper.md',
                    'docs/example-paper/appendix.md', 'docs/example-paper/main.typ'):
            self.assertTrue((d / rel).exists(), rel)
        self.assertIn('set.seed', (d / 'analysis/analysis.qmd').read_text(encoding='utf-8'))
        self.assertIn('@article', (d / 'literature/literature.bib').read_text(encoding='utf-8'))
        docs = json.loads(self.run_octavo('documents', '--json', cwd=d).stdout)['documents']
        self.assertEqual([doc['name'] for doc in docs], ['example-paper'])
        vals = json.loads(self.run_octavo('values', '--json', cwd=d).stdout)
        self.assertTrue(vals['referenced'])
        self.assertEqual(vals['missing'], [])
        self.assertTrue(vals['placeholder'])
        items = {i['label']: i for i in json.loads(
            self.run_octavo('check', '--json', cwd=d).stdout)['items']}
        self.assertFalse(items['template leftovers']['ok'])

    def test_the_project_does_not_depend_on_what_is_added(self):
        """Shared project files from init are identical regardless of document kind."""
        a = self.d / 'a' / 'proj'
        b = self.d / 'b' / 'proj'
        self.assertEqual(self.run_octavo('init', str(a), '--with', 'analysis,paper=x', '--example').returncode, 0)
        self.assertEqual(self.run_octavo('init', str(b), '--with', 'analysis,lecture=x', '--example').returncode, 0)
        for rel in ('octavo.toml', 'README.md', '.gitignore', 'analysis/analysis.qmd'):
            self.assertEqual((a / rel).read_text(encoding='utf-8'),
                             (b / rel).read_text(encoding='utf-8'), rel)
        common = lambda p: (p / 'AGENTS.md').read_text(encoding='utf-8').split(
            '<!-- octavo:section analysis -->')[0]
        self.assertEqual(common(a), common(b))

    def test_new_puts_each_kind_where_the_config_finds_it(self):
        d = self.d / 'proj'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis', '--example').returncode, 0)
        for args in (('new', 'paper', 'mypaper', '--appendix', '--example'),
                     ('new', 'slides', 'keynote', '--example'),
                     ('new', 'slides', 'deck', '--example'),
                     ('new', 'lecture', 'intro', '--example')):
            self.assertEqual(self.run_octavo(*args, cwd=d).returncode, 0, args)
        docs = {doc['name']: doc for doc in json.loads(
            self.run_octavo('documents', '--json', cwd=d).stdout)['documents']}
        self.assertEqual(sorted(docs), ['deck', 'intro', 'keynote', 'mypaper'])
        mypaper = docs['mypaper']
        self.assertEqual(mypaper['profile'], 'paper')
        self.assertEqual(Path(mypaper['src']).resolve(), (d / 'docs/mypaper/mypaper.md').resolve())
        self.assertEqual(Path(mypaper['appendix']).resolve(), (d / 'docs/mypaper/appendix.md').resolve())
        self.assertEqual(docs['keynote']['targets'], ['typst-slides'])
        intro = docs['intro']
        self.assertEqual(intro['profile'], 'handout')
        self.assertTrue(intro['parts'])
        self.assertEqual(intro['targets'], ['typst', 'typst-slides'])
        self.assertTrue((d / 'docs/mypaper/main.typ').is_file())
        self.assertFalse((d / 'docs/mypaper/main.tex').exists())
        self.assertFalse((d / 'build').exists())

    def test_the_paper_title_comes_from_the_manuscript(self):
        d = self.d / 'pm'
        self.assertEqual(self.run_octavo('init', str(d), '--lang', 'en', '--with', 'paper=p').returncode, 0)
        (d / 'docs/p/p.md').write_text(ded("""
            ---
            title: A [bracketed] title
            author: [Ann Lee, Bob Ito]
            institute: Kobe University
            email: ann@example.org
            outputs: [pdf]
            ---

            # Intro

            Text.
        """), encoding='utf-8')
        r = self.run_octavo('build', 'p', '--to', 'pdf', '--no-analysis', '--no-citations', '--offline', cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        meta = (d / 'build/pdf/p/article.typ').read_text(encoding='utf-8')
        self.assertIn('title: [A \\[bracketed\\] title]', meta)
        self.assertIn('author: ([Ann Lee], [Bob Ito], )', meta)
        self.assertIn('email: "ann@example.org"', meta)
        r_anon = self.run_octavo('build', 'p', '--to', 'pdf', '--anonymous',
                                 '--no-analysis', '--no-citations', '--offline', cwd=d)
        self.assertEqual(r_anon.returncode, 0, r_anon.stderr)
        meta_anon = (d / 'build/pdf/p/article.typ').read_text(encoding='utf-8')
        self.assertIn('author: none', meta_anon)
        self.assertIn('affiliation: none', meta_anon)
        self.assertIn('email: none', meta_anon)
        self.assertIn('anonymous: true', meta_anon)

    def test_layout_templates_follow_the_language(self):
        for lang, typ_title, tex_title, avoid in (
                ('ja', '原稿の冒頭', '論文タイトル', 'top of the'),
                ('en', 'top of the', 'Paper Title', '原稿の冒頭')):
            d = self.d / f'lang-{lang}'
            self.assertEqual(self.run_octavo('init', str(d), '--lang', lang, '--with', 'paper=p').returncode, 0)
            self.assertEqual(self.run_octavo('new', 'paper', 'p', '--tex', cwd=d).returncode, 0)
            typ = (d / 'docs/p/main.typ').read_text(encoding='utf-8')
            tex = (d / 'docs/p/main.tex').read_text(encoding='utf-8')
            self.assertIn(typ_title, typ)
            self.assertNotIn(avoid, typ)
            self.assertIn(tex_title, tex)
            # Strip comments to verify active anonymous guards and appendix split.
            typ_code = '\n'.join(l.split('//', 1)[0] for l in typ.splitlines())
            self.assertTrue('octavo-article' in typ_code or re.search(r'#if\s+anonymous\b', typ_code))
            self.assertIn('octavo-part == "appendix"', typ)
            self.assertIn('octavo-part', typ_code)
            tex_code = '\n'.join(re.split(r'(?<!\\)%', l, maxsplit=1)[0] for l in tex.splitlines())
            self.assertRegex(tex_code, r'(?<!\\newif)\\ifanonymous')
            self.assertLess(tex.index(r'\newif\ifanonymous'), tex.index(r'\title{'))

    def test_new_refuses_a_taken_name(self):
        # In the legacy layout, slides/x.md and lectures/x.md share the document name x.
        d = self.d / 'taken'
        self.assertEqual(self.run_octavo('init', str(d)).returncode, 0)
        cfg = d / 'octavo.toml'
        cfg.write_text(cfg.read_text(encoding='utf-8').replace('[documents.docs]\nsrc = "docs/*/"\n', ''),
                       encoding='utf-8')
        self.assertEqual(self.run_octavo('new', 'slides', 'x', cwd=d).returncode, 0)
        r = self.run_octavo('new', 'lecture', 'x', cwd=d)
        self.assertEqual(r.returncode, 1)
        self.assertFalse((d / 'lectures/x.md').exists())

    def test_new_refuses_names_that_are_not_one_path_part(self):
        d = self.d / 'badnames'
        self.assertEqual(self.run_octavo('init', str(d)).returncode, 0)
        for bad in ('a b', 'a/b', '.x', ''):
            r = self.run_octavo('new', 'slides', bad, cwd=d)
            self.assertEqual(r.returncode, 1, bad)
        self.assertFalse((d / 'docs').exists())

    def test_no_old_paper_names_survive(self):
        old = re.compile(r'paper\.config|paper\.R\b|\bpt_[a-z]|PAPER_[A-Z]'
                         r'|\bpaper (build|init|values|check)\b|--kind\b')
        for lang in ('ja', 'en'):
            d = self.d / f'names-{lang}'
            self.assertEqual(self.run_octavo(
                'init', str(d), '--lang', lang, '--all', '--example').returncode, 0)
            for f in d.rglob('*'):
                if f.is_file() and f.suffix not in ('.png', '.pdf', '.pyc'):
                    m = old.search(f.read_text(encoding='utf-8'))
                    self.assertIsNone(m, f'{f.relative_to(d)}: {m and m.group(0)}')

    def test_no_container(self):
        d = self.d / 'nocontainer'
        self.assertEqual(self.run_octavo('init', str(d), '--all', '--example').returncode, 0)
        self.assertFalse((d / '.devcontainer').exists())
        for f in d.rglob('*.md'):
            self.assertNotIn('devcontainer', f.read_text(encoding='utf-8'), f.relative_to(d))

    def test_refs_and_notes_are_distinct_places(self):
        d = self.d / 'refsnotes'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis').returncode, 0)
        self.assertFalse((d / 'refs').exists())
        self.assertFalse((d / 'notes').exists())
        rules = [l.strip() for l in (d / '.gitignore').read_text(encoding='utf-8')
                 .splitlines() if l.strip() and not l.startswith('#')]
        self.assertNotIn('refs/', rules)
        claude = (d / 'AGENTS.md').read_text(encoding='utf-8')
        self.assertIn('refs/', claude)
        self.assertIn('notes/', claude)

    def test_templates_are_marked_as_templates(self):
        d = self.d / 'marked'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis', '--example').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'paper', '--appendix', '--example', cwd=d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'slides', 'slides', '--example', cwd=d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'lecture', '講義', '--example', cwd=d).returncode, 0)
        items = {i['label']: i for i in json.loads(
            self.run_octavo('check', '--json', cwd=d).stdout)['items']}
        leftovers = '\n'.join(items['template leftovers']['lines'])
        for f in ('docs/paper/paper.md', 'docs/paper/appendix.md',
                  'docs/slides/slides.md', 'docs/講義/講義.md',
                  'analysis/analysis.qmd', 'literature/literature.bib'):
            self.assertIn(f, leftovers, f)
        vals = json.loads(self.run_octavo('values', '--json', cwd=d).stdout)
        self.assertEqual(vals['placeholder'], ['analysis.json'])
        phf = items['placeholder figures and tables']['lines']
        self.assertIn('assets/figures/trend.png', phf)
        self.assertIn('assets/figures/trend.pdf', phf)

    def test_analysis_env_scaffolding(self):
        d = self.d / 'envscaf'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis').returncode, 0)
        req = (d / 'requirements.txt').read_text(encoding='utf-8')
        self.assertIn('octavo env', req)
        rules = [l.strip() for l in (d / '.gitignore').read_text(encoding='utf-8')
                 .splitlines() if l.strip() and not l.startswith('#')]
        for pat in ('.venv/', 'renv/library/'):
            self.assertIn(pat, rules)
        for keep in ('requirements.txt', 'renv.lock'):
            self.assertNotIn(keep, rules)
        text = (d / 'AGENTS.md').read_text(encoding='utf-8')
        self.assertIn('renv::snapshot()', text)
        self.assertIn('.venv', text)
        self.assertIn('octavo env', text)
        self.assertIn('octavo env', (d / 'README.md').read_text(encoding='utf-8'))

    def test_templates_render_cleanly(self):
        for lang in ('ja', 'en'):
            d = self.d / f'clean-{lang}'
            self.assertEqual(self.run_octavo(
                'init', str(d), '--lang', lang, '--all', '--example').returncode, 0)
            for f in list(d.rglob('*.md')) + [d / 'octavo.toml']:
                text = f.read_text(encoding='utf-8')
                where = f'{lang}/{f.relative_to(d)}'
                self.assertNotIn('@@', text, where)
                self.assertNotRegex(text, r'<!-- (if:|endif)', where)

    def test_claude_md_grows_with_what_is_added(self):
        d = self.d / 'proj'
        self.assertEqual(self.run_octavo('init', str(d)).returncode, 0)
        claude = d / 'AGENTS.md'
        text = claude.read_text(encoding='utf-8')
        self.assertIn('"proj"', text)
        for s in ('octavo new paper', 'octavo new slides', 'octavo new lecture',
                  'octavo new analysis'):
            self.assertIn(s, text)
        for s in ('data/raw', '## Submitting', '## Lecture notes'):
            self.assertNotIn(s, text)
        self.assertEqual(self.run_octavo('new', 'slides', 'talk', cwd=d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'lecture', 'course', cwd=d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', 'model', cwd=d).returncode, 0)
        text = claude.read_text(encoding='utf-8')
        self.assertIn('## Lecture notes', text)
        self.assertIn('ov_value', text)
        self.assertNotIn('## Submitting', text)
        self.assertEqual(text.count('<!-- octavo:section slides -->'), 1)
        self.assertEqual(self.run_octavo('new', 'paper', 'p', cwd=d).returncode, 0)
        self.assertIn('## Submitting', claude.read_text(encoding='utf-8'))
        # Removing AGENTS.md must not recreate it on the next new.
        claude.unlink()
        self.assertEqual(self.run_octavo('new', 'paper', 'q', cwd=d).returncode, 0)
        self.assertFalse(claude.exists())

    def test_init_with_parts(self):
        d = self.d / 'study'
        r = self.run_octavo('init', str(d), '--with', 'analysis, paper=mine')
        self.assertEqual(r.returncode, 0, r.stderr)
        for rel in ('analysis/analysis.qmd', 'analysis/octavo.R', 'data/raw/README.md',
                    'requirements.txt', 'docs/mine/mine.md', 'docs/mine/main.typ'):
            self.assertTrue((d / rel).exists(), rel)
        self.assertFalse((d / 'slides').exists())
        self.assertFalse((d / 'lectures').exists())
        docs = json.loads(self.run_octavo('documents', '--json', cwd=d).stdout)['documents']
        self.assertEqual([doc['name'] for doc in docs], ['mine'])
        self.assertEqual(self.run_octavo('init', str(self.d / 'all'), '--all').returncode, 0)
        self.assertEqual(self.run_octavo('init', str(self.d / 'bad'), '--with', 'flyer').returncode, 2)
        for rel in ('analysis/analysis.qmd', 'docs/paper/paper.md', 'docs/slides/slides.md',
                    'docs/lecture/lecture.md', 'docs/poster/poster.md'):
            self.assertTrue((self.d / 'all' / rel).exists(), rel)
        self.assertFalse((self.d / 'bad').exists())

    def test_an_example_brings_what_it_uses(self):
        """Adding an example manuscript also brings example values, figures, and bib entries."""
        d = self.d / 'bare'
        self.assertEqual(self.run_octavo('init', str(d)).returncode, 0)
        (d / 'literature/literature.bib').write_text('@book{mine2024, title={Mine}}\n', encoding='utf-8')
        self.assertEqual(self.run_octavo('new', 'slides', 'deck', '--example', cwd=d).returncode, 0)
        vals = json.loads(self.run_octavo('values', '--json', cwd=d).stdout)
        self.assertEqual(vals['missing'], [])
        self.assertTrue(vals['referenced'])
        self.assertTrue((d / 'assets/figures/trend.png').exists())
        bib = (d / 'literature/literature.bib').read_text(encoding='utf-8')
        self.assertIn('mine2024', bib)
        self.assertIn('yamada2020', bib)
        self.assertEqual(self.run_octavo('new', 'paper', 'p', '--example', cwd=d).returncode, 0)
        self.assertEqual((d / 'literature/literature.bib').read_text(encoding='utf-8').count('yamada2020'), 1)
        self.assertEqual(sorted(p.name for p in (d / 'analysis').glob('*.qmd')), ['analysis.qmd'])
        # Do not overwrite an existing analysis.qmd when adding an example later.
        d2 = self.d / 'mine'
        self.assertEqual(self.run_octavo('init', str(d2), '--with', 'analysis=analysis').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'p', '--example', cwd=d2).returncode, 0)
        self.assertNotIn('set.seed', (d2 / 'analysis/analysis.qmd').read_text(encoding='utf-8'))
        self.assertIn('set.seed', (d2 / 'analysis/example.qmd').read_text(encoding='utf-8'))

    def test_new_analysis(self):
        d = self.d / 'talk'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'slides=talk').returncode, 0)
        self.assertFalse((d / 'analysis').exists())
        self.assertEqual(self.run_octavo('new', 'analysis', '01-clean.qmd', cwd=d).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', '02-model', cwd=d).returncode, 0)
        units = json.loads(self.run_octavo('analysis', '--json', cwd=d).stdout)['units']
        self.assertEqual([u['key'] for u in units], ['analysis/01-clean.qmd', 'analysis/02-model.qmd'])
        for rel in ('analysis/octavo.R', 'data/raw/README.md', 'data/derived/.gitkeep',
                    'assets/tables/.gitkeep', 'requirements.txt'):
            self.assertTrue((d / rel).exists(), rel)
        self.assertEqual(self.run_octavo('new', 'analysis', 'x', '--appendix', cwd=d).returncode, 1)

    def test_check_says_nothing_about_an_analysis_there_is_not(self):
        d = self.d / 'talk'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'slides=talk').returncode, 0)
        labels = [i['label'] for i in json.loads(
            self.run_octavo('check', '--json', cwd=d).stdout)['items']]
        for s in ('analysis freshness', 'placeholder values', 'environment record'):
            self.assertNotIn(s, labels)

    def test_english_project_docs(self):
        d = self.d / 'en-docs'
        self.assertEqual(self.run_octavo('init', str(d), '--lang', 'en', '--with', 'analysis').returncode, 0)
        claude = (d / 'AGENTS.md').read_text(encoding='utf-8')
        readme = (d / 'README.md').read_text(encoding='utf-8')
        self.assertIn('About this repository', claude)
        self.assertIn('octavo new lecture', claude)
        self.assertNotIn('@@', claude)
        self.assertNotIn('@@', readme)

    def test_gitignore_keeps_raw_data_out_but_keeps_its_readme(self):
        d = self.d / 'gi'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis').returncode, 0)
        text = (d / '.gitignore').read_text(encoding='utf-8')
        self.assertIn('data/raw/*', text)
        self.assertIn('!data/raw/README.md', text)
        self.assertIn('data/derived/*', text)

    @unittest.skipUnless(shutil.which('git'), 'git is required')
    def test_git_tracks_the_layout_but_no_generated_output(self):
        """Hand-edited main.typ and main.tex are tracked; build/ is ignored."""
        d = self.d / 'git-track'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'paper=mypaper').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'mypaper', '--tex', cwd=d).returncode, 0)
        (d / 'build/typst/mypaper').mkdir(parents=True)
        (d / 'build/typst/mypaper/body.typ').write_text('x', encoding='utf-8')
        (d / 'build/typst/mypaper/main.typ').write_text('x', encoding='utf-8')
        (d / 'build/typst-slides').mkdir(parents=True)
        (d / 'build/typst-slides/talk.pdf').write_text('x', encoding='utf-8')
        subprocess.run(['git', 'init', '-q'], cwd=d, check=True)
        subprocess.run(['git', 'add', '-A'], cwd=d, check=True)
        files = subprocess.run(['git', 'ls-files'], cwd=d, check=True,
                               capture_output=True, text=True, encoding='utf-8').stdout.splitlines()
        self.assertIn('docs/mypaper/main.typ', files)
        self.assertIn('docs/mypaper/main.tex', files)
        self.assertFalse([f for f in files if f.startswith('build/')], files)

    def test_generated_config_registers_the_analysis(self):
        d = self.d / 'reg'
        self.assertEqual(self.run_octavo('init', str(d), '--with', 'analysis').returncode, 0)
        units = json.loads(self.run_octavo('analysis', '--json', cwd=d).stdout)['units']
        self.assertEqual([Path(u['src']).name for u in units], ['analysis.qmd'])
        vals = json.loads(self.run_octavo('values', '--json', cwd=d).stdout)
        self.assertEqual(Path(vals['values_dir']).name, 'values')

    def test_manuscript_placeholders_resolve_out_of_the_box(self):
        """Every {{...}} in example manuscript templates resolves before running analysis."""
        for lang in ('ja', 'en'):
            d = self.d / f'ph-{lang}'
            self.assertEqual(self.run_octavo(
                'init', str(d), '--lang', lang, '--all', '--example').returncode, 0)
            vals = json.loads(self.run_octavo('values', '--json', cwd=d).stdout)
            self.assertEqual(vals['missing'], [], lang)
            docs_using = {doc for names in vals['referenced'].values() for doc in names}
            for doc in ('paper', 'slides', 'lecture'):
                self.assertIn(doc, docs_using, f'{lang}/{doc}')

    def test_lecture_template_splits_into_sessions(self):
        for lang in ('ja', 'en'):
            d = self.d / f'lec-{lang}'
            self.assertEqual(self.run_octavo(
                'init', str(d), '--lang', lang, '--with', 'lecture=x', '--example').returncode, 0)
            docs = {doc['name']: doc for doc in json.loads(
                self.run_octavo('documents', '--json', cwd=d).stdout)['documents']}
            self.assertEqual([p['name'] for p in docs['x']['parts']], ['x-01', 'x-02'])


class TemplateOverrides(unittest.TestCase):
    """Templates resolve project -> user -> bundled across init, new, template, and build."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.home = self.d / 'config'
        self.user = self.home / 'octavo' / 'templates'

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None, xdg: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(xdg or self.home))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_the_languages_ship_the_same_files(self):
        """ja and en template trees must contain the exact same files."""
        r = self.run_octavo('template', 'list', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        names = [row['name'] for row in json.loads(r.stdout)['templates']]
        for group in ('manuscripts', 'paper', 'replication'):
            ja = {n.split('/', 2)[2] for n in names if n.startswith(f'{group}/ja/')}
            en = {n.split('/', 2)[2] for n in names if n.startswith(f'{group}/en/')}
            self.assertTrue(ja, group)
            self.assertEqual(ja, en, group)

    def test_an_english_project_is_written_in_english(self):
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(proj), '--lang', 'en', '--all', '--example').returncode, 0)
        kana = re.compile(r'[\u3040-\u30ff]')
        for p in proj.rglob('*'):
            if p.is_file() and p.suffix in ('.md', '.qmd', '.py', '.bib', '.txt', '.json', '') \
                    and 'CLAUDE' not in p.name:
                text = p.read_text(encoding='utf-8', errors='replace')
                self.assertIsNone(kana.search(text), p.relative_to(proj))

    def test_every_file_init_writes_is_listed(self):
        """Every template written by init appears in octavo template list."""
        r = self.run_octavo('template', 'list', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        names = {row['name'] for row in json.loads(r.stdout)['templates']}
        tdir = ROOT / 'templates'
        for top in ('project', 'analysis'):
            for sub in ('common', 'en'):
                base = tdir / top / sub
                if base.is_dir():
                    for f in base.rglob('*'):
                        if f.is_file():
                            rel = f.relative_to(tdir).as_posix()
                            self.assertIn(rel, names, rel)
        self.assertIn('project/en/README.md', names)
        self.assertIn('analysis/en/data/raw/README.md', names)
        for section in ('common', 'analysis', 'paper', 'slides'):
            self.assertIn(f'claude/en/{section}.md', names)

    def test_the_shared_files_are_english_whatever_the_language(self):
        """Shared project files stay English while manuscript lang and default author follow --lang."""
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo(
            'init', str(proj), '--lang', 'ja', '--with', 'analysis,paper=pp', '--example').returncode, 0)
        kana = re.compile(r'[\u3040-\u30ff]')
        for rel in ('AGENTS.md', 'CLAUDE.md', 'README.md', '.gitignore', 'data/raw/README.md',
                    'requirements.txt'):
            self.assertIsNone(kana.search((proj / rel).read_text(encoding='utf-8')), rel)
        conf = (proj / 'octavo.toml').read_text(encoding='utf-8')
        self.assertIn('lang = "ja"', conf)
        self.assertIn('author = "著者名"', conf)
        settings = {s['key']: s['value'] for s in json.loads(
            self.run_octavo('config', '--json', cwd=proj).stdout)['settings']}
        self.assertEqual(settings['lang'], 'ja')
        self.assertTrue(kana.search((proj / 'docs/pp/pp.md').read_text(encoding='utf-8')))

    def test_refs_private_stays_out_of_git(self):
        lines = (ROOT / 'templates/project/en/gitignore').read_text(encoding='utf-8').splitlines()
        self.assertIn('refs/private/', lines)
        self.assertIn('refs/private/', (ROOT / 'templates/claude/en/common.md').read_text(encoding='utf-8')
                      .replace('  private/', 'refs/private/'))

    def test_an_older_users_japanese_project_templates_still_apply(self):
        """User overrides under project/ja/ apply to Japanese projects only."""
        xdg = self.d / 'xdg'
        (xdg / 'octavo/templates/project/ja').mkdir(parents=True)
        (xdg / 'octavo/templates/project/ja/README.md').write_text('# 自分の @@NAME@@\n', encoding='utf-8')
        self.assertEqual(self.run_octavo('init', str(self.d / 'ja'), '--lang', 'ja', xdg=xdg).returncode, 0)
        self.assertEqual(self.run_octavo('init', str(self.d / 'en'), '--lang', 'en', xdg=xdg).returncode, 0)
        self.assertEqual((self.d / 'ja/README.md').read_text(encoding='utf-8'), '# 自分の ja\n')
        self.assertNotIn('自分の', (self.d / 'en/README.md').read_text(encoding='utf-8'))

    @unittest.skipUnless((ROOT / '.git').exists() and shutil.which('git'), 'git checkout is required')
    def test_every_template_goes_public(self):
        """No bundled template is dropped by export-ignore in .gitattributes."""
        r = self.run_octavo('template', 'list', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        files = [f'templates/{row["name"]}' for row in json.loads(r.stdout)['templates']
                 if row['name'] != 'word/reference.docx']
        out = subprocess.run(['git', '-C', str(ROOT), 'check-attr', 'export-ignore', '--', *files],
                             capture_output=True, text=True, encoding='utf-8', check=True).stdout
        dropped = [line.split(':')[0] for line in out.splitlines() if line.endswith(': set')]
        self.assertEqual(dropped, [])

    def test_names_that_escape_are_refused(self):
        for bad in ('../x', '/etc/passwd', ''):
            r = self.run_octavo('template', 'copy', bad, '--user')
            self.assertNotEqual(r.returncode, 0, bad)

    def test_a_user_override_reaches_init_and_new(self):
        (self.user / 'project/ja/notes/reading').mkdir(parents=True)
        (self.user / 'project/ja/notes/reading/README.md').write_text('# 読書メモ @@NAME@@\n', encoding='utf-8')
        (self.user / 'paper/ja').mkdir(parents=True)
        (self.user / 'paper/ja/main.typ').write_text('// 自分の体裁\n', encoding='utf-8')
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(proj), '--lang', 'ja').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'paper', 'mypaper', '--example', cwd=proj).returncode, 0)
        self.assertEqual((proj / 'notes/reading/README.md').read_text(encoding='utf-8'), '# 読書メモ p\n')
        self.assertEqual((proj / 'docs/mypaper/main.typ').read_text(encoding='utf-8'), '// 自分の体裁\n')
        self.assertIn('octavo:example', (proj / 'docs/mypaper/mypaper.md').read_text(encoding='utf-8'))

    def test_copy_list_and_diff(self):
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(proj)).returncode, 0)
        rel = 'slides/typst-slides.typ'
        r = self.run_octavo('template', 'copy', rel, cwd=proj)
        self.assertEqual(r.returncode, 0, r.stderr)
        mine = proj / 'templates' / rel
        self.assertEqual(mine.read_bytes(), (ROOT / 'templates' / rel).read_bytes())
        # Second copy refuses without --force.
        self.assertEqual(self.run_octavo('template', 'copy', rel, cwd=proj).returncode, 1)
        self.assertEqual(self.run_octavo('template', 'copy', rel, '--force', cwd=proj).returncode, 0)
        r_list = self.run_octavo('template', 'list', '--json', cwd=proj)
        rows = {row['name']: row['from'] for row in json.loads(r_list.stdout)['templates']}
        self.assertEqual(rows[rel], 'project')
        self.assertEqual(rows['slides/typst-notes.typ'], 'bundled')
        r_diff1 = self.run_octavo('template', 'diff', rel, cwd=proj)
        self.assertNotIn('@@', r_diff1.stdout)
        mine.write_text(mine.read_text(encoding='utf-8') + '// mine\n', encoding='utf-8')
        r_diff2 = self.run_octavo('template', 'diff', rel, cwd=proj)
        self.assertIn('+// mine', r_diff2.stdout)

    def test_copy_outside_a_project_needs_user(self):
        r1 = self.run_octavo('template', 'copy', 'slides/typst-slides.typ')
        self.assertEqual(r1.returncode, 1)
        self.assertIn('--user', r1.stderr)
        r2 = self.run_octavo('template', 'copy', 'slides/typst-slides.typ', '--user')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertTrue((self.user / 'slides/typst-slides.typ').is_file())
        r3 = self.run_octavo('template', 'copy', 'no/such.typ', '--user')
        self.assertEqual(r3.returncode, 1)

    def test_headers_is_gone(self):
        """Overrides use templates/ only; headers is no longer a config key."""
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(proj)).returncode, 0)
        r = self.run_octavo('config', '--json', cwd=proj)
        self.assertEqual(r.returncode, 0, r.stderr)
        keys = {s['key'] for s in json.loads(r.stdout)['settings']}
        self.assertNotIn('headers', keys)

    def test_a_project_override_reaches_the_build(self):
        proj = self.d / 'p'
        self.assertEqual(self.run_octavo(
            'init', str(proj), '--with', 'slides=deck', '--example').returncode, 0)
        mine = proj / 'templates/slides/typst-slides.typ'
        mine.parent.mkdir(parents=True)
        mine.write_text((ROOT / 'templates/slides/typst-slides.typ')
                        .read_text(encoding='utf-8') + '\n// my-own-look\n', encoding='utf-8')
        r = self.run_octavo('build', 'deck', '--to', 'slides',
                            '--no-analysis', '--no-citations', '--offline', '--json', cwd=proj)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = json.loads(r.stdout)['results'][0]
        self.assertTrue(res['ok'], res['report'])
        self.assertIn('// my-own-look', Path(res['outputs'][0]).read_text(encoding='utf-8'))


class AssetsLayout(unittest.TestCase):
    """Hand-made sources (figures/, tables/) vs generated assets (assets/)."""

    @staticmethod
    def tables() -> dict:
        return json.loads((ROOT / 'rust' / 'src' / 'config' / 'tables.json').read_text(encoding='utf-8'))

    def test_defaults(self):
        d = self.tables()['defaults']
        self.assertEqual((d['figure_src_dir'], d['table_src_dir'], d['figure_dir'],
                          d['table_dir'], d['values_dir']),
                         ('figures', 'tables', 'assets/figures', 'assets/tables',
                          'assets/values'))

    def test_vector_figures_everywhere_but_word(self):
        attrs = self.tables()['backend_attrs']
        for name in ('typst', 'typst-slides', 'typst-notes', 'latex', 'beamer'):
            self.assertEqual(attrs[name]['default_figure_ext'], '.pdf', name)
        self.assertEqual(attrs['docx']['default_figure_ext'], '.png')

    def test_a_hand_placed_photo_is_left_as_it_is(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp).resolve()
            root = d / 'p'
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                       XDG_CONFIG_HOME=str(d / '.xdg'))
            exe = str(rust_octavo())
            self.assertEqual(subprocess.run([exe, 'init', str(root), '--lang', 'en'],
                                            cwd=d, capture_output=True, text=True,
                                            encoding='utf-8', env=env).returncode, 0)
            self.assertEqual(subprocess.run([exe, 'new', 'paper', 'mypaper'],
                                            cwd=root, capture_output=True, text=True,
                                            encoding='utf-8', env=env).returncode, 0)
            (root / 'figures').mkdir(exist_ok=True)
            (root / 'figures' / 'site.png').write_bytes(b'\x89PNG\r\n\x1a\n')
            (root / 'assets' / 'figures').mkdir(parents=True, exist_ok=True)
            (root / 'assets' / 'figures' / 'trend.png').write_bytes(b'\x89PNG\r\n\x1a\n')
            (root / 'assets' / 'figures' / 'trend.pdf').write_bytes(b'%PDF-1.4\n%%EOF\n')
            paper = root / 'docs' / 'mypaper' / 'mypaper.md'
            paper.write_text(
                '---\ntitle: P\noutputs: [pdf]\n---\n\n'
                '![Site](../../figures/site.png){#fig-site}\n\n'
                '![Trend](../../assets/figures/trend.png){#fig-trend}\n',
                encoding='utf-8')
            r = subprocess.run([exe, 'build', 'mypaper', '--to', 'typst', '--no-analysis',
                                '--no-citations', '--offline', '--json'],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
            self.assertIn('figures/site.png', typ)
            self.assertIn('assets/figures/trend.pdf', typ)
            # An explicit figure_ext override changes the generated figure extension.
            cfg = root / 'octavo.toml'
            cfg.write_text(cfg.read_text(encoding='utf-8') + '\n[figure_ext]\ntypst = ".png"\n',
                           encoding='utf-8')
            r = subprocess.run([exe, 'build', 'mypaper', '--to', 'typst', '--no-analysis',
                                '--no-citations', '--offline', '--json'],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            typ = Path(json.loads(r.stdout)['results'][0]['outputs'][0]).read_text(encoding='utf-8')
            self.assertIn('assets/figures/trend.png', typ)

    def test_a_new_project_writes_into_assets(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp).resolve()
            root = d / 'p'
            env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                       XDG_CONFIG_HOME=str(d / '.xdg'))
            r = subprocess.run([str(rust_octavo()), 'init', str(root), '--example'],
                               cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue((root / 'figures').is_dir())
            for rel in ('assets/values/analysis.json', 'assets/figures/trend.pdf',
                        'assets/tables/summary.typ'):
                self.assertTrue((root / rel).is_file(), rel)
            for old in ('results', 'tables'):
                self.assertFalse((root / old).exists(), old)


class PythonScaffold(unittest.TestCase):
    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd=None, extra_env=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'), **(extra_env or {}))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_a_python_analysis_brings_the_python_helper_not_the_r_one(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        r = self.run_octavo('new', 'analysis', 'model', '--engine', 'python', cwd=p)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((p / 'analysis/octavo_helper.py').is_file())
        self.assertFalse((p / 'analysis/octavo.R').exists())
        qmd = (p / 'analysis/model.qmd').read_text(encoding='utf-8')
        self.assertIn('```{python}', qmd)
        self.assertNotIn('```{r}', qmd)
        self.assertNotIn('@@', qmd)
        req = (p / 'requirements.txt').read_text(encoding='utf-8')
        for pkg in ('ipykernel', 'nbformat', 'nbclient', 'pyyaml'):
            self.assertIn(pkg, req.split())
        self.assertIn('<!-- octavo:section analysis-python -->',
                      (p / 'AGENTS.md').read_text(encoding='utf-8'))
        a = self.run_octavo('analysis', '--json', cwd=p)
        self.assertEqual(a.returncode, 0, a.stderr)
        self.assertEqual(json.loads(a.stdout)['units'][0]['engine'], 'python')

    def test_r_and_python_can_live_in_one_project(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'ja').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', 'a', cwd=p).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', 'b', '--engine', 'python', cwd=p).returncode, 0)
        self.assertTrue((p / 'analysis/octavo.R').is_file())
        self.assertTrue((p / 'analysis/octavo_helper.py').is_file())
        a = self.run_octavo('analysis', '--json', cwd=p)
        self.assertEqual(a.returncode, 0, a.stderr)
        self.assertEqual({u['engine'] for u in json.loads(a.stdout)['units']}, {'r', 'python'})

    def test_requirements_are_added_once_and_names_already_there_are_kept(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        (p / 'requirements.txt').write_text('pandas==2.3.1\n', encoding='utf-8')
        self.assertEqual(self.run_octavo('new', 'analysis', 'a', '--engine', 'python', cwd=p).returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', 'b', '--engine', 'python', cwd=p).returncode, 0)
        lines = [ln for ln in (p / 'requirements.txt').read_text(encoding='utf-8').splitlines()
                 if ln.strip() and not ln.startswith('#')]
        self.assertEqual(sorted(lines), sorted(set(lines)))
        self.assertIn('pandas==2.3.1', lines)
        self.assertNotIn('pandas', lines)

    def test_the_examples_resolve_in_both_languages(self):
        for lang in ('ja', 'en'):
            p = self.d / lang
            r = self.run_octavo('init', str(p), '--lang', lang, '--example',
                                '--with', 'analysis,paper=p', '--engine', 'python')
            self.assertEqual(r.returncode, 0, r.stderr)
            qmd = (p / 'analysis/analysis.qmd').read_text(encoding='utf-8')
            self.assertIn('octavo:example', qmd)
            v = self.run_octavo('values', '--json', cwd=p)
            self.assertEqual(v.returncode, 0, v.stderr)
            self.assertTrue({'n_obs', 'coef_x', 'p_x'} <= set(json.loads(v.stdout)['values']))

    def test_an_unknown_engine_is_refused(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        r = self.run_octavo('new', 'analysis', 'a', '--engine', 'julia', cwd=p)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('julia', r.stdout + r.stderr)

    def test_env_is_pending_until_the_venv_exists_and_json_says_so(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        r = self.run_octavo('new', 'analysis', 'a', '--engine', 'python', '--json', cwd=p)
        self.assertEqual(r.returncode, 0, r.stderr)
        res = json.loads(r.stdout.strip().splitlines()[-1])
        self.assertTrue(res['ok'])
        self.assertTrue(res['env_needed'])
        self.assertTrue(res['open'].endswith('a.qmd'))
        (p / '.venv').mkdir()
        # Python-only project does not need renv once .venv exists.
        r = self.run_octavo('new', 'analysis', 'a2', '--engine', 'python', '--json', cwd=p)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(json.loads(r.stdout.strip().splitlines()[-1])['env_needed'])
        # Adding an R .qmd makes renv pending again.
        r = self.run_octavo('new', 'analysis', 'b', '--json', cwd=p)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(json.loads(r.stdout.strip().splitlines()[-1])['env_needed'])

    @unittest.skipIf(os.name == 'nt', 'uses sh stand-ins')
    def test_a_python_only_project_does_not_ask_for_r(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        self.assertEqual(self.run_octavo('new', 'analysis', 'a', '--engine', 'python', cwd=p).returncode, 0)
        b = self.d / 'bin'
        b.mkdir()
        log = self.d / 'calls.log'
        for name in ('uv', 'Rscript'):
            f = b / name
            f.write_text(f'#!/bin/sh\necho "{name} $*" >> "{log}"\n', encoding='utf-8')
            f.chmod(0o755)
        r = self.run_octavo('env', cwd=p, extra_env={'PATH': str(b)})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        calls = log.read_text(encoding='utf-8')
        self.assertIn('uv ', calls)
        self.assertNotIn('Rscript', calls)


class AgentInstructions(unittest.TestCase):
    """Project rules live in AGENTS.md; CLAUDE.md points to it via @AGENTS.md."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd=None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.d,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_agents_md_is_the_source_and_claude_md_points_at_it(self):
        for lang in ('ja', 'en'):
            p = self.d / lang
            self.assertEqual(self.run_octavo('init', str(p), '--lang', lang).returncode, 0)
            self.assertEqual(self.run_octavo('new', 'paper', 'p', cwd=p).returncode, 0)
            self.assertIn('octavo:section common', (p / 'AGENTS.md').read_text(encoding='utf-8'))
            self.assertIn('octavo:section paper', (p / 'AGENTS.md').read_text(encoding='utf-8'))
            stub = (p / 'CLAUDE.md').read_text(encoding='utf-8')
            self.assertEqual(stub.splitlines()[0], '@AGENTS.md')
            self.assertNotIn('octavo:section', stub)            # sections go into AGENTS.md only

    def test_with_agents_md_deleted_nothing_is_appended_to_the_one_line_claude_md(self):
        p = self.d / 'gone'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        stub = (p / 'CLAUDE.md').read_text(encoding='utf-8')
        (p / 'AGENTS.md').unlink()
        self.assertEqual(self.run_octavo('new', 'paper', 'p', cwd=p).returncode, 0)
        self.assertEqual((p / 'CLAUDE.md').read_text(encoding='utf-8'), stub)
        self.assertFalse((p / 'AGENTS.md').exists())
        r = self.run_octavo('migrate', '--json', cwd=p)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn('instructions', [u['key'] for u in json.loads(r.stdout)['updates']])

    def test_a_project_from_before_still_gets_its_sections_in_claude_md(self):
        p = self.d / 'old'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        (p / 'AGENTS.md').unlink()
        (p / 'CLAUDE.md').write_text('# My rules\n\n<!-- octavo:section common -->\nold\n',
                                     encoding='utf-8')
        self.assertEqual(self.run_octavo('new', 'slides', 's', cwd=p).returncode, 0)
        self.assertFalse((p / 'AGENTS.md').exists())
        self.assertIn('octavo:section slides', (p / 'CLAUDE.md').read_text(encoding='utf-8'))

    def test_migrate_moves_the_rules_without_changing_them(self):
        p = self.d / 'old'
        self.assertEqual(self.run_octavo('init', str(p), '--lang', 'en').returncode, 0)
        text = '# My rules\n\nmine, edited by hand\n'
        (p / 'AGENTS.md').unlink()
        (p / 'CLAUDE.md').write_text(text, encoding='utf-8')
        self.assertEqual(self.run_octavo('migrate', '--dry-run', cwd=p).returncode, 0)
        self.assertFalse((p / 'AGENTS.md').exists())
        self.assertEqual(self.run_octavo('migrate', cwd=p).returncode, 0)
        self.assertEqual((p / 'AGENTS.md').read_text(encoding='utf-8'), text)
        self.assertEqual((p / 'CLAUDE.md').read_text(encoding='utf-8').splitlines()[0], '@AGENTS.md')
        # Running migrate a second time does not overwrite AGENTS.md.
        (p / 'AGENTS.md').write_text('edited again\n', encoding='utf-8')
        self.assertEqual(self.run_octavo('migrate', cwd=p).returncode, 0)
        self.assertEqual((p / 'AGENTS.md').read_text(encoding='utf-8'), 'edited again\n')

    def test_the_sections_are_not_named_after_one_assistant(self):
        for lang in ('ja', 'en'):
            for f in (ROOT / 'templates' / 'claude' / lang).glob('*.md'):
                if f.name == 'stub.md':
                    continue
                self.assertNotIn('Claude', f.read_text(encoding='utf-8'), f)


class TidierProject(unittest.TestCase):
    """Bibliography lives in literature/; writing lives in notes/writing/ (legacy writing/ still read)."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)

    def run_octavo(self, cwd: Path, *args, env: dict | None = None) -> subprocess.CompletedProcess:
        e = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                 XDG_CONFIG_HOME=str(self.d / '.xdg'))
        if env:
            e.update(env)
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd,
                              capture_output=True, text=True, encoding='utf-8', env=e)

    def test_a_new_project_keeps_the_bib_in_literature(self):
        p = self.d / 'p'
        self.assertEqual(self.run_octavo(self.d, 'init', str(p)).returncode, 0)
        self.assertTrue((p / 'literature/literature.bib').is_file())
        self.assertFalse((p / 'literature.bib').exists())
        r = self.run_octavo(p, 'checkbib', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        bib_p = Path(json.loads(r.stdout)['bib_file']).resolve()
        self.assertEqual(bib_p.relative_to(p).as_posix(), 'literature/literature.bib')

    def test_an_older_project_keeps_working_with_the_bib_at_the_root(self):
        p = self.d / 'p'
        p.mkdir()
        (p / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        (p / 'literature.bib').write_text('', encoding='utf-8')
        r = self.run_octavo(p, 'checkbib', '--json')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Path(json.loads(r.stdout)['bib_file']).resolve(), (p / 'literature.bib').resolve())

    def test_writing_in_notes_wins_over_the_older_folder(self):
        root = self.d / 'p'
        root.mkdir()
        (root / 'octavo.toml').write_text('lang = "ja"\n', encoding='utf-8')
        for where, text in (('writing', '## old\n'), ('notes/writing', '## new\n## more\n')):
            f = root / where / 'rules/style.md'
            f.parent.mkdir(parents=True)
            f.write_text(text, encoding='utf-8')
        (root / 'writing/rules/legacy.md').write_text('## only old\n', encoding='utf-8')
        r = self.run_octavo(root, 'writing', '--json', env={'XDG_CONFIG_HOME': str(self.d / 'nowhere')})
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)['rules']
        by = {Path(row['path']).name: row for row in got}
        self.assertEqual(set(by), {'style.md', 'legacy.md'})
        self.assertEqual(by['style.md']['entries'], 2)
        self.assertIn('notes', by['style.md']['path'])
