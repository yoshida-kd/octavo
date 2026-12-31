# Changelog

Octavo's command-line tool (`octavo-kit` on PyPI) and this extension are
released together, under one version number.

## 0.9.3

- **Scanned PDFs are read by `datspin-scan`**, which comes with Datspin PDF and sends nothing anywhere (`octavo ai run ocr`, and `summarize` before it asks). Refolio is still used where
  `datspin-scan` is missing. A task says `scans: text`; `refolio: text` means the same.
- **The preview follows a key as fast in headings, captions, tables and figure notes as in the text** (0.014-0.022 s; 0.045-0.1 before).
- The same on pages where it had fallen back to the slow way, as the first pages of a lecture's session.
- Libraries with known faults brought up to date (`serde_json`).

## 0.9.2

- **The preview follows a key faster in handouts whose `#` sections begin new pages**: only the section is set again, not the whole body
  (0.014 s, 0.024 before, in a 58-page handout).
- Fixed: `octavo check values|cites|lint --json`, `octavo lint --json` and `octavo check values --diff` ended with "no such command" since 0.9.0.
- A translation file of a replication package that cannot be read is named; `octavo migrate --toml` says what to do with settings that compute their values.

## 0.9.1

- **The preview follows every key** (with auto-save on: the button at the top right of the manuscript). When words change, the pages
  you see are redrawn at once; the whole PDF follows when you pause. In a 67-page handout the change is made in about 0.01 s
  (0.05 s before) and is on the screen in about 0.07 s over Remote-SSH at 20 Mbps (0.14 before). Numbers and references are those of the whole document.
- On a slow line or a slow machine: a key sends about 1 KB (up to 270 KB before, when a new letter came in), and the whole PDF, which takes long to
  open in a long document, waits until you stop for a moment. A page more or less while you type is no longer a halt: about 170 KB cross the line then, not the whole PDF.
  Only the lines that changed are drawn again, which matters most on a fine screen.
- Other edits (headings, lists, citations) show the pages in view sooner too, and a whole PDF being made gives way to the next key.
- Slides that overflow into "(cont.)" slides no longer show uncut for a moment at each pause.
- Smaller: the program is 46 MB on disk (51 before), 21 MB to download (24 before). Fonts hardly any document uses are no longer inside; one that asks for them (New Computer Modern
  as the text, a semibold Libertinus) gets them fetched once. No PDF changes.
- The Japanese fonts (BIZ UD, 15 MB) are fetched only for projects with Japanese in them. Before going offline: `octavo tool-get fonts-ja`,
  `fonts-en`, or `fonts` for all.
- Closing the slides beside the PDF leaves the manuscript and the PDF at the same width; it depended on how wide the columns had been.

## 0.9.0

- **Octavo is one program now, with no Python in it.** `uv tool install octavo-kit` installs it as before, and the extension
  carries it: nothing needs installing for PDFs, slides, the checks, Zotero or the writing support (Word and LaTeX need
  pandoc, analyses Quarto, as before). Analyses in Python and in R work as they did.
- An `octavo.config.py` that computes its settings is not read any more: write the values out, or run `octavo migrate --toml` with
  0.8.11 (`uvx --from octavo-kit==0.8.11 octavo migrate --toml`). One with plain values is still read.
- What cannot be done now says why; it was handed to the Python version before.
- `octavo.command`: when set, it is what the extension runs for everything; when not, the Octavo inside the extension.
- On a system there is no Octavo program for (Linux on musl, FreeBSD, 32 bits), `uv` and `pip` install 0.8.11.
- Smaller: the program is 51 MB on disk (58 before), as fast.

## 0.8.11

- **Make the Files…** in the "…" menu at the top right of a manuscript: tick the forms (PDF, slides, Word …) and they are made;
  those the manuscript asks for are ticked. The notice at the end opens the PDF or shows the files in the Explorer, which
  also works over Remote-SSH (the session handouts' button did not).
- **Update the Project** shows what would change in the editor, not in the output panel at the bottom, which looked like a
  terminal.
- The Octavo inside is 12% smaller (65 to 58 MB on disk), as fast as before.
- **The last version with the Python command line in it.** From the next one `octavo` is the Rust program alone, installed the
  same way. If your project still has an `octavo.config.py`, run `octavo migrate --toml` with this version. Analyses in Python
  are not affected.

## 0.8.10

- **Word files named the machine they were made on**: their properties held the path of the citation style, with the user's
  name in it (`/home/<name>/…`), in `--anonymous` builds too. If you sent an anonymous Word file to a journal, look at File > Info >
  Properties > Advanced > Custom. Files made from now on have none of it.
- **The preview after a save, over Remote-SSH**: only the parts of the PDF that changed are sent to the viewer (a
  handout of 1.7 MB: about 0.4 MB; a deck of 0.5 MB: 1 to 16 KB). The Octavo output panel now says how much was sent and how
  long it took until it was on the screen.
- **Saving by itself while you write** (a button at the top right of the manuscript, or `octavo.previewAutoSave`; off by default): with the preview open, a manuscript is
  saved half a second after the last keystroke, and the PDF is made from what is in the editor before that, as soon as
  you pause (a save over Remote-SSH alone takes 0.1 to 0.2 s). The preview also starts building at once, instead of first asking which
  documents there are.
- **Slides: a section with nothing in it yet is shown**, as a slide with its title alone. A session with only headings above
  the slide level (`#`, `##` in lecture notes) had no slides but the title page, without a word. A section whose text is
  for the handout only (`.pdf-only` …) is left out as before.
- Building all the decks of a lecture again no longer forgets where the long slides were broken (one real course: 7.3 s to
  1.3 s).
- **Long documents in the preview** (a 67-page handout: 0.17 s to under 0.1 s from the pause to the screen). Typst starts
  from the last layout instead of from nothing (40 ms to 13 ms, the same PDF to the byte), and the pages in view are
  made and shown before the whole PDF.
- **Icons**: the preview has Octavo's own (button and tab), and one icon has one meaning: ▶ runs an analysis, the PDF icon makes
  the PDF files, the globe is the other language. "Follow the cursor" shows whether it is on.
- PDF viewer: pages with pictures are drawn again (another zoom, scrolling back) in about half the time.

## 0.8.9

- **Writing rules**: `octavo revise` gives the AI the title and the abstract from the top of the manuscript, which it
  never saw before, so that rules on them can be checked. `octavo check` says which manuscripts were never read
  against the rules, or how many paragraphs were written or changed since. The rules for AI assistants
  (`AGENTS.md`) say that showing the rules is not checking the text: update them from the sidebar
  (**Update the project**) or with `octavo migrate --rules`.
- `octavo ai`: an AI on this machine (or in `ai_allow`) is always reached directly. With `http_proxy` set, what was
  sent to it, private files too, used to go through the proxy. An AI elsewhere is reached through the proxy without
  the Python part.
- Windows on ARM has its own build. (pandoc and Quarto have none, so their Intel builds are used there.)

## 0.8.8

- Word, LaTeX and Beamer are built without the Python part too (pandoc still converts them), and so are
  `octavo selftest`, `octavo reference-docx` and `octavo setup`.
- What is wrong with the settings, forms of Japanese works of your own (`japanese_citation_forms`), `bundle`
  of a LaTeX paper and a project still on `octavo.config.py` no longer need the Python part.
- Lecture notes with sessions: each `#` of the appendix starts on a new page, as each session does
  (`pagebreak: none` turns it off).
- The session handouts include the sections of the appendix, one PDF each: `…-report.pdf` for
  `# Report {.appendix #report}`, else `…-A.pdf`, `…-B.pdf`.
- `octavo extract lecture-w1` (a session by its name) cuts that session out of the lecture's handout.
- LaTeX: a list of titles (`::: {.list-of .question .titles}`) no longer stops the typesetting with an
  unknown command `\dotfillp`.

## 0.8.7

- **Text that is settled can be locked**: a paragraph, a section or the whole manuscript, from the
  right-click menu. A padlock shows it, AI assistants are told to leave it alone, and if it is changed
  anyway (by you or outside the editor), Octavo says so, shows the difference, and puts it back if you
  wish. On the command line: `octavo lock`.
- **The two languages of a manuscript side by side**: manuscripts and PDFs in up to four
  columns, chosen by you (both manuscripts with the PDF of the one you are in, one manuscript with both
  PDFs, …). The others follow the cursor, and sections changed on one side only are marked.
- Text in the PDF viewer can be selected by dragging again.
- **Footnotes are coloured in the editor**: `[^1]`, `[^1]: …` and `^[…]`.
- `bib_accepted` (problems in the `.bib` you decide not to fix) works in `octavo.toml`: under
  `[bib_accepted]`, `smith2020 = { "no page range or DOI" = "the reason" }`, or
  `smith2020 = "the reason"` for all of an entry's problems. The notice in the editor shows the line to write.
- `octavo migrate --docs`: a paper's title with code in it (`` `lm()` ``) came out broken; an appendix
  that was also read as a manuscript of its own, or that several manuscripts share, stopped the move
  half way.
- `octavo build`, `octavo analysis`, `octavo documents`, `--help` and the messages about wrong arguments
  no longer need the Python part, except for Word, LaTeX and Beamer.
- `octavo csl get` without a name asks for one instead of looking for a style called "None".
- `octavo migrate --toml` (`octavo.config.py` to `octavo.toml`) works without the Python part, for
  settings written as plain values, and keeps every comment, also those inside a table and those that
  stand on their own.

## 0.8.6

- **Searching in the PDF (Ctrl+F) no longer covers the words it finds**: the page's own letters stay
  visible under the highlight.
- **Words that disappeared or came out wrong in PDFs**: a line that begins with a comment
  (`<!-- note --> Text`) lost its text; `&amp;`, `&nbsp;` and other character references were printed
  as written; in formulas `\operatorname{arg\,max}` and `\text{50\%}` showed their backslashes; a
  remark behind a math macro (`\newcommand{…}{…} % remark`) was printed.
- **Math macros and HTML tags without pandoc**: manuscripts with `\newcommand` (also `\def`,
  `\DeclareMathOperator`) or HTML blocks (`<div>`, `<details>`, `<center>` …) no longer need pandoc
  for PDFs. As before, the text inside the tags is kept and the tags themselves have no effect.
- **Nearly every command works without the Python part of Octavo**: changing settings
  (`octavo config set`), `migrate`, `watch`, Zotero (`octavo bib`) and Priorwork, writing support,
  `revise`, translations, `fmt` and `outline`, AI tasks, data records, `review`, bundles and replication
  packages, `octavo release`. What still needs it: Word and LaTeX output, projects that have not moved
  from `octavo.config.py` to `octavo.toml`, `octavo build` and `octavo analysis` typed in a terminal (VS
  Code's own do not), `--help`, and a few rare cases. VS Code offers to install it when it is needed.
- The Zotero key is no longer passed on when a server answers with another server's address (in the
  commands above; the Python part still follows such an answer).
- **Speaker notes for presenter programs**: a deck with `::: notes` gets a `.pdfpc` file beside its
  PDF (`build/slides/<name>.pdfpc`), the notes file of pdfpc. References in it are numbers and
  citations author and year. A file changed after Octavo wrote it is not replaced, and the build says so.

## 0.8.5

- **Almost nothing in VS Code needs the Python part of Octavo any more.** The octavo inside the
  extension now also runs analyses (and brings the HTML of a `.qmd` up to date when only its prose
  changed, installs missing R packages, runs a stale analysis before a build), sets up the project's
  environment (`octavo env`), draws `figures/*.typ`, makes `tables/*.csv`, builds posters and checks
  the environment. Quarto, and R or Python for the analysis, are still needed. Where a command does
  need the Python part (Word, LaTeX, Zotero, writing support, bundles …), VS Code offers to install it;
  when uv is missing for an environment it offers to fetch it, without a password.
- **`.qmd` files without the Quarto extension, a step further**: the headings and the code cells
  appear in the Outline and the breadcrumbs; sections, cells and the front matter fold; the cell
  under the cursor is shaded (the other cells lightly). Inside a cell, the R and Python
  extensions' completion, hover help, argument hints and Go to Definition work (through a
  short-lived hidden `.octavo-vdoc.*` file beside the `.qmd`), and Ctrl+Shift+I adds a cell in the
  document's language. As with Run Cell, Octavo leaves all of this to the Quarto extension while
  it is installed.
