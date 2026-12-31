# -*- coding: utf-8 -*-
"""What the tests share: the surroundings they run in, projects to try things on, and base classes without tests of their own."""
from __future__ import annotations

import atexit
import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import time
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
# 開発者自身の ~/.config/octavo/templates（ひな型の上書き）をテストに効かせない。
# 上書きを見るテストは、それぞれ XDG_CONFIG_HOME を自分の一時フォルダに向ける。
os.environ['XDG_CONFIG_HOME'] = tempfile.mkdtemp(prefix='octavo-test-config-')
# データのハッシュ値の控えなどを、開発者自身の ~/.cache/octavo に書かない
os.environ['XDG_CACHE_HOME'] = tempfile.mkdtemp(prefix='octavo-test-cache-')
# Priorwork・Refolio と共通の設定ファイル（~/.config/refolio/env）も、開発者自身のものを読まない
os.environ['REFOLIO_CONFIG'] = str(Path(tempfile.mkdtemp(prefix='octavo-test-shared-')) / 'env')
# 組むたびにフォントを取りに行かない（取得そのものは FontFetch が偽の octavo で確かめる）
os.environ['OCTAVO_FONTS_FETCH'] = 'off'
# a datspin-scan installed on this machine is not found outside the PATH
os.environ['OCTAVO_DATSPIN_PLACES'] = 'off'
# they go with the tests: uv alone leaves some 70 MB in the cache each time
for _d in (os.environ['XDG_CONFIG_HOME'], os.environ['XDG_CACHE_HOME'], os.path.dirname(os.environ['REFOLIO_CONFIG'])):
    atexit.register(shutil.rmtree, _d, ignore_errors=True)
# the records (tests/golden/) hold the modes and the local times of files: the same on every machine
os.umask(0o022)
if hasattr(time, 'tzset'):
    os.environ['TZ'] = 'Asia/Tokyo'
    time.tzset()
sys.path.insert(0, str(ROOT / 'tests'))

import twin                                                          # noqa: E402

VERSION = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']


_built = []


def rust_octavo() -> Path:
    """The binary the tests run, built from rust/ the first time it is asked for."""
    if not _built:
        rust = ROOT / 'rust'
        r = subprocess.run(['cargo', 'build', '--quiet', '--locked', '--message-format=json'],
                           cwd=rust, capture_output=True, text=True, encoding='utf-8')
        if r.returncode != 0:
            raise AssertionError(r.stderr)
        found = None
        for line in r.stdout.splitlines():
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if msg.get('reason') == 'compiler-artifact' and msg.get('executable'):
                found = Path(msg['executable'])
        _built.append(found or rust / 'target' / 'debug' / ('octavo.exe' if os.name == 'nt' else 'octavo'))
    return _built[0]


def ded(s: str) -> str:
    return textwrap.dedent(s).lstrip('\n')


def make_project(dest: Path, docs=(('paper', 'paper'),), lang: str = 'ja', example: bool = True, analysis: bool = True,
                 legacy: bool = True) -> Path:
    """`octavo init`, then `octavo new` for the analysis and the manuscripts.

    With the examples (analysis, placeholder values and figures, bibliography, the paper's appendix) unless example=False.
    legacy=True: the older places (papers/<name>/paper.md, slides/, lectures/), by taking docs/*/ out of the settings before
    anything is added: that these projects still build the same is held by the tests that use them. legacy=False: as `init` leaves it.
    """
    def octavo(*args, cwd=None):
        env = {**os.environ, 'OCTAVO_LANG': 'en'}
        r = subprocess.run([str(rust_octavo()), *args], cwd=cwd, env=env, capture_output=True, text=True, encoding='utf-8')
        if r.returncode:
            raise AssertionError(f'octavo {" ".join(args)}: {r.stdout}{r.stderr}')

    dest = Path(dest)
    octavo('init', str(dest), '--lang', lang)
    cfg = dest / 'octavo.toml'
    if legacy:
        text = cfg.read_text(encoding='utf-8')
        text = text.replace('[documents.docs]\nsrc = "docs/*/"\n', '')
        text = text.replace('bib_file = "literature/literature.bib"', 'bib_file = "literature.bib"')
        cfg.write_text(text, encoding='utf-8')
        if (dest / 'literature/literature.bib').is_file():
            (dest / 'literature/literature.bib').replace(dest / 'literature.bib')
            (dest / 'literature').rmdir()
    more = ['--example'] if example else []
    if analysis:
        octavo('new', 'analysis', 'analysis', *more, cwd=dest)
    for kind, name in docs:
        octavo('new', kind, name, *more, *(['--appendix'] if example and kind == 'paper' else []), cwd=dest)
    return dest


