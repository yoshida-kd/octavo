"""The text work of a build done by the Rust octavo: the preprocessing (`octavo prepare`, with
its `session` stage for decks), the Typst after pandoc, the script's notes and the reference
sheet (`octavo deck`), and the continuation slides (`octavo slide-cuts`, slidecuts.rs).

For now Python resolves the config, the document and the values and hands them over as JSON;
Rust does the text work and gives back the text, what changed in `ctx` and the report lines as
English source + slots, which `message` puts through `t()` here.

Only the Typst backends (`RUST_BACKENDS`); the others keep the Python path. Each `rust_*` function
returns None when the Rust octavo is not there (or `OCTAVO_RUST=off`), refuses, or fails, and the
caller does it in Python as before — the same text either way.
"""
from __future__ import annotations

import datetime
import functools
import json
import re
import subprocess
from pathlib import Path

from . import bib as bibmod
from . import crossref as xref
from . import md as mdlib
from . import pdfpc
from .i18n import t, tag

PROBE = 'octavo prepare 1'           # = rust/src/prepare/mod.rs PROBE
RUST_BACKENDS = ('typst', 'typst-slides', 'typst-slides-handout', 'typst-notes', 'typst-poster')
POSCITE = re.compile(r'\\poscite\{([^}]*)\}')


def _items(d: dict) -> dict:
    return {k: _item(v) for k, v in d.items()}


def _item(it):
    if it is None:
        return None
    return {'kind': it.kind, 'label': it.label, 'number': it.number, 'line': it.line,
            'appendix': it.appendix, 'level': it.level, 'external': it.external,
            'word': it.word, 'title': it.title}


def _value(v):
    return {'name': v.name, 'value': v.value, 'fmt': v.fmt, 'note': v.note, 'source': v.source}


def _env(e):
    return {'name': e.name, 'word': e.word, 'counter': e.counter}


def _names(d) -> list:
    d = Path(d)
    return sorted(p.name for p in d.iterdir() if p.is_file()) if d.is_dir() else []


def request(cfg, doc, backend, ctx, raw: str, today: datetime.date | None = None) -> dict:
    """What `octavo prepare` reads: the manuscript and every value preprocess looks up."""
    front, _ = mdlib.split_front_matter(raw)
    meta = {**(cfg['meta'] or {}), **doc.meta, **front}
    lang = str(meta['lang'])[:2] if meta.get('lang') else cfg['lang']
    envs = xref.theorem_envs(cfg, lang)
    poscite_lang = cfg['poscite_lang'] or lang
    poscite = {}
    for key in dict.fromkeys(POSCITE.findall(raw)):
        e = ctx.entries.get(key)
        poscite[key] = bibmod.possessive(e, poscite_lang) if e else None
    # `::: notes` の中の引用を著者と年で書くため（pdfpc.py）。メモのあるデッキだけ
    names = (pdfpc.cite_names(ctx.entries, mdlib.cited_keys(raw, xref.kinds_of(envs)), poscite_lang)
             if backend.writes_pdfpc and 'notes' in raw else {})
    sel = backend.select_mark
    return {
        'raw': raw,
        'today': (today or datetime.date.today()).isoformat(),
        'backend': {
            'name': backend.name,
            'is_slides': backend.is_slides,
            'keeps_notes': backend.keeps_notes,
            'notes_wrap': list(backend.notes_wrap) if backend.notes_wrap else None,
            'notes_mark': backend.notes_mark,
            'writes_pdfpc': backend.writes_pdfpc,
            'tidy_headings': backend.tidy_headings,
            'wants_abstract_file': backend.wants_abstract_file,
            'select': ({'mark': sel[1], 'keep_also': list(sel[2]), 'key': sel[0]}
                       if sel and cfg[sel[0]] == 'marked' else None),
            'figure_box': getattr(backend, 'figure_box', None),
            'figure_ext': backend.figure_ext(cfg),
            'table_ext': backend.table_ext,
            'uses_citeproc': backend.uses_citeproc(ctx),
        },
        'doc': {'profile': doc.profile, 'derived': bool(getattr(doc, 'derived', False)),
                'part': doc.part},
        'cfg': {
            'meta': cfg['meta'] or {},
            'lang': cfg['lang'],
            'date_format': cfg['date_format'],
            'slide_deeper_headings': cfg['slide_deeper_headings'],
            'slides_numbering': bool(cfg['slides_numbering']),
            'pagebreak': cfg['pagebreak'],
            'appendix_after_references': bool(cfg['appendix_after_references']),
            'typst_citations': cfg['typst_citations'],
            'reference_section_title': cfg['reference_section_title'],
            'anonymous_drop_meta': list(cfg['anonymous_drop_meta'] or ()),
            'values_dir': str(cfg['values_dir']),
            'value_thousands_sep': bool(cfg['value_thousands_sep']),
            'value_float_format': cfg['value_float_format'],
            'figure_width': cfg['figure_width'],
            'root': str(cfg.root),
            'figure_dir': str(Path(cfg['figure_dir']).resolve()),
            'table_dir': str(cfg['table_dir']),
            # the files there (Rust looks up names here instead of on disk)
            'figure_files': _names(cfg['figure_dir']),
            'table_files': _names(cfg['table_dir']),
            'table_src_dir': str(cfg['table_src_dir']),
        },
        'ctx': {
            'doc_meta': doc.meta,
            'out_dir': str(ctx.out_dir),
            'out_dir_resolved': str(Path(ctx.out_dir).resolve()),
            'profile': ctx.profile,
            'appendix': ctx.appendix,
            'anonymous': ctx.anonymous,
            'citations': ctx.build_opts.get('citations', True),
            'values': {k: _value(v) for k, v in ctx.values.items()},
            'keep_classes': sorted(ctx.keep_classes),
            'abstract': bool(ctx.profile_opt('abstract')),
            'standalone': ctx.standalone,
            'is_handout': bool(ctx.is_handout),
            'numbering_mode': ctx.numbering_mode(),
            'first_section': ctx.first_section,
            'section_start': ctx.section_start,
            'section_before': ctx.section_before,
            'crossref_section': ctx.crossref_section,
            'crossrefs': _items(ctx.crossrefs),
            'crossref_local': sorted(ctx.crossref_local),
            'slide_level': ctx.slide_level,
            'math_macros': list(ctx.math_macros),
            'envs': [[k, _env(e)] for k, e in envs.items()],
            'theorem_blocks': [{'env': _env(b.env), 'label': b.label, 'title': b.title,
                                'body': b.body, 'item': _item(b.item)}
                               for b in ctx.theorem_blocks],
            'poscite': poscite,
            'cite_names': names,
        },
    }


