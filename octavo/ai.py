# -*- coding: utf-8 -*-
"""`octavo ai` — 決まった頼みごと（仕事）を AI に渡して、答えをファイルに受け取る。

Octavo が話すのは OpenAI 互換の口（`<ai_url>/chat/completions`）だけ。Ollama・LM Studio・
llama.cpp の server・vLLM はどれもこれを出すので、手元のモデルもクラウドの API も同じ設定で使える。
モデルを入れる・選ぶ・動かすのはその口の側で、Octavo は何も入れない（標準ライブラリの urllib だけ）。

- **仕事はファイル**（`templates/ai/<名前>.md`。ほかのひな型と同じに、プロジェクトの `templates/ai/`
  とユーザーの `~/.config/octavo/templates/ai/` が同梱のものに勝ち、足せば仕事が増える）。冒頭に
  title・input（text / pdf / image / pdf-pages）・output（書き出す先。{dir} {name} {task}）、本文が AI への指示。
- **原稿は書き換えない。** 答えは output のファイルに書くだけで、どう使うかは人が決める。書き出す
  ファイルの1行目に印（`<!-- octavo ai … -->`）を付け、印のないファイル（自分で書いたもの）と原稿・
  付録は上書きしない。
- **共有できないもの**（`ai_private`。既定は `refs/private/`）は、手元の口（localhost と `ai_allow`）
  にしか送らない。
- つなぎ先は 環境変数（OCTAVO_AI_URL など）→ octavo.toml → 同じマシンの共通の設定ファイル
  （`~/.config/refolio/env` の AI_URL など。sharedenv.py）の順。ai_allow / AI_ALLOW は足し合わせず、
  勝った側の値だけを使う。
- 鍵は環境変数 `OCTAVO_AI_KEY` だけから読む（設定ファイルは git に入るので書かない。共通の設定ファイル
  からも読まない）。
- 文字層の無い PDF を文字にするところは、Refolio（`refolio text`）があれば任せる（`_refolio_text`）。
"""
from __future__ import annotations

import base64
import ipaddress
import json
import os
import re
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from . import __version__
from . import md as mdlib
from . import tmpl
from .i18n import t

IMAGE_TYPES = {'.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp',
               '.gif': 'image/gif'}
INPUTS = ('text', 'pdf', 'image', 'pdf-pages')
# 仕事の冒頭の writing: 原稿を送るときに、その範囲の推敲のルールを添える（rules）か、
# octavo revise の回に分けて1回ずつ頼む（revise）
WRITING = ('rules', 'revise')
PASS = '=== {title} ==='
MARK = '<!-- octavo ai: '
PAGE = '=== page {n} ==='


class AIError(Exception):
    pass


@dataclass
class Task:
    name: str
    title: str
    inputs: tuple
    output: str
    prompt: str
    path: Path
    layer: str = ''
    writing: str = ''                 # '' | rules（推敲のルールを添える）| revise（推敲の回ごとに頼む）
    refolio: bool = False             # 冒頭に refolio: text。PDF なら refolio text に任せてよい（文字起こし）


def tasks(root: Path | None = None) -> dict:
    """{名前: Task}。プロジェクト・ユーザー・同梱の templates/ai/ から。"""
    out = {}
    for rel, p in sorted(tmpl.tree(['ai'], root).items()):
        if not rel.endswith('.md') or '/' in rel:
            continue
        name = rel[:-3]
        meta, body = mdlib.split_front_matter(p.read_text(encoding='utf-8'))
        raw = meta.get('input') or ['text']
        inputs = tuple(x for x in ([raw] if isinstance(raw, str) else raw) if x in INPUTS) or ('text',)
        layer = tmpl.resolve(f'ai/{rel}', root)[0]
        writing = str(meta.get('writing') or '').strip().lower()
        out[name] = Task(name, str(meta.get('title') or name), inputs,
                         str(meta.get('output') or 'notes/ai/{name}.{task}.md'), body.strip(), p, layer,
                         writing if writing in WRITING else '',
                         str(meta.get('refolio') or '').strip().lower() == 'text')
    return out


