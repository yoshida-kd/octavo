# -*- coding: utf-8 -*-
"""環境の診断。「何が足りなくて、どの形式が出せないか」をはっきり言う。

    octavo doctor
    octavo doctor --verbose

    octavo doctor --json      （VS Code の拡張機能が「準備が要るか」を決めるのに読む）

入れるのは setup.sh（`octavo setup`、拡張機能の「セットアップ」）の役目。ここは
「入っているか」を見るだけで、勝手に入れない。
"""
from __future__ import annotations

import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

from . import __version__
from . import csl as cslmod
from . import paths
from . import pandocrun
from .i18n import language, t

OK, WARN, NG = '  ok  ', ' note ', ' none '


# VS Code の R 拡張機能のための languageserver（利用者のライブラリにあるか、その場所）。
# renv の外で（ホームで）R を起こして調べる。--json の r_editor が拡張機能に渡す。
R_EDITOR: dict = {}
# renv の中と同じに、R 本体のライブラリと利用者のライブラリだけで読めるかを見る
# knitr・rmarkdown（Quarto が R の .qmd を組むのに要る）は、ふだんの見え方で読めるか
R_EDITOR_CHECK = ('k <- all(vapply(c("knitr", "rmarkdown"), requireNamespace, logical(1), quietly = TRUE)); '
                  'lib <- path.expand(Sys.getenv("R_LIBS_USER")); .libPaths(lib, include.site = FALSE); '
                  'cat(k, normalizePath(lib, winslash = "/", mustWork = FALSE), '
                  'requireNamespace("languageserver", quietly = TRUE), sep = "\\n")')


def r_editor_state() -> tuple:
    try:
        r = subprocess.run(['Rscript', '-e', R_EDITOR_CHECK], capture_output=True, text=True,
                           timeout=30, encoding='utf-8', errors='replace', cwd=str(Path.home()))
        lines = [ln.strip() for ln in (r.stdout or '').splitlines() if ln.strip()]
    except (OSError, subprocess.TimeoutExpired):
        lines = []
    R_EDITOR.clear()
    if len(lines) >= 3:
        R_EDITOR.update(knitr=lines[-3] == 'TRUE', library=lines[-2],
                        languageserver=lines[-1] == 'TRUE')
    has = R_EDITOR.get('languageserver', False)
    return (has, t('installed (for VS Code\'s R extension)') if has
            else t('not installed (VS Code\'s R extension asks for it): {cmd}',
                   cmd='octavo setup --r-editor'))


# Linux で R が CRAN のどこから取るか。本家（cloud.r-project.org など）はソースしか配らず、
# quanteda や igraph のようにコンパイルが要るパッケージは、コンパイラや開発用のライブラリのない
# 素の Ubuntu / WSL で入らない。Posit Package Manager はビルド済みを配る。
# ホームで、--vanilla なしで調べる（Rprofile.site と ~/.Rprofile が書いた設定を見る）。
R_REPOS_CHECK = ('r <- getOption("repos"); '
                 'cat("OCTAVO-REPOS:", if (is.null(r) || is.na(r["CRAN"])) "@CRAN@" else unname(r["CRAN"]), "\\n")')
PPM_URL = 'https://packagemanager.posit.co/cran/latest'
PPM_HOSTS = ('packagemanager.posit.co', 'p3m.dev', 'r-universe.dev')

# ソースしか取れない取得先を見つけたとき、その URL（report() が直し方を出す）
LAST_R_REPOS: list = []


def r_repos_state() -> tuple:
    """(良いか, 説明)。Linux の R の CRAN の取得先が、ビルド済みを配るところか。"""
    LAST_R_REPOS.clear()
    try:
        r = subprocess.run(['Rscript', '-e', R_REPOS_CHECK], capture_output=True, text=True,
                           timeout=30, encoding='utf-8', errors='replace', cwd=str(Path.home()))
        m = re.search(r'OCTAVO-REPOS:\s*(\S+)', r.stdout or '')
    except (OSError, subprocess.TimeoutExpired):
        m = None
    url = m.group(1) if m else '@CRAN@'
    if url == '@CRAN@':
        return True, t('not set (Octavo takes ready-made packages from Posit Package Manager)')
    if any(h in url for h in PPM_HOSTS):
        return True, t('Posit Package Manager (ready-made Linux packages)')
    LAST_R_REPOS.append(url)
    return False, t('{url}: every package is compiled from source here (slow, needs build tools)',
                    url=url)


