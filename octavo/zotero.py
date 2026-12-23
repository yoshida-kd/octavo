# -*- coding: utf-8 -*-
"""Zotero から .bib を引いてくる。

Zotero が動いている機械で HTTP を叩くだけ。手で「右クリック → エクスポート」を
する代わりになる。使える口は2つあり、上から順に試す。

  1. Better BibTeX（BBT）の口   http://127.0.0.1:23119/better-bibtex/…
     キーが安定する（citation key が変わらない）ので論文にはこちらが向く。
  2. Zotero 内蔵のローカル API  http://127.0.0.1:23119/api/users/0/…
     Zotero 7 以降。設定 → 詳細 →「他のアプリケーションとの通信を許可」が要る。
  3. Zotero のウェブ API        https://api.zotero.org/users/<ID>/…
     Zotero が手元で動いていないとき（SSH でつないだサーバーなど）。API キーとユーザー ID が要る
     （環境変数 ZOTERO_API_KEY / ZOTERO_USER_ID か、`octavo bib login` が書く共通の設定ファイル
     ~/.config/refolio/env。前の版が書いた ~/.config/octavo/zotero.env も予備として読む）。
     キーは Zotero の citationKey（Better BibTeX が書く）か、Extra の「Citation Key: …」を使う。
     無ければ Zotero が付けるキーになるので、Better BibTeX でキーを固定（Pin）しておくとよい。

**WSL から Windows の Zotero を見る場合の注意。**Zotero は 127.0.0.1 にしか
listen しないので、WSL2 からは（ミラーモードでなければ）届かない。その場合は
WSL2 のネットワークモードを mirrored にするか（`.wslconfig` の
`networkingMode=mirrored`、Windows 11 22H2+）、Zotero 側で「右クリック →
ライブラリをエクスポート」して `.bib` を手で `bib_file` の場所に置くこと。

**コレクションは複数書ける。**`zotero_collection` は1つの名前（パス）か、その並び。並びなら、
すべてを1つの .bib にまとめる（1つのテーマのサーベイを、いくつもの論文で使えるように）。

**コレクションは木。**Zotero のコレクションは入れ子にできるので、指定はパス（`親 / 子`。
区切りの空白は問わない）で受ける。名前だけでも、ほかに同じ名前が無ければ通る。取ってくるのは
そのコレクションと、その下のコレクションすべての文献（論文ごとのコレクションを「理論」「方法」の
ように分けても、まとめて1つの .bib になる）。同じキーの文献は1つにする。

**メインと関連。**`zotero_collection` がメイン（.bib になる）。`zotero_linked` は関連のコレクション
（Priorwork の調査ごとなど）で、.bib には入れない。`octavo bib tidy` はメインを原稿に合わせて仕分ける
計画を立てる: 引いている文献は原稿の節ごとのサブコレクション（「01 はじめに」）へ、引いていない文献は
メインの下の「非引用文献」へ（メインからは外さない）、引いているのにメインに無い文献は関連から足す。
`zotero_write: True` のときだけ `--apply` で Zotero を書き換える。書き換えはウェブ API で、
**文献のコレクションの所属と、仕分けのコレクション（作る・Octavo が作って空になったものを消す）だけ**。
文献そのものは消さず、中身も書き換えない。利用者が自分で作ったコレクションには触らない。
キーを固定していない文献は、Zotero が付けるキーと .bib のキーが食い違いうるので動かさない。
"""
from __future__ import annotations

import json
import platform
import re
import shutil
import subprocess
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from . import __version__
from .i18n import t

PORT = 23119
TIMEOUT = 30
# Better BibTeX は大きなコレクションの初めての書き出しに時間がかかる（キャッシュを作る）
BBT_TIMEOUT = 120
# 混んでいる・一時的に落ちているときに、やり直す回数と、待つ長さの上限（秒）
RETRIES = 3
MAX_WAIT = 30


class ZoteroError(RuntimeError):
    pass


# ---------------------------------------------------------------- 接続先

def _address(variable: str, real: str) -> str:
    """つなぐ先。試験のときだけ、環境変数で偽の Zotero に替えられる（この機械の 127.0.0.1 だけ。
    鍵がよそへ送られないように、ほかの宛先は無視する）。"""
    import os
    given = os.environ.get(variable, '')
    return given if re.fullmatch(r'http://127\.0\.0\.1:[0-9]+(/[A-Za-z0-9_-]+)*', given) else real


def _local(host: str) -> str:
    return _address('OCTAVO_TEST_ZOTERO_LOCAL', f'http://{host}:{PORT}')


def _wsl_host_ip() -> str | None:
    """WSL2 から見た Windows 側の IP。"""
    if 'microsoft' not in platform.uname().release.lower():
        return None
    try:
        txt = Path('/etc/resolv.conf').read_text()
        m = re.search(r'^nameserver\s+([\d.]+)', txt, re.M)
        if m:
            return m.group(1)
    except OSError:
        pass
    if shutil.which('ip'):
        r = subprocess.run(['ip', 'route', 'show', 'default'],
                           capture_output=True, text=True)
        m = re.search(r'via\s+([\d.]+)', r.stdout)
        if m:
            return m.group(1)
    return None


def hosts() -> list:
    out = ['127.0.0.1']
    h = _wsl_host_ip()
    if h:
        out.append(h)
    return out


def _wait_for(e) -> float:
    """やり直す前に待つ秒数（Retry-After か Backoff の見出し。無ければ少し）。"""
    headers = getattr(e, 'headers', None) or {}
    for name in ('Retry-After', 'Backoff'):
        try:
            return min(MAX_WAIT, float(headers.get(name) or ''))
        except (TypeError, ValueError):
            continue
    return 2.0


def _transient(e) -> bool:
    """やり直せば通るかもしれない失敗か（混雑・一時的な停止・時間切れ・つながらない）。"""
    if isinstance(e, urllib.error.HTTPError):
        return e.code in (429, 500, 502, 503, 504)
    return isinstance(e, (urllib.error.URLError, TimeoutError, ConnectionError))


