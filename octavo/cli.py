# -*- coding: utf-8 -*-
"""octavo — the command line entry point.

The one-line summary shown by `--help` is in `usage_text()` below, so
it can be translated like everything else on screen.
"""
from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from . import __version__
from . import analysis as analysismod
from . import audit as auditmod
from .i18n import language, t, tag
from . import backends as be
from . import fontfetch
from . import bib as bibmod
from . import bundle as bundlemod
from . import build as buildmod
from . import check as checkmod
from . import config as configmod
from . import csl as cslmod
from . import dataset
from . import diagrams
from . import handtables
from . import doctor as doctormod
from . import envsetup
from . import lint as lintmod
from . import paths
from . import md as mdlib
from . import review as reviewmod
from . import scaffold
from . import values as valmod
from . import zotero as zoteromod


# ---------------------------------------------------------------- 表示

USAGE_LINES = (
    ('octavo build', 'build everything the config says'),
    ('octavo build example-paper --to word', 'build document example-paper as Word'),
    ('octavo build --to all --compile', 'build every format, typeset them too'),
    ('octavo watch --to beamer', 'rebuild whenever a manuscript is saved'),
    ('octavo build lecture-name --sessions', 'cut the lecture handout into one PDF per session'),
    ('octavo documents', 'list the registered manuscripts'),
    ('octavo config [set KEY VALUE]', 'show or change the common settings'),
    ('octavo analysis', 'is the analysis (.qmd) up to date?'),
    ('octavo analysis run', 'run the stale .qmd through quarto'),
    ('octavo check values', 'cross-check {{…}} against assets/values/'),
    ('octavo check values --diff [ref]', 'what moved since last time (or a git version)'),
    ('octavo check lint', 'find results typed into the manuscript'),
    ('octavo fmt [name] [--apply]', 'put the manuscripts one sentence to a line'),
    ('octavo lock [name] [--line N]', 'lock text that is settled, and see what changed since'),
    ('octavo check', 'check everything before submitting'),
    ('octavo bundle [paper name]', 'repackage it for a submission system'),
    ('octavo review returned.docx', "list a coauthor's tracked changes"),
    ('octavo data hash|status', 'record / check the data fingerprints'),
    ('octavo data track data/raw/x.csv', 'let git take a file under data/ (it is ignored by default)'),
    ('octavo check cites', 'cross-check citation keys against the .bib'),
    ('octavo bib pull --collection X', 'fetch the .bib from Zotero'),
    ('octavo csl get apa', "fetch a journal's style (CSL)"),
    ('octavo doctor', 'diagnose the environment'),
    ('octavo setup', 'install the tools (Typst, quarto, R, uv, fonts; pandoc only if needed)'),
    ('octavo env', "set up this project's R and Python packages for the analysis (.venv and renv)"),
    ('octavo init 2026-study', 'write a project skeleton'),
    ('octavo new paper|slides|lecture|analysis|figure|table name', 'add a manuscript, an analysis, a figure or a table'),
    ('octavo template list', 'which templates are in use, and how to make your own'),
    ('octavo release name v1-submitted', 'tag this version, PDF to a GitHub Release'),
    ('octavo docs [section]', 'the reference for AI assistants (octavo docs --search WORD)'),
)


def usage_text() -> str:
    """`--help` の先頭に出る一覧。"""
    width = max(len(c) for c, _ in USAGE_LINES)
    return (t('octavo — build LaTeX / Typst / Beamer / Word from a Markdown '
              'manuscript.') + '\n\n'
            + '\n'.join(f'    {c.ljust(width)}  {t(w)}' for c, w in USAGE_LINES))


def print_results(results: list, verbose: bool = True) -> int:
    bad = 0
    for r in results:
        head = f'== {r.doc} -> {t(be.get(r.target).label)} '
        print('\n' + head + '=' * max(4, 62 - len(head)))
        for line in r.report:
            print('  ' + line)
        if not r.ok:
            bad += 1
        elif r.next_step and verbose:
            print('  ' + t('next:') + ' ' + r.next_step)
    made = [o for r in results for o in r.outputs]
    print('\n' + t('made {n} {n|file|files}', n=len(made))
          + (' / ' + t('{n} failed', n=bad) if bad else ''))
    return 1 if bad else 0


# ---------------------------------------------------------------- 各コマンド

def run_analysis(cfg, args, quiet: bool = False) -> int:
    """変換の前に、古い .qmd を実行する。0 なら変換に進んでよい。

    Quarto がないだけなら止めない（変換自体は pandoc だけでできる）。
    実行して**失敗した**ときだけ止める — 古い数値のまま論文を組むと、
    本文と分析が静かに食い違うため。
    """
    if getattr(args, 'no_analysis', False) or not cfg['analysis']:
        return 0
    force = getattr(args, 'force_analysis', False)
    if not cfg['analysis_auto'] and not force:
        return 0
    report: list = []
    _, ok = analysismod.run(cfg, force=force, report=report, auto=True,
                            on_note=None if quiet else
                            (lambda m: print('  ' + m, file=sys.stderr, flush=True)))
    if report and not quiet:
        head = '== ' + t('Analysis') + ' '
        print(head + '=' * max(4, 62 - len(head)))
        for line in report:
            print('  ' + line)
    if not ok:
        print('\n' + t('the analysis failed. Building around stale numbers would '
                       'contradict the text, so this stops here.') + '\n  '
              + t('Fix it, then octavo build. To build with assets/values/ as it is: '
                  'octavo build --no-analysis'), file=sys.stderr)
        return 1
    return 0


def run_diagrams(cfg, quiet: bool = False) -> int:
    """figures/*.typ（Typst で描いた図）のうち古いものを組む。0 なら変換に進んでよい。

    分析のあとに実行する（図が assets/values/*.json を json() で読むことがあるため）。
    Typst がないだけなら止めない。組んで失敗したときだけ止める。
    """
    report: list = []
    ok = diagrams.run(cfg, report)
    if report and not quiet:
        head = '== ' + t('Figures drawn in Typst') + ' '
        print(head + '=' * max(4, 62 - len(head)))
        for line in report:
            print('  ' + line)
    if not ok:
        sys.stdout.flush()
        if quiet:
            print('\n'.join(report), file=sys.stderr)
        print('\n' + t('a figure could not be drawn, so this stops here (the PDF would '
                       'show the old one). Fix the .typ above, then build again.'),
              file=sys.stderr)
        return 1
    return 0


def run_tables(cfg, quiet: bool = False) -> int:
    """tables/*.csv（手で作る表）のうち古いものを assets/tables/ に書く。0 なら進んでよい。"""
    report: list = []
    ok = handtables.run(cfg, report)
    if report and not quiet:
        head = '== ' + t('Tables made by hand') + ' '
        print(head + '=' * max(4, 62 - len(head)))
        for line in report:
            print('  ' + line)
    if not ok:
        sys.stdout.flush()
        if quiet:
            print('\n'.join(report), file=sys.stderr)
        print('\n' + t('a table could not be made, so this stops here (the PDF would '
                       'show the old one). Fix the .csv above, then build again.'),
              file=sys.stderr)
        return 1
    return 0


def cmd_build(args) -> int:
    cfg = configmod.load(args.config)
    quiet = getattr(args, 'json', False)
    docs = args.documents or None
    # 名前と形式の打ち間違いは、時間のかかる分析を実行する前に止める
    for name in docs or ():
        cfg.document(name)
    targets = be.resolve_targets(args.to, 'paper') if args.to else None
    if run_analysis(cfg, args, quiet=quiet):
        return 1
    # the layouts' fonts, if the system lacks them (figures/*.typ use them too)
    fontfetch.ensure(offline=args.offline, quiet=quiet)
    if run_diagrams(cfg, quiet=quiet) or run_tables(cfg, quiet=quiet):
        return 1
    if docs is None and not cfg.documents and analysismod.units(cfg):
        # .qmd だけのプロジェクト。分析を実行したら、それで終わり
        if not quiet:
            print(t('no manuscripts to typeset — each .qmd\'s output is beside it'))
        return print_results_json([]) if quiet else 0
    if targets is None and docs is None and not quiet:
        print(cfg.describe())
    results = buildmod.run(cfg, doc_names=docs, targets=targets,
                           appendix=args.appendix, do_compile=args.compile,
                           offline=args.offline, citations=not args.no_citations,
                           anonymous=args.anonymous)
    rc = print_results_json(results) if quiet else print_results(results)
    if getattr(args, 'sessions', False) and all(r.ok for r in results):
        rc = max(rc, build_sessions(cfg, docs, args.offline, quiet))
    return rc


def build_sessions(cfg, names, offline: bool, quiet: bool) -> int:
    """`octavo build --sessions`: 回の区切りのある講義ノートを、回ごとの PDF に切り出す
    （octavo extract と同じ。全体を組んでからページを切るので、番号は全体のまま）。"""
    from . import extract as extractmod
    rc = 0
    for name in names or list(cfg.documents):
        doc = cfg.document(name)
        if doc.profile != 'handout' or not doc.exists() \
                or not mdlib.has_session_markers(mdlib.read(doc.src)):
            continue
        try:
            r = extractmod.run(cfg, doc.name, offline=offline)
        except extractmod.ExtractError as e:
            if not quiet:
                print(str(e), file=sys.stderr)
            rc = 1
            continue
        if not quiet:
            head = f'== {doc.name} -> ' + t('handouts per session') + ' '
            print(head + '=' * max(4, 62 - len(head)))
            for line in r['report']:
                print('  ' + line)
    return rc


def cmd_extract(args) -> int:
    from . import extract as extractmod
    cfg = configmod.load(args.config)
    cfg.document(args.document)
    if run_diagrams(cfg, quiet=args.json) or run_tables(cfg, quiet=args.json):
        return 1
    sessions = [k.strip() for k in args.session.split(',') if k.strip()] if args.session else None
    try:
        r = extractmod.run(cfg, args.document, sessions=sessions, pages=args.pages,
                           cover=args.cover, offline=args.offline)
    except extractmod.ExtractError as e:
        if args.json:
            import json as _json
            print(_json.dumps({'ok': False, 'error': str(e)}, ensure_ascii=False))
        else:
            print(str(e), file=sys.stderr)
        return 1
    if args.json:
        import json as _json
        print(_json.dumps({'ok': True, 'pdf': str(r['pdf']), 'table': str(r['table']),
                           'made': [{'key': k, 'pdf': str(p)} for k, p in r['made']],
                           'sessions': r['sessions']}, ensure_ascii=False))
        return 0
    head = f'== {args.document} -> ' + t('handouts per session') + ' '
    print(head + '=' * max(4, 62 - len(head)))
    for line in r['report']:
        print('  ' + line)
    print('\n' + t('made {n} {n|file|files}', n=len(r['made'])))
    return 0


def print_results_json(results: list) -> int:
    """変換の結果を機械可読に出す（VS Code のプレビューが読む）。

    `compiled` が組み上がった PDF。**ここが唯一の「PDF はどこか」の答え**で、
    拡張側で out_dirs や拡張子から組み立て直さないためにある。
    """
    import json as _json
    # 入れれば組める道具（拡張機能が「入れますか」と聞く）。無ければ出さない（Rust の octavo と同じ形のまま）
    needs = sorted({n for r in results for n in getattr(r, 'needs', ())})
    print(_json.dumps({
        'ok': all(r.ok for r in results),
        **({'needs': needs} if needs else {}),
        'results': [{
            'doc': r.doc,
            'target': r.target,
            'ok': r.ok,
            'outputs': [str(o) for o in r.outputs],
            'compiled': str(r.compiled) if r.compiled else None,
            'report': list(r.report),
        } for r in results],
    }, ensure_ascii=False))
    return 0 if all(r.ok for r in results) else 1


def cmd_preview_server(args) -> int:
    from . import preview_server
    exe = None if os.environ.get('OCTAVO_PREVIEW_PYTHON') else preview_server.rust_server()
    if exe:
        # the Rust octavo answers the preview itself; what it cannot do it hands back to this
        # command (with OCTAVO_PREVIEW_PYTHON set, so it is not sent there again)
        argv = [exe, 'preview-server'] + (['--config', str(args.config)] if args.config else [])
        sys.stdout.flush()
        if os.name == 'nt':
            return subprocess.call(argv)
        os.execv(exe, argv)
    return preview_server.serve(args.config)


def cmd_documents(args) -> int:
    """設定に登録されている原稿の一覧。`--json` は VS Code の
    プレビューが「今開いているファイルはどの文書か」を引くのに使う。"""
    cfg = configmod.load(args.config)
    rows = []
    for d in cfg.documents.values():
        row = {
            'name': d.name,
            'src': str(d.src),
            'rel': cfg.rel(d.src),
            'appendix': str(d.appendix) if d.appendix else None,
            'profile': d.profile,
            'targets': list(d.targets),
            'outputs': list(d.outputs),
            'sessions': bool(d.sessions),
            # 紙の出力の体裁: 原稿の横の main.* か（own）、組み込みのものか（builtin）
            'layout': 'own' if d.profile == 'paper' else 'builtin',
            'split_slides': bool(d.split_slides),
            'exists': d.exists(),
            'parts': [],
            # 回の区切り（::: {.session}）があって、回ごとの配布資料に切り出せるか
            'handouts': False,
            # 言語違いの原稿（<名前>.<言語>.md）なら主の文書の名前とその言語
            'translation_of': d.translation_of,
            'lang': cfg.for_document(d)['lang'],
            # 形式ごとに、その PDF に載らない囲みの行範囲（プレビューがカーソルの文を探さない所）
            'hidden': {},
        }
        if d.exists():
            from .backends import REGISTRY
            from .backends.base import keep_for
            text = mdlib.read(d.src)
            for name in configmod.BACKENDS:
                b = REGISTRY[name]
                row['hidden'][name] = [list(x) for x in mdlib.hidden_spans(
                    text, keep_for(b, d.profile), keep_notes=b.keeps_notes)]
        if d.split_slides and d.exists():
            text = mdlib.read(d.src)
            row['handouts'] = d.profile == 'handout' and mdlib.has_session_markers(text)
            for key, title, start, end in mdlib.section_spans(text):
                row['parts'].append({
                    'name': f'{d.name}-{key}', 'key': key, 'title': title,
                    'start_line': start, 'end_line': end,
                })
        rows.append(row)

    if args.json:
        import json as _json
        print(_json.dumps({
            'root': str(cfg.root),
            'config': str(cfg.source) if cfg.source else None,
            'documents': rows,
        }, ensure_ascii=False))
        return 0

    if not rows:
        print(t('no documents registered. Add one with e.g. octavo new paper <name>'))
        return 0
    for r in rows:
        mark = '' if r['exists'] else ' ' + t('(no manuscript)')
        print(f"  {r['name']:<20} {', '.join(r['outputs']):<22} {r['rel']}{mark}")
        if r['appendix']:
            print(f"  {'':<20} " + t('appendix') + f": {cfg.rel(Path(r['appendix']))}")
        for part in r['parts']:
            print(f"  {'':<22} {part['name']:<18} {part['title']} "
                  + t('(lines {a}-{b})', a=part['start_line'], b=part['end_line']))
    return 0


def cmd_config(args) -> int:
    """画面から変えられる設定の一覧と書き換え（VS Code のサイドバーが使う）。"""
    from . import confedit
    cfg = configmod.load(args.config)
    path = cfg.source
    # --doc: その文書の設定（原稿の冒頭に書く）。書く先も表示も原稿になる
    doc = cfg.document(args.doc) if args.doc else None
    if doc is not None:
        path = Path(doc.src)
    if args.action in ('set', 'unset'):
        if not args.key or (args.action == 'set' and args.value is None):
            print(t('usage: octavo config set KEY VALUE / octavo config unset KEY'),
                  file=sys.stderr)
            return 2
        raw = None if args.action == 'unset' else args.value
        try:
            value = (confedit.set_doc_value(cfg, doc, args.key, raw) if doc is not None
                     else confedit.set_value(path, args.key, raw))
        except confedit.EditError as e:
            if args.json:
                import json as _json
                print(_json.dumps({'ok': False, 'error': str(e)}, ensure_ascii=False))
            else:
                print(str(e), file=sys.stderr)
            return 1
        if args.json:
            import json as _json
            print(_json.dumps({'ok': True, 'key': args.key, 'value': value},
                              ensure_ascii=False))
        else:
            print(t('{key} = {value}  ({path})', key=args.key, value=repr(value),
                    path=cfg.rel(path)))
        return 0

    rows = confedit.show(cfg, doc)
    if args.json:
        import json as _json
        print(_json.dumps({'config': str(path), 'document': doc.name if doc else None,
                           'settings': rows}, ensure_ascii=False))
        return 0
    section = None
    for r in rows:
        if r['section'] != section:
            section = r['section']
            print(('\n' if section != rows[0]['section'] else '') + r['section_label'])
        mark = '' if r['explicit'] else '  ' + t('(default)')
        print(f"  {r['key']:<30} {r['value']!r}{mark}")
    return 0