def add_config(path: Path, **values) -> Path:
    """These values on top of octavo.toml (before any table, as TOML wants)."""
    lines = ''.join(f'{k} = {json.dumps(v, ensure_ascii=False)}\n' for k, v in values.items())
    path.write_text(lines + path.read_text(encoding='utf-8'), encoding='utf-8')
    return path


ALL_KINDS = (('paper', 'paper'), ('slides', 'slides'), ('lecture', '講義'))

# テストで使う架空の著者名。ひな型は '著者名' という placeholder しか持たないので、
# 名前の突き合わせを試すところはここから取る。
AUTHOR = '佐藤 花子'


def contextlib_redirect():
    """わざと失敗させるときのエラー表示を黙らせる。"""
    return contextlib.redirect_stderr(io.StringIO())


PAPER_MD = 'papers/paper/paper.md'

HAVE_PANDOC = shutil.which('pandoc') is not None

HAVE_QUARTO = shutil.which('quarto') is not None

HAVE_R = shutil.which('Rscript') is not None

BIB = ded('''
    @article{smith2003,
      author = {Smith, Alice and Taylor, Bob},
      title = {An Example Article},
      journaltitle = {JPART},
      date = {2003},
      pages = {441--468},
      langid = {english},
    }

    @book{exampleorg2011,
      author = {{Example Organization}},
      title = {Report},
      publisher = {Example Organization},
      date = {2011},
      file = {/home/x/zotero/storage/ABC/report.pdf},
      abstract = {長い要約が入っている},
    }

    @article{yamada2020,
      author = {山田 太郎 and 田中 花子},
      title = {日本語の論文},
      journaltitle = {見本学会誌},
      date = {2020},
      langid = {japanese},
    }

    @article{noyear,
      author = {Someone, A.},
      title = {No Year},
      journaltitle = {J},
    }
''')


