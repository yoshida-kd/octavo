# -*- coding: utf-8 -*-
"""同じマシンの Octavo・Priorwork・Refolio が読む設定ファイル（`~/.config/refolio/env`）。

場所: 環境変数 REFOLIO_CONFIG、無ければ Linux で XDG_CONFIG_HOME があれば
`$XDG_CONFIG_HOME/refolio/env`、それ以外はどの OS でも `~/.config/refolio/env`（Windows も）。
三つのツールが同じ場所を同じ規則で読む（場所の決め方は Refolio の config.path と同じ）。

形は .env: 1行に KEY=value、`#` で始まる行はコメント、値は "…" / '…' で囲んでもよい。
export も ${…} の展開もしない。知らないキーは黙って無視する。

Octavo が読むのは AI_URL・AI_MODEL・AI_TIMEOUT・AI_ALLOW（octavo.config.py に書いていないとき）と
ZOTERO_API_KEY・ZOTERO_USER_ID。**AI の鍵はここから読まない**（OCTAVO_AI_KEY は環境変数だけ）。
書くのは `octavo bib login` だけで、書き換えるのは渡したキーの行だけ（ほかの行とコメントは残す）。
"""
from __future__ import annotations

import os
import re
import stat
import sys
from pathlib import Path

from .i18n import t

_LINE = re.compile(r'^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$')
_warned: set = set()


def path() -> Path:
    given = os.environ.get('REFOLIO_CONFIG')
    if given:
        return Path(given)
    xdg = os.environ.get('XDG_CONFIG_HOME')
    if xdg and sys.platform.startswith('linux'):
        return Path(xdg) / 'refolio' / 'env'
    return Path.home() / '.config' / 'refolio' / 'env'


def parse(text: str) -> dict:
    """env ファイルの本文 -> {キー: 値}。同じキーは後の行が勝つ。"""
    out = {}
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith('#'):
            continue
        m = _LINE.match(line)
        if not m:
            continue
        k, v = m.groups()
        if len(v) >= 2 and v[0] == v[-1] and v[0] in '"\'':
            v = v[1:-1]
        out[k] = v
    return out


def loose(p: Path) -> bool:
    """POSIX で、持ち主のほかにも読めるか（600 より緩いか）。"""
    if os.name != 'posix':
        return False
    try:
        return bool(p.stat().st_mode & (stat.S_IRWXG | stat.S_IRWXO))
    except OSError:
        return False


def load(p: Path | None = None) -> dict:
    """{キー: 値}。ファイルが無ければ空。権限が緩ければ一度だけ警告する。"""
    p = p or path()
    try:
        text = p.read_text(encoding='utf-8-sig')
    except OSError:
        return {}
    if loose(p) and str(p) not in _warned:
        _warned.add(str(p))
        print(t('{path} can be read by other users; it should be mode 600 (chmod 600 {path})', path=p),
              file=sys.stderr)
    return parse(text)


def get(key: str) -> str:
    """そのキーの値（無い・空なら ''）。"""
    return load().get(key, '') or ''


def write(values: dict, p: Path | None = None) -> Path:
    """渡したキーの行だけを書き換え、無いキーは末尾に足す。ほかの行とコメントは残す。新しく作るときは 600。"""
    p = p or path()
    try:
        lines = p.read_text(encoding='utf-8-sig').splitlines()
        new = False
    except OSError:
        lines, new = [], True
    left = dict(values)
    out = []
    for line in lines:
        m = _LINE.match(line) if not line.lstrip().startswith('#') else None
        if m and m.group(1) in values:
            if m.group(1) in left:
                out.append(f'{m.group(1)}={left.pop(m.group(1))}')
            continue                                    # 同じキーの2行目以降は消す（後の行が勝つので）
        out.append(line)
    out += [f'{k}={v}' for k, v in left.items()]
    p.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(p, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, 'w', encoding='utf-8', newline='\n') as fh:
        fh.write('\n'.join(out) + '\n')
    if new:
        os.chmod(p, 0o600)
    return p
