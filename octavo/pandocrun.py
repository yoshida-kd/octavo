# -*- coding: utf-8 -*-
"""pandoc の呼び出しと版の判定。

pandoc の版によって使える機能が違うので、**呼ぶ前に判定して、駄目なら
理由をはっきり言って止める**。黙って劣化した出力を出さない。

    2.8  以上  --shift-heading-level-by
    2.11 以上  --citeproc（内蔵。それ以前は別体の pandoc-citeproc が要る）
    3.1  以上  -t typst
"""
from __future__ import annotations

import functools
import re
import shutil
import subprocess
import sys
from pathlib import Path
from .i18n import t


class PandocError(RuntimeError):
    pass


class PandocNeeded(PandocError):
    """pandoc が無い・古い（入れれば直る）。`build --json` の needs に出し、拡張機能が入れるかを聞く。"""


# The pandoc version `octavo cite-format` reproduces (used to build citation args when pandoc is absent).
RUST_CITESTEP_VERSION = (3, 11)


def _not_found() -> PandocError:
    return PandocNeeded(t('pandoc not found.') + '\n'
                       '  Ubuntu/WSL: sudo apt install pandoc\n'
                       '  macOS: brew install pandoc\n'
                       '  Windows: winget install JohnMacFarlane.Pandoc\n  '
                       + t('For a newer one, take the .deb from '
                           'https://github.com/jgm/pandoc/releases '
                           "(apt's is often old)"))


def _vtuple(s: str) -> tuple:
    return tuple(int(x) for x in re.findall(r'\d+', s)[:4])


@functools.lru_cache(maxsize=1)
def version() -> tuple:
    exe = shutil.which('pandoc')
    if not exe:
        raise _not_found()
    out = subprocess.run([exe, '-v'], capture_output=True, text=True,
                         encoding='utf-8', errors='replace').stdout
    return _vtuple(out.split('\n')[0].split()[1])


def version_str() -> str:
    return '.'.join(map(str, version()))


def at_least(*want: int) -> bool:
    try:
        return version() >= tuple(want)
    except PandocError:
        return False


def require(*want: int, why: str = '') -> None:
    if not at_least(*want):
        need = '.'.join(map(str, want))
        raise PandocNeeded(t('pandoc {need} or newer is required (this is {got})',
                            need=need, got=version_str())
                          + (f' — {why}' if why else '') + '\n  '
                          + t('take a newer .deb from '
                              'https://github.com/jgm/pandoc/releases'))


@functools.lru_cache(maxsize=None)
def writer_extensions(fmt: str) -> frozenset:
    """書き出し形式が知っている拡張の名前（有効・無効を問わない）。"""
    exe = shutil.which('pandoc')
    if not exe:
        return frozenset()
    out = subprocess.run([exe, f'--list-extensions={fmt}'], capture_output=True,
                         text=True, encoding='utf-8', errors='replace').stdout
    return frozenset(l[1:] for l in out.split() if l[:1] in '+-')


def input_format(east_asian: bool, extras: tuple = ()) -> str:
    """読み込み側の markdown 方言。"""
    ext = ['raw_attribute'] + list(extras)
    if east_asian:
        ext.append('east_asian_line_breaks')
    return 'markdown+' + '+'.join(dict.fromkeys(ext))


# 意図して出している警告。日本語の文書の LaTeX で babel の行が壊れないよう、テンプレートの
# lang 変数だけを空にしている（-V lang=）ので、pandoc は毎回これを言う。害はない
EXPECTED_WARNINGS = re.compile(r"\[WARNING\] Invalid 'lang' value ''\.\n\s*Use an IETF language tag[^\n]*\n?")


def _show_warnings(stderr: str) -> None:
    rest = EXPECTED_WARNINGS.sub('', stderr or '')
    for line in rest.strip().split('\n') if rest.strip() else ():
        print(f'  pandoc: {line}', file=sys.stderr)


