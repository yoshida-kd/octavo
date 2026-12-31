# -*- coding: utf-8 -*-
"""The binary, its packages, setup, messages and the documentation."""
from __future__ import annotations

import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

import twin
from suite.common import ded, HAVE_PANDOC, make_project, ROOT, rust_octavo, VERSION


class Packaging(unittest.TestCase):
    """Bundled files, CSL cache path, and package metadata."""

    def pyproject(self) -> dict:
        with open(ROOT / 'pyproject.toml', 'rb') as fh:
            return tomllib.load(fh)

    def test_repo_layout_is_found(self):
        self.assertTrue((ROOT / 'templates' / 'analysis/common/analysis/octavo.R').exists())
        self.assertTrue((ROOT / 'config.example.toml').exists())
        self.assertTrue((ROOT / 'config.example.ja.toml').exists())
        self.assertTrue((ROOT / 'setup.sh').exists())

    def test_csl_cache_is_writable_wherever_it_lands(self):
        """In a repo clone the cache is <repo>/csl; when moved elsewhere it uses XDG_CACHE_HOME."""
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        exe = rust_octavo()
        with tempfile.TemporaryDirectory() as tmp:
            t = Path(tmp).resolve()
            env = dict(os.environ, OCTAVO_LANG='en', XDG_CACHE_HOME=str(t / 'c'))
            r_repo = subprocess.run([str(exe), 'csl', 'list'], cwd=t, capture_output=True,
                                    text=True, encoding='utf-8', env=env)
            self.assertEqual(r_repo.returncode, 0, r_repo.stderr)
            m_repo = re.search(r'kept in:\s*(.+)', r_repo.stdout)
            self.assertIsNotNone(m_repo, r_repo.stdout)
            self.assertEqual(Path(m_repo.group(1).strip()).resolve(), (ROOT / 'csl').resolve())
            alone = t / exe.name
            shutil.copy2(exe, alone)
            r_alone = subprocess.run([str(alone), 'csl', 'list'], cwd=t, capture_output=True,
                                     text=True, encoding='utf-8', env=env)
            self.assertEqual(r_alone.returncode, 0, r_alone.stderr)
            m_alone = re.search(r'kept in:\s*(.+)', r_alone.stdout)
            self.assertIsNotNone(m_alone, r_alone.stdout)
            self.assertEqual(Path(m_alone.group(1).strip()).resolve(), (t / 'c' / 'octavo' / 'csl').resolve())

    def test_the_installer_needs_no_python_of_the_day(self):
        proj = self.pyproject()['project']
        self.assertNotIn('scripts', proj)             # the command is the binary itself (rust/package.py)
        self.assertNotIn('dependencies', proj)
        self.assertEqual(proj['requires-python'], '>=3.8')