def message(m: dict) -> str:
    """One report line from Rust: `{tag, text, slots}` -> the line Python would have written."""
    # `values][warning`: two marks, each translated
    head = ''.join(map(tag, m['tag'].split(']['))) + ' ' if m.get('tag') else ''
    return head + t(m['text'], **(m.get('slots') or {}))


# the outputs whose Typst after pandoc `octavo deck` finishes (the poster keeps the Python path)
DECK_BACKENDS = ('typst', 'typst-slides', 'typst-slides-handout', 'typst-notes')


def deck_request(backend, ctx, text: str) -> dict:
    """What `octavo deck` reads: pandoc's Typst output and every value the backend's postprocess
    looks up (the layout templates as text, the fonts table: Python resolves, Rust writes). The
    answer is the .typ (for a deck, before the remembered cuts of prepare_source)."""
    from .backends import typst as typmod
    cfg = ctx.cfg
    if backend.is_slides:
        layout = backend.template(ctx)
    elif ctx.is_handout:
        layout = ctx.template('handout/handout.typ').read_text(encoding='utf-8')
    else:
        layout = None
    return {
        'text': text,
        'backend': {'name': backend.name, 'is_slides': backend.is_slides,
                    'native_citations': not backend.uses_citeproc(ctx)},
        'cfg': {
            'anonymous_drop_meta': list(cfg['anonymous_drop_meta'] or ()),
            'slides_numbering': str(cfg['slides_numbering']) if cfg['slides_numbering'] else None,
            'slides_accent': str(cfg['slides_accent']) if cfg['slides_accent'] else None,
            'slides_aspect': str(cfg['slides_aspect']),
            'slides_section_slides': bool(cfg['slides_section_slides']),
            'slides_running_header': bool(cfg['slides_running_header']),
            'slides_font': cfg['slides_font'] or None,
            'font': cfg['font'] or None,
            'fontsize': str(cfg['fontsize']),
            'toc_depth': int(cfg['toc_depth']),
            'pagebreak': cfg['pagebreak'] or None,
        },
        'ctx': {
            'lang': ctx.lang,
            'meta': {k: ctx.meta.get(k) for k in ('title', 'subtitle', 'author', 'institute',
                                                  'date') if k in ctx.meta},
            'anonymous': bool(ctx.anonymous),
            'is_handout': bool(ctx.is_handout),
            'standalone': bool(ctx.standalone),
            'has_sessions': bool(ctx.has_sessions),
            'toc': bool(ctx.profile_opt('toc')),
            'numbers_sections': bool(typmod._numbers_sections(ctx)),
            'math_macros': list(ctx.math_macros),
            'entries': sorted(ctx.entries),
            'slide_level': ctx.slide_level,
            'shift_headings': ctx.shift_headings,
            'crossref_section': ctx.crossref_section,
            'crossref_preset': ctx.crossref_preset,
            'numbering_mode': ctx.numbering_mode(),
            'first_section': ctx.first_section,
            'theorem_kinds': sorted({e.counter for e in ctx.envs.values() if e.counter}),
            'fixed_numbers': dict(sorted(ctx.fixed_numbers.items())),
        },
        'fonts': {'sans': [typmod.FONTS['sans'][0], list(typmod.FONTS['sans'][1])]},
        'templates': {'layout': layout,
                      'crossref': ctx.template('typst/crossref.typ').read_text(encoding='utf-8')},
    }


