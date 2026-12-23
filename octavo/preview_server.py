# -*- coding: utf-8 -*-
"""`octavo preview-server`: VS Code のプレビューのための常駐（保存してから表示まで1秒ほどにする）。

`octavo build … --compile --json` を保存のたびに起こす代わりに、プレビューのあいだ動かしておく。

  - Typst は動かし続ける。Rust の octavo があれば `octavo typst-server`（Typst をライブラリとして中に
    持ち、頼まれたら組む。66 ページのプリントの組み直しが 0.07 秒ほど）、なければ `typst watch`
    （書き込みに気づいて組む。同じく 0.3 秒ほど）。どちらも前に組んだ結果を覚えていて、少し直した
    だけなら組み直しが速い。組む中身（.typ）は今までどおり build が書く
  - 組んだあとのこと（付録を別の PDF に分ける、入りきらないスライドを分ける）は、PDF を返したあとに回す。
    スライドを分けて中身が変わったら、組み直した PDF を `updated` で知らせる
  - Python の起動と読み込みも1回で済む

標準入力に1行1つの JSON で頼み、標準出力に1行1つの JSON で答える:

  {"id": 1, "doc": "<名前>", "to": "<形式>"}   -> {"id": 1, "ok": …, "results": [ … ]}（build --json と同じ形）
                                               -> あとで {"event": "updated", "id": 1, "compiled": "<PDF>"}
  {"quit": true} か、標準入力が閉じる          -> watch を止めて終わる

出来上がる PDF（build/ の中）は `octavo build` と同じ。プリントの付録を分けるときだけ、プレビューは
付録までの1冊（`<名前>.preview.pdf`）を見せ、本文だけの PDF は手が空いたときに作る。
"""
from __future__ import annotations

import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

from .i18n import t

IDLE = 1.5                 # 手の空いた時間がこれだけ続いたら、後回しの仕事をする（秒）
NOTICE = 0.35              # watch が書き込みに気づくまでの待ち（Typst は 0.1 秒ほどまとめてから組む）。
                           # これだけ待っても組み始めなければ、中身は変わっていない（秒）
MAX_WATCHES = 4
REST = 600                 # 頼みがこれだけ来なければ watch を止めてメモリを返す（秒）。次の頼みでまた起こす

_STATUS = re.compile(r'^\[[\d:]+\] (compiling|compiled)\b(.*)$')


class Watch:
    """`typst watch` 1つ。組み始め・組み終わりを数える。"""

    def __init__(self, args: list, cwd: Path):
        self.args = args
        self.cwd = cwd
        self.cond = threading.Condition()
        self.started = 0
        self.finished = 0
        self.last_start = 0.0
        self.last_event = 0.0
        self.ok = True
        self.output = ''
        self.used = time.monotonic()
        self.seen = 0                  # 答えたときまでに組み始めた数
        self.proc = subprocess.Popen(['typst', 'watch', *args], cwd=str(cwd),
                                     stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, text=True, encoding='utf-8',
                                     errors='replace', bufsize=1)
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self) -> None:
        collecting, lines = False, []
        for line in self.proc.stdout:
            line = line.rstrip('\n')
            m = _STATUS.match(line)
            with self.cond:
                if m and m.group(1) == 'compiling':
                    collecting, lines = False, []
                    self.started += 1
                    self.last_start = self.last_event = time.monotonic()
                elif m:
                    self.finished += 1
                    self.last_event = time.monotonic()
                    self.ok = 'error' not in m.group(2)
                    self.output = ''
                    collecting, lines = not self.ok, []
                elif collecting:
                    if line.startswith(('watching ', 'writing to ')):
                        collecting = False
                    else:
                        lines.append(line)
                        self.output = '\n'.join(lines).strip()
                self.cond.notify_all()
        with self.cond:
            self.finished = self.started = max(self.started, self.finished)
            self.ok, self.output = False, self.output or t('typst watch stopped')
            self.cond.notify_all()

    def alive(self) -> bool:
        return self.proc.poll() is None

    def wait(self, since: float, timeout: float = 120.0) -> tuple:
        """組む中身を書き終えた時刻 since より後に始まった組版が終わるまで待つ。(終了コード, 出力)。
        build は中身を1回で置き換える（書きかけを Typst が読まない）ので、since の後に始まった組版は
        最後の中身を読んでいる。NOTICE 待っても始まらなければ（中身が変わらなかった）、今の結果を返す。
        組んでいる最中なら、その組版が終わるのは待つ。"""
        end = time.monotonic() + timeout
        with self.cond:
            while True:
                now = time.monotonic()
                done = self.started == self.finished
                if done and self.last_start > since:
                    break
                if done and now - since >= NOTICE:
                    break
                if now >= end or not self.alive():
                    break
                self.cond.wait(0.02)
            self.used = time.monotonic()
            self.seen = self.started
            return (0 if self.ok else 1), self.output

    def behind(self) -> bool:
        """答えたあとに組み始めた（気づくのが遅れた書き込みがあった）か。"""
        with self.cond:
            return self.started > self.seen

    def stop(self) -> None:
        if self.alive():
            self.proc.terminate()
            try:
                self.proc.wait(3)
            except subprocess.TimeoutExpired:
                self.proc.kill()