# ---------------------------------------------------------------- つなぎ先

@dataclass
class Endpoint:
    url: str
    model: str
    timeout: int
    key: str | None = None
    allow: tuple = ()

    @property
    def local(self) -> bool:
        """手元の口か（localhost・ループバック・ai_allow に書いたもの）。"""
        host = (urllib.parse.urlsplit(self.url).hostname or '').lower()
        if host in ('localhost',) or host in {a.lower() for a in self.allow}:
            return True
        try:
            return ipaddress.ip_address(host).is_loopback
        except ValueError:
            return False


def settings(cfg) -> dict:
    """{キー: (値, どこから)}。キーは url・model・timeout・allow、どこからは env・config・file・default。

    順番は 環境変数（OCTAVO_AI_URL・OCTAVO_AI_MODEL）→ octavo.toml → 共通の設定ファイル
    （AI_URL・AI_MODEL・AI_TIMEOUT・AI_ALLOW）。接頭辞の無い AI_URL などの環境変数は読まない。"""
    from . import sharedenv
    shared = sharedenv.load()
    explicit = getattr(cfg, 'explicit', None)
    out = {}
    for key, env, name in (('url', 'OCTAVO_AI_URL', 'AI_URL'), ('model', 'OCTAVO_AI_MODEL', 'AI_MODEL')):
        if os.environ.get(env):
            out[key] = (os.environ[env], 'env')
        elif cfg[f'ai_{key}']:
            out[key] = (cfg[f'ai_{key}'], 'config')
        elif shared.get(name):
            out[key] = (shared[name], 'file')
        else:
            out[key] = (None, None)
    timeout = shared.get('AI_TIMEOUT', '')
    if (explicit is None or 'ai_timeout' not in explicit) and timeout.strip().isdigit() and int(timeout) > 0:
        out['timeout'] = (int(timeout), 'file')
    else:
        out['timeout'] = (int(cfg['ai_timeout']), 'config' if explicit and 'ai_timeout' in explicit else 'default')
    # 手元とみなすホストは、書いてある側の値だけ（足し合わせると、非公開のファイルを送ってよい先が広がる）
    if cfg['ai_allow']:
        out['allow'] = (tuple(cfg['ai_allow']), 'config')
    elif shared.get('AI_ALLOW', '').strip():
        out['allow'] = (tuple(h.strip() for h in shared['AI_ALLOW'].split(',') if h.strip()), 'file')
    else:
        out['allow'] = ((), None)
    return out


def endpoint(cfg) -> Endpoint:
    """環境変数・設定・共通の設定ファイルから。どこにも口がなければ AIError。"""
    from . import sharedenv
    got = settings(cfg)
    url, model = got['url'][0], got['model'][0]
    if not url:
        raise AIError(t('no AI is set: write ai_url (and ai_model) in octavo.toml, or AI_URL (and '
                        'AI_MODEL) in {path}, or set OCTAVO_AI_URL (for example http://localhost:11434/v1 '
                        'for Ollama)', path=sharedenv.path()))
    if not model:
        raise AIError(t('no AI model is set: write ai_model in octavo.toml, or AI_MODEL in {path}, or '
                        'set OCTAVO_AI_MODEL', path=sharedenv.path()))
    return Endpoint(url.rstrip('/'), model, got['timeout'][0], os.environ.get('OCTAVO_AI_KEY') or None,
                    got['allow'][0])


def _post(ep: Endpoint, path: str, body: dict) -> dict:
    headers = {'Content-Type': 'application/json', 'User-Agent': f'octavo/{__version__}'}
    if ep.key:
        headers['Authorization'] = f'Bearer {ep.key}'
    req = urllib.request.Request(ep.url + path, data=json.dumps(body).encode('utf-8'),
                                 headers=headers, method='POST')
    return _send(req, ep)


