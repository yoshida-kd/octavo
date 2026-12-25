# -*- coding: utf-8 -*-
"""`octavo check` — 投稿の前に、まとめて1回で見る。

    octavo check
    octavo check --strict     注意も失敗として扱う
    octavo check --anonymous  匿名審査で出すときの検査も足す

散らばっている検査（`octavo checkbib` / `octavo values` / `octavo analysis` /
`octavo lint`）と、どこにもなかった検査（図と表のファイルが実在するか）を
1コマンドにまとめる。**判定そのものはここには書かない** — それぞれの
モジュールの `collect()` を呼ぶだけなので、単体のコマンドと食い違わない。

致命的（そのまま組むと壊れる・間違う）と、注意（人が判断する）を分ける。
既定では致命的があるときだけ 非0 で終わる。CI に置くなら `--strict`。
"""
from __future__ import annotations

import re
from dataclasses import dataclass, field
from pathlib import Path

from . import analysis as anamod
from . import backends as be
from . import crossref as xref
from . import check as checkmod
from . import dataset
from . import diagrams
from . import handtables
from . import lint as lintmod
from . import md as mdlib
from . import paragraphs as paramod
from . import scaffold
from . import values as valmod
from .i18n import t

def marks() -> tuple:
    """[ ok ] / [ note ] / [fatal] の印。幅を揃えた文字列で持つ
    （全角は f-string の桁揃えで合わないため）。"""
    return (t('  ok  '), t(' note '), t('fatal '))


@dataclass
class Item:
    ok: bool
    fatal: bool                 # 落ちたときに致命的か
    label: str
    detail: str = ''
    lines: list = field(default_factory=list)     # 内訳（数行だけ出す）
    hint: str = ''
    aside: bool = False         # 誤りではない知らせ（印は注意と同じ。数えず、--strict でも止めない）


# ---------------------------------------------------------------- 図・表の実在

def figure_problems(cfg) -> list:
    """本文が貼っている図で、実ファイルがないものを返す。

    figures/ の中の図は、出力形式ごとに拡張子が違う（LaTeX は .pdf、Word は .png）
    ので、**その文書が出す形式の分だけ**見る。それ以外の図は書いたとおりのパス。
    """
    fig_dir = Path(cfg['figure_dir']).resolve()
    need: dict = {}
    for name, src, _ in cfg.sources():
        doc = cfg.documents[name]
        exts = {be.get(x).figure_ext(cfg) for x in doc.targets}
        text = mdlib.read(src)
        for _, line in xref._lines_outside_code(text):
            m = xref.IMAGE.match(line.strip())
            if not m or '://' in m.group('path'):
                continue
            p = (Path(src).parent / m.group('path').strip('<>')).resolve()
            if p.parent == fig_dir:
                need.setdefault(p.with_suffix(''), set()).update(exts)
            else:
                need.setdefault(p, {''})
    missing = []
    for stem in sorted(need):
        for ext in sorted(need[stem]):
            p = Path(str(stem) + ext) if ext else stem
            if not p.exists():
                missing.append(p)
    return missing


def placeholder_figures(cfg) -> list:
    """`octavo init` が置いた仮の図・表（枠と×の図、中身のない表）のままのものを返す。"""
    out = []
    for key in ('figure_dir', 'table_dir'):
        d = Path(cfg[key])
        if d.is_dir():
            out += [cfg.rel(p) for p in sorted(d.iterdir())
                    if p.is_file() and scaffold.is_placeholder(p)]
    return out


def table_problems(cfg) -> list:
    """分析か手で作る表から書かれるはずの表（本文の `: 表題 {#tbl-名前}`）で、実ファイルがないもの。

    形式ごとに読むファイルが違う（Typst は .typ、LaTeX は .tex、Word は .md）ので、
    その文書が出す形式の分だけ見る。
    """
    missing = []
    for name, _, stem in xref.external_tables(cfg):
        for ext in sorted({be.get(x).table_ext for x in cfg.documents[name].targets}):
            p = Path(cfg['table_dir']) / f'{stem}{ext}'
            if p not in missing and not p.exists():
                missing.append(p)
    return missing


LIMIT_KEYS = ('word_limit', 'char_limit', 'abstract_word_limit', 'abstract_char_limit')