def cmd_watch(args) -> int:
    cfg = configmod.load(args.config)
    docs = args.documents or None
    targets = be.resolve_targets(args.to, 'paper') if args.to else None
    watched = _watch_targets(cfg, docs)
    print(t('watching: {files}', files=', '.join(p.name for p in watched))
          + '\n  ' + t('Ctrl-C to stop'))
    stamps = {p: p.stat().st_mtime for p in watched if p.exists()}
    while True:
        try:
            time.sleep(1.0)
            now = {p: p.stat().st_mtime for p in watched if p.exists()}
            if now != stamps:
                stamps = now
                print('\n--- ' + t('something changed, rebuilding') + ' '
                      + time.strftime('%H:%M:%S'))
                if run_analysis(cfg, args) or run_diagrams(cfg) or run_tables(cfg):
                    continue
                results = buildmod.run(cfg, doc_names=docs, targets=targets,
                                       appendix=args.appendix,
                                       do_compile=args.compile, offline=True,
                                       citations=not args.no_citations)
                print_results(results, verbose=False)
        except KeyboardInterrupt:
            print('\n' + t('stopped'))
            return 0


def _watch_targets(cfg, docs) -> list:
    out = []
    # 名前で引く（講義ノートを分けた1回分 `講義-03` も、元の原稿を見張る）
    for d in ([cfg.document(n) for n in docs] if docs else cfg.documents.values()):
        out += [Path(d.src)] + ([Path(d.appendix)] if d.appendix else [])
    out.append(Path(cfg['bib_file']))
    out += analysismod.watch_paths(cfg)          # .qmd とそのデータ
    out += diagrams.watch_paths(cfg)             # Typst で描いた図と共通の部品
    out += handtables.watch_paths(cfg)           # 手で作る表（.csv）
    if cfg.source:
        out.append(Path(cfg.source))
    return [p for p in out if p]


def analysis_packages(cfg, args) -> int:
    """R の .qmd が使っているのに入っていないパッケージを調べる（missing）・入れる（install）。
    拡張機能が .qmd を開いた・保存したときに使う（Quarto の Preview で実行すると、Octavo の
    自動のインストールが働かないため）。"""
    import json as _json
    if not args.names:
        sys.exit(t('name the .qmd: octavo analysis {action} <qmd>', action=args.action))
    qmds = [Path(n) if Path(n).is_absolute() else Path.cwd() / n for n in args.names]
    root = Path(cfg.root)
    renv = (root / 'renv' / 'activate.R').exists()
    if args.action == 'missing':
        got = envsetup.missing_packages(root, qmds)
        if args.json:
            print(_json.dumps({'ok': got is not None, 'renv': renv, 'missing': got or []},
                              ensure_ascii=False))
        elif got is None:
            print(t('could not check (is R installed?)'), file=sys.stderr)
        elif got:
            print(t('not installed: {pkgs}', pkgs=', '.join(got)))
        else:
            print(t('every R package it uses is installed'))
        return 0 if got is not None else 1
    if not renv:
        msg = t('this project has no renv yet: run octavo env first (it installs what the .qmd use)')
        if args.json:
            print(_json.dumps({'ok': False, 'error': msg}, ensure_ascii=False))
        else:
            print(msg, file=sys.stderr)
        return 1
    got = envsetup.install_missing(root, qmds)
    installed, failed = got if got else ([], [])
    if args.json:
        print(_json.dumps({'ok': got is not None and not failed, 'installed': installed,
                           'failed': failed}, ensure_ascii=False))
    else:
        if installed:
            print(t('installed {pkgs} (recorded in renv.lock)', pkgs=', '.join(installed)))
        for p in failed:
            print(t('could not install the R package {pkg}. Install it into the project yourself, '
                    'e.g. renv::install("{pkg}") or renv::install("user/repo") for GitHub, then '
                    'renv::snapshot()', pkg=p), file=sys.stderr)
        if not installed and not failed:
            print(t('every R package it uses is installed'))
    return 0 if got is not None and not failed else 1


def _say_inputs(cfg) -> None:
    """宣言した入力の様子（octavo analysis の終わりに添える）。"""
    from . import inputs as inputmod
    rows = inputmod.declared(cfg)
    if not rows:
        return
    print('\n' + t('inputs:'))
    for i in rows.values():
        if not i.exists:
            print(f'  {i.name}: {i.path}  ' + tag('warning') + ' ' + t(
                'no such folder (set {env}, or fix inputs in octavo.toml)',
                env=inputmod.env_name(i.name)))
            continue
        print(f'  {i.name}: {i.path}')
        for k in inputmod.upstream_stale(i):
            print('      ' + tag('note') + ' ' + t(
                '{unit} there has changed since it last ran (run it in that project; '
                'octavo does not run it from here)', unit=k))


def cmd_analysis(args) -> int:
    cfg = configmod.load(args.config)
    if args.action in ('missing', 'install'):
        return analysis_packages(cfg, args)
    if args.action == 'prose':
        import json as _json
        if len(args.names) != 1:
            sys.exit(t('name one .qmd: octavo analysis prose <qmd>'))
        got = analysismod.render_prose(cfg, args.names[0])
        print(_json.dumps(got, ensure_ascii=False) if args.json else got['message'])
        return 1 if got['status'] == 'failed' else 0
    if args.json and args.action != 'run':
        import json as _json
        print(_json.dumps(analysismod.status_json(cfg), ensure_ascii=False))
        return 0
    rows = analysismod.status(cfg)
    if not rows:
        if cfg['analysis']:
            print(t('no analysis yet. Add one with: {cmd}', cmd='octavo new analysis <name>'))
        else:
            print(t('no analysis is registered. Write this in octavo.toml:')
                  + '\n    [[analysis]]\n    src = "analysis/*.qmd"')
        return 0

    if args.action == 'mark-fresh':
        if not args.names:
            sys.exit(t('name the .qmd to record as up to date: octavo analysis mark-fresh <qmd>'))
        report = []
        analysismod.mark_fresh(cfg, args.names, report)
        for line in report:
            print('  ' + line)
        return 0
    if args.action == 'run':
        report: list = []
        _, ok = analysismod.run(
            cfg, force=args.force, report=report, names=args.names or None,
            on_start=lambda k: print('  ' + t('running {unit}…', unit=k), flush=True),
            on_note=lambda m: print('  ' + m, flush=True), keep_cache=args.keep_cache)
        for line in report:
            print('  ' + line)
        return 0 if ok else 1
    if args.names:
        sys.exit(t('name a .qmd only with run: octavo analysis run {names}',
                   names=' '.join(args.names)))

    ver = analysismod.quarto_version()
    print('quarto: ' + (ver or t('not found (see octavo doctor)')))
    print(t('results go in: {path}', path=cfg['values_dir']) + '\n')
    stale = manual_stale = 0
    for u, exists, out_of_date in rows:
        if not exists:
            mark = t('gone')
        elif out_of_date:
            mark = t('stale')
            if u.manual:
                manual_stale += 1
            else:
                stale += 1
        else:
            mark = t('fresh')
        if u.manual:
            mark += ' · ' + t('manual')
        deps = '  ' + t('({n} watched {n|input|inputs})', n=len(u.deps)) if u.deps else ''
        print(f'  [{mark}] {analysismod.key(cfg, u)}{deps}')
        for dep, why in u.unmatched:
            print('      ' + tag('warning') + ' ' + analysismod.unmatched_note(dep, why))
    _say_inputs(cfg)

    vals, warn = valmod.load(cfg)
    for line in warn:
        print('  ' + line)
    print('\n' + t('{values} {values|value|values} in {files} {files|file|files}',
                   values=len(vals), files=len(valmod.files(cfg))))
    _say_orphans(analysismod.orphan_results(cfg))
    if stale:
        print('\n' + t('{n} {n|is|are} stale. Run {n|it|them} with octavo analysis run '
                       '(octavo build runs {n|it|them} too)', n=stale))
    if manual_stale:
        print(('' if stale else '\n') + t(
            '{n} manual {n|one is|ones are} stale. octavo build does not run {n|it|them}: '
            'run {n|it|them} with octavo analysis run', n=manual_stale))
    return 0


def cmd_priorwork(args) -> int:
    """Priorwork から受け取ったもの（literature/priorwork/）。"""
    import json as _json
    from . import confedit
    from . import handoff
    cfg = configmod.load(args.config)
    rows = handoff.read(Path(cfg.root), cfg)
    if args.action == 'list':
        if args.json:
            # connection: どの Zotero コレクションでこのプロジェクトと Priorwork がつながるか
            # （キーそのものは出さない。あるかどうかだけ）
            conn = {'main': handoff._names(cfg['zotero_collection']),
                    'linked': handoff._names(cfg['zotero_linked']),
                    'zotero_key': bool(zoteromod.credentials()[0]),
                    'inbox_exists': handoff.inbox(cfg.root).is_dir()}
            print(_json.dumps({'inbox': str(handoff.inbox(cfg.root)), 'surveys': rows,
                               'connection': conn}, ensure_ascii=False))
            return 0
        if not rows:
            print(t('nothing from Priorwork yet ({dir})', dir=cfg.rel(handoff.inbox(cfg.root))))
            return 0
        for r in rows:
            if 'survey' not in r:
                print(f"  {cfg.rel(Path(r['json']))}: " + '; '.join(r['warnings']))
                continue
            print(f"{r['survey']}  {r['topic']}  ({r['kind']}, {r['written_at']})")
            print('   ' + cfg.rel(Path(r['text'])))
            if r['edited']:
                print('   ' + t('edited by hand since Priorwork wrote it'))
            if r['marks']:
                print('   ' + t('{n} {n|paper is|papers are} not in the .bib yet ({k} can be replaced now: '
                              'octavo priorwork resolve)', n=r['marks'], k=r['resolvable']))
            if r['collection']:
                where = {'main': t('the main collection'), 'linked': t('a linked collection')}.get(
                    r['collection_in']) or t('not linked yet: octavo priorwork link {survey}', survey=r['survey'])
                print('   ' + t('Zotero: {name} — {where}', name=r['collection'], where=where))
            for w in r['warnings']:
                print(f'   {tag("note")} {w}')
        return 0

    if args.action == 'cards':
        print(_json.dumps({'cards': handoff.cards(Path(cfg.root), cfg)}, ensure_ascii=False))
        return 0
    if args.action in ('ask', 'requests'):
        ws = handoff.workspace_of(args.workspace)
        if not handoff.is_workspace(ws):
            msg = t('no Priorwork workspace: give --workspace (a folder with .priorwork/ in it) or set '
                    'OCTAVO_PRIORWORK_WORKSPACE')
            print(_json.dumps({'ok': False, 'error': msg}, ensure_ascii=False) if args.json else msg,
                  file=sys.stdout if args.json else sys.stderr)
            return 1
        if args.action == 'requests':
            got = handoff.requests(Path(ws), Path(cfg.root))
            if args.json:
                print(_json.dumps({'ok': True, 'requests': got}, ensure_ascii=False))
                return 0
            for q in got:
                state = {'open': t('received'), 'done': t('done ({survey})', survey=q.get('survey') or ''),
                         'declined': t('declined ({why})', why=q.get('note') or '')}.get(q.get('status'), q.get('status'))
                print(f"  {q['id']}  {q['kind']}  {state}")
            return 0
        text = args.text if args.text is not None else sys.stdin.read()
        if not text.strip():
            sys.exit(t('the request has no text (--text, or on stdin)'))
        path = handoff.write_request(Path(ws), Path(cfg.root), args.kind, text.strip(), args.manuscript)
        if args.json:
            print(_json.dumps({'ok': True, 'id': path.stem, 'path': str(path)}, ensure_ascii=False))
        else:
            print(t('sent the request to Priorwork: {path}', path=path))
        return 0

    if args.action == 'resolve':
        keys = handoff.doi_keys(cfg)
        done_all, left_all, changed = 0, [], []
        for p in handoff.files_to_resolve(cfg):
            text = mdlib.read(p)
            new, done, left = handoff.replace(text, keys)
            left_all += left
            if done:
                done_all += done
                changed.append((p, done))
                if not args.dry_run:
                    p.write_text(new, encoding='utf-8')
        if args.json:
            print(_json.dumps({'ok': True, 'replaced': done_all, 'dry_run': args.dry_run,
                               'files': [{'path': str(p), 'replaced': n} for p, n in changed],
                               'left': sorted(set(left_all))}, ensure_ascii=False))
            return 0
        for p, n in changed:
            print(f'  {cfg.rel(p)}: ' + t('{n} {n|mark|marks}', n=n))
        print((t('(dry run — nothing changed)') + ' ' if args.dry_run else '')
              + t('replaced {n} Priorwork {n|mark|marks} with the .bib keys', n=done_all))
        if left_all:
            print(t('not in the .bib yet ({n}): add them to Zotero and octavo bib pull: {marks}',
                    n=len(set(left_all)), marks=', '.join(sorted(set(left_all)))))
        return 0

    # link: 添え状の Zotero コレクションを zotero_linked に足す
    picked = [r for r in rows if 'survey' in r and (not args.survey or r['survey'] == args.survey)]
    if args.survey and not picked:
        print(t('no survey called {name} in {dir}', name=args.survey, dir=cfg.rel(handoff.inbox(cfg.root))),
              file=sys.stderr)
        return 1
    linked = list(zoteromod.as_list(cfg['zotero_linked']))
    added = [r['collection'] for r in picked if r['collection'] and r['collection_in'] is None
             and r['collection'] not in linked]
    added = list(dict.fromkeys(added))
    if args.json:
        if added and not args.dry_run:
            confedit.set_value(Path(cfg.source), 'zotero_linked', _json.dumps(linked + added))
        print(_json.dumps({'ok': True, 'added': added, 'dry_run': args.dry_run}, ensure_ascii=False))
        return 0
    if not added:
        print(t('nothing to link: every survey\'s collection is already the main or a linked one'))
        return 0
    if not args.dry_run:
        try:
            confedit.set_value(Path(cfg.source), 'zotero_linked', _json.dumps(linked + added))
        except confedit.EditError as e:
            print(str(e), file=sys.stderr)
            return 1
    print((t('(dry run — nothing changed)') + ' ' if args.dry_run else '')
          + t('linked: {names}', names=', '.join(added)))
    return 0