def _send(req, ep: Endpoint) -> dict:
    # 非公開のファイルを送ってよい先（この機械・ai_allow）へは、プロキシがあっても直接つなぐ。
    # 通すと、中身を読む機械が1つ増える
    direct = ep.local and urllib.request.getproxies()
    send = urllib.request.build_opener(urllib.request.ProxyHandler({})).open if direct else urllib.request.urlopen
    try:
        with send(req, timeout=ep.timeout) as r:
            return json.loads(r.read().decode('utf-8', 'replace'))
    except urllib.error.HTTPError as e:
        detail = e.read().decode('utf-8', 'replace')[:300].strip()
        raise AIError(t('the AI at {url} answered {code}: {detail}', url=ep.url, code=e.code,
                        detail=detail or e.reason)) from e
    except (urllib.error.URLError, OSError) as e:
        reason = getattr(e, 'reason', e)
        raise AIError(t('could not reach the AI at {url} ({reason}) — is the server running?',
                        url=ep.url, reason=reason)) from e
    except ValueError as e:
        raise AIError(t('the AI at {url} did not answer in JSON', url=ep.url)) from e


def ask(ep: Endpoint, prompt: str, text: str | None = None, image: tuple | None = None) -> str:
    """1回の問い合わせ。image は (MIME, バイト列)。答えの本文を返す。"""
    content: list | str
    if image is None:
        content = text or ''
    else:
        content = [{'type': 'image_url',
                    'image_url': {'url': f'data:{image[0]};base64,' + base64.b64encode(image[1]).decode('ascii')}}]
        if text:
            content.insert(0, {'type': 'text', 'text': text})
    got = _post(ep, '/chat/completions', {
        'model': ep.model, 'stream': False,
        'messages': [{'role': 'system', 'content': prompt}, {'role': 'user', 'content': content}]})
    try:
        return str(got['choices'][0]['message']['content']).strip()
    except (KeyError, IndexError, TypeError) as e:
        raise AIError(t('the AI at {url} answered without a message', url=ep.url)) from e


def check(cfg) -> dict:
    """つなぎ先が答えるか（GET <ai_url>/models）。{url, model, local, ok, models, error}。"""
    try:
        ep = endpoint(cfg)
    except AIError as e:
        return {'url': None, 'model': None, 'local': None, 'ok': False, 'models': [], 'error': str(e),
                'from': {k: v[1] for k, v in settings(cfg).items()}}
    out = {'url': ep.url, 'model': ep.model, 'local': ep.local, 'ok': False, 'models': [], 'error': None,
           'from': {k: v[1] for k, v in settings(cfg).items()}}
    headers = {'User-Agent': f'octavo/{__version__}'}
    if ep.key:
        headers['Authorization'] = f'Bearer {ep.key}'
    try:
        got = _send(urllib.request.Request(ep.url + '/models', headers=headers), ep)
        out['models'] = sorted(str(m.get('id')) for m in got.get('data', []) if isinstance(m, dict))
        out['ok'] = True
        if out['models'] and ep.model not in out['models']:
            out['error'] = t('the server does not list the model {model}', model=ep.model)
    except AIError as e:
        out['error'] = str(e)
    return out


# ---------------------------------------------------------------- 入力と出力

@dataclass
class Job:
    task: Task
    source: Path
    kind: str                         # text | pdf | image | pdf-pages
    text: str | None = None
    lines: tuple | None = None        # (始め, 終わり)。原稿の一部だけのとき
    section: str | None = None
    output: Path | None = None
    private: bool = False
    pages: list = field(default_factory=list)      # pdf-pages の画像（バイト列）
    passes: list = field(default_factory=list)     # writing: revise のとき [(見出し, 送る本文)]
    scan: bool = False                # 文字層の無い PDF。送る前に refolio text で文字にする


def is_private(cfg, path: Path) -> bool:
    root = Path(cfg.root).resolve()
    try:
        rel = path.resolve().relative_to(root).as_posix()
    except ValueError:
        return False
    for p in cfg['ai_private'] or ():
        p = p.replace('\\', '/').strip('/')
        if rel == p or rel.startswith(p + '/'):
            return True
    return False


