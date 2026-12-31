# -*- coding: utf-8 -*-
"""The VS Code extension, as far as its sources show."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

from suite.common import ROOT, rust_octavo


class PdfViewer(unittest.TestCase):
    """The PDF viewer (webview code, PDFium, a font for Japanese): what the .vsix must carry, and where it comes from.
    That it draws is checked in VS Code by tools/vscode_test.py."""

    EXT = ROOT / 'vscode-extension'

    def test_pdfium_is_pinned_and_its_licences_are_for_that_release(self):
        pin = json.loads((self.EXT / 'scripts' / 'pdfium.json').read_text(encoding='utf-8'))
        self.assertRegex(pin['release'], r'^\w+$')
        self.assertRegex(pin['sha256'], r'^[0-9a-f]{64}$')
        self.assertIn('pdfium.json', (self.EXT / 'scripts' / 'fetch-pdfium.mjs').read_text(encoding='utf-8'))
        licences = (self.EXT / 'third_party' / 'pdfium' / 'LICENSES.md').read_text(encoding='utf-8')
        self.assertIn(f'release {pin["release"]},', licences)          # renewed with the release

    def test_the_vsix_carries_the_viewer_with_its_licences(self):
        pkg = json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))
        self.assertIn('fetch-pdfium.mjs', pkg['scripts']['assets'])
        ignore = (self.EXT / '.vscodeignore').read_text(encoding='utf-8')
        self.assertNotRegex(ignore, r'(?m)^media/(\*\*|pdfium|fonts)')
        self.assertIn('SIL OPEN FONT LICENSE', (self.EXT / 'media' / 'fonts' / 'OFL.txt').read_text(encoding='utf-8').upper())
        self.assertIn('Refolio', (self.EXT / 'media' / 'preview.js').read_text(encoding='utf-8')[:400])      # its origin

    def test_the_extension_and_the_page_know_the_same_messages(self):
        page = (self.EXT / 'media' / 'preview.js').read_text(encoding='utf-8')
        known = set(re.findall(r"m\.type === '(\w+)'", page))
        sent = set()
        for name in ('preview.ts', 'viewerControls.ts', 'pdfView.ts'):
            text = (self.EXT / 'src' / name).read_text(encoding='utf-8')
            sent |= set(re.findall(r"(?:post|send|postMessage)\(\{ type: '(\w+)'", text))
        self.assertGreater(len(sent), 8)
        self.assertEqual(sent - known, set())

    def test_only_what_is_new_in_a_pdf_is_sent(self):
        if not _node_reads_typescript():
            self.skipTest('a node that reads TypeScript が要る')
        page = (self.EXT / 'media' / 'preview.js').read_text(encoding='utf-8')
        joined = re.search(r'(?ms)^let lastPdf.*?^}\n', page).group(0)
        script = '''import { delta, fineDelta } from %s;
%s
const pdf = (objs, tail) => new Uint8Array(Buffer.from('%%PDF-1.7\\n' + objs.map((o, i) => `${i + 1} 0 obj\\n${o}\\nendobj\\n`).join('') + tail, 'latin1'));
const objs = Array.from({ length: 200 }, (_, i) => `<< /N ${i} >> stream \\xff\\x00\\x80${'x'.repeat(i)}`);
const last = pdf(objs, 'xref 1');
const tries = {
  same: last,
  one: pdf(objs.map((o, i) => (i === 7 ? 'new' : o)), 'xref 2'),
  moved: pdf([...objs.slice(0, 50).reverse(), ...objs.slice(50)], 'xref 3'),
  fewer: pdf(objs.slice(0, 120), ''),
  other: pdf(objs.map((o) => 'q' + o), 'xref 4'),
  empty: new Uint8Array(0),
};
const out = {};
for (const [k, next] of Object.entries(tries)) {
  const d = delta(last, next);
  if (!d) { out[k] = 'whole'; continue; }
  lastPdf = { id: 1, data: last };
  const m = { base: 1, size: next.length, parts: d.parts, fresh: d.fresh };
  const got = joined(m, lastPdf);
  out[k] = [Buffer.compare(Buffer.from(got), Buffer.from(next)) === 0, d.fresh.length < next.length / 2, joined({ ...m, base: 2 }, lastPdf) === null];
}
// a letter more in a large object: only what is around it
const big = Uint8Array.from({ length: 60000 }, (_, i) => (i * i * 7 + (i >> 5)) & 255);
const grown = new Uint8Array([...big.subarray(30000, 60000), 1, 2, 3, ...big.subarray(0, 30000), 9]);
const cases = [[big, big], [big, grown], [grown, big], [big, new Uint8Array(0)], [new Uint8Array(0), big], [big, big.subarray(5, 40)],
               ...Object.values(tries).map((x) => [last, x])];
out.fine = cases.every(([a, b]) => { const d = fineDelta(a, b);
  return Buffer.compare(Buffer.from(joined({ base: 1, size: b.length, parts: d.parts, fresh: d.fresh }, { id: 1, data: a })), Buffer.from(b)) === 0; });
out.little = fineDelta(big, grown).fresh.length < 200;
console.log(JSON.stringify(out));
''' % (json.dumps((self.EXT / 'src' / 'pdfDelta.ts').as_uri()), joined)
        r = subprocess.run([shutil.which('node'), '--no-warnings', '--experimental-strip-types', '--input-type=module', '-e', script],
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        good = [True, True, True]
        self.assertEqual(json.loads(r.stdout), {'same': good, 'one': good, 'moved': good, 'fewer': good, 'other': 'whole', 'fine': True, 'little': True,
                                                'empty': [True, False, True]})


def _node_reads_typescript() -> bool:
    node = shutil.which('node')
    if not node:
        return False
    src = (ROOT / 'vscode-extension' / 'src' / 'qmdStructure.ts').as_uri()
    r = subprocess.run([node, '--no-warnings', '--experimental-strip-types', '--input-type=module', '-e',
                        f'import * as q from {json.dumps(src)}; console.log(typeof q.blocksOf)'],
                       capture_output=True, text=True, encoding='utf-8')
    return r.returncode == 0 and r.stdout.strip() == 'function'


class QmdStructure(unittest.TestCase):
    """拡張機能の qmdStructure.ts（.qmd の目次・折りたたみ・セルの補完・セルを足すが使う行の読み方）を、
    node で TypeScript のまま実行して確かめる。"""

    SRC = ROOT / 'vscode-extension' / 'src' / 'qmdStructure.ts'

    @classmethod
    def setUpClass(cls):
        if not _node_reads_typescript():
            raise unittest.SkipTest('node 22.6+ (TypeScript without compiling) is not here')

    def call(self, fn: str, *args):
        script = (f'import * as q from {json.dumps(self.SRC.as_uri())};\n'
                  f'const args = JSON.parse(process.argv[1]);\n'
                  f'console.log(JSON.stringify(q[{json.dumps(fn)}](...args)));')
        r = subprocess.run([shutil.which('node'), '--no-warnings', '--experimental-strip-types',
                            '--input-type=module', '-e', script, json.dumps(args)],
                           capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)

    DOC = ['---', 'title: x', '# not a heading', '---', '# Data {#sec-data}', '',
           '```{r setup, include=FALSE}', '# a comment, not a heading', '```', '',
           '## Model', '```{python}', '#| label: fig-z', 'x = 1', '```', 'Text.', '',
           '````', '```{r}', '````', '# End', '```{r, label="last"}', 'y', '```']

    def test_blocks_labels_and_fences(self):
        got = self.call('blocksOf', self.DOC)
        self.assertEqual([(b['open'], b['close'], b['lang'], b['label']) for b in got],
                         [(6, 8, 'r', 'setup'), (11, 14, 'python', 'fig-z'), (17, 19, None, None),
                          (21, 23, 'r', 'last')])

    def test_headings_skip_code_and_front_matter(self):
        got = self.call('headingsOf', self.DOC)
        self.assertEqual([(h['line'], h['level'], h['text']) for h in got],
                         [(4, 1, 'Data'), (10, 2, 'Model'), (20, 1, 'End')])

    def test_folds(self):
        self.assertEqual(self.call('foldsOf', self.DOC),
                         [[0, 3], [6, 8], [11, 14], [17, 19], [21, 23], [4, 19], [10, 19], [20, 23]])

    def test_embedded_text_keeps_the_lines(self):
        r = self.call('embeddedText', self.DOC, 'r').split('\n')
        # R は検査を止める印で囲む（注意が「問題」パネルに残るため）。行はずれない
        self.assertEqual((r[0], r[len(self.DOC):]), ('# nolint start', ['# nolint end']))
        self.assertEqual([i for i, x in enumerate(r) if x and 'nolint' not in x], [7, 22])     # セルの中の行だけ、同じ行に
        py = self.call('embeddedText', self.DOC, 'python').split('\n')
        self.assertEqual(py[12:14], ['#| label: fig-z', 'x = 1'])

    def test_new_cell_language_and_place(self):
        self.assertEqual(self.call('cellLanguage', self.DOC), 'r')
        self.assertEqual(self.call('cellLanguage', ['```{python}', '```']), 'python')
        self.assertEqual(self.call('cellLanguage', ['text']), 'r')
        ins = lambda lines, at: self.call('cellInsertion', lines, at, 'r')
        # セルの中: そのセルのあと。文書の終わりなら行の終わりに足す
        self.assertEqual(ins(['a', '```{r}', 'x', '```'], 2),
                         {'line': 3, 'atEnd': True, 'text': '\n\n```{r}\n\n```', 'cursor': 6})
        # 文の行: 次の行に、前後に空行を挟んで
        self.assertEqual(ins(['para', 'next'], 0),
                         {'line': 1, 'atEnd': False, 'text': '\n```{r}\n\n```\n\n', 'cursor': 3})
        # 空行: その行に
        self.assertEqual(ins(['para', '', 'next'], 1),
                         {'line': 1, 'atEnd': False, 'text': '\n```{r}\n\n```\n', 'cursor': 3})
        self.assertEqual(ins([''], 0), {'line': 0, 'atEnd': False, 'text': '```{r}\n\n```\n', 'cursor': 1})


class VSCodeExtensionL10n(unittest.TestCase):
    """拡張の表示文字列が英語で書かれ、日本語訳が揃っていること。

    ここを Python 側のテストで見張るのは、リポジトリに JS のテスト基盤が
    ないため。tsc は「訳がない」を見つけてくれない（実行時に原文のまま
    出るだけ）ので、機械で数えられるこれだけは数えておく。
    """
    EXT = ROOT / 'vscode-extension'

    def manifest(self) -> str:
        return (self.EXT / 'package.json').read_text(encoding='utf-8')

    def nls(self, name: str) -> dict:
        return json.loads((self.EXT / name).read_text(encoding='utf-8'))

    def test_manifest_keys_resolve_in_both_languages(self):
        used = set(re.findall(r'%([\w.]+)%', self.manifest()))
        self.assertTrue(used, '%key% が1つもない')
        en, ja = self.nls('package.nls.json'), self.nls('package.nls.ja.json')
        self.assertEqual(used - set(en), set(), 'package.nls.json にないキー')
        self.assertEqual(used - set(ja), set(), 'package.nls.ja.json にないキー')
        self.assertEqual(set(en), set(ja), '英語と日本語でキーが違う')
        self.assertEqual(set(en) - used, set(), '使われていないキー')

    def test_marketplace_listing_is_complete(self):
        """Marketplace に出すのに要るものが揃っていること。

        LICENSE は vsce が拡張のフォルダの中にしか探さないので、ルートの
        コピーを置いている。コピーが食い違わないよう中身まで比べる。
        """
        m = json.loads(self.manifest())
        self.assertNotIn('private', m, '"private": true だと vsce publish が断る')
        icon = self.EXT / m['icon']
        self.assertEqual(icon.suffix, '.png', 'Marketplace のアイコンは PNG でないと通らない')
        self.assertEqual(icon.read_bytes()[:8], b'\x89PNG\r\n\x1a\n')
        self.assertEqual((self.EXT / 'LICENSE').read_text(encoding='utf-8'),
                         (ROOT / 'LICENSE').read_text(encoding='utf-8'),
                         'vscode-extension/LICENSE をルートの LICENSE からコピーし直す')
        self.assertTrue((self.EXT / 'CHANGELOG.md').is_file())
        # CLI and extension ship with the same version (release tag v<version> covers both).
        cargo_ver = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
        self.assertEqual(m['version'], cargo_ver)
        self.assertIn(f"## {m['version']}",
                      (self.EXT / 'CHANGELOG.md').read_text(encoding='utf-8'),
                      'CHANGELOG.md に今の版の節がない')

    def test_manifest_has_no_japanese_left(self):
        """訳に回し忘れた文字列が残っていないこと。

        例外は problemMatcher の正規表現で、これは CLI の**出力**（日本語）を
        拾うためのもの。表示文字列ではない。
        """
        for line in self.manifest().splitlines():
            if '"regexp"' in line:
                continue
            self.assertIsNone(re.search(r'[ぁ-んァ-ヶ一-龠]', line),
                              f'訳に出していない日本語: {line.strip()}')

    def test_every_runtime_string_has_a_japanese_translation(self):
        bundle = self.nls('l10n/bundle.l10n.ja.json')
        found = set()
        for f in sorted((self.EXT / 'src').glob('*.ts')):
            src = f.read_text(encoding='utf-8')
            # 'a' + 'b' のような行またぎの連結を1つの文字列に均す
            src = re.sub(r"'\s*\+\s*'", '', src)
            for lit in re.findall(r"vscode\.l10n\.t\(\s*'((?:[^'\\]|\\.)*)'", src):
                found.add(re.sub(r'\\(.)',
                                 lambda m: {'n': '\n', 't': '\t'}.get(m.group(1), m.group(1)),
                                 lit))
        self.assertTrue(found, 'vscode.l10n.t( が1つもない')
        self.assertEqual(found - set(bundle), set(), '日本語訳がない文字列')
        self.assertEqual(set(bundle) - found, set(), '使われていない訳')

    def test_l10n_folder_is_declared(self):
        pkg = json.loads(self.manifest())
        self.assertEqual(pkg.get('l10n'), './l10n')


class PreviewContract(unittest.TestCase):
    """拡張の preview.ts が読む JSON の**キー名**が、CLI の出すものと合うこと。

    拡張側は TypeScript の interface で受けるだけなので、Python 側でキーの
    綴りを変えても tsc は何も言わず、プレビューが黙って動かなくなる。
    ここで両側を突き合わせておく。
    """
    PREVIEW = ROOT / 'vscode-extension' / 'src' / 'preview.ts'

    def test_both_views_have_the_find_widget(self):
        """PDF のプレビューも .qmd の HTML の画面も、Ctrl+F で文字列を探せる（tsc では
        指定が抜けても気づけない）。retainContextWhenHidden が要るので、それも付いていること。"""
        for name in ('preview.ts', 'qmdPreview.ts'):
            text = (ROOT / 'vscode-extension' / 'src' / name).read_text(encoding='utf-8')
            self.assertIn('enableFindWidget: true', text, name)
            self.assertIn('retainContextWhenHidden: true', text, name)

    def test_the_qmd_view_follows_the_cursor_with_one_page_script(self):
        """.qmd の HTML の画面は、カーソルに合わせてスクロールする。ページに足すスクリプトは
        acquireVsCodeApi を1回しか呼べない（2回目は例外）ので、スクロールの記憶と追従は
        1枚にまとめてある。拡張側が送るメッセージの型と、ページ側が受ける型も同じであること。"""
        text = (ROOT / 'vscode-extension' / 'src' / 'qmdPreview.ts').read_text(encoding='utf-8')
        page = text[text.index('const PAGE_SCRIPT'):text.index('export function withPreviewScript')]
        self.assertEqual(page.count('acquireVsCodeApi()'), 1)
        self.assertIn("m.type==='sync'", page)
        self.assertIn("type: 'sync'", text)
        self.assertIn("'previewFollowCursor'", text)          # PDF と同じ設定
        body = page[page.index('`') + 1:page.rindex('`')]
        self.assertNotIn('`', body)                      # String.raw の中に ` や ${ を書かない
        self.assertNotIn('${', body)

    SIDEBAR = ROOT / 'vscode-extension' / 'src' / 'sidebar.ts'

    def fields(self, name: str, src=None) -> set:
        """preview.ts（か src）の `interface X { … }` の項目名。

        1行で書いたものも複数行のものもあるので、`{` から対応する `}` まで
        数えて取る（正規表現だと次の interface まで飲み込む）。
        """
        text = (src or self.PREVIEW).read_text(encoding='utf-8')
        m = re.search(r'(?:export )?interface %s\s*\{' % name, text)
        self.assertIsNotNone(m, f'interface {name} がない')
        depth, i = 1, m.end()
        while depth and i < len(text):
            depth += {'{': 1, '}': -1}.get(text[i], 0)
            i += 1
        body = re.sub(r'//.*', '', text[m.end():i - 1])
        return set(re.findall(r'(\w+)\s*\??\s*:', body))

    def setUp(self):
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        self.d = Path(tempfile.mkdtemp()).resolve()
        self.root = self.d / 'p'
        self.cfg_path = self.root / 'octavo.toml'
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'))
        exe = str(rust_octavo())
        r = subprocess.run([exe, 'init', str(self.root), '--lang', 'ja'],
                           cwd=self.d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        # Legacy layout so migrate --json reports 'docs'.
        text = self.cfg_path.read_text(encoding='utf-8')
        text = text.replace('[documents.docs]\nsrc = "docs/*/"\n', '')
        text = text.replace('bib_file = "literature/literature.bib"', 'bib_file = "literature.bib"')
        self.cfg_path.write_text(text, encoding='utf-8')
        if (self.root / 'literature' / 'literature.bib').is_file():
            (self.root / 'literature' / 'literature.bib').replace(self.root / 'literature.bib')
            (self.root / 'literature').rmdir()
        for argv in (['new', 'analysis', 'analysis', '--example'],
                     ['new', 'paper', 'paper', '--example', '--appendix'],
                     ['new', 'slides', 'slides', '--example'],
                     ['new', 'lecture', '講義', '--example']):
            r = subprocess.run([exe, *argv, '-c', str(self.cfg_path)],
                               cwd=self.root, capture_output=True, text=True, encoding='utf-8', env=env)
            self.assertEqual(r.returncode, 0, r.stderr)

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_cli(self, *argv, with_config: bool = True) -> subprocess.CompletedProcess:
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(self.d / '.xdg'), HOME=str(self.d / 'home'),
                   REFOLIO_CONFIG=str(self.d / 'shared.env'), TYPST_IGNORE_SYSTEM_FONTS='1')
        (self.d / 'home').mkdir(exist_ok=True)
        cmd = [str(rust_octavo()), *argv]
        if with_config:
            cmd += ['-c', str(self.cfg_path)]
        return subprocess.run(cmd, cwd=self.root, capture_output=True, text=True,
                              encoding='utf-8', env=env)

    def cli_json(self, *argv, with_config: bool = True) -> dict:
        r = self.run_cli(*argv, with_config=with_config)
        return json.loads(r.stdout.strip().split('\n')[-1])

    def test_documents_json_has_every_field_the_preview_reads(self):
        got = self.cli_json('documents', '--json')
        self.assertEqual(self.fields('DocumentsReport') - set(got), set())
        doc = next(d for d in got['documents'] if d['name'] == '講義')
        self.assertEqual(self.fields('DocInfo') - set(doc), set())
        self.assertEqual(self.fields('Part') - set(doc['parts'][0]), set())

    def test_doctor_json_has_every_field_the_setup_reads(self):
        """setup.ts reads doctor --json to decide whether to show setup."""
        got = self.cli_json('doctor', '--json', with_config=False)
        src = ROOT / 'vscode-extension' / 'src' / 'setup.ts'
        self.assertEqual(self.fields('DoctorReport', src) - set(got), set())
        if got['r_editor'] is not None:          # null when R is not installed
            self.assertEqual(self.fields('REditor', src) - set(got['r_editor']), set())
        cargo_ver = tomllib.loads((ROOT / 'rust' / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
        self.assertEqual(got['version'], cargo_ver)
        self.assertEqual(set(got['analysis']), {'quarto', 'R', 'renv', 'r_syslibs', 'uv'})

    def test_build_json_has_every_field_the_preview_reads(self):
        got = self.cli_json('build', 'paper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline', '--json')
        self.assertEqual(self.fields('BuildReport') - set(got), set())
        self.assertEqual(self.fields('BuildOne') - set(got['results'][0]), set())

    def test_build_and_check_json_have_every_field_the_runs_read(self):
        """Fields read by runs.ts (sidebar build/check output and Problems panel)."""
        runs = ROOT / 'vscode-extension' / 'src' / 'runs.ts'
        got = self.cli_json('build', 'paper', '--to', 'typst', '--no-analysis',
                            '--no-citations', '--offline', '--json')
        self.assertEqual(self.fields('RunBuildReport', runs) - set(got), set())
        self.assertEqual(self.fields('RunBuildOne', runs) - set(got['results'][0]), set())
        doc = self.cfg_path.parent / 'docs'
        md = next(doc.rglob('*.md')) if doc.is_dir() else next(self.cfg_path.parent.rglob('paper.md'))
        md.write_text(md.read_text(encoding='utf-8') + '\nSee @fig-nowhere.\n', encoding='utf-8')
        got = self.cli_json('check', '--json')
        self.assertEqual(self.fields('CheckReport', runs) - set(got), set())
        self.assertEqual(self.fields('CheckItem', runs) - set(got['items'][0]), set())
        places = [p for i in got['items'] for p in i['places']]
        self.assertTrue(any(p['line'] for p in places), places)
        self.assertEqual(self.fields('CheckPlace', runs) - set(places[0]), set())

    def test_config_json_has_every_field_the_sidebar_reads(self):
        got = self.cli_json('config', '--json')
        self.assertEqual(self.fields('ConfigReport', self.SIDEBAR) - set(got), set())
        self.assertEqual(self.fields('Setting', self.SIDEBAR) - set(got['settings'][0]),
                         set())

    def test_config_set_json_has_what_the_sidebar_reads(self):
        r = self.run_cli('config', 'set', 'word_limit', 'lots', '--json')
        self.assertEqual(r.returncode, 1)
        got = json.loads(r.stdout)
        self.assertEqual(self.fields('SetReport', self.SIDEBAR) - set(got), set())

    ANALYSIS = ROOT / 'vscode-extension' / 'src' / 'analysis.ts'

    def test_analysis_json_has_every_field_the_extension_reads(self):
        got = self.cli_json('analysis', '--json')
        self.assertEqual(self.fields('AnalysisReport', self.ANALYSIS) - set(got), set())
        self.assertTrue(got['units'])
        self.assertEqual(self.fields('AnalysisUnit', self.ANALYSIS) - set(got['units'][0]),
                         set())

    SCAFFOLD = ROOT / 'vscode-extension' / 'src' / 'scaffold.ts'

    def test_keep_cache_comes_after_the_names(self):
        """Option --keep-cache is passed after the names in analysis.ts and accepted by the CLI."""
        self.assertIn("'run', ...names, ...keep]", self.ANALYSIS.read_text(encoding='utf-8'))
        args_spec = json.loads((ROOT / 'rust' / 'src' / 'args.json').read_text(encoding='utf-8'))
        ana = next(c for c in args_spec['commands'] if c['name'] == 'analysis')
        opts = {o for a in ana['arguments'] for o in a['options']}
        self.assertIn('--keep-cache', opts)

    def test_prose_json_has_every_field_the_extension_reads(self):
        got = self.cli_json('analysis', 'prose', 'nothing-registered', '--json')
        self.assertEqual(self.fields('ProseResult', self.ANALYSIS) - set(got), set())
        self.assertEqual(got['status'], 'skipped')

    MIGRATE = ROOT / 'vscode-extension' / 'src' / 'migrate.ts'

    def test_migrate_json_has_every_field_the_sidebar_reads(self):
        """Sidebar runs octavo migrate with each update's args plus --dry-run."""
        got = self.cli_json('migrate', '--json')
        self.assertEqual(self.fields('MigrateReport', self.MIGRATE) - set(got), set())
        self.assertIn('docs', [u['key'] for u in got['updates']])
        for u in got['updates']:
            self.assertEqual(self.fields('Update', self.MIGRATE) - set(u), set())
            r = self.run_cli('migrate', *u['args'], '--dry-run')
            self.assertEqual(r.returncode, 0, (u['args'], r.stdout, r.stderr))

    def test_new_json_has_every_field_the_extension_reads(self):
        """Extension opens the path in octavo new --json without assembling paths itself."""
        got = self.cli_json('new', 'slides', 'added-deck', '--json')
        self.assertEqual(self.fields('NewReport', self.SCAFFOLD) - set(got), set())
        self.assertTrue(got['ok'])
        self.assertTrue(got['open'].endswith('added-deck.md'))
        got = self.cli_json('new', 'analysis', 'extra', '--json')
        self.assertTrue(got['open'].endswith('extra.qmd'))
        # Hand-made figures and tables open the editable source, not the compiled asset.
        got = self.cli_json('new', 'figure', 'dag', '--json')
        self.assertEqual(Path(got['open']).parent.name, 'figures')
        self.assertTrue(Path(got['open']).is_file())
        got = self.cli_json('new', 'table', 'compare', '--json')
        self.assertEqual(Path(got['open']).parent.name, 'tables')
        self.assertTrue(Path(got['open']).is_file())
        # Adding an appendix to an existing paper opens appendix.md.
        docs = self.cli_json('documents', '--json')['documents']
        paper = next(d['name'] for d in docs if d['profile'] == 'paper')
        got = self.cli_json('new', 'paper', paper, '--appendix', '--json')
        self.assertTrue(got['ok'])
        self.assertTrue(got['open'].endswith('appendix.md'))
        r = self.run_cli('new', 'paper', 'added-deck', '--json')        # name collision
        self.assertNotEqual(r.returncode, 0)
        got = json.loads(r.stdout.strip().split('\n')[-1])
        self.assertFalse(got['ok'])
        self.assertIn('added-deck', got['error'])

    def test_the_preview_never_runs_the_analysis(self):
        """Preview rebuilds pass --no-analysis so slow analyses never run on save."""
        text = self.PREVIEW.read_text(encoding='utf-8')
        self.assertIn("'--no-analysis'", text)
        args_spec = json.loads((ROOT / 'rust' / 'src' / 'args.json').read_text(encoding='utf-8'))
        bld = next(c for c in args_spec['commands'] if c['name'] == 'build')
        opts = {o for a in bld['arguments'] for o in a['options']}
        self.assertIn('--no-analysis', opts)

    def test_the_preview_asks_for_the_commands_that_exist(self):
        """Subcommands called by preview.ts exist in rust/src/args.json."""
        text = self.PREVIEW.read_text(encoding='utf-8')
        for sub in ('documents', 'build'):
            self.assertIn(f"'{sub}'", text)
        args_spec = json.loads((ROOT / 'rust' / 'src' / 'args.json').read_text(encoding='utf-8'))
        names = {c['name'] for c in args_spec['commands']}
        self.assertIn('documents', names)
        self.assertIn('build', names)

    def test_the_targets_the_preview_can_pick_are_real_backends(self):
        text = self.PREVIEW.read_text(encoding='utf-8')
        picked = set(re.findall(r"'(typst[\w-]*|latex|beamer|docx)'", text))
        self.assertTrue(picked)
        tables = json.loads((ROOT / 'rust' / 'src' / 'config' / 'tables.json').read_text(encoding='utf-8'))
        self.assertEqual(picked - set(tables['backends']), set())