def cmd_ai(args) -> int:
    """決まった頼みごとを AI に渡して、答えをファイルに受け取る（octavo ai）。"""
    import json as _json
    from . import ai as aimod
    cfg = configmod.load(args.config)
    root = Path(cfg.root)
    found = aimod.tasks(root)
    if args.action == 'list':
        if args.json:
            print(_json.dumps({'tasks': [{'name': k, 'title': v.title, 'inputs': list(v.inputs),
                                          'output': v.output, 'layer': v.layer} for k, v in found.items()]},
                              ensure_ascii=False))
            return 0
        for k, v in found.items():
            print(f'  {k:<14} {v.title:<34} {", ".join(v.inputs):<18} -> {v.output}')
        print('\n' + t('add one: octavo template copy ai/proofread.md, then rename and edit the copy'))
        return 0
    if args.action == 'check':
        got = aimod.check(cfg)
        if args.json:
            print(_json.dumps(got, ensure_ascii=False))
        elif got['url'] is None:
            print(got['error'])
        else:
            where = t('this machine') if got['local'] else t('elsewhere (files in {paths} are not sent there)',
                                                              paths=', '.join(cfg['ai_private']))
            print(t('AI: {url}, model {model} ({where})', url=got['url'], model=got['model'], where=where))
            from .doctor import source_label
            print('  ' + t('from: {list}', list=', '.join(f'{k} {source_label(v)}' for k, v in got['from'].items()
                                                         if v)))
            print('  ' + (t('it answers') if got['ok'] else '') + ('; ' if got['ok'] and got['error'] else '')
                  + (got['error'] or ''))
        return 0 if got['ok'] and not got['error'] else 1
    # run
    def fail(msg: str) -> int:
        if args.json:
            print(_json.dumps({'ok': False, 'error': msg, 'output': None}, ensure_ascii=False))
        else:
            print(msg, file=sys.stderr)
        return 1
    if not args.task or not args.file:
        return fail(t('octavo ai run <task> <file>; the tasks: {names}', names=', '.join(found)))
    if args.task not in found:
        return fail(t('no task called {task} (the tasks: {names})', task=args.task, names=', '.join(found)))
    lines = None
    if args.lines:
        m = re.fullmatch(r'(\d+)-(\d+)', args.lines.strip())
        if not m or int(m.group(1)) > int(m.group(2)) or int(m.group(1)) < 1:
            return fail(t('--lines takes FROM-TO, such as 12-40'))
        lines = (int(m.group(1)), int(m.group(2)))
    src = Path(args.file)
    src = src if src.is_absolute() else Path.cwd() / src
    try:
        job = aimod.prepare(cfg, found[args.task], src, lines, args.section,
                            Path(args.out) if args.out else None, args.force)
        if args.dry_run:
            print(t('would send {file} ({kind}) to the task {task} and write {out}', file=cfg.rel(src),
                    kind=job.kind, task=args.task, out=cfg.rel(job.output)))
            if job.passes:
                print('  ' + t('in {n} {n|pass|passes}: {titles}', n=len(job.passes),
                               titles='; '.join(x for x, _ in job.passes)))
            return 0
        try:
            ep = aimod.endpoint(cfg)
        except aimod.AIError:
            ep = None                                      # 文字起こしは refolio text だけで済むことがある
        say = (lambda line: print(line, file=sys.stderr)) if args.json else print
        aimod.run(cfg, job, ep, say)
    except aimod.AIError as e:
        return fail(str(e))
    if args.json:
        print(_json.dumps({'ok': True, 'error': None, 'output': str(job.output)}, ensure_ascii=False))
    else:
        print(t('wrote {file}', file=cfg.rel(job.output)))
    return 0


def cmd_translation(args) -> int:
    """言語違いの原稿と主の原稿の、節ごとの対応（octavo translation）。"""
    import json as _json
    from . import translation as trmod
    cfg = configmod.load(args.config)
    if args.name is None:
        found = trmod.pairs(cfg)
        if args.json:
            print(_json.dumps({'pairs': [{'main': m.name, 'other': o.name, 'lang': o.lang}
                                         for m, o in found]}, ensure_ascii=False))
            return 0
        if not found:
            print(t('no manuscript has a version in another language (docs/<name>/<name>.en.md '
                    'or .ja.md; octavo new paper <name> --lang en adds one)'))
            return 0
        for m, o in found:
            rows = trmod.status(cfg, m, o)
            behind = sum(r.state != trmod.SYNCED for r in rows)
            print(f'  {o.name:<24} ' + t('{n} of {total} {total|section|sections} to look at',
                                          n=behind, total=len(rows)))
        return 0
    main, other = trmod.find_pair(cfg, args.name, args.lang)
    if args.print:
        sys.stdout.write(trmod.material(cfg, main, other, args.print))
        return 0
    if args.mark is not None:
        done = trmod.mark(cfg, main, other, args.mark or None)
        print(t('recorded {n} {n|section|sections} as matched in {file}', n=len(done),
                file=cfg.rel(trmod.record_path(main))))
        return 0
    rows = trmod.status(cfg, main, other)
    if args.json:
        print(_json.dumps({'main': main.name, 'other': other.name, 'lang': other.lang,
                           'record': cfg.rel(trmod.record_path(main)),
                           'sections': [r.as_json(cfg, main, other) for r in rows]},
                          ensure_ascii=False))
        return 0
    print(f'{main.name} <-> {other.name}')
    width = max((len(r.key) for r in rows), default=0)
    for r in rows:
        title = (r.main or r.other).title
        print(f'  {r.key.ljust(width)}  {trmod.state_text(r.state):<30}  {title}')
        for line in trmod.differs_text(r.differs):
            print(' ' * (width + 4) + line)
    if any(r.state != trmod.SYNCED for r in rows):
        print('\n' + t('octavo translation {doc} --print <key> gives what is needed to bring a section '
                       'in line; --mark <key> records it as matched', doc=other.name))
    return 0


def cmd_writing(args) -> int:
    """文章のルールとフレーズバンク（AI が書く前に読むもの）。"""
    import json as _json
    from . import writing as writingmod
    if args.check and args.pack_dir:
        return _writing_check(None, args.pack_dir, args.json)
    if args.pack_dir:
        print(t('--pack-dir goes with --check'), file=sys.stderr)
        return 2
    cfg = configmod.load(args.config)
    root = Path(cfg.root)
    if args.check:
        return _writing_check(cfg, None, args.json)
    if args.stats:
        return _writing_stats(cfg, [args.for_doc] if args.for_doc else None, args.json)
    if args.harvest:
        return _writing_harvest(cfg, args.harvest, [args.for_doc] if args.for_doc else None, args.docx,
                                args.json)
    doc, heading = None, None
    if args.file:
        f = Path(args.file)
        f = f if f.is_absolute() else Path.cwd() / f
        doc = writingmod.doc_for_file(cfg, f)
        if doc is None:
            print(t('{file} is not a manuscript of this project', file=args.file), file=sys.stderr)
            return 2
    if args.for_doc:
        doc = cfg.document(args.for_doc)
    if doc is None and (args.section or args.line or args.print or args.all or args.kind
                        or args.section_only or args.flags):
        print(t('say which manuscript: --for DOC or --file FILE'), file=sys.stderr)
        return 2
    if args.flags:
        only = None
        if args.file and not args.for_doc:
            only = Path(args.file) if Path(args.file).is_absolute() else Path.cwd() / args.file
        return _writing_flags(cfg, doc, only, args.json)
    if args.section_only and not (args.section or args.line):
        print(t('--section-only needs the section: --section NAME, or --file FILE --line N'),
              file=sys.stderr)
        return 2
    if doc is None:
        got = writingmod.collect(root, writingmod.split_pins(cfg.get('writing'))[1])
        if args.json:
            print(_json.dumps(got, ensure_ascii=False))
            return 0
        for w in got['warnings']:
            print(tag('warning') + ' ' + w, file=sys.stderr)
        if not any(got[k] for k in writingmod.KINDS):
            print(t('no writing rules or phrase bank yet. Put Markdown files in notes/writing/rules/ and '
                    'notes/writing/phrases/ (or in {dir} for every project)', dir=writingmod.user_dir()))
            return 0
        if any(p['pin'] or p['versions'] for p in got['packs']):
            print(t('Packs:'))
            for p in got['packs']:
                name = f"{p['name']}@{p['pin']}" if p['pin'] else p['name']
                print(f'  {name}'
                      + (f"  ({p['commit'][:10]})" if p.get('commit') else '')
                      + ('  ' + t('versions: {names}', names=', '.join(p['versions'])) if p['versions'] else ''))
        for kind, head in (('rules', t('Writing rules (follow them):')),
                           ('phrases', t('Phrase bank (frames to draw on where they fit):'))):
            if not got[kind]:
                continue
            print(head)
            for f in got[kind]:
                where = cfg.rel(Path(f['path'])) if f['where'] == 'project' else f['path']
                info = ', '.join(x for x in (f['pack'], f['lang'], '/'.join(f['applies']),
                                             '' if f['section'] == ['all'] else '/'.join(f['section'])) if x)
                print(f"  {where}  {f['title']} ({info}) — "
                      + t('{n} {n|entry|entries}', n=f['entries']))
        return 0

    from . import paragraphs as paramod
    section = args.section
    para = None
    kinds = [k for x in (args.kind or []) for k in re.split(r'[,;\s]+', x) if k] or None
    if args.line:
        own = Path(args.file) if args.file else Path(doc.src)
        own = own if own.is_absolute() else Path.cwd() / own
        text = mdlib.read(own)
        if not section:
            known = writingmod.known_sections(writingmod.packs(root))
            is_appendix = bool(doc.appendix) and Path(doc.appendix).resolve() == own.resolve()
            section, heading = writingmod.section_at(text, args.line, known, is_appendix)
            from . import revise as revmod
            if section is None and args.line in [n for n, _ in revmod.front_lines(text)[0]]:
                section = 'abstract'             # 題と要旨は冒頭に書くので、見出しからは決まらない
        # その行の段落の印（<!-- para: 種類 | 主張 -->）。種類があれば、フレーズはその項目だけ
        para = paramod.at_line(paramod.parse(text), args.line)
        if para and para['kind'] and kinds is None:
            kinds = [para['kind']] + para.get('also', [])
    # `Stage: lookup` のルールは、その語が原稿にあるときだけ（--line なら書いているファイル）
    if args.line:
        lookup_in = [(text, is_appendix_file(cfg, doc, own))]
    else:
        lookup_in = [(mdlib.read(src), app) for n, src, app in cfg.sources() if n == doc.name]
    try:
        sel = writingmod.select(cfg, doc, section, every=args.all, kinds=kinds,
                                section_only=args.section_only, lookup_in=lookup_in)
    except SystemExit as e:
        print(e.code, file=sys.stderr)
        return 2
    sel['heading'] = heading
    # 行から節を選ばせたのに決まらなかった。節のファイルが黙って抜けるので、知らせる
    sel['no_section'] = None
    if args.line and not section and not args.all and any(f['skipped'] == 'section' for f in sel['files']):
        above = writingmod.heading_at(text, args.line)
        if above:
            sel['no_section'] = t('the heading "{heading}" names no section, so the rules and phrases '
                                  'of a section are not included. Say the section with --section NAME, '
                                  'or label the heading with #sec-NAME (sections: {names})',
                                  heading=above, names=', '.join(sel['sections']))
            sel['warnings'].append(sel['no_section'])
    if para:
        sel['paragraph'] = {'line': para['line'] or para['body_line'], 'kind': para['kind'],
                            'claim': para['claim'], 'body_line': para['body_line'],
                            'first_sentence': paramod.first_sentence(para['body']) if para['body'] else ''}
    if args.print:
        sel['text'] = writingmod.render(sel, heading)
    if args.json:
        print(_json.dumps(sel, ensure_ascii=False))
        return 0
    for w in sel['warnings']:
        print(tag('warning') + ' ' + w, file=sys.stderr)
    if args.print:
        sys.stdout.write(sel['text'])
        return 0
    print(t('{doc}: packs {order}', doc=doc.name, order=' → '.join(writingmod.pack_labels(sel)) or t('(none)'))
          + (f"  section: {section}" + (f' ("{heading}")' if heading else '') if section else ''))
    if sel['paragraph_kinds'] is not None:
        print('  ' + t('paragraph kinds: {kinds}', kinds=', '.join(sel['paragraph_kinds']) or t('(none)')))
    for f in sel['files']:
        if not (f['used'] or args.all):
            continue
        where = cfg.rel(Path(f['path'])) if f['where'] == 'project' else f['path']
        mark = '  ' if f['used'] else '- '
        off = sum(1 for i in f['items'] if i['off'])
        picked = sum(1 for i in f['items'] if i.get('picked'))
        print(f"{mark}{where}  {f['title']} — " + t('{n} {n|entry|entries}', n=f['entries'])
              + (' ' + t('({n} picked)', n=picked) if picked else '')
              + (' ' + t('({n} turned off)', n=off) if off and not picked else ''))
    return 0


def _line_range(text: str | None):
    """`60-120` / `60-` / `60` を (始め, 終わり)。終わりが無ければ None。読めなければ ValueError。"""
    if not text:
        return None
    m = re.match(r'(\d+)(?:\s*[-–:,]\s*(\d*))?$', text.strip())
    if not m:
        raise ValueError(t('--lines takes a range of lines: 60-120 (or 60- for the rest)'))
    a = int(m.group(1))
    return (a, int(m.group(2)) if m.group(2) else (a if m.group(2) is None else None))


def cmd_revise(args) -> int:
    """推敲: 読み直す所の一覧、AI に渡す材料、判断の記録。"""
    import json as _json
    from . import revise as revmod
    from . import writing as writingmod
    cfg = configmod.load(args.config)
    try:
        doc = cfg.document(args.document)
    except SystemExit as e:
        print(e.code, file=sys.stderr)
        return 2
    try:
        lines = _line_range(args.lines)
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    only = None
    if args.file:
        f = Path(args.file)
        only = cfg.rel(f if f.is_absolute() else Path.cwd() / f)
    if args.section:
        known = writingmod.known_sections(writingmod.packs(Path(cfg.root)))
        if args.section not in known:
            print(t('unknown section {name} (sections: {names})', name=args.section, names=', '.join(known)),
                  file=sys.stderr)
            return 2
    got = revmod.collect(cfg, doc)
    if args.fine or args.verdict:
        try:
            done = []
            for key in args.fine or []:
                done.append(revmod.judge(cfg, doc, got, '', None, 'fine', key=key))
            if args.verdict:
                rule, line, verdict = args.verdict
                if verdict not in ('fixed', 'fine') or not line.isdigit():
                    print(t('--verdict takes RULE LINE fixed|fine'), file=sys.stderr)
                    return 2
                done.append(revmod.judge(cfg, doc, got, rule, int(line), verdict, note=args.note or '',
                                         file=only))
        except ValueError as e:
            print(e, file=sys.stderr)
            return 2
        if args.json:
            print(_json.dumps({'recorded': done}, ensure_ascii=False))
        else:
            for v in done:
                print(t('recorded: {rule} at line {line} — {verdict}', rule=v['rule'], line=v['line'],
                        verdict=v['verdict']))
        return 0
    if args.print:
        ps = revmod.passes(got, only, lines, args.section, every=args.all)
        if args.pass_no is not None:
            if not 1 <= args.pass_no <= len(ps):
                print(t('there {n|is|are} {n} {n|pass|passes}', n=len(ps)), file=sys.stderr)
                return 2
            ps = [ps[args.pass_no - 1]]
        if args.json:
            print(_json.dumps({'doc': doc.name, 'passes': [{k: p[k] for k in ('title', 'scope', 'rules', 'text')}
                                                           for p in ps]}, ensure_ascii=False))
        else:
            sys.stdout.write('\n'.join(p['text'] for p in ps))
        if not args.no_record:
            revmod.record_pass(cfg, doc, got)
        return 0
    v = revmod.view(got, only, lines, args.section, every=args.all)
    if args.json:
        print(_json.dumps(v, ensure_ascii=False))
        return 0
    for w in v['warnings']:
        print(tag('warning') + ' ' + w, file=sys.stderr)
    since = t(' since the last pass ({when})', when=v['base']) if v['base'] else ''
    print(t('{doc}: {n} {n|place|places} to reread in {p} {p|paragraph|paragraphs} '
            '({c} changed{since})', doc=doc.name, n=len(v['findings']), p=v['paragraphs'],
            c=v['changed'], since=since))
    if v['fine'] and not args.all:
        print('  ' + t('{n} judged fine are not shown (--all shows them)', n=v['fine']))
    last = None
    for f in v['findings']:
        if f['file'] != last:
            last = f['file']
            print(f'\n  {last}')
        state = {'new': ' *', 'fine': ' ' + t('(fine)'), 'seen': ''}[f['state']]
        print(f"  {f['line']:>5}  {f['key'][:6]}  [{f['rule']}] {f['title']}"
              + (f" — {f['note']}" if f['note'] else '') + state)
        if f['text']:
            print(f"               {f['text']}")
    if v['findings']:
        print('\n  ' + t('* new since the last pass. Mark one that needs no change with '
                         'octavo revise {doc} --fine KEY', doc=doc.name))
    if not args.no_record:
        revmod.record_pass(cfg, doc, got)
    return 0