def r_syslibs_state() -> tuple:
    """(良いか, 説明)。Linux で、R のパッケージが読み込むシステムのライブラリがあるか。

    Posit Package Manager のビルド済みパッケージ（igraph など）は、入れるときには
    何も言わず、読み込むときに初めて失敗する。だから ldconfig で先に見る。
    ldconfig が使えなければ、わからないので良いことにする。
    """
    from .analysis import R_SYSLIBS
    LAST_R_SYSLIBS.clear()
    exe = shutil.which('ldconfig') or next(
        (p for p in ('/sbin/ldconfig', '/usr/sbin/ldconfig') if Path(p).exists()), None)
    if not exe:
        return True, t('could not check (no ldconfig)')
    code, out = _run([exe, '-p'])
    if code != 0:
        return True, t('could not check (no ldconfig)')
    have = {ln.strip().split(' ', 1)[0] for ln in out.splitlines()}
    for head, apt, who in R_SYSLIBS:
        if not any(h.startswith(head) for h in have):
            LAST_R_SYSLIBS.append((head, apt, who))
    if not LAST_R_SYSLIBS:
        return True, t('present')
    return False, t('{libs} not found: {pkgs} would install but not load',
                    libs=', '.join(h[:-len('.so')] for h, _, _ in LAST_R_SYSLIBS),
                    pkgs=', '.join(w for _, _, w in LAST_R_SYSLIBS))


# 足りないシステムのライブラリ（report() が apt の行を出す）
LAST_R_SYSLIBS: list = []


def _run(cmd, timeout=20) -> tuple:
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout,
                           encoding='utf-8', errors='replace')
        return r.returncode, (r.stdout or '') + (r.stderr or '')
    except (OSError, subprocess.TimeoutExpired) as e:
        return 1, str(e)


# R を上げると、前の R 向けにビルドしたパッケージが残る（apt の r-cran-* や
# /usr/local/lib/R/site-library）。コンパイルした部分を持つものは読めなくなることがある
# （rlang が R 4.5 で消えた関数を呼んで落ち、それを使う rmarkdown も使えなくなった）。
# **版が違うだけでは言わない**: CRAN の apt が配る最新版も1つ前の R でビルドされていて、
# それは読める。入れ直しても消えない注意は無視されるようになるので、版の違う
# コンパイル済みのものを実際に読み込んでみて、読めなかったものだけを数える。
# ライブラリごとに「数・どの R 向けか・書き込めるか」をタブ区切りで出す。
# --vanilla で実行するので、renv のプロジェクトの中でも R 本体のライブラリを見る。
# setup.sh にも同じものがある（R_STALE）。
R_STALE = r"""
v <- paste(R.version$major, sub("[.].*", "", R.version$minor), sep = ".")
ip <- installed.packages(fields = "NeedsCompilation")
b <- sub("^R ([0-9]+[.][0-9]+).*", "\\1", ip[, "Built"])
hit <- b != v & ip[, "NeedsCompilation"] %in% "yes"
hit[hit] <- !vapply(ip[hit, "Package"], function(p) isTRUE(tryCatch(
  suppressMessages(suppressWarnings(!is.null(loadNamespace(p)))),
  error = function(e) FALSE)), logical(1))
old <- ip[hit, , drop = FALSE]
for (lib in unique(old[, "LibPath"])) {
  s <- old[, "LibPath"] == lib
  cat(lib, sum(s), paste(sort(unique(b[hit][s])), collapse = ","),
      file.access(lib, 2) == 0, sep = "\t")
  cat("\n")
}
"""

# collect() が見つけたもの。report() が直し方を出すのに使う
LAST_R_STALE: list = []


def stale_r_libraries() -> list:
    """[(ライブラリ, 数, 'どの R 向けか', 書き込めるか)]。R がなければ空。"""
    if not shutil.which('Rscript'):
        return []
    _, out = _run(['Rscript', '--vanilla', '-e', R_STALE], timeout=60)
    rows = []
    for line in out.splitlines():
        parts = line.split('\t')
        if len(parts) == 4 and parts[1].isdigit():
            rows.append((parts[0], int(parts[1]), parts[2], parts[3] == 'TRUE'))
    return rows


def rebuild_command(lib: str, writable: bool) -> str:
    """古い R 向けのパッケージを入れ直すコマンド。"""
    if lib.startswith('/usr/lib/R/') and not is_macos() and not is_windows():
        return 'sudo apt upgrade'          # apt の r-cran-*（CRAN の apt リポジトリが新しい版を持つ）
    cmd = f'Rscript -e "update.packages(lib.loc=\'{lib}\', checkBuilt=TRUE, ask=FALSE)"'
    return cmd if writable or is_windows() else 'sudo ' + cmd


def _first_line(s: str) -> str:
    return (s.strip().split('\n') or [''])[0][:70]


def _kpsewhich(name: str) -> bool:
    if not shutil.which('kpsewhich'):
        return False
    code, out = _run(['kpsewhich', name])
    return code == 0 and out.strip() != ''


def is_wsl() -> bool:
    return 'microsoft' in platform.uname().release.lower()


def is_macos() -> bool:
    return platform.system() == 'Darwin'


def is_windows() -> bool:
    return platform.system() == 'Windows'