def _kind(task: Task, path: Path) -> str:
    ext = path.suffix.lower()
    if ext in IMAGE_TYPES:
        if 'image' not in task.inputs:
            raise AIError(t('the task {task} does not take images (it takes: {kinds})',
                            task=task.name, kinds=', '.join(task.inputs)))
        return 'image'
    if ext == '.pdf':
        for k in ('pdf', 'pdf-pages'):
            if k in task.inputs:
                return k
        raise AIError(t('the task {task} does not take PDFs (it takes: {kinds})',
                        task=task.name, kinds=', '.join(task.inputs)))
    if 'text' not in task.inputs:
        raise AIError(t('the task {task} does not take text files (it takes: {kinds})',
                        task=task.name, kinds=', '.join(task.inputs)))
    return 'text'


def _pdf_text(path: Path) -> str | None:
    """PDF の文字層。文字が無ければ（スキャンなど）、refolio があれば None（送る前に文字にする）。"""
    tool = shutil.which('pdftotext')
    if not tool:
        if refolio():
            return None
        raise AIError(t('reading a PDF needs pdftotext (poppler-utils / poppler)'))
    r = subprocess.run([tool, '-enc', 'UTF-8', '-layout', str(path), '-'], capture_output=True)
    text = r.stdout.decode('utf-8', 'replace').strip()
    if r.returncode or not text:
        if refolio():
            return None
        raise AIError(t('{file} has no text to read (a scan? transcribe it with the ocr task first, or '
                        'install Refolio: pip install refolio)', file=path.name))
    return text


# ---------------------------------------------------------------- Refolio（文字層の無い PDF）

def refolio() -> str | None:
    """PATH にある refolio。無ければ None（無くても動く。そのときは今までの道）。"""
    return shutil.which('refolio')


def _refolio_cmd() -> list:
    return [refolio() or 'refolio']


class _NoTextCommand(Exception):
    """refolio が古く、text コマンドが無い。"""


def _refolio_text(path: Path, ep: Endpoint | None, engine: str, say) -> tuple:
    """refolio text --json。(Markdown, {ページ: エンジン})。ページの印は PAGE と同じ形。

    送り先は Octavo が決めて渡す（--ai-url・--ai-model・--ai-allow）。渡すのは手元の口だけで、
    それ以外のときは AI を使わないエンジン（ndlocr）を頼む。refolio も送る前に手元かを確かめる。"""
    cmd = _refolio_cmd() + ['text', str(path), '--json', '--engine', engine]
    env = None
    if ep is not None and engine in ('auto', 'ai'):
        cmd += ['--ai-url', ep.url, '--ai-model', ep.model, '--ai-allow', ','.join(ep.allow)]
        # 待つ時間も Octavo の設定（ai_timeout）にそろえる。refolio はこれを AI_TIMEOUT より先に見る
        env = dict(os.environ, REFOLIO_AI_TIMEOUT=str(ep.timeout))
    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf-8',
                            errors='replace')
    result, error = None, None
    for line in proc.stdout:
        try:
            got = json.loads(line)
        except ValueError:
            continue
        if not isinstance(got, dict):
            continue
        if got.get('event') == 'progress':
            say(t('refolio: {done} of {total} ({stage})', done=got.get('done'), total=got.get('total'),
                  stage=got.get('stage', '')))
        elif got.get('event') == 'result':
            result = got
        elif got.get('event') == 'error':
            error = str(got.get('message') or '')
    err = proc.stderr.read()
    proc.wait()
    if result is not None and proc.returncode == 0:
        return str(result.get('text') or ''), dict(result.get('engines') or {})
    if error:
        raise AIError(t('refolio could not read {file}: {why}', file=path.name, why=error))
    if proc.returncode == 2 and 'invalid choice' in err:
        raise _NoTextCommand()
    raise AIError(t('refolio could not read {file}: {why}', file=path.name,
                    why=(err.strip().splitlines() or [str(proc.returncode)])[-1]))