def _writing_check(cfg, pack_dirs, as_json: bool) -> int:
    """パックの点検（プロジェクトの外でも --pack-dir で）。問題があれば 1。"""
    import json as _json
    from . import writing as writingmod
    got = writingmod.packs(Path(cfg.root) if cfg else None, dirs=pack_dirs)
    found = writingmod.check_packs(got)
    problems = [x for x in found if x['level'] == 'problem']
    if as_json:
        print(_json.dumps({'packs': [n for n in writingmod.default_order(got)], 'findings': found},
                          ensure_ascii=False))
        return 1 if problems else 0
    if not got:
        print(t('no writing packs found'))
        return 0
    print(t('{n} {n|pack|packs}: {names}', n=len(got), names=', '.join(writingmod.default_order(got))))
    for x in found:
        where = cfg.rel(Path(x['file'])) if cfg else x['file']
        print(f"  {tag('note') if x['level'] == 'note' else tag('warning')} {where}:{x['line']}  "
              f"{x['id']}: {x['problem']}")
    if not found:
        print('  ' + t('nothing to fix'))
    return 1 if problems else 0


def _writing_stats(cfg, docs, as_json: bool) -> int:
    """ルールごとの数（推敲の記録から）。"""
    import json as _json
    from . import revise as revmod
    got = revmod.stats(cfg, docs)
    if as_json:
        print(_json.dumps(got, ensure_ascii=False))
        return 0
    if not got['rules'] and not got['never']:
        print(t('nothing recorded yet: octavo revise DOC records each pass'))
        return 0
    print(f"{t('rule'):<44} {t('found'):>6} {t('fixed'):>6} {t('fine'):>6}")
    for r in sorted(got['rules'], key=lambda r: (-(r['found'] + r['fixed'] + r['fine']), r['rule'])):
        print(f"{r['rule']:<44} {r['found']:>6} {r['fixed']:>6} {r['fine']:>6}")
    if got['never']:
        print('\n' + t('rules with a Flag or Count that have never matched in a recorded pass:'))
        for r in got['never']:
            print(f"  {r['rule']}  {r['title']}")
    return 0


def _writing_harvest(cfg, ref, docs, docx, as_json: bool) -> int:
    import json as _json
    from . import harvest as harvestmod
    try:
        got = harvestmod.pairs(cfg, ref, docs)
        changes = harvestmod.docx_changes(Path(docx)) if docx else None
    except harvestmod.HarvestError as e:
        print(e, file=sys.stderr)
        return 2
    if as_json:
        print(_json.dumps({'ref': ref, 'pairs': got, 'docx': changes}, ensure_ascii=False))
        return 0
    sys.stdout.write(harvestmod.render(ref, got, changes, Path(docx).name if docx else ''))
    return 0


def is_appendix_file(cfg, doc, path: Path) -> bool:
    return bool(doc.appendix) and Path(doc.appendix).resolve() == Path(path).resolve()


def _writing_flags(cfg, doc, only, as_json: bool) -> int:
    """ルールの `Flag:` に当たった行を、ルールごとに。読み直す所の一覧で、誤りの一覧ではない。"""
    import json as _json
    from . import writing as writingmod
    try:
        got = writingmod.flag_report(cfg, doc, only)
    except SystemExit as e:
        print(e.code, file=sys.stderr)
        return 2
    if as_json:
        print(_json.dumps(got, ensure_ascii=False))
        return 0
    for w in got['warnings']:
        print(tag('warning') + ' ' + w, file=sys.stderr)
    if not got['rules']:
        print(t('{doc}: no line matches a Flag of the writing rules', doc=doc.name))
        return 0
    print(t('{doc}: {n} {n|place|places} to reread (a Flag marks where a word appears, '
            'not that it is wrong)', doc=doc.name, n=got['count']))
    several = len({h['file'] for r in got['rules'] for h in r['hits']}) > 1
    for r in got['rules']:
        print()
        print(f"{r['title']}  ({r['id']}) — {len(r['hits'])}")
        for h in r['hits']:
            where = f"{h['file']}:{h['line']}" if several else f"{h['line']:>5}"
            print(f"  {where}  {h['text']}")
    return 0


def cmd_values(args) -> int:
    cfg = configmod.load(args.config)
    if args.diff is not None:
        return _values_diff(cfg, args.diff)
    vals, warn = valmod.load(cfg)

    refs: dict = {}
    for name, src, is_appendix in cfg.sources():
        label = f'{name}(' + t('appendix') + ')' if is_appendix else name
        for k in valmod.referenced(mdlib.read(src)):
            refs.setdefault(k, []).append(label)
    missing = sorted(k for k in refs if k not in vals)
    unused = sorted(k for k in vals if k not in refs)
    orphans = analysismod.orphan_results(cfg)

    if args.json:
        import json as _json
        print(_json.dumps({
            'values_dir': str(cfg['values_dir']),
            'values': {k: {'text': valmod.render(v, '', cfg), 'source': v.source,
                           'note': v.note} for k, v in vals.items()},
            'referenced': refs,
            'missing': missing,
            'unused': unused,
            'orphans': [p.name for p in orphans],
            'placeholder': valmod.placeholder_files(cfg),
            'warnings': warn,
        }, ensure_ascii=False))
        return 1 if missing else 0

    for line in warn:
        print(line)
    ph = valmod.placeholder_files(cfg)
    if ph:
        sep = '、' if language() == 'ja' else ', '
        print(tag('placeholder') + ' ' + t(
            '{files} {n|is|are} still the starter values octavo wrote.',
            files=sep.join(ph), n=len(ph)))
        print('  ' + t('Building now would put fake numbers in the text -> '
                      'octavo analysis run') + '\n')
    print(t('{n} {n|value|values} in {path} ({files} {files|file|files})',
            n=len(vals), path=cfg['values_dir'],
            files=len(valmod.files(cfg))) + '\n')
    for k in sorted(vals):
        v = vals[k]
        where = ('、' if language() == 'ja' else ', ').join(refs.get(k, [])) or '—'
        note = f'  « {v.note} »' if v.note else ''
        print(f'  {k:<24} {valmod.render(v, "", cfg):>14}   '
              f'{v.source} -> {where}{note}')
    if missing:
        print('\n' + t('in the text but with no value (left as they are):'))
        for k in missing:
            print('  {{' + k + '}}  '
                  + ('、' if language() == 'ja' else ', ').join(refs[k]))
        print('  -> ' + t('run the analysis with octavo analysis run, and check '
                          'the spelling of the names'))
    if unused and args.unused:
        print('\n' + t('values nothing uses:'))
        for k in unused:
            print(f'  {k}')
    _say_orphans(orphans)
    if not missing:
        print('\n' + t('every {{…}} in the text resolves'))
    return 1 if missing else 0


def _values_diff(cfg, ref: str = '') -> int:
    """前に分析を実行したとき（か git の版）から、本文の数字がどう動いたか。"""
    try:
        taken, changed, added, removed = valmod.diff(cfg, ref)
    except valmod.GitError as e:
        print(t('cannot compare with git: {why}', why=e), file=sys.stderr)
        print('  ' + t('to mark a version, tag it: git tag v1-submitted'),
              file=sys.stderr)
        return 1
    if not taken:
        print(t('nothing to compare with. Run octavo analysis run once and the '
                'values from just before are kept as the reference'))
        return 0
    print(t('compared with {when}', when=taken) + '\n')
    if changed:
        print(t('{n} {n|value|values} changed:', n=len(changed)))
        for name, before, after in changed:
            print(f'  {name:<24} {before:>14}  ->  {after}')
    for label, names in ((t('added'), added), (t('gone'), removed)):
        if names:
            print('\n' + t('{label} {n}:', label=label, n=len(names)))
            for n in names:
                print(f'  {n}')
    if not (changed or added or removed):
        print(t('none of the numbers the text prints have changed'))
    else:
        print('\n  ' + t('check that the words around them ("slightly", "about" '
                          'and the like) still hold'))
    return 0


def _say_orphans(orphans: list) -> None:
    """.qmd を消した・改名したときに残る値のファイルを知らせる。"""
    if not orphans:
        return
    print('\n' + t('value files with no matching .qmd:'))
    for p in orphans:
        print(f'  {p.name}')
    print('  -> ' + t('if you deleted or renamed the .qmd, delete this too (stale '
                      'numbers keep reaching the text). If you wrote it by hand, '
                      'leave it'))


def cmd_lint(args) -> int:
    cfg = configmod.load(args.config)
    if args.json:
        import json as _json
        print(_json.dumps(lintmod.as_json(cfg), ensure_ascii=False))
        return 0
    return lintmod.run(cfg)


def cmd_fmt(args) -> int:
    """原稿を1文1行に直す。既定は差分を見せるだけ、--apply で書く。"""
    import difflib
    from . import rewrap
    from .relocate import _git
    from .syntax import write_like
    cfg = configmod.load(args.config)
    names = set(args.names or [])
    if names:
        unknown = names - {n for n, _p, _a in cfg.sources()}
        if unknown:
            print(t('no document {names}', names=', '.join(sorted(unknown))), file=sys.stderr)
            return 2
    todo = []
    for name, src, _app in cfg.sources():
        if names and name not in names:
            continue
        old = mdlib.read(src)
        new = rewrap.rewrap(old, split=not args.no_split)
        if new != old:
            todo.append((src, old, new))
    if not todo:
        print(t('every manuscript is already one sentence to a line'))
        return 0
    for src, old, new in todo:
        rel = cfg.rel(src)
        print('\n'.join(difflib.unified_diff(old.split('\n'), new.split('\n'), rel, rel + ' (fmt)',
                                             lineterm='', n=0)))
    if not args.apply:
        print('\n' + t('nothing was changed (add --apply to rewrite {n} {n|file|files})',
                       n=len(todo)))
        return 0
    root = Path(cfg.root)
    in_git = _git(root, 'rev-parse', '--is-inside-work-tree').returncode == 0
    if in_git and not args.allow_dirty:
        dirty = _git(root, 'status', '--porcelain', '--', *[str(s) for s, _o, _n in todo]).stdout.strip()
        if dirty:
            print(t('there are uncommitted changes in the manuscripts — commit them first, so '
                    'the rewrite is a change of its own') + '\n' + dirty + '\n\n'
                  + t('(or add --allow-dirty to rewrite them as they are)'))
            return 1
    for src, old, new in todo:
        write_like(Path(src), new, Path(src).read_bytes())
    print(t('rewrote {n} {n|file|files} — git diff shows the change, git checkout undoes it',
            n=len(todo)))
    return 0


def cmd_check(args) -> int:
    # 1つの検査だけ: octavo check values|cites|lint（前からの octavo values / checkbib / lint と同じ）
    part = getattr(args, 'part', None)
    if part == 'values':
        return cmd_values(args)
    if part == 'cites':
        return cmd_checkbib(args)
    if part == 'lint':
        return cmd_lint(args)
    cfg = configmod.load(args.config)
    return auditmod.run(cfg, strict=args.strict, verbose=args.verbose,
                        anonymous=args.anonymous, as_json=args.json)


def cmd_bundle(args) -> int:
    cfg = configmod.load(args.config)
    targets = be.resolve_targets(args.to, 'paper') if args.to else ['typst']
    if len(targets) != 1:
        print(t('bundle packs one format at a time (--to typst, say)'),
              file=sys.stderr)
        return 1
    return bundlemod.run(cfg, targets[0], out=args.out, as_dir=args.dir,
                         anonymous=args.anonymous,
                         as_replication=args.replication,
                         with_raw=args.with_raw_data, document=args.document,
                         standalone=args.standalone, lang=args.lang, verify=args.verify)


def cmd_review(args) -> int:
    if args.json:
        import json as _json
        try:
            print(_json.dumps(reviewmod.as_json(Path(args.docx)),
                              ensure_ascii=False))
        except reviewmod.DocxError as e:
            print(str(e), file=sys.stderr)
            return 1
        return 0
    only = 'comment' if args.comments else ('ins' if args.insertions else '')
    return reviewmod.run(Path(args.docx), only=only)


def cmd_data(args) -> int:
    cfg = configmod.load(args.config)
    if args.action == 'inputs':
        return _data_inputs(cfg, args)
    return dataset.run(cfg, args.action, args.files)


def _data_inputs(cfg, args) -> int:
    """octavo data inputs [名前]: 宣言した入力と、その場所。

    名前を1つ渡すと、場所だけを1行で出す（ヘルパーの ov_input() が読む）。
    """
    from . import inputs as inputmod
    rows = inputmod.declared(cfg)
    if args.files:
        name = args.files[0]
        if name not in rows:
            print(t('no input named {name} (inputs in octavo.toml)', name=name),
                  file=sys.stderr)
            return 1
        print(rows[name].path)
        return 0
    if args.json:
        import json as _json
        print(_json.dumps({'inputs': inputmod.describe(cfg)}, ensure_ascii=False))
        return 0
    if not rows:
        print(t('no inputs are declared. To use data from another project or folder, '
                'write this in octavo.toml:') + '\n    [inputs]\n    prep = "../survey-prep"')
        return 0
    bad = 0
    for row in inputmod.describe(cfg):
        kind = t('Octavo project') if row['project'] else t('folder')
        print(f"{row['name']}: {row['path']}  ({kind})")
        if row['from_env']:
            print('    ' + t('from {env} (octavo.toml says {declared})',
                             env=row['env'], declared=row['declared']))
        if not row['exists']:
            bad += 1
            print('    ' + tag('warning') + ' ' + t(
                'no such folder (set {env}, or fix inputs in octavo.toml)', env=row['env']))
            continue
        if row.get('commit'):
            print('    ' + t('commit {commit}', commit=row['commit'][:12])
                  + ('  ' + t('(with uncommitted changes)') if row.get('modified') else ''))
        for k in row.get('stale') or ():
            print('    ' + tag('note') + ' ' + t(
                '{unit} there has changed since it last ran (run it in that project; '
                'octavo does not run it from here)', unit=k))
    return 1 if bad else 0


def cmd_checkbib(args) -> int:
    cfg = configmod.load(args.config)
    if args.json:
        return checkmod.run_json(cfg)
    return checkmod.run(cfg, show_list=args.list, show_unused=args.unused)


def cmd_bib(args) -> int:
    if args.action == 'login':
        # ウェブ API のキー（Zotero が手元で動いていないサーバーなどで使う）。キーは標準入力から読む
        # （コマンド行に書くと履歴に残る）。プロジェクトではなく共通の設定ファイル（~/.config/refolio/env）に書く
        key = (args.api_key or sys.stdin.readline()).strip()
        if not key or not args.user_id:
            print(t('usage: octavo bib login --user-id ID (and the API key on stdin)'), file=sys.stderr)
            return 2
        path = zoteromod.save_credentials(key, args.user_id)
        try:
            n = len(zoteromod.collections('web'))
        except zoteromod.ZoteroError as e:
            print(str(e), file=sys.stderr)
            return 1
        print(t('saved the Zotero web API key to {path} ({n} {n|collection|collections} found)', path=path, n=n))
        return 0
    if args.action == 'collections':
        try:
            names = zoteromod.collections(args.source)
        except zoteromod.ZoteroError as e:
            if args.json:
                import json as _json
                print(_json.dumps({'ok': False, 'error': str(e)}, ensure_ascii=False))
            else:
                print(str(e), file=sys.stderr)
            return 1
        if args.json:
            import json as _json
            print(_json.dumps({'ok': True, 'collections': names}, ensure_ascii=False))
        else:
            for c in names:   # Zotero と同じ木の形で
                print('  ' + '  ' * c['depth'] + c['name'])
        return 0

    cfg = configmod.load(args.config)
    if args.action == 'pull':
        dest = Path(args.out) if args.out else Path(cfg['bib_file'])
        # 指定が無ければ、設定のコレクション（無ければライブラリ全体）
        collection = args.collection or cfg['zotero_collection']
        try:
            n, src = zoteromod.pull(dest, collection, args.format, source=args.source)
        except zoteromod.ZoteroError as e:
            print(str(e), file=sys.stderr)
            return 1
        print(t('wrote {n} {n|entry|entries} to {path} (from {source})',
                n=n, path=dest, source=src))
        from . import handoff
        k = handoff.resolvable(cfg)
        if k:
            print(t('{n} Priorwork {n|mark|marks} can now take {n|its|their} .bib {n|key|keys}: '
                    'octavo priorwork resolve', n=k))
        return checkmod.run(cfg, show_list=False, show_unused=False)
    if args.action == 'tidy':
        return bib_tidy(cfg, args)
    if args.action == 'rekey':
        return bib_rekey(cfg, args)
    if args.action == 'clean':
        src = Path(cfg['bib_file'])
        out = Path(args.out) if args.out else src.with_name(src.stem + '.clean.bib')
        n, p = bibmod.clean(src, out)
        print(t('dropped {n} needless {n|field|fields} and wrote {path} (the '
                'original is untouched)', n=n, path=p))
        return 0
    return 1