def hint(key: str):
    """入れ方の案内。macOS では Homebrew、Windows では winget の書き方（なければ共通のもの）。"""
    if is_macos() and key in HINTS_MACOS:
        return HINTS_MACOS[key]
    if is_windows() and key in HINTS_WINDOWS:
        return HINTS_WINDOWS[key]
    return HINTS.get(key)


def collect() -> dict:
    """調べた結果を素の辞書で返す（表示は report() 側）。"""
    f: dict = {}

    f['python'] = (sys.version_info >= (3, 9), platform.python_version())

    exe = shutil.which('pandoc')
    if exe:
        v = pandocrun.version_str()
        f['pandoc'] = (pandocrun.at_least(2, 8), f'{v}  ({exe})')
        f['pandoc_citeproc'] = (pandocrun.at_least(2, 11),
                                t('CSL citations (--citeproc built in)'))
        f['pandoc_typst'] = (pandocrun.at_least(3, 1), t('Typst output (-t typst)'))
    else:
        f['pandoc'] = (False, t('not found'))
        f['pandoc_citeproc'] = f['pandoc_typst'] = (False, '—')

    for name, label in (('lualatex', 'LuaLaTeX'), ('latexmk', 'latexmk'),
                        ('typst', 'Typst'), ('biber', t('biber (not needed with CSL)')),
                        ('fc-list', 'fontconfig'), ('git', 'git')):
        p = shutil.which(name)
        detail = p or t('not found')
        if p and name == 'typst':
            _, out = _run(['typst', '--version'])
            detail = f'{_first_line(out)}  ({p})'
            m = re.search(r'typst (\d+)\.(\d+)', out)
            tv = (int(m.group(1)), int(m.group(2))) if m else (0, 0)
            # 図を PDF のまま埋め込めるのは 0.14 から（スライドの block の高さ 1fr は 0.12 から）
            f['typst_0_14'] = (tv >= (0, 14), _first_line(out))
        if p and name == 'lualatex':
            _, out = _run(['lualatex', '--version'])
            detail = f'{_first_line(out)}  ({p})'
        f[name] = (bool(p), detail)

    # The Rust octavo (inside the wheel / the extension): Typst, Markdown->Typst, and CSL
    # citations for Typst are built in, so Typst builds need neither typst nor pandoc
    from . import mdconvert, prepare
    rust = prepare.binary()
    if rust:
        _, out = _run([rust, '--version'])
        f['rust'] = (True, f'{_first_line(out)}  ({rust})')
        if not f['typst'][0]:
            f['typst'] = (True, t('Typst {version}, built into the Rust octavo',
                                  version=TYPST_IN_RUST))
            f['typst_0_14'] = (True, TYPST_IN_RUST)
    else:
        f['rust'] = (False, t('not found (Octavo works without it, more slowly)'))
    if mdconvert.binary() and not f['pandoc_typst'][0]:
        f['pandoc_typst'] = (True, t('built into the Rust octavo'))
    if mdconvert.cite_binary():
        f['rust_cite'] = (True, t('built into the Rust octavo'))

    # 分析（Quarto + R）。なくても変換はできるので「不足」ではなく「注意」。
    exe = shutil.which('quarto')
    if exe:
        _, out = _run([exe, '--version'])
        f['quarto'] = (True, f'{_first_line(out)}  ({exe})')
    else:
        f['quarto'] = (False, t('not found (only needed to run a .qmd)'))
    exe = shutil.which('Rscript')
    if exe:
        _, out = _run(['Rscript', '--version'])
        f['R'] = (True, f'{_first_line(out)}  ({exe})')
        # renv は「分析の環境はプロジェクトごとに」の前提なのに R に付いてこない。
        # setup.sh と octavo env が入れる。なければここで言う。
        _, out = _run(['Rscript', '-e',
                       'cat(requireNamespace("renv", quietly = TRUE))'])
        has = out.strip().endswith('TRUE')
        f['renv'] = (has, t('installed') if has else t('not installed'))
        f['languageserver'] = r_editor_state()
        # プロジェクトの renv の外で Quarto が R を組むのに要る（renv の中は octavo env が入れる）
        k = R_EDITOR.get('knitr', False)
        f['r_quarto'] = (k, t('installed') if k else t(
            'not installed (Quarto needs them to run an R .qmd outside a project): {cmd}',
            cmd='octavo setup --r-editor'))
        if sys.platform.startswith('linux'):
            f['r_repos'] = r_repos_state()
        # apt で入れるシステムのライブラリは Linux だけ。OS は doctor 自身の判定で見る
        # （macOS・Windows では調べず、apt の行も出さない）
        if not is_macos() and not is_windows():
            f['r_syslibs'] = r_syslibs_state()
        else:
            LAST_R_SYSLIBS.clear()
        stale = stale_r_libraries()
        LAST_R_STALE[:] = stale
        n = sum(r[1] for r in stale)
        f['r_packages'] = (not stale, t('all load') if not stale else t(
            '{n} {n|package|packages} built for an older R ({versions}) {n|does|do} not load',
            n=n,
            versions=', '.join(sorted({v for r in stale for v in r[2].split(',')}))))
    else:
        f['R'] = (False, t('not found (only needed if the .qmd is R)'))
        f['renv'] = (False, t('not installed'))
        R_EDITOR.clear()
    # uv はプロジェクトの .venv を作る（octavo env）
    exe = shutil.which('uv')
    if exe:
        _, out = _run(['uv', '--version'])
        f['uv'] = (True, f'{_first_line(out)}  ({exe})')
    else:
        f['uv'] = (False, t('not found (sets up .venv for a Python .qmd)'))

    # TeX のクラス・パッケージ
    for cls, label in (('ltjsarticle.cls', t('Japanese document class ltjsarticle')),
                       ('luatexja.sty', 'luatexja'),
                       ('beamer.cls', 'Beamer'),
                       ('beamerthememetropolis.sty', t('Beamer theme metropolis')),
                       ('haranoaji.sty', t('Harano Aji fonts (for LaTeX)'))):
        # 原ノ味は .sty を持たない（TeX Live 2023 で確かめた）。フォントのファイルで見る。
        # 名前（tex:haranoaji.sty）は、ほかが読むので変えない
        look = 'HaranoAjiMincho-Regular.otf' if cls == 'haranoaji.sty' else cls
        f['tex:' + cls] = (_kpsewhich(look), label)

    # 日本語フォント（LaTeX 用）。macOS と Windows には fontconfig がないが、LuaLaTeX は
    # fc-list を使わずにフォントを探すので、ないことを問題として出さない。
    if is_macos() and not shutil.which('fc-list'):
        f['cjkfonts'] = (True, t('macOS: LuaLaTeX finds the system fonts itself'))
    elif is_windows() and not shutil.which('fc-list'):
        f['cjkfonts'] = (True, t('Windows: LuaLaTeX finds the system fonts itself'))
    elif shutil.which('fc-list'):
        _, out = _run(['fc-list', ':lang=ja', 'family'])
        fams = sorted({l.split(',')[0].strip() for l in out.strip().split('\n') if l.strip()})
        f['cjkfonts'] = (bool(fams), t('{n} {n|family|families}', n=len(fams))
                         + (('  ' + t('e.g.') + f' {", ".join(fams[:4])}')
                                                            if fams else ''))
    else:
        f['cjkfonts'] = (False, t('no fc-list, so this cannot be checked'))

    if shutil.which('typst') or rust:
        _, out = _run(['typst', 'fonts'] if shutil.which('typst') else [rust, 'typst-fonts'])
        cjk = [l for l in out.split('\n')
               if any(k in l for k in ('CJK', 'Noto Sans JP', 'Noto Serif JP',
                                       'IPA', 'Hiragino', 'Yu ', 'Harano'))]
        f['typst_cjk'] = (bool(cjk), (t('{n} found', n=len(cjk)) + '  '
                                      + t('e.g.') + f' {cjk[0].strip()}'
                                      if cjk else t('Typst can see no CJK font')))
        # 既定の書体（typst.FONTS）が見えるか。なくても Noto に落ちて組めるので
        # 「注意」止まり。何が足りないかと、入れ方を出す。
        from .backends.typst import FONTS
        families = {l.strip() for l in out.split('\n')}
        wanted = sorted({latin for latin, _ in FONTS.values()}
                        | {cjk_fonts[0] for _, cjk_fonts in FONTS.values()})
        lack = [w for w in wanted if w not in families]
        f['typst_default_fonts'] = (
            not lack,
            t('all there: {names}', names=', '.join(wanted)) if not lack
            else t('missing: {names} (a fallback font is used instead)',
                   names=', '.join(lack)))
    else:
        f['typst_cjk'] = (False, t('no typst, so this cannot be checked'))

    cached = cslmod.cached()
    # 表示の言語。ロケットが英語の機械で日本語のまま使いたい人が
    # OCTAVO_LANG に気づけるように、毎回ここに出す。
    import os as _os
    src = ('OCTAVO_LANG' if _os.environ.get('OCTAVO_LANG') else
           next((v for v in ('LC_ALL', 'LC_MESSAGES', 'LANG')
                 if _os.environ.get(v)), None))
    f['lang'] = (True, f'{language()}  ({src or t("no locale set")})'
                 + ('' if language() == 'ja'
                    else '  ' + t('— set OCTAVO_LANG=ja for Japanese')))

    f['csl'] = (True, t('{n} cached', n=len(cached))
                      + (f'  ({", ".join(p.stem for p in cached[:5])})' if cached else
                         '  ' + t('— fetch one with e.g. octavo csl get apa')))
    f['wsl'] = (True, 'WSL' if is_wsl() else
                ('macOS ' + platform.mac_ver()[0]).rstrip() if is_macos()
                else f'Windows {platform.release()}' if is_windows()
                else platform.system())
    return f