- **The preview follows the cursor to a heading itself.** On a heading it went to the text after it;
  where a session had headings only, that was a far-away page, or the same word elsewhere.
- **Lecture notes: the reference list starts on a new page**, as each session does (it followed the last
  session directly). The pages before it do not move; handouts without sessions already did this.
- **Set up without a terminal now really asks for the password.** On Linux and macOS the password
  box closed its line to sudo before the answer came back, so sudo stopped with "no password was
  provided"; it now waits for what you type, and says so when a password was not accepted.
- **R and TeX are installed when you use them.** *Update the Environment* handles R only if it is
  installed already or a `.qmd` in the workspace has an R cell; adding an R analysis on a machine
  without R offers to install it and goes on. In *Check the Environment*, R (when the project does
  not use it) and LaTeX are optional rows that install on a click. `octavo setup` in a terminal
  is unchanged: it installs R unless given `--no-r`.
- **Cancelling really stops things.** Cancelling an analysis or a build stops Quarto and R too; they
  used to go on in the background and could still change the results. Cancelling the setup closes the
  password box and says what happens: an installer already running finishes, nothing after it is run.
  TeX Live is installed last, so a long download is not followed by another password prompt.
- **`octavo bib rekey FILE`**: after citation keys were renamed in Zotero (for example by
  Priorwork's key tidying), the citations in every manuscript, appendix, translation and `notes/`
  follow the record of renamed keys. `--dry-run` counts only; `--bib` renames the `.bib` entries
  too (otherwise `octavo bib pull` brings them).
- A build that does not typeset now names the command that does, for example
  `octavo build paper --to typst --compile`, which works without the Typst command; after
  `--compile` it says nothing more. The notes about Japanese fonts say to check with
  `octavo doctor` instead of `typst fonts`.

## 0.8.4

- **The PDF viewer looks like Refolio's.** The bar above the PDF is gone: its buttons are in the
  editor's title bar (thumbnails, back / forward, follow the cursor, zoom, bookmarks) and the page
  and zoom are in the status bar, where clicking them goes to a page or picks a zoom. Nothing above
  the PDF moves on a save any more; a rebuild that takes longer than 0.3 s shows a mark in the
  status bar.
- **A long handout previews faster.** Finding where each line was typeset (for following the
  cursor) took longer than laying out the pages, and the text work before typesetting redid what had
  not changed; a 61-page handout now shows a save in about 0.09 s instead of 0.2 s, a deck in 0.025 s,
  with the same output.
- **The sidebar, tidied.** Top to bottom: **Analysis**, **Manuscripts**, **Literature**, **Project
  Settings**, **Environment**. **Tools** became **Environment** with three items: **Check the
  Environment** opens in place — each tool with ✓ or ⚠, and a button beside what is missing (fetch
  pandoc, Quarto, uv, update the octavo command, or update the environment), the full report one
  click further —, **Update the Environment** (was Install or Update the Tools) and **Update the
  Project** (was Bring This Project Up to Date). Setting up the analysis environment moved to
  **Analysis**, Check before submitting to **Manuscripts**, and the duplicate Run the analysis is
  gone. **Project Settings** (was Settings) is grouped by what each setting affects — manuscripts,
  citations, PDF, slides, poster, limits, writing, AI — and says that a manuscript's own settings
  win; the Zotero settings moved to **Literature**. The config keys and commands are unchanged.
- **Less terminal still.** **Set up** on Linux and macOS runs in the background: the password for
  `sudo` is asked in a masked box at the top of VS Code (passed only to sudo, never kept), progress in
  the corner, details in the output panel (Windows and WSL windows still use a terminal). Updating
  the `octavo` command, **Watch** and the Typst file preview no longer open a terminal either: the
  watches run in the background, report in the output panel and the Problems view, and the status
  bar's "watching" stops them. The Typst file preview no longer needs the Typst command.
- **Quarto when the analysis needs it.** Running an analysis without Quarto offers to fetch it
  (Quarto 1.10.18 into `~/.local`, no administrator rights; `octavo tool-get quarto` in a terminal).
- **Typst errors at the manuscript's line.** An error in a build points at the line of your
  Markdown (or the appendix) in the Problems view, not at the generated `.typ`.
- **The wrong folder open.** Opening a manuscript or a `.qmd` while VS Code has a folder above the
  project open (Run Cell's R then misses renv and `analysis/octavo.R`), a folder inside it, or none,
  shows one notice offering to open the project folder.
- **pandoc and the Python part are installed only when needed.** The extension's own octavo makes
  the PDFs and the preview with nothing else installed, so the first start no longer asks for Set up.
  Building Word or LaTeX without pandoc offers to fetch it (pandoc 3.11 into `~/.local/bin`; no
  administrator rights, no terminal); something only the Python part of Octavo does (Word, the
  analysis, other commands) offers to install it (octavo-kit with uv, the same way). In a terminal:
  `octavo tool-get pandoc|uv|octavo-kit`. `setup.sh` / `setup.ps1` no longer install pandoc where
  octavo sets the PDFs itself (`--with-pandoc` / `-WithPandoc` adds it; `--with-tex` too), and
  `octavo doctor` counts pandoc as optional, as TeX is.
- **Build, Check and the tool check no longer open a terminal.** The sidebar's Build and Check
  buttons (and Build / Build all / Doctor / Self-test in the command palette) run in the background
  with a progress note. The report goes to the Octavo output panel; Check's findings that point at
  a line of a file (a broken reference, a typed-in number, a template leftover …) appear in the
  Problems view, red when fatal; a Typst error appears there too, at its place in the generated
  file. When a build has made a PDF, the note offers to open it. `octavo check --json` gives the
  same findings to other tools.
- **The build's report is in your language again.** The reports the extension's own octavo writes
  (the preview's, and a build's) were in English whatever the display language; they now follow it,
  word for word as the Python CLI's.
- **The fonts are fetched when they are missing.** If the computer lacks the fonts Octavo's layouts
  use (Inter, BIZ UDGothic, BIZ UDMincho), they are downloaded once into your cache folder (about
  17 MB; no administrator rights), so a PDF is set the same everywhere. Without a network a fallback
  font is used, as before.
- **PDFs without Python.** The extension's own octavo now builds the Typst outputs (PDF, slides,
  handouts, scripts) itself; Python is needed only for the analysis, Word / LaTeX / posters and the
  other commands.
- **The preview follows the cursor to the exact place.** The preview now knows on which page and at
  which height each paragraph, list item, figure and footnote of the manuscript was typeset, and
  goes there instead of searching the PDF for the line's words (which could land on the same words
  elsewhere, or miss a figure). The front matter goes to the title page, and a session's first line
  to its title slide. The PDF itself is unchanged.
- **Faster with many code spans.** Manuscripts with a great many `` `code` `` spans were converted
  slowly; they no longer are.
- **Following the cursor no longer jumps away from blocks the PDF leaves out.** With the cursor in
  a `::: {.slides-only}` block (or notes, or `.pdf-only` text in the slides column), the preview
  used to search the PDF for text that is not there and could land on the same words far away
  (for example the reference list). It now goes to the place just before the block.
- **Hyphenated given names give one initial.** When the style shortens names to initials (to tell
  apart two authors with the same family name), Chung-An Chen is now "C. Chen", not "C.-A. Chen".
  `hyphenated_initials = "style"` keeps the style's way (Jean-Paul -> "J.-P."), and
  `[hyphenated_initials_by_entry]` sets it per citation key. Existing documents change where such
  names were shortened.
- **A lecture's slides cite as its handout does.** A session's deck now tells authors apart with the
  whole lecture notes' citations, so a citation looks the same on the slides and in the handout.
- **`octavo bib tidy` numbers its Zotero collections as the handout numbers its sections**: headings
  that only the slides show are not counted, `first_section` is followed and `{.appendix}` sections
  are A1, A2, …. Collections Octavo made earlier are renamed, not made again.
- **`octavo lint` reports a list item indented with a full-width space** (Markdown does not read it as
  a list item).
- **Citations are coloured in the editor**, several in one bracket (`[@a; @b, p. 3]`) and bare ones
  (`@a`) too; cross-references (`@fig-x`) in another colour.
- **Back and forward in the PDF view.** After following a link (a citation to the references, a
  cross-reference, a bookmark), Alt+← or the back button in the title bar goes back to where you were, Alt+→ forward
  again; rebuilding the PDF keeps the history (Refolio's viewer).
- **Page thumbnails in the PDF view** (a button in the title bar): a strip of small pages at the left; a click jumps there
  (and Back returns). Ctrl+F searches the whole of a PDF over 100 MB when it has text, and selecting
  text follows the letters where a line's spacing is uneven (Refolio's viewer).
- **The preview**: it follows the cursor into a session's slides once they are built, and the handout
  does not wait for them; a manuscript changed on disk (by an AI assistant) is reloaded in its own
  tab instead of a second one. The sidebar starts with every section folded.

## 0.8.3

- **The PDF viewer draws with PDFium.** The preview and Octavo's PDF view use Refolio's new viewer,
  which draws with PDFium (as WebAssembly) instead of pdf.js: the first page shows sooner, and
  scanned PDFs are drawn much faster. Text selection, search (Ctrl+F), links, bookmarks, following
  the cursor and passwords work as before. "Whole page" now scrolls the page in the middle of the
  view to fit exactly.

## 0.8.2

- **A faster PDF viewer.** The preview and Octavo's PDF view now use the same viewer as the Refolio
  extension (pdf.js 6): only the pages near the view are drawn, so the first page of a long PDF
  shows in a fraction of a second; PDFs with non-embedded Japanese fonts, JPEG 2000 / JBIG2 images
  and passwords open too. Octavo works the same with or without Refolio installed.

## 0.8.1

- **PDF output no longer needs pandoc.** Citations are formatted by the Rust octavo with the same
  engine pandoc uses (citeproc, ported), so the references and in-text citations come out exactly as
  before, in English and Japanese. pandoc is still used for Word and LaTeX, and for the rare
  bibliography entry or document the Rust octavo does not handle yet.
- **The preview runs in Rust.** `octavo preview-server` is answered by the Rust octavo: reading the
  settings, the Typst build and typesetting no longer go through Python (the same files and PDFs as
  before). What it cannot do yet (LaTeX, Word, posters, figures or tables to remake, unusual settings)
  it hands to the Python command, as before.
- The sidebar's lists (`documents`, `config`, `values`, `analysis`, `checkbib`, `migrate` with `--json`) are
  answered by the Rust octavo inside the extension, which hands anything else to the `octavo` command.
- `octavo init`, `octavo new`, `octavo check` (the whole check and `check values|cites|lint`) and
  `octavo lint` are answered by the Rust octavo too, with the same output. Projects whose writing
  packs are pinned to a git version, with a translation, or with `bib_accepted` are still checked by
  the Python command.
- A citation style (CSL) that is not on the computer yet is downloaded by the Rust octavo, so the
  preview no longer goes through Python the first time a new style is used.

## 0.8.0

- **The settings file is now `octavo.toml`** (TOML instead of Python). A new project gets one. A project
  made before keeps working: `octavo.config.py` is still read, with a note, and
  `octavo migrate --toml` (or the sidebar's **Bring This Project Up to Date**) rewrites it as
  `octavo.toml` — the same values, old key names updated, comments kept; the old file is removed only
  after both are read back the same. TOML has no "no value": write `"none"` (as in front matter).
  `octavo config set` and the sidebar edit `octavo.toml` one line at a time, as before.
- Octavo now needs Python 3.11 or later.
- **Octavo in Rust, inside the extension and the wheel.** The extension (Linux x64 / arm64, macOS arm64 /
  x64, Windows x64) and `octavo-kit` from PyPI on those systems now carry a Rust `octavo` with Typst
  built in. The Python `octavo` uses it for the text work of Typst builds and for the preview; the
  output is the same as before. On a 14-session lecture, one session's deck now reaches the preview
  about 0.08 seconds after a save (before: about 8), the handout about 0.07 (before: 0.36), and building
  every deck and the handout with `--compile` takes 15 seconds instead of 68. On other systems, or with
  `OCTAVO_RUST=off`, everything works as before. pandoc is still needed.
- **An older `octavo` command is offered an update.** When the command is older than the extension,
  the warning's button now runs only `uv tool install --force octavo-kit==<version>` (not the whole
  setup), and opening a preview shows the warning again once per window: an older command lacks the
  fast preview.