def bib_rekey(cfg, args) -> int:
    """Zotero で付け替えた citation key に、原稿の引用を合わせる（記録は Priorwork の
    zotero-keys.json の形）。--dry-run は数えるだけ。.bib は --bib のときだけ直す（ふつうは bib pull）。"""
    from . import rekey
    if not args.record:
        print(t('usage: octavo bib rekey FILE (a record of renamed keys)'), file=sys.stderr)
        return 2
    try:
        mapping = rekey.read_map(Path(args.record))
    except rekey.RekeyError as e:
        print(str(e), file=sys.stderr)
        return 1
    total = 0
    for path in rekey.files(cfg):
        text = path.read_bytes().decode('utf-8')
        new, n = rekey.rewrite(text, mapping)
        if n:
            total += n
            print(f'  {cfg.rel(path)}: ' + t('{n} {n|citation|citations}', n=n))
            if not args.dry_run:
                path.write_bytes(new.encode('utf-8'))
    bib = Path(cfg['bib_file'])
    if args.bib and bib.is_file():
        text = bib.read_bytes().decode('utf-8')
        new, n, clash = rekey.rewrite_bib(text, mapping)
        if n:
            print(f'  {cfg.rel(bib)}: ' + t('{n} {n|entry|entries}', n=n))
            if not args.dry_run:
                bib.write_bytes(new.encode('utf-8'))
        for k in clash:
            print(t('  [skipped] {key}: the .bib already has {new}', key=k, new=mapping[k]))
    if args.dry_run:
        print(t('would change {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record); '
                'nothing written', n=total, m=len(mapping)))
        return 0
    print(t('changed {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record)',
            n=total, m=len(mapping)))
    missing = sorted(k for k in rekey.cited(cfg) if k in set(mapping.values()) and k not in rekey.bib_keys(bib))
    if missing:
        print(t('{n} new {n|key is|keys are} not in {path} yet: octavo bib pull',
                n=len(missing), path=cfg.rel(bib)))
    return 0


def tidy_record_path(cfg) -> Path:
    """Octavo が Zotero に作ったコレクションの記録（git に入れる。別の機械で整えても同じものを消せる）。"""
    return Path(cfg['bib_file']).parent / 'zotero-collections.json'


def main_lang(cfg) -> str:
    """主の原稿（設定で最初の文書）の言語。Zotero に作るコレクションの名前（非引用文献 / Not cited
    など）はこれに従う。節の名前は原稿の見出しから取るので、それとそろう。"""
    for doc in cfg.documents.values():
        if not doc.translation_of:
            return cfg.for_document(doc)['lang']
    return cfg['lang']


def tidy_sections(cfg) -> list:
    """メインの下の置き場所 [(パス, キー)]: 原稿ごと・いちばん浅い見出しの節ごとに、引いているキー。

    節の番号はプリントの章番号に合わせる（プリントに出ない見出しは数えない、first_section に従う）。"""
    from . import crossref as xref
    envs = xref.theorem_envs(cfg)
    kinds = xref.kinds_of(envs)
    docs = []
    for name, src, appendix in cfg.sources():
        doc = cfg.documents[name]
        if doc.translation_of:
            # 言語違いの原稿は主の原稿と同じ節なので数えない（同じコレクションが2組できる）
            continue
        view = cfg.for_document(doc)
        keep = {'print', 'doc', 'typst', 'pdf', doc.profile}
        docs.append((name, xref.printed_sections(mdlib.read(src), kinds, keep, view['first_section'],
                                                 envs, appendix), appendix))
    return zoteromod.section_paths(docs, main_lang(cfg))


def bib_tidy(cfg, args) -> int:
    """メインの Zotero コレクションを、原稿の節ごとに仕分ける（既定は計画を出すだけ）。"""
    import json as _json
    keys = [k.strip() for k in (args.keys or '').split(',') if k.strip()] or None
    cited = checkmod.collect(cfg).cited
    record_path = tidy_record_path(cfg)
    try:
        record = _json.loads(record_path.read_text(encoding='utf-8'))
    except (OSError, ValueError):
        record = {}
    record = record if isinstance(record, dict) else {}
    if not isinstance(record.get('made'), dict):
        record['made'] = {}
    try:
        plan = zoteromod.tidy_plan(cfg['zotero_collection'], cfg['zotero_linked'], cited,
                                   whole_library=args.library, sections=tidy_sections(cfg),
                                   made=record['made'], lang=main_lang(cfg))
    except zoteromod.ZoteroError as e:
        if args.json:
            print(_json.dumps({'ok': False, 'error': str(e)}, ensure_ascii=False))
        else:
            print(str(e), file=sys.stderr)
        return 1
    shown = ('add', 'sort', 'uncited', 'unpinned', 'not_found')
    out = {'ok': True, 'write': bool(cfg['zotero_write']),
           'main': plan['main'], 'linked': plan['linked'],
           **{k: [{x: v for x, v in j.items() if x not in ('item', 'version', 'collections', 'new')}
                  if isinstance(j, dict) else j for j in plan[k]] for k in shown},
           'near': plan.get('near', {}),
           'create': [c['path'] for c in plan['create']], 'delete': [c['path'] for c in plan['delete']],
           'rename': [{'from': c['from'], 'to': c['path']} for c in plan.get('rename', [])]}
    refused = ''
    if args.apply:
        if not cfg['zotero_write']:
            refused = t("Octavo may not change Zotero in this project. To allow it, set 'zotero_write': True "
                        'in octavo.toml')
        else:
            record['made'] = dict(plan['made'])     # Zotero で消されたものは忘れる
            done, failed = zoteromod.tidy_apply(plan, keys, record)
            out['done'] = done
            out['failed'] = [{'key': k, 'why': w} for k, w in failed]
            out['created'] = record.pop('created', [])
            out['deleted'] = record.pop('deleted', [])
            out['renamed'] = record.pop('renamed', [])
            try:
                record_path.parent.mkdir(parents=True, exist_ok=True)
                record_path.write_text(_json.dumps(record, ensure_ascii=False, indent=2, sort_keys=True)
                                       + '\n', encoding='utf-8')
            except OSError as e:
                out['failed'].append({'key': cfg.rel(record_path), 'why': str(e)})
    if args.json:
        if refused:
            out.update(ok=False, error=refused)
        print(_json.dumps(out, ensure_ascii=False))
        return 1 if refused or out.get('failed') else 0

    print(t('main collection: {path}', path=plan['main']))
    if plan['linked']:
        print(t('linked: {paths}', paths=', '.join(plan['linked'])))
    picked = (lambda x: keys is None or x['key'] in keys or x.get('mark') in keys)
    skipped = (lambda x: '' if picked(x) else '  ' + t('(skipped)'))
    to = (lambda x: '  → ' + ', '.join(x['to']) if x['to'] else '')
    if plan['create']:
        print('\n' + t('collections to make ({n}):', n=len(plan['create'])))
        for c in plan['create']:
            print(f"  + {c['path']}")
    if plan.get('rename'):
        print('\n' + t('collections Octavo made whose section number changed — to rename ({n}):',
                        n=len(plan['rename'])))
        for c in plan['rename']:
            print(f"  ~ {c['from']} → {c['path']}")
    if plan['add']:
        print('\n' + t('cited but not in the main collection — to add ({n}):', n=len(plan['add'])))
        for x in plan['add']:
            print(f"  + {x['key']:<28} {x['title'][:40]}  ← {x['from']}"
                  + ('  ' + t('(found outside the linked collections)') if x.get('where') == 'library' else '')
                  + ('  ' + t('(cited as {mark}, found by its DOI)', mark=x['mark']) if x.get('mark') else '')
                  + to(x) + skipped(x))
    if plan['sort']:
        print('\n' + t('cited — to sort into the sections they are cited in ({n}):', n=len(plan['sort'])))
        for x in plan['sort']:
            print(f"  > {x['key']:<28} {x['title'][:40]}" + to(x) + skipped(x))
    if plan['uncited']:
        print('\n' + t('cited nowhere — to move into the uncited collection, still in the main one ({n}):',
                        n=len(plan['uncited'])))
        for x in plan['uncited']:
            print(f"  - {x['key']:<28} {x['title'][:40]}" + to(x) + skipped(x))
    if plan['delete']:
        print('\n' + t('collections Octavo made that are now empty — to delete ({n}):', n=len(plan['delete'])))
        for c in plan['delete']:
            print(f"  x {c['path']}")
    if plan['unpinned']:
        print('\n' + t('not cited, but the citation key is not pinned, so left alone ({n}):', n=len(plan['unpinned'])))
        for x in plan['unpinned']:
            print(f"  ? {x['key']:<28} {x['title'][:50]}")
    near = plan.get('near') or {}
    if near:
        print('\n' + t('cited keys not found, with a key in Zotero that looks close — a typo in the manuscript? ({n}):',
                        n=len(near)))
        for k, m in sorted(near.items()):
            print(f'  ? {k:<28} → {m}')
    if plan['not_found']:
        if args.library:
            print('\n' + t('cited but nowhere in the Zotero library ({n}): {keys}',
                            n=len(plan['not_found']), keys=', '.join(plan['not_found'])))
        else:
            print('\n' + t('cited but in neither the main nor the linked collections ({n}): {keys} '
                            '(octavo bib tidy --library looks in the whole library)',
                            n=len(plan['not_found']), keys=', '.join(plan['not_found'])))
    if not (plan['add'] or plan['sort'] or plan['uncited'] or plan['delete'] or plan.get('rename')):
        print('\n' + t('the main collection matches the manuscripts'))
        return 0
    if refused:
        print('\n' + refused, file=sys.stderr)
        return 1
    if not args.apply:
        print('\n' + t('nothing was changed. octavo bib tidy --apply changes Zotero as above '
                        '(only which collection the entries are in, and the collections for sorting them; '
                        'no entry is deleted)'))
        return 0
    for x in out['failed']:
        print(f"  {tag('failed')} {x['key']}: {x['why']}", file=sys.stderr)
    print('\n' + t('changed {n} {n|entry|entries} in Zotero. Then: octavo bib pull', n=len(out['done'])))
    return 1 if out['failed'] else 0


def cmd_csl(args) -> int:
    if args.action == 'list':
        rows = cslmod.cached()
        if not rows:
            print(t('the cache is empty. Fetch one with e.g. octavo csl get apa'))
        for p in rows:
            print(f'  {p.stem:<44} {cslmod.title_of(p)}')
        print('\n' + t('kept in: {path}', path=cslmod.CACHE_DIR))
        print(t('aliases:') + ' ' + ', '.join(sorted(cslmod.ALIASES)))
        return 0
    if args.action == 'get':
        if not (args.name or '').strip():
            print(t('name the style to fetch, e.g. octavo csl get apa'), file=sys.stderr)
            return 2
        try:
            p = cslmod.fetch(args.name)
        except cslmod.CSLError as e:
            print(str(e), file=sys.stderr)
            return 1
        print(f'{p}\n  {cslmod.title_of(p)}')
        print('\n  ' + t('write  csl = "{id}"  in octavo.toml', id=p.stem))
        return 0
    if args.action == 'which':
        cfg = configmod.load(args.config)
        try:
            p = cslmod.resolve(cfg['csl'], cfg.root, allow_download=False)
        except cslmod.CSLError as e:
            print(str(e), file=sys.stderr)
            return 1
        if p is None:
            print(t("pandoc's built-in chicago-author-date is used (no .csl file)"))
        else:
            print(f'{p}\n  {cslmod.title_of(p)}')
        return 0
    return 1


def cmd_doctor(args) -> int:
    if args.json:
        import json as _json
        print(_json.dumps(doctormod.as_json(), ensure_ascii=False))
        return 0
    return doctormod.report(verbose=args.verbose)