# 形式ごとに「これがないと（ふだんの使い方では）出せない」もの。
# pandoc_citeproc はどの形式でも要る（引用を CSL で解決するため）。
# 引用を使わない下書きなら octavo build --no-citations で回避できる。
NEEDS = {
    'typst':    ['pandoc_typst', 'pandoc_citeproc', 'typst', 'typst_0_14', 'typst_cjk'],
    'typst-slides': ['pandoc_typst', 'pandoc_citeproc', 'typst', 'typst_0_14', 'typst_cjk'],
    'typst-slides-handout': ['pandoc_typst', 'pandoc_citeproc', 'typst', 'typst_0_14', 'typst_cjk'],
    'typst-notes': ['pandoc_typst', 'pandoc_citeproc', 'typst', 'typst_0_14', 'typst_cjk'],
    'typst-poster': ['pandoc_typst', 'pandoc_citeproc', 'typst', 'typst_0_14', 'typst_cjk'],
    'docx':     ['pandoc', 'pandoc_citeproc'],
    'latex':    ['pandoc', 'pandoc_citeproc', 'lualatex', 'tex:ltjsarticle.cls'],
    'beamer':   ['pandoc', 'pandoc_citeproc', 'lualatex', 'tex:beamer.cls'],
}

# TeX は任意（setup.sh --with-tex で足す）。これらの形式が出せないことは
# 「不足」ではなく「注意」にとどめ、doctor の終了コードにも数えない。
TEX_TARGETS = ('latex', 'beamer')
# pandoc だけが要る形式。Rust の octavo があれば Typst の形式に pandoc は要らないので、pandoc も
# TeX と同じく任意（拡張機能は Word を組もうとしたときに入れるかを聞く: octavo tool-get pandoc）
PANDOC_TARGETS = ('docx',)
TEX_TOOLS = ('lualatex', 'latexmk', 'biber', 'cjkfonts')