PROBE = 'octavo typst-server 1'      # rust/src/typeset.rs の PROBE と同じ


class RustTypst:
    """`octavo typst-server`（Rust）1つ。1行の JSON で頼み、組み終わるまで待って答えを受ける。"""

    def __init__(self, exe: Path):
        self.exe = exe
        self.proc = subprocess.Popen([str(exe), 'typst-server'], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                                     encoding='utf-8', errors='replace', bufsize=1)
        self.lock = threading.Lock()
        self.next_id = 0

    @classmethod
    def find(cls):
        """使える Rust の octavo を起こす。なければ None（typst watch を使う）。"""
        from . import paths
        for exe in paths.rust_octavos():
            try:
                r = subprocess.run([str(exe), 'typst-server', '--probe'], capture_output=True,
                                   text=True, encoding='utf-8', errors='replace', timeout=20,
                                   stdin=subprocess.DEVNULL)
            except (OSError, subprocess.TimeoutExpired):
                continue
            if r.returncode == 0 and r.stdout.strip() == PROBE:
                return cls(exe)
        return None

    def alive(self) -> bool:
        return self.proc.poll() is None

    def ask(self, req: dict) -> dict:
        """頼んで答えを待つ。止まっていれば OSError。"""
        with self.lock:
            self.next_id += 1
            req = dict(req, id=self.next_id)
            try:
                self.proc.stdin.write(json.dumps(req, ensure_ascii=False) + '\n')
                self.proc.stdin.flush()
                line = self.proc.stdout.readline()
            except (OSError, ValueError) as e:
                raise OSError(str(e)) from e
            if not line:
                raise OSError('octavo typst-server stopped')
            return json.loads(line)

    def rest(self) -> None:
        with self.lock:
            try:
                self.proc.stdin.write('{"rest": true}\n')
                self.proc.stdin.flush()
            except OSError:
                pass

    def stop(self) -> None:
        if self.alive():
            try:
                self.proc.stdin.write('{"quit": true}\n')
                self.proc.stdin.close()
                self.proc.wait(3)
            except (OSError, subprocess.TimeoutExpired):
                self.proc.kill()


def typst_request(cmd: list, cwd: Path, pdf: Path) -> dict:
    """`typst compile --root R [--input k=v] main.typ [out.pdf]` を typst-server への頼みに。"""
    cwd = Path(cwd).resolve()
    root, inputs, files = cwd, {}, []
    args = list(cmd[2:])
    i = 0
    while i < len(args):
        a = args[i]
        if a == '--root' and i + 1 < len(args):
            root = (cwd / args[i + 1]).resolve()
            i += 2
        elif a == '--input' and i + 1 < len(args):
            k, _, v = args[i + 1].partition('=')
            inputs[k] = v
            i += 2
        else:
            files.append(a)
            i += 1
    return {'root': str(root), 'main': str((cwd / files[0]).resolve()),
            'pdf': str(Path(pdf).resolve()), 'inputs': inputs, 'cwd': str(cwd)}


class RustJob:
    """typst-server に頼んだ1つ（答えたあとに中身が変わっていたら組み直す。Watch と同じ窓口）。"""

    def __init__(self, rust: RustTypst, req: dict):
        self.rust, self.req = rust, req

    def behind(self) -> bool:
        """答えたあとに中身が変わった（後回しの仕事が .typ を書き直した）か。変わっていれば組み直す。"""
        try:
            return bool(self.rust.ask(self.req).get('changed'))
        except OSError:
            return False

    def wait(self, since: float, timeout: float = 120.0) -> tuple:
        return 0, ''


