# -*- coding: utf-8 -*-
"""octavo migrate, and old names that keep working."""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from suite.common import ded, HAVE_PANDOC, ROOT, rust_octavo, RustMoved
from suite.settings import TomlSettings


class RustMigrate(RustMoved):
    """`octavo migrate` in the Rust octavo, in every form but the conversion of octavo.config.py."""

    LEGACY = ('lang = "ja"\n\n# the documents\n[documents.papers]\nsrc = "papers/*/paper.md"\nappendix = "papers/*/appendix.md"\n'
              'profile = "paper"\ntargets = ["typst"]\n\n[documents.slides]\nsrc = "slides/*.md"\nprofile = "slides"\n'
              'targets = ["typst-slides", "beamer"]\n\n[documents.lectures]\nsrc = "lectures/*.md"\n'
              'appendix = "lectures/more/*.md"\nprofile = "handout"\n'
              'targets = ["typst"]\nsplit_slides = true\n')
    FILES = {
        'papers/研究/paper.md': '---\nauthor: A\ntargets: [typst]\n---\n\nA note.\n\n# 題: `x` その1\n\n## Intro\n\n'
                               '![a](../../assets/figures/a.png) `![b](b.png)`\n',
        'papers/研究/appendix.md': '# More\n\n![a](<../../assets/fig 1.png>)\n',
        'papers/研究/main.typ': '#let x = 1\n', 'papers/研究/sub/deep.txt': 'x\n', 'papers/研究/.hidden': 'h\n',
        'papers/two/paper.md': '---\ntitle: Mine\n---\n# "Quoted" title\n\n## A\n\nText.\n',
        'papers/three/paper.md': '<!-- only a comment -->\n\n# One\n\n# Two\n\n## A\n\nText.\n',
        'papers/four/paper.md': '# Plain title\n\n### A\n\nText.\n',
        'papers/five/paper.md': 'x\n', 'docs/five/notes.txt': 'taken\n',
        'slides/talk.md': '---\ntitle: T\ntargets : [slides]\n---\n\n# A\n\n![a](../assets/figures/a.png)\n',
        'lectures/lec.md': '# One {#w1}\n\ntext\n', 'lectures/more/lec.md': '# Extra\n\n![a](a.png)\n'}

    def play(self, steps, *a, git=True, **kw):
        kw.setdefault('more', ('git',))
        first = [self.git('init', '-q'), self.git('add', '-A'), self.git('commit', '-q', '-m', 'x')] if git else []
        last = [self.git('status', '--porcelain'), self.no_git] if git else []
        super().play([*first, *steps, *last], *a, **kw)

    def start(self, *more):
        """The older project: its settings, without the paper every project of RustPlay has."""
        return [self.put('octavo.toml', self.LEGACY), lambda root: shutil.rmtree(root / 'docs' / 'paper'),
                self.git('add', '-A'), self.git('commit', '-q', '-m', 'y'), *more]

    def test_docs(self):
        for lang in ('en', 'ja'):
            self.play(self.start(['migrate', '--docs', '--dry-run'], self.edit('slides/talk.md'),
                                 ['migrate', '--docs', '--dry-run'], ['migrate', '--docs'],
                                 ['migrate', '--docs', '--allow-dirty'], self.raw('octavo.toml'), ['documents', '--json'],
                                 ['migrate', '--docs']), lang, files=self.FILES)
            self.assertIn('docs/研究/研究.md', self.outputs())

    def test_docs_with_an_appendix_that_is_found_as_a_manuscript(self):
        """The appendix goes with its manuscript only; one that several share goes with each."""
        own = self.LEGACY.replace('lectures/more/*.md', 'lectures/lec-more.md')
        shared = {'lectures/lec.md': '# One {#w1}\n\ntext\n', 'lectures/lec2.md': '# Two\n\ntext\n',
                  'lectures/lec-more.md': '# Extra\n\n![a](a.png)\n'}
        for lang in ('en', 'ja'):
            self.play([self.put('octavo.toml', own), self.git('add', '-A'), self.git('commit', '-q', '-m', 'y'),
                       ['migrate', '--docs', '--dry-run'], ['migrate', '--docs'], ['documents', '--json']], lang, files=shared)
            files = {k.removeprefix('project/') for k in self.last[2]}
            self.assertIn('docs/lec/appendix.md', files)
            self.assertIn('docs/lec2/appendix.md', files)
            self.assertNotIn('docs/lec-more/lec-more.md', files)
            self.assertFalse([f for f in files if f.startswith('lectures/')])

    def test_docs_without_a_repository(self):
        crlf = {k: v.replace('\n', '\r\n') for k, v in self.FILES.items()}
        steps = self.start(['migrate', '--docs'], self.raw('docs/two/two.md', 'docs/研究/appendix.md', 'docs/研究/研究.md'))
        self.play([s for i, s in enumerate(steps) if i not in (2, 3)], files=crlf, git=False)
        self.assertFalse([k for k in self.last[2] if k.startswith('slides/')])

    def test_docs_already_named_in_the_settings(self):
        for own in ('[documents.docs]\nsrc = "docs/*/"\n', '[documents.docs]\nsrc = "manuscripts/*/"\n',
                    '[documents.others]\nsrc = "docs/*"\n'):
            self.play(self.start(self.put('octavo.toml', self.LEGACY + '\n' + own + '\n\n'),
                                 ['migrate', '--docs', '--allow-dirty'], self.raw('octavo.toml')),
                      files={k: v for k, v in self.FILES.items() if 'five' not in k})

    SYNTAX = ded("""
        ---
        title: 講義
        outputs: [pdf, slides]
        ---

        ::: {.session #week1 title="第1回 はじめに" date="2026-10-02"}
        :::

        # 節

        ## 1枚目

        ::: {.handout-only}
        プリントだけ
        :::

        - [プリントの言い方]{.handout-only}[スライドの言い方]{.slides-only}

        ::: {.slide title="区切った1枚"}
        :::

        - 中身

        ::: {.slide .no-title}
        :::

        - 題なし

        ::: {.slide}
        :::

        - 続き

        ```markdown
        ::: {.handout-only}
        :::
        ```

        <!-- ::: {.slide}
        ::: -->

        ::: {.session title="中身"}

        ::: {.note}
        x
        :::

        :::

        ::: {.session #w3 kind="odd"}
        :::

        ::: {.slide title="a" .other}
        :::

        ::: {.slide title="{b}"}
        :::

        ::: {.slide title="filled"}
        text
        :::

        ::: only-handout
        A
        :::

          ::: {.no-handout .big}
          B
          :::

        handout-only [a]{.not-handout}[b]{.x}
        """)

    def test_syntax(self):
        files = {'docs/lec/lec.md': self.SYNTAX,
                 'docs/lec/appendix.md': '# X\r\n\r\n::: {.handout-only}\r\nx\r\n:::\r\n',
                 'docs/talk/talk.md': '---\ntitle: T\noutputs: [slides]\n---\n\n# A\n\n::: {.slide title="B"}\n:::\n\n'
                                      '- x [y]{.no-handout}\n',
                 'docs/post/post.md': '---\ntitle: P\noutputs: [pdf, poster]\n---\n\n# A\n\n::: {.handout-only}\nx\n:::\n'}
        for lang in ('en', 'ja'):
            self.play([['migrate', '--syntax', '--dry-run'], self.edit('docs/lec/lec.md', '\nMore.\n'), ['migrate', '--syntax'],
                       self.git('commit', '-qam', 'z'), ['migrate', '--syntax'],
                       self.raw('docs/lec/lec.md', 'docs/lec/appendix.md'), ['migrate', '--syntax'],
                       ['migrate', '--syntax', '--json']],
                      lang, files=files, more=('git', 'pandoc'))
            if lang == 'en':
                self.assertEqual(self.outputs().count('every output is the same'), 2, self.outputs())

    def test_syntax_that_would_change_an_output_is_put_back(self):
        # the word is in a title, which is rewritten too
        text = ('---\ntitle: L\noutputs: [pdf, slides]\n---\n\n## S\n\n::: {.example #example-a title="Case (handout-only)"}\n'
                'x\n:::\n\n::: {.slide title="N"}\n:::\n\ny\n')
        for lang in ('en', 'ja'):
            self.play([['migrate', '--syntax'], self.raw('docs/lec/lec.md')], lang, more=('git', 'pandoc'),
                      files={'docs/lec/lec.md': text, 'docs/fine/fine.md': '::: {.slide}\n:::\n\nx\n'})
            self.assertEqual(self.last[2]['docs/lec/lec.md'], text)
            self.assertNotIn('.slide}', self.last[2]['docs/fine/fine.md'])

    def test_syntax_without_pandoc(self):
        self.play([['migrate', '--syntax', '--allow-dirty']], files={'docs/lec/lec.md': self.SYNTAX}, git=False, more=())

    def test_rules(self):
        d = ROOT / 'templates' / 'claude' / 'en'
        section = lambda n: (d / f'{n}.md').read_text(encoding='utf-8').replace('@@NAME@@', 'project')
        now = '\n\n'.join(section(n).rstrip('\n') for n in ('common', 'slides', 'analysis')) + '\n'
        old = 'My own words.\n\n' + now.replace('octavo', 'Octavo', 4).replace('\n\n', '\n\nMine.\n\n', 3) \
            + '\n<!-- octavo:section mine -->\n\nstays\n'
        cases = [now, old, old.replace('\n', '\r\n'), 'No sections.\n', '']
        for lang in ('en', 'ja'):
            for i, text in enumerate(cases):
                name = 'CLAUDE.md' if i == 1 else 'AGENTS.md'
                self.play([self.put(name, text), ['migrate', '--rules', '--dry-run'], ['migrate', '--rules'],
                           self.git('add', '-A'), ['migrate', '--rules'], self.git('commit', '-qm', 'z', '--allow-empty'),
                           ['migrate', '--rules'], self.raw(name, name + '.bak'),
                           self.put(name, old), ['migrate', '--rules'], ['migrate', '--rules', '--allow-dirty'],
                           self.raw(name)], lang)
        self.play([['migrate', '--rules'], self.put('AGENTS.md', old), ['migrate', '--rules'],
                   self.raw('AGENTS.md.bak')], git=False)

    def test_claude_md(self):
        for text in (None, '# Rules\r\n\r\nMine.\r\n', '\n@AGENTS.md\n', ''):
            for lang in ('en', 'ja'):
                put = [self.put('CLAUDE.md', text)] if text is not None else []
                self.play([*put, ['migrate', '--dry-run'], ['migrate'], self.raw('AGENTS.md', 'CLAUDE.md'), ['migrate']],
                          lang, git=False)

    def test_helper(self):
        qmds = {'a.qmd': 'one', 'b.qmd': 'python two'}
        r, py = 'analysis/octavo.R', 'analysis/octavo_helper.py'
        # copies kept as files: a clone of the public repository has no history to take them from
        olds = {}
        for p in sorted((ROOT / 'tests' / 'old-helpers').iterdir()):
            data = p.read_bytes()
            name = p.name.removesuffix('.txt').replace('-results', '')
            olds[name, '-results' in p.name] = data                # (one that wrote to results/)
        cases = [[], [self.put(r, 'mine <- 1\n')], *[
            [self.put(r if name == 'octavo.R' else py, data)] for (name, _), data in sorted(olds.items())]]
        cases += [[self.put(r, data.replace(b'\n', b'\r\n'))] for (name, _), data in olds.items() if name == 'octavo.R'][:1]
        for lang in ('en', 'ja'):
            for case in cases:
                self.play([*case, ['migrate'], ['migrate', '--helper', '--dry-run'], ['migrate', '--helper'], self.raw(r, py),
                           ['migrate', '--helper'], ['migrate']], lang, git=False, qmds=qmds)
        self.play([['migrate', '--helper']], git=False)

    def test_toml(self):
        for lang in ('en', 'ja'):
            self.play([['migrate', '--toml'], ['migrate', '--toml', '--dry-run'],
                       lambda root: (root / 'octavo.toml').rename(root / 'other.toml'),
                       ['migrate', '--toml', '-c', 'other.toml']], lang, git=False)

    # every shape of comment and value the older settings files hold
    OLDER = [
        TomlSettings.OLD,
        ded('''
            # -*- coding: utf-8 -*-
            """Settings of a project.

              Indented words.
            """
            # above

            CONFIG = {  # opened
                # about documents
                'documents': {  # after the brace
                    # about papers
                    'papers': {
                        'src': 'papers/*/paper.md',  # where
                        'targets': [
                            'typst',  # first
                            # in a list
                        ],
                    },  # after papers
                    # at the end of documents
                },

                # a loose note
                # 'figure_dir': 'figs',   # a sample

                #   'csl': 'apa', # 1 # 2
                #'word_limit': 10,
                # 'bib_accepted': {('smith2020', 'no publisher'): 'a report'},
                # 'bad': apa,
                # 'two': 1, 'more': 2

                # ---- 分析
                'analysis': [
                    # shared data
                    {'src': 'analysis/a.qmd', 'manual': True},  # slow
                    # the second
                    {'src': 'analysis/b.qmd', 'deps': ('data/x',
                                                       # inside
                                                       'data/y')},
                ],
                'typst_slides_accent': None,
                'handout_font': 'A', 'font': 'B',   # both
                'meta': {'title': 'It\\'s "T"', 'author': '著者' '名', 'odd key': 1.50},
                'inputs': {},
                'bib_accepted': {
                    # why
                    ('smith2020', 'no publisher'): 'a report',  # really
                    ('smith2020', 'no author'): """x
            y # not a comment""",
                    'lee2021': 'fine',
                },
                'word_limit': 8000,
                'zotero_linked': [],   #
                # 'last': 'one',
                # and words
            }
            # below
            '''),
        "CONFIG = {}\n", "CONFIG = {'lang': 'ja'}", "# a\n\nCONFIG = {'meta': {'title': 'none'}}  # differs\n",
    ]

    def test_toml_from_the_older_settings(self):
        old = 'octavo.config.py'
        for lang in ('en', 'ja'):
            for text in (*self.OLDER, self.OLDER[1].replace('\n', '\r\n')):
                self.play([lambda root: (root / 'octavo.toml').unlink(), self.put(old, text),
                           self.put('draft.md', 'x\n'), ['migrate', '--json'],
                           ['migrate', '--toml', '--dry-run'], ['migrate', '--toml'], self.raw(old, 'octavo.toml'),
                           ['migrate', '--toml', '-c', old], ['migrate', '--json']], lang, git=False)
            # keys that are no setting any more: warned about, and carried over
            self.play([lambda root: (root / 'octavo.toml').unlink(), self.put('draft.md', 'x\n'),
                       self.put(old, "CONFIG = {'table_map': {'a': 1}, 'lang': 'ja', 'results_dir': 'r'}\n"),
                       ['migrate', '--toml'], self.raw(old, 'octavo.toml')], lang, git=False)


