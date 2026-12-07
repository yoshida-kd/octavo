// =====================================================================
//  Octavo の A4 プリント（講義ノート）の体裁
//
//  octavo build --to pdf は、このファイルの**前に** `#let octavo = (…)` を、
//  **後ろに**番号と参照の決まり（typst/crossref.typ）と本文を書いて、1つの完結した
//  .typ にする。体裁を変えたいときは、このファイルをコピーして直す（同じ名前で
//  置けば同梱のものより優先される）:
//    octavo template copy handout/handout.typ          # このプロジェクトだけ
//    octavo template copy handout/handout.typ --user   # 自分の全プロジェクト
//
//  使える値:
//    octavo.title / subtitle / author / institute / date   表紙（なければ none）
//    octavo.lang          "ja" | "en"
//    octavo.font          本文フォントの候補（font）
//    octavo.head-font     見出しのフォントの候補（ゴシック）
//    octavo.bold-font     太字のフォントの候補（和文はゴシック）
//    octavo.fontsize      本文の文字の大きさ（fontsize、既定 11pt）
//    octavo.toc           目次を出すか / octavo.toc-depth 目次の深さ
//    octavo.numbering     見出しに番号を振るか
//    octavo.first-section 最初の節の番号（first_section。ガイダンスを 0 にするなら 0）
//    octavo.pagebreak     "section"（`#` ごとに改ページ）か none。回の区切り
//                         （#octavo-session）では常に改ページする
//
//  講義ノートの体裁（Octavo 自身の値。LaTeX の出力とは揃えない）。はじめは日本語 LaTeX の
//  jsarticle（11pt）を参考に決めた。11pt での版面:
//    行送り     文字の 1.6 倍（17.6pt）
//    本文の幅   440pt（40 字）。左右は紙の中央に
//    行数       36 行。1行目の基準線は紙の上端から 120pt
//    段落       字下げ 1 全角（英語は 1.5em）、段落の間は空けない
//    書体       本文もゴシック（BIZ UDゴシック）。線の太さが均一で、読みに困難のある読み手にも、
//               画面で読む人にも読みやすい。太字はゴシックの太字
//    見出し     節は 1.4 倍、小節は 1.2 倍、小小節は本文の大きさ。どれも前に 1 行、節・小節は
//               後ろに半行
//    図・表     上下は 0.75 行、図とキャプションのあいだは 0.3 行
//    表紙は独立した 1 ページ、目次はローマ数字のページ、本文は 1 から
//  文字の大きさ（fontsize）を変えても同じ決まり: 行送りは 1.6 倍、1 行の字数は 440pt に入るだけ、
//  行数は 1 行目から 630pt に入るだけ
// =====================================================================

#let ja = octavo.lang == "ja"
#let size = octavo.fontsize
#let pitch = 1.6 * size                                 // 行送り
#let width = calc.floor(440pt / size) * size           // 本文の幅: 440pt に入る全角の数
#let lines = calc.floor((630pt - size) / pitch) + 1     // 行数: 1 行目から 630pt に入るだけ
#let first-baseline = 120pt                             // 1 行目の基準線（紙の上端から）

// 1 行の箱を文字の大きさちょうど（1 全角）にして、行の間（leading）で行送りを決める。
// 欧文の既定（字の上端＝大文字の高さ）のままだと、和文の行送りが字によってぶれる
#set text(font: octavo.font, size: size, lang: octavo.lang,
          region: if ja { "JP" } else { "US" },
          top-edge: 0.88em, bottom-edge: -0.12em)
#set par(justify: true, leading: pitch - size, spacing: pitch - size,
         first-line-indent: (amount: if ja { 1em } else { 1.5em }, all: ja))

// 上の余白は 1 行目の字の上端まで、下の余白は最後の行の字の下端（+0.5pt）から
#let margin-top = first-baseline - 0.88 * size
#set page(
  paper: "a4",
  margin: (x: (210mm - width) / 2, top: margin-top,
           bottom: 297mm - margin-top - (lines - 1) * pitch - size - 0.5pt),
  footer-descent: 18pt,
  numbering: none,
)