def _open(req, timeout: int, retries: int = RETRIES) -> tuple:
    """(本文, 見出し)。一時的な失敗は、言われた時間（上限あり）だけ待ってやり直す。"""
    import time
    for attempt in range(retries + 1):
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.read().decode('utf-8', 'replace'), r.headers
        except (urllib.error.URLError, OSError) as e:
            if attempt == retries or not _transient(e):
                raise
            time.sleep(_wait_for(e))
    raise AssertionError('unreachable')


def _get_full(url: str, timeout: int = TIMEOUT, retries: int = 1) -> tuple:
    req = urllib.request.Request(url, headers={'User-Agent': f'octavo/{__version__}',
                                               'Accept': '*/*'})
    return _open(req, timeout, retries)


def _get(url: str, timeout: int = TIMEOUT, retries: int = 1) -> str:
    return _get_full(url, timeout, retries)[0]


def _try(urls: list, timeout: int = TIMEOUT) -> tuple:
    """順に試して、最初に答えたものの (本文, URL)。どれもだめなら、いちばん意味のある失敗で ZoteroError。

    「その書き方の口は無い」（404 など）は次を試す。時間切れ・つながらないは、ほかの書き方を
    試しても同じなので、そこで止める（やり直しは _get がする）。"""
    last = None
    for u in urls:
        try:
            return _get(u, timeout), u
        except urllib.error.HTTPError as e:
            last = f'{u}: {e}'
        except (urllib.error.URLError, OSError) as e:
            raise ZoteroError(f'{u}: {e}')
    raise ZoteroError(last or t('nothing to connect to'))


def alive() -> str | None:
    """Zotero が応答するホストを返す。"""
    for h in hosts():
        try:
            _get(f'{_local(h)}/connector/ping', timeout=4, retries=0)
            return h
        except (urllib.error.URLError, OSError):
            continue
    return None


# ---------------------------------------------------------------- Better BibTeX

def bbt_urls(host: str, kind: str, name: str, fmt: str, key: str = '') -> list:
    """Better BibTeX の書き出しの口（版によって書き方が違うので、いくつか）。key はコレクションのキー
    （名前に / を含むコレクションも、キーなら1つに決まる）。"""
    out = []
    for q in [urllib.parse.quote(name)] + ([urllib.parse.quote(key)] if key else []):
        out += [f'{_local(host)}/better-bibtex/export/{kind}?/1/{q}.{fmt}',
                f'{_local(host)}/better-bibtex/{kind}?/1/{q}.{fmt}',
                f'{_local(host)}/better-bibtex/export/{kind}?/0/{q}.{fmt}']
    return out


def bbt_available(host: str) -> bool:
    try:
        _get(f'{_local(host)}/better-bibtex/cayw?probe=probe', timeout=5, retries=0)
        return True
    except (urllib.error.URLError, OSError):
        return False


# ---------------------------------------------------------------- 内蔵ローカル API

def api_collections(host: str) -> list:
    out, start = [], 0
    while True:
        chunk = json.loads(_get(f'{_local(host)}/api/users/0/collections?limit=100&start={start}'))
        out += chunk
        if len(chunk) < 100:
            return out
        start += 100


def tree(raw: list) -> list:
    """ローカル API のコレクションを、Zotero と同じ木の順（親の直後に子、同じ親の中は名前順）の
    [{key, name, parent, path, depth, items}] にする。items はそのコレクションだけの文献の数。"""
    # ごみ箱に入れたコレクション（Zotero 7。data.deleted）と、その下のコレクションは無いものとする。
    # デスクトップで消しても、ごみ箱を空にするまでは API が返してくる
    trashed = {c['key'] for c in raw if c.get('key') and (c.get('data') or {}).get('deleted')}
    parent_of = {c['key']: (c.get('data') or {}).get('parentCollection') or '' for c in raw if c.get('key')}

    def gone(k, seen=()):
        return k in trashed or (parent_of.get(k) in parent_of and k not in seen
                                and gone(parent_of[k], (*seen, k)))
    cols = {c['key']: {'name': c.get('data', {}).get('name', ''),
                       'parent': c.get('data', {}).get('parentCollection') or '',
                       'items': (c.get('meta') or {}).get('numItems', 0),
                       'version': c.get('version') or (c.get('data') or {}).get('version') or 0}
            for c in raw if c.get('key') and not gone(c['key'])}
    children: dict = {}
    for k, c in cols.items():
        children.setdefault(c['parent'] if c['parent'] in cols else '', []).append(k)
    out: list = []

    def walk(parent: str, prefix: str, depth: int, seen: frozenset) -> None:
        for k in sorted(children.get(parent, []), key=lambda k: cols[k]['name'].lower()):
            if k in seen:
                continue
            path = f"{prefix} / {cols[k]['name']}" if prefix else cols[k]['name']
            out.append({'key': k, 'name': cols[k]['name'], 'parent': parent, 'path': path,
                        'depth': depth, 'items': cols[k]['items'], 'version': cols[k]['version']})
            walk(k, path, depth + 1, seen | {k})
    walk('', '', 0, frozenset())
    return out


def _norm_path(p: str) -> str:
    return '/'.join(x.strip().lower() for x in p.split('/'))


def resolve(name: str, cols: list) -> dict:
    """パス・名前・キーで1つのコレクションを決める。見つからない・決まらなければ ZoteroError。"""
    q = name.strip()
    hits = ([c for c in cols if c['key'] == q]
            or [c for c in cols if _norm_path(c['path']) == _norm_path(q)]
            or [c for c in cols if c['name'].strip().lower() == q.lower()])
    if len(hits) == 1:
        return hits[0]
    if not hits:
        raise ZoteroError(t('no collection called {name}.', name=repr(name)) + '\n  '
                          + t('available: {names}', names=', '.join(c['path'] for c in cols)))
    raise ZoteroError(t('more than one collection is called {name}; give the path (parent / child): '
                        '{paths}', name=repr(name), paths=', '.join(c['path'] for c in hits)))