class Server:
    """build.COMPILER として組版を引き受け、後回しの仕事を持つ。"""

    def __init__(self, rust: 'RustTypst | None' = None):
        self.rust = rust               # Rust の Typst（なければ typst watch）
        self.resting = True            # Typst に覚えさせているものを手放したあとか
        self.watches: dict = {}
        self.now: list = []            # 答えたあとすぐにする仕事 [(鍵, 関数)]
        self.idle: dict = {}           # 手が空いたらする仕事 {鍵: 関数}
        self.request_start = 0.0
        self.touched: list = []        # この頼みで使った watch
        self.last: list = []           # 画面の更新を知らせたあとにする仕事（build.write_pdfpc）

    # -- build.COMPILER の窓口 ---------------------------------------------
    def compile(self, cmd: list, cwd: Path, pdf: Path) -> tuple:
        self.resting = False
        if self.rust is not None:
            req = typst_request(cmd, cwd, pdf)
            try:
                got = self.rust.ask(req)
            except OSError as e:
                print(f'octavo preview-server: {e}; typst watch from now on', file=sys.stderr)
                self.rust = None
            else:
                self.touched.append(RustJob(self.rust, req))
                return (0 if got.get('ok') else 1), got.get('output', '')
        args = list(cmd[2:])
        if args and args[-1].endswith('.pdf'):
            args = args[:-1]
        args.append(str(Path(pdf).resolve()))
        key = (str(Path(cwd).resolve()), tuple(args))
        w = self.watches.get(key)
        if w is None or not w.alive():
            self._limit()
            w = self.watches[key] = Watch(args, Path(cwd))
        self.touched.append(w)
        from . import build
        # この頼みで最後に書いた時刻から（何も書かなかったなら頼みの始まりから）
        return w.wait(max(build.LAST_WRITE, self.request_start))

    def later(self, fn, now: bool, key: str) -> None:
        self.idle.pop(key, None)
        if now:
            self.now.append((key, fn))
        else:
            self.idle[key] = fn

    def finish(self) -> None:
        """画面の更新を知らせたあとの仕事。"""
        jobs, self.last = self.last, []
        for fn in jobs:
            _quietly(fn)

    def _limit(self) -> None:
        live = sorted(self.watches.items(), key=lambda kv: kv[1].used)
        while len(live) >= MAX_WATCHES:
            k, w = live.pop(0)
            w.stop()
            self.watches.pop(k, None)

    @property
    def in_memory(self) -> bool:
        """組んだ文書を覚えていて、そこから PDF を書いたりページを切ったりできるか（Rust の Typst）。"""
        return self.rust is not None

    def rust_ask(self, req: dict) -> dict | None:
        """Another request to the resident Rust octavo (slide cuts: prepare.rust_cuts), whose
        documents it keeps. None without one."""
        if self.rust is None:
            return None
        try:
            return self.rust.ask(req)
        except OSError:
            return None

    def rust_run(self, exe: str, command: str, req: dict) -> dict | None:
        """`octavo <command>`'s request (prepare.call) answered by the resident Rust octavo, if it
        is the binary `exe` (so it knows the command). None otherwise."""
        if self.rust is None or Path(self.rust.exe).resolve() != Path(exe).resolve():
            return None
        try:
            ans = self.rust.ask({'run': command, 'request': req})
        except OSError:
            return None
        if not isinstance(ans, dict) or 'error' in ans:
            return None
        ans.pop('id', None)
        return ans

    def typst_query(self, typ: Path, root: str, marks=(), exports=(), pdf: bool = True):
        """typ を組み（組んだばかりで変わっていなければ組み直さない）、目印を読み（marks:
        {label: [{value, page}]}）、ページを切り出す（exports: (from, to, pdf) の並び）。
        pdf: 横の .pdf も書くか（測るだけなら False）。Rust の Typst がなければ None（呼ぶ側が
        typst を起こす）。"""
        if self.rust is None:
            return None
        typ = Path(typ)
        cmd = ['typst', 'compile', '--root', str(root), typ.name, str(typ.with_suffix('.pdf'))]
        req = typst_request(cmd, typ.parent, typ.with_suffix('.pdf'))
        if not pdf:
            req['pdf'] = None
        req['marks'] = list(marks)
        req['exports'] = [{'from': a, 'to': b, 'pdf': str(Path(p).resolve())} for a, b, p in exports]
        try:
            return self.rust.ask(req)
        except OSError:
            return None

    def rest(self) -> None:
        """しばらく頼みがない: Typst に覚えさせているものを手放す（次の頼みでまた読む）。"""
        self.stop(keep_rust=True)
        self.watches.clear()
        if self.rust is not None:
            self.rust.rest()
        self.resting = True

    def stop(self, keep_rust: bool = False) -> None:
        for w in self.watches.values():
            w.stop()
        if self.rust is not None and not keep_rust:
            self.rust.stop()