def script_request(backend, ctx, body: str) -> dict:
    """What `octavo deck` reads for the script's Markdown (TypstNotesBackend.final_markdown):
    the body and the names Python works out (the deck's PDF as shown and from out_dir)."""
    import os
    deck = backend.deck_pdf(ctx)
    return {'stage': 'script', 'body': body, 'pages_name': backend.pages_name(ctx),
            'deck_shown': str(ctx.cfg.rel(deck)),
            'deck': os.path.relpath(deck, ctx.out_dir).replace(os.sep, '/')}


def sheet_request(cfg, ctx, keys: list, nocite: str) -> dict:
    """What `octavo deck` reads for a deck's reference sheet (build.reference_sheet's Markdown)."""
    return {'stage': 'sheet', 'keys': list(keys), 'nocite': nocite,
            'reference_section_title': cfg['reference_section_title'] or None,
            'lang': ctx.lang, 'title': ctx.meta.get('title')}


def _blocks(blocks) -> list:
    return [{'env': _env(b.env), 'label': b.label, 'title': b.title, 'body': b.body,
             'item': _item(b.item)} for b in blocks]


def session_request(cfg, doc, backend, ctx, whole: str) -> dict:
    """What `octavo prepare` reads for a deck's session stage (`stage: session`): the whole
    manuscript, before build._build_one numbers it (sibling_crossrefs, handout_numbers), sets
    the slide level and cuts the session out (md.section_part). The answer is the raw text
    preprocess gets and the ctx values that stage sets."""
    from . import build
    from . import config as confmod
    req = request(cfg, doc, backend, ctx, whole)
    req['stage'] = 'session'
    req['session'] = {
        'part': doc.part,
        'fixes_numbers': bool(build.fixes_numbers(doc, backend)),
        'handout_numbering': confmod.numbering(cfg['crossref_numbering'], doc.profile),
        'cfg_slide_level': cfg['slide_level'] or None,
        'src_dir': str(Path(doc.src).parent),
        'src_name': Path(doc.src).name,
        # the body's and the appendix's labels of a paper (sibling_crossrefs): the Python path
        'paper_appendix': bool(doc.part is None and doc.profile == 'paper' and doc.appendix
                               and Path(doc.appendix).is_file()),
    }
    return req



# ---------------------------------------------------------------- asking the Rust octavo

