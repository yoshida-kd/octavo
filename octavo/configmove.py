# -*- coding: utf-8 -*-
"""`octavo migrate --config` — 前の設定ファイル octavo.config.py（Python）を octavo.toml に。

値は CONFIG を Python の値として読む（計算を書いていれば、実行して得た値を書く）。前の名前の鍵
（typst_slides_aspect など）は今の名前にする。コメントも写す（表の内側のものも）。
書いたあと、新旧を設定として読み比べて同じなら前のファイルを消す。違えば何も変えない。
"""
from __future__ import annotations

import ast
import sys
from pathlib import Path

from . import config as configmod
from . import tomlio
from .i18n import t


def old_file(root: Path) -> Path | None:
    """書き換える前のファイル（octavo.toml がまだなく、octavo.config.py があるとき）。"""
    root = Path(root)
    old = root / configmod.OLD_CONFIG_FILE
    if old.is_file() and not (root / configmod.CONFIG_FILE).exists():
        return old
    return None


def _plain(v):
    """比べるための形（タプルは並びに）。"""
    if isinstance(v, dict):
        return {k: _plain(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [_plain(x) for x in v]
    return v


def convert(old: Path) -> tuple[dict, str, list]:
    """(書く値, TOML の文書, 知らせ)。"""
    configmod._warned_old.add(str(old))         # 書き換えている最中に「書き換えて」とは言わない
    text = old.read_text(encoding='utf-8')
    notes = []
    try:
        values = ast.literal_eval(tomlio._config_dict(ast.parse(text)))
    except (ValueError, tomlio.ConvertError):
        values = configmod.read_values(old)          # 計算を含む: 実行した結果を書く
        notes.append(t('{path} computes some values; octavo.toml gets their results',
                       path=old.name))
    rename = {k: v for k, v in configmod.KEY_ALIASES.items() if k in values and v not in values}
    dropped = [k for k, v in configmod.KEY_ALIASES.items() if k in values and v in values]
    values = {rename.get(k, k): v for k, v in values.items() if k not in dropped}
    if rename:
        notes.append(t('renamed: {pairs}', pairs=', '.join(f'{a} -> {b}' for a, b in rename.items())))
    if dropped:
        notes.append(t('dropped (the current name is also written): {keys}', keys=', '.join(dropped)))
    values = tomlio.by_entry(values)
    _, doc = tomlio.from_python(text, values=values, rename=rename)
    return values, doc, notes


def run(root: Path, dry_run: bool = False) -> int:
    root = Path(root)
    old = old_file(root)
    if old is None:
        if (root / configmod.CONFIG_FILE).is_file():
            print(t('{file} is already the settings file', file=configmod.CONFIG_FILE))
        else:
            print(t('no {file} here', file=configmod.OLD_CONFIG_FILE))
        return 0
    try:
        values, doc, notes = convert(old)
    except (tomlio.ConvertError, SyntaxError) as e:
        print(t('could not convert {path}: {error}', path=old.name, error=e), file=sys.stderr)
        return 1
    for n in notes:
        print('  ' + n)
    new = root / configmod.CONFIG_FILE
    if dry_run:
        print('(' + t('dry run') + ') ' + t('would write {new} and remove {old}',
                                             new=new.name, old=old.name))
        print(doc)
        return 0
    # 読み比べ: 新しい文書を設定として読んだ値が、前のファイルの値（名前は今のもの）と同じか
    if _plain(tomlio.loads(doc)) != _plain(tomlio.by_entry(configmod.renamed(configmod.read_values(old)))):
        print(t('the converted settings differ from {path}; nothing was changed', path=old.name),
              file=sys.stderr)
        return 1
    new.write_text(doc, encoding='utf-8')
    old.unlink()
    print(t('wrote {new} (from {old}, now removed)', new=new.name, old=old.name))
    return 0