def length_problems(cfg) -> list:
    """投稿規定の分量を超えていないか。(名前, いま, 上限, 単位) を返す。

    `[分量]` は build のたびに出ていたが、**規定と突き合わせてはいなかった**。
    語数超過は投稿できないという意味で致命的なので、ここで見る。
    数えるのは `{{…}}` を差し込んだあとの本文（`build` の数え方と同じ）。
    """
    out = []
    vals, _ = valmod.load(cfg)
    for name, src, is_appendix in cfg.sources():
        if is_appendix:
            continue                      # 付録に規定があることは稀
        doc = cfg.documents[name]
        # 上限は投稿先ごと。原稿の冒頭に書いてあればそれ、なければプロジェクトの設定。
        # プロジェクトの設定の上限は論文（自分の体裁で組む文書）にだけ当てる。講義ノートや
        # スライドまで投稿先の上限で咎めないため。原稿の冒頭に書いた上限はどの文書にも効く
        lim = cfg.for_document(doc)
        if doc.profile != 'paper' and not lim.doc_explicit & set(LIMIT_KEYS):
            continue
        raw = mdlib.drop_math_macros(valmod.substitute(mdlib.read(src), vals, cfg))
        abstract, body = mdlib.split_abstract(mdlib.drop_references(raw))
        if not doc.derived:
            body = mdlib.strip_title_block(body)
        pairs = (
            (t('body word count'), mdlib.word_count(body)[0], lim['word_limit'],
             t(' words')),
            (t('body character count'), mdlib.char_count(body), lim['char_limit'],
             t(' characters')),
            (t('abstract word count'), mdlib.word_count(abstract)[0] if abstract else 0,
             lim['abstract_word_limit'], t(' words')),
            (t('abstract character count'), mdlib.char_count(abstract) if abstract else 0,
             lim['abstract_char_limit'], t(' characters')),
        )
        own = lim.doc_explicit if doc.profile != 'paper' else set(LIMIT_KEYS)
        for (label, got, limit, unit), key in zip(pairs, LIMIT_KEYS):
            if limit and key in own:
                out.append((t('{doc}: {what}', doc=name, what=label), got, int(limit), unit))
    return out


# ---------------------------------------------------------------- 本体