def subtree(key: str, cols: list) -> list:
    """そのコレクションと、その下のコレクションすべて（木の順）。"""
    keys = {key}
    for c in cols:                 # 木の順なので、親は子より先に出てくる
        if c['parent'] in keys:
            keys.add(c['key'])
    return [c for c in cols if c['key'] in keys]


ENTRY = re.compile(r'@\w+\s*[{(]\s*([^,\s]+)\s*,.*?(?=\n@\w+\s*[{(]|\Z)', re.S)


def merge_bib(texts: list) -> str:
    """いくつかの .bib を1つにする。同じキーの文献は最初のものだけ残す。"""
    seen, out = set(), []
    for text in texts:
        for m in ENTRY.finditer(text):
            if m.group(1) not in seen:
                seen.add(m.group(1))
                out.append(m.group(0).strip())
    return '\n\n'.join(out) + ('\n' if out else '')


def count_entries(text: str) -> int:
    return sum(1 for m in ENTRY.finditer(text) if not m.group(0).lower().startswith(('@comment', '@string', '@preamble')))


def _pinned(item: dict, fmt: str) -> tuple:
    """(1件の書誌, キーを固定してあるか)。固定したキー（Better BibTeX の citationKey か、Extra の
    Citation Key:）があれば、書誌のキーをそれに替える。どの口から取っても同じキーになるように。"""
    entry = (item.get(fmt) or '').strip()
    stable = _stable_key(item.get('data') or {})
    if stable and entry.startswith('@'):
        entry = re.sub(r'^(@\w+\s*\{)\s*[^,\s]+', lambda m: m.group(1) + stable, entry, count=1)
    return entry, bool(stable)


def _local_bib(host: str, path: str, fmt: str) -> str:
    """ローカル API の文献（添付・メモを除いた、いちばん上の文献）を、件数の見出しを見て最後まで。"""
    base = f'{_local(host)}/api/users/0{path}'
    out, start = [], 0
    while True:
        text, headers = _get_full(f'{base}?format=json&include=data,{fmt}&limit=100&start={start}')
        chunk = json.loads(text)
        if chunk and not any(fmt in it for it in chunk):
            # 書誌を一緒に返さない版: 書誌だけを、同じ並びで取り直す（キーは Zotero の付けたもの）
            text, _ = _get_full(f'{base}?format={fmt}&limit=100&start={start}')
            out.append(text.strip())
        else:
            out += [e for e, _ in (_pinned(it, fmt) for it in chunk) if e.startswith('@')]
        start += len(chunk)
        total = int(headers.get('Total-Results') or 0)
        if not chunk or start >= total:
            return '\n\n'.join(x for x in out if x) + ('\n' if out else '')


def api_collection_bib(host: str, key: str, fmt: str = 'biblatex') -> str:
    return _local_bib(host, f'/collections/{key}/items/top', fmt)


def api_library_bib(host: str, fmt: str = 'biblatex') -> str:
    return _local_bib(host, '/items/top', fmt)


# ---------------------------------------------------------------- ウェブ API

WEB = 'https://api.zotero.org'


def _web() -> str:
    return _address('OCTAVO_TEST_ZOTERO_WEB', WEB)


def credentials_path() -> Path:
    """前の版の `octavo bib login` が書いた場所。共通の設定ファイルに無いときの予備として読み続ける。"""
    return Path.home() / '.config' / 'octavo' / 'zotero.env'


def credential_sources() -> dict:
    """{'ZOTERO_API_KEY': 'env'|'file'|'old'|None, 'ZOTERO_USER_ID': …}。値は見せない（doctor 用）。"""
    return {k: s for k, (_v, s) in _lookup().items()}


def _lookup() -> dict:
    """キーごとに 環境変数 → 共通の設定ファイル → ~/.config/octavo/zotero.env。{キー: (値, どこから)}。"""
    import os
    from . import sharedenv
    keys = ('ZOTERO_API_KEY', 'ZOTERO_USER_ID')
    shared = sharedenv.load()
    old = {}
    try:
        old = sharedenv.parse(credentials_path().read_text(encoding='utf-8'))
    except OSError:
        pass
    out = {}
    for k in keys:
        for v, where in ((os.environ.get(k, ''), 'env'), (shared.get(k, ''), 'file'), (old.get(k, ''), 'old')):
            if v.strip():
                out[k] = (v.strip(), where)
                break
        else:
            out[k] = ('', None)
    return out


def credentials() -> tuple:
    """(API キー, ユーザー ID)。キーごとに 環境変数 → 共通の設定ファイル → zotero.env。無ければ ''。"""
    got = _lookup()
    return got['ZOTERO_API_KEY'][0], got['ZOTERO_USER_ID'][0]


def save_credentials(key: str, uid: str) -> Path:
    """ウェブ API のキーを共通の設定ファイル（~/.config/refolio/env）に書く。プロジェクトには書かない。

    書き換えるのは ZOTERO_API_KEY と ZOTERO_USER_ID の行だけで、ほかの行とコメントは残す。"""
    from . import sharedenv
    return sharedenv.write({'ZOTERO_API_KEY': key.strip(), 'ZOTERO_USER_ID': uid.strip()})


def _web_get(path: str, params: dict) -> tuple:
    key, uid = credentials()
    url = f'{_web()}/users/{uid}{path}?' + urllib.parse.urlencode(params)
    req = urllib.request.Request(url, headers={'User-Agent': f'octavo/{__version__}',
                                               'Zotero-API-Key': key, 'Zotero-API-Version': '3'})
    try:
        text, headers = _open(req, TIMEOUT)
        return text, int(headers.get('Total-Results') or 0)
    except urllib.error.HTTPError as e:
        if e.code in (403, 404):
            raise ZoteroError(t('the Zotero web API refused ({why}). Check the API key and the user ID '
                                '(octavo bib login)', why=e))
        raise ZoteroError(t('the Zotero web API failed ({why})', why=e))
    except (urllib.error.URLError, OSError) as e:
        raise ZoteroError(t('cannot reach the Zotero web API ({why})', why=e))