# 「足りない」一覧に出すときの短い名前
NEED_LABELS = {
    'pandoc': 'pandoc',
    'pandoc_citeproc': 'pandoc 2.11+ (CSL citations)',
    'pandoc_typst': 'pandoc 3.1+ (Typst output)',
    'lualatex': 'LuaLaTeX',
    'typst': 'typst',
    'typst_0_14': 'Typst 0.14 or newer',
    'typst_cjk': 'a CJK font for Typst',
    'cjkfonts': 'CJK fonts',
    'tex:ltjsarticle.cls': 'ltjsarticle (texlive-lang-japanese)',
    'tex:beamer.cls': 'beamer',
    'tex:luatexja.sty': 'luatexja',
}

# 分析に使う道具。なくても変換はできるので「注意」止まり
ANALYSIS_TOOLS = ('quarto', 'R', 'renv', 'r_syslibs', 'uv')

# 調べるのが一部の OS だけのもの。調べていなければ（その OS でなければ）良いことにする
CHECKED_ON_SOME = ('r_syslibs',)


def _ok(f: dict, k: str) -> bool:
    return bool(f.get(k, (k in CHECKED_ON_SOME, ''))[0])


def _optional_pandoc(f: dict) -> bool:
    """Typst の形式が pandoc なしで組めるなら、pandoc は Word / LaTeX のためだけの任意の道具。"""
    return not _lacks('typst', f)


def _lacks(target: str, f: dict) -> list:
    lack = [n for n in NEEDS[target] if not f.get(n, (False, ''))[0]]
    if target.startswith('typst') and f.get('rust_cite', (False, ''))[0]:
        lack = [n for n in lack if n != 'pandoc_citeproc']
    return lack

# 道具を入れるコマンド（clone でも pip / uv で入れても使える）
SETUP_CMD = 'octavo setup'

# なくても組める（代わりが使われる）ので「不足」ではなく「注意」で出すもの
SOFT_TOOLS = ('typst_default_fonts', 'languageserver', 'r_quarto', 'rust')

# The Typst built into the Rust octavo (rust/Cargo.toml's `typst = "=…"`; a test compares)
TYPST_IN_RUST = '0.15.1'

HINTS = {
    'pandoc': 'sudo apt install pandoc (if it is old, take the .deb from GitHub)',
    'typst_default_fonts': 'sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter (then fc-cache -f)',
    'pandoc_citeproc': 'upgrade to pandoc 2.11 or newer (CSL citations need it)',
    'pandoc_typst': 'upgrade to pandoc 3.1 or newer',
    'lualatex': 'sudo apt install texlive-luatex texlive-lang-japanese',
    'latexmk': 'sudo apt install latexmk',
    'typst': 'install it from https://github.com/typst/typst/releases (cargo works too)',
    'typst_0_14': 'upgrade Typst (octavo setup installs the version this was tested on)',
    'biber': 'not needed with CSL. Only if you go back to biblatex: sudo apt install biber',
    'tex:ltjsarticle.cls': 'sudo apt install texlive-lang-japanese',
    'tex:luatexja.sty': 'sudo apt install texlive-lang-japanese',
    'tex:beamer.cls': 'sudo apt install texlive-latex-recommended',
    'tex:beamerthememetropolis.sty': 'sudo apt install texlive-latex-extra '
                                     '(or set beamer_theme to default if you '
                                     'do not use it)',
    'tex:haranoaji.sty': 'sudo apt install texlive-lang-japanese',
    'cjkfonts': 'sudo apt install fonts-noto-cjk fonts-noto-cjk-extra',
    'typst_cjk': 'sudo apt install fonts-noto-cjk (then fc-cache -f). For a font '
                 'kept elsewhere, point TYPST_FONT_PATHS at its folder',
    'fc-list': 'sudo apt install fontconfig',
}

