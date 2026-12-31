# Contributing

Issues and pull requests are welcome, in English or Japanese.

## Setup

Octavo is one Rust binary: `cd rust && cargo build --release`, then `bash ../setup.sh` links it as `octavo` and installs
the tools around it (Quarto, R, fonts; `--with-pandoc` for Word, `--with-tex` for LaTeX/Beamer). Installing it as
a user is in [the guide](https://yoshida-kd.github.io/octavo/install/).

## Running tests

```bash
cd rust && cargo test && cargo clippy --all-targets -- -D warnings
python3 tests/test_octavo.py        # runs the binary on whole projects (Python 3.11 or later)
```

Tests run with citations off and skip anything that needs a pandoc/TeX/Typst
version newer than what's installed — a skip is expected in a minimal
environment, not a failure. CI (`.github/workflows/tests.yml`) runs the same
suite on Linux, macOS and Windows on every push and pull request.

## Where things are

```
octavo/
  pyproject.toml           what PyPI is told about octavo-kit (the wheels: rust/package.py)
  setup.sh                 installs the tools on Linux / WSL2 (apt) and macOS (Homebrew);
                           octavo setup and the extension's "Set up" both run it
  setup.ps1                the same for Windows itself (winget)
  config.example.toml      every setting, with what it does (English)
  config.example.ja.toml   the same in Japanese — keep the two in key-for-key sync
  rust/                    Octavo itself (src/main.rs: the commands; package.py: what is shipped)
    src/config/            octavo.toml, its defaults (tables.json) and checks
    src/prepare/           the text work before conversion: conditional blocks, slides, cross-references, values
    src/markdown/          Markdown -> Typst
    src/citestep/  citeproc/  bibread/   citations (CSL) and .bib files
    src/build/             the build: templates, Typst, and pandoc for LaTeX and Word
    src/preview.rs  quick.rs  typeset.rs   the live preview
    src/args.json          the commands and their options
    src/messages_ja.json   the Japanese of every message (the source strings are English)
  tests/                   test_octavo.py runs the binary on whole projects: suite/ has the tests by subject, golden/ what must come out (twin.py)
  templates/                every template, each replaceable (§7; templates/README.md)
    project/                the frame octavo init writes (ja/ or en/)
    claude/                 the project CLAUDE.md, one section per kind of part
    analysis/               what the first analysis brings (common/analysis/octavo.R and python/analysis/octavo_helper.py — the helpers —, data/raw/README.md, requirements.txt)
    example/                what an example uses (placeholder values and tables, two made-up references)
    manuscripts/            what octavo new writes (paper / appendix / slides / lecture / analysis.qmd; example/ for --example)

The user's manual is `docs/guide.md` and `docs/guide.ja.md` (Markdown); `site/build.sh`
turns them into the pages at <https://yoshida-kd.github.io/octavo/guide/> when a release
reaches `main`. In the Japanese one, every code block is the English one's with only the
comments translated.

## Before opening a PR

- Keep new dependencies few: Octavo is one binary that installs without anything else, and stays small and fast.
- A message is English in the source, with its Japanese in `rust/src/messages_ja.json`.
- `OCTAVO_TWIN=record python3 tests/test_octavo.py <class>` writes the records in `tests/golden/` anew after a change that is
  meant; read the difference before you commit it.
- Run the test suite before pushing; a red CI run on a PR is expected to be
  fixed before it's merged.
- Small, focused PRs are easier to review than large ones that mix
  refactors with behavior changes.

## Reporting a bug

Please include: the command you ran, the full error/output, `octavo doctor`
output, and your pandoc/TeX/Typst versions (`pandoc --version`, etc.). [What to
check on your own machine](https://yoshida-kd.github.io/octavo/guide/#11-what-to-check-on-your-own-machine)
in the guide says which parts the test suite covers and which it doesn't.