def web_collections() -> list:
    out, start = [], 0
    while True:
        text, total = _web_get('/collections', {'format': 'json', 'limit': 100, 'start': start})
        chunk = json.loads(text)
        out += chunk
        start += len(chunk)
        if not chunk or start >= total:
            return out


def _stable_key(data: dict) -> str:
    """Better BibTeX が書いた citationKey、または Extra の「Citation Key: …」。無ければ ''。"""
    if data.get('citationKey'):
        return data['citationKey'].strip()
    m = re.search(r'^\s*Citation Key:\s*(\S+)', data.get('extra') or '', re.M | re.I)
    return m.group(1) if m else ''


def web_bib(collection_key: str | None, fmt: str) -> tuple:
    """(.bib のテキスト, キーを固定していない文献の数)。collection_key が None ならライブラリ全体。"""
    path = f'/collections/{collection_key}/items/top' if collection_key else '/items/top'
    entries, unpinned, start = [], 0, 0
    while True:
        text, total = _web_get(path, {'format': 'json', 'include': f'data,{fmt}', 'limit': 100,
                                      'start': start})
        chunk = json.loads(text)
        for item in chunk:
            entry, pinned = _pinned(item, fmt)
            if not entry.startswith('@'):
                continue                       # メモ・添付だけのもの
            unpinned += not pinned
            entries.append(entry)
        start += len(chunk)
        if not chunk or start >= total:
            return '\n\n'.join(entries) + ('\n' if entries else ''), unpinned


def _web_patch(item_key: str, version: int, data: dict) -> None:
    """1つの文献を書き換える（ウェブ API）。version が Zotero 側と違えば（その間に変わった）止める。"""
    _web_send('PATCH', f'/items/{item_key}', data, version)


def _web_send(method: str, path: str, data, version=None) -> str:
    """ウェブ API に書く（POST / DELETE）。version を渡せば、その間に変わっていたら止める。"""
    key, uid = credentials()
    headers = {'User-Agent': f'octavo/{__version__}', 'Zotero-API-Key': key, 'Zotero-API-Version': '3'}
    body = None
    if data is not None:
        body = json.dumps(data).encode('utf-8')
        headers['Content-Type'] = 'application/json'
    if version is not None:
        headers['If-Unmodified-Since-Version'] = str(version)
    req = urllib.request.Request(f'{_web()}/users/{uid}{path}', data=body, method=method, headers=headers)
    try:
        return _open(req, TIMEOUT)[0]
    except urllib.error.HTTPError as e:
        if e.code == 403:
            raise WriteRefused(t('the Zotero API key cannot write. At zotero.org/settings/keys, allow '
                                 '"Allow write access" for the key'))
        if e.code == 412:
            raise ZoteroError(t('changed in Zotero meanwhile; run octavo bib tidy again'))
        raise ZoteroError(t('the Zotero web API failed ({why})', why=e))
    except (urllib.error.URLError, OSError) as e:
        raise ZoteroError(t('cannot reach the Zotero web API ({why})', why=e))


def _web_create_collection(name: str, parent: str) -> str:
    """parent の下にコレクションを1つ作り、そのキーを返す。"""
    text = _web_send('POST', '/collections', [{'name': name, 'parentCollection': parent}])
    try:
        got = json.loads(text)
        made = (got.get('successful') or {}).get('0') or {}
        key = made.get('key') or (got.get('success') or {}).get('0')
    except (ValueError, AttributeError):
        key = None
    if not key:
        why = ((got.get('failed') or {}).get('0') or {}).get('message') if isinstance(got, dict) else ''
        raise ZoteroError(t('Zotero did not make the collection {name} ({why})', name=name, why=why or text[:200]))
    return key


def _web_delete_collection(key: str, version: int) -> None:
    """空のコレクションを1つ消す（中の文献は消えない。そもそも空のときだけ呼ぶ）。"""
    _web_send('DELETE', f'/collections/{key}', None, version)


def _web_rename_collection(key: str, version: int, name: str) -> None:
    """コレクションの名前だけを変える（中の文献も、親も変わらない）。"""
    _web_send('PATCH', f'/collections/{key}', {'name': name}, version)


class WriteRefused(ZoteroError):
    """キーに書き込みの権限が無い。1つで分かるので、残りも試さない。"""


def _cache_path() -> Path:
    import os
    base = os.environ.get('XDG_CACHE_HOME') or (Path.home() / '.cache')
    return Path(base) / 'octavo' / f'zotero-{credentials()[1] or "unknown"}.json'


def _entry(it: dict) -> dict | None:
    data = it.get('data') or {}
    if data.get('itemType') in ('note', 'attachment', 'annotation') or data.get('deleted'):
        return None                            # メモ・添付・ごみ箱の文献
    stable = _stable_key(data)
    return {'item': it.get('key') or data.get('key', ''),
            'version': it.get('version') or data.get('version') or 0,
            'collections': list(data.get('collections') or []),
            'cite': stable, 'pinned': bool(stable), 'title': data.get('title') or '',
            'doi': norm_doi(data.get('DOI') or _extra_doi(data.get('extra') or ''))}


def norm_doi(doi: str) -> str:
    """DOI を比べられる形に（小文字、https://doi.org/ や doi: を外す）。Priorwork の印と同じ形。"""
    d = (doi or '').strip()
    d = re.sub(r'^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)', '', d, flags=re.I)
    return d.lower()


def _extra_doi(extra: str) -> str:
    """Zotero の「その他」欄の `DOI: …` の行（DOI の欄の無い種類の文献）。"""
    m = re.search(r'(?im)^\s*DOI:\s*(\S+)', extra)
    return m.group(1) if m else ''


def _read_all(path: str, params: dict) -> list:
    out, start = [], 0
    while True:
        text, total = _web_get(path, {**params, 'format': 'json', 'include': 'data', 'limit': 100,
                                      'start': start})
        chunk = json.loads(text)
        out += chunk
        start += len(chunk)
        if not chunk or start >= total:
            return out


CACHE_FORMAT = 2          # 写しの形。文献の持つ欄を増やしたら上げる（前の写しは読み直す）