# macOS（Homebrew）での入れ方。キーは HINTS と同じで、ここにないものは HINTS を使う。
# 引数付きの brew は setup.sh と同じ名前（casks は font-… / Quarto / mactex-no-gui）。
HINTS_MACOS = {
    'pandoc': 'brew install pandoc',
    'typst_default_fonts': 'brew install --cask font-biz-udgothic font-biz-udmincho font-inter',
    'pandoc_citeproc': 'brew upgrade pandoc',
    'pandoc_typst': 'brew upgrade pandoc',
    'lualatex': 'brew install --cask mactex-no-gui (several GB; open a new terminal afterwards)',
    'latexmk': 'comes with MacTeX: brew install --cask mactex-no-gui',
    'typst': 'brew install typst',
    'typst_0_14': 'brew upgrade typst',
    'biber': 'not needed with CSL. Only if you go back to biblatex: it comes with MacTeX',
    'tex:ltjsarticle.cls': 'comes with MacTeX: brew install --cask mactex-no-gui',
    'tex:luatexja.sty': 'comes with MacTeX: brew install --cask mactex-no-gui',
    'tex:beamer.cls': 'comes with MacTeX: brew install --cask mactex-no-gui',
    'tex:beamerthememetropolis.sty': 'comes with MacTeX (or set beamer_theme to default '
                                     'if you do not use it)',
    'tex:haranoaji.sty': 'comes with MacTeX: brew install --cask mactex-no-gui',
    'cjkfonts': 'MacTeX brings the Harano Aji fonts LaTeX uses: brew install --cask mactex-no-gui',
    'fc-list': 'not needed on macOS',
    'typst_cjk': 'brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp. For a '
                 'font kept elsewhere, point TYPST_FONT_PATHS at its folder',
}

# Windows（winget）での入れ方。Windows は Linux・macOS の次の扱いで、TeX は案内だけ。
HINTS_WINDOWS = {
    'pandoc': 'winget install JohnMacFarlane.Pandoc',
    'typst_default_fonts': 'octavo setup installs BIZ UD and Inter for your user '
                           '(Yu Mincho / Yu Gothic are used until then)',
    'pandoc_citeproc': 'winget upgrade JohnMacFarlane.Pandoc',
    'pandoc_typst': 'winget upgrade JohnMacFarlane.Pandoc',
    'lualatex': 'install MiKTeX (winget install MiKTeX.MiKTeX) or TeX Live yourself',
    'latexmk': 'comes with MiKTeX / TeX Live',
    'typst': 'winget install Typst.Typst',
    'typst_0_14': 'winget upgrade Typst.Typst',
    'biber': 'not needed with CSL. Only if you go back to biblatex: it comes with MiKTeX / TeX Live',
    'tex:ltjsarticle.cls': 'comes with TeX Live; in MiKTeX it is installed on first use',
    'tex:luatexja.sty': 'comes with TeX Live; in MiKTeX it is installed on first use',
    'tex:beamer.cls': 'comes with MiKTeX / TeX Live',
    'tex:beamerthememetropolis.sty': 'comes with MiKTeX / TeX Live (or set beamer_theme to '
                                     'default if you do not use it)',
    'tex:haranoaji.sty': 'comes with TeX Live; in MiKTeX it is installed on first use',
    'cjkfonts': 'Windows already has Japanese fonts (Yu Mincho, Yu Gothic)',
    'fc-list': 'not needed on Windows',
    'typst_cjk': 'Windows already has Yu Mincho / Yu Gothic; octavo setup adds BIZ UD. For a '
                 'font kept elsewhere, point TYPST_FONT_PATHS at its folder',
}