def collect(cfg, anonymous: bool = False) -> list:
    items: list = []

    # -- 原稿 ---------------------------------------------------------------
    srcs = cfg.sources()
    if srcs or not anamod.units(cfg):
        items.append(Item(
            ok=bool(srcs), fatal=True, label=t('manuscript'),
            detail=', '.join(cfg.rel(p) for _, p, _ in srcs) or t('none found'),
            hint=t('add one with octavo new paper|slides|lecture <name>, or check '
                   'documents in octavo.toml')))
    else:
        # .qmd だけで使うプロジェクト（レポート・課題）。原稿がないのは問題ではない
        items.append(Item(
            ok=True, fatal=False, label=t('manuscript'),
            detail=t('none — the .qmd files are the work (each one\'s output is beside it)')))

    # 前からの置き場所（papers/・slides/・lectures/）の原稿。そのままでも組めるので
    # 問題にはしないが、docs/ へ移せることと、その命令を知らせる
    older = [d for d in cfg.documents.values() if not d.derived and d.exists()]
    if older:
        items.append(Item(
            ok=True, fatal=False, label=t('where manuscripts live'),
            detail=t('{n} {n|manuscript is|manuscripts are} in the older places ({files}); '
                     'octavo migrate --docs moves them into docs/<name>/',
                     n=len(older), files=', '.join(cfg.rel(d.src) for d in older[:3])
                     + (', …' if len(older) > 3 else ''))))
    # -- 文章のルール（パックがあるときだけ）。名前の誤りは黙って効かなくなるので知らせる
    from . import writing as writingmod
    wr = writingmod.collect(Path(cfg.root))
    if wr['packs']:
        warns = list(wr['warnings'])
        reread = []
        for d in cfg.documents.values():
            if d.exists():
                try:
                    warns += [f'{d.name}: {w}' for w in writingmod.select(cfg, d)['warnings']
                              if w not in wr['warnings']]
                    fl = writingmod.flag_report(cfg, d)
                    warns += [w for w in fl['warnings'] if w not in warns]
                    if fl['count']:
                        reread.append((d.name, fl['count']))
                except SystemExit as e:
                    warns.append(f'{d.name}: {e.code}')
        bad = [x for x in writingmod.check_packs(writingmod.packs(Path(cfg.root))) if x['level'] == 'problem']
        if bad:
            warns.append(t('{n} {n|problem|problems} in the packs (octavo writing --check)', n=len(bad)))
        items.append(Item(
            ok=not warns, fatal=False, label=t('writing rules'),
            detail='; '.join(warns) if warns else t(
                '{n} {n|pack|packs} can be read: {names}', n=len(wr['packs']),
                names=', '.join(p['name'] for p in wr['packs']))))
        # ルールの Flag に当たった行は「読み直す所」で、誤りではない（正しい使い方にも当たる）。
        # 件数だけを知らせ、--strict でも止めない。一覧は octavo writing --flags
        if reread:
            items.append(Item(
                ok=True, fatal=False, label=t('places to reread'),
                detail='; '.join(t('{doc}: {n} {n|line matches|lines match} a Flag of the writing rules '
                                   '(octavo revise {doc})', doc=name, n=n)
                                 for name, n in reread)))
        # ルールが読めることと、原稿をルールに照らしたことは別。照らした記録（octavo revise）がなければ言う
        from . import revise as revmod
        behind = []
        for d in cfg.documents.values():
            st = revmod.status(cfg, d) if d.exists() else None
            if st and st['at'] is None:
                behind.append(t('{doc}: never (octavo revise {doc})', doc=d.name))
            elif st and st['changed']:
                behind.append(t('{doc}: {n} of {of} {of|paragraph|paragraphs} written or changed since {at} '
                                '(octavo revise {doc})', doc=d.name, n=st['changed'], of=st['of'],
                                at=st['at'].replace('T', ' ')[:16]))
        if behind:
            items.append(Item(ok=True, fatal=False, aside=True, label=t('checked against the rules'),
                              detail='; '.join(behind)))
    # -- 分析 ---------------------------------------------------------------
    # 分析のないプロジェクト（スライドだけ、など）には分析の行を出さない
    rows = anamod.status(cfg) if cfg['analysis'] else []
    has_analysis = bool(rows) or bool(valmod.files(cfg))
    if has_analysis:
        stale = [u for u, exists, old in rows if not exists or old]
        items.append(Item(
            ok=not stale, fatal=False, label=t('analysis freshness'),
            detail=t('{stale} of {n} {stale|is|are} stale', stale=len(stale), n=len(rows)) if stale
                   else t('{n|the one is|all # are} up to date', n=len(rows)),
            lines=[anamod.key(cfg, u) for u in stale],
            hint='octavo analysis run'))

        gone = anamod.unmatched(cfg)
        if gone or any(u.deps for u, _, _ in rows):
            items.append(Item(
                ok=not gone, fatal=False, label=t('analysis inputs'),
                detail=t('{n} of the deps {n|matches|match} no file', n=len(gone)) if gone
                       else t('every one of the deps matches a file'),
                lines=[f'{k}: {anamod.unmatched_note(d, why)}' for k, d, why in gone],
                hint=t('check the spelling, or run the analysis that makes the file')))

        orphans = anamod.orphan_results(cfg)
        items.append(Item(
            ok=not orphans, fatal=False, label=t('value files'),
            detail=t('{n} with no matching .qmd', n=len(orphans)) if orphans
                   else t('every one matches a .qmd'),
            lines=[p.name for p in orphans],
            hint=t('if you deleted or renamed a .qmd, delete its .json too')))

    # -- 値 -----------------------------------------------------------------
    vals, warn = valmod.load(cfg)
    refs: dict = {}
    for name, src, is_appendix in srcs:
        label = f'{name}(' + t('appendix') + ')' if is_appendix else name
        for k in valmod.referenced(mdlib.read(src)):
            refs.setdefault(k, []).append(label)
    missing_vals = sorted(k for k in refs if k not in vals)
    items.append(Item(
        ok=not missing_vals and not warn, fatal=bool(missing_vals),
        label=t('{{…}} in the text'),
        detail=t('{n} unresolved', n=len(missing_vals)) if missing_vals
               else t('{n|the one resolves|all # resolve}', n=len(refs)),
        lines=['{{' + k + '}}  ' + '、'.join(refs[k]) for k in missing_vals] + warn,
        hint=t('octavo analysis run, or check the spelling of the name')))

    # -- 書誌 ---------------------------------------------------------------
    r = checkmod.collect(cfg)
    if has_analysis:
        ph = valmod.placeholder_files(cfg)
        items.append(Item(
            ok=not ph, fatal=True, label=t('placeholder values'),
            detail=(t('the analysis has never run: {files} {n|is|are} the starter '
                      'values octavo wrote', files=', '.join(ph), n=len(ph))
                    if ph else t('these are real values') if valmod.files(cfg)
                    else t('no values yet (the analysis writes them)')),
            lines=ph,
            hint=t('run the analysis with octavo analysis run — as it is, the '
                   'numbers that get typeset are fake')))

    items.append(Item(
        ok=not r.missing, fatal=True, label=t('citation keys'),
        detail=t('{n} {n|key is|keys are} not in the .bib', n=len(r.missing)) if r.missing
               else t('{n|the one is|all # are} in the .bib', n=len(r.cited)),
        lines=r.missing, hint='octavo checkbib / octavo bib pull'))
    items.append(Item(
        ok=not r.problems and not r.duplicates, fatal=False, label=t('bib contents'),
        detail=(t('{n} to look at', n=len(r.problems))
                + (t(' / {n} duplicate {n|pair|pairs}', n=len(r.duplicates))
                   if r.duplicates else ''))
               if (r.problems or r.duplicates) else t('nothing wrong'),
        lines=[f"{p['key']}: {p['issue']}" for p in r.problems],
        hint=t('octavo checkbib (what you decide not to fix goes in bib_accepted)')))

    # -- 図・表 -------------------------------------------------------------
    figs = figure_problems(cfg)
    items.append(Item(
        ok=not figs, fatal=True, label=t('figure files'),
        detail=t('{n} missing', n=len(figs)) if figs
               else t('every figure the text uses is there'),
        lines=[str(p) for p in figs],
        hint=t('octavo analysis run (or octavo build, for a figure drawn in Typst)')))
    drawn = diagrams.sources(cfg)
    if drawn:
        old_figs = diagrams.stale(cfg)
        items.append(Item(
            ok=not old_figs, fatal=False, label=t('figures drawn in Typst'),
            detail=t('{n} not drawn since {n|its .typ|their .typ} changed', n=len(old_figs))
                   if old_figs else t('{n|the one is|all # are} up to date', n=len(drawn)),
            lines=[cfg.rel(p) for p in old_figs],
            hint=t('octavo build draws them')))
    tbls = table_problems(cfg)
    items.append(Item(
        ok=not tbls, fatal=True, label=t('table files'),
        detail=t('{n} missing', n=len(tbls)) if tbls
               else t('every table the text uses is there'),
        lines=[str(p) for p in tbls],
        hint=t('octavo analysis run (or octavo build, for a table made by hand)')))
    made = handtables.sources(cfg)
    if made:
        clash = handtables.conflicts(cfg)
        old_tbls = handtables.stale(cfg)
        items.append(Item(
            ok=not clash and not old_tbls, fatal=bool(clash),
            label=t('tables made by hand'),
            detail=t('{n} also made by the analysis', n=len(clash)) if clash
                   else t('{n} not made since {n|its .csv|their .csv} changed', n=len(old_tbls))
                   if old_tbls else t('{n|the one is|all # are} up to date', n=len(made)),
            lines=[cfg.rel(p) for p in (clash or old_tbls)],
            hint=t('rename the .csv or the ov_table() name') if clash
                 else t('octavo build makes them')))

    # -- 相互参照 -----------------------------------------------------------
    xr = xref.collect(cfg)
    bad = xr['missing'] + xr['duplicate']
    items.append(Item(
        ok=not bad, fatal=True, label=t('cross-references'),
        detail=(t('{n} {n|reference points|references point} at no label',
                  n=len(xr['missing']))
                + (' / ' + t('{n} {n|label is|labels are} used twice', n=len(xr['duplicate']))
                   if xr['duplicate'] else '')) if bad
               else t('every @fig- / @tbl- / @eq- / @sec- has its label'),
        lines=[f'{at}  {what}' for at, what in bad],
        hint=t('write the label on the figure, table, equation or heading: {example}',
               example='{#fig-name}')))
    items.append(Item(
        ok=not xr['unused'], fatal=False, label=t('unused labels'),
        detail=(t('{n} {n|figure, table or equation is|figures, tables or equations are} '
                  'never referred to', n=len(xr['unused']))
                if xr['unused'] else t('every labelled figure, table and equation is referred to')),
        lines=[f'{at}  {what}' for at, what in xr['unused']],
        hint=t('refer to it with @label, or drop the label')))

    # -- 手入力の数値 -------------------------------------------------------
    found = lintmod.collect(cfg)
    phf = placeholder_figures(cfg)
    items.append(Item(
        ok=not phf, fatal=False, label=t('placeholder figures and tables'),
        detail=(t('{n} {n|is still a placeholder|are still the placeholders} octavo wrote', n=len(phf))
                if phf else t('no placeholders left')),
        lines=phf,
        hint=t('octavo analysis run (ov_figure() / ov_table() in the .qmd rewrite them)')))

    left = lintmod.leftovers(cfg)
    items.append(Item(
        ok=not left, fatal=False, label=t('template leftovers'),
        detail=(t('{n} octavo:example {n|mark|marks}', n=len(left))
                if left else t('no marks left')),
        lines=[f'{lo.file}:{lo.line}  {lo.excerpt}' for lo in left],
        hint=t('replace them with your own content, comment mark and all')))

    # -- 著者への問い（AI が数字や根拠を待って残した <!-- ask: … -->） ------------
    asked = []
    for _name, src, _app in cfg.sources():
        asked += [f"{cfg.rel(src)}:{a['line']}  {a['text']}"
                  for a in paramod.asks(mdlib.read(src))]
    if asked:
        items.append(Item(
            ok=False, fatal=False, label=t('questions for the author'),
            detail=t('{n} <!-- ask: --> {n|comment|comments} left', n=len(asked)),
            lines=asked,
            hint=t('answer each one (write the sentence, or tell the assistant), then delete the comment')))

    divs = lintmod.div_issues(cfg)
    items.append(Item(
        ok=not divs, fatal=False, label=t('::: blocks'),
        detail=(t('{n} {n|is|are} not read as meant', n=len(divs)) if divs
                else t('every ::: block is read as a block')),
        lines=[f'{d.file}:{d.line}  {d.excerpt}  [{lintmod.div_issue_text(d)}]' for d in divs],
        hint=t('octavo lint')))

    items.append(Item(
        ok=not found, fatal=False, label=t('hand-typed numbers'),
        detail=t('{n} found', n=len(found)) if found else t('none found'),
        lines=[f'{f.file}:{f.line}  {f.text}  [{f.label()}]' for f in found],
        hint=t('octavo lint (what is not a result: [40%]{.no-lint} in the text, or lint_accepted)')))

    # -- 分量（投稿規定）-----------------------------------------------------
    lengths = length_problems(cfg)
    over = [(lab, got, lim, u) for lab, got, lim, u in lengths if got > lim]
    if lengths:
        items.append(Item(
            ok=not over, fatal=bool(over), label=t('length'),
            detail=(t('{n} {n|is|are} over the limit', n=len(over)) if over
                    else t('within the limits')),
            lines=[t('{label}: {got}{unit} (limit {limit}{unit}, over by {excess}{unit})',
                     label=lab, got=f'{got:,}', limit=f'{lim:,}',
                     excess=f'{got - lim:,}', unit=u)
                   for lab, got, lim, u in over]
            or [f'{lab}: {got:,}{u} / {lim:,}{u}' for lab, got, lim, u in lengths],
            hint=t('cut it down, or check the journal rules')))

    # -- データのハッシュ値 -------------------------------------------------------
    if dataset.data_dir(cfg).is_dir():
        recorded_at, recorded = dataset.read(cfg)
        has_record = dataset.recorded_anything(cfg)
        # 大きさと更新時刻が前に読んだときと同じファイルは読み直さない（数 GB を毎回読まない）
        drift = dataset.compare(cfg, fast=True)
        items.append(Item(
            ok=has_record and not drift, fatal=False, label=t('data fingerprints'),
            detail=(t('nothing recorded ({n} {n|file|files} under data/)',
                      n=len(dataset.scan(cfg, fast=True)))
                    if not has_record else
                    (t('{n} {n|differs|differ} from the record', n=len(drift)) if drift
                     else t('matches the record from {when} ({n} {n|file|files})',
                            when=recorded_at, n=len(recorded)))),
            lines=[f'[{d.label()}] {d.path}' for d in drift],
            hint=t('octavo data hash to record / status to check')))

    # -- 匿名審査（--anonymous のときだけ）----------------------------------
    if anonymous:
        mine = checkmod.self_citations(cfg)
        items.append(Item(
            ok=not mine, fatal=False, label=t('self-citations'),
            detail=t('{n} {n|candidate|candidates}', n=len(mine)) if mine else t('none found'),
            lines=mine,
            hint=t('for blind review, decide whether to mask them as Author (year) '
                   '— it depends on the journal')))

    # -- 言語違いの原稿 -----------------------------------------------------
    # 訳の途中はよくあるので注意にとどめる（片方にしかない節、参照・引用・値の食い違い、合わせた後の変更）
    from . import translation as trmod
    if trmod.pairs(cfg):
        found = trmod.collect(cfg)
        items.append(Item(
            ok=not found, fatal=False, label=t('other languages'),
            detail=t('{n} {n|point|points}', n=len(found)) if found
            else t('every section matches ({names})', names=', '.join(o.name for _, o in trmod.pairs(cfg))),
            lines=[f'{doc}: {line}' for doc, line in found],
            hint=t('octavo translation <document> shows them section by section')))

    # -- 確定した文章のロック（octavo lock。Rust の octavo だけが見る）------------------
    if any(mdlib.LOCK_LINE.match(ln) for _, p, _ in cfg.sources() for ln in mdlib.read(p).split('\n')) \
            or any((p.parent / 'locks.json').is_file() for _, p, _ in cfg.sources()):
        from . import prepare
        item = prepare.locks_item(cfg)
        if item:
            items.append(Item(ok=not item['lines'], fatal=False, **item))

    # -- 再現性 -------------------------------------------------------------
    # 値を書かない .qmd（レポート）だけなら、記録が残らないのは当然なので出さない
    if has_analysis and valmod.files(cfg):
        sess = valmod.session_info(cfg)
        items.append(Item(
            ok=bool(sess), fatal=False, label=t('environment record'),
            detail=(', '.join(f'{k}: {v.get("engine", "?")} {v.get("version", "")}'
                              for k, v in sess.items())
                    if sess else t('no _session in the value files')),
            hint=t('running the analysis once records it (for the replication '
                   'package)')))

    return items