def _refolio_engine(job: Job, ep: Endpoint | None) -> str | None:
    """refolio text に頼むエンジン。手元の口なら auto（文字層 → NDLOCR-Lite → その口）、
    口が無ければ auto（AI を使わずに済むところまで）、手元でない口のとき非公開のファイルなら ndlocr
    （どこにも送らない）。手元でない口で非公開でもない文字起こしは None（今までの道で、その口に送る）。"""
    if ep is None:
        return 'auto'
    if ep.local:
        return 'auto'
    if job.private or job.scan:
        return 'ndlocr'
    return None


def _engines(used: dict) -> str:
    counts: dict = {}
    for e in used.values():
        counts[e] = counts.get(e, 0) + 1
    return ', '.join(f'{e} {n}' for e, n in counts.items())


def _pdf_pages(path: Path) -> list:
    tool = shutil.which('pdftoppm')
    if not tool:
        raise AIError(t('reading the pages of a PDF needs pdftoppm (poppler-utils / poppler)'))
    with tempfile.TemporaryDirectory() as d:
        r = subprocess.run([tool, '-r', '150', '-png', str(path), str(Path(d) / 'page')], capture_output=True)
        if r.returncode:
            raise AIError(t('pdftoppm could not read {file}', file=path.name))
        return [p.read_bytes() for p in sorted(Path(d).glob('page*.png'),
                                                 key=lambda p: int(re.sub(r'\D', '', p.stem) or 0))]


def _manuscripts(cfg) -> set:
    out = set()
    for d in cfg.documents.values():
        out.add(Path(d.src).resolve())
        if d.appendix:
            out.add(Path(d.appendix).resolve())
    return out


def output_path(cfg, task: Task, source: Path, section: str | None = None) -> Path:
    root = Path(cfg.root)
    try:
        rel_dir = source.resolve().parent.relative_to(root.resolve()).as_posix()
    except ValueError:
        rel_dir = source.resolve().parent.as_posix()
    name = source.stem + (f'.{section}' if section else '')
    pattern = task.output.replace('{dir}', rel_dir).replace('{name}', name).replace('{task}', task.name)
    p = Path(pattern)
    return (p if p.is_absolute() else root / p).resolve()


def prepare(cfg, task: Task, source: Path, lines: tuple | None = None, section: str | None = None,
            out: Path | None = None, force: bool = False) -> Job:
    """送るものを揃える（まだ送らない）。書き出し先が自分のファイル・原稿なら AIError。"""
    source = Path(source)
    if not source.is_file():
        raise AIError(t('no such file: {file}', file=source))
    kind = _kind(task, source)
    job = Job(task, source, kind, lines=lines, section=section, private=is_private(cfg, source))
    if kind == 'text':
        text = source.read_text(encoding='utf-8', errors='replace')
        if section:
            from . import translation as trmod
            found = {s.key: s for s in trmod.sections(text)}
            if section not in found:
                raise AIError(t('no section {key} in {file} (sections: {keys})', key=section,
                                file=cfg.rel(source), keys=', '.join(found) or t('none')))
            text = found[section].text
        elif lines:
            a, b = lines
            text = '\n'.join(text.split('\n')[a - 1:b])
        job.text = text
        if task.writing:
            _with_writing(cfg, job, source, lines, section)
    elif kind == 'pdf':
        job.text = _pdf_text(source)
        job.scan = job.text is None
    job.output = Path(out).resolve() if out else output_path(cfg, task, source, section)
    if job.output in _manuscripts(cfg) or job.output == source.resolve():
        raise AIError(t('{file} is a manuscript (or the file sent); octavo ai never writes over it',
                        file=cfg.rel(job.output)))
    if job.output.is_file() and not force and not job.output.read_text(
            encoding='utf-8', errors='replace').startswith(MARK):
        raise AIError(t('{file} is already there and octavo ai did not write it — pass --out, or --force '
                        'to replace it', file=cfg.rel(job.output)))
    return job


