# Octavo リファレンス

> これはリファレンスの原稿です。**<https://yoshida-kd.github.io/octavo/ja/reference/>** で読めます。 <!-- pages:skip -->

このページは、Octavo のプロジェクトで作業する **AI アシスタント**と、細かいところまで知りたい人のために書いている。VS Code から Octavo を使う人は、[手引き](https://yoshida-kd.github.io/octavo/ja/guide/)を読めばよい。

同じ文章が Octavo に同梱されていて、入っている版に合ったものが読める:

```bash
octavo docs                       # 節の一覧
octavo docs 3.8                   # 番号で1つの節
octavo docs posters               # 見出しの言葉で
octavo docs --search slides_select   # その言葉が出てくる節すべて
octavo docs --all                 # 全部
```

`--lang ja` で日本語、`--lang en` で英語になる（既定は表示の言語）。そのプロジェクトの決まりはプロジェクトの `AGENTS.md` にある。このページは Octavo の仕組みを書いたもの。

---

## 1. 守ること

### 1.1 決まり

- **分析の結果を原稿に手入力しない。** 数値は分析から `{{name}}` で、図と表は `assets/` のファイルで入る。本文に結果の数字が書いてあれば、それは誤り（`octavo check lint` が見つける）。
- **図・表・式・節・ブロックの番号を手で書かない。** ラベルを付け（`{#fig-trend}`）、それで参照する（`@fig-trend`）。
- **生成物を直さない**: `build/` と `assets/`（値・図・表）。直すのは `.qmd`、`figures/*.typ`、`tables/*.csv`、原稿のほう。
- **`data/raw/` に書き込まない。** 分析が書くのは `data/derived/`。
- **`.bib`（`bib_file`。たいてい `literature/literature.bib`）を直さない。** 利用者の文献管理ソフトからエクスポートしたもの。`literature/priorwork/` も直さない（Priorwork の受け取り箱）。
- 原稿は **1行に1文** で書く（`octavo fmt` が外れているところを示す）。
- 時間のかかること・外に出ることは、実行する前に尋ねる: `manual` の分析の `octavo analysis run`、`octavo release`、`octavo bib tidy --apply`。
- 変更したら `octavo check` を実行する（致命的な問題があれば終了コードが 0 でない）。

### 1.2 プロジェクトの様子を調べる

ファイルを手で読むより、これを使う。どれも `--json` が付く。

```bash
octavo documents --json       # 文書の一覧: ファイル、作るもの、回とその行
octavo config --json          # 変えられる設定、その値と選択肢
octavo config --doc my-paper --json   # 1つの文書の設定（冒頭がプロジェクトに優先）
octavo analysis --json        # .qmd ごとに: 最新、古い、手動
octavo check values --json    # 本文の {{…}} と分析が書いた値
octavo check cites --json     # 引用キーと .bib
octavo check --json           # 提出前の全部
octavo doctor --json          # 何が入っているか
```

---

## 2. プロジェクト

### 2.1 プロジェクトの中身

```
study/
  octavo.toml        プロジェクトの設定（TOML）
  literature/        literature.bib と priorwork/（Priorwork が届けるもの）
  AGENTS.md          AI アシスタント向けのプロジェクトの決まり
  CLAUDE.md          1行、@AGENTS.md
  README.md
  docs/<name>/       <name>.md（原稿）、appendix.md、main.typ（論文の体裁）、main.tex
  analysis/          .qmd と octavo.R / octavo_helper.py
  data/raw/          入手したままのデータ（git に入れない。出所は README.md に書く）
  data/derived/      分析が作ったデータ（git に入れない）
  data/HASHES.json   data/ のハッシュ値（git に入れる）
  figures/           手で作る図: Typst で描く <name>.typ、共通部品 _parts.typ、写真
  tables/            手で作る表: <name>.csv
  refs/              外から来た資料（コードブック・投稿規定。git に入れる）
  refs/private/      共有できない資料（文献の PDF・査読を頼まれた原稿。git に入れない）
  notes/             自分のメモ。notes/writing/ は文章のルールと表現集（パック）
  templates/         Octavo のテンプレートのプロジェクト用のコピー
  assets/values/     <qmd>.json: {{…}} の数値
  assets/figures/    <name>.pdf と .png
  assets/tables/     <name>.typ・.tex・.md（表の中身だけ）
  build/             出力。出力ごとのフォルダ。消してよい
  requirements.txt   Python のパッケージ（git に入れる）
  renv.lock          R のパッケージ（git に入れる）
```

設定はフォルダをパターン（`docs/*/`、`analysis/*.qmd`）で登録しているので、文書や分析を足しても設定は書き換えない。

プロジェクト全体で共有するファイル（`AGENTS.md`、`README.md`、`.gitignore`、`octavo.toml` のコメント、`data/raw/README.md`、`requirements.txt`）は、言語にかかわらず英語で書く。`lang`（`--lang`）は原稿の言語を決める。これらを日本語で書いていたころに作ったプロジェクトは日本語のまま残る。`octavo migrate --rules` で `AGENTS.md` の日本語の節を英語の節に置き換えられる。

### 2.2 文書とその名前

文書は `docs/<name>/<name>.md` で、名前は `<name>`（`octavo build my-paper`）。隣の `appendix.md` がその付録。何を作るかは冒頭の `outputs:`（[4.1](#41-出力)）。回でできている文書には、スライドと台本のために回ごとの文書もある: 順に `<name>-01`、`<name>-02`、…、id のある回は `<name>-<id>`（[3.10](#310-回)）。`octavo documents` がすべてを示す。

### 2.3 プロジェクトに足す

```bash
octavo init study --lang en --with analysis,paper=my-paper   # 枠といくつかの部分
octavo init study --all --example                           # すべての種類を見本入りで
octavo new analysis model                     # analysis/model.qmd（1本目は octavo.R・data/ も）
octavo new analysis model --engine python     # Python で（octavo_helper.py も）
octavo new paper my-paper                     # docs/my-paper/my-paper.md と main.typ
octavo new paper my-paper --appendix          # appendix.md を足す（あとからでも）
octavo new paper my-paper --tex               # main.tex を足す
octavo new paper other --lang ja              # プロジェクトと別の言語の原稿
octavo new slides talk
octavo new lecture course
octavo new poster poster
octavo new figure dag                         # figures/dag.typ
octavo new table compare                      # tables/compare.csv
octavo env                                    # 分析の環境（.venv・renv）
```

`--example` は部分を見本で埋める。書いたものには印が付き（`octavo:example` のコメント、値の `_placeholder`、×の付いた箱の図）、`octavo check` が残りを数える。仮の値は `octavo check` で致命的。`--env` は同時に環境も用意する。ある文書に `new` すると、足りないファイルだけを足す。`new --json` は作ったものと、環境がまだかどうか（`env_needed`）を返す。

### 2.4 前の版で作ったプロジェクト

```bash
octavo migrate --docs --dry-run    # papers/<n>/paper.md、slides/、lectures/ -> docs/<n>/<n>.md
octavo migrate --syntax --dry-run  # ::: {.session}、::: {.slide}、.handout-only -> \session{}、\newslide、.no-slides
octavo migrate --rules --dry-run   # AGENTS.md の Octavo の節 -> 今の文章（差分を表示）
octavo migrate --helper --dry-run  # analysis/octavo.R、octavo_helper.py -> 今の版
octavo migrate --toml --dry-run    # octavo.config.py（Python）-> octavo.toml
octavo migrate                     # CLAUDE.md だけのプロジェクトの決まりを AGENTS.md へ
```

`--docs`・`--syntax`・`--rules` は、コミットしていない変更があれば `--allow-dirty` なしでは断る。`--docs` は文書の名前を保ち、図のパスを直し、`outputs`/`sessions` を書き、設定に `docs/*/` を足す。`--syntax` は前後ですべての文書を組み、すべての出力が同じときだけ書き換えを残す。`--rules` は `<!-- octavo:section X -->` の部分をテンプレートのものに置き換える（その中に書いたものも置き換わる。最初の節より前は残る）。古い設定（`profile` / `targets` のある `papers/*/paper.md`）もそのまま組める。`--helper` は、Octavo が出したどれかの版と同じ中身のヘルパーだけを置き換える。手を入れたコピーはそのままにして知らせ、なくなっているものは分析が使っていれば置き直す。`--toml` は、前に作ったプロジェクトの設定（`octavo.config.py`、Python）を `octavo.toml` に書き換える。値は同じ（計算しているものはその結果）で、前の名前の鍵は今の名前にし、コメントは写す。新旧を読み比べて同じときだけ前のファイルを消す。`octavo migrate --json` は今の形にできるものを並べるだけで、何も変えない（サイドバーの「**このプロジェクトを今の形にする**」がこれを読み、何が変わるかを見せてから、選んだものを実行する）。

---

## 3. 原稿の書き方

### 3.1 冒頭（front matter）

```markdown
---
title: Title of the Paper
subtitle: A subtitle
author: [Author One, Author Two]
institute: Example University
email: one@example.org
date: today
lang: en
outputs: [pdf, word]
abstract_word_limit: 150
---
```

- `title` などが、タイトル部分・表紙・タイトルスライドになる。`# Title` の見出しは書かない（`#` の見出しは節）。
- `date: today` は組んだ日。書式は `date_format`。
- `lang`（`ja` / `en`）は、プロジェクトと違うときの原稿の言語。
- その文書だけの設定もここに書ける（[5.2](#52-文書ごとの設定)）。
- `nocite: ["@key"]` は、引用していないが文献一覧に載せるもの。
- Octavo は冒頭を自前の小さな読み取りで読む: YAML のコメント（`# …`）は書かない。1行に1つの値、並びは `[a, b]`。

### 3.2 見出し・ラベル・参照

```markdown
# Analysis {#sec-analysis}

@fig-trend shows the trend and @tbl-desc the descriptive statistics.
We estimate @eq-model (see also [-@eq-model]).

![Trend](../../assets/figures/trend.png){#fig-trend}

| Variable | Mean |
|----------|------|
| x        | 1.2  |

: Descriptive statistics {#tbl-desc}

$$
y_i = \beta_0 + \beta_1 x_i + \varepsilon_i
$$ {#eq-model}
```

- `#` がいちばん上の節（論文は `##` から始めてもよい）。見出しに番号は書かない。
- ラベル: `fig-`、`tbl-`、`eq-`、`sec-`（またはブロックの種類。[3.3](#33-番号付きのブロック)）に、ASCII の英数字・`-`・`_` が続く。日本語をすぐ後ろに続けてよい（`@fig-trendに示す`）。
- `@fig-trend` は「図2.1」（英語では "Figure 2.1"）、`@eq-model` は「式(2.1)」、`@sec-analysis` は「第2節」、`[-@eq-model]` は番号だけ。
- 番号が付くもの: 見出し（`{.unnumbered}` / `{-}` を除く）、キャプションのある図と表、ラベルのある式。キャプションもラベルもない図表は数えない。
- `crossref_numbering`: `"document"`（通し番号。論文の既定）か `"section"`（2.1。講義ノート・スライド・ポスターの既定）。付録は A1 か A.1。
- `{.unlisted}` は見出しを目次に載せない。
- 無いラベル・二重のラベルで `octavo check` は止まる。使っていないラベルは注意。

### 3.3 番号付きのブロック

```markdown
::: {.question #question-why title="Why is government the main actor?"}
Why is government at the centre of public policy?
:::

::: nb
Unnumbered blocks need no label.
:::

::: {.restate #question-why}
:::

::: {.list-of .question}
:::
```

| 種類 | 番号 |
|---|---|
| `case`、`question` | 1つの通し（事例1.1、論点1.2） |
| `theorem`、`lemma`、`proposition`、`corollary`、`definition`、`example` | もう1つの通し |
| `aside`、`nb`、`memo`、`remark` | なし |

- ラベルは種類から始める（`#question-why`）。`@question-why` は「論点1.2」。
- `restate` は番号付きでもう一度示す。`list-of` は指定した種類をすべて並べる（`.titles` は番号・題・ページだけ、`.list-of` だけなら番号付きのすべての種類）。
- 番号は図と同じく `#` の節ごとに戻る。Word では段落スタイル `Theorem`。
- 設定の `theorem_envs` で名前を変えたり種類を足したりする:

```toml
[theorem_envs]
case = "Example case"
claim = { name = { ja = "主張", en = "Claim" }, counter = "case" }
hint = { name = "Hint", numbered = false }
```

### 3.4 数式

```markdown
The estimate is $\hat\beta = {{coef_x:.3f}}$, with $y_i \sim \mathcal{N}(\mu, \sigma^2)$.

$$
\begin{aligned}
y_i &= \beta_0 + \beta_1 x_i + \varepsilon_i \\
\operatorname{Var}(\varepsilon_i) &= \sigma^2
\end{aligned}
$$
```

- LaTeX の書き方で書く。Typst の数式、Word の数式になり、LaTeX ではそのまま。
- `$…$` の内側に空白を入れない。ドル記号そのものは `\$`。別行立ての式は前後に空行を置いて単独の行に。`align` ではなく `aligned`。
- 1行の `\newcommand{\E}{\mathbb{E}}` はどこに書いても（本文でも付録でも）全体で効く。演算子は `\newcommand{\Cov}{\operatorname{Cov}}`（`\DeclareMathOperator` ではなく）。
- 桁区切りのある値は数式の外に置く（`$N$ = {{n_obs}}`）。

### 3.5 図

```markdown
![Officials by level of government[^src]](../assets/figures/staff.png){#fig-staff width=70%}

::: {.figure-note}
Source: National Personnel Authority, *Annual Report 2025*.[^checked]
:::

[^src]: Full-time staff only.
[^checked]: Retrieved 1 October 2026.
```

- パスは原稿からの相対: `docs/<name>/` からは `../../assets/figures/x.png`。`.png` と書く。Typst と LaTeX は隣の `.pdf` を、Word は `.png` を使う（`figure_ext` で変えられる）。
- `figure_width` が既定の幅。`{width=…}` で個別に（スライドでは無視され、残りの場所いっぱいになる）。
- 図の直後（表ならキャプションの行の後）の `::: {.figure-note}` に出典や注を書く: 小さな字で同じページに、キャプションには入らない。
- 写真は `figures/` に置いてそこから貼る。`.jpg` と `.png` はどの出力でも使える。Octavo は縮めない。
- **Typst で描く図**: `figures/<name>.typ`（`octavo new figure <name>` が `diagram(nodes, edges)` 付きで書く）を、それか `figures/_*.typ` が変わるたびに `octavo build` が `assets/figures/<name>.pdf` と `.png` に描く。Typst の根はプロジェクトなので、`json("/assets/values/analysis.json")` で分析の数値が読める。

```typst
#diagram(
  (
    z: (2, 0, [Background $Z$]),
    x: (0, 1.6, [Education $X$]),
    y: (4, 1.6, [Income $Y$]),
  ),
  (("z", "x"), ("z", "y"), ("x", "y")),
)
```

### 3.6 表

- **原稿の中に**: Markdown の表の下に `: Caption {#tbl-name}`。
- **分析から**: `ov_table(tab, "summary")` が `assets/tables/summary.{typ,tex,md}`（中身だけ）を書く。原稿はキャプションの行だけで置く: `: Descriptive statistics {#tbl-summary}`。
- **手で作る**: `tables/<name>.csv` を `octavo build` が同じ3つのファイルにし、同じように置く。1行目が見出し。中身のあるセルの右の空いた1行目のセルはそれと結合し、そのとき2行目も見出しになる。数字だけの列は右寄せ、長い文の列は折り返す。セルは文字としてそのまま。UTF-8（BOM 付きも可）か Shift_JIS を読む。Octavo は BOM を書かない。VS Code では表として編集できる（「表として編集」）。
- `assets/tables/` に、どちらが作ったのでもないファイル（`octavo build が … から作った` の見出しも `octavo:placeholder` もない）があれば、上書きしないようにビルドを止める。

### 3.7 引用

- `@key`、`[@key, p. 3]`、`[@key; @key2]`、`[-@key]`（年だけ）。所有格は `\poscite{key}`（"Smith and Taylor's (2003)"。日本語では後ろに「の」を書く）。
- 文献一覧は最後に入る。論文の最後の節の `# References` は場所を示すだけ。別の場所に置くには `::: {#refs}` + `:::`。
- `@PRIORWORK:<doi>` / `@{PRIORWORK:<doi>}` は、Priorwork が引用したがまだ `.bib` にない論文の印（[7.3](#73-priorwork)）。
- `@fig-…`、`@tbl-…`、`@eq-…`、`@sec-…` とブロックのラベルは参照で、引用ではない。

### 3.8 一部の出力にだけ入れる

```markdown
::: {.no-slides}
Fill-in-the-blank space and detailed footnotes: handout only.
:::

::: {.slides-only}
Figures and short prompts: slides only.
:::
```

| クラス | 残るところ |
|---|---|
| `.no-slides` | スライドと台本のほかすべて（ふつうの「プリントだけ」） |
| `.slides-only`（`.slide-only`） | スライドと台本 |
| `.pdf-only`、`.word-only`、`.tex-only`、`.poster-only` | その出力だけ |
| `.print-only` | PDF・Word・LaTeX |
| `.screen-only` / `.no-screen` | 投影するスライドだけ / それ以外すべて（`slides-handout` と使う） |
| `.no-anonymous` / `.anonymous-only` | `--anonymous` で落とす / そのときだけ残す |
| `.on-slides` / `.on-poster` | `slides_select` / `poster_select` が `marked` のとき、スライド・ポスターに選ぶ |

- `only-X`、`X-only`、`no-X`、`not-X` は、どの出力名・バックエンド名・プロファイルでも使える。
- 行の中では `[words]{.slides-only}`。箇条書きの中ではフェンスを字下げしてよい。**開きの `:::` の前には空行が要る**（pandoc が文字として出してしまうものと、どの出力にも当たらないクラスを `octavo check` が知らせる）。
- `::: notes` は話すことのメモ。台本（と Beamer）だけに残る。スライドの PDF の隣にも、発表用の画面 pdfpc のメモのファイル `<name>.pdfpc`（pdfpc の JSON 形式 2）として書く。メモは Markdown のままで、参照は番号に、引用は著者と年に直す。ほかのプログラムや手で変えられたファイルは置き換えず、そう知らせる（消して組み直せば、また書く）。メモがなければ作らない。
- 結果でない数字は `[40%]{.no-lint}` か `::: {.no-lint}` で `octavo check lint` から外す。設定の `lint_accepted` に認める文字列を並べてもよい。
- 前の `.handout-only` もまだ使える（講義ノートでは `.no-slides` と同じ）。

### 3.9 改ページ・スライドの区切り・スライドの題

```markdown
## A long heading for the handout {slide-title="Short title"}

\newslide

### A heading that stays on the same slide {.same-slide}

\newslide{Another title}
```

- `\newpage`（か `\clearpage`）を単独の行に: PDF・Word・LaTeX で改ページ。
- `\newslide`: 前のスライドの題に「（続き）」を付けた新しいスライド。`\newslide{Title}` で題を、`\newslide{}` で題なし。スライド以外では無視。前の書き方は `::: {.slide title="…"}` + `:::`。
- `{.same-slide}`: 見出しを今のスライドに太字で置く。
- `{slide-title="…"}`: スライドでだけ別の題（回の `#` ならスライドの束の題）。
- 見出しの `{.no-title}`: 題を出さない新しいスライド（プリントには見出しが残る）。
- はみ出したスライドは「題（続き）」の新しいスライドに続き、ビルドがそう言う。題のないスライドのはみ出しは知らせるだけ。
- **スライドの階層**: スライドだけの文書（`outputs: [slides]`）で `#` と `##` があれば `##` が1枚、1階層だけなら見出しごとに1枚。講義ノートではノート全体から1度だけ決める: ふつうは `#` が回、`##` が節、`###` が1枚。

### 3.10 回

```markdown
\session{Session 3: policy and government} {#third subtitle="Public policy" date="2026-10-14"}
```

- 冒頭に `sessions: true`: `#` の見出しごとに1回（回ごとにスライドの束と台本が1つ）。見出しの `{#id}` が名前になり（`<name>-<id>`）、なければ `<name>-01`、`-02`、…。
- **区切り**: `\session{…}` の行（か前の `::: {.session …}`）が1つでもあれば、区切りが回を決め、`#` はふつうの見出しになる。波かっこの中が題（空なら回の最初の見出しが題になる）。`{…}` には `#id`、`subtitle`、`date`、`author`、`institute`。最初の区切りより前はプリントだけ。
- 区切りの後に何もない回はスライドを作らない。なくなった回のスライドは次のビルドで消える。
- 回はプリントでも改ページから始まる。スライドの番号はプリントの番号。

### 3.11 脚注・URL・付録

- `[^name]` + `[^name]: text`、または行の中に `^[text]`。講義ノートでは脚注の本文を同じ回に書く（ほかの回に書いた脚注はその回のスライドから見えない）。
- `<https://…>` は URL が見えるリンク。`[words](https://…)` は印刷すると URL が見えない。
- `# Title {.appendix}` からが付録（A、B、…）。論文の `appendix.md` も同じ。プリントでは本文・文献・付録の順（別の PDF にすることは [4.2](#42-論文) と [4.3](#43-講義のプリント)）。

### 3.12 1行に1文

```bash
octavo fmt my-paper            # 文の途中の改行、1行に複数の文がある所を示す
octavo fmt my-paper --apply    # 書き換える
```

`fmt` は文の途中の改行をつなぎ、日本語の行をかっこの外の「。」ごとに改行する。コード・数式・コメント・表・見出し・`:::` の行・強制改行には触れず、英語の行は分けない。

### 3.13 2つの言語の原稿

```bash
octavo new paper my-paper --lang en        # 既にある論文の横に: docs/my-paper/my-paper.en.md
octavo translation my-paper.en              # 節ごとに: 合っているか、何が違うか
octavo translation my-paper.en --print sec-intro   # 1つの節を揃えるための材料
octavo translation my-paper.en --mark sec-intro    # 「合わせた」と記録する
octavo build my-paper.en --compile          # build/pdf/my-paper.en.pdf
```

`docs/<name>/<name>.en.md`（か `.ja.md`）は、同じ文書の別の言語の版。`<name>.md` が主の原稿で、言語はどちらでもよい。言語違いの原稿は `<name>.en` という名前の文書になる。付録は `appendix.en.md`、体裁は `main.typ`（`main.en.typ` があればそれ）。分析・図表・書誌・ラベルは主の原稿と共有する。組み方（`outputs`、`sessions`、番号、付録とスライドの設定）は主の原稿の冒頭から受け継ぐ。言語で変わるもの（`lang`、引用の書式と形、字数の上限、フォント、文章のルールのパック）は受け継がない。

- 節は、ラベルがあればラベルで、なければ同じ見出しの下での順番で対応させる。冒頭の title・subtitle・abstract は1つの節（`_front`）として数える。対応する節どうしで、`octavo translation` は参照・ラベル・引用・`{{値}}` を比べる。訳してもこれらは変わらない。
- `--mark` は両方の中身のハッシュ値を `docs/<name>/translation.json`（git に入れる）に書く。そのあとで変わった節は「主の原稿が変わった」「こちらの言語が変わった」「両方が変わった」と出る。`octavo check` は、それらの節、片方の原稿にしかない節、食い違いを注意として出す。
- `--print` は `notes/writing/terms.csv`（対訳表。あれば）も添える。Octavo は訳さない。材料はあなたか AI が使う。
- 図は言語ごとの版を持てる。`ov_figure(p, "trend.en")` が書いた `trend.en.pdf` と `.png` を、英語の原稿は `trend.*` の代わりに使う。原稿には `trend.png` と書いたままでよい。
- `bib tidy` が Zotero のコレクションを仕分けるのは、主の原稿の節だけ。

### 3.14 ロックした文章

```bash
octavo lock my-paper --line 42             # 42 行目の段落
octavo lock my-paper --line 42 --section   # その行のある節
octavo lock my-paper --document            # 原稿と付録をまるごと（題と要旨も）
octavo lock                                # すべてのロックと、変わっていないか
octavo lock --check                        # ロックした文章が変わっていれば終了コード 1
octavo lock my-paper --restore 3f9a        # ロックしたときの文章に戻す
octavo lock my-paper --accept 3f9a         # いまの文章を認めて、それをロックする
octavo lock my-paper --unlock 3f9a         # 印を外す
```

ロックは、文章の上の印（`<!-- lock: ID -->`、`<!-- lock section: ID -->`、`<!-- lock document: ID -->`）と、原稿の横の `locks.json` に控えた文章からなる。どちらも git に入れる。**ロックした文章は直さず、提案だけする**。`--accept` と `--unlock` は利用者に任せる。改行の位置、コメント、文章の移動、`{{…}}` に入る数値は変更に数えない。`octavo bib rekey` による引用キーの付け替えも同じ。印ごと消された文章も `--restore` で戻る。`octavo check` は変わったものを並べる（注意だけで、致命的とはしない）。`octavo revise` と、推敲をする `octavo ai` は、ロックした文章には何も提案しない。手で書いた印（`<!-- lock -->`）にはまだ控えがない。その文章に `octavo lock my-paper --line N` をすると控えを取る。

---

## 4. 出力

### 4.1 出力

| 出力 | 作るもの | 置き場 |
|---|---|---|
| `pdf` | PDF。原稿の横に `main.typ` があれば論文の体裁、なければ組み込みの A4 プリント | `build/pdf/<name>.pdf`（論文は `build/pdf/<name>/main.pdf` とそのコピー `build/pdf/<name>.pdf`） |
| `slides` | スライド（回ごとに1つ） | `build/slides/<name>.pdf`、`<name>-slides-<session>.pdf`。`::: notes` があれば、それぞれの隣に `.pdfpc` |
| `slides-handout` | `.screen-only` を除き `.no-screen` を入れたスライド | `build/slides-handout/` |
| `script` | 縮めたスライドとその `::: notes`（A4） | `build/script/<name>-notes.pdf`、`<name>-notes-<session>.pdf` |
| `poster` | ポスター | `build/poster/<name>.pdf` |
| `word` | Word | `build/word/<name>.docx` |
| `tex` | LaTeX のソース（原稿の横に `main.tex` があればそれ）。組むには TeX が要る | `build/tex/` |
| `beamer` | LaTeX のスライド | `build/beamer/` |

```bash
octavo build                          # every document, every output it names
octavo build my-paper --to word       # one document, one output
octavo build --compile                # typeset to PDF as well
octavo build course-third --to slides # one session's deck
octavo build --to all --compile
octavo targets                        # the output names
```

- `outputs:` がなければ `pdf`。前の名前（`typst`、`typst-slides`、`typst-notes`、`docx`、`latex`）と `targets:` も同じように読む。
- `--no-analysis` は分析を実行せずに組む。`--json` は出力の場所（`compiled`）を返す。
- `octavo watch` は保存のたびに組み直す。
- `octavo preview-server` は VS Code のプレビューが動かすもの。動き続け、頼まれたら組み（標準入出力に1行1つの JSON）、Typst を動かしたままにするので、保存してから0.1秒ほどで映る。`build/` にできるものは `octavo build` と同じ。付録を別の PDF にするプリントは、付録までの1冊（`<名前>.preview.pdf`）を映す。
- 引用は、変わったときだけ組み直す。結果を出力の隣（`.<名前>.octavo-cites.json`）に置き、引用・`.bib`・CSL・メタデータが同じあいだは使い回す。スライドを「（続き）」に分けた場所も同じように覚えておく（`<デッキ>.octavo-cuts.json`）。

### 4.2 論文

- 原稿の横の `main.typ` は利用者が手で持つ体裁。今のものはほぼ空で、`#show: octavo-article.with(…)` だけ。体裁そのものは `article.typ` で、ビルドのたびに横に書き直す（日本語は LaTeX の jsarticle、英語は article 11pt に倣う）。題・著者・`institute`・`email`・日付は冒頭から入る（`octavo-article.with` の `auto`）。そこに書けば上書きする。投稿先に合わせる変更は `#show` の行の後に書くか、`octavo template copy paper/article.typ`。
- 1ページ目に分量（注を除いた・含めた語数または字数、要旨、図・表の数）が出る。`counts: none` で消える。
- `# Abstract` が要旨。`article.typ` より前に作った論文は自分の `main.typ` のまま。移るには `main.typ` の名前を変えて `octavo new paper <name>`。
- 付録（`appendix.md`）は別の PDF `build/pdf/<name>-appendix.pdf` になり、A-1、A-2、… と番号が付く。本文と付録の間の参照は番号の文字で入る。`appendix_separate: false` で本文の後ろに1つの PDF にする。
- `--anonymous` は [8.2](#82-匿名の査読)。

### 4.3 講義のプリント

`pdf` に `main.typ` のない文書は、組み込みの A4 の体裁になる: 表紙、i、ii、… の目次、1から始まる本文、jsarticle に倣った組み方（11pt、1ページ36行）、BIZ UDゴシックと Inter。

| キー | 既定 | 内容 |
|---|---|---|
| `first_section` | `1` | `0` でガイダンスの回を「0」にする |
| `pagebreak` | `"session"` | `"session"`: 区切りと、付録の `#` ごと（区切りがなければ `#` ごと）、`"section"`: `#` ごと、`"none"`: 区切りでだけ |
| `font`、`fontsize` | BIZ UDゴシック + Inter、`"11pt"` | |
| `toc` | `sessions` のときオン | 目次 |
| `date_format` | `"%Y年%-m月%-d日"`（英語は `"%B %-d, %Y"`） | |
| `appendix_separate` | `true` | 付録を `<name>-appendix.pdf` に |
| `appendix_after_references` | `true` | `false`: 本文・付録・文献の順 |

**回ごとの PDF** は、全体を組んだものから切り出す（ページ番号・目次・番号は全体のまま）:

```bash
octavo build course --sessions                     # build/handouts/course-<session>.pdf
octavo extract course --session third --cover      # 1つ以上の回（カンマ区切り）を表紙付きで
octavo extract course --pages 12-19                # 印刷されたページ番号で
```

付録の章（`#`）も1つずつ切り出す。`# Report {.appendix #report}` は `course-report.pdf`、印がなければ
`course-A.pdf`、`course-B.pdf`（1つだけなら `--session report`）。

### 4.4 スライド

| キー | 既定 | 内容 |
|---|---|---|
| `slides_aspect` | `"16-9"` | `"4-3"` |
| `slides_accent` | `"#0e2f92"` | `"none"` で黒だけ |
| `slides_numbering` | `"none"` | 見出しの番号（`"1."`、`"1.1"`） |
| `slides_section_slides` | `false` | `#` の節ごとに区切りのスライド |
| `slide_level` | `"none"` | 1枚のスライドになる見出しの段（`3` なら `###`）。`"none"` なら原稿から決める（講義ノートは `###`、ほかは いちばん浅い段の1つ下）。Beamer にも効く。Typst のスライドでは、それより上の見出しも、原稿で下に何も書いていなければ題だけの1枚になる |
| `slide_deeper_headings` | `"subheading"` | それより深い見出し: `"subheading"` は1枚の中の小見出し、`"slide"` はそれぞれ1枚 |
| `slides_running_header` | `true` | 左上に節の名前 |
| `slides_font` | BIZ UDゴシック + Inter | |
| `slides_bibliography` | 講義のスライドは `slide`、発表は `off` | `slide`、`off`、`sheet`（A4 の `<deck>-references.pdf`）、`both` |
| `slides_select` | `all` | `marked`: `.on-slides` の部分とその上の見出しだけ |

前の名前 `typst_slides_*` も読む。図はスライドの残りの場所に合わせる。

### 4.5 ポスター

```markdown
---
title: Counting how policy is made
author: [Author One, Author Two]
institute: Example University
event: Example Conference 2026
date: 2026-10-14
logo: ../../figures/logo.png
qr: https://example.org/paper
qr_label: The paper
outputs: [poster]
poster_grid: 3x2
poster_rows: [2, 1]
---

# Question

# Results {span=2}

# Notes {cell="3,2"}
```

| 書き方 | 意味 |
|---|---|
| `#` の見出しごと | 1つのマス。左上から順に埋める |
| `{span=2}` / `{rows=2}` | 2列分の幅 / 2行分の高さ |
| `{cell="3,2"}` | 3列目・2行目（1から数える） |
| `poster_size` | `a0`（既定）、`a1`、`a2`、`b0`、`b1`（JIS の B）、または `1189x841mm` |
| `poster_orientation` | `portrait`（既定）、`landscape` |
| `poster_grid`、`poster_rows` | 列 x 行（`2x3`）、行の高さの比 |
| `logo`、`qr`、`qr_label` | 題の帯の左のロゴ、右の QR コード |
| `poster_select: marked` | `.on-poster` の部分だけ（論文からポスターも: `outputs: [pdf, poster]`） |
| `poster_font` | 書体 |

マスに収まらない中身はビルドのときに知らせ、PDF に赤で示す。置けないマスがあればビルドを止める。

### 4.6 Word と LaTeX

- Word では見出し・キャプション・式に番号を文字で書き入れ、参照はリンクにする。`octavo template copy word` で `templates/word/reference.docx` を書き出し、Word でスタイルを直す（別のものは `docx_reference`）。
- LaTeX には TeX が要る（Linux では `octavo setup --with-tex`）。論文の横の `main.tex` がその体裁で、Octavo は latexmk を実行しない。Octavo のテストは LaTeX を組んでいない。

---

## 5. 設定

### 5.1 octavo.toml

TOML: `キー = 値`、まとまりは `[名前]` の下、分析は1つずつ `[[analysis]]` の下に書く。TOML には「値なし」がないので `"none"` と書く。知らないキーは注意が出る。前に作ったプロジェクトは `octavo.config.py`（Python の辞書、`CONFIG = {...}`）で、注意を出しながらそのまま読み、`octavo migrate --toml` で `octavo.toml` に書き換えられる（[2.4](#24-前の版で作ったプロジェクト)）。主なキー:

| キー | 内容 |
|---|---|
| `documents` | どのファイルが文書か（`[documents.docs]` に `src = "docs/*/"`） |
| `analysis` | `.qmd`: `[[analysis]]` に `src = "analysis/*.qmd"`、`manual`、`deps` も |
| `bib_file` | `.bib` |
| `csl`、`csl_locale` | 引用のスタイル（zotero.org/styles の ID かパス）とそのロケール |
| `japanese_citation_form`、`citations_by_language` | 文献一覧の日本語文献（[7.1](#71-bib-とスタイル)） |
| `hyphenated_initials`、`hyphenated_initials_by_entry` | ハイフンでつないだ名の略し方（[7.1](#71-bib-とスタイル)） |
| `lang` | 原稿の言語（`ja` / `en`）。原稿の冒頭に書けばそちらが勝つ。`bib tidy` が Zotero に作るコレクションの名前は、最初の文書の言語 |
| `meta` | `title`、`author`、`affiliation`、`email` の既定 |
| `crossref_numbering` | `"document"` / `"section"` |
| `theorem_envs` | 番号付きブロックの種類 |
| `figure_width`、`figure_ext` | 図 |
| `values_dir`、`figure_dir`、`table_dir`、`figure_src_dir`、`table_src_dir` | フォルダ |
| `value_float_format`、`value_thousands_sep` | 数値の見え方 |
| `word_limit`、`char_limit`、`abstract_word_limit`、`abstract_char_limit` | 投稿の分量の上限 |
| `anonymous_drop_meta` | `--anonymous` で消す冒頭のキー |
| `lint_accepted`、`bib_accepted` | 認める検出。前者は文字列の並び。後者は `.bib` の項目の表で、`smith2020 = { "ページも DOI もない" = "理由" }`。その文献の指摘をすべて認めるなら `smith2020 = "理由"` |
| `slides_*`、`poster_*`、`first_section`、`pagebreak`、`font`、`fontsize`、`toc`、`date_format` | 見た目（[4](#4-出力)） |
| `appendix_separate`、`appendix_after_references` | 付録 |
| `docx_reference` | Word のスタイル |
| `zotero_collection`、`zotero_linked`、`zotero_write` | Zotero（[7.2](#72-zotero)） |
| `ai_url`、`ai_model`、`ai_timeout`、`ai_allow`、`ai_private` | `octavo ai` の AI（[9.7](#97-ai-に決まった仕事を頼むoctavo-ai)） |
| `writing`、`writing_off` | 文章のルールのパック（[9](#9-ai-アシスタントのための文章のルール)） |
| `replication_exclude` | 再現用パッケージから除くもの |
| `inputs`、`data_hash_derived` | ほかのプロジェクトやフォルダーのデータ、`HASHES.json` に派生データを入れるか（[6.8](#68-データ)） |
| `out_dirs` | 出力の置き場 |

### 5.2 文書ごとの設定

次のキーは原稿の冒頭にも書け、そのときはその文書だけに効く（名前は設定と同じ）: `outputs`、`sessions`、`lang`、`csl`、`csl_locale`、`reference_section_title`、`japanese_citation_form`、`citations_by_language`、`crossref_numbering`、`word_limit`、`char_limit`、`abstract_word_limit`、`abstract_char_limit`、`slides_*`、`slide_level`、`slide_deeper_headings`、`poster_*`、`first_section`、`pagebreak`、`font`、`fontsize`、`toc`、`date_format`、`appendix_separate`、`appendix_after_references`、`writing`、`writing_off`。綴りを誤ったキーはビルドのときに知らせる。ビルドは `[settings] 原稿から: …` と表示する。

### 5.3 コマンドで設定を変える

```bash
octavo config                                  # 設定とその値
octavo config set slides_aspect 4-3            # octavo.toml の1行
octavo config unset slides_aspect
octavo config --doc my-paper set word_limit 8000   # 原稿の冒頭の1行
```

`set` は書く前に確かめ、複数行にわたる値は書き換えない。

---

## 6. 分析

### 6.1 結果が原稿に届くまで

```
analysis/*.qmd  --quarto-->  assets/values/<qmd>.json   本文の {{name}}
                             assets/figures/*.pdf|png   図
                             assets/tables/*            表
```

Octavo は R を読まず、Quarto の出力も読まない。`quarto render` を実行し、このファイルを読むだけ。`.qmd` ごとに `assets/values/<その名前>.json` を持ち、原稿からはすべてが見える（同じ名前が2つにあれば注意が出て、後のものが勝つ）。値のない名前は `{{name}}` のまま残り、知らせる。

### 6.2 R の補助（octavo.R）

```r
source(if (file.exists("octavo.R")) "octavo.R" else file.path("analysis", "octavo.R"))

ov_value("n_obs", nrow(d))              # {{n_obs}}
ov_value("coef_x", coef(m)[["x"]])      # {{coef_x}}、{{coef_x:.2f}}
ov_value("p_x", ov_pval(pv))            # ".023"、"< .001"
ov_figure(p, "trend")                   # ggplot か描く関数 -> trend.pdf、trend.png
ov_table(tab, "summary")                # データフレーム -> summary.typ、.tex、.md
```

- この `source()` の行は、Render のとき（作業フォルダは `analysis/`）にも、チャンクだけを実行するとき（Run Cell。プロジェクトの直下）にも `octavo.R` を見つける。よそから持ってきた `.qmd` も同じ行にする。
- `ov_figure(x, name, width, height)`、`ov_table(x, name, notes, align, groups, indent, size)`: `groups = c(Demand = 1, Hiring = 6)` は1行目と6行目の前に見出しの行を入れ、その下の行を字下げする。`size = 9.5` はポイントでの文字の大きさ。
- `ov_palette(n)`、`ov_tint(col, 0.6)`、`ov_scale_colour_cud()`、`ov_scale_fill_cud()`: どの色覚でも見分けられる色。
- Render の外（チャンクだけの実行）では、どの `.qmd` のものか分からないので、`ov_value()` は値を
  表示するだけで何も記録しない。`options(octavo.values = "<qmd の名前>")` を指定すれば書く。図と表の
  関数はいつもどおり書く。
- `ov_root()` はプロジェクトのフォルダ（`file.path(ov_root(), "data", "raw", "x.csv")`）。
- `octavo.R` に要るのは素の R だけ（ggplot を渡したときだけ ggplot2）。値のファイルの `_session` に R とパッケージの版を残す。

### 6.3 Python の補助（octavo_helper.py）

```python
ov_value("n_obs", len(d))
ov_value("coef_x", model.params["x"])
ov_figure(fig, "trend")
ov_table(tab, "summary")
```

名前も書くファイルも R と同じ。`ov_table` の groups は0から数える。`ov_style()`（図を作る前に）は日本語の書体と埋め込める書体を設定する。要るのは標準ライブラリだけ（渡されたときだけ matplotlib・pandas）。`requirements.txt` には `ipykernel`、`nbformat`、`nbclient`、`pyyaml` が入る。

### 6.4 数値の見え方

| 値 | 例 | 表示 |
|---|---|---|
| 整数 | `nrow(d)`、`len(d)` | `1,523` |
| 小数 | `coef(m)[["x"]]` | `0.342`（`value_float_format`、3桁） |
| 文字 | `ov_pval(p)` | そのまま |

本文の `{{name:.2f}}` か `ov_value(..., fmt = ".2f")` で書式を決める。ちょうど整数になる小数も小数のまま（`2.000`）出る。わざとそうしている。

### 6.5 分析を実行するとき

```bash
octavo analysis                   # 古くなった .qmd
octavo analysis run               # 古いものをすべて実行（手動のものも）
octavo analysis run analysis/02-model.qmd   # これを、最新でも実行
octavo analysis mark-fresh analysis/00-fetch.qmd   # 実行せずに最新として記録
octavo analysis run --keep-cache   # 実行結果も残す（analysis prose のため）
octavo analysis prose analysis/02-model.qmd   # 地の文だけ変わった: コードを実行せず HTML を更新
octavo check values --diff        # 前回の実行で変わった本文の数値
octavo check values --diff my-paper-v1-submitted   # git のタグから
```

- `octavo build` は、`.qmd` か `deps` のファイルの中身が前回の実行から変わったときに実行する（ブランチの切り替えや clone し直しでは古くならない）。`.qmd` が失敗すればビルドを止める。Quarto がなければ注意だけ。
- `manual = true`（時間のかかるデータの整形・取得）: `octavo build` は実行せず、古いことを知らせるだけ。
- 1つがもう1つの材料になるときは順に並べる。実行がそこに来たときに古さを確かめ直す。

```toml
[[analysis]]
src = "analysis/01-clean.qmd"
manual = true

[[analysis]]
src = "analysis/02-model.qmd"
deps = ["data/derived/*"]
```

- `.qmd` が自分の冒頭で同じことを言ってもよい（設定にそのファイルの項目があればそちらが勝つ）:

````markdown
---
title: "Fetch the raw data"
octavo:
  manual: true
---

```{r}
out <- "../data/raw/survey.csv"
if (file.exists(out)) knitr::knit_exit("Already fetched. Move the file away to fetch again.")
```

```{r}
download.file("https://example.org/survey.csv", out)
```
````

- 生データの取得は専用の `analysis/00-fetch-<source>.qmd`（手動）にし、ファイルがあれば取得を飛ばし（`knitr::knit_exit()` を単独のチャンクに）、出所と日付を `data/raw/README.md` に書く。

### 6.6 環境とパッケージ

```bash
octavo env                          # requirements.txt から .venv（uv）。renv に knitr・rmarkdown と .qmd が使うパッケージ
octavo analysis missing analysis/model.qmd   # 使っているのに入っていない R のパッケージ
octavo analysis install analysis/model.qmd   # それをプロジェクトの renv に入れる
```

- `octavo env` は `library(x)` / `x::f()` が使うパッケージをすべて入れる。R の `.qmd` が失敗したときは、それが使っていて足りないものを入れてもう一度実行する。どちらも `renv.lock` に記録する。CRAN にないものは、入れるコマンド（`renv::install("user/repo")`）とともに名前を出す。
- R で `install.packages()` したら `renv::snapshot()`。git に入れるのは `requirements.txt` と `renv.lock` で、ライブラリそのものは入れない。
- Linux では、パッケージは Posit Package Manager からビルド済みで入る。読み込むときにシステムのライブラリが要るものがある（quanteda.textplots が使う igraph は GLPK が要る）: `octavo setup` が入れ、`octavo doctor` が知らせ（「システムのライブラリ」）、「cannot open shared object file」で失敗したときは apt の行を出す。
- 記録はあるが使っていないパッケージについての `renv::status()` の「out-of-sync」は害がない。
- Python の分析だけのプロジェクトには renv を作らない。`octavo analysis run` は `.venv` を自分で使う。

### 6.7 .qmd だけのプロジェクト、ほかの言語

プロジェクトに原稿がなくてもよい: Quarto で書くレポートは `analysis/` に置き、`octavo env` / `octavo analysis run` が面倒を見る。原稿がないことを `octavo check` と `octavo build` は問題にしない。出力は `.qmd` の横にできる。Quarto の Typst の PDF で原稿と同じ書体を使うには:

```yaml
format:
  typst:
    papersize: a4
    include-in-header:
      text: |
        #set text(font: ((name: "Libertinus Serif", covers: "latin-in-cjk"), "BIZ UDMincho", "Noto Serif CJK JP"))
```

ほかの言語も、`assets/values/<任意>.json` に `{"name": value}` を、`assets/figures/` に図（`.pdf` と `.png`）を、`assets/tables/` に表を書けば使える。

### 6.8 データ

| 置き場 | 何を置くか | 誰が書くか | git |
|---|---|---|---|
| `data/raw/` | 入手したままのデータ | 人（か、取得用の `.qmd`）。**分析は書き換えない** | 入れない |
| `data/raw/README.md` | 出所、取得日、利用条件 | 人 | 入れる |
| `data/derived/` | 分析が作った中間データ | `.qmd` | 入れない |
| `data/HASHES.json` | `data/` の中身のハッシュ値（sha256 と大きさ） | `octavo data hash` | 入れる |
| `assets/values/`、`assets/figures/`、`assets/tables/` | 原稿に入る数値・図・表 | `.qmd`（`ov_value` / `ov_figure` / `ov_table`） | 入れる |
| 入力（`inputs`） | ほかのプロジェクトやフォルダーのデータ | 持ち主。**こちらからは書かない** | 持ち主の側で決まる |

```bash
octavo data hash                       # data/ と、deps にある入力のファイルのハッシュ値を data/HASHES.json に書く
octavo data status                     # 記録と今の中身を比べる（全部読む）
octavo data track data/raw/typed.csv   # data/ の中のファイルを1つ git に入れる
octavo data inputs                     # 宣言した入力: 場所、あるか、コミット、相手の古い分析
octavo data inputs prep                # その入力の場所だけ（1行）
octavo data inputs --json
```

- `data/` は git に入らないので、`data/raw/README.md`（どこから来たか）と `data/HASHES.json`（中身は何だったか）が「そのとき使ったデータ」の記録になる。データを足した・差し替えたときに `octavo data hash`。`HASHES.json` は手で書き換えない。
- `octavo check` の「データのハッシュ値」は、記録と今の中身が違えば知らせる（警告）。大きさと更新時刻が前に読んだときと同じファイルは読み直さない（控えは `~/.cache/octavo/hashes/`。消してよい）。`octavo data status` は全部読む。
- 既定では `data/derived/` も記録する。分析をやり直すたびに「中身が違う」と出るのが煩わしければ、`data_hash_derived = false` で `data/raw/` と入力だけにする。
- **どのファイルにも当たらない `deps`**（名前の打ち間違い、まだ作っていない、clone した直後で `data/` が空）は、`octavo analysis` と `octavo check`（「分析の入力」、警告）が名指しする。`data/derived/*` のように「このフォルダーにあるもの全部」と書いたものは、フォルダーがあれば空でも知らせない。

**入力**: 同じデータをいくつものプロジェクトで使うときは、複製も、`.qmd` に `../` を書くこともせず、使う側が宣言する。

```toml
data_hash_derived = false              # data/derived/ を HASHES.json に入れない

[inputs]
prep = "../survey-prep"                # プロジェクトからの相対パス
census = "/mnt/share/census-2020"      # 絶対パス

[[analysis]]
src = "analysis/02-model.qmd"
deps = ["prep:data/derived/panel.parquet", "census:tables/*.csv"]
```

```bash
export OCTAVO_INPUT_PREP=/data/projects/survey-prep   # この機械での場所。設定は書き換えない
```

```r
panel <- arrow::read_parquet(ov_input("prep", "data/derived/panel.parquet"))
```

```python
panel = pd.read_parquet(ov_input("prep", "data/derived/panel.parquet"))
```

- 名前は英字で始まる2文字以上（英数字・`-`・`_`）。値はフォルダーで、相手は**どんなフォルダーでもよい**。データと前処理だけのプロジェクト（[6.7](#67-qmd-だけのプロジェクトほかの言語)）を「持ち主」にするのが基本の形。
- `ov_input(name, path)` はファイルの場所を返すだけ（`path` を省けばフォルダー）。入力が宣言されていない・フォルダーが無い・ファイルが無いときは、どれが無いかと直し方を言って止まる。`octavo` が実行するときは場所を環境変数で渡す。Run Cell や `quarto render` のときは `octavo data inputs <name>` に尋ねる。
- `deps` の `名前:パス` は、入力の中のファイルを見張る（グロブも書ける）。中身が変われば、その `.qmd` は古くなる。
- `octavo data hash` は、**`deps` に書いた入力のファイルだけ**を `HASHES.json` の `inputs` の下に記録する（入力のフォルダー全体は読まない）。相手が git のリポジトリなら、そのコミット（とコミットしていない変更の有無）も記録する。`octavo data status` と `octavo check` では `prep:data/derived/panel.parquet` の形で並ぶ。
- 相手が Octavo のプロジェクトなら、`octavo analysis` と `octavo data inputs` は、相手の `.qmd` が最後の実行のあとで変わっていれば知らせる。**知らせるだけで、相手の分析は実行しない。** 実行は持ち主のプロジェクトでする。入力のさらに入力は見ない。
- 入力のフォルダーが無いときも、`octavo analysis`・`octavo data inputs`・`octavo check` が知らせる。
- プロジェクトの中に `inputs/<name>/` があれば、設定の場所より先にそれを読む（再現用パッケージがこの形）。
- 相手が出した数値を本文で使うには、自分の `.qmd` で読んで登録し直す。相手の `.json` を `deps` に書いておけば、相手の数値が変わったときにやり直される。

```python
import json

prep = json.loads(ov_input("prep", "assets/values/01-prep.json").read_text(encoding="utf-8"))
ov_value("n_firms", prep["n_firms"]["value"])   # 本文では {{n_firms}}
```

**再現用パッケージ**（`octavo bundle --replication`、[8.3](#83-送った後)）に入るもの:

| もの | 入るか |
|---|---|
| `analysis/`、`assets/`、手で作った図表、`.bib`、環境の記録 | 入る |
| `data/derived/` | いつも入る（大きさを表示する。除くには `replication_exclude`） |
| `data/raw/` | `--with-raw-data` を付けたときだけ |
| `data/HASHES.json` | いつも入る |
| `deps` に書いた入力のファイル | `inputs/<name>/…` に、`--with-raw-data` を付けたときだけ |
| 相手が Octavo のプロジェクトなら、その `analysis/` と `data/HASHES.json` | いつも入る（`inputs/<name>/` に、出所の記録として。パッケージの中では実行しない） |

パッケージの中では `ov_input()` は `inputs/<name>/` を読み、`--standalone` は相対パスに書き換える。`--verify` は、入力のファイルを入れたときにだけ通る。

---

## 7. 文献・Zotero・Priorwork

### 7.1 .bib とスタイル

- `bib_file`（新しいプロジェクトは `literature/literature.bib`）は文献管理ソフトからエクスポートする（Zotero なら Better BibTeX の「自動更新」でキーが変わらない）。Octavo は書かない。
- `csl` がすべての出力のスタイル。`octavo csl get <id>` で取得し、`octavo csl list` で手元にあるものを示す。
- スタイルが名をイニシャルにするとき（同じ姓の別人を区別するときなど）、ハイフンでつないだ名は1文字にする。Chung-An Chen は「C. Chen」になる。中国語・韓国語のローマ字の名は、1つの名の音節をハイフンでつなぐため。`hyphenated_initials = "style"` でスタイルのとおりにし（Jean-Paul は「J.-P.」）、`[hyphenated_initials_by_entry]` で引用キーごとに変えられる（`sartre1943 = "style"`）。文献一覧の名は略さない。プリントも作る文書のスライドは、プリントと同じ相手との区別で組むので、同じ引用が同じ形になる。
- 日本語の文書では、`langid = {japanese}` の文献はスタイルによらず1つの日本語の形になる。`japanese_citation_form`: `standard`（山田太郎・田中花子（2020）「題」『誌名』12（3）: 1–20.）、`fullwidth`（（2020）…12巻3号、1–20頁。）、`period`（．2020．…）。`citations_by_language: false` で全体を `csl_locale` で組む。`.bib` の日本語の名前にはカンマが要る（`山田, 太郎`）。
- 形は部品の組（`templates/citations/japanese-forms.json`）。`octavo.toml` の `japanese_citation_forms` で形を足したり、組み込みの形の部品を変えたりできる。足した名前は、見本と一緒にサイドバーに出る。変わるのは文献一覧だけで、本文中の引用はスタイルのまま。

  ```toml
  japanese_citation_form = "mine"

  [japanese_citation_forms]
  mine = { base = "fullwidth", head = "{author}［{year}］" }   # fullwidth の括弧だけ変える
  standard = { stop = "" }                                     # 部品を1つだけ変える
  ```

  部品（と使える差し込み口）: `head`（`{author}`・`{year}`）、`article_title` と `book_title`（`{title}`）、`container`（`{container}`）、`editor`（`{editor}`）、`volume`（`{volume}`）、`issue`（`{issue}`、巻のあと）と `issue_alone`（巻がないとき）、`pages`（`{pages}`）、`pages_sep`（巻・号と頁のあいだ）、`chapter_pages`（`{pages}`、章の頁）、`stop`（終わり）。値のない部品はまるごと出ないので、号のない論文に「号」は残らない。

### 7.2 Zotero

```bash
octavo bib collections            # コレクションの一覧（入れ子）
octavo bib pull                   # zotero_collection（とその下）から .bib を取得
octavo bib login --user-id 1234567   # ウェブ API のキー（標準入力から読む）
octavo bib tidy                   # 案: メインを節ごとに仕分け、引用していないものは別に
octavo bib tidy --apply --keys smith2020,doe2019
octavo bib rekey zotero-keys.json  # Zotero で付け替えたキーに引用を合わせる
```

- `zotero_collection` はメインのコレクション（名前、パス `'A / B'`、またはその並び）で、`.bib` に入るのはこれ。`zotero_linked` はそれに材料を出すコレクション（サーベイごとに1つ）で、`.bib` には入らない。
- 同じ機械の Zotero はローカル API で読む（Better BibTeX が先）。なければウェブ API で、キーは共通の設定ファイル（[9.9](#99-priorworkrefolio-と共通の設定ファイル)。プロジェクトには置かない）。どの読み方でも、固定した引用キーを使う。Better BibTeX が入っているのに答えないときは、`bib pull` はほかの読み方に切り替えずに止まる（キーが変わりうるため）。ウェブ API が混んでいるときはやり直す。文献が1つも来なかったときは、中身のある `.bib` をそのままにする。
- `bib tidy` が読むのはメインと関連のコレクションだけ。どちらにもない引用はそう示す（`--library` を付けるとライブラリ全体も探す。1回目は時間がかかる）。写しを `~/.cache/octavo/` に持ち、2回目からは変わったところだけを読む。
- `bib tidy` はメインのコレクションを原稿のいちばん上の段の節ごとに仕分ける。引用している項目は、引用している節それぞれの `<メイン> / 01 はじめに` に入れる（原稿の順に番号。付録の節は `A1 …`、最初の見出しより前の引用は `00 冒頭`、原稿が2本以上なら `<メイン> / <文書名> / 01 …`）。どこにも引用していない項目は `<メイン> / 非引用文献`（`lang: 'en'` のプロジェクトでは `Not cited`）に移り、`.bib` には残る。利用者が作ったコレクションへの所属はそのまま。
- `bib tidy --apply` には `zotero_write = true` と書き込みのできるキーが要る。変えるのは項目がどのコレクションにあるかと、節のコレクション（作る・自分で作ったものが空になったら消す。`.bib` の横の `zotero-collections.json` に記録する。git に入れる）だけ。`--keys` で絞ると何も消さない。項目を消したり直したりしない。Better BibTeX で引用キーを固定していない項目は動かさない。実行する前に利用者に尋ねる。
- `bib rekey ファイル` は、Zotero でキーを付け替えたあと、原稿の引用を合わせる。読むのは記録 `{"renamed": [{"old": …, "new": …}]}`（Priorwork の `zotero-keys.json`。書き換えの履歴で、出てくるどのキーも最後の名前に直す。戻した記録なら、直した原稿も戻る）か、`{"old": "new"}` だけの表。すべての原稿（付録・翻訳も）と `notes/` の `@key`、`[-@key]`、`@{key}`、`\poscite{key}` を直す。コードの中は直さない。`.bib` は取り直す（`bib pull`）か、`--bib` で一緒に直す。`--dry-run` は数えるだけ。

### 7.3 Priorwork

Priorwork（先行研究サーベイの別のツール）は `literature/priorwork/` に書く: `<survey>.md`（本文。`.bib` のキーで引用する）、`<survey>.json`（目録。`draft`、`synthesis`、`complete`）、`<survey>.cards.json`（論文ごとのカード）。ほかの場所には書かない。

```bash
octavo priorwork                  # 届いたもの
octavo priorwork resolve --dry-run   # @PRIORWORK:<doi> -> .bib のキー（論文が .bib に入ったら）
octavo priorwork link             # サーベイのコレクション -> zotero_linked
octavo priorwork cards --json     # カード（引用キーごと）
octavo priorwork ask --workspace <folder> --kind start
octavo priorwork requests
```

**届いたものを原稿に取り込む**: 本文を原稿と合わせて読む。`complete` では、足す文がどの文に属するかを引用している（「場所」/ "Where"）。どこに入れるかを提案して利用者の答えを待ち、引用は書かれたまま残し、受け取り箱は直さない。`octavo check cites` は `PRIORWORK:` の印を分けて示し、Priorwork が要旨しか読んでいない引用文献を知らせる。

---

## 8. 確かめる・投稿の後

### 8.1 octavo check

```bash
octavo check                 # 全部。致命的な問題があれば終了コードが 0 でない
octavo check --strict        # 注意も数える
octavo check values          # {{…}} と値
octavo check cites           # 引用キーと .bib、.bib の問題
octavo check lint            # 本文に手入力した結果、ずれた入れ子の箇条書き
```

致命的: 図や表のファイルがない、解決しない `{{…}}`、仮の値、古い分析、無い引用キー、無い・二重のラベル、分量の上限を超えた。注意: ひな型の残り、使っていないラベル、`:::` の問題、文章のルールの名前、データのハッシュ値。

### 8.2 匿名の査読

```markdown
::: {.no-anonymous}
Acknowledgements: this research was funded by ...
:::
```

```bash
octavo build my-paper --anonymous
octavo bundle my-paper --anonymous     # まとめたファイルに著者名がないかも確かめる
```

`--anonymous` は `.no-anonymous` を落とし、`.anonymous-only` を残し、`anonymous_drop_meta` のキーを消し、`main.typ` のタイトル部分を切り替える（`flags.typ`）。次のふつうのビルドで元に戻る。

### 8.3 送った後

```bash
octavo bundle my-paper                 # submission-my-paper.zip。投稿システム向けに1つのフォルダにまとめる
octavo review returned.docx            # 共著者の変更履歴とコメント
octavo release my-paper v1-submitted   # タグ my-paper-v1-submitted と、GitHub Release に PDF（gh）
octavo data hash                       # data/HASHES.json
octavo data status                     # それから data/ が変わったか
octavo data track data/raw/typed.csv   # data/ の中のファイルを1つ git に入れる
octavo bundle --replication            # 分析・値・図・表・設定・ハッシュ値
octavo bundle --replication --standalone  # 同じものを、ヘルパーのいらない .qmd で
octavo bundle --replication --standalone --verify   # パッケージそのものを実行して確かめる
```

- `review` は読むだけ。戻ってきた `.docx` を原稿に戻すことはしない（数値が手入力の文字になっている）。変更は原稿に入れ直す。
- `release` は、コミットしていない変更・仮の値・古い分析があれば断り、分析は実行しない。先に利用者に尋ねる。
- `--replication` は、`--with-raw-data` がなければ生データを入れない（入力のファイルも同じ。[6.8](#68-データ)）。
- `--standalone` は、パッケージの中の複製だけを書き換える（プロジェクトの `.qmd` は変えない）。`ov_value()` は値の表示に、
  `ov_figure()` は `ggsave()` / `savefig()` に、`ov_table()` は CSV の書き出しに、`ov_root()` は相対パスに、`ov_pval()` / `ov_tint()` は
  ファイルの中に定義した小さな関数になる。置き換えるのは確実なものだけで、行の頭から始まる1文であること、関数やブロックの外にあること、
  名前が文字列で書かれていることが条件である。それ以外は理由とともに一覧に出して、そのまま残す。1つでも残った `.qmd` はヘルパーを読み込んだままに
  なるので、パッケージは実行できる。送る前に一度実行すること。分析が使うパッケージは、読む人が入れることになる。
- **パッケージは英語になる。**`--lang ja` のときだけ、何も訳さず、README も日本語にする。Octavo は翻訳しない。`analysis/` の `.qmd`・`.R`・`.py` の日本語の行を
  `analysis/replication/<名前>.en.json`（スクリプトは `<名前>.R.en.json`）の `prose`（地の文）、`comments`（コメント）、`code`（コードの中）に書き出し、人か AI が埋めた行をパッケージの複製にだけ当てる。
  あとで直した行は未翻訳に戻る。`package.en.json` には README の表題と、日本語の設定の値が入る。**`code` のうち、データと照合する文字列（値による絞り込み、正規表現）は訳を空のままにする。**
  パッケージの設定ファイルからは、日本語のコメントを除く。ほかのファイルに残る日本語（表の見出し、数値の覚え書きなど）は、一覧で知らせるだけで変えない。データ、文献、図の中の文字はそのままにする。
- `--verify` は**パッケージそのもの**を一時フォルダで実行し（手動の分析は除く）、数値を `assets/values` と比べる。分析に要るファイルがパッケージに入っていなければ、ここで分かる。
  `renv` と `.venv` はプロジェクトのものを借りるので、パッケージの版を入れ直せるかどうかは確かめない。`data/raw` がないときだけ失敗する分析は、原データを入れないのは認められているので、その旨を知らせて数値を比べる。
  `--standalone` では、書き換えた `.qmd` も実行する。数値は記録しないので、動くことと、作られなかった図表を確かめる。確かめられたものが1本もなければ（手動の分析だけ、Quarto がない）失敗とし、zip は作らない。
- パッケージの README には、記録した版のパッケージを入れるコマンドと、分析を設定の順に実行するコマンドが入る。手動の分析は別に示す。
- **Octavo が書いたのではないものを、出力で置き換えない。**zip は一時フォルダで作るので、同じ名前のフォルダ（`replication/`、`--out data.zip` のときの `data/`）には触らない。すでにある zip 以外のファイルは断る。
  `--dir` がフォルダを作り直すのは、前回 Octavo が書いたファイル（`build/` に記録する）しか入っていないときだけで、それ以外は何も変えずに止まる。

---

## 9. AI アシスタントのための文章のルール

利用者の書き方のルールと、信頼できる言い回しのフレーズバンクは、パックにまとめた Markdown のファイル。**文章を書く・直す前に `octavo writing --file <ファイル> --line <行> --print` を実行し、出てきたものに従う。** パックの用意の仕方と例は [執筆支援](https://yoshida-kd.github.io/octavo/ja/writing/) に。

### 9.1 パックとファイル

- パックはフォルダー `<パック>/` で、`rules/*.md`・`phrases/*.md` と、任意の `pack.md`（`title`、`extends`、`sections`）を入れる。置き場所は `~/.config/octavo/writing/`（すべてのプロジェクト）か `notes/writing/`（そのプロジェクト。前からの `writing/` も読む）。同じパックの同じ名前のファイルはプロジェクトのものが勝つ。`rules/`・`phrases/` に直接置いたファイルはパック `local` で、いつも最後。
- ファイルの冒頭: `title`、`lang`（`en`/`ja`。なければどの言語でも）、`applies`（`paper`、`slides`、`lecture`、`poster`、`all`。既定 `all`）、`section`（なければいつも読む）。`##` の見出し1つが項目1つで、id は `パック/ファイル#slug`（小文字にし、英数字以外の続きを `-` に。同じ見出しの2つ目は `-2`）。
- ルールは書いたとおりに出る。ただし、Octavo だけが読む行は渡さない。
  - `Flag: <正規表現>`（検出）: 1行に Python の `re` の式を1つ、何行でも。大文字小文字を区別する（しないなら頭に `(?i)`）。`` ` `` で囲んでもよい
  - `Id:`: 見出しを直しても変わらない slug。見出しから作った slug と `Alias:`（別名）の名前でも引ける
  - `Stage:`（段階）: `draft`（既定。書くときに読み、推敲でも当てる）、`revise`（`octavo revise` だけ）、`lookup`（その `Flag:` が本文に当たったときだけ読む。語法のメモ）
  - `Section:`（節）: この項目の節。ファイルの `section` に代わる
  - `Scope:`（範囲）: `sentence`（既定）、`paragraph`、`first-sentence`・`last-sentence`（`Flag:` を段落の最初・最後の文にだけ当てる）、`section`、`document`（`octavo revise` が渡す材料が変わる）
  - `Replaces: パック/ファイル#id`（置き換え）: この項目を使う間、その項目を使わない
  - `Count: <正規表現> per sentence|paragraph|section > N`（数える。`>=` も）

  ファイルの冒頭に `stage:`・`scope:` を書くと、そのファイルの項目の既定になる。`Good:` / `Bad:`（良い例 / 悪い例）は何度書いてもよく、例は同じ行か、下の `- ` / `> ` の行に書く。`octavo writing --check` が `Flag:` をそれらに当てる。フレーズでは `When:` / `Note:` / `Source:`（場面 / 注意 / 出典）が JSON の欄になり（`Contains:` と `Repeat: yes`（繰り返し。`repeat` が true: この種類が続いても注を付けない）も）、箇条書きが型になる（`- Open:` / `- Body:` / `- Close:` は段落の中の位置）。〈 〉は埋める所、`〈A / B〉` は選ぶ言葉。ほかの行はそのまま出るだけで、読み取らない。
- 冒頭に `entries: sentences` と書いたフレーズのファイルは、段落の種類ではなく、1つの段落の中の文を並べたもの。ある節を名指しするフレーズのファイルがどれもそうなら、その節の段落には `no-kind` を付けない。

### 9.2 原稿が読むもの

- パック: 設定か原稿の冒頭の `writing`（冒頭のものが設定に代わる）に、一般的なものから並べる。後ろが勝つ。`extends` はその前に入る。選ばなければすべてのパック（extends を前に、あとは名前順）。`local` は最後。
- `writing` か `extends` の `名前@版`: パックのフォルダーがある git リポジトリの、タグ `名前@版`（なければタグか commit の `版`）の時点のパック（`~/.cache/octavo/writing/` に書き出す）。`writing` の版が `extends` の版に勝つ。その版のない置き場所（プロジェクトの `notes/writing/<パック>/`）は上に重なる。その版がなければ、そのパックは使わず警告。
- `writing_off`（設定と冒頭の分を**合わせる**）: `パック/ファイル`、`ファイル`、`パック/ファイル#slug`、`ファイル#slug`。
- ファイルを除くのは、`applies` が原稿の種類（出力から決まる）に合わないとき、`lang` が原稿と違うとき、外されたとき、使う項目が1つも残らないとき。項目を除くのは、その節（`Section:`、なければファイルの節）が聞かれた節と違うとき、`Stage: revise` のとき、`Stage: lookup` でその `Flag:` が原稿のどこにも当たらないとき（`--line` ならそのファイル。節のある項目はその節の行だけ）、使っているパックの項目がそれを `Replaces:` で置き換えたとき。`--all` はすべての項目を残す。
- 行の節: すぐ上の見出しから浅い見出しへさかのぼり、節に当たる最初の見出しを使う（パックが足した節が先。1つの見出しの中では先に出る言葉）。組み込みの節は `abstract`、`introduction`、`literature`、`theory`、`design`、`results`、`discussion`、`conclusion`、`appendix`（`{.appendix}` の見出しとその後ろ、付録のファイル）。それぞれの言葉は [執筆支援 3.4](https://yoshida-kd.github.io/octavo/ja/writing/#34-行の節の決まり方) の表に。
- 見出しは、まずラベルで節に当たる（`{#sec-literature}`、`{#sec-literature-2}`、`{#sec-intro}` のような4文字以上の短い形）。次に見出しの言葉、最後にラベルの言葉（`{#sec-data}` → `design`）。`--line` の行の見出しから節が決まらず、節ごとのファイルがあるときは、警告で知らせる（JSON の `no_section` と、`--print` の頭のコメントにも出る）。

### 9.3 コマンド

```bash
octavo writing
octavo writing --for my-paper --section results --print
octavo writing --file docs/my-paper/my-paper.md --line 120 --print
octavo writing --for my-paper --kind field/results#the-main-result --print
octavo writing --for my-paper --section discussion --section-only --print
octavo writing --for my-paper --flags
octavo writing --check
octavo writing --check --pack-dir ~/projects/writing/packs
octavo writing --stats
octavo writing --harvest v1-draft --for my-paper
octavo outline my-paper --paragraphs
octavo outline my-paper --paragraphs --contains --lines 60-120
```

- `--for DOC` か `--file F` で原稿を言う。`--line N`（`--file` と）で節と段落の印を見つける。`--section S` は節を指定する。`--all` はすべての節。`--kind K`（何度でも、コンマ区切りでも）は段落の種類。`--print` は重ねた本文。`--json`。
- `--section-only`（`--section` か `--line` で節が決まっているとき）は、`section:` のないファイルを除く。最初に1回すべてを読み、別の節に移るときに使う。
- `--flags` は、その原稿が使うルールの `Flag:` に当たった原稿の行（付録も。`--file` ならそのファイルだけ）を、ルールごとに並べる。`section:` のあるファイルのルールは、その節の行にだけ当てる。当てない所: 冒頭、見出し、コード、コメント、別行立ての数式、`{{値}}`、引用、`{…}` の属性、リンクの先。誤りではなく読み直す所なので、`octavo check` は OK の行（「読み直す所」）に件数だけを出し、`--strict` でも止まらない。正規表現になっていない `Flag:` は「文章のルール」の警告になる。
- `--check` はパックを点検する。知らせるのは次のもの。終わりのコードは、問題があれば 1。
  - 知らない `Stage` / `Scope` / 節の名前
  - 形の違う `Count`、正規表現でない `Flag` / `Count`
  - 二度使った `Id`、どの項目も指さない `Replaces`、`Flag` のない `Stage: lookup`
  - 悪い例（`Bad:`）に当たらない `Flag`

  良い例（`Good:`）に当たる `Flag` は注意だけ（正しい使い方にもその語は出る）。`--pack-dir DIR`（何度でも。パックの入ったフォルダーか、パック1つ）なら、プロジェクトの外で点検する。`octavo check` は問題の数を「文章のルール」に出す。
- `--stats` は、`octavo revise` が記録したもの（9.8）をルールごとに合計する（当たった・直した・これでよい）。記録した回で一度も当たっていない、`Flag` か `Count` のあるルールも並べる（`--for DOC` でその原稿だけ）。
- `--harvest REF` は、git の版 `REF` から書き換わった原稿の行（`--for` でその原稿だけ）を、`Before:` / `After:` の対で並べる。AI にルールの案を作らせる材料で、出力を保存して `octavo ai run suggest-rules` に渡す。`--docx F` を付けると、共著者の変更履歴とコメントも足す。何も書き込まない。
- 種類があるとき（`--kind` か、`--line` の行の印から）、ルールは変わらず、フレーズはその項目だけになる。その原稿が使うフレーズのファイル（選んだパックの、`applies`・`lang` が合い、外していないもの）から、節を問わず探す。ほかのファイルの種類は警告して除く。

### 9.4 段落の印と著者への問い

- 段落のすぐ上に `<!-- para: <種類> | <主張> -->`。本文は次の行から。印の次が空行なら、まだ書いていない段落。印の前には空行を置く（ないと pandoc が上の段落とつなぐ）。種類は `writing_off` の id と同じに解決する（`ファイル#slug` は後ろのパックのもの）。
- `<!-- para: <種類> + <種類> | <主張> -->` は、主の種類と従の種類（混ざった段落）。続けて同じ種類かを数えるのは主の種類で、`--line` は両方のフレーズを読み、`--contains` は両方を出す。
- `<!-- para: + -->`（または `<!-- para: + | <主張> -->`）は、同じ見出しの下の、いちばん近い上の印の続きで、その種類を引き継ぐ（1つの主張を数段落で書いたとき、表のあとに続く段落）。その行での `--line` は、その種類のフレーズを読む。引用（`> …`）や箇条書きの上に印を置くと、その塊を段落に数える。印がなければ数えない。
- `octavo outline … --paragraphs` の印: `no-kind`、`unknown-kind`（と `near`）、`unused-kind`（この原稿では使わないファイルの種類）、`no-text`、`joined`、`same-kind`（1つの見出しの下で同じ種類の3つ目。注意だけ。`+` の段落は続きの相手と合わせて1つに数え、`Repeat: yes` のある種類には付けない）、`continues-nothing`。繰り返し: 1つの見出しの下の2つの文に当たった型（〈 〉の外の言葉がすべて1つの文の中に同じ順で出る。大文字で始まる型は文の頭、`.` で終わる型は文の終わり。決まった言葉が2語に満たない型は探さない。その見出しの節か、`section:` のないファイルの型で、その原稿が使うものだけ）。
- `--contains` は、各段落の下に、その種類の `Contains:` を添える（照合はしない）。`--lines A-B`（`A-` なら最後まで）は、その行の範囲の段落・繰り返し・問いだけにする（印は原稿全体で付けてから絞る）。
- `<!-- ask: … -->`: 一覧に出る。`octavo check` は消すまで「著者への問い」を警告する。コードブロックの中の印は読まない。

### 9.5 JSON

- `octavo writing --json`（原稿を言わないとき）: `rules`、`phrases`（ファイル: `path`、`title`、`lang`、`applies`、`section`、`entries`、`where`、`pack`、`kind`）、`packs`（`name`、`title`、`path`、`where`、`extends`、`sections`、`description`、`files`、`pin`、`commit`、`versions`）、`sections`、`warnings`。
- `octavo writing --for|--file … --json`: `doc`、`packs`、`versions`（版から読んだパックの `{パック: {pin, commit}}`）、`chosen`、`chosen_here`、`kinds`、`lang`、`section`、`section_only`、`no_section`（知らせの文か null）、`heading`、`sections`、`off`、`off_here`、`paragraph_kinds`（種類がなければ null）、`paragraph`（`line`、`kind`、`claim`、`body_line`、`first_sentence`。`--line` がなければ null）、`warnings`、`text`（`--print` のとき）と `files`: `id`、`pack`、`kind`、`path`、`title`、`lang`、`applies`、`section`、`entry_kind`（`paragraphs` か `sentences`）、`where`、`used`、`skipped`（`applies`、`lang`、`off`、`section`、`kind`、`always`（`--section-only` で除いた）か null）、`items`（`id`、`title`、`slug`、`line`、`off`、`aliases`、`stage`、`scope`、`sections`、`skipped`（`stage`、`lookup`、`section`、`always`、`replaced` か null）。フレーズには `when`、`note`、`source`、`lines` = [`position`、`text`]、`contains`、`repeat`、種類を言ったときは `picked` も）。
- `octavo writing --for|--file … --flags --json`: `doc`、`count`、`warnings`、`rules`（当たったものだけ: `id`、`title`、`file`、`patterns`、`hits` = [`file`、`line`、`match`、`text`]）。
- `octavo outline … --paragraphs --json`: 原稿のファイルごとの並び: `doc`、`file`、`appendix`、`paragraphs`（`line`、`body_line`、`kind`、`id`、`title`、`claim`、`first_sentence`、`heading`、`heading_line`、`heading_level`、`problems`、`near`、`continues`、`contains`、`also`、`also_contains`）、`repeats`（`heading`、`heading_line`、`id`、`text`、`lines`、`section`）、`asks`（`line`、`text`）。

### 9.6 何も出ないとき

- ルールがまったく出ない: Octavo 0.6.8 以前にはパックがない。またはフォルダーが `~/.config/octavo/writing/<パック>/` か `notes/writing/<パック>/` にない（リンクが1段ずれていると何も出ない）。
- ある原稿にファイルが出ない: `applies` / `lang`（`octavo writing --for DOC --all` で除いたものが見える）。ある節が読まれない: 見出しがどの節にも当たらないか、節の名前の打ち間違い（`octavo check`）。
- 「writing_off に当たる項目がない」: 項目の見出しが変わり、slug が変わった。
- 「印の前に空行が要る」: 印の上に空行を入れる。

### 9.7 AI に決まった仕事を頼む（octavo ai）

```bash
octavo ai                                          # 仕事の一覧: proofread、revise、summarize、ocr と自分で足したもの
octavo ai check                                    # AI が答えるか、この機械にあるか
octavo ai run proofread docs/my-paper/my-paper.md --section sec-intro
octavo ai run summarize refs/report.pdf            # refs/report.summary.md
octavo ai run ocr refs/private/scan.png            # refs/private/scan.md
octavo ai run proofread notes/draft.md --lines 10-40 --out notes/ai/check.md
```

- AI は、OpenAI 互換のチャットの口（`<ai_url>/chat/completions`）を持つサーバーなら何でもよい。この機械の Ollama・LM Studio・llama.cpp の server・vLLM でも、クラウドの API でもよい。Octavo はモデルを入れも選びもしない。設定は次のとおり。
  - `ai_url`（例: `http://localhost:11434/v1`）
  - `ai_model`
  - `ai_timeout`（秒。既定 600）
  - `ai_allow`（この機械と見なすほかのアドレス。研究室の GPU 機など）
  - `ai_private`（既定 `['refs/private/']`）

  `OCTAVO_AI_URL` と `OCTAVO_AI_MODEL` を設定すると、その機械では最初の2つより優先される。どちらにも無ければ、Priorwork・Refolio と共通の設定ファイルの `AI_URL`・`AI_MODEL`・`AI_TIMEOUT`・`AI_ALLOW` を使う（[9.9](#99-priorworkrefolio-と共通の設定ファイル)）。この機械と見なすアドレスは1か所から取り、足し合わせない。サーバーが鍵を求める場合、鍵は `OCTAVO_AI_KEY` からだけ読み、どのファイルからも読まない。それぞれの設定がどこから来たかは `octavo ai check` が示す。
- **`ai_private` にあるものは、この機械（`localhost`、ループバックのアドレス、`ai_allow`）にしか送らない。** ほかへ送ろうとすると、`octavo ai run` は断る。ここへは直接つなぎ、ほかのアドレスへは `https_proxy` / `http_proxy` のプロキシがあればそれを通る（`no_proxy` に書いたものは除く）。
- 仕事はファイル `templates/ai/<名前>.md` で、ほかのひな型と同じに上書きも追加もできる（`octavo template copy ai/proofread.md` で写して名前を変える）。冒頭に書くものは次のとおり。
  - `title`
  - `input`: `text`、`pdf`（`pdftotext` で取り出した文字）、`image`、`pdf-pages`（`pdftoppm` でページごとに画像にして送り、`=== page N ===` でつなぐ）
  - `output`: 答えを書く先。`{dir}` は送ったファイルのフォルダー、`{name}` は拡張子を除いた名前（節を指定すれば `.<節>` が付く）、`{task}` は仕事の名前

  本文が AI への指示になる。
- 答えはそのファイルに書く。1行目の `<!-- octavo ai: … -->` に、何をどのモデルに送ったかを記録する。原稿・付録と、その1行のないファイルには上書きしない（`--force` を付けない限り）。原稿は書き換えない。答えから何を取り入れるかは自分で決める。
- オプション:
  - `--section 鍵`: 原稿の1つの節（ラベル）を送る
  - `--lines A-B`: その行だけを送る
  - `--dry-run`: 何を送るかを示すだけ
  - `--json`: `{ok, error, output}` で答える

  VS Code では、エディターとエクスプローラーの右クリックの「**AI に頼む**」で、そのファイル（選んだ行があればその行）に仕事をさせ、答えを横に開く。
- 仕事の冒頭に `writing: rules` と書くと、原稿を送るときに、その範囲の文章のルールを添える（`octavo revise --print` と同じもの。回には分けない）。`writing: revise` なら回ごとに1回ずつ頼み、答えを `=== pass … ===` でつなぐ。同梱の `proofread` は前者、`revise` は後者。`suggest-rules` は `octavo writing --harvest` の出力を読む。
- **スキャンした PDF。** [`datspin-scan`](https://yoshida-kd.github.io/datspin-pdf/datspin-scan/)（[Datspin PDF](https://yoshida-kd.github.io/datspin-pdf/ja/) に付く）があれば（PATH か、Datspin PDF が置く場所）、文字層の無い PDF を文字にするのはそれに任せる。ページごとに、PDF 自身の文字、無ければ Datspin PDF OCR（同じページにあり、別に入れる。macOS 用はまだ無い）で読む。この機械だけで動き、どこにも送らない。使うのは、冒頭に `scans: text` と書いた仕事（同梱の `ocr`）に PDF を渡したときと、`pdf` を取る仕事（`summarize` など）に文字の無い PDF を渡したとき（送る前に文字にする）。Datspin PDF OCR が入っていなければ、`ocr` は文字の無いページだけを AI に送る（この機械の AI に限る）。AI がほかにあるとき、`ai_private` でないファイルは、`ocr` がページを画像で送る。`datspin-scan` が無ければ、`ocr` はすべてのページを AI に送り、文字の無い PDF は断る。`datspin-scan` より前からあり、開発を終えた Refolio（`refolio text`）は、`datspin-scan` が無いところで今も使い、仕事の `refolio: text` も `scans: text` と同じに読む。

### 9.8 推敲（octavo revise）

```bash
octavo revise my-paper                             # 読み直す所（* は前の回から新しく出たもの）
octavo revise my-paper --section results --print   # AI に渡すもの（回ごと）
octavo revise my-paper --lines 60-120 --print --pass 2
octavo revise my-paper --fine 3fa9c1               # 直さなくてよい所
octavo revise my-paper --verdict field/style#hedges 84 fixed --note "doubled hedge"
octavo revise my-paper --json
```

- 読み直す所を1つの一覧にする。ほかのコマンドが見つけるものに、ここで数えるものをいくつか足す。判断はせず、本文も書き換えない。
  - ルールの `Flag`（`Scope` が first-sentence / last-sentence なら、各段落の最初・最後の文だけ）と `Count`
  - 語が本文にある `Stage: lookup` の項目
  - `octavo/long-sentence`: `revise_sentence_words`（既定 40）語より長い文。日本語は `revise_sentence_chars`（既定 100）文字。0 なら知らせない。原稿ごとにも書ける
  - `octavo/repeated-ending`: 同じ文末（日本語）の文が3つ続く
  - `octavo/repeated-opening`: 段落の中の3つの文、または1つの見出しの下の3つの段落が、同じ語（日本語なら「また、」のような頭）で始まる
  - `octavo/abbreviation`: 定義（`Full name (ABC)`、`ABC（…）`）より前に使った略語。どこかで定義している略語だけ
  - `octavo/term-variant`: `notes/writing/terms.csv` の `variants` の列にある表記。ほかの列は `en` / `ja` で、使う語は原稿の言語の列
  - 段落の計画とのずれ（原稿に印があるとき）、著者への問い、本文に打ち込んだ数値、文の途中の改行
  - 言語違いの版なら、主の原稿より遅れている節
- `--section S`、`--lines A-B`、`--file F` は一覧を絞る（記録を欠かさないよう、読むのは原稿全体）。`--all` は「これでよい」とした指摘も出す。
- **回を記録する。** 記録は `docs/<名前>/revise.json` に、段落の指紋と指摘を残す（`--json` なしの実行と `--print` のたび。`--no-record` なら残さない）。
- `--print` の各回の頭には、原稿の冒頭に書いた題と要旨が付く（`--section` で序論・要旨のほかの節を選んだときは付かない）。
- `octavo check` は、ルールとまだ一度も照らしていない原稿と、最後に記録した回のあとに変えた原稿を1行で知らせる（注意の数に入れず、`--strict` でも止めない）。
  - 記録した最後の回に無かった指摘は新しい（`*`）。
  - 段落を直して消えた指摘は「直した」と数える。
  - `--fine キー`（頭だけでよい）は、その文が変わるまで指摘を出さない。
  - `--verdict ルール 行 fixed|fine [--note 文]` は、AI が挙げた指摘への著者の判断を記録する。
  - これらを `octavo writing --stats` が合計する。
- `--print` は AI に要るものを回ごとに出す（`--pass N` でその回だけ）。
  - 当てるルールは1回に8つまでで、`Scope` で束ねる（文と段落・節・原稿全体）。それぞれに id を付ける（書くときのルール、推敲のルール、語が出てくる lookup）。
  - 本文は、本文が違った前の回から変わった段落を、行番号付きで出す（`--all` なら全部）。節の回はそういう段落を含む節、原稿全体の回は見出しと、各段落の種類・主張・最初の文。
  - 最初の回には Octavo が見つけた所を、どの回にも「これでよい」とした指摘を添える。
- `--json`: `doc`、`base`、`paragraphs`、`changed`、`fine`、`warnings` と `findings`。
  - `findings` の欄は `key`、`check`、`rule`、`title`、`file`、`line`、`para`、`match`、`text`、`note`、`section`、`state`。
  - `check` は `rule`、`count`、`lookup`、`octavo`、`outline`、`ask`、`lint`、`translation` のどれか。
  - `state` は `new`、`seen`、`fine` のどれか。

  `--print` と一緒なら、`doc` と `passes`（`title`、`scope`、`rules`、`text`）。

---


### 9.9 Priorwork・Refolio と共通の設定ファイル

機械に1つ、Octavo・Priorwork・Refolio が読むファイル。どの OS でも `~/.config/refolio/env`（Windows も同じ。Linux で `$XDG_CONFIG_HOME` があれば `$XDG_CONFIG_HOME/refolio/env`。`REFOLIO_CONFIG` で別のファイルを指せる）。1行に `KEY=value`、`#` で始まる行はコメント、値は引用符で囲んでもよい。展開はしない。知らないキーは無視する。

```bash
# ~/.config/refolio/env
AI_URL=http://localhost:11434/v1
AI_MODEL=gemma3:12b
ZOTERO_API_KEY=...
ZOTERO_USER_ID=1234567
```

- Octavo が読むのは `AI_URL`・`AI_MODEL`・`AI_TIMEOUT`・`AI_ALLOW`（`OCTAVO_AI_*` と `octavo.toml` の後）と、`ZOTERO_API_KEY`・`ZOTERO_USER_ID`（同じ名前の環境変数の後。前の版が書いた `~/.config/octavo/zotero.env` より先。そちらも読み続ける）。AI の鍵はここから読まない。
- `octavo bib login` は Zotero の2行だけを書き、ほかの行とコメントはそのまま残す。新しく作るファイルは本人だけが読める（権限 600）。ほかの人も読めるファイルには警告を出す。
- `octavo doctor` は、ファイルがあるかと、Zotero の設定がどこから来るかを示す（値は出さない）。

## 10. テンプレート

```bash
octavo template list                              # テンプレートと、使っているものの出どころ
octavo template copy slides/typst-slides.typ      # このプロジェクトの templates/ へ
octavo template copy paper/en/main.typ --user     # ~/.config/octavo/templates/ へ
octavo template diff slides/typst-slides.typ      # コピーしてから同梱のものが変わった所
```

探す順: プロジェクトの `templates/`、`~/.config/octavo/templates/`、同梱のもの。コピーはファイルを丸ごと置き換える。

| テンプレート | 対象 |
|---|---|
| `slides/typst-slides.typ`、`slides/typst-notes.typ` | スライドと台本 |
| `poster/typst-poster.typ` | ポスター |
| `handout/handout.typ` | A4 のプリント |
| `latex/figure-note.lua`、`latex/figure-note.tex` | LaTeX で図の出典・注を図の中に入れる |
| `paper/article.typ`、`paper/<lang>/main.typ` | 論文 |
| `manuscripts/<lang>/*.md` | `octavo new` が書くもの |
| `typst/crossref.typ` | 番号と参照の見た目 |
| `citations/japanese.lua` | 文献一覧の日本語文献 |
| `citations/citecache.lua`、`citations/citeproc.lua`、`citations/citefill.lua` | 引用の処理の使い回し |
| `claude/<lang>/*.md` | AGENTS.md の節 |

書体: 論文は BIZ UD明朝 + Libertinus Serif、プリントとスライドは BIZ UDゴシック + Inter（なければ Noto CJK、ヒラギノ、游）。機械に無いものは、ビルドの前か VS Code でプロジェクトを開いたときに、一度だけ利用者のキャッシュに取り寄せる: Inter はどのプロジェクトにも、BIZ UD は日本語があるとき（`lang: ja`、または原稿か .bib に日本語があるとき）だけ。Libertinus Serif、数式の書体、DejaVu Sans Mono は Octavo に入っている。New Computer Modern、Libertinus の中太、数式の書体の標準の太さは、Typst のファイルか設定が求めたときに取り寄せる。オフラインになる前に入れておくには `octavo tool-get fonts-en`、`octavo tool-get fonts-ja`、全部なら `octavo tool-get fonts`。

---

## 11. コマンド

```
octavo build [documents...] [--to outputs] [--compile] [--appendix] [--sessions] [--no-analysis] [--anonymous] [--json]
octavo watch [documents...] [--to outputs]
octavo preview-server
octavo extract <lecture> [--session IDS] [--pages 12-19] [--cover]
octavo documents [--json]
octavo outline [documents...] [--paragraphs [--contains] [--lines A-B]] [--json]
octavo targets
octavo config [--doc NAME] [set KEY VALUE | unset KEY] [--json]
octavo analysis [--json] | run [QMD...] [--keep-cache] | mark-fresh QMD | prose QMD | missing QMD | install QMD
octavo env
octavo check [--strict] [--anonymous] [--json]
octavo check values [--unused] [--diff [REF]] [--json]
octavo check cites [--list] [--unused] [--json]
octavo check lint [--json]
octavo fmt [name] [--apply]
octavo lock [name] [--line N [--section] | --document] [--accept|--restore|--unlock ID...] [--check] [--json]
octavo bib pull|tidy|collections|login
octavo csl get|list|which [ID]
octavo priorwork [resolve|link|cards|ask|requests] [--dry-run] [--json]
octavo ai [list | check | run TASK FILE] [--section KEY] [--lines A-B] [--out FILE] [--force] [--dry-run] [--json]
octavo translation [name] [--lang ja|en] [--mark [KEY ...]] [--print KEY] [--json]
octavo writing [--for DOC --section S | --file F --line N] [--kind KIND] [--section-only] [--print] [--flags] [--json]
octavo writing --check [--pack-dir DIR] | --stats | --harvest REF [--docx FILE] [--for DOC] [--json]
octavo revise <document> [--section S | --lines A-B | --file F] [--all] [--print [--pass N]] [--fine KEY ...] [--verdict RULE LINE fixed|fine] [--json]
octavo bundle [name] [--anonymous] [--replication] [--with-raw-data] [--standalone] [--lang en|ja] [--verify]
octavo review returned.docx [--json]
octavo release <document> <label>
octavo data hash|status|track|inputs [NAME] [--json]
octavo init <dir> [--lang ja|en] [--with PARTS | --all] [--engine r|python] [--example] [--env]
octavo new paper|slides|lecture|poster|analysis|figure|table <name> [--lang ja|en] [--example] [--appendix] [--tex] [--engine r|python] [--env] [--json]
octavo template list|copy|diff [name] [--user]
octavo migrate [--docs|--syntax|--rules|--helper] [--dry-run] [--allow-dirty] [--json]
octavo setup [--with-pandoc] [--with-tex] [--check] [--r-editor]
octavo tool-get pandoc|uv|quarto|octavo-kit|fonts|fonts-ja|fonts-en
octavo doctor [--json]
octavo selftest
octavo docs [section] [--search WORD] [--all] [--lang ja|en]
```

前の名前 `octavo values`、`octavo checkbib`、`octavo lint`、`octavo reference-docx` も使える。表示の言語は `OCTAVO_LANG`（`ja` / `en`）、なければシステムの言語。

---

## 12. うまくいかないとき

- **道具が足りない**: `octavo doctor` がそれと入れるコマンドを示す。`octavo setup` がすべてを入れ、更新する。pandoc は Word と LaTeX にだけ要る: `octavo tool-get pandoc` が管理者の権限なしで `~/.local/bin` に入れる（VS Code の拡張機能は、ビルドに要るときに入れるかを聞く）。
- **Quarto の Preview で .qmd を実行して「there is no package called …」**: Octavo から実行する（`octavo analysis run <qmd>`）か、`octavo analysis install <qmd>`。
- **チャンクだけを実行して「cannot open file 'octavo.R'」**: その `.qmd` は `source("octavo.R")` で読んでいる。[6.2](#62-r-の補助octavor) の行にする。
- **パッケージは入るのに読み込めない**（「cannot open shared object file」）: システムのライブラリが足りない。`octavo doctor` が apt の行を示す。
- **ラベルが解決しない、図がない**: `octavo check` がどれがどこかを言う。
- **PDF の数値が違う**: 分析を実行し直す（`octavo analysis run`）。手で書かない。
- **スライドがはみ出す**: ビルドがそれを言う。`\newslide` を入れるか、削るか、図を小さくする。
- **引用の形がおかしい**: `octavo selftest` が組んだ形を示す。`.bib` の項目は `octavo check cites` で確かめる。
- **引いたキーがまだ `.bib` に無い**: PDF は作られ、そのキーは `キー?` と出る。ビルドが警告し、項目が入るまで `octavo check` は誤りとして数える。