def cmd_setup(args) -> int:
    if args.r_editor:
        return envsetup.r_editor()
    script = paths.setup_script()
    if paths.on_windows():
        # Windows は setup.ps1（winget）。TeX はそこでは入れない
        if script is None:
            sys.exit(t('setup.ps1 is missing, so this cannot run here'))
        if args.with_tex:
            sys.exit(t('On Windows, octavo setup does not install TeX. Install MiKTeX or '
                       'TeX Live yourself if you need LaTeX / Beamer.'))
        cmd = ['powershell', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', str(script)]
        for flag, ps in (('with_pandoc', '-WithPandoc'), ('no_quarto', '-NoQuarto'), ('no_r', '-NoR'),
                         ('check', '-Check')):
            if getattr(args, flag):
                cmd.append(ps)
        if not paths.is_clone():
            cmd += ['-OctavoVersion', __version__]
        return subprocess.call(cmd)
    if script is None or not shutil.which('bash'):
        sys.exit(t('setup.sh or bash is missing, so this cannot run here'))
    cmd = ['bash', str(script)]
    for flag in ('with_pandoc', 'with_tex', 'no_quarto', 'no_r', 'check'):
        if getattr(args, flag):
            cmd.append('--' + flag.replace('_', '-'))
    # clone でなければ CLI も PyPI から入れ直す。版はいま動いているものに合わせる
    if not paths.is_clone():
        cmd += ['--octavo-version', __version__]
    return subprocess.call(cmd)


def cmd_tool_get(args) -> int:
    """pandoc / uv / quarto / octavo-kit を、管理者の権限なしで利用者の ~/.local/bin に入れる（Rust の octavo がする）。"""
    from . import prepare
    exe = prepare.binary()
    if not exe:
        print(t('this needs the Rust octavo (in the octavo-kit wheel for Linux, macOS and Windows, or '
                'the VS Code extension); install {tool} yourself instead', tool=args.tool), file=sys.stderr)
        return 1
    return subprocess.call([exe, 'tool-get', args.tool])


def cmd_lock(args) -> int:
    """確定した文章のロック（Rust の octavo がする: rust/src/locks.rs）。"""
    from . import prepare
    exe = prepare.binary()
    if not exe:
        print(t('octavo lock needs the Rust octavo (in the octavo-kit wheel for Linux, macOS and Windows, '
                'or the VS Code extension)'), file=sys.stderr)
        return 1
    return subprocess.call([exe, *args.argv])


def cmd_env(args) -> int:
    return envsetup.run(configmod.load(args.config))


def cmd_migrate(args) -> int:
    """前からのプロジェクトを今の形に: 引数なしは CLAUDE.md -> AGENTS.md、
    --docs は原稿を docs/<名前>/ へ。"""
    cfg = configmod.load(args.config)
    if args.json:
        import json
        updates, notes = pending_updates(cfg)
        print(json.dumps({'updates': updates, 'notes': notes}, ensure_ascii=False))
        return 0
    if args.docs:
        from . import relocate
        return relocate.run(cfg, dry_run=args.dry_run, allow_dirty=args.allow_dirty)
    if args.syntax:
        from . import syntax
        return syntax.run(cfg, dry_run=args.dry_run, allow_dirty=args.allow_dirty)
    if args.rules:
        return migrate_rules(cfg, args.dry_run, args.allow_dirty)
    if args.helper:
        from . import helpers
        return helpers.run(cfg, dry_run=args.dry_run)
    if args.toml:
        from . import configmove
        return configmove.run(Path(cfg.root), dry_run=args.dry_run)
    moved, line = scaffold.migrate_instructions(Path(cfg.root), args.dry_run)
    print(('(' + t('dry run') + ') ' if args.dry_run and moved else '') + line)
    if not moved and (Path(cfg.root) / scaffold.INSTRUCTIONS).is_file():
        print(t('to bring its Octavo sections up to date: {cmd}', cmd='octavo migrate --rules'))
    from . import helpers
    old = helpers.outdated(cfg)
    if old:
        print(t('{files}: an older copy of the analysis helper; to update it: {cmd}',
                files=', '.join(old), cmd='octavo migrate --helper'))
    return 0


def pending_updates(cfg) -> tuple:
    """octavo migrate で今の形にできるもの（octavo migrate --json。拡張のサイドバーが読む）。

    それぞれの移行の「何が変わるか」を調べる関数を呼ぶだけで、何も書き換えない。
    戻り値は ([{key, args, label, detail}], [自動では直さないものの説明])。
    args は octavo migrate に足す引数。
    """
    from . import helpers, relocate, syntax
    root = Path(cfg.root)
    updates, notes = [], []

    def add(key, args, label, detail=''):
        updates.append({'key': key, 'args': args, 'label': label, 'detail': detail})

    from . import configmove
    if configmove.old_file(root):
        add('config', ['--toml'], t('Turn octavo.config.py into octavo.toml'))
    if scaffold.migrate_instructions(root, dry_run=True)[0]:
        add('instructions', [], t('Move the rules from CLAUDE.md to AGENTS.md'))
    moves, _ = relocate.plan(cfg)
    if moves:
        add('docs', ['--docs'], t('Move the manuscripts into docs/'),
            ', '.join(mv.name for mv in moves))
    files = [cfg.rel(p.path) for _, ps in syntax.plan_all(cfg) for p in ps if p.changes]
    if files:
        add('syntax', ['--syntax'], t('Rewrite the older notation in the manuscripts'), ', '.join(files))
    got = scaffold.rules_update(root)
    if got and got[3]:
        # 手を入れた節だけが違うなら、数えない（ずっと「更新できる」と出続けないように）
        edited = scaffold.rules_edited(root)
        if [n for n in got[3] if n not in edited]:
            add('rules', ['--rules'], t("Replace Octavo's sections of {file} with the current ones",
                                        file=got[0].name), ', '.join(got[3]))
        if edited:
            notes.append(t('{file}: the {names} {n|section has|sections have} your own edits, so '
                           '{n|it is|they are} not counted; octavo migrate --rules --dry-run shows '
                           'what replacing {n|it|them} would change',
                           file=got[0].name, names=', '.join(edited), n=len(edited)))
    state = helpers.status(cfg)
    old = [h.name for h in state if h.state in ('old', 'missing')]
    if old:
        add('helper', ['--helper'], t('Update the analysis helper'), ', '.join(old))
    for h in state:
        if h.state == 'edited':
            notes.append(t('{file}: an edited copy of the analysis helper, so it is left as it is',
                           file=cfg.rel(h.path)))
    return updates, notes


def migrate_rules(cfg, dry_run: bool, allow_dirty: bool) -> int:
    """約束事のファイルの Octavo の節を今のひな型に（octavo migrate --rules）。"""
    import difflib
    from .relocate import _git
    root = Path(cfg.root)
    got = scaffold.rules_update(root)
    if got is None:
        print(t('There is no AGENTS.md (or CLAUDE.md with rules), so there is nothing to update.'))
        return 0
    p, old, new, changed = got
    if not changed:
        print(t('{file}: every Octavo section is already current', file=p.name))
        return 0
    diff = difflib.unified_diff(old.splitlines(), new.splitlines(), f'{p.name} (now)',
                                f'{p.name} (updated)', lineterm='', n=1)
    print('\n'.join(diff))
    print('\n' + t('sections to replace: {names}', names=', '.join(changed)))
    print(t('anything you wrote inside these sections is replaced too — copy it out first if '
            'you want to keep it (text before the first section is kept)'))
    if dry_run:
        print(t('nothing was changed (drop --dry-run to update it)'))
        return 0
    in_git = _git(root, 'rev-parse', '--is-inside-work-tree').returncode == 0
    if in_git and not allow_dirty and _git(root, 'status', '--porcelain', '--', str(p)).stdout.strip():
        print(t('{file} has uncommitted changes — commit them first (so git can show and undo '
                'the update), or add --allow-dirty', file=p.name))
        return 1
    tracked = in_git and _git(root, 'ls-files', '--error-unmatch', str(p)).returncode == 0
    if not tracked:
        bak = p.with_name(p.name + '.bak')
        bak.write_text(old, encoding='utf-8')
        print(t('the previous version is kept as {file}', file=bak.name))
    from .syntax import write_like
    write_like(p, new, p.read_bytes())
    print(t('updated {file}', file=p.name) + (' — ' + t('git diff shows the change, git checkout '
                                                          'undoes it') if tracked else ''))
    return 0


def cmd_init(args) -> int:
    try:
        parts = scaffold.parse_parts(args.with_parts or '')
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    if args.all:
        parts = {**{k: k for k in scaffold.PARTS}, **parts}
    rc = scaffold.init(Path(args.dir), lang=args.lang, force=args.force,
                       example=args.example, parts=parts, engine=args.engine)
    if rc == 0 and args.env and 'analysis' in parts:
        return _env_after(configmod.resolve(args.dir))
    return rc


def _env_after(config: Path) -> int:
    """`--env`: 作った分析の環境（.venv と、R なら renv）をそのまま整える。"""
    from . import envsetup
    print()
    return envsetup.run(configmod.load(config))


def cmd_new(args) -> int:
    kw = dict(force=args.force, example=args.example, appendix=args.appendix, tex=args.tex,
              engine=args.engine, lang=args.lang)
    if not args.json:
        rc = scaffold.new(configmod.resolve(args.config), args.kind, args.name, **kw)
        if rc == 0 and args.env and args.kind == 'analysis':
            return _env_after(configmod.resolve(args.config))
        return rc
    # 拡張機能用: 作ったもの・開くファイル・止まった理由を JSON で。パスは CLI が決める
    import contextlib
    import io
    import json as _json
    made: list = []
    err = io.StringIO()
    with contextlib.redirect_stderr(err):
        rc = scaffold.new(configmod.resolve(args.config), args.kind, args.name, quiet=True, made=made, **kw)
    opened = None
    if rc == 0:
        cfg = configmod.load(args.config)
        if args.kind == 'analysis':
            stem = args.name[:-len('.qmd')] if args.name.endswith('.qmd') else args.name
            opened = str(cfg.root / 'analysis' / f'{stem}.qmd')
        elif args.kind in ('figure', 'table'):
            ext, key = {'figure': ('.typ', 'figure_src_dir'),
                        'table': ('.csv', 'table_src_dir')}[args.kind]
            stem = args.name[:-len(ext)] if args.name.endswith(ext) else args.name
            opened = str(Path(cfg[key]) / f'{stem}{ext}')
        elif args.lang and f'{args.name}.{args.lang}' in cfg.documents:
            opened = str(cfg.documents[f'{args.name}.{args.lang}'].src)     # 足した言語違いの原稿
        elif args.name in cfg.documents:
            # 足したものを開く（--tex なら main.tex、--appendix なら付録、ほかは原稿）
            doc = cfg.documents[args.name]
            src = Path(doc.src)
            opened = str(src.parent / 'main.tex' if args.tex
                         else doc.appendix if args.appendix and doc.appendix else src)
    from . import envsetup
    env_needed = bool(rc == 0 and args.kind == 'analysis'
                      and envsetup.pending(configmod.load(args.config)))
    print(_json.dumps({'ok': rc == 0, 'error': err.getvalue().strip() or None,
                       'open': opened, 'made': [m.strip() for m in made],
                       'env_needed': env_needed},
                      ensure_ascii=False))
    return rc


def cmd_reference_docx(args) -> int:
    from .backends.docx import make_reference_docx
    dest = Path(args.out)
    make_reference_docx(dest)
    print(t('Wrote {path}. Open it in Word, set up the styles (Heading 1, Body '
            'Text, Table Caption and so on), then write this in '
            'octavo.toml:', path=dest)
          + f'\n  docx_reference = "{dest.name}"')
    return 0


def cmd_outline(args) -> int:
    from .backends.docx import outline
    cfg = configmod.load(args.config)
    if args.paragraphs:
        return _outline_paragraphs(cfg, args)
    if args.contains or args.lines:
        print(t('--contains and --lines go with --paragraphs'), file=sys.stderr)
        return 2
    for name, src, is_appendix in cfg.sources():
        if args.documents and name not in args.documents:
            continue
        doc = cfg.documents[name]
        head = f'{name} ' + t('(appendix)') if is_appendix else name
        print(f'== {head}  ({cfg.rel(src)}, profile={doc.profile})')
        for line in outline(mdlib.read(src)):
            print('  ' + line)
    return 0


PARA_PROBLEMS = {
    'no-kind': lambda: t('no kind'),
    'continues-nothing': lambda: t('continues nothing (no mark above it under this heading)'),
    'unknown-kind': lambda: t('unknown kind'),
    'unused-kind': lambda: t('a kind this manuscript does not use'),
    'no-text': lambda: t('no text yet'),
    'joined': lambda: t('needs a blank line before the mark (it joins the paragraph above)'),
    'same-kind': lambda: t('note: the third paragraph in a row of this kind'),
}


def _outline_paragraphs(cfg, args) -> int:
    """段落ごとに、種類・主張・本文の最初の文（構成表と本文が食い違っていないかを人が見る）。"""
    import json as _json
    from . import paragraphs as paramod
    from . import writing as writingmod
    out = []
    first, last_line = 1, None
    if args.lines:
        m = re.match(r'(\d+)(?:\s*[-–:,]\s*(\d*))?$', args.lines.strip())
        if not m:
            print(t('--lines takes a range of lines: 60-120 (or 60- for the rest)'), file=sys.stderr)
            return 2
        first = int(m.group(1))
        last_line = int(m.group(2)) if m.group(2) else (first if m.group(2) is None else None)
    inside = lambda n: n is not None and first <= n and (last_line is None or n <= last_line)
    for name, src, is_appendix in cfg.sources():
        if args.documents and name not in args.documents:
            continue
        doc = cfg.documents[name]
        sel = writingmod.select(cfg, doc, every=True)
        got = paramod.review(mdlib.read(src), writingmod.kind_index(sel), sel['sections'], is_appendix,
                             every=writingmod.kind_index(sel, usable=False),
                             unplanned=writingmod.sentence_sections(sel))
        if args.lines:
            # 小節ごとに点検するため。印は原稿全体で付けてから（続きの印・連続の数え方を変えない）絞る
            got['paragraphs'] = [r for r in got['paragraphs'] if inside(r['line'])]
            got['repeats'] = [r for r in got['repeats'] if any(inside(n) for n in r['lines'])]
            got['asks'] = [a for a in got['asks'] if inside(a['line'])]
        out.append({'doc': name, 'file': cfg.rel(src), 'appendix': is_appendix, **got})
    if args.json:
        print(_json.dumps(out, ensure_ascii=False))
        return 0
    for d in out:
        head = f"{d['doc']} " + t('(appendix)') if d['appendix'] else d['doc']
        print(f"== {head}  ({d['file']})")
        last = object()
        for r in d['paragraphs']:
            if r['heading_line'] != last:
                last = r['heading_line']
                if r['heading']:
                    print('  ' * r['heading_level'] + '#' * r['heading_level'] + ' ' + r['heading']
                          + f"  ({r['heading_line']})")
            pad = '  ' * (r['heading_level'] + 1)
            marks = ''.join(' [' + PARA_PROBLEMS[m]() + ']' for m in r['problems'])
            if r['near']:
                marks += ' ' + t('(did you mean {names}?)', names=', '.join(r['near']))
            kind = (paramod.CONTINUES + ' ' if r['continues'] else '') + (r['kind'] or '') \
                + ''.join(' + ' + k for k in r.get('also', []))
            print(f"{pad}{r['line']:>4}  {kind.strip()}{marks}")
            if r['claim']:
                print(f"{pad}      {t('claim')}: {r['claim']}")
            if r['first_sentence']:
                print(f"{pad}      {t('first')}: {r['first_sentence']}")
            if args.contains and r['contains']:
                print(f"{pad}      {t('contains')}: {r['contains']}")
            for c in (r.get('also_contains') or []) if args.contains else []:
                if c:
                    print(f"{pad}      {t('contains')}: {c}")
        for rp in d['repeats']:
            print('  ' + tag('note') + ' ' + t('the same phrase-bank line {n|once|# times} under "{heading}": {text} ({id}) at lines {lines}',
                                              n=len(rp['lines']), heading=rp['heading'] or '',
                                              text=rp['text'], id=rp['id'],
                                              lines=', '.join(str(x) for x in rp['lines'])))
        for a in d['asks']:
            print('  ' + tag('note') + ' ' + t('question for the author at line {line}: {text}',
                                              line=a['line'], text=a['text']))
        rows = d['paragraphs']
        n = {k: sum(1 for r in rows if k in r['problems']) for k in PARA_PROBLEMS}
        print('  ' + t('{n} {n|paragraph|paragraphs}', n=len(rows)) + ': '
              + ', '.join(f'{PARA_PROBLEMS[k]()} {v}' for k, v in n.items() if v)
              if any(n.values()) else '  ' + t('{n} {n|paragraph|paragraphs}', n=len(rows)))
    return 0


def cmd_selftest(args) -> int:
    from . import selftest
    targets = be.resolve_targets(args.to, 'paper') if args.to else None
    return selftest.run(targets=targets, csl=args.csl, keep=args.keep,
                        offline=args.offline)


def cmd_release(args) -> int:
    """節目の版をタグにし、組んだ PDF を GitHub Release に付ける（ghrelease.py）。"""
    from . import ghrelease
    cfg = configmod.load(args.config)
    targets = be.resolve_targets(args.to, 'paper') if args.to else None
    return ghrelease.run(cfg, args.document, args.label, targets=targets,
                         anonymous=args.anonymous, offline=args.offline,
                         dry_run=args.dry_run)


def cmd_template(args) -> int:
    """ひな型の一覧・コピー・同梱との差分（上書きの仕組みは tmpl.py）。"""
    from . import tmpl
    cp = configmod.resolve(args.config)
    root = cp.parent if cp.is_file() else None
    try:
        name = tmpl.check_name(args.name) if args.name else None
    except tmpl.TemplateError:
        print(t('not a template name: {name}', name=args.name), file=sys.stderr)
        return 2
    bundled = tmpl.bundled_names()
    # Word の見た目の元（reference.docx）は同梱のファイルではなく pandoc の既定から作る。
    # `octavo template copy word` でプロジェクト（か --user）の templates/word/ に書く
    if name in ('word', WORD_TEMPLATE) and args.action == 'copy':
        return copy_word_template(args, root)

    if args.action == 'list':
        rows = []
        for rel in bundled:
            layer, path = tmpl.resolve(rel, root)
            rows.append({'name': rel, 'from': layer, 'path': str(path)})
        for rel, layer, path in tmpl.overrides(root):
            if rel not in bundled:
                rows.append({'name': rel, 'from': layer, 'path': str(path)})
        if not any(r['name'] == WORD_TEMPLATE for r in rows):
            # まだ作っていなくても一覧に出す（作り方は octavo template copy word）
            rows.append({'name': WORD_TEMPLATE, 'from': tmpl.BUNDLED, 'path': ''})
        dirs = {n: str(d) for n, d in tmpl.layers(root)}
        if args.json:
            import json as _json
            print(_json.dumps({'layers': dirs, 'templates': rows}, ensure_ascii=False))
            return 0
        label = {tmpl.PROJECT: t('this project'), tmpl.USER: t('yours'),
                 tmpl.BUNDLED: ''}
        width = max(len(r['name']) for r in rows)
        for r in rows:
            print(f"  {r['name'].ljust(width)}  {label[r['from']]}".rstrip())
        print('\n' + t('Looked for in this order (the first one found is used):'))
        for n, d in tmpl.layers(root):
            print(f'  {n:<8} {d}')
        print(t('Start your own with octavo template copy <name> [--user].'))
        return 0

    if not name:
        print(t('which template? (octavo template list shows them)'), file=sys.stderr)
        return 2
    if name not in bundled:
        print(t('no bundled template called {name} (octavo template list shows them)',
                name=name), file=sys.stderr)
        return 1
    source = tmpl.templates_dir() / name

    if args.action == 'copy':
        if args.user:
            dest = tmpl.user_dir() / name
        elif root is not None:
            dest = tmpl.project_dir(root) / name
        else:
            print(t('not inside a project (no octavo.toml here) — '
                    'add --user to copy it for all your projects'), file=sys.stderr)
            return 1
        if dest.exists() and not args.force:
            print(t('{path} is already there (--force overwrites it)', path=dest),
                  file=sys.stderr)
            return 1
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(source.read_bytes())
        print(t('wrote {path} — edit it; it is used instead of the bundled one',
                path=dest))
        return 0

    # diff: 同梱の側が変わったか（Octavo を更新したあとに見る）
    layer, path = tmpl.resolve(name, root)
    if layer == tmpl.BUNDLED:
        print(t('{name} is not overridden — the bundled one is in use', name=name))
        return 0
    import difflib
    diff = list(difflib.unified_diff(
        source.read_text(encoding='utf-8').splitlines(keepends=True),
        path.read_text(encoding='utf-8').splitlines(keepends=True),
        fromfile=f'bundled/{name}', tofile=str(path)))
    if not diff:
        print(t('{path} is the same as the bundled one', path=path))
        return 0
    sys.stdout.writelines(diff)
    return 0


WORD_TEMPLATE = 'word/reference.docx'


def copy_word_template(args, root) -> int:
    """Word の見た目の元（pandoc の既定の reference.docx）を templates/word/ に書く。
    以後の Word の出力はこれのスタイルで組まれる（設定の docx_reference があればそちら）。"""
    from . import tmpl
    from .backends.docx import make_reference_docx
    if args.user:
        dest = tmpl.user_dir() / WORD_TEMPLATE
    elif root is not None:
        dest = tmpl.project_dir(root) / WORD_TEMPLATE
    else:
        print(t('not inside a project (no octavo.toml here) — '
                'add --user to copy it for all your projects'), file=sys.stderr)
        return 1
    if dest.exists() and not args.force:
        print(t('{path} is already there (--force overwrites it)', path=dest), file=sys.stderr)
        return 1
    make_reference_docx(dest)
    print(t('wrote {path} — open it in Word and set up the styles (Heading 1, Body Text, '
            'Table Caption and so on); Word output uses it from now on', path=dest))
    return 0


def cmd_docs(args) -> int:
    """AI 向けのリファレンスを、節ごとに表示する（入っている版のもの）。"""
    from . import docsref
    lang = args.lang or language()
    text = docsref.read(lang)
    if not text:
        print(t('the reference is not installed with this octavo'), file=sys.stderr)
        return 1
    if args.all:
        print(text)
        return 0
    if args.search:
        hits = docsref.search(text, args.search)
        if not hits:
            print(t('nothing in the reference mentions {word}', word=args.search))
            return 1
        for sec in hits:
            print(docsref.body(text, sec))
        return 0
    if not args.topic:
        print(text.split('\n', 1)[0].lstrip('# ').strip() + '\n')
        for level, title, _, _ in docsref.sections(text):
            print(('  ' if level == 3 else '') + title)
        print('\n' + t('octavo docs <number or words> shows a section (octavo docs 3.2, '
                       'octavo docs posters); --search WORD finds a word; --all prints everything'))
        return 0
    hits = docsref.find(text, ' '.join(args.topic))
    if not hits:
        print(t('no section called {name}: octavo docs lists them', name=' '.join(args.topic)),
              file=sys.stderr)
        return 1
    # 広い節が当たれば、その中の小さい節は重ねて出さない
    shown = []
    for sec in hits:
        if any(s[2] <= sec[2] < s[3] for s in shown):
            continue
        shown.append(sec)
        print(docsref.body(text, sec))
    return 0


def cmd_targets(args) -> int:
    """作れるもの（出力）の一覧。原稿の冒頭の outputs: と --to に書く名前。"""
    for name, backend in be.OUTPUTS.items():
        b = be.REGISTRY[backend]
        print(f'  {name:<8} {t(b.label):<28} pandoc {".".join(map(str, b.min_pandoc))}+')
    print('\n' + t('write them in the front matter (outputs: [pdf, slides]) or after --to'))
    return 0


# ---------------------------------------------------------------- 入口

def make_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        prog='octavo', description=usage_text(),
        formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--version', action='version', version=f'octavo {__version__}')
    sub = ap.add_subparsers(dest='cmd', required=True)

    def with_config(p):
        p.add_argument('--config', '-c', default=None,
                       help=t('the settings file, octavo.toml, or its folder (default: here)'))
        return p

    p = with_config(sub.add_parser('build', help=t('build the manuscripts')))
    p.add_argument('documents', nargs='*', help=t('document names (default: all of them)'))
    p.add_argument('--to', '-t',
                   help=t('output formats: {list} / all / print. Several, '
                          'comma-separated', list='/'.join(be.ALL)))
    p.add_argument('--appendix', action='store_true', help=t('build the appendix too'))
    p.add_argument('--compile', action='store_true',
                   help=t('typeset it as well (latexmk / typst compile)'))
    p.add_argument('--offline', action='store_true', help=t('do not go and fetch a CSL'))
    p.add_argument('--no-citations', action='store_true',
                   help=t('leave citations unresolved (a fast look at a draft)'))
    p.add_argument('--no-analysis', action='store_true',
                   help=t('do not run the .qmd (build with assets/values/ as it is)'))
    p.add_argument('--force-analysis', action='store_true',
                   help=t('run the .qmd again even if it is not stale'))
    p.add_argument('--anonymous', action='store_true',
                   help=t('build for blind review (hide anything identifying)'))
    p.add_argument('--sessions', action='store_true',
                   help=t('also cut lecture notes into one PDF per session (build/handouts/; '
                          'what octavo extract does)'))
    p.add_argument('--json', action='store_true',
                   help=t('print the results as machine-readable JSON (including where the PDF landed)'))
    p.set_defaults(func=cmd_build)

    p = with_config(sub.add_parser(
        'extract', help=t('cut the lecture handout into one PDF per session')))
    p.add_argument('document', help=t('the lecture notes (document name)'))
    p.add_argument('--session', '-s',
                   help=t('only these sessions (their ids, comma-separated; several make one PDF)'))
    p.add_argument('--pages', '-p', help=t('cut these printed page numbers instead (12-19,21)'))
    p.add_argument('--cover', action='store_true',
                   help=t('put the cover and the contents in front'))
    p.add_argument('--offline', action='store_true', help=t('do not go and fetch a CSL'))
    p.add_argument('--json', action='store_true',
                   help=t('print the result as machine-readable JSON'))
    p.set_defaults(func=cmd_extract)

    p = with_config(sub.add_parser('config', help=t('show or change the common settings')))
    p.add_argument('action', nargs='?', default='show', choices=['show', 'set', 'unset'])
    p.add_argument('key', nargs='?')
    p.add_argument('value', nargs='?')
    p.add_argument('--doc', metavar='NAME',
                   help=t("this document's own settings (written at the top of its manuscript)"))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_config)

    p = with_config(sub.add_parser('documents', help=t('list the registered manuscripts')))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_documents)

    p = with_config(sub.add_parser('preview-server', help=t(
        'stay running for the VS Code preview: build on request, keeping Typst warm (JSON lines '
        'on stdin/stdout)')))
    p.set_defaults(func=cmd_preview_server)

    p = with_config(sub.add_parser('watch', help=t('watch the manuscripts and rebuild')))
    p.add_argument('documents', nargs='*')
    p.add_argument('--to', '-t')
    p.add_argument('--appendix', action='store_true')
    p.add_argument('--compile', action='store_true')
    p.add_argument('--no-citations', action='store_true')
    p.add_argument('--no-analysis', action='store_true')
    p.set_defaults(func=cmd_watch)

    p = with_config(sub.add_parser('analysis', help=t('run the analysis (.qmd)')))
    p.add_argument('action', nargs='?', default='status',
                   choices=['status', 'run', 'mark-fresh', 'prose', 'missing', 'install'],
                   help=t('status=see whether it is up to date (default) / run=run it / '
                          'mark-fresh=record the named .qmd as up to date without running it / '
                          'prose=if only the prose of the named .qmd changed, update its HTML without '
                          'running the code / '
                          'missing=list the R packages the named .qmd use but are not installed / '
                          'install=install them'))
    p.add_argument('names', nargs='*',
                   help=t('with run: only these .qmd (run even if not stale)'))
    p.add_argument('--force', action='store_true',
                   help=t('run it again even if it is not stale'))
    p.add_argument('--keep-cache', action='store_true',
                   help=t('with run: keep the results for analysis prose (Python needs jupyter-cache)'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_analysis)

    p = with_config(sub.add_parser('priorwork', help=t('what came from Priorwork (literature/priorwork/)')))
    p.add_argument('action', nargs='?', default='list',
                   choices=['list', 'resolve', 'link', 'cards', 'ask', 'requests'],
                   help=t('list=what is there (default) / resolve=replace @PRIORWORK:<DOI> with the .bib keys / '
                          'link=add the surveys\' Zotero collections to zotero_linked / cards=the papers\' cards '
                          '(JSON) / ask=send a request to the Priorwork workspace / requests=what became of them'))
    p.add_argument('--workspace', help=t('ask, requests: the Priorwork workspace (default: OCTAVO_PRIORWORK_WORKSPACE)'))
    p.add_argument('--kind', default='other', choices=['start', 'use-surveys', 'other'],
                   help=t('ask: start=make a survey from the manuscript / use-surveys=use surveys already there'))
    p.add_argument('--manuscript', help=t('ask: the manuscript the request is about'))
    p.add_argument('--text', help=t('ask: the request (default: read from stdin)'))
    p.add_argument('survey', nargs='?', help=t('link: only this survey'))
    p.add_argument('--dry-run', action='store_true', help=t('show what would change, change nothing'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_priorwork)

    p = with_config(sub.add_parser('ai', help=t('hand a set task (proofread, summarize, ocr, …) to an AI; '
                                                'the answer is written to a file')))
    p.add_argument('action', nargs='?', default='list', choices=('list', 'check', 'run'),
                   help=t('list the tasks, check the connection, or run a task'))
    p.add_argument('task', nargs='?', help=t('run: the task'))
    p.add_argument('file', nargs='?', help=t('run: the file to send (text, PDF or image)'))
    p.add_argument('--lines', metavar='FROM-TO', help=t('run: only these lines of a text file'))
    p.add_argument('--section', metavar='KEY', help=t('run: only this section of a manuscript (its label)'))
    p.add_argument('--out', metavar='FILE', help=t('run: write the answer here instead'))
    p.add_argument('--force', action='store_true', help=t('run: replace a file octavo ai did not write'))
    p.add_argument('--dry-run', action='store_true', help=t('show what would change, change nothing'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_ai)

    p = with_config(sub.add_parser('translation',
                                   help=t('a manuscript and its version in another language, section by section')))
    p.add_argument('name', nargs='?', help=t('the document (the main one, or the one in another language)'))
    p.add_argument('--lang', choices=('ja', 'en'), help=t('which language, when there are several'))
    p.add_argument('--mark', nargs='*', metavar='KEY',
                   help=t('record these sections (default: every section in both) as matched as they are now'))
    p.add_argument('--print', metavar='KEY', help=t('what is needed to bring one section in line (for the AI)'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_translation)

    p = with_config(sub.add_parser('writing', help=t('the writing rules and phrase bank to follow')))
    p.add_argument('--for', dest='for_doc', metavar='DOC', help=t('what this manuscript uses'))
    p.add_argument('--file', metavar='FILE', help=t('the manuscript (or appendix) file being written'))
    p.add_argument('--line', type=int, metavar='N',
                   help=t('the line being written: its heading picks the section'))
    p.add_argument('--section', metavar='NAME', help=t('the section being written (introduction, results, …)'))
    p.add_argument('--all', action='store_true', help=t('every section'))
    p.add_argument('--section-only', action='store_true',
                   help=t('leave out what is read for every section: only the files for this section '
                          '(when moving on to another section)'))
    p.add_argument('--flags', action='store_true',
                   help=t('the lines a rule\'s Flag: matches, rule by rule (places to reread)'))
    p.add_argument('--kind', action='append', metavar='KIND',
                   help=t('only this kind of paragraph from the phrase bank (pack/file#heading); '
                          'with --line, read from the paragraph\'s <!-- para: … --> mark'))
    p.add_argument('--print', action='store_true', help=t('print the rules themselves, layered (for the AI)'))
    p.add_argument('--check', action='store_true',
                   help=t('check the packs: fields, regular expressions, each Flag against its Good and '
                          'Bad examples, Replaces'))
    p.add_argument('--pack-dir', action='append', metavar='DIR',
                   help=t('with --check: the packs in this folder, outside any project'))
    p.add_argument('--stats', action='store_true',
                   help=t('for each rule, how often octavo revise found it, and how often it was fixed '
                          'or judged fine'))
    p.add_argument('--harvest', metavar='REF',
                   help=t('the sentences revised since this git version, as material for new rules'))
    p.add_argument('--docx', metavar='FILE', help=t("with --harvest: also a coauthor's changes in this .docx"))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_writing)

    p = with_config(sub.add_parser('revise', help=t('the places to reread in a manuscript, '
                                                    'and what to hand the AI to revise it')))
    p.add_argument('document', help=t('the manuscript (document name)'))
    p.add_argument('--file', metavar='FILE', help=t('only this file (the manuscript or its appendix)'))
    p.add_argument('--section', metavar='NAME', help=t('only this section (introduction, results, …)'))
    p.add_argument('--lines', metavar='A-B', help=t('only the paragraphs in these lines (60-120)'))
    p.add_argument('--all', action='store_true',
                   help=t('also the findings judged fine, and every paragraph (not only those changed '
                          'since the last pass)'))
    p.add_argument('--print', action='store_true',
                   help=t('what to hand the AI: the rules to check, pass by pass, with the text'))
    p.add_argument('--pass', dest='pass_no', type=int, metavar='N', help=t('with --print: only pass N'))
    p.add_argument('--fine', nargs='+', metavar='KEY',
                   help=t('record these findings as needing no change (they stay hidden until '
                          'their sentence changes)'))
    p.add_argument('--verdict', nargs=3, metavar=('RULE', 'LINE', 'VERDICT'),
                   help=t("record the author's decision on a finding the AI raised: fixed or fine"))
    p.add_argument('--note', metavar='TEXT', help=t('with --verdict: what the finding was'))
    p.add_argument('--no-record', action='store_true', help=t('do not record this pass'))
    p.add_argument('--json', action='store_true',
                   help=t('machine-readable JSON (without --print, records no pass)'))
    p.set_defaults(func=cmd_revise)

    p = with_config(sub.add_parser('values',
                                   help=t('cross-check {{…}} in the text against assets/values/')))
    p.add_argument('--unused', action='store_true',
                   help=t('also list values the text does not use'))
    p.add_argument('--diff', nargs='?', const='', metavar='REF',
                   help=t('what changed since the analysis last ran; pass a git tag or commit to compare with that version'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_values)

    p = with_config(sub.add_parser('lint', help=t('find results typed into the manuscript')))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_lint)

    p = with_config(sub.add_parser('fmt', help=t('put the manuscripts one sentence to a line')))
    p.add_argument('names', nargs='*', help=t('document names (default: every manuscript)'))
    p.add_argument('--apply', action='store_true',
                   help=t('rewrite the files (without it, only the changes are shown)'))
    p.add_argument('--no-split', action='store_true',
                   help=t('only join lines broken mid-sentence; do not break a Japanese line '
                          'after each 。'))
    p.add_argument('--allow-dirty', action='store_true',
                   help=t('go ahead even with uncommitted changes'))
    p.set_defaults(func=cmd_fmt)

    p = with_config(sub.add_parser('lock', help=t('mark text as settled, and see whether it was changed since')))
    p.add_argument('document', nargs='?', help=t('the document name (default: every document)'))
    p.add_argument('--line', type=int, metavar='N', help=t('lock the paragraph on this line'))
    p.add_argument('--section', action='store_true', help=t('with --line: the whole section the line is in'))
    p.add_argument('--document', dest='whole', action='store_true',
                   help=t('the whole document, with its title, abstract and appendix'))
    p.add_argument('--file', metavar='FILE', help=t('the file the line is in (the manuscript or its appendix)'))
    p.add_argument('--accept', nargs='+', metavar='ID', help=t('keep these as they are now, and lock that'))
    p.add_argument('--restore', nargs='+', metavar='ID', help=t('put the locked text of these back'))
    p.add_argument('--unlock', nargs='+', metavar='ID', help=t('these may be changed again'))
    p.add_argument('--check', action='store_true', help=t('exit with 1 if any locked text was changed'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_lock)

    p = with_config(sub.add_parser('check', help=t('check everything before submitting')))
    p.add_argument('part', nargs='?', choices=['values', 'cites', 'lint'],
                   help=t('just one of the checks: values ({{…}} against the analysis), cites '
                          '(citation keys against the .bib) or lint (results typed into the text)'))
    p.add_argument('--unused', action='store_true',
                   help=t('values / cites: also list what the text does not use'))
    p.add_argument('--diff', nargs='?', const='', metavar='REF',
                   help=t('values: what changed since the analysis last ran, or since a git version'))
    p.add_argument('--list', action='store_true', help=t('cites: list the references you cite'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.add_argument('--strict', action='store_true',
                   help=t('treat warnings as failures too (for CI)'))
    p.add_argument('--verbose', '-v', action='store_true',
                   help=t('print every detail'))
    p.add_argument('--anonymous', action='store_true',
                   help=t('add the blind-review checks as well (self-citations and the like)'))
    p.set_defaults(func=cmd_check)

    p = with_config(sub.add_parser('bundle', help=t('repackage it for submission')))
    p.add_argument('document', nargs='?',
                   help=t('which paper to pack (you can leave this out if there is only one)'))
    p.add_argument('--to', '-t', help=t('format (default: typst)'))
    p.add_argument('--out', help=t('where to write it (default: submission-<name>.zip)'))
    p.add_argument('--dir', action='store_true', help=t('leave it as a folder instead of a zip'))
    p.add_argument('--anonymous', action='store_true',
                   help=t('for blind review (run octavo build --anonymous first)'))
    p.add_argument('--replication', action='store_true',
                   help=t('make the post-acceptance replication package (a different set of files)'))
    p.add_argument('--with-raw-data', action='store_true',
                   help=t('put data/raw in the --replication package too (check it may be shared)'))
    p.add_argument('--standalone', action='store_true',
                   help=t('in the --replication package, rewrite the .qmd files so they do not need the helpers'))
    p.add_argument('--lang', choices=['en', 'ja'],
                   help=t('the language of the --replication package (default: en). en lists the Japanese lines of the '
                          'analysis in translation files and applies what is translated; ja translates nothing'))
    p.add_argument('--verify', action='store_true',
                   help=t('with --replication: run the package itself in a temporary folder and compare the values '
                          'with the record'))
    p.set_defaults(func=cmd_bundle)

    p = sub.add_parser('review', help=t("read a coauthor's tracked changes out of a .docx"))
    p.add_argument('docx', help=t('the .docx that came back'))
    p.add_argument('--comments', action='store_true', help=t('comments only'))
    p.add_argument('--insertions', action='store_true', help=t('insertions only'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_review)

    p = with_config(sub.add_parser('data', help=t('data fingerprints')))
    p.add_argument('action', nargs='?', default='status',
                   choices=['status', 'hash', 'track', 'inputs'],
                   help=t('status=check against the record (default) / hash=write the record / track=let git take files under data/ (octavo data track data/raw/x.csv) / inputs=the declared inputs (other projects and folders)'))
    p.add_argument('files', nargs='*', help=t('track: the files to put in git / inputs: one name, to print its folder'))
    p.add_argument('--json', action='store_true', help=t('inputs: machine-readable JSON'))
    p.set_defaults(func=cmd_data)

    p = with_config(sub.add_parser('checkbib', help=t('cross-check citation keys against the .bib')))
    p.add_argument('--list', action='store_true', help=t('list the references you cite'))
    p.add_argument('--unused', action='store_true', help=t('also list entries you never cite'))
    p.add_argument('--json', action='store_true',
                   help=t('print one line of machine-readable JSON (for the VS Code extension and friends)'))
    p.set_defaults(func=cmd_checkbib)

    p = with_config(sub.add_parser('bib', help=t('talk to Zotero')))
    p.add_argument('action', choices=['pull', 'collections', 'clean', 'login', 'tidy', 'rekey'])
    p.add_argument('--collection', help=t('Zotero collection name (default: zotero_collection in the config, '
                                          'or the whole library)'))
    p.add_argument('--format', default='biblatex', choices=['biblatex', 'bibtex'])
    p.add_argument('--out', help=t('where to write it (default: bib_file from the config)'))
    p.add_argument('--json', action='store_true', help=t('machine-readable output (collections)'))
    p.add_argument('--source', choices=zoteromod.SOURCES, default='auto',
                   help=t('where to read Zotero: the Zotero running here (local), the web API (web), or local '
                          'if it answers, else web (auto)'))
    p.add_argument('--user-id', help=t('login: your Zotero user ID (zotero.org/settings/keys)'))
    p.add_argument('--api-key', help=t('login: the API key (better given on stdin)'))
    p.add_argument('--apply', action='store_true',
                   help=t('tidy: change Zotero as planned (needs zotero_write: True)'))
    p.add_argument('--keys', help=t('tidy: only these citation keys (comma-separated)'))
    p.add_argument('--library', action='store_true',
                   help=t('tidy: also look in the whole library for cited works (slow the first time)'))
    p.add_argument('record', nargs='?', metavar='FILE',
                   help=t("rekey: the record of renamed keys (Priorwork's zotero-keys.json)"))
    p.add_argument('--dry-run', action='store_true', help=t('rekey: count only, write nothing'))
    p.add_argument('--bib', action='store_true', help=t('rekey: also rename the entries in the .bib'))
    p.set_defaults(func=cmd_bib)

    p = with_config(sub.add_parser('csl', help=t("the journal's style (CSL)")))
    p.add_argument('action', choices=['get', 'list', 'which'])
    p.add_argument('name', nargs='?', help=t('a style ID or an alias'))
    p.set_defaults(func=cmd_csl)

    p = sub.add_parser('doctor', help=t('diagnose the environment'))
    p.add_argument('--verbose', '-v', action='store_true')
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_doctor)

    p = sub.add_parser('setup', help=t('install the tools (Typst, quarto, R, uv, fonts; pandoc only if needed)'))
    p.add_argument('--with-pandoc', action='store_true', help=t('pandoc too (for Word and LaTeX)'))
    p.add_argument('--with-tex', action='store_true', help=t('TeX Live too (several GB)'))
    p.add_argument('--no-quarto', action='store_true', help=t('leave out quarto'))
    p.add_argument('--no-r', action='store_true', help=t('leave out R'))
    p.add_argument('--check', action='store_true', help=t('only show what would be installed'))
    p.add_argument('--r-editor', action='store_true',
                   help=t('only install the R packages used outside a project (knitr and rmarkdown for '
                          'Quarto, languageserver for VS Code\'s R extension) into your own R library'))
    p.set_defaults(func=cmd_setup)

    p = sub.add_parser('tool-get', help=t('put pandoc, uv, quarto or octavo itself (octavo-kit) in ~/.local/bin, or fetch the '
                                          'fonts ahead (all, or those of one language), without administrator rights'))
    p.add_argument('tool', choices=['pandoc', 'uv', 'quarto', 'octavo-kit', 'fonts', 'fonts-ja', 'fonts-en'])
    p.set_defaults(func=cmd_tool_get)

    p = with_config(sub.add_parser(
        'migrate', help=t('bring an older project up to date: its CLAUDE.md rules into '
                          'AGENTS.md, or with --docs its manuscripts into docs/')))
    p.add_argument('--docs', action='store_true',
                   help=t('move the manuscripts from papers/, slides/ and lectures/ into '
                          'docs/<name>/<name>.md'))
    p.add_argument('--dry-run', action='store_true', help=t('say what would change, and change nothing'))
    p.add_argument('--syntax', action='store_true',
                   help=t('rewrite the older notation in the manuscripts (::: {.session}, '
                          '::: {.slide}, .handout-only) into the current one, checking that '
                          'every output stays the same'))
    p.add_argument('--rules', action='store_true',
                   help=t("replace Octavo's sections of AGENTS.md with the current ones"))
    p.add_argument('--helper', action='store_true',
                   help=t('replace analysis/octavo.R and octavo_helper.py with the current version, '
                          'unless you have edited them'))
    p.add_argument('--toml', action='store_true',
                   help=t('turn the old settings file octavo.config.py into octavo.toml'))
    p.add_argument('--allow-dirty', action='store_true',
                   help=t('go ahead even with uncommitted changes'))
    p.add_argument('--json', action='store_true',
                   help=t('list what could be brought up to date, as JSON, and change nothing'))
    p.set_defaults(func=cmd_migrate)

    p = with_config(sub.add_parser('env', help=t("set up this project's R and Python packages "
                                                  "for the analysis (.venv and renv)")))
    p.set_defaults(func=cmd_env)

    p = sub.add_parser('init', help=t('write a project skeleton (add manuscripts with octavo new)'))
    p.add_argument('dir')
    p.add_argument('--lang', default='ja', choices=['ja', 'en'])
    p.add_argument('--with', dest='with_parts', metavar='PARTS',
                   help=t('what to start with, comma-separated: analysis, paper, slides, '
                          'lecture (name one as paper=NAME)'))
    p.add_argument('--all', action='store_true',
                   help=t('start with all four: an analysis, a paper, slides and lecture notes'))
    p.add_argument('--example', action='store_true',
                   help=t('make them examples (alone: an analysis of made-up data and an '
                          'example paper)'))
    p.add_argument('--engine', choices=scaffold.ENGINES, default='r',
                   help=t('the analysis part: the language of the .qmd — r (default) or python (brings octavo_helper.py and what Quarto needs to run Python)'))
    p.add_argument('--env', action='store_true',
                   help=t('with an analysis: set up its environment (octavo env) right after'))
    p.add_argument('--force', action='store_true', help=t('overwrite files that are already there'))
    p.set_defaults(func=cmd_init)

    p = with_config(sub.add_parser('new', help=t('add a manuscript, an analysis, a figure or a table')))
    p.add_argument('kind', choices=[*scaffold.KINDS, 'analysis', 'figure', 'table'],
                   help=t('paper=a paper / slides=talk slides / lecture=lecture notes (an A4 handout + a deck per session) / analysis=a .qmd / figure=a figure drawn in Typst (figures/<name>.typ) / table=a table made by hand (tables/<name>.csv)'))
    p.add_argument('name', help=t('the document name (it becomes the file or folder name)'))
    p.add_argument('--example', action='store_true',
                   help=t('write an example rather than the bare frame'))
    p.add_argument('--appendix', action='store_true',
                   help=t('paper: add appendix.md as well (also to an existing paper)'))
    p.add_argument('--tex', action='store_true',
                   help=t('paper: add main.tex as well, for LaTeX (also to an existing paper)'))
    p.add_argument('--lang', choices=('ja', 'en'), default=None,
                   help=t("the language this document is written in (default: the manuscript's own lang, else the project's); it picks the template, and a different one is written to the manuscript's front matter"))
    p.add_argument('--engine', choices=scaffold.ENGINES, default='r',
                   help=t('analysis: the language of the .qmd — r (default) or python (brings octavo_helper.py and what Quarto needs to run Python)'))
    p.add_argument('--env', action='store_true',
                   help=t('analysis: set up the analysis environment (octavo env) right after'))
    p.add_argument('--json', action='store_true', help=t('print one line of machine-readable JSON (for the VS Code extension and friends)'))
    p.add_argument('--force', action='store_true', help=t('overwrite files that are already there'))
    p.set_defaults(func=cmd_new)

    p = sub.add_parser('reference-docx', help=t('write a Word reference .docx'))
    p.add_argument('out', nargs='?', default='reference.docx')
    p.set_defaults(func=cmd_reference_docx)

    p = with_config(sub.add_parser('outline', help=t('show the heading structure')))
    p.add_argument('documents', nargs='*')
    p.add_argument('--paragraphs', action='store_true',
                   help=t('each paragraph: its kind, the claim in its <!-- para: … --> mark and its first sentence'))
    p.add_argument('--contains', action='store_true',
                   help=t('with --paragraphs: under each paragraph, the Contains: line of its kind '
                          '(to check the paragraph against; nothing is compared for you)'))
    p.add_argument('--lines', metavar='A-B',
                   help=t('with --paragraphs: only the paragraphs in these lines (60-120)'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_outline)

    p = sub.add_parser('selftest',
                       help=t('build a small manuscript for real and show how the citations come out'))
    p.add_argument('--to', '-t', help=t('formats (default: everything that works)'))
    p.add_argument('--csl', default='chicago-author-date', help=t('the style to try'))
    p.add_argument('--keep', action='store_true', help=t('keep what it built'))
    p.add_argument('--offline', action='store_true')
    p.set_defaults(func=cmd_selftest)

    p = with_config(sub.add_parser(
        'release', help=t('tag this version and put its PDF on a GitHub Release')))
    p.add_argument('document', help=t('the document name'))
    p.add_argument('label', help=t('what this version is, e.g. v1-submitted '
                                   '(the tag becomes <document>-<label>)'))
    p.add_argument('--to', '-t', help=t('formats (default: the document\'s targets)'))
    p.add_argument('--anonymous', action='store_true',
                   help=t('build for blind review (hide anything identifying)'))
    p.add_argument('--offline', action='store_true', help=t('do not go and fetch a CSL'))
    p.add_argument('--dry-run', action='store_true',
                   help=t('check and build, but tag, push and upload nothing'))
    p.set_defaults(func=cmd_release)

    p = with_config(sub.add_parser(
        'template', help=t('list, copy or compare the templates you can override')))
    p.add_argument('action', choices=['list', 'copy', 'diff'])
    p.add_argument('name', nargs='?', help=t('the template, e.g. slides/typst-slides.typ'))
    p.add_argument('--user', action='store_true',
                   help=t('copy it for all your projects (~/.config/octavo/templates)'))
    p.add_argument('--force', action='store_true', help=t('overwrite files that are already there'))
    p.add_argument('--json', action='store_true', help=t('machine-readable JSON'))
    p.set_defaults(func=cmd_template)

    p = sub.add_parser('docs', help=t('the reference for AI assistants, section by section'))
    p.add_argument('topic', nargs='*', help=t('a section number (3.2) or words from its heading'))
    p.add_argument('--search', metavar='WORD', help=t('every section that mentions WORD'))
    p.add_argument('--all', action='store_true', help=t('the whole reference'))
    p.add_argument('--lang', choices=('ja', 'en'), help=t('the language (default: the display language)'))
    p.set_defaults(func=cmd_docs)

    p = sub.add_parser('targets', help=t('list the output formats'))
    p.set_defaults(func=cmd_targets)
    return ap


def argument_tables() -> dict:
    """The commands and their arguments as the Rust octavo reads and explains them
    (`rust/src/args.json`; a test keeps the file equal to this). Texts are [English, Japanese]."""
    def describe(lang: str) -> dict:
        keep = os.environ.get('OCTAVO_LANG')
        os.environ['OCTAVO_LANG'] = lang
        try:
            ap = make_parser()
        finally:
            if keep is None:
                del os.environ['OCTAVO_LANG']
            else:
                os.environ['OCTAVO_LANG'] = keep

        def arguments(parser) -> list:
            fmt = parser._get_formatter()
            return [{'options': a.option_strings, 'dest': a.dest, 'nargs': a.nargs, 'metavar': a.metavar,
                     'choices': None if a.choices is None else list(a.choices),
                     'help': fmt._expand_help(a) if a.help else None, 'required': a.required and a.nargs != '*',   # Python 3.11 はこれも要ると言う
                    
                     'int': a.type is int, 'append': isinstance(a, argparse._AppendAction)}
                    for a in parser._actions]
        sub = next(a for a in ap._actions if isinstance(a, argparse._SubParsersAction))
        return {'description': ap.description, 'arguments': arguments(ap),
                'commands': [{'name': c.dest, 'help': c.help, 'arguments': arguments(sub.choices[c.dest])}
                             for c in sub._choices_actions]}

    def both(en, ja, text=False):
        if isinstance(en, dict):
            return {k: both(en[k], ja[k], k in ('help', 'description')) for k in en}
        if text:
            return None if en is None else [en, ja]
        if isinstance(en, list):
            return [both(a, b) for a, b in zip(en, ja, strict=True)]
        return en
    return both(describe('en'), describe('ja'))


def main(argv=None) -> int:
    if os.name == 'nt':
        # Windows では、パイプ（VS Code の拡張機能が読む）への出力が既定で
        # CP932 などになり、日本語が化けたり └ のような字で止まったりする。
        for stream in (sys.stdout, sys.stderr):
            try:
                stream.reconfigure(encoding='utf-8', errors='replace')
            except (AttributeError, ValueError):
                pass
    args = make_parser().parse_args(argv)
    args.argv = list(sys.argv[1:] if argv is None else argv)
    # fonts the Rust octavo fetched: a `typst` command run from here sees them too
    fontfetch.export()
    try:
        return args.func(args) or 0
    except KeyboardInterrupt:
        return 130


if __name__ == '__main__':
    sys.exit(main())