LABELS = {
    'python': 'Python',
    'quarto': 'Quarto',
    'R': '  └ R (Rscript)',
    'renv': '      └ renv',
    'languageserver': '      └ languageserver',
    'r_quarto': '      └ knitr, rmarkdown',
    'r_packages': '      └ packages',
    'r_repos': '      └ package source',
    'r_syslibs': '      └ system libraries',
    'uv': '  └ uv (Python)',
    'pandoc': 'pandoc',
    'pandoc_citeproc': '  └ CSL citations',
    'pandoc_typst': '  └ Typst output',
    'lualatex': 'LuaLaTeX',
    'latexmk': 'latexmk',
    'typst': 'Typst',
    'rust': '  └ Rust octavo',
    'biber': 'biber',
    'fc-list': 'fontconfig',
    'git': 'git',
    'cjkfonts': 'CJK fonts',
    'typst_cjk': '  └ visible to Typst',
    'typst_default_fonts': '  └ default typefaces',
    'lang': 'display language',
    'csl': 'CSL cache',
    'wsl': 'how it runs',
}


def report(verbose: bool = False) -> int:
    # 印も訳す（幅は揃えたまま）。モジュールの定数は英語の原文
    OK, WARN, NG = t('  ok  '), t(' note '), t(' none ')
    f = collect()
    head = '== ' + t('Tools') + ' '
    print(head + '=' * max(4, 58 - len(head)))
    for k in ('wsl', 'python', 'pandoc', 'pandoc_citeproc', 'pandoc_typst',
              'typst', 'rust', 'typst_cjk', 'typst_default_fonts', 'csl', 'lang'):
        if k not in f:
            continue
        ok, detail = f[k]
        # 既定の書体がないのは「組めない」ではない（Noto に落ちる）ので注意止まり
        bad = WARN if k in SOFT_TOOLS else NG
        if not ok and k == 'pandoc' and _optional_pandoc(f):
            # Typst の形式は組める。pandoc は Word / LaTeX のときだけ（入れるのは octavo tool-get pandoc）
            bad, detail = WARN, t('not found (only needed for Word and LaTeX: octavo tool-get pandoc)')
        elif not ok and k == 'pandoc_citeproc' and _optional_pandoc(f):
            bad = WARN
        print(f'[{OK if ok else bad}] {t(LABELS.get(k, k)):<22} {detail}')

    head = '\n== ' + t('Analysis (only when you use a .qmd)') + ' '
    print(head + '=' * max(4, 59 - len(head)))
    for k in ('quarto', 'R', 'renv', 'r_quarto', 'languageserver', 'r_packages', 'r_repos',
              'r_syslibs', 'uv'):
        if k not in f:
            continue
        ok, detail = f[k]
        print(f'[{OK if ok else WARN}] {t(LABELS[k]):<22} {detail}')

    head = '\n== ' + t('TeX (only when you use LaTeX / Beamer)') + ' '
    print(head + '=' * max(4, 59 - len(head)))
    for k in TEX_TOOLS:
        ok, detail = f[k]
        print(f'[{OK if ok else WARN}] {t(LABELS.get(k, k)):<22} {detail}')
    for k, (ok, label) in sorted(f.items()):
        if k.startswith('tex:'):
            print(f'[{OK if ok else WARN}] {label}')

    head = '\n== ' + t('Formats you can produce') + ' '
    print(head + '=' * max(4, 59 - len(head)))
    missing_all = []
    tex_missing = False
    for target in NEEDS:
        lack = _lacks(target, f)
        if not lack:
            print(f'[{OK}] {target}')
            continue
        if target in TEX_TARGETS:
            # pandoc の不足は typst / docx の行で出ている
            tex_lack = [n for n in lack if not n.startswith('pandoc')]
            if tex_lack:
                tex_missing = True
                print(f'[{WARN}] {target:<13} ' + t(
                    'install TeX to use this (missing: {what})',
                    what=', '.join(t(NEED_LABELS.get(n, n)) for n in tex_lack)))
            elif _optional_pandoc(f):
                print(f'[{WARN}] {target:<13} ' + t(
                    'install pandoc to use this (missing: {what})',
                    what=', '.join(t(NEED_LABELS.get(n, n)) for n in lack)))
            else:
                missing_all += lack
                print(f'[{NG}] {target:<13} ' + t(
                    'missing: {what}',
                    what=', '.join(t(NEED_LABELS.get(n, n)) for n in lack)))
        elif target in PANDOC_TARGETS and _optional_pandoc(f):
            print(f'[{WARN}] {target:<13} ' + t(
                'install pandoc to use this (missing: {what})',
                what=', '.join(t(NEED_LABELS.get(n, n)) for n in lack)))
        else:
            missing_all += lack
            print(f'[{NG}] {target:<13} ' + t(
                'missing: {what}',
                what=', '.join(t(NEED_LABELS.get(n, n)) for n in lack)))

    shared_settings_report()

    run = SETUP_CMD
    lack = [k for k in ANALYSIS_TOOLS if not _ok(f, k)]
    if lack:
        print('\n  ' + t('For the analysis ({what}): {cmd}',
                         what=', '.join(t(LABELS[k]).strip(' └') for k in lack), cmd=run))
    if LAST_R_STALE:
        # renv のプロジェクトは自分のライブラリを持つので困らない。困るのはその外
        print('\n  ' + t('To rebuild the R packages built for an older R (projects with '
                         'renv are not affected):'))
        for cmd in dict.fromkeys(rebuild_command(lib, w) for lib, _, _, w in LAST_R_STALE):
            print('    ' + cmd)
    if LAST_R_SYSLIBS:
        print('\n  ' + t('For the system libraries R packages load:') + ' '
              + 'sudo apt install ' + ' '.join(dict.fromkeys(a for _, a, _ in LAST_R_SYSLIBS)))
    if LAST_R_REPOS:
        print('\n  ' + t('To take ready-made packages on Linux, put this in ~/.Rprofile '
                         '(renv turns it into the binaries for your Ubuntu):'))
        print(f'    options(repos = c(CRAN = "{PPM_URL}"))')
    if 'typst_default_fonts' in f and not f['typst_default_fonts'][0]:
        print('\n  ' + t('For the default typefaces:') + ' '
              + t(hint('typst_default_fonts')))
    if tex_missing and not is_windows():
        print('\n  ' + t('For LaTeX / Beamer too: {cmd} --with-tex', cmd=run))
    if missing_all:
        head = '\n== ' + t('What to add') + ' '
        print(head + '=' * max(4, 59 - len(head)))
        seen = set()
        for n in missing_all:
            h = hint(n)
            if h and h not in seen:
                seen.add(h)
                print('  ' + t(h))
        print('\n  ' + t('To install them all: {cmd}', cmd=run))
    else:
        print('\n  ' + t('Every common format (typst / docx) works.'))
    return 1 if missing_all else 0