def synced_items(collection_keys, whole_library: bool = False) -> list:
    """文献 [{item, version, collections, cite, pinned, title, doi}]。cite は固定したキー、無ければ Zotero の
    書き出しのキー。読むのは collection_keys のコレクション（whole_library ならライブラリ全体）。

    手元に写しを持つ（~/.cache/octavo/。消してもよい）。初めてのコレクションはまるごと読み、そのあとは
    ライブラリの中で前の版より後に変わった文献と、消えた文献だけを読む（Zotero の同期と同じ since）。
    コレクションに足した・外した文献も版が上がるので、それで写しの所属が今のものになる。"""
    path = _cache_path()
    try:
        cache = json.loads(path.read_text(encoding='utf-8'))
        if cache.get('format') != CACHE_FORMAT:
            raise ValueError('an older copy')     # 前の版の写しには DOI が無い: 読み直す
        since, items = int(cache['version']), dict(cache['items'])
        read, whole = set(cache.get('read', [])), bool(cache.get('whole'))
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        since, items, read, whole = 0, {}, set(), False
    newest, changed = since, []

    def take(raw):
        nonlocal newest
        for it in raw:
            newest = max(newest, int(it.get('version') or 0))
            e = _entry(it)
            key = it.get('key') or ''
            if e is None:
                items.pop(key, None)
            else:
                items[key] = e
                changed.append(e)

    if since:                                   # 前の写しからの変わり目
        take(_read_all('/items/top', {'since': since}))
        text, _ = _web_get('/deleted', {'since': since})
        for key in (json.loads(text) or {}).get('items', []):
            items.pop(key, None)
    if whole_library and not whole:
        take(_read_all('/items/top', {}))
        whole = True
    for key in collection_keys:
        if not whole and key not in read:       # 初めてのコレクションは、まるごと
            take(_read_all(f'/collections/{key}/items/top', {}))
        read.add(key)
    # キーを固定していない文献は、Zotero の書き出しのキーを（読んだものだけ）まとめて読む
    loose = list({e['item']: e for e in changed if not e['pinned']}.values())
    for i in range(0, len(loose), 50):         # itemKey は一度に 50 まで
        batch = loose[i:i + 50]
        text, _ = _web_get('/items', {'format': 'json', 'include': 'biblatex', 'limit': 50,
                                      'itemKey': ','.join(x['item'] for x in batch)})
        keys = {}
        for it in json.loads(text):
            m = re.match(r'\s*@\w+\s*\{\s*([^,\s]+)', it.get('biblatex') or '')
            if m:
                keys[it.get('key')] = m.group(1)
        for x in batch:
            x['cite'] = keys.get(x['item'], '')
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix('.tmp')
        tmp.write_text(json.dumps({'format': CACHE_FORMAT, 'version': newest, 'read': sorted(read),
                                   'whole': whole, 'items': items},
                                  ensure_ascii=False), encoding='utf-8')
        tmp.replace(path)
    except OSError:
        pass                                   # 写しを書けなくても、今回の計画は立てられる
    return list(items.values())


# 整えるときに Octavo が作るコレクションの名前（プロジェクトの言語で）
NAMES = {'ja': {'uncited': '非引用文献', 'before': '冒頭'},
         'en': {'uncited': 'Not cited', 'before': 'Opening'}}


def section_paths(documents: list, lang: str = 'ja') -> list:
    """[(文書名, [(番号, 見出し, キーの集合)], 付録か)] を、メインの下の置き場所 [(パス, キー)] にする。

    節は crossref.printed_sections() の形（番号はプリントの章番号、付録は 'A1' …）。文書が1つなら
    メインの直下に「04 採用・退職」、2つ以上なら「論文名 / 04 採用・退職」。番号は Zotero が名前の順に
    並べるので2桁にそろえる。最初の見出しより前の引用は「00 冒頭」（00 の章があれば「0 冒頭」にして、
    その前に並ぶようにする）。引用の無い節は作らない。
    """
    words = NAMES.get(lang, NAMES['en'])
    several = len({d for d, _, _ in documents}) > 1
    out = []

    def label(number) -> str:
        if number is None:
            return '00'
        return f'{int(number):02d}' if str(number).isdigit() else str(number)

    for doc, sections, appendix in documents:
        zero = any(title is not None and label(n) == '00' for n, title, _ in sections)
        for number, title, keys in sections:
            if title is None:
                name = ('0 ' if zero else '00 ') + words['before']
            else:
                name = f'{label(number)} {title}'
            if keys:
                out.append(((doc, name) if several else (name,), set(keys)))
    return out


_NUMBERED = re.compile(r'^(?:\d+|A\d+)\s+')


def _title_of(name: str) -> str:
    """「07 採用・退職」の「採用・退職」（番号の変わった同じ節を見分ける）。"""
    return _NUMBERED.sub('', name)


def _clean_name(s: str) -> str:
    return re.sub(r'\s+', ' ', s).strip() or '-'