class ExtensionSaveAll(unittest.TestCase):
    """「すべて保存」: 別のプロジェクトの .qmd も、そのファイルのプロジェクトで組み直す。"""

    def test_the_project_comes_from_the_saved_file(self):
        src = (ROOT / 'vscode-extension' / 'src' / 'qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIn('findConfig(doc.uri)', src)
        self.assertIn('findConfig(vscode.Uri.file(fsPath))', src)
        self.assertNotIn('findConfig()', src)
        self.assertIn('savedAgain.set(p, doc)', src)


class ExtensionProjectForm(unittest.TestCase):
    """新しいプロジェクトの画面・同梱する拡張機能・サイドバーの空の状態。"""
    EXT = ROOT / 'vscode-extension'

    def manifest(self) -> dict:
        return json.loads((self.EXT / 'package.json').read_text(encoding='utf-8'))

    def test_the_companion_extensions_are_bundled_as_a_pack(self):
        pack = self.manifest()['extensionPack']
        # Quarto の拡張は入れない（.qmd の色分けと塊の実行は Octavo がする。利用者の同意のうえで外した）
        self.assertEqual(sorted(p.lower() for p in pack), ['ms-python.python', 'reditorsupport.r'])
        # Typst の拡張（tinymist）は入れない（利用者の指示）
        self.assertFalse([p for p in pack if 'tinymist' in p.lower() or 'typst' in p.lower()])
        # 必須の依存にはしない（外したい人が外せる）
        self.assertNotIn('extensionDependencies', self.manifest())

    def test_an_empty_sidebar_offers_a_new_project(self):
        welcome = self.manifest()['contributes']['viewsWelcome']
        self.assertTrue(any('octavo.init' in json.dumps(w) or w['contents'].startswith('%')
                            for w in welcome))
        nls = json.loads((self.EXT / 'package.nls.json').read_text(encoding='utf-8'))
        self.assertIn('command:octavo.init', nls['view.project.welcome'])
        for w in welcome:
            key = w['contents'].strip('%')
            self.assertIn(key, nls)
            self.assertIn(key, json.loads((self.EXT / 'package.nls.ja.json')
                                          .read_text(encoding='utf-8')))
        self.assertIn('return [];', (self.EXT / 'src/sidebar.ts').read_text(encoding='utf-8'))

    def test_every_id_the_form_script_uses_is_in_the_page(self):
        js = (self.EXT / 'media/project.js').read_text(encoding='utf-8')
        ts = (self.EXT / 'src/projectForm.ts').read_text(encoding='utf-8')
        for i in set(re.findall(r"\$\('([A-Za-z-]+)'\)", js)):
            if i.endswith('-'):
                continue
            self.assertRegex(ts, r'id="%s"' % re.escape(i), i)
        for p in ('analysis', 'paper', 'slides', 'lecture'):
            for pre in ('use-', 'name-', 'part-'):
                self.assertIn(f'id="{pre}${{id}}"', ts)
            self.assertIn(f"part('{p}'", ts)

    def test_the_form_builds_a_command_the_cli_accepts(self):
        """CLI accepts the init flags built by the project creation form."""
        if not shutil.which('cargo'):
            self.skipTest('cargo is required')
        d = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = dict(os.environ, OCTAVO_LANG='en', OCTAVO_FONTS_FETCH='off',
                   XDG_CONFIG_HOME=str(d / '.xdg'))
        r = subprocess.run([str(rust_octavo()), 'init', str(d / 'x'), '--lang', 'en', '--with',
                            'analysis=model,paper,slides=talk', '--engine', 'python', '--example'],
                           cwd=d, capture_output=True, text=True, encoding='utf-8', env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((d / 'x/analysis/model.qmd').is_file())
        self.assertTrue((d / 'x/analysis/octavo_helper.py').is_file())
        self.assertTrue((d / 'x/docs/talk/talk.md').is_file())
        ts = (self.EXT / 'src/projectForm.ts').read_text(encoding='utf-8')
        for flag in ("'--lang'", "'--with'", "'--engine'", "'--example'"):
            self.assertIn(flag, ts)

    def test_every_id_the_preview_script_uses_is_in_its_page(self):
        js = (self.EXT / 'media/preview.js').read_text(encoding='utf-8')
        ts = (self.EXT / 'src/preview.ts').read_text(encoding='utf-8')
        for i in set(re.findall(r"getElementById\('([A-Za-z-]+)'\)", js)):
            self.assertRegex(ts, r'id="%s"' % re.escape(i), i)

    def test_following_the_cursor_and_the_qmd_preview_are_settings_that_can_be_turned_off(self):
        props = self.manifest()['contributes']['configuration']['properties']
        nls = json.loads((self.EXT / 'package.nls.json').read_text(encoding='utf-8'))
        ja = json.loads((self.EXT / 'package.nls.ja.json').read_text(encoding='utf-8'))
        for key in ('octavo.previewFollowCursor', 'octavo.qmdPreview'):
            self.assertIs(props[key]['default'], True)
            name = props[key]['description'].strip('%')
            self.assertIn(name, nls)
            self.assertIn(name, ja)
        # プレビュー側だけを自分でスクロールできる（スクロールそのものは奪わない）: スクロールを
        # 見るのは近くのページを描くためだけで、passive、追従の切り替えはしない
        js = (self.EXT / 'media/preview.js').read_text(encoding='utf-8')
        for m in re.finditer(r"addEventListener\('scroll',(.*?)\}, \{ passive: true \}\);", js, re.S):
            self.assertNotRegex(m.group(1), r'(?i)follow')
        self.assertEqual(js.count("addEventListener('scroll'"),
                         len(re.findall(r"addEventListener\('scroll',.*?\}, \{ passive: true \}\);", js, re.S)))
        # .qmd を保存で組み直すのは設定がオンのときだけで、判断は CLI に任せる
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIs(props['octavo.qmdPreviewOnSave']['default'], False)
        self.assertIn("get<boolean>('qmdPreviewOnSave', false)", q)
        self.assertIn('renderProse(', q)
        self.assertNotIn('quarto render', q)

    def test_the_qmd_view_steps_aside_for_quarto_preview(self):
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        self.assertIn('quarto\\.previewView', q)     # その画面の viewType
        self.assertIn('quartoPreviewShown()', q)
        # ターミナルは見ない: 画面が見えないまま残ると、どちらのプレビューも見られなくなる
        self.assertNotIn('vscode.window.terminals', q)
        self.assertNotIn('onDidOpenTerminal', q)

    def test_the_qmd_view_can_always_be_brought_back(self):
        """手で閉じたあとも、タイトルバーのボタンで出せる。HTML がなければ案内を出す
        （何も出さずに終わる経路を作らない）。"""
        manifest = self.manifest()
        self.assertIn('octavo.showQmdHtml',
                      [c['command'] for c in manifest['contributes']['commands']])
        self.assertIn('octavo.showQmdHtml',
                      [m['command'] for m in manifest['contributes']['menus']['editor/title']])
        ext = (self.EXT / 'src/extension.ts').read_text(encoding='utf-8')
        self.assertIn("registerCommand('octavo.showQmdHtml'", ext)
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        show = q[q.index('private async show('):q.index('private disposing')]
        self.assertIn('this.notRendered(name)', show)
        self.assertNotIn('!this.panel) {\n            return', show)

    def test_the_missing_references_warning_can_be_acted_on(self):
        """ステータスバーの「文献が不足」は、押すと対処の一覧が出る（押してもビルドが走るだけに戻さない）。
        文献がそろっているときの押した動きはビルドのまま。"""
        ext = (self.EXT / 'src/extension.ts').read_text(encoding='utf-8')
        update = ext[ext.index('const updateStatusBar'):ext.index('context.subscriptions.push(\n        output')]
        self.assertIn("statusBar.command = 'octavo.build'", update)
        warn = update[update.index('report.missing.length > 0'):update.index('} else {')]
        self.assertIn("statusBar.command = 'octavo.fixMissingReferences'", warn)
        self.assertIn("registerCommand('octavo.fixMissingReferences'", ext)
        self.assertIn('octavo.fixMissingReferences',
                      [c['command'] for c in self.manifest()['contributes']['commands']])
        cit = (self.EXT / 'src/citations.ts').read_text(encoding='utf-8')
        fix = cit[cit.index('export async function fixMissingReferences'):cit.index('export async function insertCitationCommand')]
        for action in ("'octavo.bibPull'", "'octavo.bibTidy'", 'goToCitation('):
            self.assertIn(action, fix)

    def test_the_qmd_view_handles_page_links_vscode_does_not(self):
        """VS Code は href と a.hash が同じリンクだけをページ内リンクとして扱う。日本語の id では
        a.hash がパーセントエンコードされて一致しないので、ページのスクリプトが受ける。
        VS Code の処理は window で動くので、document で止めれば二重にならない。"""
        q = (self.EXT / 'src/qmdPreview.ts').read_text(encoding='utf-8')
        page = q[q.index('const PAGE_SCRIPT'):q.index('export function withPreviewScript')]
        self.assertIn("document.addEventListener('click'", page)
        self.assertIn('h===a.hash', page)
        self.assertIn('decodeURIComponent', page)
        self.assertIn('e.stopPropagation()', page)

    def test_venv_activation_is_only_turned_off_for_r_projects_and_never_over_the_user(self):
        v = (self.EXT / 'src/venvActivation.ts').read_text(encoding='utf-8')
        for must in ("'.venv'", "'octavo.R'", 'ConfigurationTarget.WorkspaceFolder',
                     'globalValue', 'workspaceFolderValue', "vscode.l10n.t('Undo')"):
            self.assertIn(must, v)

    def test_adding_a_python_analysis_passes_the_engine_and_runs_the_env(self):
        ts = (self.EXT / 'src/scaffold.ts').read_text(encoding='utf-8')
        self.assertIn("flags.push('--engine', 'python')", ts)
        self.assertIn('report.env_needed', ts)