class RustPlay(unittest.TestCase):
    """For the classes below: the Python and the Rust CLI go through the same steps in a copy each, and
    everything seen from outside must be equal. quarto, Rscript and uv are small stand-ins that write down
    how they were called."""

    QUARTO = r'''#!/bin/sh
if [ "$1" = --version ]; then echo 9.9.9; exit 0; fi
{ echo "quarto $*"; echo "cwd $(pwd)"; env | grep -E '^(OCTAVO_(ROOT|VALUES_DIR|FIGURE_DIR|TABLE_DIR|INPUT_.*)|QUARTO_PYTHON)=' | sort; } >> "$FAKE_LOG"
src="$2"; stem=$(basename "$src" .qmd)
if grep -q FAIL-ALWAYS "$src"; then i=0; while [ $i -lt 30 ]; do echo "line $i"; i=$((i+1)); done; echo "Error: broken $stem" >&2; exit 1; fi
if grep -q FAIL-LIB "$src"; then echo "libglpk.so.40: cannot open shared object file" >&2; echo "libodd.so.1: cannot open shared object file" >&2; exit 1; fi
if grep -q FAIL-PKG "$src" && [ ! -f "$OCTAVO_ROOT/pkg-installed" ]; then echo "there is no package called newpkg" >&2; exit 1; fi
if grep -q WRITES-DERIVED "$src"; then mkdir -p "$OCTAVO_ROOT/data/derived"; echo "derived 2" > "$OCTAVO_ROOT/data/derived/x.csv"; fi
if grep -q KEEPS "$src"; then mkdir -p "$(dirname "$src")/${stem}_cache"; fi
n=1; if grep -q CHUNK-MOVES "$src"; then case "$*" in *" --cache"*) n=2;; esac; fi
printf '{"%s_n": %s, "%s_x": 1.5}' "$stem" "$n" "$stem" > "$OCTAVO_VALUES_DIR/$stem.json"
'''
    RSCRIPT = r'''#!/bin/sh
{ echo "Rscript in $(pwd)"; cat "$1"; } >> "$FAKE_LOG"
if grep -Eq 'renv::restore|languageserver' "$1"; then echo "R at work"; exit ${FAKE_R_EXIT:-0}; fi
if grep -q OCTAVO-MISSING: "$1"; then [ -n "$FAKE_R_BROKEN" ] || printf '\nOCTAVO-MISSING: %s \n' "$FAKE_R_MISSING"; exit 0; fi
echo "R said this"; echo "and that" >&2
[ -n "$FAKE_R_FAILED" ] || touch pkg-installed
printf 'progress \rOCTAVO-INSTALLED: %s \nOCTAVO-FAILED: %s\n' "$FAKE_R_INSTALLED" "$FAKE_R_FAILED"
'''
    HIDE: tuple = ()        # (text, name): what else differs from run to run, a port say
    UV = r'''#!/bin/sh
{ echo "uv $*"; echo "cwd $(pwd)"; env | grep '^VIRTUAL_ENV=' ; } >> "$FAKE_LOG"
echo "uv at work"; [ "$1" != venv ] || mkdir -p "$2"; exit ${FAKE_UV_EXIT:-0}
'''
    QMD = '---\ntitle: "{stem}"\n---\n\nProse.\n\n```{{{lang}}}\nx <- 1  # {note}\n```\n'

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if os.name == 'nt':
            self.skipTest('the stand-ins are shell scripts')
        self.exe = rust_octavo()

    def project(self, root: Path, qmds: dict, config: str = '', files: dict | None = None) -> None:
        root.mkdir(parents=True)
        (root / 'octavo.toml').write_text(
            'lang = "en"\nanalysis = ["analysis/*.qmd"]\n' + config
            + '\n[documents.docs]\nsrc = "docs/*/"\n', encoding='utf-8')
        paper = {'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\n\nn = {{a_n}}.\n'}
        for name, text in {**paper, **(files or {})}.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        for name, text in qmds.items():
            stem = Path(name).stem
            if not text.startswith('---'):
                lang = 'python' if text.startswith('python ') else 'r'
                text = self.QMD.format(stem=stem, lang=lang, note=text)
            (root / 'analysis').mkdir(exist_ok=True)
            (root / 'analysis' / name).write_text(text, encoding='utf-8')

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, tools=('quarto', 'Rscript'), **kw) -> None:
        """The Rust octavo goes through the steps (a list of arguments, or a function of the project's folder); everything
        seen from outside must be as recorded."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        bin_ = d / 'bin'
        bin_.mkdir()
        # only these tools: whatever quarto / R this machine has must not be found
        for name in ('sh', 'env', 'grep', 'sort', 'basename', 'dirname', 'cat', 'touch', 'mkdir', 'uname'):
            os.symlink(shutil.which(name), bin_ / name)
        for name, text in (('quarto', self.QUARTO), ('Rscript', self.RSCRIPT), ('uv', self.UV)):
            if name in tools:
                (bin_ / name).write_text(text, encoding='utf-8')
                (bin_ / name).chmod(0o755)

        def one(mode: str) -> tuple:
            root = d / mode / 'project'
            self.project(root, **kw)
            (d / 'home').mkdir(exist_ok=True)
            log = d / f'{mode}.log'
            log.write_text('', encoding='utf-8')
            e = {k: v for k, v in os.environ.items() if k not in ('QUARTO_PYTHON', 'OCTAVO_RUST_WHY')}
            e.update(PATH=str(bin_), OCTAVO_LANG=lang, FAKE_LOG=str(log), OCTAVO_RUST=str(self.exe),
                     HOME=str(d / 'home'), OCTAVO_FONTS_FETCH='off',
                     TYPST_IGNORE_SYSTEM_FONTS='1', **(env or {}))        # the same pages on every machine
            # the size of a package moves by a byte with the time written in it: only its form is compared
            mask = lambda s: re.sub(r'\d(?=[\d,]* bytes[)）])', '9', _mask(s))
            _mask = lambda s: re.sub(r'\(\d+\.\ds\)|（\d+\.\d 秒）', '(T s)', re.sub(
                r'octavo-(missing|check|env|r-editor)-\w+', r'octavo-\1-X', re.sub(
                    r'"rendered_at": \d+\.\d+', '"rendered_at": T', s.replace(str(root), '<root>'))))
            out = []
            for step in steps:
                if callable(step):
                    step(root)
                    continue
                r = subprocess.run([str(self.exe), *step], cwd=root, capture_output=True, text=True, encoding='utf-8', env=e)
                out.append((step, r.returncode, mask(r.stdout), mask(r.stderr)))
            files = {}
            for p in sorted(root.rglob('*')):
                rel = p.relative_to(root).as_posix()
                if p.is_dir() or (rel.startswith('build/') and not (
                        rel.startswith(self.SEE) and p.suffix in ('.typ', '.svg', '.pdf'))):
                    continue
                if p.suffix in ('.pdf', '.png', '.csv'):      # a PDF carries the time it was made
                    files[rel] = twin.words(pdf_words(p)) if p.suffix == '.pdf' else p.read_bytes()
                    continue
                text = p.read_text(encoding='utf-8')
                if p.name == '.analysis-stamp.json':
                    # the times differ, but must be numbers in the same places
                    text = re.sub(r'(_at|newest)": \d+\.\d+(e\d+)?', r'\1": T', text)
                files[rel] = re.sub(r'"_taken": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d"', '"_taken": T', mask(text))
            return out, mask(log.read_text(encoding='utf-8')), files         # said; how quarto and R were called; written

        self.last = twin.check(self, one('rust'), [(d, '<d>'), *self.HIDE])

    @staticmethod
    def edit(name: str, text: str = '\nMore prose.\n', later: float = 5):
        def step(root: Path):
            p = root / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text((p.read_text(encoding='utf-8') if p.exists() else '') + text, encoding='utf-8')
            os.utime(p, (time.time() + later, time.time() + later))
        return step

    @staticmethod
    def touch(name: str):
        return lambda root: os.utime(root / name, (time.time() + 5, time.time() + 5))

    RUN = ['analysis', 'run']
    SEE = ('\0',)          # folders under build/ whose files are compared too


def pdf_words(p: Path) -> str:
    """The words of a PDF; without pdftotext (as on the public CI) only that it is one, or what stands in for one."""
    tool, data = shutil.which('pdftotext'), p.read_bytes()
    if not (data.startswith(b'%PDF-') and len(data) > 1000):
        return repr(data)
    if tool is None:
        return twin.NO_WORDS
    return subprocess.run([tool, '-enc', 'UTF-8', str(p), '-'], capture_output=True, text=True, encoding='utf-8').stdout


# argparse of Python 3.11 refuses a positional argument after an option (`set --json KEY VALUE`), which 3.12's and
# the Rust octavo take
newer_argparse = unittest.skipIf(sys.version_info < (3, 12), 'argparse of 3.11 reads the arguments otherwise')


class RustZoteroPlay(RustPlay):
    """For the two classes below: as RustPlay, but each CLI also has a home of its own (compared too, with
    the files' modes), a step may give standard input and environment variables, and both talk to a mock
    Zotero on 127.0.0.1 which writes down every request. Nothing here can reach a real Zotero: both
    addresses are replaced for every command that runs."""

    TOML = 'lang = "en"\nbib_file = "literature/literature.bib"\n{config}\n[documents.docs]\nsrc = "docs/*/"\n'

    def project(self, root: Path, config: str = '', files: dict | None = None) -> None:
        root.mkdir(parents=True)
        base = {'octavo.toml': self.TOML.format(config=config),
                'docs/paper/paper.md': '---\ntitle: Paper\noutputs: [pdf]\n---\n\n# Intro\n\nHello.\n'}
        for name, text in {**base, **(files or {})}.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))

    @staticmethod
    def step(*args, stdin: str = '', **env):
        return {'args': list(args), 'stdin': stdin, 'env': env}

    def tree(self, top: Path) -> dict:
        got = {}
        for p in sorted(top.rglob('*')):
            if p.is_file():
                raw = p.read_bytes().replace(str(top).encode(), b'<top>')
                raw = re.sub(rb'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d|\d{8}T\d{6}', b'<time>', raw)
                name = re.sub(r'\d{8}T\d{6}', '<time>', p.relative_to(top).as_posix())
                got[name] = (oct(p.stat().st_mode & 0o777), raw)
        return got

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, zotero=None, **kw) -> None:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        def one(mode: str) -> tuple:
            top = d / mode
            root = top / 'project'
            self.project(root, **kw)
            (top / 'home').mkdir()
            server = zotero() if zotero else None
            closed = 'http://127.0.0.1:9'                    # nothing listens on the discard port
            address = server.start() if server else closed
            e = {k: v for k, v in os.environ.items()
                 if not k.startswith(('ZOTERO_', 'XDG_', 'OCTAVO_')) and not k.lower().endswith('_proxy')}
            e.update(HOME=str(top / 'home'), REFOLIO_CONFIG=str(top / 'home' / 'env'), OCTAVO_LANG=lang,
                     XDG_CACHE_HOME=str(top / 'cache'), OCTAVO_FONTS_FETCH='off',
                     OCTAVO_TEST_ZOTERO_LOCAL=f'{address}/local' if server else closed,
                     OCTAVO_TEST_ZOTERO_WEB=f'{address}/web' if server else closed, **(env or {}))
            mask = lambda s: re.sub(r'\d{8}T\d{6}', '<time>', re.sub(
                r'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d', '<time>', s.replace(str(top), '<top>').replace(address, '<zotero>')))
            out = []
            for step in steps:
                if callable(step):
                    step(root) if not hasattr(step, 'server') else step(server)
                    continue
                step = step if isinstance(step, dict) else self.step(*step)
                r = subprocess.run([str(self.exe), *step['args']], cwd=root, capture_output=True, env={**e, **step['env']},
                                   input=step['stdin'].encode('utf-8'), timeout=120)
                got = (r.returncode, mask(r.stdout.decode('utf-8')), mask(r.stderr.decode('utf-8')))
                self.assertNotIn('Traceback', got[2], step['args'])
                out.append((step['args'], *got))
            if server:
                server.stop()
            return out, server.log if server else [], self.tree(top)

        # said; every request to Zotero; every file, with its mode
        self.last = twin.check(self, one('rust'), [(d, '<d>')])

    def said(self, *args) -> tuple:
        """(exit code, stdout, stderr) of the last run of these arguments in the last play."""
        return [x[1:] for x in self.last[0] if x[0] == list(args)][-1]


class RustWriting(RustPlay):
    """Shared by the classes below: projects with writing packs, git, and no quarto or R."""

    PAPER = 'docs/paper/paper.md'
    SEE_HOME = True

    def sh(self, *args, at='.'):
        """A git call in the project, at a fixed time: both copies get the same commits."""
        def step(root: Path):
            e = {'PATH': os.environ['PATH'], 'HOME': str(root.parent / 'home'), 'GIT_CONFIG_NOSYSTEM': '1',
                 'GIT_AUTHOR_DATE': '2026-01-02T03:04:05Z', 'GIT_COMMITTER_DATE': '2026-01-02T03:04:05Z'}
            for who in ('AUTHOR', 'COMMITTER'):
                e.update({f'GIT_{who}_NAME': 'A', f'GIT_{who}_EMAIL': 'a@example.org'})
            subprocess.run(['git', *args], cwd=root / at, check=True, capture_output=True, env=e)
        return step

    def commit(self, message='one', at='.'):
        return lambda root: [self.sh(*c, at=at)(root) for c in (('init', '-q', '-b', 'main'), ('add', '-A'),
                                                                ('commit', '-q', '-m', message))]

    @staticmethod
    def put(name: str, text):
        def step(root: Path):
            p = root / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    @staticmethod
    def swap(name: str, old: str, new: str):
        def step(root: Path):
            text = (root / name).read_bytes().decode('utf-8')
            assert old in text, old
            (root / name).write_bytes(text.replace(old, new).encode('utf-8'))
        return step

    def play(self, steps: list, lang: str = 'en', env: dict | None = None, files: dict | None = None,
             config: str = '', home: dict | None = None, tools=('git',), refused: bool = False) -> list:
        """As in RustPlay. A step may be (folder, [arguments]). Dates of today are masked, and the files
        under the home folder (what is written there too) are compared."""
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        bin_ = d / 'bin'
        bin_.mkdir()
        for name in tools:
            os.symlink(shutil.which(name), bin_ / name)

        def one(mode: str) -> tuple:
            top = d / mode
            root, home_ = top / 'project', top / 'home'
            home_.mkdir(parents=True)
            self.project(root, {}, config=config, files=files)
            for name, text in (home or {}).items():
                self.put(name, text)(home_)
            e = {'PATH': str(bin_), 'OCTAVO_LANG': lang, 'HOME': str(home_), 'OCTAVO_FONTS_FETCH': 'off',
                 'XDG_CONFIG_HOME': str(home_ / '.config'), 'XDG_CACHE_HOME': str(home_ / '.cache'),
                 'REFOLIO_CONFIG': str(home_ / 'refolio'), 'GIT_CONFIG_NOSYSTEM': '1',
                 'TYPST_IGNORE_SYSTEM_FONTS': '1',
                 **(env or {})}
            today = re.compile(r'20\d\d-\d\d-\d\d[T ]\d\d:\d\d(:\d\d)?')
            mask = lambda s: today.sub('<now>', s.replace(str(top), '<top>'))
            out = []
            for step in steps:
                if callable(step):
                    step(root)
                    continue
                at, args = step if isinstance(step, tuple) else ('.', step)
                args = [a.replace('<root>', str(root)) for a in args]
                r = subprocess.run([str(self.exe), *args], cwd=root / at, capture_output=True, env=e)
                out.append((step, r.returncode, mask(r.stdout.decode('utf-8')), mask(r.stderr.decode('utf-8'))))
            wrote = {p.relative_to(top).as_posix(): (p.stat().st_mode & 0o777, mask(p.read_bytes().decode('utf-8', 'replace')))
                     for p in sorted(top.rglob('*')) if p.is_file() and '.git' not in p.relative_to(top).parts}
            return out, wrote

        if refused:
            self.last = one('rust')
            for step in self.last[0]:
                self.assertEqual((step[1], step[2]), (1, ''))
                self.assertIn('could not be done', step[3])
        else:
            self.last = twin.check(self, one('rust'), [(d, '<d>')])
        return self.last[0]


class RustMoved(RustPlay):
    """What the classes of the commands moved whole (rust/src/ported.rs) share."""

    def play(self, steps, lang='en', env=None, more=(), **kw):
        """As RustPlay.play. `more`: tools of this machine the steps need; `self.raw(name)` as a step
        compares a file's bytes (its line endings) and `self.git(…)` runs git in the project."""
        missing = [n for n in more if not shutil.which(n)]
        if missing:
            self.skipTest(f'{missing[0]} が要る')
        self.noted = {}
        self.maxDiff = None
        env = dict(env or {}, XDG_CONFIG_HOME='', XDG_CACHE_HOME='', REFOLIO_CONFIG='/nonexistent/env')
        def tools(root: Path):
            for name in more:
                if not (root.parent.parent / 'bin' / name).exists():
                    os.symlink(shutil.which(name), root.parent.parent / 'bin' / name)
        steps = [tools, *steps]
        kw.setdefault('qmds', {})
        super().play(steps, lang, env=env, **kw)
        if any(self.noted.values()):
            twin.check(self, self.noted.get('rust'))
        self.assertNotIn('Traceback', self.outputs())

    def note(self, root: Path, what) -> None:
        self.noted.setdefault(root.parent.name, []).append(what)

    def raw(self, *names):
        return lambda root: self.note(root, [(root / n).read_bytes() if (root / n).exists() else None
                                             for n in names])

    def git(self, *args):
        def step(root: Path):
            env = dict(os.environ, GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_SYSTEM='/dev/null')
            r = subprocess.run(['git', '-c', 'user.name=a', '-c', 'user.email=a@example.com', *args],
                               cwd=root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            if args[0] == 'status':
                self.note(root, r.stdout)
        return step

    @staticmethod
    def no_git(root: Path):
        shutil.rmtree(root / '.git')           # not text; what matters was noted before

    @staticmethod
    def put(name: str, text):
        def step(root: Path):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    def outputs(self) -> str:
        """Everything the Python CLI said, for a look at whether the steps reach what they should."""
        return ''.join(out + err for _, _, out, err in self.last[0])


def usual_style(root: Path) -> None:
    """The usual citation style as a small one of the tests' own, so that nothing is fetched and no pandoc asked for its built-in one."""
    (root / 'csl').mkdir(exist_ok=True)
    shutil.copy(ROOT / 'tests' / 'plain.csl', root / 'csl' / 'chicago-author-date.csl')


class Made(unittest.TestCase):
    """A project made by `octavo init` in a folder of its own, and the Rust octavo run in it (nothing of this machine's settings)."""
    LANG = 'ja'
    NEW = ()

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.root = self.d / 'p'
        self.octavo('init', str(self.root), '--lang', self.LANG, cwd=self.d)
        for args in self.NEW:
            self.octavo('new', *args)

    def env(self, **more):
        return {**os.environ, 'OCTAVO_LANG': 'en', 'OCTAVO_FONTS_FETCH': 'off', 'XDG_CONFIG_HOME': str(self.d / '.xdg'), **more}

    def octavo(self, *args, cwd=None, code=0):
        r = subprocess.run([str(rust_octavo()), *args], cwd=cwd or self.root, env=self.env(), capture_output=True, text=True,
                           encoding='utf-8')
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        return r

    def write(self, name, text):
        md = self.root / 'docs' / name / f'{name}.md'
        md.parent.mkdir(parents=True, exist_ok=True)
        md.write_text(text, encoding='utf-8')
        return md

    def settings(self, *lines):
        """The settings file with these lines on top."""
        cfg = self.root / 'octavo.toml'
        if not hasattr(self, 'plain'):
            self.plain = cfg.read_text(encoding='utf-8')
        cfg.write_text('\n'.join(lines) + '\n' + self.plain, encoding='utf-8')

    def build(self, doc, to, *more, code=0):
        r = self.octavo('build', doc, '--to', to, '--no-analysis', '--offline', '--json', *more, code=code)
        said = json.loads(r.stdout.strip().split('\n')[-1])
        self.assertEqual(said['ok'], code == 0)
        return said['results'][0]

    def made(self, doc, to, *more):
        """The text of the file typeset."""
        return Path(self.build(doc, to, *more)['outputs'][0]).read_text(encoding='utf-8')


def pdf_text(pdf, *more) -> str:
    return subprocess.run(['pdftotext', '-enc', 'UTF-8', *more, str(pdf), '-'], capture_output=True, text=True,
                          encoding='utf-8').stdout


class RustSubmitPlay(RustPlay):
    """RustPlay for the classes below: git, other stand-ins, and a repository around the project."""

    GIT = {'GIT_CONFIG_NOSYSTEM': '1', 'GIT_AUTHOR_NAME': 'A', 'GIT_AUTHOR_EMAIL': 'a@example.org',
           'GIT_COMMITTER_NAME': 'A', 'GIT_COMMITTER_EMAIL': 'a@example.org',
           'GIT_AUTHOR_DATE': '2026-01-02T03:04:05Z', 'GIT_COMMITTER_DATE': '2026-01-02T03:04:05Z'}

    def folder(self) -> Path:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        return d

    def play(self, steps, lang='en', env=None, tools=('quarto', 'Rscript'), machine=(), scripts=None, **kw):
        """machine: tools of this machine that are found too; scripts: more stand-ins (name -> shell script)."""
        def more(root: Path):
            bin_ = root.parent.parent / 'bin'
            for name in machine:
                if not (bin_ / name).exists():
                    os.symlink(shutil.which(name), bin_ / name)
            for name, text in (scripts or {}).items():
                (bin_ / name).write_text(text, encoding='utf-8')
                (bin_ / name).chmod(0o755)
        super().play([more, *steps], lang, {**self.GIT, **(env or {})}, tools, **kw)

    @classmethod
    def git(cls, *args):
        """A step: run git in the project. Its .git is kept beside the project, so that only the project's
        own files are compared."""
        def step(root: Path):
            e = {**os.environ, **cls.GIT, 'HOME': str(root.parent)}
            subprocess.run(['git', *args], cwd=root, check=True, capture_output=True, env=e)
        return step

    @classmethod
    def repository(cls, root: Path):
        cls.git('init', '-q', '-b', 'main', '--separate-git-dir=../gitdir')(root)
        (root / '.git').write_text('gitdir: ../gitdir\n', encoding='utf-8')

    @classmethod
    def commit(cls, message: str = 'x'):
        def step(root: Path):
            cls.git('add', '-A')(root)
            cls.git('commit', '-q', '-m', message)(root)
        return step

    @staticmethod
    def write(name: str, text):
        def step(root: Path):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode('utf-8'))
        return step

    @staticmethod
    def remove(name: str):
        return lambda root: (root / name).unlink()


def names(paths) -> list:
    return [p.name for p in paths]


HAVE_UV = shutil.which('uv') is not None