def tidy_plan(main, linked, cited, whole_library: bool = False, sections=None, made=None,
              lang: str = 'ja') -> dict:
    """メインのコレクションを原稿の引用に合わせて仕分ける計画（Zotero は書き換えない）。

    main / linked は設定の zotero_collection / zotero_linked、cited は原稿が引いているキー。
    sections は section_paths() の [(メインの下のパス, キー)]（None なら節に分けず、メインの直下）。
    made は Octavo が前に作ったコレクション {キー: パス}（空になったら消してよいのは、これだけ）。

    - 引いている文献は、引いている節のコレクションに入れる（2つの節で引けば両方）。メインの直下と、
      Octavo の作ったコレクションからは出す。利用者が自分で作ったコレクションの所属はそのまま
    - 引いていない文献はメインから外さず、メインの下の「非引用文献」に移す（.bib には入り続ける）
    - 引いているのにメインに無い文献は、関連のコレクション（whole_library ならライブラリ全体）から
      探して足す
    - キーを固定していない文献は、Zotero の付けるキーと .bib のキーが食い違いうるので動かさない
    - Octavo の作ったコレクションで、仕分けたあと空になるものは消す計画に入れる

    返すもの: add（足す）、sort（メインの中で入れ直す）、uncited（非引用文献へ）、unpinned、
    not_found、create（作るコレクション）、delete（消す空のコレクション）。
    """
    names = as_list(main)
    if not names:
        raise ZoteroError(t('set the main collection first (zotero_collection): octavo bib tidy keeps '
                            'that one collection in step with the manuscripts'))
    if not all(credentials()):
        raise ZoteroError(t('octavo bib tidy reads Zotero through the web API: octavo bib login'))
    cols = tree(web_collections())
    by_key = {c['key']: c for c in cols}
    home = resolve(names[0], cols)
    in_main = _targets(names, cols)
    main_keys = {c['key'] for c in in_main}
    in_linked = [c for c in _targets(as_list(linked), cols) if c['key'] not in main_keys]
    library = synced_items([c['key'] for c in in_main + in_linked], whole_library)
    made = {k: p for k, p in (made or {}).items() if k in by_key}
    words = NAMES.get(lang, NAMES['en'])

    # 置き場所: メインの下のパス -> 今あるコレクションのキー、無ければ 'new:<パス>'（作る）
    child = {(c['parent'], c['name']): c['key'] for c in cols}
    create: list = []
    rename: list = []
    slot: dict = {}
    # 今の名前のまま使うもの（名前を変えて使い回す相手にしない）
    taken = {child[(p, _clean_name(r[-1]))] for r, _ in (sections or [])
             for p in [c['key'] for c in cols] + [home['key']] if (p, _clean_name(r[-1])) in child}

    def place(rel: tuple) -> str:
        if rel in slot:
            return slot[rel]
        parent = place(rel[:-1]) if len(rel) > 1 else home['key']
        name = _clean_name(rel[-1])
        key = child.get((parent, name))
        if not key:
            # Octavo が前に作った、番号だけ違う同じ節があれば、作り直さずに名前を変える
            old = [c for c in cols if c['key'] in made and c['parent'] == parent
                   and c['name'] != name and _title_of(c['name']) == _title_of(name)
                   and c['key'] not in slot.values() and c['key'] not in taken]
            if old:
                key = old[0]['key']
                taken.add(key)
                rename.append({'key': key, 'name': name, 'version': old[0]['version'],
                               'from': old[0]['path'], 'path': old[0]['path'].rsplit(' / ', 1)[0] + ' / ' + name})
        if not key:
            key = 'new:' + ' / '.join(_clean_name(x) for x in rel)
            create.append({'ref': key, 'name': name, 'parent': parent,
                           'path': home['path'] + ' / ' + key[4:]})
        slot[rel] = key
        return key

    def shown(ref: str) -> str:
        return by_key[ref]['path'] if ref in by_key else home['path'] + ' / ' + ref[4:]

    where_cited: dict = {}
    for rel, keys in (sections or []):
        for k in keys:
            where_cited.setdefault(k, []).append(rel)
    uncited_rel = (words['uncited'],)
    # Octavo が中身を決めるコレクション: メインの直下、今ある置き場所、前に作ったもの
    managed = {home['key'], *made}
    for rel in [r for r, _ in (sections or [])] + [uncited_rel]:
        k, parent = None, home['key']
        for part in rel:
            k = child.get((parent, _clean_name(part)))
            if not k:
                break
            parent = k
        if k:
            managed.add(k)

    cited = set(cited)
    # Priorwork の印 @PRIORWORK:<DOI> は、同じ DOI の文献を引いているのと同じに扱う
    marks = {k[len(PRIORWORK):].lower(): k for k in cited if k.startswith(PRIORWORK)}

    def cites_of(it: dict) -> list:
        """その文献を引いているキー（.bib のキーと、DOI の合う Priorwork の印）。"""
        out = [it['cite']] if it['cite'] in cited else []
        mark = marks.get(it.get('doi') or '')
        return out + [mark] if mark else out

    main_items = {it['item']: it for it in library if main_keys & set(it['collections'])}
    main_cites = {it['cite'] for it in main_items.values()} \
        | {k for it in main_items.values() for k in cites_of(it)}

    def wanted(keys: list) -> list:
        rels = [r for k in keys for r in where_cited.get(k, [])]
        rels = list(dict.fromkeys(rels))
        return [place(r) for r in rels] if rels else [home['key']]

    def job(it: dict, want: list, **extra) -> dict | None:
        keep = [c for c in it['collections'] if c not in managed]
        new = keep + [w for w in want if w not in keep]
        if set(new) == set(it['collections']):
            return None
        return {'key': it['cite'], 'item': it['item'], 'version': it['version'],
                'collections': it['collections'], 'new': new, 'title': it['title'],
                'pinned': it['pinned'], 'to': [shown(w) for w in want if w not in it['collections']],
                **extra}

    add, found = [], set()
    candidates = [(c, it) for c in in_linked for it in library if c['key'] in it['collections']]
    if whole_library:                          # 関連にも無ければ、ライブラリ全体から（頼まれたときだけ）
        candidates += [(None, it) for it in library]
    for c, it in candidates:
        ks = [k for k in cites_of(it) if k not in main_cites and k not in found]
        if not ks or it['item'] in main_items:
            continue
        found.update(ks)
        if c is not None:
            src, where = c['path'], 'linked'
        else:
            paths = [by_key[x]['path'] for x in it['collections'] if x in by_key]
            src, where = ', '.join(paths) or t('the library (in no collection)'), 'library'
        extra = {'from': src, 'where': where}
        mark = [k for k in ks if k.startswith(PRIORWORK)]
        if mark:
            extra['mark'] = mark[0]             # 原稿では Priorwork の印で引いている（DOI で見つけた）
        add.append(job(it, wanted(ks), **extra))

    sort, uncited, unpinned = [], [], []
    for it in main_items.values():
        if cites_of(it):
            j = job(it, wanted(cites_of(it)))
            if j:
                sort.append(j)
            continue
        if not it['pinned']:
            unpinned.append({'key': it['cite'], 'title': it['title']})
            continue
        j = job(it, [place(uncited_rel)])
        if j:
            uncited.append(j)

    # 仕分けたあと空になる、Octavo の作ったコレクション（子のあるものは、子も消えるときだけ）
    after = {it['item']: set(it['collections']) for it in main_items.values()}
    for j in add + sort + uncited:
        after[j['item']] = set(j['new'])
    used = set().union(*after.values()) if after else set()
    used |= set(slot.values())
    delete, gone = [], set()
    for c in reversed(cols):                   # 子から先に
        if c['key'] not in made or c['key'] in used:
            continue
        kids = [x['key'] for x in cols if x['parent'] == c['key']]
        if all(x in gone for x in kids):
            gone.add(c['key'])
            delete.append({'key': c['key'], 'path': c['path'], 'version': c['version']})

    not_found = sorted(cited - main_cites - found)
    # 見つからないキーに近いキー（hofstede1990 と hofstede1990a など）が Zotero にあれば、候補として
    known = sorted({it['cite'] for it in library if it['cite']})
    near = {k: m for k in not_found if not k.startswith(PRIORWORK) and (m := _near_key(k, known))}
    by = (lambda x: x['key'])
    return {'main': home['path'], 'main_key': home['key'], 'main_keys': sorted(main_keys),
            'linked': [c['path'] for c in in_linked],
            'add': sorted(add, key=by), 'sort': sorted(sort, key=by), 'uncited': sorted(uncited, key=by),
            'unpinned': sorted(unpinned, key=by), 'not_found': not_found, 'near': near,
            'create': create, 'rename': rename, 'delete': delete, 'made': made}


