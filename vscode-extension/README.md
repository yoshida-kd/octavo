# Octavo for VS Code

**The quantitative social science starter pack**

[日本語版 README はこちら / Japanese README](README.ja.md)

Write a paper, a conference deck or a course handout in **one Markdown file**
and see the typeset PDF beside it, rebuilt on every save. This extension is
the editor side of [Octavo](https://github.com/yoshida-kd/octavo), a
command-line tool that turns one Markdown source into Typst (papers,
handouts, slides), Word, and — if you have TeX — LaTeX and Beamer, with
.bib/CSL citations and the numbers, figures and tables pulled straight
from your Quarto analysis instead of typed by hand.

![A paper page and a slide built by Octavo from its example project](https://raw.githubusercontent.com/yoshida-kd/octavo/main/docs/images/showcase-en.png)

- **Live PDF preview** — the manuscript on the left, the PDF on the right,
  rebuilt on every save and scrolled to where your cursor is. Lecture notes get a third column: the slide deck (or the speaker script)
  for the session the cursor is in.
- **Octavo in the activity bar** — your manuscripts (each with its own
  settings), the analysis, and the tools in the order you use them.
- **Citations** — `@key` completion and hover from your `.bib`, and a
  squiggle under every key that doesn't exist.
- **Analysis values** — completion, hover and diagnostics for the
  `{{name}}` placeholders your analysis fills in.

## Requirements

Linux, macOS, WSL2 (Ubuntu) or a server reached through Remote-SSH (on macOS,
install [Homebrew](https://brew.sh) first). **That is all you need to have:**
the extension carries its own `octavo`, which makes the PDFs (papers, handouts,
slides, scripts) and the live preview with nothing else installed; the fonts its
layouts use are fetched the first time. The other tools come when you first need
them. For Word or LaTeX it offers to fetch pandoc (into `~/.local/bin`, no
password; Quarto likewise when you first run an analysis). For R it offers
**Set up**, which runs the setup script it carries in the background, asks for your
password once (sudo, in a masked box at the top of VS Code; nothing keeps it), and installs Quarto,
the fonts, R (the latest from CRAN), renv, [uv](https://docs.astral.sh/uv/) and
the `octavo` command (pandoc and the Typst command only where the bundled
`octavo` cannot set the PDFs). Over Remote-SSH it installs on that machine; a
window on Windows itself (with or without WSL behind it) uses a terminal. When it is done, the extension checks again.

Run it again any time from the sidebar (**Environment → Update the
Environment**) or the command palette (**Octavo: Update the Environment**) — for
example after updating the extension, so the `octavo` command follows. R is
installed only if you use it (when you add an R analysis). Only the LaTeX and
Beamer outputs need TeX: click the LaTeX row in **Check the Environment** (on
Windows, install MiKTeX yourself). See the
[Octavo guide](https://yoshida-kd.github.io/octavo/install/) for the full
picture, including installing from a terminal.

## Getting started

1. In a folder that is not a project yet the sidebar offers **New project**
   (also: command palette → **Octavo: New Project (init)**). One screen asks
   where, the name, the language, and what to start with — an analysis (in R
   or Python), a paper, slides, lecture notes, any of them or none — and
   whether they are **examples** to look at first or **empty**, holding only
   what you keep using. With an analysis chosen, its environment (`.venv`, and
   renv for R) is set up right after.
2. Add more from the Octavo sidebar: **Add a manuscript…** (a paper, a slide
   deck or lecture notes, opened as soon as it is made) and **Add an analysis
   (.qmd)…** (R or Python; the first one sets the environment up too), and on a paper **Add an appendix** / right-click **Add main.tex
   (LaTeX)**. With an analysis, **Analysis → Set Up This Project's Analysis
   Environment** makes its `.venv` (uv) and renv.
3. Open the manuscript and click the Octavo icon in the editor title bar
   (**Octavo: Open the Live Preview**). Save, and the PDF follows.

The extension switches itself on in any workspace that has an
`octavo.toml`. A workspace may hold several projects: the extension uses
the one the file you are editing belongs to.

## Features

- **Command palette** (`Octavo:`) for `build`, `watch`, `check`,
  `checkbib`, `doctor`, `selftest`, `init`, `new`, `analysis run`, `env`,
  `migrate` and `setup`.
- **Setup.** Checks the tools on first start (`octavo doctor --json`) and
  offers to install what is missing; the setup script is bundled, so the
  extension is the only thing you install by hand. The per-project analysis
  environment (`.venv` with uv, renv with knitr and rmarkdown) is one click too.
- **Sidebar**, top to bottom: **Analysis** (each `.qmd` and whether it is stale,
  and the project's analysis environment), **Manuscripts** (click to open; PDF and build
  buttons on each; lecture notes list their sessions; a paper shows its
  appendix or a button to add one; **Settings for this document** — citation
  style, output formats, slide look or submission limits, written at the top
  of that manuscript; **Check before submitting**),
  **Literature** (Zotero: the main and linked collections, pull, tidy, check
  the bibliography; Priorwork: the workspace, requests and what arrived),
  **Project Settings** (by what they affect; a manuscript's own settings win), and
  **Environment** (**Check the Environment** — open it to see each tool with ✓ or ⚠ and a
  button beside what is missing —, **Update the Environment**, **Update the Project**). The
  citation style is picked from a list (or typed), output formats are ticked.
  A change goes through `octavo config set`, which rewrites just that one line
  (of the manuscript, or of `octavo.toml`, keeping its comment) and
  refuses a value the config would reject.
- **Live preview.** Rebuilds on save, keeps your scroll position across
  rebuilds, and shows build errors in the panel rather than swallowing them.
  "Preview: What Goes in the Third Column…" switches lecture notes between
  the deck, the speaker script and a plain two-column layout. Text can be
  selected and copied, links (contents, cross-references, URLs) work — a URL
  opens in your browser — and ☰ lists the PDF's bookmarks. The PDF is
  drawn by a bundled copy of [PDFium] as WebAssembly (licences of PDFium and the libraries built
  into it in `media/pdfium/LICENSES.md`), with Noto Sans CJK JP for Japanese that a PDF does not
  embed (SIL Open Font License, `media/fonts/OFL.txt`); nothing is fetched from the network. Only
  the pages near the view are drawn, so long PDFs open quickly.
- **Handouts per session.** For lecture notes with session markers, "Make the
  session handouts" under the notes in the sidebar cuts the A4 handout into one
  PDF per session in `build/handouts/` (`octavo extract`), keeping the page
  numbers of the whole. They are remade in the background each time the notes
  are saved (setting `octavo.updateHandoutsOnSave`).
- **Analysis (Quarto).** The sidebar's Analysis section shows each `.qmd` as up
  to date, stale or manual, with a run button; an open `.qmd` gets a run button
  in the editor's title bar. The preview never runs the analysis itself: a bar
  above the PDF says when something is stale, and its button runs it and
  rebuilds. Progress shows in a notification and Quarto's output in the Output
  panel, so no terminal is needed. For writing the `.qmd` itself, Octavo
  highlights the R and Python cells and runs them in the R or Python extension's
  terminal, with the Quarto extension's buttons and keys (**Run Cell** / **Run Next
  Cell** / **Run Above** above each cell; Ctrl+Enter the line or selection,
  Ctrl+Shift+Enter the cell, Ctrl+Alt+N / P the next / previous cell,
  Ctrl+Shift+Alt+P / N the cells above / below, Ctrl+Alt+R all of them; Ctrl+Shift+I adds a
  cell). The headings and
  cells appear in the Outline and the breadcrumbs, sections and cells fold, and the cell
  under the cursor is shaded. Inside a cell, the R and Python extensions' completion,
  hover help, argument hints and Go to Definition (F12) work as in a `.R` / `.py` file. The R and Python extensions run the cells; those two are
  installed with Octavo (an extension pack — each can be uninstalled on its own).
  The Quarto extension is not needed; if you have it installed, its buttons are
  used instead of Octavo's, and you can disable it to avoid two of each.
- **The PDF as you type.** Turn it on with the button at the top right of the manuscript (or `octavo.previewAutoSave`) and, while the preview is open, the pages you see follow every key and the whole PDF as soon as you pause; the manuscript is saved half a second after you stop typing.
- **A fast preview.** While the preview is open, Octavo and Typst keep running so a save shows in about 0.1 s. If the computer feels slow or the preview does not update, turn off `octavo.previewFast`: each save then builds from scratch and nothing stays running.
- **Follows the cursor.** Moving the cursor in a manuscript scrolls the PDF preview to the same place; the preview can still be scrolled on its own, and the crosshair in the preview's title bar (or `octavo.previewFollowCursor`) turns the following off.
- **A `.qmd` shows its HTML.** Opening one in an Octavo project shows the HTML it last rendered beside it, or a note if there is none yet; running the analysis opens or reloads it. The button in the title bar brings the view back after you close it. `octavo.qmdPreview` turns off the automatic opening. Nothing is rendered by opening or saving, unless you turn on `octavo.qmdPreviewOnSave`: then a save that changed only the prose updates the HTML without running the code.
- **Citations.** Completion on `@` (with author and year), hover for the
  full entry (also on `\poscite{key}`), `Ctrl+Alt+@` to search and insert,
  squiggles on missing keys, and `.bib`-side problems (missing year, an
  organisation split into given/family name, duplicates) shown on the `.bib`.
- **Typst file preview.** With a `.typ` file open, "Preview This Typst File"
  sets it again on every save, with errors in the Problems view — handy for a
  paper's hand-maintained `main.typ`. It and **Watch** run in the background; the
  status bar's "watching" stops them.
- **Tables made by hand.** The **Edit as a Table** button on a `.csv` tab (and
  every table added from the sidebar) shows it as a table: type into
  the cells, add or move rows and columns, Enter for the next row, Alt+Enter
  for a line break in a cell, paste a range copied from Excel. Leave a heading
  cell empty to merge it into the one on its left. `octavo build` turns it into
  the table the manuscript's `: Caption {#tbl-<name>}` line places. "Edit as
  text" gets the plain CSV back. Data you type in by hand (`data/**/*.csv`)
  opens the same way; there the first row is just the column names.
- **Snippets** for tables, figures, possessive citations and conditional
  blocks (`ptable`, `pfigure`, `pposcite`, `phandout`, `pslides`, `pnotes`, …).
- **English and Japanese**, following VS Code's display language — and the
  extension passes the same language on to the `octavo` command.

All the checking is done by the `octavo` command itself (`octavo checkbib
--json` and friends); the extension only displays the result, so what it
underlines can never disagree with what the command says.

## macOS and Windows

Octavo runs on Linux and macOS (the extension calls `octavo`, and looks in
`~/.local/bin` — where the setup puts it — even when that is not on VS Code's
`PATH`; an `octavo` kept elsewhere can be named in full in `octavo.command`).
Development and testing put Linux first, then macOS, then Windows. Octavo works on
Windows too, and WSL is recommended there (as in the guide). With VS Code on Windows:

1. **Open the folder through Remote-WSL** (recommended). The extension then
   runs inside WSL and everything is the Linux path.
2. **Open a Windows folder, with WSL installed.** The extension runs `octavo`
   through `wsl.exe` (`octavo.executionMode: "auto"` picks this when WSL has a
   distribution), translating paths (`C:\Users\you\proj` ⇄
   `/mnt/c/Users/you/proj`). **Set up** installs into WSL.
3. **Directly on Windows, no WSL.** `auto` picks this when WSL has no
   distribution (or set `octavo.executionMode` to `"local"`). **Set up** then
   runs the bundled `setup.ps1`: winget installs Quarto and R,
   BIZ UD and Inter go into your user fonts, and uv installs `octavo`. Windows
   may ask for permission for some installers. The extension's terminals are
   PowerShell. TeX is not installed on Windows.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `octavo.executionMode` | `"auto"` | `"local"` \| `"wsl"` \| `"auto"` |
| `octavo.wslDistro` | `""` | passed as `wsl.exe -d <name>`; empty uses the default distro (`wsl -l -v` lists them) |
| `octavo.command` | `"octavo"` | the command to run (a full path works too) |
| `octavo.configPath` | `""` | point explicitly at `octavo.toml` |
| `octavo.diagnosticsOnSave` | `true` | run `checkbib` on every save to update squiggles |
| `octavo.defaultTargets` | `[]` | formats for "Build…" without prompting each time |
| `octavo.previewLectureColumn` | `"slides"` | the third preview column for lecture notes: `"slides"`, `"notes"` (the speaker script) or `"none"` |
| `octavo.typstCommand` | `"typst"` | the command run by "Preview This Typst File" |
| `octavo.typstAutoOpenPdf` | `true` | open the `.pdf` beside it, in Octavo's PDF viewer, when the Typst file preview starts |

Settings of the *project* — citation style, slide look, submission limits —
live in `octavo.toml` and are editable from the sidebar.

## Tasks

The extension registers a `$octavo` problem matcher:

```jsonc
{
  "label": "octavo build",
  "type": "shell",
  "command": "octavo build --to pdf,word",
  "problemMatcher": ["$octavo"]
}
```

## Known limitations

- Squiggles apply to open Markdown documents, and to a `.bib` the extension
  host can read. With VS Code on Windows going through `wsl.exe`, a `.bib`
  under the WSL home (outside `/mnt/`) gets no squiggles of its own — keep it
  inside the project, or use Remote-WSL.
- `checkbib` runs as a fresh process on every save; with a `.bib` of
  thousands of entries that can take a noticeable moment. Turn
  `octavo.diagnosticsOnSave` off and run "Check the Bibliography" by hand if
  so.
- The same Windows-through-`wsl.exe` setup reads a PDF outside `/mnt/`
  through `base64`, which is slower for a long document. Remote-WSL avoids it.

## Building from source

```bash
git clone https://github.com/yoshida-kd/octavo.git
cd octavo/vscode-extension
npm ci
npx @vscode/vsce package    # -> octavo-<version>.vsix
```

Install the `.vsix` from the Extensions view (`…` → "Install from VSIX…"),
or open `vscode-extension/` in VS Code and press `F5` to run it in an
Extension Development Host.

## License

MIT

[PDFium]: https://pdfium.googlesource.com/pdfium/