class RustBinary(unittest.TestCase):
    """Rust の octavo（rust/）。まだないコマンドは、そのまま Python 版に渡す。"""
    RUST = ROOT / 'rust'

    def test_the_version_is_the_packages(self):
        lock = tomllib.loads((self.RUST / 'Cargo.lock').read_text(encoding='utf-8'))
        self.assertEqual([p['version'] for p in lock['package'] if p['name'] == 'octavo'],
                         [VERSION])                       # or cargo --locked fails

    def same(self, args, cwd, places=(), lang='en', data=False, tools=None, **kw):
        """What the Rust octavo answers, held against the record (tests/twin.py). `data`: as JSON.
        `tools`: a folder found before the rest of PATH."""
        env = dict(os.environ, OCTAVO_LANG=lang)
        if tools:
            env['PATH'] = f'{tools}{os.pathsep}{env["PATH"]}'
        r = subprocess.run([str(rust_octavo()), *args], cwd=cwd, capture_output=True, text=True, encoding='utf-8',
                           timeout=120, env=env, **kw)
        self.assertTrue(r.stdout.strip(), (args, r.stderr))
        return twin.check(self, (r.returncode, json.loads(r.stdout) if data else r.stdout), places)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_version_is_answered_like_the_python_cli(self):
        self.same(['--version'], ROOT)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_json_the_extension_reads_is_answered_like_the_python_cli(self):
        # documents / config / values --json are answered by the Rust octavo itself; its copies of
        # the setting list and the Japanese messages must stay equal to Python's, in both languages
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'pp'), ('lecture', 'notes')), legacy=False,
                            example=True)
        values = root / 'assets' / 'values'
        values.mkdir(parents=True, exist_ok=True)
        (values / 'more.json').write_text('{"n_obs": 12, "share": 0.25, "big": 1523.0}',
                                          encoding='utf-8')
        notes = root / 'docs' / 'notes' / 'notes.md'
        notes.write_text(notes.read_text(encoding='utf-8') + ded('''

            ::: {.slides-only}
            ::: {.no-slides}
            x
            :::
            :::

            ~~~
            ::: {.pdf-only}
            ~~~

            ::: notes
            n
            :::

            ::: {.script-only}
            unclosed'''), encoding='utf-8')
        cases = [['documents', '--json'], ['config', '--json'], ['values', '--json'],
                 ['analysis', '--json'], ['checkbib', '--json'], ['migrate', '--json']]
        cases += [['config', '--doc', n, '--json'] for n in ('pp', 'notes')]
        # analysis --json says which quarto there is: the same one on every machine
        (d / 'bin').mkdir()
        (d / 'bin' / 'quarto').write_text('#!/bin/sh\necho 9.9.9\n', encoding='utf-8')
        (d / 'bin' / 'quarto').chmod(0o755)
        for lang in ('en', 'ja'):
            for args in cases:
                # values --json lists the referenced names from a set: compare as data
                self.same(args, root, [(d, '<d>')], lang, data=True, tools=d / 'bin')

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_checks_the_rust_octavo_answers_print_what_python_prints(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        root = make_project(d / 'p', docs=(('paper', 'pp'), ('lecture', 'notes')), legacy=False,
                            example=True)
        cases = [['check'], ['check', '--json'], ['check', '--strict'], ['check', '--verbose'],
                 ['check', '--anonymous'], ['check', 'values'], ['check', 'cites'], ['check', 'lint']]
        for lang in ('en', 'ja'):
            for args in cases:
                self.same(args, root, [(d, '<d>')], lang)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_small_answers_and_the_preview_server(self):
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        make_project(d / 'p', docs=(('paper', 'pp'),), legacy=False, example=False)
        for args in (['config', '--json'], ['documents', '--json']):
            self.same(args, d / 'p', [(d, '<d>')])
        # プレビューの常駐は1行ずつやりとりする
        self.same(['preview-server'], d / 'p', [(d, '<d>')], data=True,
                  input='{"id": 1, "doc": "nosuchdoc", "to": "pdf"}\n{"quit": true}\n')

    @unittest.skipUnless(shutil.which('cargo'), 'cargo がない')
    def test_the_rust_unit_tests_pass(self):
        r = subprocess.run(['cargo', 'test', '--quiet', '--locked'], cwd=self.RUST,
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


class RustPackaging(unittest.TestCase):
    """rust/package.py: the Rust octavo in platform wheels, .vsix files and Release archives."""

    @staticmethod
    def package():
        import importlib.util
        spec = importlib.util.spec_from_file_location('octavo_rust_package', ROOT / 'rust' / 'package.py')
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod

    def bindir(self, d: Path, exe: str = 'octavo') -> Path:
        b = d / 'bin'
        b.mkdir()
        (b / exe).write_bytes(b'\x7fELF fake binary')
        (b / 'octavo-THIRD-PARTY.txt').write_text('notices\n', encoding='utf-8')
        return b

    def test_a_wheel_is_the_binary_and_a_valid_record(self):
        import base64
        import csv
        import hashlib
        import zipfile
        pkg = self.package()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        v = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
        whl = pkg.wheel('linux-x64', self.bindir(d), d / 'out')
        self.assertEqual(whl.name, f'octavo_kit-{v}-py3-none-manylinux_2_28_x86_64.whl')
        info, command = f'octavo_kit-{v}.dist-info', f'octavo_kit-{v}.data/scripts/octavo'
        with zipfile.ZipFile(whl) as z:
            names = z.namelist()
            self.assertEqual([n for n in names if not n.startswith(info)], [command])       # nothing in Python
            self.assertIn(f'{info}/licenses/octavo-THIRD-PARTY.txt', names)
            self.assertEqual((z.getinfo(command).external_attr >> 16) & 0o777, 0o755)
            wheel = z.read(f'{info}/WHEEL').decode()
            self.assertIn('Root-Is-Purelib: false', wheel)
            self.assertIn('Tag: py3-none-manylinux_2_28_x86_64', wheel)
            meta = z.read(f'{info}/METADATA').decode('utf-8')
            self.assertIn(f'\nName: octavo-kit\nVersion: {v}\n', meta)
            self.assertIn((ROOT / 'README.md').read_text(encoding='utf-8'), meta)
            rows = list(csv.reader(z.read(f'{info}/RECORD').decode().splitlines()))
            self.assertEqual(sorted(r[0] for r in rows), sorted(names))
            for name, digest, size in rows:
                if name.endswith('RECORD'):
                    continue
                data = z.read(name)
                self.assertEqual(int(size), len(data))
                self.assertEqual(digest, 'sha256=' + base64.urlsafe_b64encode(
                    hashlib.sha256(data).digest()).rstrip(b'=').decode())

    def test_the_release_archives(self):
        import tarfile
        import zipfile
        pkg = self.package()
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        tgz = pkg.archive('linux-x64', self.bindir(d), '9.9.9', d / 'out')
        self.assertEqual(tgz.name, 'octavo-9.9.9-linux-x64.tar.gz')
        with tarfile.open(tgz) as t:
            self.assertEqual(sorted(t.getnames()), [
                'octavo-9.9.9-linux-x64/LICENSE', 'octavo-9.9.9-linux-x64/octavo',
                'octavo-9.9.9-linux-x64/octavo-THIRD-PARTY.txt'])
            self.assertEqual(t.getmember('octavo-9.9.9-linux-x64/octavo').mode, 0o755)
        w = d / 'w'
        w.mkdir()
        z = pkg.archive('win32-x64', self.bindir(w, 'octavo.exe'), '9.9.9', d / 'out')
        with zipfile.ZipFile(z) as zz:
            self.assertIn('octavo-9.9.9-win32-x64/octavo.exe', zz.namelist())

    def test_the_release_builds_every_target(self):
        text = (ROOT / '.github' / 'workflows' / 'release.yml').read_text(encoding='utf-8')
        for target in self.package().TARGETS:
            self.assertIn(f'target: {target},', text)
        self.assertIn('rust/package.py wheel', text)
        self.assertIn('vsce package --target', text)

    @unittest.skipUnless(shutil.which('cargo'), 'cargo が要る')
    def test_the_notice_names_the_crates_and_the_fonts(self):
        pkg = self.package()
        text = pkg.notice('x86_64-unknown-linux-gnu')
        self.assertIn('typst 0.15.1', text)
        self.assertIn('SIL Open Font License', text)       # the fonts built into the binary
        # a crate without license files of its own points to one that gives the full text
        self.assertRegex(text, r'Apache-2\.0: the full text is under \S+ \d')


class RustDoctor(unittest.TestCase):
    """`octavo doctor` and `doctor --json` from the Rust octavo (asked by the extension where there is no Python
    octavo): the same findings and words as Python's, for the same stand-in tools. It leaves out what is about
    the Python octavo itself (the `python` line, a clone's folder), the only differences."""

    RSCRIPT = r'''#!/bin/sh
case "$*" in
  *--version*) echo "Rscript (R) version 4.6.2 (2026-10-31)";;
  *OCTAVO-REPOS*) printf "OCTAVO-REPOS: %s \n" "${FAKE_REPOS:-@CRAN@}";;
  *normalizePath*) [ -n "$FAKE_NO_EDITOR" ] || printf "%s\n/home/u/R/lib\n%s" "${FAKE_KNITR:-TRUE}" "${FAKE_LS:-TRUE}";;
  *NeedsCompilation*) printf "$FAKE_STALE";;
  *renv*) echo "noise"; printf "%s" "${FAKE_RENV:-TRUE}";;
esac
'''
    TOOLS = {
        'pandoc': 'echo "pandoc ${FAKE_PANDOC:-3.11}"', 'typst': 'case "$1" in fonts) printf "Noto Sans CJK JP\\nInter\\n$FAKE_FONTS";; '
        '*) echo "typst ${FAKE_TYPST:-0.15.1} (abc)";; esac', 'lualatex': 'echo "This is LuaHBTeX, Version 1.17.0 (TeX Live 2023)"; echo more',
        'latexmk': ':', 'biber': ':', 'git': ':', 'quarto': 'echo 1.10.18', 'uv': 'echo "uv 0.12.18 (x86_64)"', 'refolio': ':',
        'fc-list': 'printf "Noto Sans CJK JP,x\\nIPAGothic\\n\\nBIZ UDGothic\\nA\\nB\\n"', 'Rscript': None,
        'kpsewhich': 'case "$1" in $FAKE_NO_TEX) exit 1;; *) echo "/tex/$1";; esac',
        'ldconfig': 'printf "\\tlibc.so.6 (libc6) => /lib\\n${FAKE_LIB-\\tlibglpk.so.40 (libc6) => /lib}\\n"',
    }

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo が要る')
        if not sys.platform.startswith('linux'):
            self.skipTest('the stand-ins are shell scripts, for Linux')
        self.exe = rust_octavo()

    def both(self, tools=tuple(TOOLS), env=None, lang='en', shared: str | None = None, mode: int = 0o600) -> dict:
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        (d / 'home').mkdir()
        for name in ('sh', 'printf', 'echo'):
            if shutil.which(name):
                os.symlink(shutil.which(name), d / 'bin' / name)
        for name in tools:
            f = d / 'bin' / name
            f.write_text(self.RSCRIPT if name == 'Rscript' else f'#!/bin/sh\n{self.TOOLS[name]}\n', encoding='utf-8')
            f.chmod(0o755)
        if 'ldconfig' not in tools:                      # else the machine's own in /sbin would be asked
            (d / 'bin' / 'ldconfig').write_text('#!/bin/sh\nexit 1\n', encoding='utf-8')
            (d / 'bin' / 'ldconfig').chmod(0o755)
        cfg = d / 'shared.env'
        if shared is not None:
            cfg.write_text(shared, encoding='utf-8')
            cfg.chmod(mode)
        e = {'PATH': str(d / 'bin'), 'HOME': str(d / 'home'), 'OCTAVO_LANG': lang, 'OCTAVO_RUST': str(self.exe),
             'REFOLIO_CONFIG': str(cfg), 'OCTAVO_FONTS_FETCH': 'off',
             # where there is no `typst`, the Rust octavo's own is asked: not for the fonts of this machine
             'TYPST_IGNORE_SYSTEM_FONTS': 'true', 'LANG': 'en_US.UTF-8', **(env or {})}

        def one(who: str) -> tuple:
            j = subprocess.run([str(self.exe), 'doctor', '--json'], cwd=d, env=e, capture_output=True, text=True, encoding='utf-8')
            r = subprocess.run([str(self.exe), 'doctor'], cwd=d, env=e, capture_output=True, text=True, encoding='utf-8')
            self.assertEqual(j.returncode, 0, who + j.stderr)
            data = json.loads(j.stdout)
            self.assertEqual(data.pop('version'), VERSION)
            self.assertIsNone(data.pop('clone'))
            data['tools']['csl'] = None                   # the styles this machine has fetched
            text = [x for x in r.stdout.splitlines() if not re.match(r'\[.*?\] (Python|CSL cache|CSL キャッシュ) ', x)]
            return data, list(data['tools']), r.returncode, text, j.stderr, r.stderr
        return twin.check(self, one('rust'), [(d, '<d>'), (ROOT, '<repo>')])

    def test_everything_there(self):
        for lang in ('en', 'ja'):
            data, _, code, *_ = self.both(lang=lang)
            self.assertEqual((data['ready'], code), (True, 0))

    def test_nothing_there(self):
        for lang in ('en', 'ja'):
            data, *_ = self.both(tools=(), lang=lang)
            self.assertFalse(data['analysis']['uv'])
            self.assertIsNone(data['r_editor'])

    def test_one_tool_missing_or_old(self):
        for name in self.TOOLS:
            self.both(tools=[x for x in self.TOOLS if x != name], lang='ja')
        for env in ({'FAKE_PANDOC': '2.9.2'}, {'FAKE_PANDOC': '2.17'}, {'FAKE_TYPST': '0.13.1'}, {'FAKE_RENV': 'FALSE'},
                    {'FAKE_FONTS': 'BIZ UDMincho\\nBIZ UDGothic\\nLibertinus Serif\\n'}, {'FAKE_NO_TEX': '*.cls'},
                    {'FAKE_NO_TEX': 'beamer*'}, {'FAKE_LIB': ''}, {'FAKE_NO_EDITOR': '1'},
                    {'FAKE_KNITR': 'FALSE', 'FAKE_LS': 'FALSE'}, {'FAKE_REPOS': 'https://cloud.r-project.org'},
                    {'FAKE_REPOS': 'https://packagemanager.posit.co/cran/latest'},
                    {'FAKE_STALE': '/usr/lib/R/library\\t2\\t4.4,4.5\\tFALSE\\n/usr/local/lib/R/site-library\\t1\\t4.5\\tFALSE\\n'
                                   '/home/u/R\\t3\\t4.3\\tTRUE\\nnoise\\n'}):
            for lang in ('en', 'ja'):
                self.both(env=env, lang=lang)

    def test_the_shared_settings_and_the_language(self):
        text = 'ZOTERO_API_KEY=secret-value\nZOTERO_USER_ID=12\nAI_URL=http://localhost:1\nAI_MODEL=\n# x\n'
        for mode in (0o600, 0o644):
            for lang in ('en', 'ja'):
                data, _, _, out, *_ = self.both(shared=text, mode=mode, lang=lang)
                self.assertNotIn('secret-value', json.dumps(data) + '\n'.join(out))
        self.both(shared=text, env={'OCTAVO_AI_URL': 'http://x', 'ZOTERO_API_KEY': 'k'})
        for env in ({'OCTAVO_LANG': '', 'LANG': 'ja_JP.UTF-8'}, {'OCTAVO_LANG': '', 'LC_ALL': 'C', 'LANG': 'ja_JP.UTF-8'},
                    {'OCTAVO_LANG': '', 'LANG': ''}):
            self.both(env=env)


class Messages(unittest.TestCase):
    """What is shown: English source text in rust/src, its Japanese in messages_ja.json. A message without one is shown in English
    and nobody is told, so the table is held against the sources here."""
    SRC = ROOT / 'rust' / 'src'
    # comments, characters, raw strings, strings
    TOKEN = re.compile(r'''//[^\n]*|/\*.*?\*/|b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'\n])'|b?r(#*)"(.*?)"\1|b?"((?:[^"\\]|\\.)*)"''', re.S)
    SLOT = re.compile(r'(?<!\{)\{(\w+)\}(?!\})')
    PLURAL = re.compile(r'(?<!\{)\{(\w+)\|([^|{}]*)\|([^|{}]*)\}(?!\})')

    @staticmethod
    def told(text: str) -> str:
        """A Rust string as it is at run time."""
        text = re.sub(r'\\\n\s*', '', text)
        return re.sub(r'\\(u\{([0-9a-fA-F]+)\}|.)', lambda m: chr(int(m[2], 16)) if m[2] else {'n': '\n', 't': '\t', 'r': '\r'}.get(m[1], m[1]),
                      text, flags=re.S)

    @classmethod
    def setUpClass(cls):
        def once(pairs):
            keys = [k for k, _ in pairs]
            assert len(keys) == len(set(keys)), sorted(k for k in keys if keys.count(k) > 1)
            return dict(pairs)
        cls.ja = json.loads((cls.SRC / 'messages_ja.json').read_text(encoding='utf-8'), object_pairs_hook=once)
        cls.strings, cls.said = set(), set()
        for f in cls.SRC.rglob('*.rs'):
            text = f.read_text(encoding='utf-8')
            for m in cls.TOKEN.finditer(text):
                if m[2] is None and m[3] is None:
                    continue
                one = m[2] if m[2] is not None else cls.told(m[3])
                cls.strings.add(one)
                before = text[max(0, m.start() - 60):m.start()]
                if re.search(r'(?<![\w.])(?:t|tr|tr_pairs|tr_slots|tr_text)\(\s*$', before) and '#[test]' not in text[:m.start()]:
                    cls.said.add(one)

        def walk(x):
            for y in x if isinstance(x, list) else [*x, *x.values()] if isinstance(x, dict) else []:
                if isinstance(y, str):
                    cls.strings.add(y)
                walk(y)
        for name in ('args.json', 'config/tables.json'):
            walk(json.loads((cls.SRC / name).read_text(encoding='utf-8')))

    def test_every_message_has_its_japanese(self):
        self.assertGreater(len(self.said), 200)
        words = {x for x in self.said if re.search('[A-Za-z]', self.SLOT.sub('', x))}      # (`{tool}: {error}` needs none)
        self.assertEqual(sorted(words - set(self.ja)), [])

    def test_no_japanese_is_left_over(self):
        # (`[figure]` is made of the word)
        self.assertEqual(sorted(k for k in self.ja if k not in self.strings and not (k[0] + k[-1] == '[]' and k[1:-1] in self.strings)), [])

    def test_the_slots_are_the_same(self):
        def names(s):
            return set(self.SLOT.findall(s)) | {m[0] for m in self.PLURAL.findall(s)}
        for en, ja in self.ja.items():
            self.assertLessEqual(set(self.SLOT.findall(en)), names(ja), en)
            self.assertLessEqual(set(self.SLOT.findall(ja)), names(en), en)
            self.assertFalse(self.PLURAL.search(ja), ja)            # one form in Japanese


class TwinRecords(unittest.TestCase):
    def test_every_long_text_belongs_to_a_record(self):
        used = set()
        for p in twin.GOLDEN.glob('*/*.json'):
            used |= set(re.findall(r'"long": "([0-9a-f]{20}\.txt)"', p.read_text(encoding='utf-8')))
        self.assertEqual({p.name for p in (twin.GOLDEN / 'long').iterdir()}, used)


class MacOS(unittest.TestCase):
    """macOS-specific checks (hint table invariants are tested in rust/src/doctor.rs)."""

    @unittest.skipUnless(sys.platform == 'darwin', 'macOS only')
    def test_doctor_runs_on_macos_without_fontconfig(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        (d / 'home').mkdir()
        if shutil.which('sw_vers'):
            os.symlink(shutil.which('sw_vers'), d / 'bin' / 'sw_vers')
        env = {'PATH': str(d / 'bin'), 'HOME': str(d / 'home'),
               'REFOLIO_CONFIG': str(d / 'shared.env'), 'OCTAVO_LANG': 'en',
               'OCTAVO_FONTS_FETCH': 'off', 'TYPST_IGNORE_SYSTEM_FONTS': '1'}
        exe = str(rust_octavo())
        j = subprocess.run([exe, 'doctor', '--json'], cwd=d, env=env, capture_output=True,
                           text=True, encoding='utf-8')
        self.assertEqual(j.returncode, 0, j.stderr)
        data = json.loads(j.stdout)
        self.assertTrue(data['tools']['wsl']['detail'].startswith('macOS'))
        self.assertTrue(data['tools']['cjkfonts']['ok'])
        r = subprocess.run([exe, 'doctor'], cwd=d, env=env, capture_output=True,
                           text=True, encoding='utf-8')
        self.assertNotIn('apt ', r.stdout)

    def test_setup_sh_has_a_homebrew_path(self):
        text = (ROOT / 'setup.sh').read_text(encoding='utf-8')
        self.assertIn('Darwin', text)
        for pkg in ('pandoc', 'typst', 'quarto', 'font-biz-udmincho', 'mactex-no-gui'):
            self.assertIn(pkg, text)
        # Skip bash on Windows where it may invoke WSL.
        if shutil.which('bash') and os.name != 'nt':
            r = subprocess.run(['bash', '-n', str(ROOT / 'setup.sh')],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


class ToolSetup(unittest.TestCase):
    """道具を入れる入口（setup.sh / octavo setup / 拡張機能の「セットアップ」）。

    apt や sudo を実際に実行するテストはない。setup.sh を拡張機能と同じ置き方
    （clone の外）で実行する確認は、apt と sudo を差し替えて手で行っている。
    """
    SETUP = ROOT / 'setup.sh'
    EXT = ROOT / 'vscode-extension'

    def test_setup_sh_parses_and_knows_its_flags(self):
        text = self.SETUP.read_text(encoding='utf-8')
        for flag in ('--octavo-version', '--no-r', '--no-quarto', '--with-tex', '--check'):
            self.assertIn(flag, text)
        self.assertRegex(text, r'\nUV_VER="\d+\.\d+\.\d+"')
        self.assertIn('uv tool install --force "octavo-kit', text)
        self.assertIn('cloud.r-project.org/bin/linux/ubuntu', text)
        self.assertIn('packagemanager.posit.co', text)
        self.assertIn('brew_one --cask r', text)
        if os.name != 'nt':            # Windows の bash は WSL の起動用のことがある
            r = subprocess.run(['bash', '-n', str(self.SETUP)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipIf(os.name == 'nt', 'bash が WSL の起動用のことがある')
    def test_a_stale_clone_is_left_alone_but_named(self):
        """clone へのリンクは入れ替えない。古ければ git pull を案内する（黙っていると、
        拡張機能が「古い」と言い続けるのに「セットアップ」を押しても何も変わらない）。"""
        with tempfile.TemporaryDirectory() as d:
            # setup.sh はリンクを解決した先を出す（macOS の /var は /private/var）
            d = Path(d).resolve()
            home, clone = d / 'home', d / 'clone'
            (home / '.local' / 'bin').mkdir(parents=True)
            fake = clone / 'rust' / 'target' / 'release' / 'octavo'
            fake.parent.mkdir(parents=True)
            for name in ('setup.sh', 'rust/Cargo.toml'):
                (clone / name).write_text('', encoding='utf-8')
            fake.write_text('#!/bin/sh\necho "octavo 0.1.0"\n', encoding='utf-8')
            fake.chmod(0o755)
            (home / '.local' / 'bin' / 'octavo').symlink_to(fake)
            script = d / 'setup.sh'                    # clone の外から実行する
            shutil.copy(self.SETUP, script)
            env = dict(os.environ, HOME=str(home), OCTAVO_LANG='en')

            def run(version):
                return subprocess.run(['bash', str(script), '--check', '--octavo-version', version],
                                      capture_output=True, text=True, encoding='utf-8',
                                      env=env, timeout=120).stdout

            out = run('0.2.0')
            self.assertIn('left alone, it points at a clone', out)
            self.assertIn('older than 0.2.0', out)
            self.assertIn(f'git -C "{clone}" pull', out)
            self.assertNotIn('uv tool install', out)
            self.assertNotIn('older than', run('0.1.0'))

    def test_every_message_is_in_both_languages(self):
        """拡張機能から英語の人も実行するので、say / msg は必ず2言語で書く。"""
        for n, line in enumerate(self.SETUP.read_text(encoding='utf-8').splitlines(), 1):
            s = line.strip()
            if re.match(r'(say|msg) ', s):
                self.assertTrue(s.endswith('\\') or re.search(r'"\s+"', s),
                                f'setup.sh:{n}: 片方の言語しかない: {s}')

    def test_setup_from_the_rust_octavo(self):
        """Beside a clone it runs the clone's setup.sh without --octavo-version; alone, it runs its
        embedded copy and passes --octavo-version."""
        if not shutil.which('cargo') or os.name == 'nt':
            self.skipTest('cargo and sh are required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        (d / 'bin').mkdir()
        fake = d / 'bin' / 'bash'
        fake.write_text('#!/bin/sh\necho "$@"\nexit 3\n', encoding='utf-8')
        fake.chmod(0o755)
        env = dict(os.environ, PATH=f'{d / "bin"}{os.pathsep}{os.environ["PATH"]}',
                   XDG_CACHE_HOME=str(d / 'cache'), OCTAVO_LANG='en')
        flags = ['--no-r', '--with-pandoc', '--with-tex', '--no-quarto', '--check']
        exe = rust_octavo()
        version = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']

        def said(binary):
            r = subprocess.run([str(binary), 'setup', *flags], env=env,
                               capture_output=True, text=True, encoding='utf-8')
            self.assertEqual(r.returncode, 3, r.stderr)
            return r.stdout.split()

        beside = said(exe)
        self.assertEqual(Path(beside[0]).resolve(), self.SETUP.resolve())
        self.assertNotIn('--octavo-version', beside)
        for flag in flags:
            self.assertIn(flag, beside)

        alone = d / 'octavo'
        shutil.copy2(exe, alone)
        script, *rest = said(alone)
        self.assertEqual(rest, [*beside[1:], '--octavo-version', version])
        self.assertEqual(Path(script).read_bytes(), self.SETUP.read_bytes())

    def test_the_extension_ships_the_same_setup_sh(self):
        pkg = json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))
        self.assertIn('copy-setup.mjs', pkg['scripts']['assets'])
        copy = (self.EXT / 'scripts' / 'copy-setup.mjs').read_text(encoding='utf-8')
        self.assertIn("['setup.sh', 'setup.ps1']", copy)
        self.assertIn("join(root, '..', name)", copy)
        self.assertIn("asAbsolutePath('setup')", (self.EXT / 'src' / 'setup.ts').read_text(encoding='utf-8'))
        runner = (self.EXT / 'src' / 'runner.ts').read_text(encoding='utf-8')
        self.assertIn("path.join(dir, 'setup.sh')", runner)
        self.assertIn("path.join(dir, 'setup.ps1')", runner)
        ignore = (self.EXT / '.vscodeignore').read_text(encoding='utf-8').split()
        self.assertFalse(any(p.startswith('setup') for p in ignore), '.vsix から setup/ が落ちる')
        for cmd in ('octavo.setup', 'octavo.envSetup'):
            self.assertIn(cmd, [c['command'] for c in pkg['contributes']['commands']])

    def test_setup_ps1_matches_setup_sh(self):
        """Windows 用は別のスクリプトだが、版と入れるものは setup.sh とそろえる。"""
        raw = (ROOT / 'setup.ps1').read_bytes()
        # BOM がないと Windows PowerShell 5.1 が日本語を読み違える
        self.assertTrue(raw.startswith(b'\xef\xbb\xbf'), 'setup.ps1 に BOM がない')
        ps1 = raw.decode('utf-8-sig')
        sh = self.SETUP.read_text(encoding='utf-8')
        for var in ('PANDOC_VER', 'TYPST_VER', 'QUARTO_VER', 'UV_VER'):
            v_sh = re.search(r'\n%s="([^"]+)"' % var, sh).group(1)
            v_ps = re.search(r"\n\$%s = '([^']+)'" % var, ps1).group(1)
            self.assertEqual(v_sh, v_ps, var)
        for pkg in ('JohnMacFarlane.Pandoc', 'Typst.Typst', 'Posit.Quarto', 'RProject.R',
                    'uv tool install --force', 'BIZUDMincho', 'BIZUDGothic', 'Inter'):
            self.assertIn(pkg, ps1)
        for flag in ('NoQuarto', 'NoR', 'OctavoVersion', 'Check'):
            self.assertIn('$' + flag, ps1)
        # 表示は2言語（Say / Info は日本語と英語を1つずつ取る）
        for n, line in enumerate(ps1.splitlines(), 1):
            s = line.strip()
            if re.match(r'(Say|Info) ', s):
                self.assertTrue(s.endswith('`') or re.search(r"""['"]\s+['"]""", s),
                                f'setup.ps1:{n}: 片方の言語しかない: {s}')

    @unittest.skipIf(os.name == 'nt', 'bash が WSL の起動用のことがある')
    def test_setup_sh_names_the_rebuild_for_packages_of_an_older_r(self):
        """R を上げたあとに残った古い R 向けのパッケージは、入れ直すコマンドを言う。"""
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            fake = d / 'bin' / 'Rscript'
            fake.parent.mkdir()
            fake.write_text('#!/bin/sh\n'
                            'if [ "$1" = --vanilla ]; then\n'
                            '  printf "/usr/local/lib/R/site-library\\t51\\t4.3\\tFALSE\\n"\n'
                            '  printf "/home/u/R/lib\\t2\\t4.3\\tTRUE\\n"\n'
                            '  printf "/usr/lib/R/library\\t13\\t4.3\\tFALSE\\n"\n'
                            'else echo "Rscript (R) version 4.6.1"; fi\n', encoding='utf-8')
            fake.chmod(0o755)
            env = dict(os.environ, OCTAVO_LANG='en',
                       PATH=f'{fake.parent}{os.pathsep}{os.environ["PATH"]}')
            out = subprocess.run(['bash', str(self.SETUP), '--check', '--no-quarto'],
                                 capture_output=True, text=True, encoding='utf-8',
                                 env=env, timeout=120).stdout
            self.assertIn('built for an older R (4.3) do not load', out)
            self.assertIn("update.packages(lib.loc='/usr/local/lib/R/site-library'", out)
            self.assertIn('Rscript -e "update.packages(lib.loc=\'/home/u/R/lib\'', out)
            self.assertNotIn("sudo Rscript -e \"update.packages(lib.loc='/home/u/R/lib'", out)
            # apt の案内は Linux だけ（2つのライブラリで1回）
            self.assertEqual(out.count('sudo apt upgrade'),
                             1 if platform.system() == 'Linux' else 0)

    def test_no_variable_runs_into_japanese(self):
        """「$name）」は macOS の bash 3.2 が「name）」という変数に読み、set -u で止まる
        （brew の取得に失敗したとき、その失敗を知らせる行で落ちていた）。PowerShell も
        かなを変数名に含める。日本語の直前の変数は ${name} と書く。"""
        pat = re.compile(r'\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7F]')
        for name in ('setup.sh', 'setup.ps1'):
            text = (ROOT / name).read_text(encoding='utf-8-sig')
            bad = [line.strip() for line in text.splitlines() if pat.search(line)]
            self.assertEqual(bad, [], name)

    @unittest.skipUnless(shutil.which('pwsh'), 'PowerShell がない')
    def test_setup_ps1_parses(self):
        script = ('$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('
                  f"'{ROOT / 'setup.ps1'}',[ref]$null,[ref]$e); if ($e) {{ $e; exit 1 }}")
        r = subprocess.run(['pwsh', '-NoProfile', '-Command', script],
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    @unittest.skipUnless(os.name == 'nt', 'Windows only')
    def test_cli_setup_on_windows_runs_the_powershell_one(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        # a program: a .cmd of this name is passed over for the real powershell.exe. Beside octavo.exe it is found first
        (d / 'powershell.rs').write_text('fn main() { println!("{}", std::env::args().skip(1).collect::<Vec<_>>().join(" ")); '
                                         'std::process::exit(3) }\n', encoding='utf-8')
        made = subprocess.run(['rustc', '-o', str(d / 'powershell.exe'), str(d / 'powershell.rs')], capture_output=True, text=True,
                              encoding='utf-8')
        self.assertEqual(made.returncode, 0, made.stderr)
        alone = d / 'octavo.exe'
        shutil.copy2(rust_octavo(), alone)
        version = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
        env = dict(os.environ, PATH=f'{d}{os.pathsep}{os.environ["PATH"]}',
                   XDG_CACHE_HOME=str(d / 'cache'), OCTAVO_LANG='en')
        r = subprocess.run([str(alone), 'setup', '--no-quarto', '--check'],
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        cmd = r.stdout.split()
        self.assertEqual(Path(cmd[cmd.index('-File') + 1]).name, 'setup.ps1')
        self.assertIn('-NoQuarto', cmd)
        self.assertIn('-Check', cmd)
        self.assertEqual(cmd[cmd.index('-OctavoVersion') + 1], version)
        # TeX is not installed by octavo setup on Windows.
        r = subprocess.run([str(alone), 'setup', '--with-tex'],
                           capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 1)
        self.assertIn('TeX', r.stderr)

    @unittest.skipUnless(shutil.which('apt-get') and shutil.which('sudo'),
                         'apt のない環境（setup.sh --check は apt の道を見る）')
    def test_check_mode_changes_nothing(self):
        r = subprocess.run(['bash', str(self.SETUP), '--check', '--no-r'],
                           capture_output=True, text=True, timeout=300,
                           env={**os.environ, 'OCTAVO_LANG': 'en'})
        self.assertEqual(r.returncode, 0, r.stdout[-2000:] + r.stderr[-2000:])
        # root で実行すると setup.sh は sudo を付けない（CI は一般の利用者で実行する）
        root = hasattr(os, 'geteuid') and os.geteuid() == 0
        self.assertIn('(not run) apt-get install' if root else '(not run) sudo apt-get install',
                      r.stdout)


class Website(unittest.TestCase):
    """site/（GitHub Pages に出すページ）は公開リポジトリにそのまま出る。"""

    PAGES = {'en': ROOT / 'site' / 'index.html', 'ja': ROOT / 'site' / 'ja' / 'index.html'}

    def read(self, lang):
        return self.PAGES[lang].read_text(encoding='utf-8')

    def test_nothing_is_loaded_from_elsewhere(self):
        """外部のスクリプト・スタイル・画像・フォントを読まない（訪問者の情報を外に出さない）。"""
        for lang in self.PAGES:
            html = self.read(lang)
            # インラインの script だけ（言語の自動切り替え）。外から読むものはない
            self.assertNotRegex(html, r'<script\b[^>]*\bsrc=', lang)
            loaded = re.findall(r'<(?:img|link|source|iframe)\b[^>]*\b(?:src|href)="([^"]+)"', html)
            loaded = [u for u in loaded if not u.endswith(('/', '.html'))]
            self.assertTrue(loaded, lang)
            for url in loaded:
                self.assertNotRegex(url, r'^(?:https?:)?//', f'{lang}: {url}')
        css = (ROOT / 'site' / 'style.css').read_text(encoding='utf-8')
        self.assertNotRegex(css, r'@import|url\(')

    def test_local_files_exist(self):
        """ページが指すファイルが、Pages に出すときの配置（docs/images -> images/）にあること。"""
        for lang, page in self.PAGES.items():
            for url in re.findall(r'(?:src|href)="([^"#:]+)"', self.read(lang)):
                if url.endswith('/'):
                    url += 'index.html'
                path = (page.parent / url).resolve()
                rel = path.relative_to((ROOT / 'site').resolve())
                if rel.parts[0] == 'images':
                    path = ROOT / 'docs' / Path(*rel.parts)
                for slug in ('guide', 'lectures', 'writing', 'quickstart', 'install', 'reference'):
                    if slug in rel.parts:
                        # 手引きのページは docs/<slug>*.md から組む（site/build.sh）
                        path = ROOT / 'docs' / (f'{slug}.ja.md' if rel.parts[0] == 'ja'
                                                else f'{slug}.md')
                self.assertTrue(path.is_file(), f'{lang}: {url}')

    def test_no_personal_details(self):
        """ページに出る作者はハンドル名だけ。所属・実名・メールアドレス・手元のパスを書かない。"""
        for lang in self.PAGES:
            html = self.read(lang)
            self.assertNotRegex(html, r'@[\w.-]+\.(?:ac\.jp|edu|com|org)\b', lang)
            self.assertNotRegex(html, r'(?i)takahiro|/home/|university|大学', lang)
            self.assertIn('https://github.com/yoshida-kd"', html)

    def test_the_two_languages_match(self):
        """英日のページは同じ節・同じ数のリンクで、互いを指す。"""
        en, ja = self.read('en'), self.read('ja')
        count = lambda s, pat: len(re.findall(pat, s))
        for pat in (r'<h2>', r'<h3>', r'<pre>', r'<li>', r'<a '):
            self.assertEqual(count(en, pat), count(ja, pat), pat)
        self.assertIn('href="ja/"', en)
        self.assertIn('href="../"', ja)
        # 日本語は、HTML の改行が空白として出ないように、文の途中で改行しない
        self.assertNotRegex(ja, r'[^\x00-\x7f]\n[ \t]*[^<\s]')

    def test_the_language_switch_respects_a_choice(self):
        """英語版は日本語のブラウザだけを日本語版へ移し、リンクで選んだ人は動かさない。"""
        en, ja = self.read('en'), self.read('ja')
        self.assertIn("location.replace('ja/'", en)
        self.assertIn("localStorage.getItem('octavo-lang')", en)
        self.assertIn('data-lang="ja"', en)
        self.assertIn('data-lang="en"', ja)
        self.assertIn("localStorage.setItem('octavo-lang'", ja)
        self.assertNotIn('location.replace', ja)
        self.assertIn('hreflang="x-default"', en)

    def test_the_workflow_runs_only_on_the_public_repo(self):
        wf = (ROOT / '.github' / 'workflows' / 'pages.yml').read_text(encoding='utf-8')
        self.assertIn("if: github.repository == 'yoshida-kd/octavo'", wf)
        self.assertIn('cp docs/images/* _site/images/', wf)
        self.assertIn('sh site/build.sh _site', wf)


class GuidePages(unittest.TestCase):
    """手引き（docs/guide*.md）と講義ノートの手引き（docs/lectures*.md）、それを組んだ
    Pages のページ（site/build.sh）。"""

    GUIDES = {'en': ROOT / 'docs' / 'guide.md', 'ja': ROOT / 'docs' / 'guide.ja.md'}
    INSTALL = {'en': ROOT / 'docs' / 'install.md', 'ja': ROOT / 'docs' / 'install.ja.md'}
    REFERENCE = {'en': ROOT / 'docs' / 'reference.md', 'ja': ROOT / 'docs' / 'reference.ja.md'}
    # 英語と日本語の組。どの組もコードと見出しの数がそろっている
    PAIRS = {'guide': GUIDES, 'install': INSTALL, 'reference': REFERENCE,
             'lectures': {'en': ROOT / 'docs' / 'lectures.md',
                          'ja': ROOT / 'docs' / 'lectures.ja.md'},
             'writing': {'en': ROOT / 'docs' / 'writing.md',
                         'ja': ROOT / 'docs' / 'writing.ja.md'},
             'quickstart': {'en': ROOT / 'docs' / 'quickstart.md',
                            'ja': ROOT / 'docs' / 'quickstart.ja.md'}}

    @staticmethod
    def code_blocks(text: str) -> list:
        """コードブロックの中身から、コメントと日本語の説明を除いたもの（英日で同じはず）。"""
        out = []
        for lang, body in re.findall(r'^```(\w*)\n(.*?)^```', text, re.S | re.M):
            lines = []
            for line in body.split('\n'):
                line = re.sub(r'\s+#\s.*$', '', line)            # シェル・Python のコメント
                line = re.sub(r'\s+//.*$', '', line)
                if lang == '' and re.search(r'[^\x00-\x7f]', line):
                    # 説明つきの一覧（フォルダーの中身・コマンド一覧）は、左の列だけ比べる
                    line = re.split(r'\s{2,}', line.strip())[0]
                lines.append(line.rstrip())
            out.append((lang, '\n'.join(lines).strip()))
        return out

    def test_the_two_guides_have_the_same_code(self):
        """日本語の手引きのコードは英語のものと同じ（訳すのはコメントだけ）。"""
        for name, pair in self.PAIRS.items():
            en = self.code_blocks(pair['en'].read_text(encoding='utf-8'))
            ja = self.code_blocks(pair['ja'].read_text(encoding='utf-8'))
            self.assertEqual(len(en), len(ja), name)
            for (le, e), (lj, j) in zip(en, ja):
                self.assertEqual(le, lj, name)
                if le in ('bash', 'powershell', 'markdown', 'python', 'typst', 'r'):
                    self.assertEqual(e, j, name)

    def test_the_two_guides_have_the_same_chapters(self):
        count = lambda p, pat: len(re.findall(pat, p.read_text(encoding='utf-8'), re.M))
        for name, pair in self.PAIRS.items():
            for pat in (r'^## ', r'^### ', r'^#### '):
                self.assertEqual(count(pair['en'], pat), count(pair['ja'], pat), (name, pat))

    def test_install_has_a_section_for_each_system(self):
        for lang, p in self.INSTALL.items():
            text = p.read_text(encoding='utf-8')
            for heading in ('## 1. Linux', '## 2. macOS', '## 3. Windows'):
                self.assertIn(heading + '\n', text, lang)

    def test_the_guide_is_for_people_in_vs_code(self):
        """人間向けの手引きには、ターミナルのコマンドを書かない（それはリファレンスにある）。"""
        for lang, p in self.GUIDES.items():
            text = p.read_text(encoding='utf-8')
            self.assertEqual(re.findall(r'^```(?:bash|powershell)', text, re.M), [], lang)

    def test_every_section_is_numbered(self):
        """節（###）と項（####）には章の番号から続く番号が付いている。"""
        pages = [*self.GUIDES.values(), *self.INSTALL.values(), *self.REFERENCE.values()]
        for p in pages:
            name = p.name
            text = re.sub(r'^```.*?^```', '', p.read_text(encoding='utf-8'), flags=re.S | re.M)
            chapter = section = 0
            for level, title in re.findall(r'^(#{2,4}) (.*)$', text, re.M):
                if level == '##':
                    chapter, section = int(title.split('.')[0]), 0
                elif level == '###':
                    section += 1
                    self.assertTrue(title.startswith(f'{chapter}.{section} '), (name, title))
                else:
                    self.assertRegex(title, rf'^{chapter}\.{section}\.\d+ ', name)

    @unittest.skipUnless(HAVE_PANDOC, 'pandoc が要る')
    def test_the_pages_build_and_every_link_inside_works(self):
        d = Path(tempfile.mkdtemp())
        try:
            subprocess.run(['sh', str(ROOT / 'site' / 'build.sh'), str(d)], check=True,
                           capture_output=True)
            for lang, rel in (('en', 'guide/index.html'), ('ja', 'ja/guide/index.html'),
                              ('en', 'install/index.html'), ('ja', 'ja/install/index.html'),
                              ('en', 'reference/index.html'), ('ja', 'ja/reference/index.html'),
                              ('en', 'lectures/index.html'), ('ja', 'ja/lectures/index.html'),
                              ('en', 'quickstart/index.html'), ('ja', 'ja/quickstart/index.html')):
                html = (d / rel).read_text(encoding='utf-8')
                ids = set(re.findall(r'\bid="([^"]+)"', html))
                broken = [a for a in re.findall(r'href="#([^"]+)"', html) if a not in ids]
                self.assertEqual(broken, [], lang)
                # 外から何も読まない
                self.assertNotRegex(html, r'<(?:script|img|link|iframe)\b[^>]*\b(?:src|href)="(?:https?:)?//', lang)
                # GitHub で読む人への案内は落ちている
                self.assertNotIn('pages:skip', html)
                # 言語の切り替えは同じページの別の言語へ
                other = rel.replace('ja/', '') if lang == 'ja' else 'ja/' + rel
                self.assertIn('/' + other.replace('index.html', '') + '"', html)
                if 'install' in rel:
                    self.assertIn('Linux', html)
                if lang == 'ja':
                    # 本文の日本語の途中に改行（＝空白）がない（コードブロックの中は除く）
                    prose = re.sub(r'<pre\b.*?</pre>', '', html, flags=re.S)
                    self.assertNotRegex(prose, r'[^\x00-\x7f]\n[^<\s]')
        finally:
            shutil.rmtree(d, ignore_errors=True)


class DocumentedCommandsAreAnswered(unittest.TestCase):
    """Every command line in the reference and in the files a project gets is known to the program, options and all: it may
    say that a document is not there, never that there is no such command."""

    def test_none_is_unknown(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        exe = str(rust_octavo())
        lines = set()
        for f in [ROOT / 'docs' / 'reference.md', *(ROOT / 'templates').glob('**/*.md')]:
            for m in re.finditer(r'^\s*(octavo [^\n#`]*)|`(octavo [^`\n]*)`', f.read_text(encoding='utf-8'), re.M):
                line = (m[1] or m[2]).strip()
                if not re.search(r'[…<>|=\[\]{}&;$]|\.\.\.', line):
                    lines.add(line)
        # what stays running, asks for a password or goes to the network
        away = ('setup', 'preview', 'watch', 'tool-get', 'env', 'release', 'bib', 'csl', 'selftest', 'ai')
        lines = sorted(x for x in lines if x.split()[1:2] and x.split()[1] not in away)
        self.assertGreater(len(lines), 80)
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp).resolve()
            env = {**os.environ, 'OCTAVO_LANG': 'en', 'OCTAVO_FONTS_FETCH': 'off', 'HOME': str(tmp), 'USERPROFILE': str(tmp),
                   'XDG_CONFIG_HOME': str(tmp / 'conf'), 'XDG_CACHE_HOME': str(tmp / 'cache'), 'REFOLIO_CONFIG': str(tmp / 'env')}
            env.update({k: 'http://127.0.0.1:9' for k in ('http_proxy', 'https_proxy', 'HTTP_PROXY', 'HTTPS_PROXY')})
            made = subprocess.run([exe, 'init', str(tmp / 'made'), '--with', 'paper=my-paper'], env=env, capture_output=True, text=True,
                                  encoding='utf-8')
            self.assertEqual(made.returncode, 0, made.stderr)
            unknown = []
            for n, line in enumerate(lines):
                shutil.copytree(tmp / 'made', tmp / str(n))
                r = subprocess.run([exe, *line.split()[1:]], cwd=tmp / str(n), env=env, capture_output=True, text=True,
                                   encoding='utf-8', stdin=subprocess.DEVNULL, timeout=120)
                if 'no such command' in r.stdout + r.stderr or 'is answered here' in r.stdout + r.stderr:
                    unknown.append(line)
        self.assertEqual(unknown, [])

    def test_what_the_workflows_ask_of_the_binary(self):
        """release.yml runs only for a tag: what it asks there must be answered here first."""
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        asked = set()
        for f in sorted((ROOT / '.github' / 'workflows').glob('*.yml')):
            asked |= set(re.findall(r'"\$exe" ([^|)]+?) \|[^=]*= "([^"]+)"', f.read_text(encoding='utf-8')))
            if f.name == 'release.yml':
                self.assertTrue(asked)
        for args, answer in asked:
            r = subprocess.run([str(rust_octavo()), *args.split()], capture_output=True, text=True, encoding='utf-8')
            self.assertEqual((r.returncode, r.stdout.strip()), (0, answer), args)

    def test_one_part_of_the_check_is_the_command_of_its_own(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve() / 'p'
            env = {**os.environ, 'OCTAVO_LANG': 'en', 'OCTAVO_FONTS_FETCH': 'off'}

            def run(*a):
                r = subprocess.run([str(rust_octavo()), *a], cwd=root if root.is_dir() else tmp, env=env, capture_output=True,
                                   text=True, encoding='utf-8')
                return r.returncode, r.stdout, r.stderr

            self.assertEqual(run('init', str(root), '--example', '--with', 'paper=p')[0], 0)
            md = root / 'docs' / 'p' / 'p.md'
            md.write_text(md.read_text(encoding='utf-8') + '\n\nThe effect was 0.342 there.\n', encoding='utf-8')
            (root / 'docs' / 'p' / 'appendix.md').write_text('# More\n\nIt was 0.518 here.\n', encoding='utf-8')
            for part, old in (('values', 'values'), ('cites', 'checkbib'), ('lint', 'lint')):
                self.assertEqual(run('check', part), run(old), part)
                self.assertEqual(run('check', part, '--json'), run(old, '--json'), part)
                self.assertEqual(run(old, '--json')[0], 0, part)
            got = [x for x in json.loads(run('lint', '--json')[1]) if x['text'] in ('0.342', '0.518')]
            self.assertEqual([(x['doc'], x['file'], x['kind'], x['label']) for x in got],
                             [('p', 'docs/p/p.md', 'decimal', 'decimal'), ('p (appendix)', 'docs/p/appendix.md', 'decimal', 'decimal')])
            self.assertEqual(run('check', 'values', '--diff'), run('values', '--diff'))
            self.assertNotIn('no such command', ''.join(run('check', 'values', '--diff')[1:]))


class DocsMatchTheCommands(unittest.TestCase):
    """Every octavo command and option named in docs/*.md exists in rust/src/args.json."""

    @staticmethod
    def mentions(text: str) -> list:
        """Code block lines and inline code starting with `octavo `."""
        lines = []
        for _, body in re.findall(r'^```(\w*)\n(.*?)^```', text, re.S | re.M):
            lines += body.split('\n')
        lines += re.findall(r'`(octavo [^`]+)`', text)
        out = []
        for ln in lines:
            ln = re.sub(r'\s+(#|//)\s.*$', '', ln).strip()
            if ln.startswith('octavo '):
                out.append(ln)
        return out

    def test_every_command_and_option_exists(self):
        spec = json.loads((ROOT / 'rust' / 'src' / 'args.json').read_text(encoding='utf-8'))
        cmds = {c['name']: {o for a in c['arguments'] for o in a['options']}
                for c in spec['commands']}
        bad = []
        for doc in sorted((ROOT / 'docs').glob('*.md')):
            for ln in self.mentions(doc.read_text(encoding='utf-8')):
                for cmd in ln.split()[1].split('|'):
                    if cmd not in cmds:
                        bad.append((doc.name, ln))
                        continue
                    known = cmds[cmd]
                    bad += [(doc.name, f) for f in re.findall(r'(?<![\w-])--[a-z][a-z-]*', ln)
                            if f not in known]
        self.assertEqual(bad, [])


class ReferenceDocs(unittest.TestCase):
    """Reference docs shipped with Octavo and queried via `octavo docs`."""

    def run_docs(self, *args):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off')
        r = subprocess.run([str(rust_octavo()), 'docs', *args],
                           cwd=ROOT, capture_output=True, text=True, encoding='utf-8', env=env)
        return r.returncode, r.stdout, r.stderr

    def test_it_is_found(self):
        for name in ('reference.md', 'reference.ja.md'):
            self.assertTrue((ROOT / 'docs' / name).exists())

    def test_list_number_words_and_search(self):
        code, out, _ = self.run_docs('--lang', 'en')
        self.assertEqual(code, 0)
        self.assertIn('3. Writing manuscripts', out)
        self.assertIn('  3.8 Content for some outputs only', out)
        code, out, _ = self.run_docs('3.8', '--lang', 'en')
        self.assertEqual(code, 0)
        self.assertTrue(out.startswith('### 3.8 Content for some outputs only'))
        self.assertNotIn('### 3.9', out)
        code, out, _ = self.run_docs('posters', '--lang', 'en')
        self.assertIn('poster_grid', out)
        # Matching a chapter does not repeat subsections inside it.
        code, out, _ = self.run_docs('4', '--lang', 'en')
        self.assertEqual(out.count('### 4.5 Posters'), 1)
        code, out, _ = self.run_docs('--search', 'slides_select', '--lang', 'en')
        self.assertIn('slides_select', out)
        self.assertNotIn('# Octavo reference', out)
        code, _, err = self.run_docs('no-such-section', '--lang', 'en')
        self.assertEqual(code, 1)
        self.assertIn('no-such-section', err)

    def test_the_rules_tell_the_assistant_where_to_look(self):
        text = (ROOT / 'templates' / 'claude' / 'en' / 'common.md').read_text(encoding='utf-8')
        self.assertIn('octavo docs', text)


class ClaudeMdSize(unittest.TestCase):
    """開発用の申し送り（CLAUDE.md）は今の状態だけを持ち、履歴は DECISIONS.md に置く。

    肥大すると毎回の読み込みが重くなるので、上限を超えたら整理する（リリースごとに見直す）。
    公開用ツリーにはどちらのファイルも無いので、そのときは飛ばす。
    """
    LIMIT = 800

    @unittest.skipUnless((ROOT / 'CLAUDE.md').exists(), '開発用の checkout ではない')
    def test_claude_md_stays_small(self):
        n = len((ROOT / 'CLAUDE.md').read_text(encoding='utf-8').splitlines())
        self.assertLessEqual(n, self.LIMIT,
                             f'CLAUDE.md is {n} lines: move history to DECISIONS.md and tidy it')

    @unittest.skipUnless((ROOT / 'CLAUDE.md').exists() and (ROOT / '.git').exists() and shutil.which('git'),
                         '開発用の git の checkout ではない')
    def test_the_history_is_not_published(self):
        out = subprocess.run(['git', '-C', str(ROOT), 'check-attr', 'export-ignore', '--',
                              'CLAUDE.md', 'DECISIONS.md'],
                             capture_output=True, text=True, encoding='utf-8', check=True).stdout
        self.assertEqual([l for l in out.splitlines() if not l.endswith(': set')], [])