class CommandCleanup(unittest.TestCase):
    """Cleaned-up commands: check values|cites|lint, build --sessions, template copy word."""

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--with', 'paper=mine', '--example', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.cfgp = str(self.root / 'octavo.toml')

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None, env: dict | None = None) -> subprocess.CompletedProcess:
        e = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                 XDG_CONFIG_HOME=str(self.d / '.xdg'))
        if env:
            e.update(env)
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=e)

    def test_template_copy_word_is_used_for_word(self):
        if not HAVE_PANDOC:
            self.skipTest('pandoc is required')
        r = self.run_octavo('template', 'copy', 'word')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        ref = self.root / 'templates/word/reference.docx'
        self.assertTrue(ref.is_file())
        r2 = self.run_octavo('template', 'copy', 'word')
        self.assertNotEqual(r2.returncode, 0)
        self.assertIn('--force', r2.stderr)
        r_list = self.run_octavo('template', 'list')
        self.assertEqual(r_list.returncode, 0, r_list.stderr)
        self.assertIn('word/reference.docx', r_list.stdout)
        # Verify the Word build passes --reference-doc pointing to templates/word/reference.docx.
        fake_bin = self.d / 'fake-bin'
        fake_bin.mkdir()
        log = self.d / 'pandoc-args.json'
        script = ded(f"""
            import json, pathlib, sys
            if '-v' in sys.argv or '--version' in sys.argv:
                print('pandoc 3.1.0')
                sys.exit(0)
            pathlib.Path({str(log)!r}).write_text(json.dumps(sys.argv[1:]), encoding='utf-8')
            if '-o' in sys.argv:
                pathlib.Path(sys.argv[sys.argv.index('-o') + 1]).write_bytes(b'PK')
        """)
        if os.name == 'nt':
            py = fake_bin / 'pandoc.py'
            py.write_text(script, encoding='utf-8')
            (fake_bin / 'pandoc.cmd').write_text(f'@"{sys.executable}" "{py}" %*\r\n', encoding='utf-8')
        else:
            shebang = (f'#!{sys.executable}\n'
                       if ' ' not in sys.executable and len(sys.executable) < 100
                       else '#!/usr/bin/env python3\n')
            exe = fake_bin / 'pandoc'
            exe.write_text(shebang + script, encoding='utf-8')
            exe.chmod(0o755)
        rb = self.run_octavo('build', 'mine', '--to', 'word', '--no-analysis', '--no-citations', '--offline',
                             env={'PATH': f'{fake_bin}{os.pathsep}{os.environ.get("PATH", "")}'})
        self.assertEqual(rb.returncode, 0, rb.stdout + rb.stderr)
        args = json.loads(log.read_text(encoding='utf-8'))
        i = args.index('--reference-doc')
        self.assertEqual(Path(args[i + 1]).resolve(), ref.resolve())

    def test_build_sessions_cuts_the_handouts(self):
        p = self.root / 'docs/c/c.md'
        p.parent.mkdir(parents=True)
        p.write_text('---\ntitle: C\noutputs: [pdf]\n---\n\n\\session{One} {#one}\n\n# A\n\nx\n\n'
                     '\\session{Two} {#two}\n\n# B\n\ny\n', encoding='utf-8')
        r = self.run_octavo('build', 'c', '--compile', '--sessions', '--no-analysis', '--offline')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for key in ('one', 'two'):
            self.assertTrue((self.root / f'build/handouts/c-{key}.pdf').is_file(), r.stdout + r.stderr)