SERVER_PROBE = 'octavo preview-server 1'    # = rust/src/preview.rs


def rust_server() -> str | None:
    """The first Rust octavo that answers the preview itself (`preview-server --probe`)."""
    from . import paths
    if os.environ.get('OCTAVO_RUST', '').strip().lower() == 'off':
        return None
    for exe in paths.rust_octavos():
        try:
            r = subprocess.run([str(exe), 'preview-server', '--probe'], capture_output=True,
                               text=True, encoding='utf-8', timeout=10, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() == SERVER_PROBE:
            return str(exe)
    return None


def _results(results: list) -> list:
    return [{'doc': r.doc, 'target': r.target, 'ok': r.ok,
             'outputs': [str(o) for o in r.outputs],
             'compiled': str(r.compiled) if r.compiled else None,
             'report': list(r.report)} for r in results]


def serve(config_path: str) -> int:
    from . import build as buildmod
    from . import cli
    from . import config as configmod
    out = sys.stdout
    sys.stdout = sys.stderr                   # 答え以外は標準出力に出さない

    def send(obj: dict) -> None:
        out.write(json.dumps(obj, ensure_ascii=False) + '\n')
        out.flush()

    inbox: queue.Queue = queue.Queue()

    def read() -> None:
        for line in sys.stdin:
            line = line.strip()
            if line:
                try:
                    inbox.put(json.loads(line))
                except ValueError:
                    send({'ok': False, 'error': 'not JSON: ' + line[:200]})
        inbox.put({'quit': True})

    threading.Thread(target=read, daemon=True).start()
    server = Server(RustTypst.find())
    buildmod.COMPILER = server
    last_busy = time.monotonic()
    try:
        while True:
            try:
                req = inbox.get(timeout=0.25)
            except queue.Empty:
                if not server.resting and not server.idle and time.monotonic() - last_busy >= REST:
                    server.rest()
                if server.idle and time.monotonic() - last_busy >= IDLE:
                    key, fn = next(iter(server.idle.items()))
                    server.idle.pop(key)
                    _quietly(fn)
                    server.finish()
                    last_busy = time.monotonic()
                continue
            if req.get('quit'):
                return 0
            rid = req.get('id')
            server.request_start = time.monotonic()
            server.touched = []
            try:
                cfg = configmod.load(config_path)
                if cli.run_diagrams(cfg, quiet=True) or cli.run_tables(cfg, quiet=True):
                    send({'id': rid, 'ok': False, 'results': [],
                          'error': t('a figure or table could not be made (octavo build says why)')})
                    continue
                results = buildmod.run(cfg, doc_names=[req['doc']], targets=[req['to']],
                                       do_compile=True)
            except SystemExit as e:
                send({'id': rid, 'ok': False, 'results': [], 'error': str(e)})
                continue
            except Exception as e:                   # 常駐は止めない。この頼みだけ失敗
                send({'id': rid, 'ok': False, 'results': [], 'error': f'{type(e).__name__}: {e}'})
                continue
            send({'id': rid, 'ok': all(r.ok for r in results), 'results': _results(results)})
            # 答えたあと: 組んだものを調べる（入りきらないスライドを分けるなど）。中身が変われば
            # watch が組み直すので、それを待って知らせる
            jobs, server.now = server.now, []
            for _, fn in jobs:
                _quietly(fn)
            for w in server.touched:
                if w.behind():
                    w.wait(time.monotonic())
                    for r in results:
                        if r.compiled:
                            send({'event': 'updated', 'id': rid, 'compiled': str(r.compiled)})
                    break
            server.finish()
            last_busy = time.monotonic()
    finally:
        buildmod.COMPILER = None
        server.stop()


def _quietly(fn) -> None:
    try:
        fn()
    except Exception as e:                            # 後回しの仕事の失敗で常駐を止めない
        print(f'octavo preview-server: {type(e).__name__}: {e}', file=sys.stderr)