def _with_writing(cfg, job: Job, source: Path, lines, section) -> None:
    """原稿なら、推敲のルール（octavo revise と同じもの）を添えるか、回に分ける。"""
    from . import revise as revmod
    from . import writing as writingmod
    doc = writingmod.doc_for_file(cfg, source)
    if doc is None:
        return
    got = revmod.collect(cfg, doc)
    rel = cfg.rel(source)
    if section:
        from . import translation as trmod
        found = {s.key: s for s in trmod.sections(source.read_text(encoding='utf-8', errors='replace'))}
        s = found[section]
        lines = (s.line, s.line + s.text.count('\n'))
    if job.task.writing == 'rules':
        rules = revmod.rules_text(got, rel, lines)
        if rules:
            job.text = rules + '\n# ' + t('Text') + '\n\n' + job.text
    else:
        job.passes = [(p['title'], p['text']) for p in revmod.passes(got, rel, lines, every=True)]


def run(cfg, job: Job, ep: Endpoint | None, say=lambda s: None) -> str:
    """送って、答えを job.output に書く。書いた本文を返す。ep が None（口が無い）でも、
    refolio text だけで済む仕事（文字起こし）は動く。"""
    who = ep.model if ep else ''
    answer = None
    if (job.scan or (job.kind == 'pdf-pages' and job.task.refolio)) and refolio():
        engine = _refolio_engine(job, ep)
        if engine:
            say(t('reading {file} with refolio text ({engine}) …', file=job.source.name, engine=engine))
            try:
                text, used = _refolio_text(job.source, ep, engine, say)
            except _NoTextCommand:
                if job.scan:
                    raise AIError(t('{file} has no text layer, and this refolio has no text command '
                                    '(Refolio 0.1.6 or later)', file=job.source.name))
                say(t('this refolio has no text command (Refolio 0.1.6 or later); asking the AI page by page'))
            else:
                if job.scan:
                    job.text = text
                else:
                    answer, who = text.rstrip(), f'refolio ({_engines(used)})'
    if job.scan and job.text is None:
        raise AIError(t('{file} has no text to read (a scan? transcribe it with the ocr task first, or '
                        'install Refolio: pip install refolio)', file=job.source.name))
    if answer is None:
        ep = ep or endpoint(cfg)                           # 口が無ければ、ここでいつもの言葉で知らせる
        answer = _ask_ai(cfg, job, ep, say)
        who = ep.model
    where = cfg.rel(job.source) + (f' {job.section}' if job.section else '') \
        + (f' lines {job.lines[0]}-{job.lines[1]}' if job.lines else '')
    head = (f'{MARK}{job.task.name} | {where} | {who} | '
            f'{datetime.now().isoformat(timespec="seconds")} -->\n\n')
    job.output.parent.mkdir(parents=True, exist_ok=True)
    job.output.write_text(head + answer.rstrip() + '\n', encoding='utf-8')
    return answer


def _ask_ai(cfg, job: Job, ep: Endpoint, say) -> str:
    if job.private and not ep.local:
        raise AIError(t('{file} is in {where}, which is sent only to an AI on this machine (localhost, or '
                        'ai_allow); {url} is not', file=job.source.name,
                        where=', '.join(cfg['ai_private']), url=ep.url))
    say(t('asking {model} at {url} ({task}) …', model=ep.model, url=ep.url, task=job.task.name))
    if job.kind == 'image':
        answer = ask(ep, job.task.prompt, image=(IMAGE_TYPES[job.source.suffix.lower()], job.source.read_bytes()))
    elif job.kind == 'pdf-pages':
        pages = _pdf_pages(job.source)
        parts = []
        for n, png in enumerate(pages, 1):
            say(t('page {n} of {total}', n=n, total=len(pages)))
            parts.append(PAGE.format(n=n) + '\n\n' + ask(ep, job.task.prompt, image=('image/png', png)))
        answer = '\n\n'.join(parts)
    elif job.passes:
        parts = []
        for n, (title, text) in enumerate(job.passes, 1):
            say(t('pass {n} of {total}', n=n, total=len(job.passes)))
            parts.append(PASS.format(title=title) + '\n\n' + ask(ep, job.task.prompt, text=text))
        answer = '\n\n'.join(parts)
    else:
        answer = ask(ep, job.task.prompt, text=job.text)
    return answer
