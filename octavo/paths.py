# -*- coding: utf-8 -*-
"""同梱物（テンプレート・設定の見本・CSL キャッシュ）の置き場を答える。

入れ方が2通りあるので、**置き場を直に書かずに必ずここを通す**。

  * clone して使う（`setup.sh` + `~/.local/bin/octavo` のシンボリックリンク）
    -> リポジトリ直下の `templates/` `config.example.toml` `setup.sh` `csl/`
  * pip / uv で入れる（`uv tool install octavo-kit`）
    -> wheel に取り込まれた `octavo/templates/` `octavo/config.example*.toml`
       `octavo/setup.sh`（`octavo setup` が実行する）。
       CSL のキャッシュは site-packages に書けないので利用者のキャッシュ領域。

どちらか一方しか存在しないので、分岐は「repo 直下にあればそれ、なければ
パッケージの中」の一段だけ。`pip install -e .` は repo 側が当たる。
"""
from __future__ import annotations

import os
from pathlib import Path

PKG = Path(__file__).resolve().parent
REPO = PKG.parent


def _pick(name: str) -> Path:
    """repo 直下にあればそれ、なければパッケージの中。"""
    local = REPO / name
    return local if local.exists() else PKG / name


def templates_dir() -> Path:
    """同梱のひな型の置き場。**読むときは tmpl.py を通す**（利用者の上書きが効くように）。"""
    return _pick('templates')


def example_config(lang: str = 'en') -> Path:
    """`config.example.toml` / `config.example.ja.toml`。"""
    return _pick('config.example.ja.toml' if lang == 'ja' else 'config.example.toml')


def reference_doc(lang: str = 'en') -> Path:
    """AI 向けのリファレンス（`docs/reference.md` / `docs/reference.ja.md`）。wheel にも入る。"""
    return _pick('docs/reference.ja.md' if lang == 'ja' else 'docs/reference.md')


def is_clone() -> bool:
    """clone したリポジトリから動いているか（wheel にも setup.sh は入るので、
    `bin/octavo` と一緒にあるかで見分ける）。"""
    return (REPO / 'setup.sh').exists() and (REPO / 'bin' / 'octavo').exists()


def on_windows() -> bool:
    """Windows で直接動いているか（WSL の中は Linux）。テストが差し替えられるよう関数にしてある。"""
    return os.name == 'nt'


def setup_script() -> Path | None:
    """道具を入れるスクリプト。Windows では `setup.ps1`、それ以外は `setup.sh`。

    repo 直下か、wheel の中。どちらにもなければ None。
    """
    p = _pick('setup.ps1' if on_windows() else 'setup.sh')
    return p if p.exists() else None


def csl_cache_dir() -> Path:
    """取ってきた `.csl` を貯める場所（**書き込む**）。

    clone して使っているなら従来どおりリポジトリ直下の `csl/`
    （`.gitignore` 済み）。pip で入れたときは site-packages に書けないので
    `$XDG_CACHE_HOME/octavo/csl`（既定 `~/.cache/octavo/csl`）。
    """
    if is_clone():
        return REPO / 'csl'
    base = os.environ.get('XDG_CACHE_HOME') or (Path.home() / '.cache')
    return Path(base) / 'octavo' / 'csl'


def bundled_rust() -> Path:
    """Where a platform wheel puts the Rust octavo (`rust/package.py wheel`); absent otherwise."""
    return PKG / 'bin' / ('octavo.exe' if on_windows() else 'octavo')


def rust_octavos() -> list:
    """Rust の octavo の候補（プレビューが Typst を任せる。`--probe` で確かめてから使う）。

    OCTAVO_RUST（`off` なら使わない）-> この Python を呼んだ Rust の octavo（OCTAVO_HANDOFF_SKIP に
    自分を書いて渡してくる）-> 環境別の wheel に入っているもの（`octavo/bin/`、rust/package.py）
    -> clone なら rust/target/ に組んだもの（新しい方）-> PATH の octavo。
    """
    import shutil
    env = os.environ.get('OCTAVO_RUST', '').strip()
    if env.lower() in ('off', '0', 'no', 'false'):
        return []
    exe = 'octavo.exe' if on_windows() else 'octavo'
    out: list = []
    if env:
        out.append(Path(env))
    for p in os.environ.get('OCTAVO_HANDOFF_SKIP', '').split(os.pathsep):
        if p:
            out.append(Path(p))
    out.append(bundled_rust())
    if is_clone():
        built = [REPO / 'rust' / 'target' / kind / exe for kind in ('release', 'debug')]
        built = [p for p in built if p.is_file()]
        out += sorted(built, key=lambda p: p.stat().st_mtime, reverse=True)
    found = shutil.which('octavo')
    if found:
        out.append(Path(found))
    seen, kept = set(), []
    for p in out:
        key = str(p.resolve()) if p.exists() else str(p)
        if p.is_file() and key not in seen:
            seen.add(key)
            kept.append(p)
    return kept