PRIORWORK = 'PRIORWORK:'


def _near_key(key: str, known: list) -> str:
    """打ち間違いらしきキーの候補（octavo check と同じ見方）。末尾の a/b だけ違うものを先に。"""
    import difflib
    for k in known:
        if k != key and (k.rstrip('abcdefghijklmnopqrstuvwxyz') == key.rstrip('abcdefghijklmnopqrstuvwxyz')
                         and k[:len(key)] == key[:len(k)]):
            return k
    m = difflib.get_close_matches(key, known, n=1, cutoff=0.75)
    return m[0] if m else ''


def tidy_apply(plan: dict, keys=None, record=None) -> tuple:
    """計画どおりに Zotero を書き換える（keys を渡せば、そのキーの文献だけ）。(済んだキー, [(キー, 理由)])。

    書き換えるのは文献の collections と、Octavo が仕分けに使うコレクション（作る・空のものを消す）だけ。
    文献そのものは消さず、中身も直さない。record（{'made': {キー: パス}}）に、作ったものと消したものを
    書き込む（呼んだ側がプロジェクトに保存する）。空のコレクションを消すのは、keys を絞らずに全部が
    うまくいったときだけ。
    """
    keys = None if keys is None else set(keys)
    record = record if record is not None else {}
    made = record.setdefault('made', {})
    jobs = [j for j in plan['add'] + plan['sort'] + plan['uncited']
            if keys is None or j['key'] in keys or j.get('mark') in keys]
    needed = {r for j in jobs for r in j['new'] if r.startswith('new:')}
    real: dict = {}
    done, failed = [], []
    for c in plan.get('rename', []):           # 番号の変わった節: 作り直さずに名前を変える
        try:
            _web_rename_collection(c['key'], c['version'], c['name'])
            made[c['key']] = c['path']
            record.setdefault('renamed', []).append(f"{c['from']} → {c['path']}")
        except WriteRefused as e:
            return done, [(t('collection {path}', path=c['from']), str(e))]
        except ZoteroError as e:
            failed.append((t('collection {path}', path=c['from']), str(e)))
    for c in plan['create']:                   # 親が先に並んでいる
        parent = real.get(c['parent'], c['parent'])
        if c['ref'] not in needed and not any(n.startswith(c['ref'] + ' / ') for n in needed):
            continue
        if parent.startswith('new:'):
            continue                           # 親を作れなかった
        try:
            real[c['ref']] = _web_create_collection(c['name'], parent)
            made[real[c['ref']]] = c['path']
        except WriteRefused as e:
            return done, [(t('collection {path}', path=c['path']), str(e))]
        except ZoteroError as e:
            failed.append((t('collection {path}', path=c['path']), str(e)))
    for j in jobs:
        new = [real.get(r, r) for r in j['new']]
        if any(r.startswith('new:') for r in new):
            failed.append((j['key'], t('its collection could not be made')))
            continue
        try:
            _web_patch(j['item'], j['version'], {'collections': new})
            done.append(j['key'])
        except WriteRefused as e:
            failed.append((j['key'], str(e)))
            return done, failed
        except ZoteroError as e:
            failed.append((j['key'], str(e)))
    if keys is None and not failed:
        for c in plan['delete']:
            try:
                _web_delete_collection(c['key'], c['version'])
                made.pop(c['key'], None)
                record.setdefault('deleted', []).append(c['path'])
            except ZoteroError as e:
                failed.append((t('collection {path}', path=c['path']), str(e)))
    record['created'] = [made[real[r]] for r in real]
    return done, failed


# ---------------------------------------------------------------- 入口

SOURCES = ('auto', 'local', 'web')


def as_list(collection) -> list:
    """設定の zotero_collection（None・名前・並び）を、名前の並びにする。"""
    if not collection:
        return []
    if isinstance(collection, str):
        return [collection]
    return [c for c in collection if isinstance(c, str) and c.strip()]


