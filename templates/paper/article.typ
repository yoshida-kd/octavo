// =====================================================================
//  Octavo の論文の体裁（main.typ が #import する）
//
//  octavo build が組むたびに、このファイルの前に `#let octavo-paper = (…)` を書いて
//  build/pdf/<名前>/article.typ に置く。main.typ は表題・著者を渡すだけにして、
//  版面・見出し・表題まわりはここで決める（体裁の手直しが、前からある論文にも届く）。
//  雑誌に合わせて変えるなら、main.typ で `#show: octavo-article.with(…)` のあとに
//  set / show を足すか、このファイルをコピーして直す:
//    octavo template copy paper/article.typ
//
//  使える値（octavo-paper）:
//    lang         "ja" | "en"
//    title / subtitle / author / affiliation / email / date
//                 原稿の冒頭の title・subtitle・author・institute（または affiliation）・email・
//                 date（なければ none。author はいくつもなら並び）。匿名審査（--anonymous）では
//                 anonymous_drop_meta に挙げたもの（既定は著者・所属・メール）が none になる
//    anonymous    匿名審査で組んでいるか
//    serif / sans 本文（明朝）と見出し・太字（ゴシック）のフォントの候補
//    counts       1ページ目に出す分量（none なら出さない）:
//                 (chars, chars-notes, words, words-notes, abstract-chars, abstract-words,
//                  figures, tables)
//    appendix-separate  付録を別の PDF にするか（appendix_separate）
//  付録だけの PDF は `typst compile --input octavo-part=appendix main.typ appendix.pdf`
//  （octavo build が組む）。octavo-part がそれを受ける。
//
//  版面（Octavo 自身の値。LaTeX の出力とは揃えない）。はじめは和文を jsarticle（11pt）、欧文を
//  LaTeX の article（11pt、a4paper）を参考に決めた:
//               和文（11pt）                    欧文（11pt）
//    行送り     17.6pt（1.6 倍）                13.6pt
//    本文の幅   440pt（40 字）                  360pt
//    行数       36 行                           43 行
//    1行目      基準線は紙の上端から 120pt      138pt
//    字下げ     1 全角                          17pt
//    書体       本文は明朝、見出しと太字はゴシック / 本文も見出しもセリフ
//    見出し     1.4 倍・1.2 倍のゴシック、前に 1 行・後ろに半行 / 14.4pt・12pt の太字
//    図・表     上下は 0.75 行、図とキャプションは 0.3 行 / 上下 12pt、キャプションまで 10pt
//    表題       表題は 1.728 倍、著者・日付は 1.2 倍。要旨は 0.9 倍で左右を下げる
// =====================================================================

#let octavo-part = sys.inputs.at("octavo-part", default: "body")
#let ja = octavo-paper.lang == "ja"

// ---- 版面 ----------------------------------------------------------------
#let size = 11pt
// 上の余白は 1 行目の字の上端まで、下の余白は最後の行の字の下端（+0.5pt）から
#let page-box(first-baseline, lines, pitch) = {
  let top = first-baseline - 0.88 * size
  (top: top, bottom: 297mm - top - (lines - 1) * pitch - size - 0.5pt)
}
#let geometry = if ja {
  (width: 440pt, pitch: 17.6pt, indent: 1em, footer: 18pt, ..page-box(120pt, 36, 17.6pt))
} else {
  (width: 360pt, pitch: 13.6pt, indent: 17pt, footer: 20pt, ..page-box(138pt, 43, 13.6pt))
}
#let pitch = geometry.pitch

// 分量の行（1ページ目、著者の下）
#let octavo-counts(c) = {
  let n(x) = {
    let s = str(x)
    let out = ""
    for (i, ch) in s.clusters().rev().enumerate() {
      if i > 0 and calc.rem(i, 3) == 0 { out = "," + out }
      out = ch + out
    }
    out
  }
  let parts = if ja {
    ("本文 " + n(c.chars) + "字（脚注を含めて " + n(c.chars-notes) + "字）",
     if c.abstract-chars > 0 { "要旨 " + n(c.abstract-chars) + "字" },
     "図 " + str(c.figures), "表 " + str(c.tables))
  } else {
    (n(c.words) + " words (" + n(c.words-notes) + " with notes)",
     if c.abstract-words > 0 { "abstract " + n(c.abstract-words) + " words" },
     str(c.figures) + if c.figures == 1 { " figure" } else { " figures" },
     str(c.tables) + if c.tables == 1 { " table" } else { " tables" })
  }
  text(size: 0.85em, parts.filter(p => p != none).join(if ja { "　" } else { " · " }))
}

// 要旨: 小さめの字で、左右を下げる（\small と quotation）
#let octavo-abstract(body) = {
  if octavo-part == "appendix" { return }
  // 要旨が空なら見出しも出さない
  if body == [] or body == [ ] { return }
  set par(first-line-indent: (amount: geometry.indent, all: ja))
  align(center, text(font: if ja { octavo-paper.sans } else { octavo-paper.serif }, weight: "bold",
                     size: 0.9 * size,
                     if ja { "要旨" } else { "Abstract" }))
  v(0.3 * pitch)
  pad(x: if ja { 2em } else { 2.5em }, text(size: 0.9 * size, body))
  v(pitch)
}