- **No Typst command needed** where the Rust `octavo` is there: `octavo build --compile`, the session
  handouts (`octavo extract`), the appendix PDF, the speaker script, drawn figures (`figures/*.typ`,
  PDF and PNG) and `octavo doctor`'s font check all use the Typst inside it, with the same PDFs and
  messages. Set up (and `octavo setup`) therefore installs the Typst command only where `octavo`
  does not carry it (a clone, or another system). A Typst command already installed is left alone.
  The licenses of what the Rust `octavo` contains are in `octavo-THIRD-PARTY.txt` beside it.
- **The preview typesets with Typst inside Octavo.** When the Rust `octavo` is there, the preview keeps
  Typst running inside it instead of `typst watch`: the same fonts, packages, output and error messages
  as the Typst command, but a save on a 66-page lecture handout now reaches the preview in about 0.04
  seconds instead of 0.35, and the handout's body and appendix PDFs are cut from the same layout right
  after (before: a couple of seconds later, by running Typst again). Finding where an overfull slide
  continues measures through it too: on the same lecture's slides a save that changes a slide took
  about 56 seconds and now takes about 4. Without the Rust `octavo` the preview works as before.
- **Slides:** a reference whose title has a parenthesis (`(Un)principled`) could make the
  "(cont.)" split put a heading inside the reference list, and Typst then refused the deck ("pagebreaks
  are not allowed inside of containers"). Breaks remembered by an older Octavo are searched again once.

- The handout's and the paper's page layout is now written as plain, round values instead of being
  derived from the LaTeX class's formulas (line pitch 1.6 times the type size, 40 characters × 36 lines
  at 11pt; the English paper in 11pt instead of 10.95pt). The pages look the same, but lines sit up to
  a couple of points differently, so page breaks can move. To keep an existing handout exactly as it is, copy the old
  layout into the project first (`octavo template copy handout/handout.typ`, with the old Octavo).

- **LaTeX:** a figure's note (`::: {.figure-note}`) is set inside the figure, under the caption, so it no
  longer drifts away from it onto another page.
- `octavo doctor` no longer reports the Harano Aji fonts missing on TeX Live 2023 and later.

- **A faster preview.** Where a slide is split into "(cont.)" slides is remembered per slide
  (`build/slides/<name>.octavo-cuts.json`), so saving no longer searches for the same breaks again; a
  slide whose content changed is measured afresh, and the result is the same as building from scratch.
  A handout with its appendix as a PDF of its own asks Typst once for both page marks and typesets the
  body and the appendix at the same time; session handouts are typeset several at a time. The preview's
  two columns are built at the same time. On a 66-page lecture handout and one session's deck, a save
  took about 12 seconds to refresh both columns and now takes about 3.
- **The preview in about a second.** The preview now keeps `octavo preview-server` running, which
  keeps Typst running (`typst watch`, which reuses its last work), reuses processed citations while
  they are unchanged, and leaves checks that do not change what is shown (cutting off the appendix,
  finding new "(cont.)" breaks) until after the PDF is shown. Each preview column has its own, so the
  two columns are built at the same time, and the preview draws the pages you are looking at first and
  the rest just after. While previewing, only the top-level sections you changed go through pandoc
  again (the output is the same as for the whole), and the `.bib` is read again only when it changes.
  On the same lecture Octavo now hands over the PDF about 0.3 seconds after a save (handout) and 0.2
  (deck). How long each step took goes to the Octavo output panel. A handout whose appendix is a PDF of its own is
  previewed whole. With an older `octavo` the preview builds as before. If the computer feels slow or
  the preview does not update, turn off `octavo.previewFast`: each save then builds from scratch, as
  before, and nothing stays running. Typst also stops by itself after 10 minutes without a save.
- **The preview follows edits made outside the editor** (an AI assistant, another tool) more reliably: a
  file replaced rather than rewritten counts too, and the manuscript's own folder is watched even outside
  the workspace.
- **After reopening VS Code** (for example reconnecting over SSH) an empty preview tab no longer stays:
  the preview is built again for the same manuscript, or the tab is closed if the manuscript is gone.
- **`.qmd` without the Quarto extension.** Octavo now highlights `.qmd` files (Markdown, the YAML front
  matter, R / Python / shell cells) and runs R and Python cells in the R or Python extension's terminal,
  with the Quarto extension's buttons and keys: **Run Cell** / **Run Next Cell** / **Run Above** above each
  cell, Ctrl+Enter (the line or selection), Ctrl+Shift+Enter (the cell), Ctrl+Alt+N / P (next / previous
  cell), Ctrl+Shift+Alt+P / N (cells above / below), Ctrl+Alt+R (all). The Quarto extension is no longer installed with Octavo; if it is installed, its own
  buttons are used and Octavo's stay hidden (disable it to have only Octavo's).
- **A Priorwork mark no longer stops the PDF.** `@PRIORWORK:<DOI>` (a key with `/` in it) not yet in the
  `.bib` shows as "key?" like any missing key, instead of Typst stopping on a missing label.
- **`octavo bib tidy` finds Priorwork marks by their DOI** in the linked collections and plans to add those
  works to the main collection (the add list says which mark it was). A cited key that is not found but
  has a close key in Zotero (`hofstede1990` / `hofstede1990a`) is shown with that key as a likely typo. The
  local copy of the library is read again once, to learn the DOIs.

## 0.7.4

- **One settings file shared with Priorwork and Refolio:** `~/.config/refolio/env` (the same place on
  every system). The AI's address and model are read from it when neither `octavo.config.py` nor
  `OCTAVO_AI_URL` / `OCTAVO_AI_MODEL` give them; an AI key never is. `octavo bib login` now keeps the
  Zotero key there, changing only its own two lines; the key saved by earlier versions in
  `~/.config/octavo/zotero.env` is still read. `octavo doctor` says where each setting comes from, and
  warns about a file others can read.
- **Scanned PDFs through Refolio.** With Refolio 0.1.6 or later installed, `octavo ai run ocr` on a PDF,
  and a task such as `summarize` given a PDF with no text, read it with `refolio text`: the PDF's own
  text, else NDLOCR-Lite, else the AI on this machine Octavo chose. A file in `refs/private/` with an
  AI elsewhere is read by NDLOCR-Lite alone. Without Refolio nothing changes.
- **A + button to add a linked Zotero collection** (and to choose the main one) on those rows of the
  sidebar's Literature section, also when some are already chosen.

## 0.7.3

- **Revising, in passes: `octavo revise`.** One list of the places to reread in a manuscript: where a
  rule's `Flag:` or `Count:` matches, usage notes whose word appears, long sentences, the same ending or
  opening again and again, an abbreviation used before it is defined, a variant spelling from
  `notes/writing/terms.csv`, the paragraph plan, questions for the author, numbers typed in, and a
  translation that is behind. Each run is a pass, recorded in `docs/<name>/revise.json`: what is new is
  marked, `--fine` hides a place that needs no change until its sentence changes, and a place that goes
  away when you edit its paragraph counts as fixed. `--print` hands the AI the rules to check, a few at a
  time, with the paragraphs changed since the last pass; `octavo ai run revise` sends those passes to a
  local AI one by one, and `proofread` now sends the writing rules too. In the sidebar: **Revising**
  under each manuscript.
- **Writing rules say when and where they apply.** `Stage: revise` (only when revising) and `Stage:
  lookup` (only where the word appears) keep the drafting instructions short; `Scope:` (down to the first
  or last sentence of a paragraph), `Section:` per entry, `Count: … per paragraph > N`, `Id:` (a heading
  can change without breaking `writing_off`), `Replaces:` (a pack replaces an entry of the pack it
  extends), and any number of `Good:` / `Bad:` examples. A paragraph may name two kinds:
  `<!-- para: <kind> + <kind> | … -->`.
- **Improving the packs.** `octavo writing --check` checks them, and tries each `Flag:` on its rule's own
  examples (with `--pack-dir`, outside a project); `--stats` adds up, rule by rule, how often revising
  found, fixed and dismissed it; `--harvest <git version>` lists the sentences you rewrote since then,
  for the AI to propose rules from (`octavo ai run suggest-rules`). Octavo never writes to a pack.

- **Keep a writing pack's version.** `writing: ['academic-en@v1']` reads the pack as it was at that git
  tag, so a project keeps the same rules while the pack goes on changing; moving on is writing `@v2`.
  A project's own additions to the pack still layer on top. `octavo writing` lists each pack's versions.
- **Set tasks for an AI: `octavo ai`.** Proofread a passage, summarize a paper or a report, or transcribe a
  scan (OCR) with any server that has the OpenAI-compatible chat API: Ollama, LM Studio, llama.cpp or vLLM
  on your machine, or a cloud API. Set it with `ai_url` / `ai_model`, or `OCTAVO_AI_URL` /
  `OCTAVO_AI_MODEL`; a key comes only from `OCTAVO_AI_KEY`. Each task is a template,
  `templates/ai/<name>.md`, so you can change one or add your own. The answer is written to a file of
  its own, and the manuscript is never changed. What is in `refs/private/` (`ai_private`) is sent only to
  an AI on this machine. In VS Code: **Ask the AI** on a file or the selected lines.

- **One manuscript in two languages.** `octavo new paper <name> --lang en` on an existing paper (or **Add an
  English / Japanese Version** under the document in the sidebar) puts `<name>.en.md` beside it, as a
  document of its own (`<name>.en`, its own PDF). The main manuscript can be in either language. It shares
  the analysis, figures, tables, bibliography and labels, and takes the output settings from the main
  manuscript. `octavo translation` matches the two section by section, by label or else by order, and
  shows references, citations and `{{values}}` that one side lacks and which side changed since the two
  were last matched (`--mark`, kept in `docs/<name>/translation.json`). `--print` gives an AI what it
  needs to bring a section in line, and `octavo check` notes what is out of step. The sidebar lists the
  sections with their state. A figure saved as `trend.en.png` is used by the English manuscript in place
  of `trend.png`.

