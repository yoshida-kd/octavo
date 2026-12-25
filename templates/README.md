# Templates

Everything Octavo writes or typesets from lives here, and **every file can be
replaced with your own**. Put a file with the same relative path in either of

| Where | Applies to |
|---|---|
| `<project>/templates/` | that project only |
| `~/.config/octavo/templates/` (`$XDG_CONFIG_HOME/octavo/templates/`) | all your projects |

Octavo looks in the project first, then in your own folder, then here. A
replacement is used **as a whole** — it is not merged with the bundled file.

```bash
octavo template list                              # what is in use, and from where
octavo template copy slides/typst-slides.typ      # into this project's templates/, to edit
octavo template copy paper/ja/main.typ --user     # into ~/.config/octavo/templates/
octavo template diff slides/typst-slides.typ      # yours against the bundled one
```

After updating Octavo, `octavo template diff` shows what changed in the
bundled version since you copied it.

| Folder | Used by | What |
|---|---|---|
| `project/en/` | `octavo init` | the frame every project shares, copied as a tree (`gitignore` becomes `.gitignore`, a trailing `.tmpl` is dropped). It is in English whatever the manuscripts' language. A file you **add** under your own `project/en/` (or `project/common/`) is written into every new project too; your own `project/ja/`, if you kept one, is laid over it for Japanese projects |
| `claude/en/` | `octavo init`, `octavo new` | the project's rules for AI assistants, written to `AGENTS.md` (which Claude Code, GitHub Copilot, Codex and Antigravity read): `common.md` at `init`, and `analysis.md` / `analysis-python.md` / `paper.md` / `slides.md` appended when that kind of part is first added (each starts with an `octavo:section` mark). `stub.md` is the one-line `CLAUDE.md` that points Claude Code at it |
| `ai/` | `octavo ai` | the set tasks for an AI (`proofread.md`, `revise.md`, `suggest-rules.md`, `summarize.md`, `ocr.md`): front matter `title` / `input` / `output` (and `writing: rules` or `writing: revise`, which hand a manuscript over with its writing rules, or pass by pass as `octavo revise` does), and the instructions. A file you add under your own `ai/` is a new task |
| `analysis/common/`, `analysis/python/`, `analysis/en/` | the first `octavo new analysis` (`common` for R, `python` for `--engine python`) | `analysis/octavo.R` or `analysis/octavo_helper.py` (the helper), `data/raw/README.md`, `requirements.txt`; `analysis/python-requirements.txt` is what a Python analysis adds to `requirements.txt` |
| `manuscripts/<lang>/` | `octavo new` | `paper.md`, `appendix.md`, `slides.md`, `lecture.md` — bare headings — `analysis.qmd` / `analysis-python.qmd`, the frame of an analysis, `figure.typ`, a figure drawn in Typst (`octavo new figure`), and `table.csv`, a table made by hand (`octavo new table`) |
| `manuscripts/<lang>/example/` | `octavo new --example` | `paper.md`, `appendix.md`, `slides.md`, `lecture.md` and `analysis.qmd` again, as worked examples |
| `example/<lang>/` | `--example` | what an example uses: placeholder values (`assets/values/<name>.json`) and `assets/tables/summary.*` (marked `octavo:placeholder`), and two made-up references appended to `literature.bib` |
| `paper/<lang>/` | `octavo new paper` | the layout `main.typ` / `main.tex` copied next to each paper |
| `paper/csl-preamble.tex` | — | the `CSLReferences` definition, for a journal's own `main.tex` |
| `slides/` | `octavo build` | the Typst deck and speaker script, and the Beamer header |
| `handout/` | `octavo build` | the A4 handout's layout: `handout.typ` (Typst; cover, contents, jsarticle-style type) and `handout-header.tex` (the LaTeX header) |
| `citations/japanese-forms.json` | `octavo build` | the forms of Japanese works in the reference list, part by part (`japanese_citation_form`; `japanese_citation_forms` in the config adds or changes forms) |
| `citations/citecache.lua` | `octavo build` | a pandoc filter placed before and after citation processing: reuses the last result (`.<name>.octavo-cites.json` beside the output) while the citations, `.bib`, CSL and metadata are unchanged |
| `citations/clean-meta.lua` | `octavo build --to word` | keeps paths of your machine out of the Word file's properties |
| `latex/figure-note.lua`, `latex/figure-note.tex` | `octavo build --to latex` | puts a `::: {.figure-note}` inside its figure, under the caption |
| `citations/citefill.lua` | `octavo preview-server` | when only some top-level sections changed, fills their citations from `citecache.lua`'s last result (stops if one is missing or was set in two forms) |
| `citations/citeproc.lua` | `octavo build` | `--citeproc` as a filter, skipped when `citecache.lua` reused the last result |
| `citations/japanese.lua` | `octavo build` | a pandoc filter for Japanese documents: English works formatted in English, Japanese works (`langid = {japanese}`) as 山田・田中, ほか, 「」 and 『』 (`citations_by_language`) |
| `typst/crossref.typ` | `octavo build` | how figures, tables, equations and sections are numbered and how `@fig-…` references read, in every Typst output (papers import it as `crossref.typ`) |
| `replication/<lang>/` | `octavo bundle --replication` | the README that goes into the replication package (`README-standalone.md` with `--standalone`, when no helper is left) |
| `replication/standalone/` | `octavo bundle --replication --standalone` | small functions written into a `.qmd` in place of `ov_pval()`, `ov_tint()` and `ov_style()` |

In the text files, `@@NAME@@` becomes the project or document name and
`@@AUTHOR@@` the author from `octavo.toml` (`@@DOCUMENTS@@` in the config
template is the `documents` block Octavo generates).

---

## テンプレート（日本語）

Octavo が書き出すもの・組版に使うものはすべてここにあり、**どれも自分のものに
差し替えられる**。同じ相対パスで `<プロジェクト>/templates/`（そのプロジェクト
だけ）か `~/.config/octavo/templates/`（自分の全プロジェクト）に置けば、
プロジェクト → 自分 → 同梱 の順に探して最初に見つかったものを使う。差し替えは
丸ごとで、同梱のものとは混ぜない。

`octavo template list` で何が効いているか、`octavo template copy <名前> [--user]`
でコピーして直し始める、`octavo template diff <名前>` で同梱との違い（Octavo を
更新したあとに同梱の側で何が変わったか）が見られる。
どのフォルダが何に使われるかは、上の英語の表を参照。