// main.typ で渡さなかった（auto の）ものは原稿の冒頭から。none なら出さない
#let octavo-article(title: auto, subtitle: auto, author: auto, affiliation: auto, email: auto,
                    date: auto, counts: auto, body) = {
  let pick(v, key) = if v == auto { octavo-paper.at(key, default: none) } else { v }
  let names(v) = if type(v) == array { v.join(if ja { "、" } else { ", " }) } else { v }
  let title = pick(title, "title")
  let subtitle = pick(subtitle, "subtitle")
  let author = names(pick(author, "author"))
  let affiliation = names(pick(affiliation, "affiliation"))
  let email = pick(email, "email")
  let date = pick(date, "date")
  if author == none and octavo-paper.at("anonymous", default: false) {
    author = if ja { [［匿名審査のため著者名を伏せています］] } else { [[Author details removed for blind review]] }
  }
  set document(title: title) if title != none
  set page(paper: "a4",
           margin: (x: (210mm - geometry.width) / 2, top: geometry.top, bottom: geometry.bottom),
           footer-descent: geometry.footer,
           numbering: if octavo-part == "appendix" { (..n) => "A-" + str(n.pos().first()) } else { "1" })
  // 1行の箱を字の大きさちょうどにして、行の間で行送りを決める（和文の行送りが字でぶれない）
  set text(font: octavo-paper.serif, size: size, lang: octavo-paper.lang,
           region: if ja { "JP" } else { "US" }, top-edge: 0.88em, bottom-edge: -0.12em)
  set par(justify: true, leading: pitch - size, spacing: pitch - size,
          first-line-indent: (amount: geometry.indent, all: ja))
  set heading(numbering: "1.1")
  show heading: it => {
    let (scale, above, below) = if ja {
      if it.level == 1 { (1.4, pitch, 0.5 * pitch) } else if it.level == 2 { (1.2, pitch, 0.5 * pitch) }
      else { (1.0, pitch, 0pt) }
    } else {
      // 欧文: 前後の空きは x の高さ（約 0.43 字）の倍数で、節は前 3.5・後ろ 2.3、ほかは 3.25・1.5
      if it.level == 1 { (14.4 / 11, 3.5 * 0.43 * size, 2.3 * 0.43 * size) }
      else if it.level == 2 { (12 / 11, 3.25 * 0.43 * size, 1.5 * 0.43 * size) }
      else { (1.0, 3.25 * 0.43 * size, 1.5 * 0.43 * size) }
    }
    set text(font: if ja { octavo-paper.sans } else { octavo-paper.serif }, weight: "bold",
             size: scale * size)
    set par(first-line-indent: 0em, justify: false)
    block(above: above, below: below + (pitch - size), sticky: true, {
      if it.numbering != none {
        counter(heading).display(it.numbering)
        h(1em)
      }
      it.body
    })
  }
  set list(indent: 1em, body-indent: 0.8em, spacing: pitch - size)
  set enum(indent: 1em, body-indent: 0.8em, spacing: pitch - size)
  // 図・表の上下の空きと、図とキャプションのあいだ
  let float-sep = if ja { 0.75 * pitch } else { 12pt }
  state("octavo-float-sep", none).update(float-sep)
  set figure(gap: if ja { 0.3 * pitch } else { 10pt })
  show figure: it => if it.kind in (image, table) {
    context if state("octavo-in-figure-group", false).get() { it }
      else { block(above: float-sep, below: float-sep, it) }
  } else { it }
  show figure.caption: set text(size: 0.9em)
  show footnote.entry: set text(size: 0.82em)
  show footnote.entry: set par(first-line-indent: 0em)
  show strong: set text(font: octavo-paper.sans) if ja       // 和文の太字はゴシック
  show raw: set text(font: ("DejaVu Sans Mono",), size: 0.9em)

  // ---- 表題 ----
  {
    set par(first-line-indent: 0em, justify: false)
    align(center, {
      v(2em)
      if octavo-part == "appendix" {
        text(size: 1.2 * size, if ja { "付録" } else { "Online Appendix" })
        v(0.4 * pitch)
      }
      if title != none {
        text(font: if ja { octavo-paper.sans } else { octavo-paper.serif },
             weight: if ja { "bold" } else { "regular" }, size: 1.728 * size, title)
      }
      if subtitle != none and octavo-part != "appendix" {
        v(0.4 * pitch)
        text(size: 1.2 * size, subtitle)
      }
      if octavo-part != "appendix" {
        v(1.5 * pitch)
        for part in (author, affiliation, if email != none { link("mailto:" + email) }, date) {
          if part != none { text(size: 1.2 * size, part); v(0.3 * pitch) }
        }
        let c = if counts == auto { octavo-paper.counts } else { counts }
        if c != none { v(0.5 * pitch); octavo-counts(c) }
      }
      v(1.5 * pitch)
    })
  }
  body
}
