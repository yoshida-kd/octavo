# Octavo for VS Code

**計量社会科学スターターパック**

[English README is here](README.md)

論文・学会のスライド・授業の配布資料を **1つの Markdown** で書き、組み上がった
PDF を隣に置いて、保存するたびに組み直す。この拡張は
[Octavo](https://github.com/yoshida-kd/octavo) のエディタ側。Octavo は1つの
Markdown から Typst（論文・配布資料・スライド）と Word、TeX があれば LaTeX と
Beamer を作るコマンドラインのツールで、引用は .bib と CSL で揃え、数値・図・表は
手入力せずに Quarto の分析から直接差し込む。

![Octavo が見本のプロジェクトから組んだ論文の1ページとスライド](https://raw.githubusercontent.com/yoshida-kd/octavo/main/docs/images/showcase-ja.png)

- **PDF のライブプレビュー** — 左に原稿、右に PDF。保存するたびに組み直し、原稿の
  カーソルの位置に合わせてスクロールする。講義ノートなら3列目に、カーソルのある回の
  スライド（または話す台本）が出る。
- **アクティビティバーの Octavo** — 原稿（それぞれの設定つき）、分析、使う順に
  並んだツールを1つのサイドバーに。
- **引用** — `.bib` から `@key` を補完・ホバーし、存在しないキーに波線を引く。
- **分析の値** — 分析が埋める `{{name}}` の補完・ホバー・診断。

## 必要なもの

Linux、macOS、WSL2（Ubuntu）、または Remote-SSH でつなぐサーバー（macOS では
先に [Homebrew](https://brew.sh) を入れておく）。**用意するのはこれだけ**で、
拡張機能は自分の `octavo` を持っていて、ほかに何も入れなくても PDF（論文・配布資料・
スライド・台本）とライブプレビューを作る。体裁に使う書体は最初に取ってくる。
ほかのツールは、はじめて要るときに入る。Word や LaTeX には pandoc を取ってくるかを聞く
（`~/.local/bin` に入れる。パスワードは要らない。分析をはじめて実行するときの Quarto も同じ）。
R には **「セットアップ」** を出す。押すと同梱の準備用スクリプトが裏で実行され、パスワードを
1回聞いたあと（sudo。VS Code の上の伏せ字の入力欄で。どこにも残らない）、
Quarto・フォント・R（CRAN の最新）・renv・[uv](https://docs.astral.sh/uv/)・`octavo` コマンドを
インストールする（pandoc と Typst のコマンドは、同梱の `octavo` が PDF を組めないときだけ）。
Remote-SSH なら、その先のマシンに入る。Windows のウィンドウから使うとき（WSL を通す場合も）はターミナルで行う。
終わると、拡張機能がもう一度確かめる。

サイドバーの **「環境 → 環境の更新」** やコマンドパレットの
**「Octavo: 環境の更新 (setup)」** からいつでもやり直せる（拡張機能を
更新したら、`octavo` コマンドもそれに合わせて更新される）。R は使うときだけ入る（R の分析を
足したとき）。TeX は LaTeX と Beamer の出力にだけ要り、「環境の確認」の LaTeX の行を
クリックすると入る（Windows では MiKTeX を自分で入れる）。ターミナルから
インストールする方法も含めた全体像は
[Octavo の手引き](https://yoshida-kd.github.io/octavo/ja/install/) を参照。

## 始め方

1. まだプロジェクトでないフォルダでは、サイドバーが「**新しいプロジェクト**」を勧める
   （コマンドパレット →「**Octavo: 新しいプロジェクトを作成 (init)**」でもよい）。1つの画面で、
   場所・名前・言語・最初に置くもの（R か Python の分析・論文・スライド・講義ノート。
   いくつでも、なしでもよい）と、それを**見本**（まず動きを見るため）にするか
   **空**（使い続けるものだけ）にするかを決める。分析を選ぶと、続けてその環境
   （`.venv`、R なら renv）まで整える。
2. あとは Octavo のサイドバーから追加する: 「**原稿を追加…**」（論文・スライド・
   講義ノート。作ったらすぐ開く）、「**分析（.qmd）を追加…**」（R か Python。最初の1本のときは環境も整える）、論文の「**付録を追加**」と右クリックの
   「**LaTeX 用の main.tex を追加**」。分析を使うなら **「分析 → このプロジェクトの
   分析環境を用意する」** で `.venv`（uv）と renv ができる。
3. 原稿を開き、エディタ右上の Octavo のアイコン（「**Octavo: プレビューを開く**」）
   を押す。保存すれば PDF が追随する。

`octavo.toml` のあるワークスペースなら、拡張は自動で動き出す。1つのワークスペースに
プロジェクトがいくつあってもよく、編集しているファイルの入っているプロジェクトを使う。

## できること

- **コマンドパレット**（`Octavo:`）から `build`・`watch`・`check`・`checkbib`・
  `doctor`・`selftest`・`init`・`new`・`analysis run`・`env`・`migrate`・`setup`。
- **セットアップ**: 最初に起動したときにツールを確かめ（`octavo doctor --json`）、足りない
  ものをインストールするかを聞く。セットアップ用のスクリプトを同梱しているので、手でインストールするのは
  拡張機能だけ。プロジェクトごとの分析の環境（uv の `.venv`、knitr と rmarkdown
  入りの renv）もボタン1つ。
- **サイドバー**（上から）: **分析**（`.qmd` ごとの状態と、このプロジェクトの分析環境）、**原稿**（クリックで開く。それぞれに PDF と組版のボタン。
  講義ノートは回の一覧、論文は付録か付録を足すボタン。「**この文書の設定**」で
  引用の書式・出力形式・スライドの体裁・投稿規定の上限をその原稿の冒頭に書く。「**投稿前に検査する**」）、
  **文献**（Zotero: メインと関連のコレクション・取得・整える・
  書誌の確認。Priorwork: ワークスペース・依頼・届いたもの）、畳んである**プロジェクト全体の設定**
  （何に効くかで分けてある。各原稿の設定が優先）、**環境**（「**環境の確認**」を開くとツールごとに
  ✓ か ⚠ が出て、足りないものの横に直すボタン。「**環境の更新**」「**プロジェクトの更新**」）。引用の書式は一覧から選ぶか打ち込み、出力形式はチェックで選ぶ。変更は
  `octavo config set` を通り、その1行（原稿か `octavo.toml`。コメントは残す）だけを
  書き換え、設定として通らない値なら書き換えない。
- **プレビュー**: 保存で組み直し、組み直してもスクロール位置を保ち、失敗は
  握り潰さずパネルに出す。「プレビュー: 3列目に表示するもの…」で、講義ノートの
  3列目をスライド／台本／表示しない（2分割）から選ぶ。文字は選んでコピーでき、
  リンク（目次・相互参照・URL）も効く（URL はブラウザーで開く）。☰ で PDF のしおりを
  開ける。PDF は同梱の [PDFium]（WebAssembly。PDFium と組み込まれたライブラリーの使用許諾は
  `media/pdfium/LICENSES.md`）で描き、PDF に埋め込まれていない日本語は同梱の Noto Sans CJK JP
  （SIL Open Font License、`media/fonts/OFL.txt`）で描くので、ネットから何かを取りに行くことはない。見えているあたりのページだけを
  描くので、長い PDF もすぐ開く。
- **回ごとの配布資料**: 回の区切りのある講義ノートは、サイドバーで開いた中の「回ごとの配布資料を
  作る」で、A4 プリントを回ごとの PDF に切り分けて `build/handouts/` に置く（`octavo extract`。
  ページ番号は全体のまま）。講義ノートを保存するたびにも裏で作り直す（設定
  `octavo.updateHandoutsOnSave`）。
- **分析（Quarto）**: サイドバーの「分析」に `.qmd` ごとの状態（最新・古い・手動）と
  実行するボタン。`.qmd` を開いているときはエディタ右上のボタンでその1本を実行する。
  プレビューは分析を実行せず、古い分析があれば PDF の上の帯で知らせ、そのボタンで
  実行すると終わったあと組み直す。進み具合は通知に、Quarto の出力は「出力」パネルに
  出るので、ターミナルを使わずに済む。`.qmd` そのものを書くときは、Octavo が R と Python の
  セルを色分けし、R・Python の拡張機能の端末で実行する。ボタンとキーは Quarto の拡張機能と同じ（セルの上の
  **Run Cell** / **Run Next Cell** / **Run Above**。Ctrl+Enter で行か選んだところ、Ctrl+Shift+Enter でセル、
  Ctrl+Alt+N / P で次・前のセル、Ctrl+Shift+Alt+P / N で上・下のセルすべて、Ctrl+Alt+R ですべて。Ctrl+Shift+I でセルを足す）。見出しとセルはアウトラインとパンくずに出て、節とセルは折りたためる。カーソルのあるセルには背景が付く。セルの中では、R・Python の拡張機能の補完、カーソルを当てたときの説明、引数の表示、定義へ移動（F12）が `.R`・`.py` のファイルと同じに働く。実行するのは R・Python の拡張機能の端末で、この2つは Octavo と
  一緒に入る（拡張機能パック。どれも個別に外せる）。Quarto の拡張機能は要らない。入っていれば
  Octavo のボタンの代わりにそちらが働き、無効にすればボタンが二重に並ばない。
- **書きながら映す**: 原稿の右上のボタン（または設定 `octavo.previewAutoSave`）でオンにすると、プレビューを開いているあいだ、見えているページは打つたびに、PDF 全体は手が止まるとすぐに追いつき、0.5秒で原稿を自動で保存する。
- **速いプレビュー**: プレビューを開いているあいだ Octavo と Typst を動かしたままにし、保存してから0.1秒ほどで映す。パソコンが重く感じるときやプレビューが更新されないときは、設定 `octavo.previewFast` をオフにする。保存のたびに最初から組み、何も動かしたままにしない。
- **カーソルに追従**: 原稿のカーソルを動かすと、PDF プレビューが同じ場所までスクロールする。プレビューだけを自分でスクロールすることもでき、プレビューの上の照準のボタン（か設定 `octavo.previewFollowCursor`）で追従を止められる。
- **`.qmd` の HTML 表示**: Octavo のプロジェクトで `.qmd` を開くと、最後に出力された HTML を横に出し、分析を実行し直すと読み直す（設定 `octavo.qmdPreview` で止められる）。開く・保存するだけでは何も出力しない。
- **引用**: `@` で補完（著者と年つき）、ホバーで文献の全体（`\poscite{key}` も）、
  `Ctrl+Alt+@` で検索して挿入、ないキーに波線、`.bib` 側の問題（年がない、
  団体名が姓と名に割れている、重複）は `.bib` の上に出す。
- **Typst ファイルのプレビュー**: `.typ` を開いて「この Typst ファイルをプレビューする」で
  保存のたびに組み直し、エラーは「問題」欄に出す。論文の手で管理する `main.typ` を編集するときに
  便利。これと **監視（watch）** は裏で動き、ステータスバーの「監視中」で止める。
- **手で作る表**: `.csv` のタブの右上の「表として編集」で（サイドバーから足した表ははじめから）
  表の形になる。セルに書き込み、行と列を
  追加・移動し、Enter で次の行、Alt+Enter でセルの中の改行、Excel でコピーした範囲も
  貼り付けられる。見出しのセルを空にすると、左のセルと結合する。`octavo build` が
  これを表にし、原稿の `: 表題 {#tbl-<名前>}` の行がそれを置く。「テキストで編集」で
  CSV のまま開ける。手入力するデータ（`data/**/*.csv`）も同じように開ける（こちらは
  1行目が列の名前で、結合はしない）。
- **スニペット**: 表・図・所有格の引用・条件つきブロック（`ptable`・`pfigure`・
  `pposcite`・`phandout`・`pslides`・`pnotes` など）。
- **英語と日本語**: VS Code の表示言語に従い、`octavo` コマンドにも同じ言語を
  渡す。

検査はすべて `octavo` コマンド側（`octavo checkbib --json` など）が行い、拡張は
結果を表示するだけ。だから拡張の波線とコマンドの言うことが食い違うことはない。

## macOS・Windows で使う

Octavo は Linux と macOS で動く（拡張は `octavo` を呼び、セットアップが入れる先の
`~/.local/bin` は VS Code の `PATH` になくても探す。ほかの場所に置いた `octavo` は
`octavo.command` にフルパスで書く）。開発と確認は Linux、macOS、Windows の順に重点を置いている。Windows でも動くが、WSL を使うことを勧める（手引きと同じ）。Windows の VS Code からは:

1. **Remote-WSL でフォルダを開く**（おすすめ）。拡張が WSL の中で動き、
   すべて Linux と同じになる。
2. **WSL を入れた Windows で、Windows のフォルダを開く**。拡張は `wsl.exe` 経由で
   `octavo` を呼び（WSL にディストリがあれば `octavo.executionMode: "auto"` が
   これを選ぶ）、パスを変換する（`C:\Users\you\proj` ⇄ `/mnt/c/Users/you/proj`）。
   「セットアップ」は WSL の中に入れる。
3. **WSL を使わず Windows で直接**。WSL にディストリがなければ `auto` がこれを選ぶ
   （`octavo.executionMode` を `"local"` にしてもよい）。「セットアップ」は同梱の
   `setup.ps1` を実行し、winget で Quarto・R を、利用者のフォントに
   BIZ UD と Inter を、uv で `octavo` をインストールする。インストーラーによっては Windows が
   許可を求める。拡張が開くターミナルは PowerShell。Windows では TeX は入れない。

## 設定

| キー | 既定 | 意味 |
|---|---|---|
| `octavo.executionMode` | `"auto"` | `"local"` \| `"wsl"` \| `"auto"` |
| `octavo.wslDistro` | `""` | `wsl.exe -d <name>` に渡す。空なら既定のディストリ（`wsl -l -v` で一覧） |
| `octavo.command` | `"octavo"` | 実行するコマンド（フルパスでもよい） |
| `octavo.configPath` | `""` | `octavo.toml` の場所を明示する |
| `octavo.diagnosticsOnSave` | `true` | 保存のたびに `checkbib` を実行して波線を更新する |
| `octavo.defaultTargets` | `[]` | 「変換する…」で毎回聞かずに使う形式 |
| `octavo.previewLectureColumn` | `"slides"` | 講義ノートのプレビューの3列目: `"slides"`・`"notes"`（台本）・`"none"` |
| `octavo.typstCommand` | `"typst"` | 「この Typst ファイルをプレビューする」で実行するコマンド |
| `octavo.typstAutoOpenPdf` | `true` | Typst ファイルのプレビュー開始時に、`.pdf` を Octavo の PDF ビューアで横に開く |

引用の書式・スライドの見た目・投稿規定の上限といった**プロジェクトの**設定は
`octavo.toml` にあり、サイドバーから変えられる。

## タスクから使う

拡張は `$octavo` という problem matcher を登録する:

```jsonc
{
  "label": "octavo build",
  "type": "shell",
  "command": "octavo build --to pdf,word",
  "problemMatcher": ["$octavo"]
}
```

## 既知の制限

- 波線が付くのは開いている Markdown と、拡張から読める `.bib` だけ。Windows の
  VS Code から `wsl.exe` 経由で使っていて `.bib` が WSL のホーム（`/mnt/` の外）に
  あると、`.bib` 自体には波線が出ない。プロジェクトの中に置くか、Remote-WSL を
  使えば解消する。
- `checkbib` は保存のたびに新しいプロセスで実行されるので、数千件の `.bib` だと少し
  待つことがある。気になるなら `octavo.diagnosticsOnSave` を切り、「文献を
  検査する」を手で実行する。
- 同じく `wsl.exe` 経由のとき、`/mnt/` の外にある PDF は `base64` を通して
  読むので、長い文書だと遅い。Remote-WSL なら起きない。

## ソースからビルドする

```bash
git clone https://github.com/yoshida-kd/octavo.git
cd octavo/vscode-extension
npm ci
npx @vscode/vsce package    # -> octavo-<version>.vsix
```

拡張機能ビューの「…」→「VSIX からのインストール…」で入れるか、
`vscode-extension/` を VS Code で開いて `F5` で Extension Development Host を
起動する。

## ライセンス

MIT

[PDFium]: https://pdfium.googlesource.com/pdfium/