class MigrateToDocs(unittest.TestCase):
    """octavo migrate --docs: move manuscripts from legacy folders into docs/<name>/."""

    def setUp(self):
        if not (shutil.which('cargo') and shutil.which('git')):
            self.skipTest('cargo and git are required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.cfgp = self.root / 'octavo.toml'
        # Switch to legacy layout before adding manuscripts.
        text = self.cfgp.read_text(encoding='utf-8')
        text = text.replace('[documents.docs]\nsrc = "docs/*/"\n', '')
        self.cfgp.write_text(text, encoding='utf-8')
        for kind, name, extra in (('paper', 'mine', ['--appendix', '--example']),
                                  ('lecture', 'course', ['--example']),
                                  ('slides', 'talk', ['--example'])):
            rn = self.run_octavo('new', kind, name, *extra)
            self.assertEqual(rn.returncode, 0, rn.stdout + rn.stderr)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    def test_check_says_they_can_be_moved(self):
        r = self.run_octavo('check', '--json')
        self.assertIn(r.returncode, (0, 1), r.stderr)
        rows = {i['label']: i for i in json.loads(r.stdout)['items']}
        self.assertIn('migrate --docs', rows['where manuscripts live']['detail'])
        self.assertTrue(rows['where manuscripts live']['ok'])

    def test_a_dry_run_changes_nothing(self):
        before = sorted(p.relative_to(self.root) for p in self.root.rglob('*'))
        r = self.run_octavo('migrate', '--docs', '--dry-run')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('docs/course/course.md', r.stdout)
        self.assertEqual(before, sorted(p.relative_to(self.root) for p in self.root.rglob('*')))

    def test_it_moves_them_and_they_mean_the_same(self):
        paper = self.root / 'papers/mine/paper.md'
        paper.write_text('---\ntitle: T\ntargets: [typst, docx]\n---\n\n# Old title\n\n## Intro\n\nText.\n',
                         encoding='utf-8')
        talk = self.root / 'slides/talk.md'
        talk.write_text(talk.read_text(encoding='utf-8') + '\n![x](../assets/figures/trend.png)\n',
                        encoding='utf-8')
        before = {d['name']: (d['outputs'], d['sessions'], d['profile'])
                  for d in json.loads(self.run_octavo('documents', '--json').stdout)['documents']}
        r = self.run_octavo('migrate', '--docs')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        docs = json.loads(self.run_octavo('documents', '--json').stdout)['documents']
        after = {d['name']: (d['outputs'], d['sessions'], d['profile']) for d in docs}
        self.assertEqual(before, after)
        self.assertTrue(all(d['rel'].startswith('docs/') for d in docs))
        self.assertTrue((self.root / 'docs/mine/appendix.md').is_file())
        self.assertTrue((self.root / 'docs/mine/main.typ').is_file())
        self.assertFalse((self.root / 'papers/mine').exists())
        text = (self.root / 'docs/mine/mine.md').read_text(encoding='utf-8')
        head = text.split('---')[1]
        self.assertIn('outputs: [pdf, word]', head)
        self.assertNotIn('targets', head)
        self.assertNotIn('# Old title', text)
        self.assertIn('../../assets/figures/trend.png',
                      (self.root / 'docs/talk/talk.md').read_text(encoding='utf-8'))
        self.assertIn('sessions: true', (self.root / 'docs/course/course.md').read_text(encoding='utf-8'))
        self.assertIn('[documents.docs]\nsrc = "docs/*/"', self.cfgp.read_text(encoding='utf-8'))
        r2 = self.run_octavo('migrate', '--docs')
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertIn('nothing to move', r2.stdout)

    def test_it_uses_git_mv_and_stops_on_uncommitted_changes(self):
        def git(*a):
            return subprocess.run(['git', '-C', str(self.root), *a], capture_output=True, text=True)
        git('init', '-q')
        git('add', '-A')
        git('-c', 'user.email=a@b', '-c', 'user.name=a', 'commit', '-qm', 'x')
        talk = self.root / 'slides/talk.md'
        talk.write_text(talk.read_text(encoding='utf-8') + 'more\n', encoding='utf-8')
        r = self.run_octavo('migrate', '--docs')
        self.assertEqual(r.returncode, 1)
        self.assertIn('uncommitted changes', r.stdout)
        self.assertTrue(talk.is_file())
        git('checkout', '--', '.')
        r = self.run_octavo('migrate', '--docs')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        status = git('status', '--porcelain').stdout
        self.assertIn('R  papers/mine/main.typ -> docs/mine/main.typ', status)


class MigrateSyntax(unittest.TestCase):
    """octavo migrate --syntax: rewrite older notation only when built outputs stay identical."""

    OLD = ded("""
        ---
        title: 講義
        outputs: [pdf, slides]
        ---

        ::: {.session #week1 title="第1回 はじめに" date="2026-10-02"}
        :::

        # 節

        ## 1枚目

        ::: {.handout-only}
        プリントだけ
        :::

        - [プリントの言い方]{.handout-only}[スライドの言い方]{.slides-only}

        ::: {.slide title="区切った1枚"}
        :::

        - 中身

        ::: {.slide .no-title}
        :::

        - 題なし

        ::: {.slide}
        :::

        - 続き

        ```markdown
        ::: {.handout-only}
        :::
        ```

        <!-- ::: {.slide}
        ::: -->
        """)

    def run_octavo(self, cwd: Path, *args, env: dict | None = None) -> subprocess.CompletedProcess:
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        e = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                 XDG_CONFIG_HOME=str(cwd / '.xdg'))
        if env:
            e.update(env)
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd,
                              capture_output=True, text=True, encoding='utf-8', env=e)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc is required')
    def test_rewrites_only_when_the_outputs_stay_the_same(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'octavo.toml').write_text('lang = "ja"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        (d / 'docs/notes').mkdir(parents=True)
        src = d / 'docs/notes/notes.md'
        src.write_text(self.OLD, encoding='utf-8')
        r = self.run_octavo(d, 'migrate', '--syntax', '--allow-dirty')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('\\newslide{区切った1枚}', src.read_text(encoding='utf-8'))
        # If outputs differ after rewriting, restore the original file and exit 1.
        changed_doc = self.OLD.replace('outputs: [pdf, slides]', 'outputs: [pdf, word]')
        src.write_text(changed_doc, encoding='utf-8')
        fake_bin = d / 'fake-bin'
        fake_bin.mkdir()
        counter = d / 'pandoc-count'
        script = ded(f"""
            import pathlib, sys
            if '-v' in sys.argv or '--version' in sys.argv:
                print('pandoc 3.1.0')
                sys.exit(0)
            c = pathlib.Path({str(counter)!r})
            n = int(c.read_text(encoding='utf-8')) + 1 if c.exists() else 1
            c.write_text(str(n), encoding='utf-8')
            if '-o' in sys.argv:
                pathlib.Path(sys.argv[sys.argv.index('-o') + 1]).write_bytes(b'2' if n == 2 else b'1')
        """)
        if os.name == 'nt':
            py = fake_bin / 'pandoc.py'
            py.write_text(script, encoding='utf-8')
            (fake_bin / 'pandoc.cmd').write_text(f'@"{sys.executable}" "{py}" %*\r\n', encoding='utf-8')
        else:
            shebang = (f'#!{sys.executable}\n'
                       if ' ' not in sys.executable and len(sys.executable) < 100
                       else '#!/usr/bin/env python3\n')
            exe = fake_bin / 'pandoc'
            exe.write_text(shebang + script, encoding='utf-8')
            exe.chmod(0o755)
        r2 = self.run_octavo(d, 'migrate', '--syntax', '--allow-dirty',
                             env={'PATH': f'{fake_bin}{os.pathsep}{os.environ.get("PATH", "")}'})
        self.assertEqual(r2.returncode, 1, r2.stdout + r2.stderr)
        self.assertIn('outputs changed', r2.stdout)
        self.assertEqual(src.read_text(encoding='utf-8'), changed_doc)

    def test_handout_rule_follows_the_outputs(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'octavo.toml').write_text('lang = "en"\n\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        for name, outs in (('a', '[pdf, slides]'), ('b', '[pdf, word]'), ('c', '[pdf, poster]')):
            (d / 'docs' / name).mkdir(parents=True)
            (d / 'docs' / name / f'{name}.md').write_text(
                f'---\ntitle: x\noutputs: {outs}\n---\n\n# x\n\n::: {{.handout-only}}\nbody\n:::\n',
                encoding='utf-8')
        r = self.run_octavo(d, 'migrate', '--syntax', '--dry-run')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('docs/a/a.md:8  ::: {.handout-only}  ->  ::: {.no-slides}', r.stdout)
        self.assertIn('docs/b/b.md:8  ::: {.handout-only}  ->  ::: {.no-slides}', r.stdout)
        self.assertIn('docs/c/c.md:8  left as it is', r.stdout)
        self.assertIn('poster', r.stdout)


class MigrateRules(unittest.TestCase):
    """octavo migrate --rules: update Octavo sections in AGENTS.md."""

    # Shipped older templates whose SHA-256 hashes are listed in rust/src/cli_json_known.rs.
    OLD_EN_POSTER = (
        '<!-- octavo:section poster -->\n# Posters\n\n```\n'
        'docs/<name>/<name>.md   a poster (outputs: [poster] at the top)\n```\n\n'
        '```bash\noctavo build <name> --compile      # build/poster/<name>.pdf\n```\n\n'
        '- **Each top-level heading (`#`) is one cell.** By default the cells fill a 2×3 grid from the\n'
        '  top left\n'
        '- After a heading: `{span=2}` (two columns), `{rows=2}` (two rows), `{cell="2,3"}` (column 2, row 3)\n'
        '- The paper and the grid are set at the top: `poster_size: a0` (a1, a2, b0, b1, or a size like\n'
        '  `1189x841mm`), `poster_orientation: landscape`, `poster_grid: 3x2`, `poster_rows: [2, 1]`\n'
        "  (the rows' height ratios)\n"
        '- The title band shows `title`, `subtitle`, `author`, `institute`, `event`, `date`, `logo:`\n'
        '  (image paths, any number), `qr:` (a URL, made into a QR code) and `qr_label:`\n'
        '- Figures fit the room left in their cell. **Content that does not fit in its cell is reported\n'
        '  as an overflow when you build** — cut the text or make the cell bigger (`span`, `rows`,\n'
        '  `poster_rows`)\n'
        '- The works you cite go in the last cell (`# References`)\n'
    )
    OLD_JA_SLIDES = (
        '<!-- octavo:section slides -->\n# スライド・講義ノート\n\n```\n'
        'slides/<name>.md   発表スライド（**これを書く**）\n'
        'lectures/<name>.md 講義ノート。A4 プリントと、回ごとのスライドを作る（**これを書く**）\n```\n\n'
        '## 発表スライド\n\n```bash\n'
        'octavo build example-talk --compile        # slides/example-talk.md を PDF まで\n```\n\n'
        '## 講義ノート\n\n'
        '講義ノート **1本から** A4 プリント（全回を1冊）と、**`#` 見出しの回ごとに別々の\n'
        'スライド**を作る。`#` が1回分、`##` がスライド1枚。\n\n```bash\n'
        'octavo build example-lecture --to typst --compile           # A4 プリントを PDF まで\n'
        'octavo build example-lecture --to typst-slides --compile    # スライドを回ごとに PDF まで\n'
        'octavo build example-lecture-03 --to typst-slides           # 3回目だけ\n```\n\n'
        '- スライドの名前は `<講義ノートの名前>-01`, `-02`, …（`#` の出てきた順）。\n'
        '  **途中に回を挿し込むと後ろの番号がずれる**ので、名前を固定したい回は見出しに\n'
        '  id を付ける: `# 第2回 {#second}` → `example-lecture-second`\n'
        '- 回のスライドの題扉は、その回の `#` 見出しが題、講義ノートの題が副題になる\n'
        '- 最初の `#` より前はプリントにしか入らない\n\n'
        '出し分けは条件付きブロックで書く。\n\n```markdown\n'
        '::: {.handout-only}\nプリントにだけ出る（書き込み欄・詳しい注）\n:::\n\n'
        '::: {.slides-only}\nスライドにだけ出る（図・短い問いかけ）\n:::\n```\n\n'
        '## スライドに共通のこと\n\n'
        '`##` が1枚（発表スライドの `#` は節、講義ノートの `#` は回の区切り）。\n'
        '図は枠に収まるように置かれる。\n'
        '`::: notes`（発表者ノート）は投影するスライドには出ず、台本（`--to typst-notes`）に出る。\n\n'
        '分析があれば、授業資料・スライドにも `{{…}}` の数値差し込みが使える（同じ\n'
        '`results/` を読む）。**論文と同じく、数値を手で書かない。**\n'
    )

    def run_octavo(self, cwd: Path, *args) -> subprocess.CompletedProcess:
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(cwd.parent / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    @staticmethod
    def fingerprint(text: str, root_name: str = '') -> str:
        norm = text.replace('\r\n', '\n').rstrip()
        if root_name:
            norm = norm.replace(f'"{root_name}"', '"@@NAME@@"').replace(f'「{root_name}」', '「@@NAME@@」')
        return hashlib.sha256(norm.encode('utf-8')).hexdigest()

    def test_sections_are_replaced_and_the_rest_kept(self):
        if not shutil.which('git'):
            self.skipTest('git is required')
        tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        d = tmp / 'proj'
        self.assertEqual(self.run_octavo(tmp, 'init', str(d), '--with', 'slides=talk').returncode, 0)
        agents = d / 'AGENTS.md'
        now = agents.read_text(encoding='utf-8')
        r0 = self.run_octavo(d, 'migrate', '--rules', '--dry-run')
        self.assertEqual(r0.returncode, 0, r0.stderr)
        self.assertIn('already current', r0.stdout)
        old = ('自分の前置き\n\n' + now.replace('.pdf-only', '.handout-only')
               + '\n<!-- octavo:section mine -->\n自分の節\n')
        agents.write_text(old, encoding='utf-8')
        r = self.run_octavo(d, 'migrate', '--rules', '--allow-dirty')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('sections to replace: slides', r.stdout)
        after = agents.read_text(encoding='utf-8')
        self.assertTrue(after.startswith('自分の前置き'))
        self.assertIn('自分の節', after)
        self.assertNotIn('.handout-only', after)

    def test_only_a_section_octavo_shipped_counts_as_an_update(self):
        """Edited sections are reported in notes; shipped older sections count as updates."""
        tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        d = tmp / 'proj'
        self.assertEqual(self.run_octavo(tmp, 'init', str(d), '--with', 'slides=talk').returncode, 0)
        agents = d / 'AGENTS.md'
        orig = agents.read_text(encoding='utf-8')
        agents.write_text(orig.replace('.pdf-only', '.handout-only'), encoding='utf-8')
        got = json.loads(self.run_octavo(d, 'migrate', '--json').stdout)
        self.assertNotIn('rules', [u['key'] for u in got['updates']])
        self.assertEqual(len(got['notes']), 1)
        self.assertIn('slides', got['notes'][0])
        # Replace with a shipped older section from cli_json_known.rs.
        agents.write_text(orig + '\n' + self.OLD_EN_POSTER, encoding='utf-8')
        got2 = json.loads(self.run_octavo(d, 'migrate', '--json').stdout)
        self.assertEqual(([u['key'] for u in got2['updates']], got2['notes']), (['rules'], []))

    def test_a_japanese_section_octavo_shipped_is_replaced_by_the_english_one(self):
        """An unedited Japanese shipped section counts as an update and is replaced by English."""
        if not shutil.which('git'):
            self.skipTest('git is required')
        tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        d = tmp / 'proj'
        self.assertEqual(self.run_octavo(tmp, 'init', str(d), '--with', 'slides=talk').returncode, 0)
        agents = d / 'AGENTS.md'
        text = agents.read_text(encoding='utf-8')
        start = text.index('<!-- octavo:section slides -->')
        agents.write_text(text[:start] + self.OLD_JA_SLIDES, encoding='utf-8')
        got = json.loads(self.run_octavo(d, 'migrate', '--json').stdout)
        self.assertEqual([u['key'] for u in got['updates']], ['rules'])
        self.assertEqual(got['notes'], [])
        r = self.run_octavo(d, 'migrate', '--rules', '--allow-dirty')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('# Slides and lecture notes', agents.read_text(encoding='utf-8'))

    def test_a_new_project_section_is_known(self):
        """Current template sections are recorded in rust/src/cli_json_known.rs."""
        known_src = (ROOT / 'rust/src/cli_json_known.rs').read_text(encoding='utf-8')
        sec_re = re.compile(r'^<!--\s*octavo:section\s+([\w-]+)\s*-->\s*$', re.M)
        for lang in ('ja', 'en'):
            tmp = Path(tempfile.mkdtemp()).resolve()
            self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
            d = tmp / 'proj'
            self.assertEqual(self.run_octavo(
                tmp, 'init', str(d), '--lang', lang, '--with', 'slides=talk,paper=pp').returncode, 0)
            text = (d / 'AGENTS.md').read_text(encoding='utf-8')
            marks = list(sec_re.finditer(text))
            self.assertTrue(marks)
            for i, m in enumerate(marks):
                end = marks[i + 1].start() if i + 1 < len(marks) else len(text)
                mark = self.fingerprint(text[m.start():end], d.name)
                self.assertIn(f'"{mark}"', known_src,
                              f'{lang}/{m.group(1)}: current section missing from cli_json_known.rs')

    @unittest.skipUnless(shutil.which('git') and (ROOT / '.git').exists(), 'git history is required')
    def test_every_section_octavo_shipped_is_known(self):
        """Every historical claude section template hash is present in rust/src/cli_json_known.rs."""
        known_src = (ROOT / 'rust/src/cli_json_known.rs').read_text(encoding='utf-8')
        shallow = subprocess.run(['git', 'rev-parse', '--is-shallow-repository'], cwd=ROOT, capture_output=True,
                                 text=True, encoding='utf-8').stdout.strip() == 'true'
        for lang in ('ja', 'en'):
            ever = subprocess.run(['git', 'log', '--format=', '--name-only', '--', f'templates/claude/{lang}/'],
                                  cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
            stems = sorted({Path(n).stem for n in ever if n.endswith('.md')})
            if not stems and shallow:
                continue
            self.assertTrue(stems, lang)
            for stem in stems:
                path = f'templates/claude/{lang}/{stem}.md'
                log = subprocess.run(['git', 'log', '--format=%H', '--name-only', '--', path],
                                     cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
                for commit, was in zip(log[::2], log[1::2]):
                    blob = subprocess.run(['git', 'show', f'{commit}:{was}'], cwd=ROOT,
                                          capture_output=True)
                    if blob.returncode:
                        continue
                    rendered = re.sub(r'\n{3,}', '\n\n', blob.stdout.decode('utf-8'))
                    mark = self.fingerprint(rendered)
                    self.assertIn(f'"{mark}"', known_src,
                                  f'{path} at {commit[:8]} missing from cli_json_known.rs')


class MigrateHelper(unittest.TestCase):
    """octavo migrate --helper: update shipped analysis helpers without touching edited copies."""

    OLD_R = (ROOT / 'tests/old-helpers/octavo.R.txt').read_bytes()
    OLD_RESULTS_R = (ROOT / 'tests/old-helpers/octavo-results.R.txt').read_bytes()
    OLD_PY = (ROOT / 'tests/old-helpers/octavo_helper.py.txt').read_bytes()

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        r = self.run_octavo('init', str(self.root), '--with', 'analysis,paper=pp', '--example', cwd=self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.r = self.root / 'analysis/octavo.R'
        self.now = self.r.read_bytes()

    def run_octavo(self, *args, cwd: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        return subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root,
                              capture_output=True, text=True, encoding='utf-8', env=env)

    @staticmethod
    def same(data: bytes) -> str:
        return hashlib.sha256(data.replace(b'\r\n', b'\n')).hexdigest()

    def test_a_new_project_has_the_current_helper(self):
        self.assertEqual(json.loads(self.run_octavo('migrate', '--json').stdout), {'updates': [], 'notes': []})
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('already the current version', r.stdout)
        self.assertNotIn('octavo_helper.py', r.stdout)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))

    def test_a_copy_octavo_shipped_is_replaced(self):
        self.r.write_bytes(self.OLD_R)
        r_dry = self.run_octavo('migrate', '--helper', '--dry-run')
        self.assertEqual(r_dry.returncode, 0, r_dry.stderr)
        self.assertIn('would be replaced', r_dry.stdout)
        self.assertEqual(self.r.read_bytes(), self.OLD_R)
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('analysis/octavo.R: replaced', r.stdout)
        self.assertIn('octavo analysis run', r.stdout)
        self.assertNotIn('results/', r.stdout)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))

    def test_windows_line_endings_are_recognised_and_kept(self):
        self.r.write_bytes(self.OLD_R.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n'))
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('replaced', r.stdout)
        got = self.r.read_bytes()
        self.assertEqual(got.replace(b'\r\n', b'\n'), self.now.replace(b'\r\n', b'\n'))
        self.assertEqual(got.count(b'\r\n'), got.count(b'\n'))

    def test_an_edited_copy_is_left_and_reported(self):
        mine = self.now + b'\nmy_own <- function() 1\n'
        self.r.write_bytes(mine)
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('left as it is', r.stdout)
        self.assertIn('octavo.R', r.stdout.split('to compare:')[1])
        self.assertEqual(self.r.read_bytes(), mine)
        self.assertNotIn('octavo analysis run', r.stdout)

    def test_a_missing_helper_is_put_back_only_where_an_analysis_uses_it(self):
        self.r.unlink()
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('put back', r.stdout)
        self.assertNotIn('octavo analysis run', r.stdout)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))
        self.assertFalse((self.root / 'analysis/octavo_helper.py').exists())

    def test_the_python_helper_too(self):
        self.assertEqual(self.run_octavo('new', 'analysis', 'py', '--engine', 'python').returncode, 0)
        py = self.root / 'analysis/octavo_helper.py'
        now = py.read_bytes()
        py.write_bytes(self.OLD_PY)
        r = self.run_octavo('migrate', '--helper')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('analysis/octavo_helper.py: replaced', r.stdout)
        self.assertEqual(self.same(py.read_bytes()), self.same(now))

    def test_a_copy_from_before_assets_says_where_the_outputs_go_now(self):
        self.r.write_bytes(self.OLD_RESULTS_R)
        r = self.run_octavo('migrate', '--helper', '--dry-run')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('results/', r.stdout)

    def test_a_project_without_an_analysis_has_nothing_to_update(self):
        root = self.d / 'q'
        self.assertEqual(self.run_octavo('init', str(root), '--with', 'paper=pp', cwd=self.d).returncode, 0)
        r = self.run_octavo('migrate', '--helper', cwd=root)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('no analysis', r.stdout)
        self.assertFalse((root / 'analysis').exists() and list((root / 'analysis').glob('octavo*')))

    def test_the_command_and_the_list_of_updates(self):
        self.assertEqual(json.loads(self.run_octavo('migrate', '--json').stdout), {'updates': [], 'notes': []})
        self.r.write_bytes(self.OLD_R)
        got = json.loads(self.run_octavo('migrate', '--json').stdout)
        self.assertEqual([(u['key'], u['args'], u['detail']) for u in got['updates']],
                         [('helper', ['--helper'], 'octavo.R')])
        self.assertEqual(self.r.read_bytes(), self.OLD_R)
        self.assertIn('octavo migrate --helper', self.run_octavo('migrate').stdout)
        self.assertEqual(self.run_octavo('migrate', '--helper').returncode, 0)
        self.assertEqual(self.same(self.r.read_bytes()), self.same(self.now))
        self.assertEqual(json.loads(self.run_octavo('migrate', '--json').stdout)['updates'], [])
        self.r.write_bytes(self.now + b'# mine\n')
        got = json.loads(self.run_octavo('migrate', '--json').stdout)
        self.assertEqual(got['updates'], [])
        self.assertIn('analysis/octavo.R', got['notes'][0])

    @unittest.skipUnless(shutil.which('git') and (ROOT / '.git').exists(), 'git history is required')
    def test_every_version_octavo_shipped_is_known(self):
        """Every historical analysis helper hash is present in rust/src/cli_json_known.rs."""
        known_src = (ROOT / 'rust/src/cli_json_known.rs').read_text(encoding='utf-8')
        helpers_paths = {
            'octavo.R': 'templates/analysis/common/analysis/octavo.R',
            'octavo_helper.py': 'templates/analysis/python/analysis/octavo_helper.py',
        }
        for name, path in helpers_paths.items():
            now = self.same((ROOT / path).read_bytes())
            log = subprocess.run(['git', 'log', '--follow', '--format=%H', '--name-only', '--', path],
                                 cwd=ROOT, capture_output=True, text=True, encoding='utf-8').stdout.split()
            for commit, was in zip(log[::2], log[1::2]):
                if Path(was).name != name:
                    continue
                blob = subprocess.run(['git', 'show', f'{commit}:{was}'], cwd=ROOT, capture_output=True).stdout
                mark = self.same(blob)
                self.assertTrue(mark == now or f'"{mark}"' in known_src,
                                f'{name} at {commit[:8]} ({mark}) missing from cli_json_known.rs')