def _source(source: str) -> tuple:
    """('local', ホスト) か ('web', '')。auto: 手元の Zotero が応答すればそれ、無ければウェブ API。"""
    if source in ('auto', 'local'):
        host = alive()
        if host:
            return 'local', host
        if source == 'local' or not all(credentials()):
            raise ZoteroError(t(
                'Zotero is not answering ({where}).', where=' / '.join(
                    f'{h}:{PORT}' for h in hosts())) + '\n  - '
                + t('is Zotero running?') + '\n  - '
                + t('is Settings -> Advanced -> "Allow other applications on this '
                    'computer to communicate with Zotero" on?') + '\n  - '
                + t('are you reaching for a Windows Zotero from inside WSL? (then '
                    'either put WSL2 in mirrored networking mode, or export the '
                    'library from Zotero by hand and put it at bib_file)') + '\n  - '
                + t('on a server without Zotero, use the Zotero web API: octavo bib login'))
    if not all(credentials()):
        raise ZoteroError(t('the Zotero web API needs an API key and your user ID: octavo bib login'))
    return 'web', ''


def _targets(names: list, cols: list) -> list:
    """指定したコレクションと、その下のすべて（重複なし、木の順）。"""
    keys = []
    for name in names:
        for c in subtree(resolve(name, cols)['key'], cols):
            if c['key'] not in keys:
                keys.append(c['key'])
    return [c for c in cols if c['key'] in keys]


def fetch(collection=None, fmt: str = 'biblatex', source: str = 'auto') -> tuple:
    """(bib のテキスト, どこから取ったかの説明) を返す。collection は None・名前・名前の並び。"""
    names = as_list(collection)
    kind, host = _source(source)
    shown = ', '.join(names)

    if kind == 'web':
        if not names:
            text, unpinned = web_bib(None, fmt)
        else:
            parts, unpinned = [], 0
            for c in _targets(names, tree(web_collections())):
                part, n = web_bib(c['key'], fmt)
                parts.append(part)
                unpinned += n
            text = merge_bib(parts)
        src = t('Zotero web API / {what}', what=shown or t('the whole library'))
        if unpinned:
            src += ' — ' + t('{n} {n|entry has|entries have} no pinned citation key (pin keys in '
                             'Better BibTeX to keep them stable)', n=unpinned)
        return text, src

    # コレクションは木: 指定（パス・名前・キー）を決め、その下のコレクションも取る。
    # 一覧はローカル API でしか読めないので、読めなければ指定をそのまま BBT のパスとして使う
    cols, targets = None, []
    if names:
        try:
            cols = tree(api_collections(host))
        except (urllib.error.URLError, OSError, ValueError):
            cols = None
        targets = _targets(names, cols) if cols is not None else []

    if bbt_available(host):
        # Better BibTeX が入っているなら、それで取る。答えなかったからといって内蔵の API に
        # 落とすと、文献のキーが（固定していないものは）変わり、原稿の引用が切れる。止めて知らせる
        try:
            if names and targets:
                texts = [_try(bbt_urls(host, 'collection', c['path'].replace(' / ', '/'), fmt, c['key']),
                              BBT_TIMEOUT)[0] for c in targets]
                url = shown if len(targets) == len(names) else t(
                    '{path} and {n} subcollections', path=shown, n=len(targets) - len(names))
            elif names:
                texts = [_try(bbt_urls(host, 'collection', n.replace(' / ', '/'), fmt), BBT_TIMEOUT)[0]
                         for n in names]
                url = shown
            else:
                texts = [_try(bbt_urls(host, 'library', 'library', fmt), BBT_TIMEOUT)[0]]
                url = t('the whole library')
        except ZoteroError as e:
            raise ZoteroError(t('Better BibTeX did not export the references ({why}).', why=e) + '\n  '
                              + t('Octavo does not switch to another way of reading Zotero here, because the '
                                  'citation keys could change. Try again (a large collection can take a '
                                  'while the first time), or use --source web.'))
        bad = [x for x in texts if x.strip() and not x.lstrip().startswith('@')]
        if bad:
            raise ZoteroError(t('Better BibTeX answered with something that is not BibTeX: {start}',
                                start=bad[0].strip()[:120]))
        return merge_bib(texts), f'Better BibTeX ({url})'

    # 内蔵 API に落とす
    try:
        if names:
            if cols is None:
                cols = tree(api_collections(host))
                targets = _targets(names, cols)
            text = merge_bib([api_collection_bib(host, c['key'], fmt) for c in targets])
            src = t('Zotero local API / collection {name}', name=shown)
        else:
            text = api_library_bib(host, fmt)
            src = t('Zotero local API / the whole library')
    except urllib.error.HTTPError as e:
        raise ZoteroError(t('the Zotero local API is unavailable ({why}).', why=e)
                          + '\n  ' + t('it needs Zotero 7 or newer, with Settings '
                                       '-> Advanced -> "Allow other applications" '
                                       'turned on'))
    if text.strip() and not text.strip().startswith('@'):
        raise ZoteroError(t('no BibTeX came back (check the Zotero version and '
                            'settings)'))
    return text, src


def pull(dest: Path, collection=None, fmt: str = 'biblatex',
         backup: bool = True, source: str = 'auto') -> tuple:
    """.bib を取ってきて dest に書く。前の版は .bak に退避する。"""
    text, src = fetch(collection, fmt, source)
    n = count_entries(text)
    if n == 0 and dest.exists() and count_entries(dest.read_text(encoding='utf-8', errors='replace')):
        # 一時的な失敗や設定の誤りで、今ある .bib を空にしないように
        raise ZoteroError(t('Zotero gave no references ({source}), so {path} was left as it is. If the '
                            'collection really is empty now, delete the file and pull again.',
                            source=src, path=dest))
    dest.parent.mkdir(parents=True, exist_ok=True)
    if backup and dest.exists():
        bak = dest.with_suffix(dest.suffix + '.bak')
        bak.write_text(dest.read_text(encoding='utf-8', errors='replace'),
                       encoding='utf-8')
    dest.write_text(text, encoding='utf-8')
    return n, src


def collections(source: str = 'auto') -> list:
    """コレクションの木（`tree()` の形）。手元の Zotero か、ウェブ API から。"""
    kind, host = _source(source)
    if kind == 'web':
        return tree(web_collections())
    try:
        return tree(api_collections(host))
    except urllib.error.HTTPError as e:
        raise ZoteroError(t('cannot list the collections ({why})', why=e))