- **The files a whole project shares are in English.** `AGENTS.md`, `README.md`, `.gitignore`, the
  comments in `octavo.config.py`, `data/raw/README.md` and `requirements.txt` are written in English
  whatever the project's language, which is now the manuscripts' language (and the Zotero collections
  `bib tidy` makes are named in the first document's). A project made with the Japanese files keeps them;
  Update in the sidebar (`octavo migrate --rules`) replaces the Japanese sections of `AGENTS.md` with the
  English ones. Overrides kept in `~/.config/octavo/templates/project/ja/` still apply to Japanese projects.
- **`refs/private/` stays out of git.** New projects' `.gitignore` leaves it out, for material that
  must not be shared: PDFs of papers, licensed codebooks, manuscripts sent for review.

- **A citation key missing from the `.bib` no longer stops the PDF.** Typst refused to typeset a
  document that cited one entry not yet in the `.bib`. The PDF is now made with the key shown as `key?`,
  the build warns, and `octavo check` still counts it as an error.
- **The sidebar's literature actions no longer open a terminal.** Pulling the `.bib` from Zotero and
  checking the citations run in the background with their progress in a notification; the details go to
  the Octavo output panel, with a button to show it.
- **Tidying the main Zotero collection sorts it by section.** `octavo bib tidy` (and the sidebar's
  Tidy the Main Zotero Collection) puts each cited entry into a collection under the main one for the
  section that cites it (`01 Introduction`, numbered in the manuscript's order; one collection per
  manuscript when there are several). Entries cited nowhere are no longer taken out of the main
  collection: they move into its `Not cited` collection (`非引用文献` in a Japanese project) and stay in
  the `.bib`. Octavo makes these collections and deletes the ones it made once they are empty; collections
  you made are left alone. The ones it made are recorded in `zotero-collections.json` beside the `.bib`
  (keep it in git). `bib tidy --json` now gives `sort`, `uncited`, `create` and `delete` instead of
  `remove`.

## 0.7.2

- **Data shared between projects, and data management as a whole.**
  - A project can declare data in another project or folder as a named input:
    `'inputs': {'prep': '../survey-prep'}` in `octavo.config.py`. A `.qmd` reads it with
    `ov_input("prep", "data/derived/panel.parquet")` (R and Python), and `deps` takes
    `'prep:data/derived/panel.parquet'`, so a change there reruns the analysis. Nothing is copied and no
    `.qmd` holds a `../` path. Where the folder differs by machine, set `OCTAVO_INPUT_PREP`.
    To get `ov_input()` in an existing project, bring the helper up to date (`octavo migrate --helper`, or
    the sidebar).
  - `octavo data inputs` lists the inputs: where each is, whether it is there, its commit, and, when it is
    an Octavo project, which of its analyses are stale. Octavo only says so; it never runs another project's
    analysis.
  - `octavo data hash` records the fingerprints of the input files listed under `deps` (and the other
    side's commit) in `data/HASHES.json`; `octavo data status` and `octavo check` compare them.
  - A replication package takes input files into `inputs/<name>/` only with `--with-raw-data`. Their
    fingerprints, and the other project's analysis as a record of where the data came from, always go in.
    The package also shows how large `data/derived/` is.
  - **A `deps` entry that matches no file is reported** by `octavo analysis` and `octavo check` (a misspelt
    name, a file not made yet, a fresh clone without data). Until now it was silently treated as no input.
  - `octavo check` no longer rereads every data file each time: a file whose size and modification time
    have not changed is not read again. `octavo data status` still reads everything.
  - `'data_hash_derived': False` keeps `data/derived/` out of `data/HASHES.json`, for projects where
    "contents differ" after every rerun is only noise.
  - The guide (4.8) and the reference (6.8) have a section on data: what goes where, what is in git, what
    is recorded instead.

- **Writing support, from writing two papers with it.**
  - `octavo writing … --section-only` prints only the files for the section, without the rules and phrases
    read for every section. Read everything once; after that, moving to another section costs about half.
    The project's AGENTS.md says so (`octavo migrate --rules` brings it to an older project).
  - A rule may carry `Flag:` lines, each a regular expression (`Flag: \\beffects?\\b`), for rules that can
    only be checked where a word appears. `octavo writing --for DOC --flags` lists the matching lines rule by
    rule. They are places to reread, not errors: `octavo check` gives the count and never fails on it.
  - `<!-- para: + -->` continues the mark above it: one claim written over two or three paragraphs, or a
    paragraph that goes on after a table, no longer shows as "no kind".
  - A phrase entry with `Repeat: yes` is a kind that normally follows itself (one point of the literature per
    paragraph); the outline no longer notes the third in a row.
  - A phrase file with `entries: sentences` (an abstract: its entries are the sentences of one paragraph)
    stops the outline asking that section's paragraphs for a kind.
  - A mark above a quotation (`> **H1.** …`) shows its first sentence without the `>`.
  - **A heading that says what its section argues no longer loses the section's rules.** "Adding Capacity
    When the Volume of Work Rises {#sec-literature}" has none of the words a literature section is known by,
    so `octavo writing --file … --line …` printed only the rules for every section, without a word. The
    heading's label now names the section (`{#sec-literature}`, `{#sec-intro}`), and when a heading names
    none, the command says so.
  - `octavo outline DOC --paragraphs --contains` puts the `Contains:` line of each paragraph's kind under it,
    to check the paragraph against; `--lines 60-120` keeps one stretch of the manuscript.

## 0.7.1

- **The sidebar has a Literature section** in place of "From Priorwork" and the five bibliography rows in
  Tools. **Zotero**: the main collection and the linked ones, one row each (the collection's name first, its
  parents after it, so a long path does not hide the name), the web API key if needed, pull, tidy and check.
  **Priorwork**: the workspace (or a row to choose one), asking for a survey, what arrived, and every request
  sent (folded, with a count; it used to show the last five only). Zotero rows no longer sit under Priorwork.
- **Zotero, more dependable.**
  - `bib pull` gives the same citation keys whichever way Zotero is read: the local API now uses pinned keys and
    the requested format (biblatex) like the web API. With Better BibTeX installed, a failure stops with the
    reason instead of quietly switching to the local API, whose keys could differ. An empty collection is no
    longer taken for a failure.
  - The local API read only part of a collection of more than 100 items with attachments or notes; it now reads
    every page.
  - A busy Zotero web API (429, 5xx) is tried again, waiting as it asks.
  - Collections in Zotero's trash (deleted in the desktop app, trash not yet emptied) and those under them
    no longer count: `bib tidy` had been planning to take entries out of deleted subcollections.
  - A pull that brings no entries leaves a `.bib` with entries as it is.
  - `bib tidy` reads only the main and the linked collections; it no longer searches the whole library for a
    cited work found in neither (`octavo bib tidy --library` still does). It keeps a copy and, after the first
    run, reads only what changed. On a lecture library of 3,357 items the plan took 195 s, past the sidebar's
    limit, which then failed with an empty reason; the sidebar now waits up to 10 minutes and shows the reason.
- **Forms of Japanese works can be added or changed.** The three forms are now parts in
  `templates/citations/japanese-forms.json`; `japanese_citation_forms` in `octavo.config.py` adds forms (`base`
  plus the parts to change) or changes parts of a built-in one, and the sidebar lists them with a sample. Only
  the reference list follows the form.
- **The `standard` form uses full-width brackets for Japanese works:**
  山田太郎・田中花子（2020）「題」『誌名』12（3）: 1–20. (was `(2020)` and `12(3)`). Rebuilding a Japanese document
  with the default form changes its reference list accordingly.
- **`slide_level` and `slide_deeper_headings`.** Which heading level is one slide (`slide_level: 3` = `###`;
  unset, the manuscript decides as before) and whether headings below it are subheadings (default) or slides
  of their own. They apply to lecture notes, decks and Beamer, in the config, the front matter or the sidebar.
- **A rules section you edited no longer counts as an update.** The sidebar's count (and `octavo migrate --json`)
  includes an `AGENTS.md` section only when it is exactly a version Octavo shipped; an edited one is mentioned
  instead. `octavo migrate --rules` still offers to replace it, showing the difference first.
- **Octavo's PDF viewer opens any PDF**, and "Preview This Typst File" uses it: the PDF opens beside the `.typ`
  file and reloads every time `typst watch` rewrites it. LaTeX Workshop is no longer needed or suggested. For
  other PDFs, choose **Octavo PDF Viewer** under "Open With…"; the usual way of opening PDFs does not change.
- **`octavo migrate --helper` brings `analysis/octavo.R` and `octavo_helper.py` up to date.** A project keeps the
  copy it was made with. Only a copy identical to a version Octavo shipped is replaced; one you edited is left and
  reported. Plain `octavo migrate` says when a helper is older.
- **Tools → Bring This Project Up to Date** in the sidebar does what `octavo migrate` does in the terminal: it lists
  what can be updated (manuscript locations, notation, the rules file, the analysis helper), shows what would
  change in the output panel, and runs the one you pick. `octavo migrate --json` is the list it reads.

## 0.7.0

- **Prose edits reach the HTML without running the analysis**, if you turn on `octavo.qmdPreviewOnSave`
  (off by default). Run the analysis once with it on, and from then a save that changed only the prose
  updates the HTML with the code's kept results. A change to a chunk, the front matter or a watched input
  runs nothing and says to run the analysis. On the command line: `octavo analysis run --keep-cache`, then
  `octavo analysis prose <qmd>`. A Python `.qmd` needs `jupyter-cache`, now in new projects'
  `requirements.txt`; add it to older ones.
- **`octavo bundle` no longer deletes folders it did not make.** The work folder was named after the output and
  removed first, so `octavo bundle --replication` deleted an existing `replication/`, `--out data.zip` deleted
  `data/`, and `--dir --out .` deleted the project. Zips are now built in a temporary folder. `--dir` makes its
  folder again only if it holds nothing but the files Octavo wrote there; otherwise it stops, so a folder from an
  older version stops once (move it or choose another `--out`). A file that is not a zip is not overwritten.
- **A replication package is now in English by default** (`--lang ja` keeps Japanese; its README used to follow
  the project's language). The Japanese lines of each `.qmd`, `.R` and `.py` under `analysis/` go into translation
  files, and what you or an AI fill in is applied to the package; Octavo does not translate. The package's settings
  lose their Japanese comments, and other files with Japanese left in them are listed.
- **`octavo.R` and `octavo_helper.py` are in English**, including their error messages, in new projects. A project
  keeps its own copy; an older Japanese copy in a package is listed for translation like any other script.
- **`--verify` runs the package itself** in a temporary folder and compares the values with the record, so it finds
  a file the analysis needs that did not go in. With `--standalone` it also runs the rewritten `.qmd` files. If only
  `data/raw` is missing it says so. If nothing could be checked it fails, and a failed check makes no zip.
- **The package's README gives real steps**: commands to install the recorded package versions, and the analyses
  in the configured order, with manual ones listed apart. `_quarto.yml` now goes in the package.
- **"Save All" updates the HTML of every `.qmd` saved**, in whichever project it belongs to.
- **Replication packages carry `renv.lock` and `requirements.txt`**, so the package versions travel with the
  analysis.
- **`octavo bundle --replication --standalone`**: a replication package whose `.qmd` files do not need
  Octavo's helpers, for readers who do not know Octavo. `ov_value()` prints the value, `ov_figure()`
  becomes `ggsave()` or `savefig()`, `ov_table()` writes a CSV. Calls it cannot be sure of are listed with
  the reason and left as they are, and a `.qmd` with any left keeps loading the helper, so the package
  still runs. Your project's own `.qmd` files are not changed.
- **The `.qmd` HTML view opens when you expect it.** A `Quarto Preview` terminal left open no longer
  keeps it closed: only Quarto's own preview page does, so a preview you cannot see (over a Remote
  Tunnel, for example) no longer takes this view away as well. If there is no HTML yet, the view says
  so instead of not appearing. Finishing a run opens the view if that `.qmd` is on screen, even if you
  closed the view earlier. Closing the `.qmd` tab and opening it again brings the view back.
- **Show the HTML**: a new button in the `.qmd` title bar (`octavo.showQmdHtml`) opens the view
  whatever stopped it from opening by itself.
- **The "references missing" warning in the status bar can be acted on.** Clicking it used to run a
  build. It now lists the missing keys (choose one to go to its citation) and the ways to fix them:
  pull from Zotero, tidy the main collection, or open the `.bib`.
- **The table of contents of the HTML view works with Japanese headings.** Links within the page whose
  target is not plain ASCII now jump to their section.

## 0.6.12

- **A page on writing support** (<https://yoshida-kd.github.io/octavo/writing/>): making a pack of
  writing rules and phrases, writing its files, choosing what each manuscript reads, paragraph plans,
  checking them, and what to do when nothing comes out. The guide's chapter on writing rules now
  points there, and the reference's is a short specification with the JSON shapes.
- **The web pages' header and footer**: the header has the three guides (Guide, Course materials,
  Writing support) at the right, then a GitHub icon and the language; the footer lists every page.
  The lecture-notes page is now called "Making course materials" (same address).
- **`octavo writing`: a paragraph kind is taken only from files the manuscript uses.** A kind named
  with `--kind` or in a `<!-- para: -->` mark whose file has another `applies` or `lang`, or is in
  `writing_off`, is left out with a warning, and `octavo outline --paragraphs` marks it "a kind this
  manuscript does not use" (it used to print it, and to look for its frames).
- A pack's `extends` naming no pack is reported by `octavo writing` and `octavo check` even when no
  packs are chosen; `writing_off` takes a file name alone (`results`); `Contains:` in a phrase entry is
  `contains` in `--json`. Japanese messages: 「不明な節」「不明な種類」「本文がまだない」.

## 0.6.11

- **Fewer false repeats in `octavo outline --paragraphs`.** A phrase-bank line counts as used only
  when every word outside 〈 〉 appears in order within one sentence (`〈A / B〉` means one of those
  words), and only lines from the heading's own section are looked for.
- **Several paragraphs of one kind in a row are fine.** The outline notes only the third in a row.
- **Questions for the author.** `<!-- ask: … -->` comments, left where a number or a source is
  missing, are listed by `octavo outline --paragraphs` and shown as a warning by `octavo check`.
- **Rules for what a figure or table shows** in the project's AGENTS.md (figure over table, no
  crowding, labelled axes and direct labels, no raw statistics output). `octavo migrate --rules`
  brings them into an existing project.

## 0.6.10

- **Planning paragraphs.** A mark directly above a paragraph, `<!-- para: <kind> | <its claim> -->`,
  names its kind (an entry of the phrase bank) and the one sentence it claims; a mark alone is a
  paragraph not yet written, so the plan of a section can be written first. The marks never reach
  the output.
- **`octavo writing` reads the mark.** `--file … --line …` on a marked paragraph prints the rules as
  before and only that kind's phrases; `--kind` names kinds directly; `--json` gives each phrase
  line's position (`open` / `body` / `close`).
- **`octavo outline <document> --paragraphs`** lists each paragraph's kind, claim and first sentence,
  so the plan and the text can be compared, and marks paragraphs without a kind, misspelt kinds,
  marks with no text yet and a phrase-bank line used twice under one heading.
- The phrase bank is now introduced as "frames to draw on where they fit; most sentences need none"
  (it said "prefer these phrasings", which led to sentences added only to use a frame). New projects'
  `AGENTS.md` says the same and explains the paragraph marks (`octavo migrate --rules` for an older
  project).

## 0.6.9

- **The documentation, regrouped around the extension.** The guide is now for people working in
  VS Code: buttons, menus and what to write in the manuscript, with no terminal commands. Installing
  has a page of its own (Linux, macOS, Windows), as do lecture notes and the quick guide. Every
  command and setting moved to a new **reference**, written for AI assistants; for anything the
  extension has no button for (an anonymous version, a package for a journal, a template to change),
  the guide says to ask the assistant.
- **`octavo docs`** prints that reference from the installed Octavo, section by section
  (`octavo docs 3.8`, `octavo docs posters`, `octavo docs --search slides_select`), so an assistant
  can look things up for the version you have, without the web. New projects' `AGENTS.md` tells it
  to (`octavo migrate --rules` adds it to an older project's).
- **`octavo.R` is found when you run one chunk.** The first chunk of a new R `.qmd` now looks for
  `octavo.R` beside the `.qmd` and in `analysis/`: rendering runs in `analysis/`, but Run Cell in
  VS Code runs in the project folder, where `source("octavo.R")` failed. A `.qmd` written before
  keeps working when rendered; change its line to the new one to run its chunks on their own.
- **A chunk run on its own records no values.** With `octavo.R` now found from Run Cell, `ov_value()`
  there would have written `assets/values/values.json`, whose values win over the rendered ones of
  the same name. Outside a render it now prints the value and records nothing (the Python helper
  likewise outside Quarto); `options(octavo.values = "<qmd name>")` still writes.
- **igraph (and quanteda.textplots) on Linux.** Posit Package Manager's igraph needs the GLPK
  library when it loads, and a bare Ubuntu / WSL does not have it, so igraph installed but would
  not load. `octavo setup` now installs `libglpk-dev`; `octavo doctor` has a *system libraries* row
  (the extension offers Set up when it is missing); an analysis that fails with "cannot open shared
  object file" names the apt package to install.
- **Writing rules in packs.** A pack is a folder of rules and phrases (`~/.config/octavo/writing/<pack>/`
  or `notes/writing/<pack>/`), with an optional `pack.md` whose `extends` brings in a more general pack.
  Choose the packs, most general first, with `writing` in `octavo.config.py` or `writing:` at the top of
  a manuscript (it wins for that manuscript); where two disagree, the later one wins. `writing_off`
  turns single entries or files off. Files sitting directly in `rules/` and `phrases/`, as before, are a
  pack called `local` and keep working.
- **Phrases per section.** A file's `section:` (abstract, introduction, literature, theory, design,
  results, discussion, conclusion, appendix, or one a pack adds) says when it is read.
  `octavo writing --for DOC --section results --print` prints what applies there, layered; with
  `--file F --line N` the heading above the line picks the section. The project's `AGENTS.md` now tells
  the AI assistant to run this before writing (`octavo migrate --rules` updates an older project's).
  `octavo check` warns about unknown pack and section names.
- **Writing rules in the sidebar.** Each manuscript shows its packs, their files and entries (right-click
  to turn one off for that manuscript), *Choose the Packs…*, and *Show the Rules for Where the Cursor
  Is* (also in the editor's right-click menu).

## 0.6.8

- **Less scattered project folders.** A new project keeps its bibliography in `literature/literature.bib`
  (`bib_file` in `octavo.config.py`), next to `literature/priorwork/` where Priorwork delivers — one
  folder for everything about the literature. A project from before keeps `literature.bib` at its root
  and nothing changes for it (move it and edit `bib_file` if you like). Writing rules and the phrase bank
  go in `notes/writing/rules/` and `notes/writing/phrases/`; an older `writing/` folder is read too, and
  a file of the same name in `notes/writing/` wins.
- **Lecture notes: the appendix comes after the references, and is a PDF of its own.** A heading
  with `{.appendix}` used to put the appendix between the text and the references, with the
  page numbers running on. Now the handout is text, references, appendix; the appendix's pages
  are numbered A-1, A-2, … from 1, and it is also made as `<name>-appendix.pdf` (the handout and
  the per-session handouts leave it out). Papers number the appendix's pages A-1, … too, whether it
  is a PDF of its own or follows the text. To go back: `appendix_separate: false` keeps it in one
  PDF, `appendix_after_references: false` restores the old order (text, appendix, references).
- **`lang` per document.** Write `lang: en` at the top of a manuscript and that document is typeset
  in English (references read "Section 2", "Table A1"; the citation locale, the reference list's
  heading and the LaTeX class follow) in a Japanese project, or the other way round.
  `reference-section-title:` and `csl_locale:` work at the top of a manuscript too.
  `octavo new paper <name> --lang en` starts from the English templates (and writes `lang:`);
  adding `--appendix` or `--tex` later follows the manuscript's own `lang`.
- **`octavo fmt`** puts manuscripts one sentence to a line: it joins lines broken in the middle of a
  sentence and breaks a Japanese line after each 。 (never inside 「」 or （）, code, tables, math
  or comments). It shows the changes; `--apply` writes them (git clean, or `--allow-dirty`).
  `octavo check lint` lists the lines broken mid-sentence.
- **Tables from the analysis**: `ov_table()` takes `groups` (a bold heading row across the columns,
  rows under it indented), `indent` and `size` (points); the note is left-aligned; the table no
  longer inherits the body's justified text; an empty column heading is written `[]` instead of
  `[**]` (Typst warned "no text within stars" for every table).
- **Slides count figures and tables straight through** when their sections show no number (a deck
  with `slides_numbering` unset) unless the document also makes the handout, whose numbers the deck
  follows. `crossref_numbering: 'section'` brings the old numbers back. A figure or table with
  neither a caption nor a label is no longer counted.
- **A failed Typst build shows the `error:` first**, not the end of the output (where warnings
  about fonts of other systems could hide it).
- An empty abstract (nothing, or only a comment) no longer prints the "Abstract" heading.
- **`octavo data track data/raw/<file>`** lets git take a file under `data/` (it adds the `!` lines
  to `.gitignore`).
- **Sidebar, From Priorwork**: shown whenever the project is connected (a workspace or a Zotero
  collection is set), with rows for the Priorwork workspace, the main and linked Zotero
  collections and the Zotero key, and each survey saying which collection joins it to the project
  (main, linked or not yet).

- **A paper's title, authors, affiliation, e-mail and date come from the top of the manuscript**
  (`title:`, `author:`, `institute:`, `email:`, `date:`) instead of being written again in
  `main.typ`; `--anonymous` leaves out the authors, affiliation and e-mail. A `main.typ` made by
  0.6.7 that still names them keeps working (what it writes wins); one that shows the placeholders
  ("Title of the Paper") should lose those lines — or be remade: rename it and
  `octavo new paper <name>`.

## 0.6.7

- **A main Zotero collection and linked ones.** `zotero_collection` is the project's main collection
  (what goes into `literature.bib`); the new `zotero_linked` names collections that only feed it —
  one per literature survey, say — and never go into the `.bib`. Both are chosen from the sidebar.
- **`octavo bib tidy` keeps the main collection to what the manuscripts cite.** It lists the papers
  cited but not in the main collection (and the linked collection each is in — or, for one in none of
  them, where it is in the whole library) and those in it that nothing cites. With `--apply` — and only when the project sets `'zotero_write': True` — it adds and
  takes out entries through the Zotero web API (the key needs write access). It changes only which
  collections an entry is in, never deletes or edits one, and never takes out an entry whose citation
  key is not pinned. In the sidebar: **Tidy the Main Zotero Collection**, with the plan to untick.
- **`[-@key]` citations are counted** by `octavo checkbib` / `check` and the editor's diagnostics.
  A citation that leaves out the author's name was missed, so a missing key there went unreported.
- The request copied for Priorwork now asks for each survey's own collection, to be linked.
- **Papers number straight through**: Figure 1, Table 2, Equation (3), and A1, A2, … in the
  appendix. Lecture notes, slides and posters keep numbering by section (Figure 2.1). A paper
  that should keep the old numbers: `crossref_numbering: 'section'` in `octavo.config.py` or at
  the top of the manuscript.
- **A paper's appendix is its own PDF** (`build/pdf/<name>-appendix.pdf`), typeset whenever there
  is an `appendix.md` (no `--appendix` needed); references between the two are written as
  numbers. `appendix_separate: false` puts it after the text instead.
- **A paper is laid out after LaTeX**: jsarticle for Japanese, article (11pt) for English — the
  page, headings, title block and abstract — and page 1 shows its length (characters or words,
  without and with notes, the abstract's, the figures and tables). The layout is `article.typ`,
  written by `octavo build` every time; a new paper's `main.typ` holds only its title and authors.
  A paper made before keeps its `main.typ` and looks as before; `octavo template diff
  paper/ja/main.typ` (or `en`) shows the new one.
- **Reference lists read better** in papers, handouts and slides: a hanging indent, no stretched
  spaces, a little room between entries, and English quotation marks in a Latin face in a
  Japanese document. On slides the list is in small type.
- **`slides_bibliography` for every deck, per document**: `slide`, `off`, `sheet` (an A4 PDF of
  the deck's references beside it) or `both`. Lecture decks still get the slide and talks none by
  default; `true` / `false` keep working.
- **Slides to hand out** (`slides-handout` in `outputs:`): the same deck without what is marked
  `.screen-only` and with what is marked `.no-screen`, in `build/slides-handout/`.
- **R packages for a `.qmd` run from Quarto's Preview**: in VS Code, opening or saving an R
  `.qmd` checks for packages it uses that are not installed and offers to install them
  (`octavo analysis missing|install <qmd>`; `octavo.checkRPackages` turns it off).
- **Writing rules and a phrase bank for your AI assistant**: Markdown files in `writing/rules/`
  and `writing/phrases/` (or `~/.config/octavo/writing/`), listed by `octavo writing`; the
  project's `AGENTS.md` asks the assistant to follow them.
- The project rules ask the AI assistant to write one sentence per line (and the example
  manuscripts do); `octavo migrate --rules` brings an existing project's AGENTS.md up to date.
- `nocite:` at the top of a manuscript now reaches the bibliography (it was dropped).
- **Writing from Priorwork arrives in `literature/priorwork/`** (the text and a manifest). `octavo
  priorwork` lists it, `octavo priorwork resolve` replaces `@PRIORWORK:<DOI>` with the `.bib` key
  once the paper is in Zotero and pulled, and `octavo priorwork link` adds the survey's Zotero
  collection to `zotero_linked`. The sidebar's **From Priorwork** does the same and copies a request
  for your AI assistant; the project's `AGENTS.md` says how to bring the writing into the manuscript
  (propose, wait for the answer, keep the citations, never edit the inbox). `octavo check cites`
  lists Priorwork's marks apart from other missing keys, and `@{…}` citation keys are now counted.
- **Priorwork's cards on `[@key]`**: resting the cursor on a citation shows the paper's card from
  the surveys that included it (question, findings, and whether it was checked in the full text);
  `octavo check cites` notes cited papers not read in full.
- **Requests to Priorwork without the clipboard**: with `octavo.priorworkWorkspace` set, **Ask
  Priorwork for the Literature** writes the request into the Priorwork workspace
  (`.priorwork/requests/`), and **From Priorwork** shows whether it was received, done or declined
  (`octavo priorwork ask|requests`).

## 0.6.6

- **The `.qmd` HTML view follows the cursor**, like the PDF preview: it looks for the start of the
  line you are on (a line of code inside a chunk, or the text of a paragraph or heading) in the
  rendered page and scrolls there, falling back to the heading above. Code folded closed by
  Quarto is skipped, and the page does not move when the spot is already in view. The setting is
  the same `octavo.previewFollowCursor`.
- **Search the text of the preview and of a `.qmd`'s HTML view.** Click in the view and press
  Ctrl+F (Cmd+F on a Mac): VS Code's find box opens for the PDF's text (every page) and for the
  analysis's HTML. Before, neither view could be searched.
- **R packages that need compiling now install on a plain Ubuntu / WSL.** When R's package
  source is not set, Octavo used to take CRAN's own server, which on Linux hands out source only
  (quanteda, igraph and the like need a compiler and development libraries, which a fresh WSL
  Ubuntu lacks), so `octavo env` and the automatic install for a failing `.qmd` stopped with
  "could not install". It now takes Posit Package Manager on Linux (ready-made packages; renv
  turns the URL into the one for your Ubuntu, and `renv.lock` keeps a URL that works on a Mac too)
  and falls back to CRAN's cloud mirror when that is unreachable or the system is not Linux. A
  source you have set yourself is left alone.
- **`octavo doctor`** says, on Linux, when R's package source is one that compiles everything,
  with the line to put in `~/.Rprofile`.
- When an R package cannot be installed, Octavo no longer says only "not on CRAN?": on Linux it
  points at compiling (ready-made packages from Posit Package Manager, or
  `sudo apt install build-essential gfortran libglpk-dev libxml2-dev`) and shows the end of R's
  output.

## 0.6.5

- **A quick guide** (`/quickstart/`, `/ja/quickstart/` on the web page): install, make a
  project, write, build, check and the AI assistants, in one short page with the terminal
  steps folded. The web page's top is simpler (a short lead, a one-line install band, the
  diagram and the sample, the features), and its home links to the quick guide.
- On Linux, `octavo setup` no longer installs the system `python3`: uv brings the Python that
  `octavo` and a project's `.venv` use (checked with no system Python on the path:
  `uv tool install`, `octavo env` and a Python analysis through Quarto all work).
- The Japanese guides' footer is Japanese, and a settings table in the lecture-notes guide
  that had been split across two lines is whole again.
- **The Zotero collection is a setting.** `zotero_collection` in `octavo.config.py` names
  the collection `octavo bib pull` fetches the `.bib` from, so it is no longer typed each
  time (`--collection` still overrides it). **Choose the Zotero Collection** in the sidebar
  picks it from Zotero's collections (`octavo bib collections --json`), with a way to reload
  after making one in Zotero, or to type the name when Zotero is not running there.
- **Ask Priorwork for the literature.** Right-click a paper in the sidebar → **Ask Priorwork
  for the Literature** copies a request, with the manuscript's path and the Zotero
  collection, to paste into the agent's chat in your Priorwork workspace. Priorwork reads
  the manuscript and writes the draft of the literature review with `[@key]` citations from
  the project's `.bib`.
- **Zotero's collections are a tree.** `zotero_collection` takes a path (`'Research / Make
  or buy'`; a name alone still works when it is used once), `octavo bib pull` also fetches
  the collections under it (one `.bib`, each entry once), and the sidebar's list is shaped
  like Zotero's. So several Priorwork surveys for one paper can each use a collection under
  the project's.
- **Several collections, and the Zotero web API.** `zotero_collection` can be a list, so a
  survey on a topic can serve several papers (and a paper several surveys); the sidebar's
  picker lets you check any number of collections. Where Zotero does not run (a server over
  SSH), `octavo bib pull` and the picker read the Zotero web API: `octavo bib login` (or
  **Use the Zotero Web API (API Key)…**) keeps the key in `~/.config/octavo/zotero.env`, and
  the citation keys come from Better BibTeX's pinned keys.
- **Choosing collections goes folder by folder**: only the top folders are listed, choosing one
  opens it, and you mark the collections to use (with "Up", "Mark this folder" and a search over
  all folders). **Ask Priorwork for the Literature** can also ask to use surveys already in
  Priorwork for the paper.

## 0.6.4

- **R packages a `.qmd` uses are installed for you**, including a `.qmd` brought in from
  elsewhere: `octavo env` now installs every package the project's `library(x)` / `x::f()`
  use that is missing (before, only the first `octavo env` did, through `renv::init()`), and when
  an R `.qmd` fails while running, Octavo installs what it uses and is missing and runs it once
  more. Both record the additions in `renv.lock`. A package not on CRAN is named, with the
  command to install it yourself.
- **Projects with only `.qmd` files.** For a report or an assignment written entirely in
  Quarto, the `.qmd`'s output (beside it, as always) is the result. With no manuscript,
  `octavo check` and `octavo build` no longer fail as long as there is a `.qmd`.
- The New project form in VS Code listed pre-`docs/` paths; fixed.
- Fixed: Quarto's `analysis/.quarto/` folder went into git (the ignore line only matched the
  project's top folder), and the replication package carried Quarto's `<name>_files/` and the
  HTML beside each `.qmd`. Projects made before keep their `.gitignore`: change `/.quarto/` to
  `.quarto/` there by hand.

## 0.6.3

- **Whether an analysis is out of date is decided by its contents.** Switching git branches
  and back, a pull or a fresh clone no longer makes an unchanged `.qmd` stale.
  `octavo analysis mark-fresh <qmd>` records one as up to date without running it (for a
  `.qmd` that fetches raw data and must not run twice). The guide shows how such a `.qmd`
  ends as a success when the data is already there (`knitr::knit_exit()`).
- The preview's "out of date" bar can be hidden until something else changes, has
  **Mark as up to date**, and says differently when only a manually run analysis changed.
- **The preview follows changes made on disk** — by an AI assistant or another tool — not only
  saves in the editor, and an editor without unsaved edits is reloaded from disk; if the
  manuscript also has unsaved edits, it says so and offers to compare or to load the file on
  disk. The rules `octavo init` writes ask AI assistants to edit
  manuscripts through the editor, not by rewriting the file from the shell.
- **A slide that does not fit goes on over a slide titled "Title (cont.)"** instead of an
  untitled page, and `octavo build` says so (a `\newslide` chooses where it breaks). Slides that
  fit are not touched; an untitled slide that does not fit is reported.
- **`octavo migrate --syntax`** rewrites the older notation (`::: {.session}`, `::: {.slide}`,
  `.handout-only`) into `\session{…}`, `\newslide` and `.no-slides`, keeping the rewrite only if
  every output stays the same. **`octavo migrate --rules`** brings Octavo's sections of
  `AGENTS.md` up to date and shows the difference.
- `\newslide` under a `#` heading that is itself a slide continues its title
  ("Title (cont.)"); with no title to continue it makes an untitled slide rather than one titled
  "(cont.)" alone.
- An empty list item (`- `) right under a heading no longer turns the heading into
  "### Title" one level up (pandoc read the `-` as the heading's underline).
- The A4 handout has space above and below figures and tables, and between a figure and its
  caption (jsarticle's `\intextsep` and `\abovecaptionskip`).
- `octavo check` knows the output names (`.pdf-only`, `.word-only`, …), and no longer says a
  block right after `\newslide`, `\session{…}` or `\newpage` is not read as a block.
- `octavo migrate --allow-dirty` goes ahead with uncommitted changes; without it, the message
  says what to run next.
- **"Handout only" is written `.no-slides`** in the guide, the examples, the snippet and the rules
  `octavo new` adds (it shows in the PDF, Word and LaTeX); `.pdf-only` is for the PDF alone. The
  older `.handout-only` still works and means the same in lecture notes. The rules also say which
  heading level makes a slide.

## 0.6.2

- **One kind of document: what it makes is chosen at its top.** A manuscript lives in
  `docs/<name>/<name>.md` and says what to make with `outputs:` — `pdf`, `word`, `tex`,
  `slides`, `beamer`, `script` (`pdf` when not written). The PDF's layout is the `main.typ`
  beside the manuscript if there is one (a paper), otherwise Octavo's built-in one (the A4
  handout). `sessions: true` marks a manuscript made of class sessions (one deck each; a
  manuscript with `::: {.session}` markers is one without saying so). `octavo new paper|slides|lecture`
  are templates that write these lines. `--to` takes the output names too.
- **Older projects keep working unchanged** (`papers/`, `slides/`, `lectures/`, `targets:`,
  `profile`, `split_slides`). `octavo migrate --docs` moves their manuscripts into `docs/`
  (figure paths, front matter and the config included; `--dry-run` to look first), and
  `octavo check` says when there is something to move.
- **`\newpage`** on a line of its own is a page break in the PDF, Word and LaTeX;
  **`\newslide`**, `\newslide{Title}` and `\newslide{}` break slides (the older
  `::: {.slide}` still works).
- **Settings renamed after the outputs**: `typst_slides_*` → `slides_*`,
  `handout_font` / `handout_fontsize` / `handout_pagebreak` → `font` / `fontsize` /
  `pagebreak`. The old names are still read, in the config and at the top of a manuscript; the
  sidebar rewrites such a line under the new name when you change it.
- `toc` (table of contents) can be set per document; in the built-in layout it is on for a
  manuscript made of sessions and off otherwise. A document without sessions in the built-in
  layout sets its abstract at the top of the text.
- `.pdf-only`, `.word-only` and the other output names work in conditional blocks
  (`.handout-only` and `.paper-only` still do).
- In a `docs/` manuscript every `#` heading is a section — the title goes in the front matter
  (`title:`). The paper templates now start their sections at `#`, like lecture notes; papers
  written from `##` build the same.
- **`build/` is arranged by output**: `build/pdf/`, `build/slides/`, `build/script/`,
  `build/word/`, `build/tex/`, `build/beamer/` (and `build/handouts/` as before) instead of
  `typst/`, `typst-slides/`, `typst-notes/`, `latex/`, `slides/` (which held Beamer). A paper's
  PDF is also copied to `build/pdf/<name>.pdf` beside its `main.pdf`. Delete `build/` once to drop
  the old folders; `out_dirs` in the config takes either kind of name.
- **Posters** (`outputs: [poster]`, `octavo new poster <name>`): A0 portrait by default
  (`poster_size` a0/a1/a2/b0/b1 or any size, `poster_orientation`), and each top-level heading is
  a cell in a 2×3 grid (`poster_grid`, `poster_rows`); `{span=2}`, `{rows=2}` and `{cell="2,3"}`
  join and place cells. The title band carries the title, authors, affiliation, event and date,
  logos (`logo:`) and a QR code made from a URL (`qr:`). Figures fit their cell, the bibliography
  is the last cell, and a cell whose content does not fit is reported after the build (and
  marked in red on the PDF).
- **Only the marked parts on the slides or the poster**: with `slides_select: marked` (or
  `poster_select: marked`) at the top of a manuscript, the slides get only what is marked
  `.on-slides` — a `::: {.on-slides}` block, a section whose heading has `{.on-slides}`, or
  `[…]{.on-slides}` in a line — plus the headings above it; the rest stays in the handout. A
  reference to something left out is written as its handout number, and a session with nothing
  marked gets no deck. `.on-poster` does the same for a poster made from a paper.
- **A lecture deck keeps the handout's numbers.** Figures, tables, equations and numbered blocks
  on the slides (and in the speaker script) carry the number they have in the handout, even when
  some figures are in the handout only (`.pdf-only`) or were not picked for the slides — before,
  the deck counted only what it had, so its numbers could drift from the handout's.
- **The preview closes with its manuscript**: closing the last tab of the manuscript (and of its
  appendix) closes the PDF preview beside it. The setting `octavo.previewCloseWithManuscript` turns
  this off.
- **Commands tidied** (the old ones all still work): `octavo check values|cites|lint` runs one
  of the checks (`octavo values`, `checkbib`, `lint`); `octavo build <notes> --sessions` also
  cuts the per-session handouts (`octavo extract` stays for picking sessions or pages);
  `octavo template copy word` writes `templates/word/reference.docx`, which Word output then
  uses (`octavo reference-docx` still works); `octavo env` says what it sets up (the project's
  R and Python packages).
- **A session marker on one line**: `\session{Title} {#id date="…" subtitle="…" author="…"
  institute="…"}`, everything optional — the same as `::: {.session …}` + `:::`, which still works.
- `octavo extract`'s and a missing session's messages showed `{{…}}` with doubled braces.
- The sidebar's settings for a document offer *What to make*, *Made of sessions* and *Table of
  contents*.

## 0.6.1

- **Fixed: text after a "References" heading was dropped.** Everything from the first
  `References` / `参考文献` / `文献` heading to the end of the file was left out, so a reading
  list (`### 参考文献`) inside one session of lecture notes made **every later session vanish**
  from the handout and the decks, and an appendix written after a paper's `## References`
  disappeared — without a word. Now only a placeholder is dropped: a paper's last
  `## References` section as before, or such a section with nothing but a placeholder line or
  a comment under it; a reading list stays as written.
- **knitr and rmarkdown in your own R library.** Quarto needs them to run an R `.qmd` outside a
  project, and they disappear when an old R's packages are removed. `octavo setup` (and
  `octavo setup --r-editor` alone) installs them with `languageserver`, as ready-made binaries
  on Ubuntu; `octavo doctor` checks them.
- **No more `source …/.venv/bin/activate` in R terminals.** In a project with an R analysis and
  a `.venv`, the extension turns off the Python extension's terminal activation for that
  folder (once, with Undo; never over your own setting).
- **The `.qmd` HTML view steps aside for Quarto's Preview**: it closes when the Quarto
  extension's preview starts and stays closed while it runs.
- `selftest` shows the citations and the bibliography as they read when typeset, instead of
  fragments of LaTeX and Typst source. `octavo checkbib` reports a Japanese name written without
  a comma (`山田 太郎` reads 太郎 as the family name; write `山田, 太郎`).
- `octavo env` says that `renv::status()` reporting "out-of-sync" for unused packages is harmless.
- `typst_slides_font` can be set at the top of a manuscript too, like the other slide settings.
- pandoc's harmless "Invalid 'lang' value" warning (from the LaTeX babel workaround) is no
  longer printed.
- The guide, the lecture-notes page, the README and the web page: getting started in VS Code,
  `octavo env` before building the example (a fresh machine has no knitr/rmarkdown outside a
  project), consistent wording, and a few descriptions that did not match what Octavo does.

## 0.6.0

- **The preview follows the cursor.** Moving the cursor in a manuscript scrolls the PDF
  preview (and a lecture's deck) to the same place, found by the text of the line — or, when
  that is not in the PDF, the heading above it, or the line's position in the file. The
  preview can still be scrolled on its own; the ⇅ button in its toolbar turns the following
  on and off for the session, and `octavo.previewFollowCursor` sets it (on by default).
  Typst has nothing like SyncTeX, so this is a text search: a line whose words differ in the
  PDF (a value, a table cell) lands at the heading or the proportional position.
- **Opening a `.qmd` shows the HTML it last rendered**, to the right of the editor
  (`octavo.qmdPreview`, on by default; only in an Octavo project). Nothing is rendered by
  this, and saving the `.qmd` renders nothing either: run the analysis, and the page reloads by
  itself. It expects `embed-resources: true` (what a new `.qmd` has).
- **`octavo migrate` (temporary — removed in the next release)** moves an older project's
  `CLAUDE.md` into `AGENTS.md` (the text unchanged) and leaves `CLAUDE.md` pointing at it.
  `--dry-run` only says what it would do.
- **Python analyses.** `octavo new analysis <name> --engine python` (or **Analysis in Python**
  in VS Code) writes a `.qmd` in Python that loads `analysis/octavo_helper.py`: the same
  `ov_value` / `ov_figure` / `ov_table` / `ov_pval` / `ov_palette` / `ov_tint` as `octavo.R`,
  writing the same files, so the manuscript is written as for R. It takes a matplotlib Figure
  (or plotnine, or a function that draws) and a pandas DataFrame (or a dict, or a list of
  lists), and needs only the standard library itself. `requirements.txt` gets what Quarto needs
  to run Python (`ipykernel`, `nbformat`, `nbclient`, `pyyaml`). R and Python `.qmd` files can
  share a project; `octavo env` makes no renv for a project with no R `.qmd`.
- **The analysis environment is set up when the first analysis is added.** In VS Code, adding an
  analysis (or starting a project with one) runs `octavo env` right after, with a progress
  notification. On the command line, `--env` on `octavo init` / `octavo new analysis` does the
  same; `octavo new --json` says `env_needed`.
- **New project is one screen** (where, name, language, what to start with, examples), and a
  folder that is not a project yet gets a **New project** button in the sidebar instead of four
  empty sections. Adding an analysis asks R or Python.
- **The R extension stops asking for `languageserver` in every renv project.** It looks only
  inside the project's renv library, so it asked again in each one. `octavo setup` (and
  `octavo setup --r-editor` on its own) now installs `languageserver` with its dependencies into
  your own R library, and the extension offers once to add that library to the R extension's
  `r.libPaths`. `octavo doctor` shows it as a note.
- **When the octavo command is older than the extension**, adding something or making a project
  now says so and offers Set up, instead of showing the command's raw error.
- Adding the first analysis on a machine without uv offers Set up instead of failing.
- **The extension installs the Quarto, R and Python extensions with it** (an extension pack:
  `quarto.quarto`, `REditorSupport.r`, `ms-python.python`; each can be uninstalled on its own).
- **`AGENTS.md` is the project's working rules**, read by Claude Code, GitHub Copilot, Codex and
  Antigravity alike. `octavo init` writes it, and `CLAUDE.md` becomes one line (`@AGENTS.md`)
  that points Claude Code at it. A project that has only a `CLAUDE.md` keeps getting its
  sections appended there, as before.
- **A lecture's slides, handouts and scripts no longer share a file name**: a session's
  deck is `build/typst-slides/<name>-slides-<session>.pdf` and its script
  `build/typst-notes/<name>-notes-<session>.pdf`; the per-session handout stays
  `build/handouts/<name>-<session>.pdf`. A deck's script outside a lecture is
  `<name>-notes.pdf` (the deck stays `<name>.pdf`). Files under the old names are deleted
  when they are remade. The document names (`octavo build <name>-<session>`) do not change.
- Fixed: on a slide deck, a section heading with text straight under it (so it becomes a
  slide itself) was skipped by the grey running header, which showed the level above
  (the session's title) on that slide and the ones after it.

## 0.5.1

- **The speaker script shows the slides as projected**: each page of the typeset deck,
  shrunk, two to an A4 page, with the notes written on it underneath (`--to typst-notes`
  typesets the deck first).
- **A source or note under a figure or table**: `::: {.figure-note}` + `:::` right after it.
  It stays on the figure's page in small type, takes footnotes and links, and the figure
  shrinks for it on a slide. A footnote in a figure's title no longer breaks the figure.
- **`{.no-title}` on a slide's heading** (or `::: {.slide .no-title}`) gives a slide without
  its title (room for a figure).
- Figures on slides take all the height left: the space kept for the caption is the
  caption's real height, not a fixed three lines.
- **Handout-only / slides-only inside a list item now work**, and so does
  `[a few words]{.handout-only}` inside a line; `.slide-only` is read as `.slides-only`.
  `octavo lint` and `octavo check` point out a `:::` that pandoc will not read as a block
  (no blank line before it) and a `.…-only` mark that matches no output.
- **`[40%]{.no-lint}`** (or `::: {.no-lint}`) keeps a number that is not a result out of the
  hand-typed check; `lint_accepted` also takes the text around a number (`'midterm 40%'`).
- **A `.qmd` can mark itself as run by hand** in its front matter (`octavo:` →
  `manual: true`, `deps: [...]`), so the config's `analysis/*.qmd` can stay; an entry for that
  file in the config wins, and a file matched twice runs once.
- Lecture notes with session markers: a marker with `title="…"` no longer changes which
  heading is a slide (it stays `###`, decided from the whole notes); before, the session's `#`
  stayed in the deck and `##` became the slide.
- Lecture notes with session markers: a session with nothing in it yet gets no deck, and
  decks left from an earlier split are removed at the next build.
- A misspelt setting at the top of a manuscript (`first-section-number`) is reported when
  building; the lecture-notes page now lists each setting's name.
- **Asides (`aside`) are no longer numbered**, like `nb` and `memo`; cases
  and questions keep their shared numbering. To number asides again, add
  `'theorem_envs': {'aside': {'name': {'ja': '余談', 'en': 'Aside'}, 'counter': 'case'}}`
  to `octavo.config.py`.

## 0.5.0

- **Lecture handouts get a layout of their own.** The A4 handout is now set
  from `templates/handout/handout.typ` instead of pandoc's default template:
  the cover on a page of its own, the contents on pages i, ii, …, the body
  from page 1, and Japanese type after the LaTeX class jsarticle (11pt, a
  1.6× line pitch, 1-character paragraph indent, Gothic section heads). The
  body text is set in BIZ UDGothic with Inter. New keys, also settable at the top of the notes:
  `first_section` (`0` numbers a guidance session "0"), `handout_pagebreak`,
  `handout_font` (replaces `typst_mainfont`), `handout_fontsize`, and
  `date_format`; `date: today` prints the day it was built.
- **Session markers.** `::: {.session #third title="…" date="…"}` + `:::`
  marks where a session starts, so a session no longer has to be exactly one
  `#` heading. Its `title` / `subtitle` / `date` go on the session deck's title
  slide, and the deck keeps the handout's numbers. Notes without markers are
  split by `#` as before.
- **`octavo extract`** cuts the handout into one PDF per session
  (`build/handouts/`), keeping the page numbers of the whole
  (`--session`, `--pages 12-19`, `--cover`). In VS Code: "Make the session
  handouts" under lecture notes in the sidebar, and they are remade in the
  background each time notes with session markers are saved
  (`octavo.updateHandoutsOnSave`, on by default; it waits for the preview).
- **Cases, questions and other numbered blocks** in every format:
  `::: {.question #question-why title="…"}` is numbered by section like a
  figure ("Question 2.1"), referred to with `@question-why`, repeated with
  `::: {.restate #question-why}` and listed with `::: {.list-of .question}`.
  Built-in kinds: case, question, aside, nb, memo, theorem, lemma,
  proposition, corollary, definition, example, remark; `theorem_envs` renames
  or adds. `# Title {.appendix}` starts an appendix inside a file. Setting
  `theorem_envs` used to crash the build — fixed.
- **The preview's text can be selected** and its links clicked (contents,
  cross-references; URLs open in the browser), and ☰ lists the bookmarks.
- The table editor opens `data/**/*.csv` too (no heading merges there). New
  projects re-run the analysis when `data/raw/` changes.
- **A page on making lecture notes**, beside the guide on the web page: the
  steps in VS Code, every mark (sessions, slide breaks, handout-only and
  slides-only parts, numbered blocks, URLs and footnotes) with a quick
  reference, and the commands as a footnote.
- Links are black in handouts, slides and scripts (cross-references and
  restated blocks had taken the accent colour); an appendix starts a new page
  of the handout; a restated block no longer prints "(→ p. N)" — its number
  links back to the original.
- **Fixed:** an appendix heading on a session deck read "0.1" when slide
  headings are not numbered.
- **Fixed:** in lecture notes written as `#` session / `##` section / `###`
  slide, `::: {.slide}` made a new section instead of a new slide.
- **Fixed:** a deck (or paper) that cites nothing no longer gets an empty
  References slide or heading.
- **The guide moved to the web page** —
  <https://yoshida-kd.github.io/octavo/guide/> (日本語:
  <https://yoshida-kd.github.io/octavo/ja/guide/>) — and was rewritten for
  users: installation step by step for Linux, macOS and Windows (WSL or not),
  and without the notes meant for Octavo's own development (now in
  CONTRIBUTING.md).
- **Slide breaks and titles from the manuscript**: `::: {.slide}` + `:::` starts a new
  slide, `{.same-slide}` on a heading keeps it on the current slide, and
  `{slide-title="…"}` gives a heading another title on the slide.
- **The form of Japanese works is a choice** (`japanese_citation_form`: `standard`,
  `fullwidth`, `period`), and it and `citations_by_language` are in the sidebar's settings.
- `octavo lint` points out nested list items that are out of line.
- `octavo new analysis` writes a header ready to hand out as one HTML file
  (author, affiliation and email from `meta`, dates, contents, numbered
  sections, `embed-resources`). `octavo.R` gains `ov_palette()`, `ov_tint()`
  and `ov_scale_colour_cud()` / `ov_scale_fill_cud()` for colour-universal
  design.

## 0.4.0

- **A new project layout: what you make by hand, and what gets made.**
  `figures/` is for figures you make yourself (drawn in Typst, photos); what
  the analysis and `octavo build` write now lives under `assets/`:
  `assets/values/` (the numbers behind `{{…}}`, formerly `results/`),
  `assets/figures/` and `assets/tables/`. Manuscripts place figures from
  `assets/figures/`. The config key `results_dir` is now `values_dir`, and
  `figure_src_dir` is new. A project made with an earlier version keeps
  working if its `octavo.config.py` sets `values_dir: 'results'`,
  `figure_dir: 'figures'` and `table_dir: 'tables'`.
- **Figures stay sharp in PDF.** Typst output (papers, handouts, slides,
  scripts) now uses each figure's `.pdf`, as LaTeX does, instead of a PNG, so
  figures no longer blur when zoomed and the text in them can be searched.
  Word keeps the `.png`. Needs Typst 0.14 or newer (`octavo setup` installs
  0.15).
- **Tables you make by hand, edited as tables.** `octavo new table <name>`
  writes `tables/<name>.csv`; `octavo build` turns it into
  `assets/tables/<name>.typ` / `.tex` / `.md`, which the manuscript places
  with a caption line, like the analysis's tables. The layout comes from the
  contents: the first row is the heading, an empty heading cell merges into
  the one on its left (what Excel writes for merged cells), number columns are
  right-aligned and long-text columns wrap. The extension's "Edit as a Table"
  button (on a `.csv` tab) shows it as an editable table (add and move rows
  and columns, paste from Excel); Excel works too. New config key
  `table_src_dir`.
- **Japanese and English works in one bibliography.** In a Japanese document,
  citations and English works now follow the chosen style in English
  ("Smith et al. (2003)", “An Example Article.”), and works marked
  `langid = {japanese}` are written in one Japanese form whatever the style:
  山田太郎・田中花子 (2020)「…」『…』12(3): 1–20. Names in a citation are joined
  with ・ and "et al." becomes ほか. Before, the whole bibliography used the
  Japanese locale, giving "Smith ほか (2003年)". `citations_by_language: False`
  keeps the old behaviour.
- Fixed: adding a figure drawn in Typst from the extension tried to open a file
  under `assets/figures/` instead of `figures/<name>.typ`.
- The extension's snippets follow the current syntax (labels instead of typed
  numbers).
- **The web page opens in Japanese for Japanese browsers**: the English page
  moves to the Japanese one when the browser's first language is Japanese. A
  language picked with the link at the top is remembered in the browser and
  followed from then on; nothing is sent anywhere.
- The wording of the Japanese and English documentation, the web page, the
  templates and the Japanese messages was reviewed. "Markdown" is now written
  the same way everywhere, and the guide's chapter 1 is called "インストール".
- Fixed: the example analysis wrote `N = 1523` in a table note while the text
  said `1,523`; the messages about placeholder values no longer say they were
  written by `octavo init` (an example added with `octavo new --example` writes
  them too).

## 0.3.1

- **Figures drawn in Typst, where TikZ used to be.** `octavo new figure dag`
  writes `figures/dag.typ` with a small `diagram()` helper (boxes, and arrows
  from edge to edge; no packages), and `octavo build` turns it into
  `figures/dag.pdf` and `.png` whenever the `.typ` is newer. The manuscript
  places it like any figure (`![…](../../figures/dag.png){#fig-dag}`), so it
  appears in every format, is numbered and can be referred to. Parts shared
  between figures go in `figures/_parts.typ`. A `.typ` with an error stops the
  build; `octavo check` and `octavo release` notice a figure not drawn since
  its `.typ` changed. In the extension: **Add a figure drawn in Typst** in the
  sidebar, and saving a `.typ` rebuilds the preview.
- Fixed: code inside a fenced block (for instance `#import "@preview/…"` in a
  `` ```{=typst} `` block) was counted as a citation by `octavo checkbib` and
  `octavo check`.
- A web page: https://yoshida-kd.github.io/octavo/

## 0.3.0

- **The README is now an overview** — what Octavo does, a diagram, an example
  of the output, install and getting started. The full manual moved to
  [docs/guide.md](https://github.com/yoshida-kd/octavo/blob/main/docs/guide.md)
  ([日本語](https://github.com/yoshida-kd/octavo/blob/main/docs/guide.ja.md)).
- The Japanese wording was reviewed throughout (the CLI, the extension, the
  templates and the documentation), and the extension's Japanese messages are
  now polite form.
- **`octavo init` writes only the frame; the rest are parts you add.**
  An analysis is now added like a manuscript, with `octavo new analysis
  <name>` (the first one brings `octavo.R`, `data/`, `tables/` and
  `requirements.txt`), so a project that is only slides has no analysis in
  it. To start with parts, name them: `octavo init study --with
  analysis,paper`, `--with slides=talk`, or `--all` for all four. The
  project's `CLAUDE.md` gets a section for each kind of part as it is added.
  `octavo check` and `octavo env` say nothing about an analysis a project
  does not have.
- **Nothing written by default has to be deleted later.** No made-up
  analysis, placeholder values, figure or table, example bibliography,
  `notes/` or `refs/`; the project README is a few lines to finish yourself;
  a manuscript is bare headings. `--example` (on `init` and `new`) brings
  the examples back — an example manuscript also brings the example analysis
  and references it uses when the project has none.
- **Settings per document.** The citation style, output formats, submission
  limits and the look of slides can be written at the top of a manuscript
  (`csl: apa`, `targets: [typst, docx]`, `word_limit: 8000`, …) and then apply
  to that document only; `octavo config --doc <name>` shows and changes them.
- **The sidebar, reordered:** manuscripts, analysis, tools in the order they are
  used, then the project settings folded away. Each manuscript has **Settings
  for this document**; the citation style is picked from a list; adding a
  manuscript and adding an analysis are separate buttons.
- `octavo new paper` writes `appendix.md` only with `--appendix` and `main.tex`
  only with `--tex`; both can be run again on an existing paper to add just the
  missing file. A LaTeX build without `main.tex` says how to add it.
- **The extension:** New Project asks what to start with (any of the four
  parts, or none) and whether they are examples. The sidebar adds manuscripts
  and analyses and opens what it made (through `octavo new --json`), shows a
  paper's appendix or a button to add one, and adds `main.tex` from a paper's
  right-click menu.
- **Several projects in one workspace:** the extension uses the project of the
  file you are editing (the nearest `octavo.config.py` above it), stays with it
  while you look at files outside any project, and reloads the sidebar,
  citations and values when you move to another project. The sidebar shows
  which project it is on.
- `octavo doctor` and `setup.sh` notice R packages that were built for an older
  R and no longer load — left behind when R is upgraded, they break the
  analysis outside renv projects — and print the command that rebuilds them.
- `typst_slides_section_slides` now defaults to `False`: a `#` section no
  longer gets a divider slide of its own (it still advances the counter).
  Set it to `True` for the old behaviour.
- Fixed: a captioned figure on a slide was pushed onto a page of its own
  with no title; a paper's bibliography heading came out as a plain line of
  text (in Typst, LaTeX and Word).
- Fixed: an empty `## Abstract` swallowed the next section's heading, so the
  body's numbering started at 0.1; and an empty abstract now clears the
  previous `abstract.typ` / `abstract.tex`.

## 0.2.0

- **Installing the extension is enough.** On first start it checks the tools
  (`octavo doctor --json`) and offers **Set up**, which runs the bundled
  `setup.sh` in a terminal: pandoc, Typst, Quarto, fonts, R (the latest from
  CRAN), renv, uv and the `octavo` command itself (from PyPI with uv). Also in
  the sidebar under Tools, to run again after an update.
- `octavo setup` runs the same script from a terminal (the package carries it);
  `setup.sh` now installs R from CRAN's apt repository on Ubuntu, points R at
  Posit Package Manager so renv gets prebuilt binaries, installs renv and uv,
  and speaks English or Japanese.
- `octavo env` (and **Set Up This Project's Analysis Environment** in the
  sidebar) makes the project's `.venv` with uv, installs `requirements.txt`,
  and sets up renv with knitr and rmarkdown — or restores it from `renv.lock`.
- A Python `.qmd` runs with the project's `.venv` without activating it.
- The extension finds `octavo` in `~/.local/bin` even when VS Code's `PATH`
  does not have it, and adds it to the terminals it opens.
- **Cross-references by label, numbered by section.** Figures, tables,
  equations and sections are labelled (`{#fig-trend}`, `: Caption {#tbl-desc}`,
  `$$ … $$ {#eq-model}`, `## Analysis {#sec-analysis}`) and referred to as
  `@fig-trend` — Quarto's syntax. Numbers are never typed: Typst and LaTeX
  number by section (Figure 2.1, Equation (2.1)), Word gets the numbers written
  in, slides and lecture decks match the handout. `crossref_numbering:
  'document'` numbers straight through. Equations can now be numbered and
  referred to. **This replaces the number-based references** (`## 1. …`,
  `**Figure 1.**` captions, "Table 1" in the prose, `table_map`), which are gone.
- `ov_table()` writes only the table's contents (`.tex`, `.typ` and a `.md` for
  Word); the manuscript's one line `: Caption {#tbl-<name>}` places it.
- **Math macros work everywhere.** A one-line `\newcommand` in the manuscript
  now reaches every part that is converted separately — a paper's body,
  abstract and appendix, and each session deck of lecture notes; before, it
  was dropped with the title block or never reached the abstract. The README
  has a new section on writing math.
- **Windows without WSL** works too (after Linux and macOS in priority):
  `setup.ps1` installs the tools with winget (and BIZ UD / Inter as user fonts),
  `octavo setup` runs it on Windows, and the extension runs `octavo` directly
  when WSL has no distribution, with PowerShell terminals. Yu Mincho / Yu Gothic
  are the last CJK fallback, as Hiragino is on a Mac.

## 0.1.0

First release of **Octavo**, the quantitative social science starter pack.

**The `octavo` command**

- One Markdown source to Typst (papers, A4 handouts, slides, speaker
  scripts), Word, and — with TeX — LaTeX and Beamer.
- Citations from one `.bib` file and a CSL style, the same in every format.
- Numbers, figures and tables pulled from Quarto (`.qmd`) analyses through
  `{{name}}`, `figures/` and `tables/` (R helper: `ov_value()`, `ov_figure()`,
  `ov_table()`); `octavo values`, `octavo lint` and `octavo check` make sure
  none is typed by hand or left stale.
- `octavo init` / `octavo new` for a research project with any number of
  papers, talks and lecture notes (English or Japanese).
- Blind review, submission packages, replication packages, tracked changes
  from a returned `.docx`, and `octavo release` to keep the PDF you sent.
- Every template can be replaced per project or per user
  (`octavo template list | copy | diff`).
- Messages in English or Japanese, with proper English plurals.
- Linux, WSL2 and macOS: `setup.sh` installs everything with apt or Homebrew,
  and `octavo doctor` gives hints for the system it runs on.

**The VS Code extension**

- Live PDF preview beside the manuscript, rebuilt on save; a third column for
  lecture notes (the session's deck or the speaker script).
- Octavo in the activity bar: manuscripts, common settings, tools.
- `@key` citation completion, hover and missing-key diagnostics; `.bib`-side
  diagnostics.
- `{{name}}` analysis-value completion, hover and diagnostics.
- Command-palette access to the `octavo` CLI, snippets, a `$octavo` problem
  matcher.
- English and Japanese, following VS Code's display language.