// ---- 見出し ------------------------------------------------------------
#let off = octavo.first-section - 1
#set heading(numbering: if octavo.numbering {
  (..n) => {
    let v = n.pos()
    v.at(0) = v.at(0) + off
    numbering("1.1", ..v)
  }
} else { none })
#show heading: it => {
  let (scale, after) = if it.level == 1 { (1.4, 0.5) }
                       else if it.level == 2 { (1.2, 0.5) } else { (1.0, 0) }
  if it.level == 1 and octavo.pagebreak == "section" { pagebreak(weak: true) }
  set text(font: octavo.head-font, weight: "bold", size: scale * size)
  set par(first-line-indent: 0em, justify: false)
  block(above: pitch, below: after * pitch + (pitch - size), sticky: true, {
    if it.numbering != none {
      counter(heading).display(it.numbering)
      h(if ja { 1em } else { 0.75em })
    }
    it.body
  })
}

// ---- 箇条書き・表・そのほか（pandoc の既定テンプレートが持っていた定義も）------------
#set list(indent: 1em, body-indent: 1em, spacing: pitch - size)
#set enum(indent: 1em, body-indent: 0.8em, spacing: pitch - size)
#set terms(hanging-indent: 1.5em)
#set table(inset: 6pt, stroke: none)
#show figure.where(kind: table): set figure.caption(position: top)
// 図・表の上下の空きは 0.75 行、図とキャプションのあいだは 0.3 行（表はキャプションが上）。
// 事例・論点などのブロック（独自の kind の figure）には付けない。出典の注
// （figure-note）を付けた図は、図・キャプション・注のまとまりの上下に付ける
// （crossref.typ の octavo-figure-group が octavo-float-sep を読む）
#let float-sep = 0.75 * pitch
#state("octavo-float-sep", none).update(float-sep)
#set figure(gap: 0.3 * pitch)
#show figure: it => if it.kind in (image, table) {
  context if state("octavo-in-figure-group", false).get() { it }
    else { block(above: float-sep, below: float-sep, it) }
} else { it }
#let horizontalRule = line(start: (25%, 0%), end: (75%, 0%))
#let divider = if "divider" in std { divider } else { horizontalRule }
#show raw: set text(font: ("DejaVu Sans Mono",), size: 0.9em)
#show footnote.entry: set par(first-line-indent: 0em)
// 太字はゴシックの太字（jsarticle の \bfseries と同じ）
#show strong: set text(font: octavo.bold-font)

// ---- 回の区切り（原稿の `::: {.session …}`）----------------------------------
// 回の頭は必ず新しいページから（octavo extract がページで切り出すため）。
// 目印（metadata）から、回ごとの開始ページを octavo extract が読む
// 目印に入れる値（context の中で呼ぶ）: 物理ページと、印字されるページ番号
#let octavo-page-mark(key: none, title: none) = {
  let pn = here().page-numbering()
  (key: key, title: title, page: here().page(),
   shown: if pn == none { none } else { numbering(pn, ..counter(page).get()) })
}
#let octavo-session(key, title: none) = {
  pagebreak(weak: true)
  context [#metadata(octavo-page-mark(key: key, title: title)) <octavo-session>]
}

// ---- 表紙と目次 -----------------------------------------------------------
#let names(v) = if v == none { none } else if type(v) == array { v.join(if ja { "、" } else { ", " }) } else { v }
#if octavo.title != none {
  set par(first-line-indent: 0em, justify: false)
  align(center, {
    v(4 * pitch)
    text(font: octavo.head-font, weight: "bold", size: 1.728 * size, octavo.title)
    if octavo.subtitle != none {
      v(0.8 * pitch)
      text(font: octavo.head-font, size: 1.2 * size, octavo.subtitle)
    }
    v(2 * pitch)
    for part in (names(octavo.author), names(octavo.institute), octavo.date) {
      if part != none { text(size: 1.2 * size, part); v(0.5 * pitch) }
    }
  })
}
#if octavo.toc {
  if octavo.title != none { pagebreak() }
  set page(numbering: "i")
  counter(page).update(1)
  outline(depth: octavo.toc-depth, indent: auto)
}
#if octavo.title != none or octavo.toc { pagebreak() }
#set page(numbering: "1")
#counter(page).update(1)
#context [#metadata(octavo-page-mark()) <octavo-body>]
