<!-- octavo:section common -->
# About this repository

The "@@NAME@@" project. **Writing (Markdown) and typesetting (Typst / Word / LaTeX /
Beamer) live in this one repository**, and an analysis (Quarto `.qmd`) can be added.
Conversion is done by the `octavo` command from
[Octavo](https://github.com/yoshida-kd/octavo).

```
figures/          figures you make by hand: drawn in Typst (<name>.typ), photos
tables/           (make it when needed) tables you make by hand: <name>.csv
assets/           what goes into the manuscripts. **Written by the analysis and octavo build; never edited by hand** (kept in git)
  figures/        figures (<name>.pdf and .png): the analysis's, and those drawn from figures/*.typ
  tables/         tables (<name>.typ / .tex / .md): the analysis's, and those made from tables/*.csv
refs/             (make it when needed) material from elsewhere (codebooks, questionnaires, guidelines). kept in git
  private/        what must not be shared (PDFs of papers, licensed codebooks, manuscripts sent for review). **not in git**
notes/            (make it when needed) things you wrote (reading, referee, working notes). never part of the manuscript
literature/       the bibliography (literature.bib; `bib_file`) and what Priorwork delivers. **The reference manager (e.g. Zotero) is the source of truth** (its export overwrites it)
templates/        this project's own versions of Octavo's templates (absent = the bundled ones; octavo template list)
octavo.toml       this project's configuration (sources, styling, analysis registration)
build/            generated output. **nothing here is written by hand; delete it freely**
```

The rules for an analysis, papers, and slides and lecture notes are appended to
this file as sections when each is first added.

## Adding things

Manuscripts (papers, slides, lecture notes) and analyses (`.qmd`) are added with
`octavo new`, **any number of each** (two papers, ten talks, three analyses). The
analysis, bibliography, figures and tables are shared by every manuscript.

```bash
octavo new paper example-paper         # docs/example-paper/example-paper.md and main.typ
octavo new paper example-paper --appendix   # add appendix.md (to an existing paper too)
octavo new paper example-paper --tex        # add main.tex for LaTeX (to an existing paper too)
octavo new slides example-talk           # docs/example-talk/example-talk.md
octavo new lecture example-lecture    # docs/example-lecture/example-lecture.md
octavo new analysis model             # analysis/model.qmd (and data/ etc. the first time)
octavo new figure dag                 # figures/dag.typ (a figure drawn in Typst, instead of TikZ)
octavo new table compare              # tables/compare.csv (a table you make by hand)
```

`octavo new` writes bare headings only. Add `--example` to get an example that
shows how things are written (with the example analysis and bibliography it uses).

- **A document is `docs/<name>/<name>.md`.** Its appendix (`appendix.md`) and a paper's
  layout (`main.typ`) sit in the same folder. `octavo build <name>` and friends take that name
- **What a document makes is `outputs:` at the top of the manuscript** (`pdf` / `word` /
  `tex` / `slides` / `beamer` / `script`; `pdf` when not written). The PDF's layout is the
  `main.typ` beside the manuscript if there is one, otherwise Octavo's built-in one.
  **A manuscript made of several class sessions says `sessions: true`** (one deck per session)
- The title goes in the front matter (`title:`); don't write a `# Title` heading
- `documents` and `analysis` in `octavo.toml` pick up whole folders, so **they
  need no editing** — but a file placed elsewhere is not picked up
- To remove a manuscript, delete its folder
- Settings that change per journal or talk (`csl`, `outputs`, limits such as
  `word_limit`, `slides_*`) go **at the top of that manuscript**; anything not
  written there follows `octavo.toml` (`octavo config --doc <name>` lists and changes them)
- A page break is `\newpage` on a line of its own; a slide break is `\newslide` (`\newslide{Title}`)

# Rules

## Don't edit build output

Whatever `octavo build` generates (the contents of `build/pdf/`,
`build/slides/`, `build/word/` and so on) **is erased by the next build.**
The thing to fix is the manuscript (or the `.qmd`). Nothing under `build/` is
written by hand, so the whole directory can be deleted (git does not track it).

## The reference manager owns the .bib

The `.bib` (`bib_file` in `octavo.toml`; `literature/literature.bib` in a new project, `literature.bib` in an older one) is exported from the reference manager (e.g. Zotero), and the next export
**overwrites the file wholesale**, so hand-edits are lost. Fix bibliographic errors there.

- `octavo check cites` — are the cited keys in the `.bib`, and is the `.bib` well-formed
- Findings you've decided not to fix go in `bib_accepted` in `octavo.toml`, with a reason

## Figures, tables, equations and sections are referred to by label, not number

Numbers (the "2." of a heading, the "Figure 1" of a caption) are **never typed in
the manuscript**. They are assigned when typeset, by section (Figure 2.1, Table 2.1,
Equation (2.1)). In the manuscript, give things a label and refer to them by name:

| | How to write it | Referring to it |
|---|---|---|
| Section | `# Analysis {#sec-analysis}` | `@sec-analysis` → Section 2 |
| Figure | `![Trend](../../assets/figures/trend.png){#fig-trend}` | `@fig-trend` → Figure 2.1 |
| Table (typed in the manuscript) | a Markdown table + `: Descriptive statistics {#tbl-desc}` right below it | `@tbl-desc` → Table 2.1 |
| Table (made by the analysis) | just the line `: Descriptive statistics {#tbl-summary}` (`assets/tables/summary.*` goes there) | `@tbl-summary` |
| Table (made by hand) | `tables/compare.csv`, and just the line `: Comparison {#tbl-compare}` | `@tbl-compare` |
| Equation | `$$ … $$ {#eq-model}` | `@eq-model` → Equation (2.1) |

- Labels start with `fig-` `tbl-` `eq-` `sec-` and use letters, digits, `-` and `_`.
  `[-@fig-trend]` gives the number alone ("2.1")
- Adding or reordering sections and figures **never means fixing references**.
  `octavo check` stops on a reference to a missing label and on a label used twice

### Figure files (`.png` in the manuscript, `.pdf` in the typeset output)

**Write the `.png`** in the manuscript. Octavo swaps it per format when it builds (the
build's `[figure] fig-… -> …/trend.pdf` line records it):

| Output | File used | Why |
|---|---|---|
| The editor's preview | `.png` (what you wrote) | the preview cannot show a PDF figure |
| Typst (paper, handout, slides) and LaTeX | `.pdf` | vector: sharp at any zoom, and the text inside stays selectable and searchable |
| Word | `.png` | Word cannot embed a PDF figure |

`ov_figure()` and `figures/*.typ` write both the `.pdf` and the `.png`. A `.pdf` written
straight into the manuscript is used for typesetting but does not show in the editor's preview.

Write the path relative to the manuscript (`../../assets/figures/` from `docs/<name>/`). Figures are shared by every manuscript:
to show a paper's figure on a slide, point at the same file in `assets/figures/` — don't
copy it.

### Making figures (readable for every kind of colour vision)

1. Pick colours from the **colour-universal-design palette**: `ov_palette(3)` in R
   (blue, orange, green, …), `ov_scale_colour_cud()` / `ov_scale_fill_cud()` for ggplot2
2. **Never tell things apart by colour alone.** Write values and names inside the figure
   rather than relying on a legend; emphasise with weight, line type or position as well
3. Neighbouring areas differ in **lightness**, not just hue. Lighten an area that carries
   text with `ov_tint(colour, 0.6)`
4. Don't put red next to green, or yellow next to white

### What a figure or table shows

1. **Prefer a figure to a table** when the point is a comparison, a trend or a size of effect;
   keep tables for exact values the reader will look up
2. **Don't pack in digits or lines.** Round to what the argument needs (two or three
   significant digits), and drop gridlines, borders and rules that separate nothing
3. **Label every axis** (with its unit), and label lines and groups in the figure rather than
   in a legend; use a legend only when direct labels would collide
4. **Never paste a statistics package's output as it is.** Choose the rows and columns the text
   uses, give them readable names (not variable names), and say what the numbers are (estimate,
   standard error, N) in the table or its note — `ov_table()` writes the table from a data frame
   you have shaped

Diagrams such as boxes and arrows are drawn in Typst: `octavo new figure <name>` puts
`figures/<name>.typ`, and `octavo build` turns it into `.pdf` and `.png`, so the
manuscript references the `.png` like any figure (**never edit the drawn `.pdf` / `.png`**;
edit the `.typ`).

A comparison table in sentences or a table of hand-collected numbers goes in a CSV:
`octavo new table <name>` puts `tables/<name>.csv` (row 1 is the heading; an empty heading
cell right of a filled one merges into it), and `octavo build` makes the table in
`assets/tables/` (**edit the `.csv`**). Prefer this to typing a long Markdown table into the
manuscript.

A figure's or table's **source and notes** go in `::: {.figure-note}` + `:::` right after it
(after a table's caption line), not in an ordinary paragraph below: then they stay with it,
in small type, and shrink with it on a slide. **Photos and screenshots** go in `figures/` and
are placed from there (`../../figures/photo.jpg`); resize large ones first, and note where each
came from and whether it may be used in `figures/README.md`.

## Indenting nested lists

Line a nested item up with **its parent's text** (2 spaces under `- `, 3 under `1. `). The
width is not fixed, but keep one width within a manuscript. `octavo check lint` points out nested
items that are out of line, and lines under a numbered item indented too little to nest.

**Leave a blank line before every opening `:::`** (inside a list item too, indented to the
item's text); without it pandoc prints the `:::` as text. `octavo check lint` reports that, and a
`.xxx-only` mark that matches no output. A number in the prose that is not a result (a grading
split) is marked `[40%]{.no-lint}` so the hand-typed check skips it.

## One sentence per line

Write manuscripts (`.md`) **one sentence per line**. Never break a line inside a sentence (no
wrapping at a line length): end the line where the sentence ends and start the next sentence on
the next line. A blank line separates paragraphs.

- A line break inside a sentence can turn into a stray space in the output (in Japanese
  especially)
- With one sentence per line, git diffs and coauthors' comments read sentence by sentence
- A list item, a table cell and a heading each stay on one line (two sentences in one item go on
  the same line)
- When revising a paragraph the user wrote, put only the sentences you change one per line, and
  leave the wrapping of the other lines alone
- `octavo check lint` lists the lines broken in the middle of a sentence. `octavo fmt` shows how
  to fix a manuscript that was wrapped (`octavo fmt --apply` writes it; tables, headings, code,
  `:::` blocks and math are left alone). Run it only when the user asks, and commit first so the
  rewrite is a change of its own

## Locked text is not changed

A paragraph under `<!-- lock: … -->`, the section under `<!-- lock section: … -->`, and a whole file
with `<!-- lock document: … -->` at its top are **settled: the author has decided on every word**.

- **Never change locked text**, not even a typo, a citation or a figure's caption, and never remove, move or
  copy a lock's mark by itself. Text may be added before and after it, not inside a locked section
- When locked text needs a change (a wrong number, a claim another section now contradicts), **say what and
  why, and propose the wording in your answer**. The user makes the change or unlocks it
- Never run `octavo lock --unlock` or `--accept`, and never edit `locks.json`, unless the user asks for
  that lock by name. "Revise the paper" does not unlock anything
- After editing a manuscript that has locks, run `octavo lock --check`. If it reports a change of yours,
  put the text back (`octavo lock <name> --restore <id>`) and say so

## Drafts from Priorwork (literature/priorwork/)

`literature/priorwork/` is where Priorwork, the literature survey tool, delivers its writing; it is
not a manuscript. Each survey has a text (`<survey>.md`) and a manifest (`<survey>.json`);
`octavo priorwork` lists them. The manifest's `kind` is `draft` (a draft of the introduction, the
literature review, …), `synthesis` (a summary of the literature) or `complete` (additions to a
manuscript in progress: items "### K1 kind — section", each with a "Where" quoting the sentence
before and after, a "Why", and the text).

When the user asks to bring a Priorwork draft into the manuscript:

- Read the text and the manifest together with the manuscript
- For `complete`, find each item's place in the manuscript from its "Where" quotation; say so
  when it is not found or matches several places
- Propose where and how each part goes, and **wait for the user's answer** before changing the
  manuscript
- Use the citations as they are. Never make up or change a key. `@PRIORWORK:…` marks a paper not
  in the .bib yet: it becomes a key once it is in Zotero, `octavo bib pull` and
  `octavo priorwork resolve` have run (do not rewrite it by hand)
- Do not edit the files in the inbox (Priorwork rewrites them; only `octavo priorwork resolve`
  replaces the marks)

## Drafting: the writing rules and the phrase bank

Before writing prose in a manuscript, run

    octavo writing --file <the file> --line <the line you are working on> --print

and follow what it prints (`--for <document> --section <section>` names the section instead;
the sections are abstract, introduction, literature, theory, design, results, discussion,
conclusion, appendix and any a pack adds). It gives the packs the manuscript uses (setting
`writing`, or `writing:` at the top of the manuscript), general first, with the files for
other kinds of document, other languages and other sections, and the items turned off
(`writing_off`), already left out. When you move on to another section, run it again with
`--section-only`: it prints only that section's files, without the rules and phrases for every
section that you have already read (they still apply). If it says a heading names no section,
the section's rules and phrases are missing from what it printed: run it again with
`--section <section>`, and propose labelling the heading `{#sec-<section>}`.

- Read all it prints. Do not cut it (`head`, a byte limit) nor join several sections into one output
  that gets cut; when it is too long, take one section at a time with `--section-only`
- Follow each rule's Rule. When a sentence does not, propose a fix and name the rule
- **Printing the rules is not checking the text.** Before you show the author a draft, read what you
  wrote against each rule you were given, the title and the abstract included, and fix what does not
  hold. If you have not done so, say so when you show it
- The title and the abstract stand at the top of the manuscript (`title:`, `abstract:`). To write or
  change them, take the rules with `--section abstract --print`; do not change a title the author has
  decided unless asked
- Where two items disagree, the later one in the output wins (it is the more specific pack)
- The phrase bank holds frames to draw on where they fit, filling in the parts in 〈 〉 to suit the
  context; most sentences need none. Do not add a sentence only because a kind of paragraph has
  a line for it
- Do not edit the rule and phrase files unless asked (the user refines them elsewhere)
- Some rules are only for revising (`Stage: revise`) and some are usage notes read only where
  their word appears: they are left out here and come with `octavo revise` (below)

### The paragraph plan

When the phrase bank is organised by kind of paragraph, plan a section before drafting it: put
one mark per paragraph, directly above the paragraph, with its kind (an entry of the phrase bank,
`pack/file#heading-slug`) and the one sentence it claims:

    <!-- para: polisci/results#the-main-result | Divisions whose composition shifted more were redrawn more often -->
    Divisions whose composition of work had shifted more ...

- A mark may stand alone before its paragraph is written (that is the plan). The paragraph's
  text starts on the line right after the mark; leave a blank line before the mark
- `octavo writing --file … --line …` on a marked paragraph prints only that kind's phrases
- When one claim takes two or three paragraphs (a "First, … / Second, …" set apart, or a paragraph
  that goes on after a table or figure), mark the later ones `<!-- para: + -->`: each continues
  the mark above it and takes its kind. A mark may also stand above a quotation (`> **H1.** …`)
- `octavo outline <document> --paragraphs` lists each paragraph's kind, claim and first sentence,
  and marks paragraphs without a kind, unknown kinds, marks with no text yet and a phrase-bank
  line used twice under one heading. Check it after drafting: the first sentence should say what
  the claim says. Several paragraphs of the same kind in a row are normal (it notes only the
  third, and never for a kind whose entry says `Repeat: yes`): keep the kind that fits rather
  than switching to one that does not. Where a section's phrases are the sentences of one
  paragraph (an abstract), its paragraphs need no kind
- After drafting a section, run `octavo outline <document> --paragraphs --contains --lines <from>-<to>`
  and read each paragraph against the `Contains:` of its kind: add what is missing, or say why
  it does not apply
- When the text needs a number or a source that is in neither the manuscript nor the analysis,
  don't guess or write around it: leave `<!-- ask: what you need -->` at that place, write no
  sentence there, and tell the author. `octavo outline … --paragraphs` and `octavo check` list
  the questions left
- The marks are comments: they never reach the output. Keep them when revising, and update the
  claim when the paragraph's point changes. A paragraph that mixes two kinds may name both,
  the main one first: `<!-- para: <kind> + <kind> | … -->`

## Revising

Revise in passes over a part of a manuscript, and record what the author decides, so that the next
pass shows only what is new. Before revising, run

    octavo revise <document> --section <section> --print

(`--lines <from>-<to>` or `--file <file>` instead of `--section`). `octavo check` says which manuscripts
were never read against the rules, or changed since. It prints, pass by pass, the rules to check, each
with its id (the drafting rules, the rules marked for revising, and the usage notes whose word appears);
the title and the abstract from the top of the manuscript; the paragraphs changed since the last pass,
with their line numbers; the places Octavo found (a rule's Flag or Count, long sentences, the same ending
or opening again and again, an abbreviation used before it is defined, a variant spelling from
`notes/writing/terms.csv`, the paragraph plan, questions for the author, numbers typed into the prose,
lines broken mid-sentence, a translation that is behind); and the findings already judged fine.

- Check the text one pass at a time, against the rules of that pass only. Give each finding with its
  line, the rule id, the words quoted, what is wrong and the proposed wording. **Do not rewrite the text
  before the author has decided**; then change only the findings the author accepts
- Most places Octavo found need no change: say which ones do, and why
- Never change what a sentence claims, nor numbers, citations, labels or `{{values}}`. Never ask for
  new analysis: a missing number or source is an `<!-- ask: … -->`
- Do not raise again a finding listed as already judged fine
- Record what the author decided, and only that:
  `octavo revise <document> --fine <key>` for a place Octavo found that needs no change, and
  `octavo revise <document> --verdict <rule id> <line> fixed|fine --note "<the finding>"` for a finding
  you raised. These records are how the user learns which rules work
- `octavo writing --harvest <git version>` lists the sentences the author rewrote since that version.
  When the user asks for new rules from it, propose them in the pack's form (Rule / Why / Bad / Good /
  Source) as candidates; the user decides whether and where they go

## The examples are marked as examples

By default `octavo init` / `octavo new` write only what you keep using (bare
headings, an empty bibliography, the frame of the analysis). **Examples** come only
with `--example`, and say so. Once you replace one with your own content, **delete
the mark too.**

| Mark | Where | How it goes away |
|---|---|---|
| an `octavo:example` comment | manuscripts, appendix, `.qmd`, `literature.bib` | delete it by hand |
| `_placeholder` | `assets/values/*.json` | `octavo analysis run` rewrites the file |
| a figure that is a box with an × | `assets/figures/trend.*` | `ov_figure()` rewrites it |
| a table with nothing in it | `assets/tables/summary.*` | `ov_table()` rewrites it |

**Placeholder values (`_placeholder`) are the dangerous one.** Every `{{...}}`
resolves even though the analysis has never run, so **a PDF full of fake numbers
typesets cleanly.** So `octavo check` treats them as **fatal**, and `octavo build`
and `octavo check values` say so every time.

While marks remain, `octavo check` counts them as leftovers. **Get that to zero
before you finish.**

# How to work

## Writing and revising

```bash
octavo build                   # convert every manuscript (a stale analysis runs first)
octavo build <name>            # just one
octavo check cites                # are the cited keys in the .bib?
octavo outline                 # show the heading structure
```

`octavo build --no-citations` skips citation resolution for a fast look.

The user often has the manuscript open in the editor while you work.

- Change a manuscript (`.md`) with the editing tool that goes through the editor; don't
  rewrite the file from the shell or a script (`sed` and the like) — the change does not show
  in the editor and the preview, and it collides with unsaved edits
- Ask the user to save the manuscript before you change it

## A manuscript in two languages

`docs/<name>/<name>.en.md` (or `.ja.md`) is the same document in the other language: `<name>.md` is the
main one, whichever language it is in. They share the analysis, figures, tables and bibliography, and
the labels: a section, figure or table has **the same label in both**. A figure can have a version per
language: `ov_figure(p, "trend.en")` writes `trend.en.pdf` / `.png`, which the English manuscript uses
in place of `trend.*` (the manuscript still writes `trend.png`).

- `octavo translation <name>.en` lists the sections, matched by label (or by order under the same
  heading when there is none), with what differs: references, labels, citations, `{{values}}`, and
  which side changed since the two were last matched
- To bring a section in line, read `octavo translation <name>.en --print <key>`: both sides, what
  differs, and the project's terms (`notes/writing/terms.csv`). Change only the side that is behind;
  keep labels, references, citations and `{{values}}` as they are
- After the user has checked a section, `octavo translation <name>.en --mark <key>` records it as
  matched. Don't record a section the user has not seen

## Before you finish

```bash
octavo check          # every check in one pass (non-zero exit on fatal findings)
octavo check lint           # just the numbers typed into the prose, in detail
```

**Do not submit or hand out anything while something is marked fatal.** Warnings are
for you to judge.

# Never

- **Never hand-edit `build/` output.** The thing to fix is always the manuscript.
- **Never hand-edit the `.bib`** (`literature/literature.bib`) (fix it in the reference manager).
- Never dump `octavo check lint` findings into `lint_accepted` without checking them.
  That list is only for things you have decided are not results.
- **Never put a manuscript outside the places `octavo new` uses** (`octavo.toml` won't pick it up).
- **Don't delete an `octavo:example` mark without replacing the content.** The mark
  records that a passage is still an example; it goes when the content does.
- Don't invent new keys in `octavo.toml` — unknown keys are warned about at startup.

# When something is wrong

```bash
octavo doctor       # is pandoc / LaTeX / Typst / Quarto / R present?
octavo selftest     # see how citations actually typeset, on real output
```

# Looking up how Octavo works

Look things up in Octavo's reference rather than guessing: it comes with Octavo and matches the
installed version.

```bash
octavo docs                     # the list of sections
octavo docs 3.8                 # one section, by number or by words from its heading
octavo docs --search outputs    # every section that mentions a word
```

The same text is at https://yoshida-kd.github.io/octavo/reference/. The user works in VS Code;
what Octavo has no button for (an anonymous version, a package for a journal, a template to
change), they will ask you to do with these commands.