def source_label(where: str) -> str:
    """値の出どころ（env・config・file・old・default）を言葉に。"""
    return {'env': t('environment variable'), 'config': 'octavo.toml', 'file': t('the shared file'),
            'old': t('~/.config/octavo/zotero.env (older)'), 'default': t('default')}.get(where, where)


def shared_settings() -> dict:
    """同じマシンの共通の設定ファイル（Priorwork・Refolio と同じもの）と、値がどこから来るか。値は見せない。"""
    import shutil
    from . import sharedenv
    from . import zotero
    p = sharedenv.path()
    got = sharedenv.load() if p.is_file() else {}
    return {'path': str(p), 'exists': p.is_file(), 'loose': sharedenv.loose(p),
            'zotero': zotero.credential_sources(),
            'ai': {k: bool(got.get(k)) for k in ('AI_URL', 'AI_MODEL', 'AI_TIMEOUT', 'AI_ALLOW')},
            'refolio': shutil.which('refolio')}


def shared_settings_report() -> None:
    s = shared_settings()
    head = '\n== ' + t('Settings shared with Priorwork and Refolio') + ' '
    print(head + '=' * max(4, 59 - len(head)))
    state = (t('can be read by other users (chmod 600)') if s['loose'] else t('mode 600')) if s['exists'] \
        else t('not there')
    print('  ' + t('file: {path} ({state})', path=s['path'], state=state))
    for k, where in s['zotero'].items():
        print('  ' + t('{key}: {where}', key=k, where=source_label(where) if where else t('not set')))
    ai = [k for k, v in s['ai'].items() if v]
    print('  ' + t('AI in the file: {keys} (octavo.toml and OCTAVO_AI_* come first)',
                   keys=', '.join(ai) or t('none')))
    print('  ' + t('refolio (text from scanned PDFs): {where}', where=s['refolio'] or t('not found')))


def as_json() -> dict:
    """`octavo doctor --json`。拡張機能は ready と analysis を見て「セットアップ」を出す。"""
    f = collect()
    formats, missing = {}, []
    for target in NEEDS:
        lack = _lacks(target, f)
        formats[target] = not lack
        if target not in TEX_TARGETS and not (target in PANDOC_TARGETS and _optional_pandoc(f)):
            missing += [n for n in lack if n not in missing]
    return {
        'version': __version__,
        # clone から動いていればその場所。setup は clone を入れ替えないので、
        # 古いときに拡張機能は「セットアップ」ではなく git pull を案内する。
        'clone': str(paths.REPO) if paths.is_clone() else None,
        'ready': not missing,
        'missing': [t(NEED_LABELS.get(n, n)) for n in missing],
        'analysis': {k: _ok(f, k) for k in ANALYSIS_TOOLS},
        # VS Code の R 拡張機能用（R がなければ null）。セットアップの判断には使わない
        'r_editor': ({'languageserver': bool(R_EDITOR.get('languageserver')),
                      'library': R_EDITOR.get('library')} if R_EDITOR else None),
        'formats': formats,
        'tools': {k: {'ok': bool(ok), 'detail': str(d)} for k, (ok, d) in f.items()},
        # 共通の設定ファイルと、Zotero の鍵・AI の設定がどこから来るか（値は出さない）
        'shared': shared_settings(),
        # Rust の octavo が答えたか（Python の octavo が無いとき、拡張機能が同梱のものに聞く）
        'native': False,
    }
