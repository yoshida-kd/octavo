# -*- coding: utf-8 -*-
"""設定ファイル `octavo.toml` の読み書き。

読むのは標準の `tomllib`（Python 3.11 から）。書くのはここの小さな書き手で、Octavo の設定が使う
形（文字列・数・真偽・並び・表、表の並び）だけを扱う。

TOML には「値なし」がないので、原稿の冒頭（front matter）と同じく文字列 `"none"` を値なしと
読む（`slides_accent = "none"` で色を付けない）。

前の設定ファイル `octavo.config.py`（Python）からの書き換え（`octavo migrate --config`）もここ:
値は `CONFIG = {…}` を Python の値として読み、コメントは最上位の鍵の上と行末のものを写す。
コメントにした見本の行（`# 'csl': 'apa',`）は TOML の書き方に直す。
"""
from __future__ import annotations

import ast
import io
import json
import re
import tokenize
import tomllib
from pathlib import Path

NONE = 'none'
BARE = re.compile(r'^[A-Za-z0-9_-]+$')


class ConvertError(Exception):
    pass


# ---------------------------------------------------------------- 読む
def loads(text: str) -> dict:
    return _nones(tomllib.loads(text))


def load(path) -> dict:
    return loads(Path(path).read_text(encoding='utf-8'))


def _nones(v):
    if isinstance(v, dict):
        return {k: _nones(x) for k, x in v.items()}
    if isinstance(v, list):
        return [_nones(x) for x in v]
    if isinstance(v, str) and v.lower() == NONE:
        return None
    return v


# ---------------------------------------------------------------- 書く
def key(k) -> str:
    k = str(k)
    return k if BARE.match(k) else json.dumps(k, ensure_ascii=False)


def value(v) -> str:
    """1行で書ける TOML の値（表は { … } の形）。"""
    if v is None:
        return json.dumps(NONE)
    if isinstance(v, bool):
        return 'true' if v else 'false'
    if isinstance(v, int):
        return str(v)
    if isinstance(v, float):
        return repr(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)
    if isinstance(v, (list, tuple)):
        return '[' + ', '.join(value(x) for x in v) + ']'
    if isinstance(v, dict):
        return '{ ' + ', '.join(f'{key(k)} = {value(x)}' for k, x in v.items()) + ' }' if v else '{}'
    raise ConvertError(f'cannot write {type(v).__name__} in TOML: {v!r}')


def _is_table(v) -> bool:
    return isinstance(v, dict)


def _is_table_list(v) -> bool:
    return isinstance(v, (list, tuple)) and bool(v) and all(isinstance(x, dict) for x in v)


def _block(path: list, table: dict, out: list) -> None:
    """表の中身: 先に1行の値、そのあと入れ子の表（TOML の決まり）。"""
    for k, v in table.items():
        if not _is_table(v) and not _is_table_list(v):
            out.append(f'{key(k)} = {value(v)}')
    for k, v in table.items():
        if _is_table(v):
            # 中が表だけの表は見出しを省く（[documents] なしで [documents.docs] と書ける）
            if not v or any(not _is_table(x) for x in v.values()):
                out.append('')
                out.append('[' + '.'.join(key(x) for x in path + [k]) + ']')
            _block(path + [k], v, out)
        elif _is_table_list(v):
            for item in v:
                out.append('')
                out.append('[[' + '.'.join(key(x) for x in path + [k]) + ']]')
                # 表の並びの中の表は1行の { … } で（[[a.b]] の下の [a.b.c] は読みにくい）
                for kk, vv in item.items():
                    out.append(f'{key(kk)} = {value(vv)}')


def dumps(cfg: dict, comments: dict | None = None, header: list | None = None,
          footer: list | None = None) -> str:
    """設定の辞書を TOML に。comments は {最上位の鍵: (上のコメント行の並び, 行末のコメント)}。"""
    comments = comments or {}
    out = [f'# {l}'.rstrip() if l else '#' for l in (header or [])]
    if out:
        out.append('')

    def above(k):
        lines = comments.get(k, ((), None))[0]
        return list(lines)

    def tail(k):
        c = comments.get(k, ((), None))[1]
        return f'  # {c}' if c else ''

    scalars = [(k, v) for k, v in cfg.items() if not _is_table(v) and not _is_table_list(v)]
    tables = [(k, v) for k, v in cfg.items() if _is_table(v) or _is_table_list(v)]
    for k, v in scalars:
        if above(k) and out and out[-1] != '':
            out.append('')
        out += above(k)
        out.append(f'{key(k)} = {value(v)}{tail(k)}')
    for k, v in tables:
        if out and out[-1] != '':
            out.append('')
        out += above(k)
        part: list = []
        _block([], {k: v}, part)
        while part and part[0] == '':
            part.pop(0)
        if part and tail(k):
            part[0] += tail(k)
        out += part
    for l in footer or []:
        out.append(l)
    return '\n'.join(out).rstrip() + '\n'