def run(md: str, args: list, cwd: Path | None = None,
        quiet: bool = False) -> str:
    """pandoc を実行して標準出力を返す。失敗したら PandocError。"""
    cmd = ['pandoc'] + [str(a) for a in args]
    try:
        r = subprocess.run(cmd, input=md, capture_output=True, text=True,
                           encoding='utf-8', cwd=str(cwd) if cwd else None)
    except FileNotFoundError:
        raise _not_found() from None
    if r.returncode != 0:
        raise PandocError(t('pandoc failed:') + '\n  ' + ' '.join(cmd)
                          + '\n' + r.stderr)
    if not quiet:
        _show_warnings(r.stderr)
    return r.stdout


def run_to_file(md: str, args: list, out: Path, cwd: Path | None = None,
                quiet: bool = False) -> None:
    """バイナリ出力（docx など）向け。pandoc に直接ファイルを書かせる。"""
    out.parent.mkdir(parents=True, exist_ok=True)
    cmd = ['pandoc'] + [str(a) for a in args] + ['-o', str(out)]
    try:
        r = subprocess.run(cmd, input=md, capture_output=True, text=True,
                           encoding='utf-8', cwd=str(cwd) if cwd else None)
    except FileNotFoundError:
        raise _not_found() from None
    if r.returncode != 0:
        raise PandocError(t('pandoc failed:') + '\n  ' + ' '.join(cmd)
                          + '\n' + r.stderr)
    if not quiet:
        _show_warnings(r.stderr)


def citeproc_args(bib: Path, csl: Path | None, locale: str | None,
                  ref_title: str | None, link_citations: bool = True,
                  suppress_bibliography: bool = False,
                  lua_filter: Path | None = None, cache=None,
                  rust_cite: bool = False, plain: Path | None = None) -> list:
    """--citeproc 一式。CSL に一本化しているので全バックエンドが同じものを使う。

    suppress_bibliography=True は「引用は組むが、末尾の書誌一覧は出さない」。
    要旨だけを別ファイルに書き出すときと、スライドで使う。
    lua_filter を渡すと --citeproc の代わりにそれを使う（中で pandoc.utils.citeproc を
    呼ぶフィルター。日本語の文書の文献を言語ごとに組む）。pandoc 2.19.1 より前には
    その関数がないので、そのときは --citeproc に戻す。
    cache を渡すと、引用の処理の結果を使い回す（templates/citations/citecache.lua）。
    rust_cite=True のとき、pandoc がなくても Rust の cite-format（pandoc 3.11 相当）向けの
    引数を組む。plain（citations/citeproc.lua）を渡すと、フィルターの無いときも --citeproc の
    代わりにそれを使う（名の略し方 octavo-hyphen-initials などはフィルターの中で効く）。
    """
    if rust_cite and not at_least(3, 1):
        ver = RUST_CITESTEP_VERSION
    else:
        require(2, 11, why=t('needed for CSL citation processing (--citeproc)'))
        ver = version()
    has_lua_citeproc = ver >= (2, 19, 1)
    lua_filter = lua_filter or plain
    if cache and has_lua_citeproc:
        # cache = (結果を置くファイル, citecache.lua, citeproc.lua, 鍵に足すもの)。引用の処理の
        # 前後に citecache.lua を置き、前と同じ引用なら前の結果を使う
        path, around, plain, salt = cache
        args = ['--lua-filter', str(around), '--lua-filter', str(lua_filter or plain),
                '--lua-filter', str(around), '--bibliography', str(bib),
                '-M', f'octavo-cite-cache={path}', '-M', f'octavo-cite-salt={salt}']
    elif lua_filter and has_lua_citeproc:
        args = ['--lua-filter', str(lua_filter), '--bibliography', str(bib)]
    else:
        args = ['--citeproc', '--bibliography', str(bib)]
    if csl:
        args += ['--csl', str(csl)]
    if locale:
        args += ['-M', f'lang={locale}']
    if ref_title and not suppress_bibliography:
        args += ['-M', f'reference-section-title={ref_title}']
    if link_citations:
        args += ['-M', 'link-citations=true']
    if suppress_bibliography:
        args += ['-M', 'suppress-bibliography=true']
    return args