@functools.lru_cache(maxsize=None)
def binary() -> str | None:
    """The first Rust octavo that reads these requests (`prepare --probe`)."""
    from . import paths
    for exe in paths.rust_octavos():
        try:
            r = subprocess.run([str(exe), 'prepare', '--probe'], capture_output=True, text=True,
                               encoding='utf-8', timeout=10, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() == PROBE:
            return str(exe)
    return None


def call(command: str, req: dict, timeout: float = 300) -> dict | None:
    """One request to `octavo <command>`; None if it cannot be asked or fails. In the preview,
    asked of its resident Rust octavo when that is the same binary (no start, regexes compiled)."""
    exe = binary()
    if exe is None:
        return None
    from . import build
    resident = getattr(build.COMPILER, 'rust_run', None)
    if resident is not None:
        ans = resident(exe, command, req)
        if ans is not None:
            return ans
    try:
        r = subprocess.run([exe, command], input=json.dumps(req, ensure_ascii=False, default=str),
                           capture_output=True, text=True, encoding='utf-8', timeout=timeout)
        return json.loads(r.stdout) if r.returncode == 0 and r.stdout.strip() else None
    except (OSError, subprocess.SubprocessError, ValueError):
        return None


def _say(ctx, msgs) -> None:
    for m in msgs or ():
        ctx.say(message(m))


def _to_item(d):
    return None if d is None else xref.Item(**d)


def _to_crossrefs(d: dict) -> dict:
    return {k: _to_item(v) for k, v in d.items()}


def rust_session(cfg, doc, backend, ctx, whole: str):
    """The session stage of a deck in Rust: (ok, raw) with ctx set as Python would, or None."""
    if backend.name not in RUST_BACKENDS or not backend.is_slides:
        return None
    ans = call('prepare', session_request(cfg, doc, backend, ctx, whole))
    if not ans or ans.get('refused'):
        return None
    if ans.get('ok') is False:
        return False, [message(m) for m in ans.get('report') or ()]
    from . import theorems
    c = ans['ctx']
    ctx.slide_level = c['slide_level']
    ctx.crossref_preset = c['crossref_preset']
    ctx.crossref_section = c['crossref_section']
    ctx.crossrefs = _to_crossrefs(c['crossrefs'])
    ctx.theorem_blocks = [theorems.Block(xref.Env(**b['env']), b['label'], b['title'], b['body'],
                                         _to_item(b['item'])) for b in c['theorem_blocks']]
    ctx.fixed_numbers = dict(c['fixed_numbers'])
    _say(ctx, ans.get('report'))
    return True, ans['raw']


def rust_preprocess(cfg, doc, backend, ctx, raw: str):
    """build.preprocess in Rust: (body, abstract) with ctx set as Python would, or None."""
    if backend.name not in RUST_BACKENDS:
        return None
    ans = call('prepare', request(cfg, doc, backend, ctx, raw))
    if not ans or 'body' not in ans:
        return None
    c = ans['ctx']
    if backend.writes_pdfpc and 'speaker_notes' not in c:
        return None                     # a Rust octavo of 0.8.5 or before: it leaves the notes out
    ctx.meta = c['meta']
    ctx.has_sessions = c['has_sessions']
    ctx.crossrefs = _to_crossrefs(c['crossrefs'])
    ctx.crossref_local = set(c['crossref_local'])
    ctx.shift_headings = c['shift_headings']
    ctx.has_inline_appendix = c['has_inline_appendix']
    ctx.speaker_notes = list(c.get('speaker_notes') or ())
    _say(ctx, ans.get('report'))
    return ans['body'], ans['abstract']


def _text(ctx, req: dict) -> str | None:
    ans = call('deck', req)
    if not ans or 'text' not in ans:
        return None
    _say(ctx, ans.get('report'))
    return ans['text']


def rust_finish(backend, ctx, out: str) -> str | None:
    """md.drop_output_macros + backend.postprocess in Rust, or None."""
    if backend.name not in DECK_BACKENDS:
        return None
    return _text(ctx, deck_request(backend, ctx, out))


def rust_script(backend, ctx, body: str) -> str | None:
    """TypstNotesBackend.final_markdown in Rust, or None."""
    return _text(ctx, script_request(backend, ctx, body))


def rust_sheet(cfg, ctx, keys: list, nocite: str) -> str | None:
    """build.reference_sheet_md in Rust, or None."""
    ans = call('deck', sheet_request(cfg, ctx, keys, nocite))
    return ans.get('text') if ans else None


def rust_cuts(kind: str, req: dict) -> dict | None:
    """A `cuts` / `precut` request (slidecuts.rs): through the preview's resident typst-server
    when there is one (its documents are kept), else once through `octavo slide-cuts`."""
    from . import build
    ask = getattr(build.COMPILER, 'rust_ask', None)
    ans = ask({kind: req}) if ask else None
    if ans is None:
        ans = call('slide-cuts', {kind: req})
    return ans if ans and ans.get('ok') else None


def locks_item(cfg) -> dict | None:
    """`octavo check` の「ロックした文章」（Rust の octavo に聞く。無ければ None）。"""
    exe = binary()
    if not exe or not cfg.source:
        return None
    r = subprocess.run([exe, 'lock', '--json', f'--config={cfg.source}'], capture_output=True, text=True,
                       encoding='utf-8')
    try:
        return json.loads(r.stdout)['check']
    except (ValueError, KeyError):
        return None