# ---------------------------------------------------------------- 前の設定ファイルから
def _config_dict(tree: ast.Module) -> ast.Dict:
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == 'CONFIG'
                                                for t in node.targets):
            if isinstance(node.value, ast.Dict):
                return node.value
    raise ConvertError('no CONFIG = { … } in the file')


def _comment_sample(text: str) -> str | None:
    """コメントにした見本の行 `'csl': 'apa',  # 説明` を `csl = "apa"  # 説明` に。読めなければ None。"""
    body = text.strip()
    if not re.match(r"""^['"][\w-]+['"]\s*:""", body):
        return None
    # 値の後ろの説明（# …）を、引用符の外の # で切り分ける
    for m in [None, *re.finditer('#', body)]:
        code = body if m is None else body[:m.start()]
        rest = '' if m is None else body[m.start() + 1:].strip()
        try:
            d = ast.literal_eval('{' + code.rstrip().rstrip(',') + '}')
        except (ValueError, SyntaxError):
            continue
        if len(d) != 1:
            return None
        (k, v), = d.items()
        try:
            line = f'{key(k)} = {value(v)}'
        except ConvertError:
            return None
        return line + (f'  # {rest}' if rest else '')
    return None


def _comment_line(raw: str) -> str:
    """Python のコメント1行を TOML のコメント1行に（見本の代入は書き方を直す）。"""
    text = raw[1:] if raw.startswith('#') else raw
    sample = _comment_sample(text)
    if sample is not None:
        lead = re.match(r'\s*', text).group(0)
        return '#' + (lead or ' ') + sample
    return '#' + text if text else '#'


def from_python(text: str, values: dict | None = None, rename: dict | None = None) -> tuple[dict, str]:
    """`octavo.config.py` の中身から (値, TOML の文書)。

    値は CONFIG を Python の値として読む。計算や名前を使っていて読めなければ ConvertError
    （呼ぶ側が実行して得た values を渡せば、それを書く。コメントの位置は同じく写す）。
    rename は前の名前の鍵 -> 今の名前（KEY_ALIASES）。
    """
    tree = ast.parse(text)
    node = _config_dict(tree)
    if values is not None:
        cfg = dict(values)
    else:
        try:
            cfg = ast.literal_eval(node)
        except ValueError as e:
            raise ConvertError(f'CONFIG is not plain values (computed or named values): {e}')
    rename = rename or {}
    cfg = {rename.get(k, k): v for k, v in cfg.items()}
    lines = text.split('\n')
    comments_at: dict = {}
    for tok in tokenize.generate_tokens(io.StringIO(text).readline):
        if tok.type == tokenize.COMMENT:
            comments_at[tok.start[0]] = (tok.start[1], tok.string)

    def own_line(n):              # その行がコメントだけか
        return n in comments_at and lines[n - 1][:comments_at[n][0]].strip() == ''

    used: set = set()
    comments: dict = {}
    for k, v in zip(node.keys, node.values):
        if k is None:                       # **other（辞書の展開）
            continue
        try:
            name = ast.literal_eval(k)
        except ValueError:
            continue
        name = rename.get(name, name)
        n = k.lineno - 1
        block = []
        while n > node.lineno and own_line(n) and n not in used:
            block.insert(0, n)
            n -= 1
        # 上の見出し（# ---- … ----）と空行を挟んだコメントもまとめて写す
        for i in block:
            used.add(i)
        trailing = None
        end = v.end_lineno
        if end in comments_at and not own_line(end):
            trailing = comments_at[end][1].lstrip('#').strip()
            used.add(end)
        comments[name] = ([_comment_line(comments_at[i][1]) for i in block], trailing)
    # どの鍵にも付かなかったコメント（CONFIG の最後の見本など）は最後に
    footer = []
    for i in sorted(comments_at):
        if node.lineno < i <= node.end_lineno and i not in used and own_line(i) \
                and i > max((kk.lineno for kk in node.keys if kk is not None), default=0):
            footer.append(_comment_line(comments_at[i][1]))
    header = []
    doc = ast.get_docstring(tree)
    if doc:
        header += doc.strip().split('\n')
    # CONFIG より上のコメント（ファイルの説明）も写す
    above = [comments_at[i][1] for i in sorted(comments_at) if i < node.lineno and own_line(i)]
    if above:
        if header:
            header.append('')
        header += [_comment_line(c)[1:].removeprefix(' ') for c in above]
    header.append('The settings Octavo reads (TOML; "none" means no value).')
    footer = ([''] + footer) if footer else []
    return cfg, dumps(cfg, comments, header=header, footer=footer)