# ---------------------------------------------------------------- 表示

# 内訳の行のうち「ファイル[:行]  内容」の形のもの（拡張機能が「問題」欄に置く）
_PLACE = re.compile(r'^(\S+?)(?::(\d+))?(?:\s{2,}(.*))?$')


def places(cfg, lines: list) -> list:
    """内訳の行から、プロジェクトにあるファイルを指すものだけを {path, line, text} にして返す。"""
    out = []
    for line in lines:
        m = _PLACE.match(line)
        if not m or not (Path(cfg.root) / m.group(1)).is_file():
            continue
        out.append({'path': m.group(1), 'line': int(m.group(2)) if m.group(2) else None,
                    'text': m.group(3) or ''})
    return out


def report(items: list, verbose: bool = False) -> tuple:
    """端末に出す文（最後の一行まで）と、致命的・注意の数。"""
    bad_fatal = [i for i in items if not i.ok and i.fatal]
    bad_warn = [i for i in items if not i.ok and not i.fatal]
    OK, WARN, NG = marks()
    width = max((len(i.label) for i in items), default=14)
    out = []
    for i in items:
        mark = (WARN if i.aside else OK) if i.ok else (NG if i.fatal else WARN)
        out.append(f'[{mark}] {i.label.ljust(width)}  {i.detail}')
        show = i.lines if (verbose or i.fatal) else i.lines[:3]
        for line in show:
            out.append(f'           {line}')
        if len(i.lines) > len(show):
            out.append('           ' + t('…and {n} more (--verbose for all of them)',
                                         n=len(i.lines) - len(show)))
        if not i.ok and i.hint:
            out.append(f'           -> {i.hint}')
    out.append('')
    if bad_fatal:
        out.append(t('{n} fatal. Typesetting this would be wrong', n=len(bad_fatal)))
    elif bad_warn:
        out.append(t('nothing fatal ({n} to look at)', n=len(bad_warn)))
    else:
        out.append(t('All clear. Ready to submit'))
    return out, len(bad_fatal), len(bad_warn)


def run(cfg, strict: bool = False, verbose: bool = False,
        anonymous: bool = False, as_json: bool = False) -> int:
    items = collect(cfg, anonymous=anonymous)
    lines, n_fatal, n_warn = report(items, verbose)
    failed = bool(n_fatal or (strict and n_warn))
    if as_json:
        import json
        print(json.dumps({
            'ok': not failed, 'fatal': n_fatal, 'warnings': n_warn, 'summary': lines[-1],
            'text': '\n'.join(lines) + '\n',
            'items': [{'ok': i.ok, 'fatal': i.fatal, 'label': i.label, 'detail': i.detail,
                       'lines': i.lines, 'hint': i.hint, 'places': places(cfg, i.lines)}
                      for i in items],
        }, ensure_ascii=False))
    else:
        for line in lines:
            print(line)
    return 1 if failed else 0
