"""citation key の付け替え（`octavo bib rekey`）。

Zotero の側でキーを付け替えたあと（Priorwork の `zotero --tidy-keys` が書く記録
`{"renamed": [{"old": …, "new": …}, …]}` など）、原稿の引用を新しいキーに直す。
直すのは原稿（付録・翻訳を含む `Config.sources()`）と `notes/` の Markdown。コードの中は直さない。
.bib は Zotero から取り直すもの（`octavo bib pull`）なので、`--bib` のときだけ直す。
"""
from __future__ import annotations

import json
import re
from pathlib import Path

from . import md as mdlib
from . import values as valuesmod

# キーに書ける文字（md.CITE_KEY と同じ）。途中の記号は、後ろに語の文字が続くときだけキーの一部
_KEY_CHARS = r'[\w:.#$%&+?<>~/-]'
_AFTER = r'(?!\w|[:.#$%&+?<>~/-]\w)'
_BEFORE = r'(?:(?<![\w.@-])|(?<=[\[;\s]-))'


class RekeyError(Exception):
    pass


def read_map(path: Path) -> dict:
    """記録から {キー: 今のキー}。記録は書き換えた順の履歴で、出てきたどの名前も、履歴を最後まで
    たどった名前に直す（a -> b、b -> c なら a も b も c に。戻した記録 b -> a が後にあれば、
    a はそのまま、すでに b に直した原稿は a に戻る）。`{"old": "new"}` だけの表も読む。"""
    try:
        data = json.loads(Path(path).read_text(encoding='utf-8'))
    except (OSError, ValueError) as e:
        raise RekeyError(f'{path}: {e}') from e
    if isinstance(data, dict) and isinstance(data.get('renamed'), list):
        pairs = [(r.get('old'), r.get('new')) for r in data['renamed'] if isinstance(r, dict)]
    elif isinstance(data, dict) and all(isinstance(v, str) for v in data.values()):
        pairs = list(data.items())
    else:
        raise RekeyError(f'{path}: no "renamed" list')
    final: dict = {}              # 出てきた名前 -> 今の名前
    for old, new in pairs:
        if not (isinstance(old, str) and isinstance(new, str) and old and new) or old == new:
            continue
        final.setdefault(old, old)
        final.setdefault(new, new)
        for k, v in final.items():
            if v == old:
                final[k] = new
    return {k: v for k, v in final.items() if k != v}


def _pattern(keys) -> re.Pattern:
    alts = '|'.join(re.escape(k) for k in sorted(keys, key=len, reverse=True))
    return re.compile(
        _BEFORE + r'@(?:\{(?P<b>' + alts + r')\}|(?P<k>' + alts + r')' + _AFTER + r')'
        r'|(?P<pc>\\poscite\{)(?P<p>' + alts + r')\}')


def rewrite(text: str, mapping: dict) -> tuple:
    """(直した本文, 直した数)。コードブロックとインラインコードの中は直さない。"""
    if not mapping:
        return text, 0
    masked, kept = valuesmod.mask_code(text)
    n = 0

    def swap(m) -> str:
        nonlocal n
        n += 1
        if m.group('b'):
            return '@{' + mapping[m.group('b')] + '}'
        if m.group('k'):
            return '@' + mapping[m.group('k')]
        return m.group('pc') + mapping[m.group('p')] + '}'

    out = _pattern(mapping).sub(swap, masked)
    return valuesmod.unmask_code(out, kept), n


_ENTRY = re.compile(r'^(\s*@\w+\s*\{\s*)([^,\s]+)(\s*,)', re.M)


def rewrite_bib(text: str, mapping: dict) -> tuple:
    """.bib の項目のキーを直す。新しいキーがすでに項目にあれば、その組は直さない（重なるので）。
    (直した本文, 直した数, 重なって直さなかった古いキー)"""
    have = {m.group(2) for m in _ENTRY.finditer(text)}
    clash = sorted(old for old, new in mapping.items() if old in have and new in have)
    use = {o: nw for o, nw in mapping.items() if o not in clash}
    n = 0

    def swap(m) -> str:
        nonlocal n
        if m.group(2) in use:
            n += 1
            return m.group(1) + use[m.group(2)] + m.group(3)
        return m.group(0)

    return _ENTRY.sub(swap, text), n, clash


def files(cfg) -> list:
    """直す Markdown: 原稿（付録・翻訳を含む）と notes/ の下。重ねない。"""
    seen, out = set(), []
    paths = [p for _, p, _ in cfg.sources()]
    notes = Path(cfg.root) / 'notes'
    if notes.is_dir():
        paths += sorted(notes.rglob('*.md'))
    for p in paths:
        r = Path(p).resolve()
        if r not in seen and r.is_file():
            seen.add(r)
            out.append(Path(p))
    return out


def bib_keys(path: Path) -> set:
    try:
        return {m.group(2) for m in _ENTRY.finditer(path.read_text(encoding='utf-8'))}
    except OSError:
        return set()


def cited(cfg) -> set:
    keys: set = set()
    for p in files(cfg):
        keys |= mdlib.cited_keys(p.read_text(encoding='utf-8'))
    return keys
