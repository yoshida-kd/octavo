# -*- coding: utf-8 -*-
"""CLI が画面に出す文字列の日本語。

鍵は `i18n.t()` に渡す**英語の原文そのまま**。原文を直したら、ここの鍵も
直すこと（直し忘れは英語のまま出るだけで落ちない）。
`Messages::test_every_message_has_a_japanese_translation` が、コードの中の
`t('…')` とこの表の過不足を突き合わせる。

埋め込みは `{name}` の名前つき。順番は変えてよいが、**名前は原文と同じもの**
を使うこと（`i18n.t` は渡された名前しか差し替えない）。
"""
from __future__ import annotations

MESSAGES: dict = {
    # -- レポート行の頭の印（i18n.tag）--------------------------------
    '[CJK]': '[日本語]',
    '[Word]': '[Word]',
    '[abstract]': '[要旨]',
    '[accepted]': '[許容済み]',
    '[analysis]': '[分析]',
    '[anonymous]': '[匿名]',
    '[assets]': '[素材]',
    '[bib flaws]': '[書誌の不備]',
    '[bib]': '[書誌]',
    '[careful]': '[要注意]',
    '[clash]': '[衝突]',
    '[conditional]': '[条件付き]',
    '[crossref]': '[相互参照]',
    '[failed]': '[失敗]',
    '[fatal]': '[致命的]',
    '[figure]': '[図]',
    '[layout]': '[体裁]',
    '[length]': '[分量]',
    '[appendix]': '[付録]',
    '[missing]': '[欠落]',
    '[note]': '[注意]',
    '[placeholder]': '[仮の値]',
    '[replication]': '[再現用]',
    '[standalone]': '[ヘルパーなし]',
    '[translation]': '[翻訳]',
    '[verify]': '[照合]',
    '[script]': '[台本]',
    '[notes]': '[メモ]',
    'speaker notes for presenter programs: {path}': '発表画面のためのメモ: {path}',
    '{path} was changed after Octavo wrote it, so it is left as it is (delete it and build again to get the notes of the manuscript)': '{path} は Octavo が書いたあとに変えられているので、そのままにした（原稿のメモを反映するには、このファイルを消して組み直す）',
    '[slides]': '[スライド]',
    '[poster]': '[ポスター]',
    '[split]': '[分割]',
    '[stopped]': '[中止]',
    '[table]': '[表]',
    '[typeset]': '[組版]',
    '[unused]': '[未使用]',
    '[values]': '[値]',
    '[warning]': '[警告]',
    '[wrote]': '[書いた]',

    # -- 画面に出す文言 ------------------------------------------------
    # 固有名詞とコマンドは訳しようがないので原文のまま載せている
    '  ok  ': '  ok  ',
    '  └ CSL citations': '  └ CSL 引用',
    '  └ R (Rscript)': '  └ R (Rscript)',
    '  └ Typst output': '  └ Typst 出力',
    '  └ visible to Typst': '  └ Typst から見えるか',
    ' / {n} duplicate {n|pair|pairs}': '／重複 {n} 組',
    ' note ': ' 注意 ',
    '(already there)': '（既にある）',
    '(lines {a}-{b})': '（{a}-{b} 行）',
    '(make sure this data may be redistributed)': '（再配布してよいデータか、必ず確かめること）',
    '(no bibliography list)': '（一覧は出さない）',
    '(no manuscript)': '（原稿がない）',
    '(put the raw data in data/raw/ and say where it came from in data/raw/README.md)': '（data/raw/ に原データを置き、data/raw/README.md に出所を書く）',
    'add an appendix later': '付録を後から足す',
    'add main.tex, to typeset with LaTeX': 'LaTeX で組むなら main.tex を足す',
    '--appendix and --tex are for papers only': '--appendix と --tex は論文（paper）にだけ使える',
    'no {file} beside the manuscript — add it with: {cmd}': '原稿の隣に {file} がない。足すなら: {cmd}',
    'paper: add appendix.md as well (also to an existing paper)': '論文: appendix.md も置く（既にある論文にも足せる）',
    'paper: add main.tex as well, for LaTeX (also to an existing paper)': '論文: LaTeX 用の main.tex も置く（既にある論文にも足せる）',
    '(unknown)': '(不明)',
    '({n} watched {n|input|inputs})': '（監視中の入力 {n} 件）',
    '--no-citations: leaving citations unresolved (for a draft)': '--no-citations: 引用を解決しない（下書き用）',
    'All clear. Ready to submit': '問題なし。投稿できる',
    'Analysis': '分析',
    'Analysis (only when you use a .qmd)': '分析（.qmd を使うときだけ）',
    'Beamer theme metropolis': 'Beamer テーマ metropolis',
    'Building now would put fake numbers in the text -> octavo analysis run': 'このまま組むと本文に仮の数字が入る -> octavo analysis run',
    'CJK fonts': '日本語フォント',
    'CSL cache': 'CSL キャッシュ',
    'CSL citations (--citeproc built in)': 'CSL 引用（--citeproc 内蔵）',
    'Ctrl-C to stop': 'Ctrl-C で止める',
    'Every common format (typst / docx) works.': '通常使う形式（typst / docx）はすべて出力できる。',
    'Fix it, then octavo build. To build with assets/values/ as it is: octavo build --no-analysis': '直してから octavo build を実行する。いまの assets/values/ のまま変換したいなら octavo build --no-analysis',
    'For LaTeX / Beamer too: {cmd} --with-tex': 'LaTeX / Beamer も使うなら: {cmd} --with-tex',
    "For a newer one, take the .deb from https://github.com/jgm/pandoc/releases (apt's is often old)": '新しい版が要るなら https://github.com/jgm/pandoc/releases から .deb を入れる（apt の版は古いことが多い）',
    'Formats you can produce': '出力できる形式',
    'Harano Aji fonts (for LaTeX)': '原ノ味フォント（LaTeX 用）',
    'If it is a result:  add ov_value("name", value) to the .qmd and write {{name}} in the text': '分析結果なら:  .qmd に ov_value("名前", 値) を足し、本文を {{名前}} にする',
    'If it is not:       add the string to lint_accepted in octavo.toml': '結果でないなら: octavo.toml の lint_accepted にその文字列を足す',
    'If you did not, something went wrong — the raw data has been overwritten': '差し替えた覚えがないなら、原データが書き換えられている',
    'If you replaced the data on purpose: octavo analysis run --force, then octavo data hash to record it again': 'データを差し替えたなら octavo analysis run --force のうえ octavo data hash で記録し直す',
    'Japanese document class ltjsarticle': '日本語文書クラス ltjsarticle',
    'Keep this file in git — data/ itself is not, so this is the only record there will be': 'このファイルは git で管理する（data/ 自体は git に入らないので、これが唯一の記録になる）',
    'LuaLaTeX': 'LuaLaTeX',
    'MISSING': '欠落',
    'Next:': '次にやること:',
    'No drift. This is the same data as when it was recorded': '食い違いなし。記録したときと同じデータを使っている',
    'Nothing recorded yet. Make it with: octavo data hash': 'まだ記録がない。octavo data hash で作る',
    'OK': 'OK',
    'Python': 'Python',
    'Quarto': 'Quarto',
    'Recorded fingerprints for {n} {n|file|files} in {path}': '{n} ファイルのハッシュ値を {path} に記録した',
    'Recorded {when}: {n} {n|file|files}': '{when} の記録: {n} ファイル',
    'References cited:': '引用している文献:',
    'To start from scratch: octavo init my-paper': '一から作るなら: octavo init my-paper',
    'TeX (only when you use LaTeX / Beamer)': 'TeX（LaTeX / Beamer を使うときだけ）',
    "The working rules are in AGENTS.md; the manual is Octavo's guide.": '作業の約束事は AGENTS.md に、使い方は Octavo の手引きにある。',
    'To install them all: {cmd}': 'まとめて入れるなら: {cmd}',
    'Tools': 'ツール',
    'Typst': 'Typst',
    'Typst 0.14 or newer': 'Typst 0.14 以上',
    'Typst can see no CJK font': 'Typst から見える日本語フォントがない',
    'Typst output (-t typst)': 'Typst 出力（-t typst）',
    'What to add': '足すもの',
    'Wrote a project skeleton in {path}:': '{path} にひな型を作った:',
    'Wrote {path}. Open it in Word, set up the styles (Heading 1, Body Text, Table Caption and so on), then write this in octavo.toml:': '{path} を作った。Word で開いてスタイル（見出し 1、本文、Table Caption 等）を整え、octavo.toml に次を書く:',
    'Zotero collection name (default: zotero_collection in the config, or the whole library)':
        'Zotero のコレクション名（省略すると設定の zotero_collection、それも無ければライブラリ全体）',
    'machine-readable output (collections)': '機械可読の出力（collections）',
    'login: your Zotero user ID (zotero.org/settings/keys)': 'login: Zotero のユーザー ID（zotero.org/settings/keys）',
    '{key} takes a name or a list of names': '{key} には名前か、名前の並びを書いてください',
    '{n} {n|entry has|entries have} no pinned citation key (pin keys in Better BibTeX to keep them stable)':
        '{n} 件の文献に固定した引用キーがありません（キーが変わらないよう、Better BibTeX でキーを固定してください）',
    'where to read Zotero: the Zotero running here (local), the web API (web), or local if it answers, else web (auto)':
        'Zotero をどこから読むか: このマシンの Zotero（local）、ウェブ API（web）、応答すれば local・無ければ web（auto）',
    'login: the API key (better given on stdin)': 'login: API キー（標準入力で渡すほうがよい）',
    'the Zotero web API refused ({why}). Check the API key and the user ID (octavo bib login)':
        'Zotero のウェブ API に断られました（{why}）。API キーとユーザー ID を確かめてください（octavo bib login）',
    'the Zotero API key cannot write. At zotero.org/settings/keys, allow "Allow write access" for the key':
        'Zotero の API キーに書き込みの権限が無い。zotero.org/settings/keys で、そのキーの「Allow write access」を有効にする',
    'changed in Zotero meanwhile; run octavo bib tidy again':
        'その間に Zotero 側で変更された。octavo bib tidy をもう一度実行する',
    'set the main collection first (zotero_collection): octavo bib tidy keeps that one collection in step with the manuscripts':
        '先にメインのコレクション（zotero_collection）を決めておく。octavo bib tidy は、そのコレクションを原稿の引用と揃える',
    'octavo bib tidy reads Zotero through the web API: octavo bib login':
        'octavo bib tidy は Zotero をウェブ API で読む: octavo bib login',
    "Octavo may not change Zotero in this project. To allow it, set 'zotero_write': True in octavo.toml":
        "このプロジェクトでは Octavo に Zotero の書き換えを許していない。許すなら octavo.toml に 'zotero_write': True を書く",
    '(found outside the linked collections)': '（関連のコレクションの外で見つけた）',
    'the library (in no collection)': 'ライブラリ（どのコレクションにも無い）',
    'cited but nowhere in the Zotero library ({n}): {keys}':
        '引用しているが、Zotero のライブラリのどこにも無い（{n}件）: {keys}',
    'octavo bib tidy looks for them in Zotero and adds them to the main collection':
        'octavo bib tidy で Zotero から探し、メインのコレクションに追加できる',
    'no writing rules or phrase bank yet. Put Markdown files in notes/writing/rules/ and '
    'notes/writing/phrases/ (or in {dir} for every project)':
        '文章のルールもフレーズバンクもまだない。notes/writing/rules/ と notes/writing/phrases/ に Markdown のファイルを置く'
        '（全部のプロジェクトで使うなら {dir} に）',
    'Writing rules (follow them):': '文章のルール（従う）:',
    'Phrase bank (frames to draw on where they fit):': 'フレーズバンク（合う所でだけ使う型）:',
    'print the rules themselves, layered (for the AI)': 'ルールの本文を重ねて出す（AI が読むもの）',
    'no writing pack called {name} (packs: {names})': '文章のルールのパック {name} がない（パック: {names}）',
    '{pack}: no version {ref} (a git tag {pack}@{ref} or {ref} where the pack is); the pack is not used':
        '{pack}: 版 {ref} がない（パックのある git リポジトリのタグ {pack}@{ref} か {ref}）。このパックは使わない',
    'Packs:': 'パック:',
    'versions: {names}': '版: {names}',
    'the manuscript (or appendix) file being written': '書いている原稿（か付録）のファイル',
    '{file}: unknown section {name} (sections: {names})': '{file}: 不明な節 {name}（節: {names}）',
    'packs, general first: {order}. Where two disagree, the later one wins.':
        'パック（一般的なものから順に）: {order}。2つがぶつかったら後ろが勝つ。',
    'what this manuscript uses': 'この原稿が使う分',
    'the section being written (introduction, results, …)': '書いている節（introduction、results など）',
    'writing rules': '文章のルール',
    'say which manuscript: --for DOC or --file FILE': 'どの原稿か: --for 文書 か --file ファイル',
    'Writing rules (follow them)': '文章のルール（従う）',
    'the line being written: its heading picks the section': '書いている行（その見出しから節を選ぶ）',
    'Phrase bank (frames to draw on where they fit; most sentences need none)':
        'フレーズバンク（合う所でだけ使う型。たいていの文には要らない）',
    'no paragraph kind called {kind}': '段落の種類 {kind} がない',
    '(did you mean {names}?)': '（{names} のことか）',
    '{kind} is not used for this manuscript ({why})': '{kind} はこの原稿では使わない種類（{why}）',
    '{pack}: extends {name}, but there is no pack called {name} (packs: {names})':
        '{pack}: extends に {name} とあるが、そのパックがない（パック: {names}）',
    'a kind this manuscript does not use': 'この原稿では使わない種類',
    'this paragraph (line {line}): kind {kind}': 'この段落（{line} 行目）: 種類 {kind}',
    'it claims: {claim}': '主張: {claim}',
    '(none yet)': '（まだない）',
    'paragraph kinds: {kinds}': '段落の種類: {kinds}',
    '({n} picked)': '（{n} 項目を選んだ）',
    "only this kind of paragraph from the phrase bank (pack/file#heading); with --line, read from the paragraph's <!-- para: … --> mark":
        'フレーズバンクのこの種類の段落だけ（パック/ファイル#見出し）。--line なら、その段落の <!-- para: … --> から読む',
    'each paragraph: its kind, the claim in its <!-- para: … --> mark and its first sentence':
        '段落ごとに、種類と、<!-- para: … --> に書いた主張と、本文の最初の文',
    'no kind': '種類なし',
    'unknown kind': '不明な種類',
    'no text yet': '本文がまだない',
    'needs a blank line before the mark (it joins the paragraph above)':
        '印の前に空行が要る（このままでは前の段落とつながる）',
    'note: the third paragraph in a row of this kind': '注: 同じ種類の段落が3つ目',
    'question for the author at line {line}: {text}': '著者への問い（{line} 行目）: {text}',
    'questions for the author': '著者への問い',
    '{n} <!-- ask: --> {n|comment|comments} left': '<!-- ask: --> が {n} 件残っている',
    'answer each one (write the sentence, or tell the assistant), then delete the comment':
        'それぞれに答え（文を書くか、AI に伝える）、コメントを消す',
    'claim': '主張',
    'first': '最初の文',
    '{n} {n|paragraph|paragraphs}': '{n} 段落',
    'the same phrase-bank line {n|once|# times} under "{heading}": {text} ({id}) at lines {lines}':
        '「{heading}」の下で、フレーズバンクの同じ行を {n} 回: {text}（{id}）、{lines} 行目',
    '{doc}: packs {order}': '{doc}: パック {order}',
    'writing_off names nothing: {id}': 'writing_off に当たる項目がない: {id}',
    '{n} {n|pack|packs}: {names}': 'パック {n} 個: {names}',
    '{n} {n|pack|packs} can be read: {names}': 'パック {n} 個を読める: {names}',
    'checked against the rules': 'ルールとの照合',
    '{doc}: never (octavo revise {doc})': '{doc}: まだ一度もない（octavo revise {doc}）',
    '{doc}: {n} of {of} {of|paragraph|paragraphs} written or changed since {at} (octavo revise {doc})':
        '{doc}: {at} のあとに書いたか変えた段落が {of} のうち {n}（octavo revise {doc}）',
    'The title and the abstract': '題と要旨',
    'Writing rule packs (general first)': '文章のルールのパック（一般的なものから）',
    'loose files': 'パックに入れていないファイル',
    'unknown section {name} (sections: {names})': '不明な節 {name}（節: {names}）',
    '{file} is not a manuscript of this project': '{file} はこのプロジェクトの原稿ではない',
    '({n} turned off)': '（{n} 個を使わない）',
    'Writing rules turned off': '使わない文章のルール',
    'every section': 'すべての節',
    'continues nothing (no mark above it under this heading)':
        '続きの相手がない（この見出しの下で、前に印がない）',
    'only the files for this section; the rules and phrases read for every section are left out (run without --section-only for those)':
        'この節のファイルだけ。どの節でも読むルールとフレーズは除いてある（それを読むには --section-only を付けずに実行する）',
    'leave out what is read for every section: only the files for this section (when moving on to another section)':
        'どの節でも読むものを除き、この節のファイルだけにする（別の節に移ったとき）',
    "the lines a rule's Flag: matches, rule by rule (places to reread)":
        'ルールの Flag: に当たった行を、ルールごとに（読み直す所）',
    '--section-only needs the section: --section NAME, or --file FILE --line N':
        '--section-only には節が要る: --section NAME か、--file FILE --line N',
    '{file}: the Flag under "{title}" is not a regular expression ({pattern}: {why})':
        '{file}: 「{title}」の Flag が正規表現になっていない（{pattern}: {why}）',
    '{doc}: no line matches a Flag of the writing rules': '{doc}: 文章のルールの Flag に当たる行はない',
    '{doc}: {n} {n|place|places} to reread (a Flag marks where a word appears, not that it is wrong)':
        '{doc}: 読み直す所が {n} 件（Flag は語が出ている所を示すだけで、誤りとは限らない）',
    'places to reread': '読み直す所',
    'the heading "{heading}" names no section, so the rules and phrases of a section are not included. Say the section with --section NAME, or label the heading with #sec-NAME (sections: {names})':
        '見出し「{heading}」からは節が決まらないので、節ごとのルールとフレーズは入っていない。--section NAME で節を言うか、見出しに #sec-NAME のラベルを付ける（節: {names}）',
    '--contains and --lines go with --paragraphs': '--contains と --lines は --paragraphs と一緒に使う',
    '--lines takes a range of lines: 60-120 (or 60- for the rest)':
        '--lines には行の範囲を書く: 60-120（60- なら最後まで）',
    'contains': '含むもの',
    'with --paragraphs: under each paragraph, the Contains: line of its kind (to check the paragraph against; nothing is compared for you)':
        '--paragraphs と一緒に: 各段落の下に、その種類の Contains: の行を添える（段落と照らすため。照合はしない）',
    'with --paragraphs: only the paragraphs in these lines (60-120)':
        '--paragraphs と一緒に: この行の範囲の段落だけ（60-120）',
    'the writing rules and phrase bank to follow': '従う文章のルールとフレーズバンク',
    'Typst slides (handout)': 'Typst スライド（配布用）',
    'Appendix as a separate PDF': '付録を別の PDF にする',
    'Numbers of figures and tables': '図表・式の番号の振り方',
    'References of the slides': 'スライドの参考文献',
    'main collection: {path}':
        'メインのコレクション: {path}',
    'linked: {names}': '関連付けた: {names}',
    'linked: {paths}':
        '関連: {paths}',
    'cited but not in the main collection — to add ({n}):':
        '引用しているがメインに無い — 追加する（{n}件）:',
    'cited nowhere — to move into the uncited collection, still in the main one ({n}):':
        'どこでも引用していない — メインに残したまま「非引用文献」へ移す（{n}件）:',
    'cited — to sort into the sections they are cited in ({n}):':
        '引用している — 引用している節へ仕分ける（{n}件）:',
    'collections Octavo made whose section number changed — to rename ({n}):':
        'Octavo の作ったコレクションで、節の番号が変わったもの — 名前を変える（{n}件）:',
    'collections to make ({n}):': '作るコレクション（{n}件）:',
    'collections Octavo made that are now empty — to delete ({n}):':
        'Octavo が作って空になったコレクション — 消す（{n}件）:',
    'collection {path}': 'コレクション {path}',
    'its collection could not be made': '入れるコレクションを作れなかった',
    'Zotero did not make the collection {name} ({why})': 'Zotero がコレクション {name} を作らなかった（{why}）',
    '(skipped)':
        '（対象外）',
    'not cited, but the citation key is not pinned, so left alone ({n}):':
        '引用していないが、引用キーが固定されていないのでそのままにする（{n}件）:',
    'the main collection matches the manuscripts':
        'メインのコレクションは原稿の引用と一致している',
    'nothing was changed. octavo bib tidy --apply changes Zotero as above (only which collection the entries are in, and the collections for sorting them; no entry is deleted)':
        '何も変更していない。octavo bib tidy --apply で上のとおり Zotero を書き換える（変えるのは文献がどのコレクションに入っているかと、仕分けのコレクションだけで、文献は消さない）',
    'changed {n} {n|entry|entries} in Zotero. Then: octavo bib pull':
        'Zotero の文献を {n} 件書き換えた。続けて: octavo bib pull',
    'tidy: change Zotero as planned (needs zotero_write: True)':
        'tidy: 計画どおりに Zotero を書き換える（zotero_write: True が要る）',
    'tidy: only these citation keys (comma-separated)':
        'tidy: この引用キーの文献だけ（カンマ区切り）',
    '[Priorwork]':
        '[Priorwork]',
    '{n} {n|paper is|papers are} not in the .bib yet: add {n|it|them} to Zotero, octavo bib pull, then octavo priorwork resolve':
        '.bib にまだ無い論文が {n} 件: Zotero に入れ、octavo bib pull のあと octavo priorwork resolve',
    'unreadable: {why}':
        '読めない: {why}',
    'a newer format (version {v}): read only what this Octavo knows; update Octavo':
        '新しい形式（版 {v}）。この Octavo が知っている所だけ読む。Octavo を更新する',
    'the text {name} is missing':
        '本文 {name} が無い',
    'nothing from Priorwork yet ({dir})':
        'Priorwork から受け取ったものはまだない（{dir}）',
    'edited by hand since Priorwork wrote it':
        'Priorwork が書いたあとに手で変えられている',
    '{n} {n|paper is|papers are} not in the .bib yet ({k} can be replaced now: octavo priorwork resolve)':
        '.bib にまだ無い論文が {n} 件（いま置き換えられるのは {k} 件: octavo priorwork resolve）',
    'the main collection':
        'メインのコレクション',
    'a linked collection':
        '関連のコレクション',
    'not linked yet: octavo priorwork link {survey}':
        'まだ関連付けていない: octavo priorwork link {survey}',
    'Zotero: {name} — {where}':
        'Zotero: {name} — {where}',
    '{n} {n|mark|marks}':
        '{n} 件',
    '(dry run — nothing changed)':
        '（試しただけで、何も変えていない）',
    'replaced {n} Priorwork {n|mark|marks} with the .bib keys':
        'Priorwork の印 {n} 件を .bib のキーに置き換えた',
    'not in the .bib yet ({n}): add them to Zotero and octavo bib pull: {marks}':
        '.bib にまだ無いもの（{n} 件）: Zotero に入れて octavo bib pull する: {marks}',
    'no survey called {name} in {dir}':
        '{dir} に {name} というサーベイは無い',
    "nothing to link: every survey's collection is already the main or a linked one":
        '関連付けるものは無い: どのサーベイのコレクションも、もうメインか関連に入っている',
    'what came from Priorwork (literature/priorwork/)':
        'Priorwork から受け取ったもの（literature/priorwork/）',
    'link: only this survey':
        'link: このサーベイだけ',
    'show what would change, change nothing':
        '何が変わるかを見せるだけで、変えない',
    '{n} Priorwork {n|mark|marks} can now take {n|its|their} .bib {n|key|keys}: octavo priorwork resolve':
        'Priorwork の印 {n} 件を、いま .bib のキーに置き換えられる: octavo priorwork resolve',
    '{n} cited {n|paper was|papers were} checked by Priorwork only against the abstract or not at all — read {n|it|them} before leaning on {n|it|them}:':
        '引いている論文のうち {n} 件は、Priorwork が要旨でしか（または、まったく）確かめていない — 強く頼る前に読む:',
    'no Priorwork workspace: give --workspace (a folder with .priorwork/ in it) or set OCTAVO_PRIORWORK_WORKSPACE':
        'Priorwork のワークスペースが無い: --workspace（.priorwork/ のあるフォルダ）を渡すか、OCTAVO_PRIORWORK_WORKSPACE を設定する',
    'received':
        '受け付け済み',
    'done ({survey})':
        '済み（{survey}）',
    'declined ({why})':
        '断られた（{why}）',
    'the request has no text (--text, or on stdin)':
        '依頼の文が無い（--text か、標準入力で）',
    'sent the request to Priorwork: {path}':
        'Priorwork に依頼を送った: {path}',
    "list=what is there (default) / resolve=replace @PRIORWORK:<DOI> with the .bib keys / link=add the surveys' Zotero collections to zotero_linked / cards=the papers' cards (JSON) / ask=send a request to the Priorwork workspace / requests=what became of them":
        'list=一覧（既定） / resolve=@PRIORWORK:<DOI> を .bib のキーに置き換える / link=サーベイの Zotero コレクションを zotero_linked に足す / cards=論文のカード（JSON） / ask=Priorwork のワークスペースに依頼を送る / requests=依頼がどうなったか',
    'ask, requests: the Priorwork workspace (default: OCTAVO_PRIORWORK_WORKSPACE)':
        'ask, requests: Priorwork のワークスペース（既定は OCTAVO_PRIORWORK_WORKSPACE）',
    'ask: start=make a survey from the manuscript / use-surveys=use surveys already there':
        'ask: start=原稿からサーベイを作る / use-surveys=あるサーベイを使う',
    'ask: the manuscript the request is about':
        'ask: 依頼の対象の原稿',
    'ask: the request (default: read from stdin)':
        'ask: 依頼の文（既定は標準入力から読む）',
    'Main Zotero collection (the .bib)': 'メインの Zotero コレクション（.bib になる）',
    'Linked Zotero collections (surveys)': '関連の Zotero コレクション（調査など）',
    'Let octavo bib tidy change the Zotero collection': 'octavo bib tidy に Zotero のコレクションの書き換えを許す',
    'the Zotero web API failed ({why})': 'Zotero のウェブ API が失敗しました（{why}）',
    'saved the Zotero web API key to {path} ({n} {n|collection|collections} found)':
        'Zotero のウェブ API のキーを {path} に保存しました（コレクション {n} 個）',
    'the whole library': 'ライブラリ全体',
    'usage: octavo bib login --user-id ID (and the API key on stdin)': '使い方: octavo bib login --user-id ID（API キーは標準入力で）',
    'on a server without Zotero, use the Zotero web API: octavo bib login': 'Zotero の無いサーバーでは、Zotero のウェブ API を使う: octavo bib login',
    'cannot reach the Zotero web API ({why})': 'Zotero のウェブ API に届きません（{why}）',
    'Zotero web API / {what}': 'Zotero のウェブ API / {what}',
    'the Zotero web API needs an API key and your user ID: octavo bib login':
        'Zotero のウェブ API には API キーとユーザー ID が要ります: octavo bib login',
    'more than one collection is called {name}; give the path (parent / child): {paths}':
        '{name} という名前のコレクションが複数あります。パス（親 / 子）で指定してください: {paths}',
    '{path} and {n} subcollections': '{path} とその下の {n} 個のコレクション',
    'Zotero is not answering ({where}).': 'Zotero が応答しない（{where}）。',
    'Zotero local API / collection {name}': 'Zotero ローカル API / コレクション {name}',
    'Zotero local API / the whole library': 'Zotero ローカル API / ライブラリ全体',
    '\\poscite{{{key}}}: no such key in the .bib': '\\poscite{{{key}}}: .bib にキーがない',
    'not in the .bib, shown as "key?" (the PDF is made anyway; octavo check cites lists them): {keys}':
        '.bib に無い文献は「キー?」と出した（PDF は作った。octavo check cites が一覧にする）: {keys}',
    'a CJK font for Typst': 'Typst 用の日本語フォント',
    'a Typst numbering string ("1." and the like) or "none"': 'Typst の numbering 文字列（"1." など）か "none"',
    'a Word file for your coauthors': '共著者に渡す Word ファイル',
    'a conditional': '条件分岐',
    'a document called {name} already exists ({path})': '同じ名前の文書が既にある: {name}（{path}）',
    'a hex colour like "#0e2f92", or "none"': '"#0e2f92" のような16進数のカラーコードか "none"',
    'a style ID or an alias': 'スタイル ID か別名',
    'install TeX to use this (missing: {what})': 'TeX を入れれば出力できる（足りない: {what}）',
    'add a manuscript (as many as you like)': '原稿を足す（何本でも）',
    'add one with octavo new paper|slides|lecture <name>, or check documents in octavo.toml': 'octavo new paper|slides|lecture <名前> で足すか、octavo.toml の documents を確かめる',
    'add the blind-review checks as well (self-citations and the like)': '匿名審査で出すときの検査も足す（自己引用など）',
    'added': '追加された値',
    'aliases:': '別名:',
    '{n|the one is|all # are} in the .bib': '{n} 件すべて .bib にある',
    '{n|the one is|all # are} up to date (not running {n|it|them})': '{n} 本とも最新（実行しない）',
    '{n|the one resolves|all # resolve}': '{n} 個すべて解決できる',
    'also list entries you never cite': '引いていない書誌も出す',
    'also list values the text does not use': '本文が使っていない値も出す',
    'analysis': '分析',
    'analysis freshness': '分析が最新か',
    "analysis takes either 'analysis.qmd' or {{'src': '…', 'deps': ['data/*.csv'], 'manual': True}} (got {got})": "analysis には 'analysis.qmd' か {{'src': '…', 'deps': ['data/*.csv'], 'manual': True}} の形で書く（いまは {got}）",
    'appendix': '付録',
    'are you reaching for a Windows Zotero from inside WSL? (then either put WSL2 in mirrored networking mode, or export the library from Zotero by hand and put it at bib_file)': 'WSL から Windows の Zotero を見ようとしていないか（その場合は WSL2 のネットワークモードを mirrored にするか、Zotero 側で手動でライブラリをエクスポートして bib_file に置くこと）',
    'beamer': 'beamer',
    'bib': '書誌',
    'bib contents': '書誌の内容',
    'biber': 'biber',
    'biber (not needed with CSL)': 'biber（CSL 運用では不要）',
    'build a small manuscript for real and show how the citations come out': '小さな原稿を実際に組んで、引用の出方を見せる',
    'build document example-paper as Word': '文書 example-paper を Word にする',
    'build every format, typeset them too': 'すべての形式を作り、組版まで行う',
    'build everything the config says': '設定どおりに全部作る',
    'build for blind review (hide anything identifying)': '匿名審査用に組む（著者が分かる箇所を伏せる）',
    'build the appendix too': '付録も変換する',
    'build the manuscripts': '原稿を変換する',
    'building only session {part} of {file}': '{file} の {part} 回だけを組む',
    'building with anything identifying hidden (::: {.no-anonymous} blocks and the title-block metadata)': '著者が分かる箇所を伏せて組む（::: {.no-anonymous} で囲んだ部分と、タイトル部分のメタデータ）',
    'bundle packs one format at a time (--to typst, say)': 'bundle は1つの形式だけをまとめる（--to typst など）',
    'cannot compare with git: {why}': 'git と比べられない: {why}',
    'cannot list the collections ({why})': 'コレクション一覧を取得できない（{why}）',
    'cannot read {path} as a .docx ({why})': '.docx として読めない: {path}（{why}）',
    'cannot run git: {why}': 'git を呼べない: {why}',
    'cannot run it: {why}': '実行できない: {why}',
    'check that the words around them ("slightly", "about" and the like) still hold': '本文の言い回し（「わずかに」「約」など）も合っているか確かめること',
    'citation keys': '引用キー',
    'comment': 'コメント',
    'comments only': 'コメントだけ',
    'compared with {when}': '{when} の時点との比較',
    'contents differ': '内容が異なる',
    'could not fetch the CSL style {id}: {why}': 'CSL スタイル {id} を取得できなかった: {why}',
    "could not fetch the CSL, but chicago-author-date is pandoc's built-in default — carrying on": 'CSL を取得できなかったが、chicago-author-date は pandoc の内蔵の既定なのでそのまま進める',
    'could not get the default reference.docx out of pandoc:': 'pandoc の既定 reference.docx を取り出せなかった:',
    'cross-check citation keys against the .bib': '引用キーと .bib の突き合わせ',
    'cross-check {{…}} against assets/values/': '本文の {{…}} と assets/values/ の突き合わせ',
    'cross-check {{…}} in the text against assets/values/': '本文の {{…}} と assets/values/ の突き合わせ',
    'cut it down, or check the journal rules': '削るか、雑誌の規定を確かめる',
    'data': 'データ',
    'data fingerprints': 'データのハッシュ値',
    'data/raw is not included (--with-raw-data adds it, once you have checked it may be shared)': 'data/raw は入れていない（--with-raw-data で入る。再配布の可否を確かめてから）',
    'decimal': '小数',
    'decimal in parentheses (a standard error?)': '括弧内の小数（標準誤差？）',
    'deleted': '削除',
    'diagnose the environment': '環境の診断',
    'did you mean: {key}': 'もしかして: {key}',
    'display language': '表示言語',
    'do not go and fetch a CSL': 'CSL を取りに行かない',
    'do not run the .qmd (build with assets/values/ as it is)': '.qmd を実行しない（いまの assets/values/ のまま変換する）',
    'document names (default: all of them)': '文書の名前（既定: 全部）',
    'documents': '文書',
    'documents in octavo.toml is not picking up {glob} — check it': 'octavo.toml の documents が {glob} に一致していない。documents を確認する',
    "documents['{name}'] has a bad profile: {got} (one of {allowed})": "documents['{name}'] の profile が不正: {got}（{allowed}）",
    "documents['{name}'] has bad targets: {bad}": "documents['{name}'] の targets が不正: {bad}",
    "documents['{name}'] needs at least 'src'": "documents['{name}'] には少なくとも 'src' が要る",
    'dropped {n} {n|block that does|blocks that do} not belong in this output': '用途に合わないブロック {n} 個を落とした',
    'dropped {n} needless {n|field|fields} and wrote {path} (the original is untouched)': '{n} 個の余計なフィールドを落として {path} に書いた（元のファイルは触っていない）',
    'e.g.': '例:',
    'environment record': '環境の記録',
    'every figure the text uses is there': '本文が貼っている図は揃っている',
    'every one matches a .qmd': '全部が .qmd に対応している',
    'every {{…}} in the text resolves': '本文の {{…}} はすべて解決できる',
    'failed:': '失敗:',
    'failed: {unit}': '失敗: {unit}',
    'fatal ': '致命的 ',
    "fetch a journal's style (CSL)": '雑誌の書式（CSL）を取得する',
    'fetch it with: octavo csl get {id}': 'octavo csl get {id} で取得できる',
    'fetch the .bib from Zotero': 'Zotero から .bib を取得する',
    'fetched the CSL: {path}': 'CSL を取得した: {path}',
    'figure files': '図のファイル',
    '{path} (and .pdf — placeholders)': '{path}（と .pdf。仮の図）',
    'files under data/ right now: {n}': 'いま data/ にあるファイル: {n} 件',
    'find results typed into the manuscript': '原稿に手入力された数値を探す',
    'fontconfig': 'fontconfig',
    'for blind review (run octavo build --anonymous first)': '匿名審査用（先に octavo build --anonymous）',
    'for blind review, decide whether to mask them as Author (year) — it depends on the journal': '匿名審査なら Author (年) に伏せるか判断する（雑誌の規定による）',
    'format (default: typst)': '形式（既定: typst）',
    'formats (default: everything that works)': '形式（既定: 出力できるもの全部）',
    'found nothing that looks like a hand-typed result': '原稿に手入力された分析結果らしき数値は見つからなかった',
    'fresh': '最新',
    'octavo analysis run, or check the spelling of the name': 'octavo analysis run、または名前の綴りを確かめる',
    'octavo analysis run (or octavo build, for a figure drawn in Typst)': 'octavo analysis run（Typst で描いた図なら octavo build）',
    'octavo build <name> could not tell them apart — pick another': 'octavo build <名前> で区別できなくなるので、別の名前にすること',
    'name the style to fetch, e.g. octavo csl get apa': '取得するスタイルの名前を付けてください（例: octavo csl get apa）',
    '{name}: it is the appendix of {owner}, and goes with it': '{name}: {owner} の付録なので、一緒に移します',
    'octavo checkbib (what you decide not to fix goes in bib_accepted)': 'octavo checkbib（直さないと決めたものは bib_accepted へ）',
    'octavo data hash to record / status to check': 'octavo data hash で記録する / status で確かめる',
    'octavo lint (what is not a result: [40%]{.no-lint} in the text, or lint_accepted)':
        'octavo lint（結果でないものは本文で [40%]{.no-lint} とするか、lint_accepted へ）',
    '::: blocks': '::: の囲み',
    '{key}: nothing in it yet, so no handout': '{key}: まだ中身がないので、配布資料は作らない',
    '{n} {n|note|notes} under the slides of {deck}': '{deck} のスライドの下にノート {n} 個',
    '{n} {n|slide|slides} from {deck}': '{deck} からスライド {n} 枚',
    'the slides could not be typeset, so the script has no pictures:': 'スライドが組めないので、台本に貼る絵がない:',
    'could not read where the notes are in the slides (typst eval needs Typst 0.15):':
        'ノートがスライドのどこにあるか読めなかった（typst eval には Typst 0.15 が要る）:',
    'octavo build {name} --to typst-notes --compile (it typesets the slides first and lays the notes under them)':
        'octavo build {name} --to typst-notes --compile（先にスライドを組み、その下にノートを置く）',
    'session {key} has nothing in it yet, so it gets no slides': '回 {key} にはまだ中身がないので、スライドは作らない',
    'removed {n} old session {n|file|files} that no longer match the notes: {files}':
        '講義ノートにもう無い回のファイル {n} 個を消した: {files}',
    'line {n}: ::: {.figure-note} is not right after a figure or table, so it is set as a plain paragraph':
        '{n} 行目: ::: {.figure-note} が図表のすぐ後にないので、ふつうの段落として組む',
    'octavo lint': 'octavo lint',
    '{n} {n|is|are} not read as meant': '{n} 個が思ったとおりに読まれない',
    'every ::: block is read as a block': '::: の囲みはすべて囲みとして読まれる',
    'not read as a block — put a blank line before the opening :::': '囲みとして読まれない — 開きの ::: の前に空行を入れる',
    'shown in no output — did you mean .{name}?': 'どの出力にも出ない — .{name} のことか',
    'the slide "{title}" (page {page}) did not fit and runs over {n} pages '
    '— split it with \\newslide, or shorten it':
        'スライド「{title}」（{page} ページ）が入りきらず {n} ページになった — \\newslide で分けるか、短くする',
    'the slide "{title}" did not fit, so it goes on over a slide titled "{title}{cont}" (add a \\newslide to choose where it breaks)':
        'スライド「{title}」が入りきらないので、「{title}{cont}」の1枚に続けた（分ける場所を選ぶなら \\newslide を入れる）',
    'the untitled slide on page {page} did not fit and runs over {n} pages '
    '— split it with \\newslide, or shorten it':
        '{page} ページの題のないスライドが入りきらず {n} ページになった — \\newslide で分けるか、短くする',
    'shown in no output — not a name octavo knows (pdf, slides, word, …)': 'どの出力にも出ない — octavo の知らない名前（pdf・slides・word など）',
    '{n} ::: {n|block is|blocks are} written so that pandoc or octavo will not read {n|it|them} as meant':
        '::: の囲み {n} 個が、pandoc か octavo に思ったとおりに読まれない書き方になっている',
    'octavo — build LaTeX / Typst / Beamer / Word from a Markdown manuscript.': 'octavo — Markdown の原稿から LaTeX / Typst / Beamer / Word を作る。',
    'gathered {n} {n|file|files} into {path}': '{n} ファイルを {path} に集めた',
    'git': 'git',
    'gone': '存在しない',
    'hand-typed numbers': '手入力の数値',
    'how it runs': '実行環境',
    'if you deleted or renamed a .qmd, delete its .json too': '.qmd を消した／改名したなら、この .json も消す',
    'if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it': '.qmd を消した／名前を変えたなら、このファイルも消す（古い数値が本文に入り続ける）。手で置いたものならそのままでよい',
    'in the text but with no value (left as they are):': '本文にあるのに値がない（そのまま残る）:',
    'inserted': '挿入',
    'insertions only': '挿入だけ',
    'install it from https://github.com/typst/typst/releases (cargo works too)': 'https://github.com/typst/typst/releases から入れる（cargo でも可）',
    'is Settings -> Advanced -> "Allow other applications on this computer to communicate with Zotero" on?': '設定 → 詳細 →「他のアプリケーションとの通信を許可」が入っているか',
    'is Zotero running?': 'Zotero を起動しているか',
    'is the analysis (.qmd) up to date?': '分析 (.qmd) が最新かどうか',
    'it needs Zotero 7 or newer, with Settings -> Advanced -> "Allow other applications" turned on': 'Zotero 7 以降で、設定 → 詳細 →「他のアプリケーションとの通信を許可」が要る',
    'just one session': '1回分だけ',
    'keep luatexja / ltjsarticle in main.tex': 'main.tex の luatexja / ltjsarticle を外さないこと',
    'keep what it built': '生成したファイルを残す',
    'kept in: {path}': '置き場所: {path}',
    'kept: {path}': '残した: {path}',
    'latexmk': 'latexmk',
    'leave citations unresolved (a fast look at a draft)': '引用を解決しない（下書きを速く見たいとき）',
    'leave it as a folder instead of a zip': 'zip にせずフォルダで残す',
    'left alone': 'そのまま',
    'length': '分量',
    "list a coauthor's tracked changes": '共著者の変更履歴を一覧にする',
    'list the output formats': '出力できる形式の一覧',
    'list the references you cite': '引いている文献を一覧する',
    'list the registered manuscripts': '登録されている原稿の一覧',
    'ltjsarticle (texlive-lang-japanese)': 'ltjsarticle（texlive-lang-japanese）',
    'luatexja': 'luatexja',
    # octavo lock
    'mark text as settled, and see whether it was changed since': '確定した文章をロックし、そのあと変わっていないかを見る',
    'lock text that is settled, and see what changed since': '確定した文章をロックする・変わっていないか見る',
    'the document name (default: every document)': '文書の名前（既定: すべての文書）',
    'lock the paragraph on this line': 'この行の段落をロックする',
    'with --line: the whole section the line is in': '--line と使う: その行のある節をまるごと',
    'the whole document, with its title, abstract and appendix': '文書をまるごと（題・要旨・付録も）',
    'the file the line is in (the manuscript or its appendix)': 'その行のあるファイル（原稿か付録）',
    'keep these as they are now, and lock that': 'いまの文章を認めて、それをロックする',
    'put the locked text of these back': 'ロックしたときの文章に戻す',
    'these may be changed again': 'ロックを外す',
    'exit with 1 if any locked text was changed': 'ロックした文章が変わっていれば、1 で終わる',
    'octavo lock needs the Rust octavo (in the octavo-kit wheel for Linux, macOS and Windows, or the VS Code extension)':
        'octavo lock には Rust の octavo が要る（Linux・macOS・Windows の octavo-kit の wheel か、VS Code の拡張機能に入っている）',
    'machine-readable JSON': 'JSON 形式',
    'made': '作った',
    'made {n} {n|file|files}': '{n} ファイル作った',
    'made {path}': 'できた: {path}',
    'make the post-acceptance replication package (a different set of files)': '採択後の再現用パッケージを作る（投稿用とは中身が異なる）',
    'manuscript': '原稿',
    'matches the record from {when} ({n} {n|file|files})': '{when} の記録と一致（{n} 件）',
    'install pandoc to use this (missing: {what})': 'pandoc を入れれば出力できる（足りない: {what}）',
    'not found (only needed for Word and LaTeX: octavo tool-get pandoc)': 'なし（Word と LaTeX にだけ要る: octavo tool-get pandoc）',
    'missing: {what}': '足りない: {what}',
    'name': '名前',
    'next:': '次:',
    '{n} manual {n|one is|ones are} stale. octavo build does not run {n|it|them}: run {n|it|them} with octavo analysis run': '手動指定の {n} 本が古い。octavo build では実行されないので、octavo analysis run で実行する',
    'running {unit}…': '実行中: {unit}…',
    'manual': '手動',
    '{unit} is stale but runs only when asked (manual) — octavo analysis run {unit}': '{unit} は古いが、手動指定なので自動では実行しない — octavo analysis run {unit}',
    'no registered analysis called {name}': '{name} という分析は登録されていない',
    'registered: {names}': '登録されているもの: {names}',
    'with run: only these .qmd (run even if not stale)': 'run と一緒に: この .qmd だけ（古くなくても実行する）',
    'name a .qmd only with run: octavo analysis run {names}': '.qmd を指定できるのは run のときだけ: octavo analysis run {names}',
    'macOS: LuaLaTeX finds the system fonts itself': 'macOS: LuaLaTeX はシステムのフォントを自分で探す',
    'brew install pandoc': 'brew install pandoc',
    'MacTeX brings the Harano Aji fonts LaTeX uses: brew install --cask mactex-no-gui': 'LaTeX が使う原ノ味フォントは MacTeX に入っている: brew install --cask mactex-no-gui',
    'not needed on macOS': 'macOS では要らない',
    'brew install --cask font-biz-udgothic font-biz-udmincho font-inter': 'brew install --cask font-biz-udgothic font-biz-udmincho font-inter',
    'brew upgrade pandoc': 'brew upgrade pandoc',
    'brew install --cask mactex-no-gui (several GB; open a new terminal afterwards)': 'brew install --cask mactex-no-gui（数 GB。入れたらターミナルを開き直す）',
    'comes with MacTeX: brew install --cask mactex-no-gui': 'MacTeX に入っている: brew install --cask mactex-no-gui',
    'brew install typst': 'brew install typst',
    'brew upgrade typst': 'brew upgrade typst',
    'not needed with CSL. Only if you go back to biblatex: it comes with MacTeX': 'CSL なら不要。biblatex に戻すときだけ（MacTeX に入っている）',
    'comes with MacTeX (or set beamer_theme to default if you do not use it)': 'MacTeX に入っている（使わないなら beamer_theme を default に）',
    'brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp. For a font kept elsewhere, point TYPST_FONT_PATHS at its folder': 'brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp。別の場所のフォントを使うなら TYPST_FONT_PATHS にそのフォルダを',
    'referenced by {name}': '{name} が参照している',
    'output': '出力',
    'bibliography': '書誌',
    'there is no paper. Name the document to package (octavo bundle <name>)': '論文がない。まとめる文書の名前を指定すること（octavo bundle <名前>）',
    'there is more than one paper. Name the one to package: octavo bundle <name>': '論文が複数ある。どれをまとめるか指定すること: octavo bundle <名前>',
    'papers: {names}': '論文: {names}',
    'unknown output format: {name}': '不明な出力形式: {name}',
    'body word count': '本文の語数',
    'body character count': '本文の文字数',
    'abstract word count': '要旨の語数',
    'abstract character count': '要旨の文字数',
    ' words': '語',
    ' characters': '字',
    '{doc}: {what}': '{doc} の{what}',
    '(appendix)': '(付録)',
    "'ja' or 'en'": "'ja' か 'en'",
    "'csl' or 'native'": "'csl' か 'native'",
    "'16-9' or '4-3'": "'16-9' か '4-3'",
    'needed for CSL citation processing (--citeproc)': 'CSL による引用処理（--citeproc）に要る',
    'This list is **for reading**. Do not copy the docx back into the manuscript.': 'この一覧は**読むためのもの**。docx をそのまま原稿に戻さないこと。',
    'In the returned docx, {{n_obs}} is already the literal text "1,523";': '戻ってきた docx では {{n_obs}} が既に「1,523」という文字になっていて、',
    'writing it back pins the number into the manuscript (and breaks what this tool is for).': '書き戻すと数値の出所が原稿に固定される（このツールの前提が壊れる）。',
    'Make the edits in the .md, and change numbers in the .qmd.': '直すのは .md 側、数値を変えるなら .qmd 側。',
    'no year (shows as [n.d.])': '年がない（[n.d.] と出る）',
    'no author': '著者がない',
    'organization name split into surname and given name': '団体名が姓名に割れている',
    'no page range or DOI': 'ページも DOI もない',
    'no journal title': '掲載誌名がない',
    'no publisher': '出版社がない',
    'key contains characters that break typesetting': 'キーに組版で壊れる文字が入っている',
    'contains Japanese but has no langid': '日本語を含むのに langid がない',
    'set Language to ja in Zotero': 'Zotero の Language を ja に',
    'needed to write {what}': '{what} の書き出しに要る',
    'main.typ must set a CJK font (check it is installed with: octavo doctor)': 'main.typ が CJK フォントを設定していること（octavo doctor で入っているか確認）',
    'Typst slides': 'Typst スライド',
    'Typst poster': 'Typst ポスター',
    'Typst speaker script': 'Typst 台本',
    'Beamer slides': 'Beamer スライド',
    'LaTeX (LuaLaTeX)': 'LaTeX (LuaLaTeX)',
    'Word (.docx)': 'Word (.docx)',
    '({name} lives beside the manuscript)': '（{name} は原稿の隣に置く）',
    'no BibTeX came back (check the Zotero version and settings)': 'BibTeX が返ってこなかった（Zotero の版と設定を確認）',
    'no _session in the value files': '値のファイルに _session がない',
    'no analysis is registered. Write this in octavo.toml:': '分析は登録されていない。octavo.toml に次を書く:',
    'no collection called {name}.': 'コレクション {name} がない。',
    'no config file at {path}': '設定ファイルがない: {path}',
    'no documents registered. Add one with e.g. octavo new paper <name>': '文書が登録されていない。octavo new paper <名前> などで足す',
    'no documents to build. Add a manuscript with octavo new paper|slides|lecture <name>, or write it into documents in octavo.toml': '作る文書がない。octavo new paper|slides|lecture <名前> で原稿を足すか、octavo.toml の documents に書くこと',
    'no fc-list, so this cannot be checked': 'fc-list がないので確認できない',
    'no locale set': 'ロケール未設定',
    'no manuscript at {path}': '原稿がない: {path}',
    'no marks left': '印は残っていない',
    'no output at {dir} (run octavo build --to {target} first)': '出力がない: {dir}（先に octavo build --to {target}）',
    'no placeholders left': '仮の図は残っていない',
    'no quarto, so {units} cannot be run. The numbers in {dir}/ may be stale (octavo doctor says how to install it)': 'Quarto がないので {units} を実行できない。{dir}/ の数値は古いままかもしれない（入れ方は octavo doctor）',
    "no reference document at {path} — using pandoc's default look": '参照用の docx が見つからない: {path} — pandoc の既定の見た目になる',
    'no sign this was built anonymously. Run octavo build --anonymous --to <format> first': '匿名で組んだ跡がない。先に octavo build --anonymous --to <形式> を実行すること',
    'no tracked changes and no comments': '変更履歴もコメントも見つからなかった',
    'no typst, so this cannot be checked': 'typst がないので確認できない',
    'Typst {version}, built into the Rust octavo': 'Typst {version}（Rust 版の octavo に内蔵）',
    'built into the Rust octavo': 'Rust 版の octavo に内蔵',
    'not found (Octavo works without it, more slowly)': '見つからない（なくても動くが、遅くなる）',
    'Typst is needed here (octavo setup installs it)': 'ここには Typst が要る（octavo setup が入れる）',
    '  └ Rust octavo': '  └ Rust 版の octavo',
    'no {cmd}, so it was skipped': '{cmd} がないので飛ばした',
    'no {pattern} in {dir} (run octavo build {doc} --to {target} first)': '{dir} に {pattern} がない（先に octavo build {doc} --to {target}）',
    'none found': '見つからない',
    '{unit} failed: looking for R packages it uses that are not installed…': '{unit} が失敗した。使っているのに入っていない R のパッケージを探している…',
    'this project has no renv yet: octavo env sets it up and installs the R packages the .qmd files use': 'このプロジェクトにはまだ renv がない。octavo env で用意すると、.qmd が使う R のパッケージも入る',
    'could not install the R package {pkg}. Install it into the project yourself, e.g. renv::install("{pkg}") or renv::install("user/repo") for GitHub, then renv::snapshot()': 'R のパッケージ {pkg} を入れられなかった。プロジェクトに自分で入れること（renv::install("{pkg}")、GitHub のものは renv::install("user/repo")）。そのあと renv::snapshot()',
    'If the package is on CRAN, compiling it from source probably failed. On Linux, take the ready-made packages from Posit Package Manager (octavo doctor tells how) or install the build tools: {cmd}': 'CRAN にあるパッケージなら、ソースからのコンパイルに失敗した可能性が高い。Linux では Posit Package Manager のビルド済みを使う（octavo doctor が設定を案内する）か、ビルドに要るツールを入れる: {cmd}',
    'the end of what R printed:': 'R の出力の終わり:',
    'installed the R {n|package|packages} {pkgs} that {unit} uses (recorded in renv.lock), and ran it again': '{unit} が使う R のパッケージ {pkgs} を入れ（renv.lock に記録）、もう一度実行した',
    'installed {pkgs}; running {unit} again…': '{pkgs} を入れた。{unit} をもう一度実行している…',
    'none — the .qmd files are the work (each one\'s output is beside it)': 'なし（.qmd そのものが成果物。出力はそれぞれの隣にある）',
    'no manuscripts to typeset — each .qmd\'s output is beside it': '組む原稿はない。.qmd の出力はそれぞれの隣にある',
    'none of the numbers the text prints have changed': '本文に出る数字は変わっていない',
    'not found': '見つからない',
    'not found (only needed if the .qmd is R)': '見つからない（.qmd を R で書くときだけ要る）',
    'not found (only needed to run a .qmd)': '見つからない（.qmd を実行するときだけ要る）',
    'not found (see octavo doctor)': '見つからない（octavo doctor 参照）',
    'not found: {unit}': '見つからない: {unit}',
    'not needed with CSL. Only if you go back to biblatex: sudo apt install biber': 'CSL 運用では要らない。biblatex に戻すときだけ sudo apt install biber',
    'not recorded': '記録にない',
    'note': '注意',
    'nothing fatal ({n} to look at)': '致命的な問題はない（注意 {n} 件）',
    'nothing recorded ({n} {n|file|files} under data/)': '記録がない（data/ に {n} 件）',
    'nothing to compare with. Run octavo analysis run once and the values from just before are kept as the reference': '比べる相手がない。octavo analysis run を1度実行すると、その直前の値が控えとして残る',
    'nothing to connect to': '接続先がない',
    'nothing wrong': '問題なし',
    'check everything before submitting': '投稿前にまとめて検査する',
    'output formats: {list} / all / print. Several, comma-separated': '出力形式: {list} / all / print。コンマ区切りで複数',
    'overwrite files that are already there': '既存のファイルも上書きする',
    'p value': 'p 値',
    'packed {n} {n|file|files} into {path} ({size} bytes)': '{n} ファイルを {path} にまとめた（{size} bytes）',
    'pandoc': 'pandoc',
    'pandoc 2.11+ (CSL citations)': 'pandoc 2.11+（CSL 引用）',
    'pandoc 3.1+ (Typst output)': 'pandoc 3.1+（Typst 出力）',
    'pandoc failed:': 'pandoc が失敗した:',
    'pandoc not found.': 'pandoc が見つからない。',
    'pandoc {need} or newer is required (this is {got})': 'pandoc {need} 以上が要る（いま {got}）',
    "pandoc's built-in chicago-author-date is used (no .csl file)": 'pandoc 内蔵の chicago-author-date を使う（.csl ファイルはなし）',
    "pandoc's default (chicago-author-date)": 'pandoc 既定 (chicago-author-date)',
    'paragraph {n}': '段落 {n}',
    'percentage': 'パーセント',
    'placeholder values': '仮の値',
    'print every detail': '内訳を全部出す',
    'print one line of machine-readable JSON (for the VS Code extension and friends)': 'JSON 形式で1行出す（VS Code 拡張などが読み取る）',
    'print the results as machine-readable JSON (including where the PDF landed)': '結果を JSON 形式で出す（できた PDF の場所を含む）',
    'write them in the front matter (outputs: [pdf, slides]) or after --to':
        '原稿の冒頭（outputs: [pdf, slides]）か --to の後ろに書く',
    'put data/raw in the --replication package too (check it may be shared)': '--replication に data/raw も入れる（再配布可か確かめて）',
    'ran {unit} ({secs}s)': '実行した: {unit}（{secs} 秒）',
    'raw data': '原データ',
    "read a coauthor's tracked changes out of a .docx": '共著者が返してきた .docx の変更履歴を見る',
    'rebuild whenever a manuscript is saved': '原稿を保存するたびに作り直す',
    'record / check the data fingerprints': 'データのハッシュ値を記録する／確かめる',
    'recorded but gone': '記録にあるがない',
    'rename one of the manuscripts (or its folder)': 'どちらかの原稿（か、そのフォルダ）の名前を変えること',
    'repackage it for a submission system': '投稿システムに上げる形にまとめ直す',
    'repackage it for submission': '投稿用にまとめ直す',
    'replace them with your own content, comment mark and all': '自分の内容に置き換えて、印のコメントごと消す',
    'results go in: {path}': '結果の置き場: {path}',
    'values_dir is outside the repository, so it cannot be compared with git': 'values_dir がリポジトリの外にあるので git と比べられない',
    'run it again even if it is not stale': '古くなくても再実行する',
    'run the .qmd again even if it is not stale': '古くなくても .qmd を再実行する',
    'run the analysis (.qmd)': '分析（.qmd）を実行する',
    'run the analysis with octavo analysis run — as it is, the numbers that get typeset are fake': 'octavo analysis run で分析を実行する（いまのままでは仮の数字が組まれる）',
    'run the analysis with octavo analysis run, and check the spelling of the names': 'octavo analysis run で分析を実行する。名前の綴りも確かめる',
    'run the stale .qmd through quarto': '古い .qmd を Quarto で実行する',
    'running the analysis once records it (for the replication package)': '分析を1度実行すると記録される（再現用パッケージ用）',
    'sample size': '標本サイズ',
    'see whether the tools are there': '環境が足りているか見る',
    'self-citations': '自己引用',
    'show the heading structure': '原稿の見出し構成を見る',
    'skipped: needs pandoc {ver} or newer': '飛ばす: pandoc {ver} 以上が要る',
    'something changed, rebuilding': '変わったので作り直す',
    'something is missing, clashing, or not anonymised. Fix what is above before submitting': '欠落・衝突・匿名化の漏れがある。上を見て直してから投稿する',
    'stale': '古い',
    'status=see whether it is up to date (default) / run=run it / '
    'mark-fresh=record the named .qmd as up to date without running it / '
    'prose=if only the prose of the named .qmd changed, update its HTML without running the code / '
    'missing=list the R packages the named .qmd use but are not installed / '
    'install=install them':
        'status=最新かどうか見る（既定） / run=実行する / mark-fresh=名指しした .qmd を、実行せずに最新と記録する / '
        'prose=名指しした .qmd の地の文だけが変わっていれば、コードを実行せずに HTML を更新する / '
        'missing=名指しした .qmd が使っているのに入っていない R のパッケージを挙げる / install=それを入れる',
    'name the .qmd: octavo analysis {action} <qmd>': '.qmd を名指しする: octavo analysis {action} <qmd>',
    'could not check (is R installed?)': '調べられなかった（R は入っている？）',
    'not installed: {pkgs}': '入っていない: {pkgs}',
    'every R package it uses is installed': '使っている R のパッケージはすべて入っている',
    'this project has no renv yet: run octavo env first (it installs what the .qmd use)':
        'このプロジェクトにはまだ renv がない。先に octavo env を実行する（.qmd が使うものも入る）',
    'installed {pkgs} (recorded in renv.lock)': '{pkgs} を入れた（renv.lock に記録した）',
    'name the .qmd to record as up to date: octavo analysis mark-fresh <qmd>':
        '最新と記録する .qmd を名指しする: octavo analysis mark-fresh <qmd>',
    'recorded as up to date (not run): {unit}': '最新と記録した（実行はしていない）: {unit}',
    'stopped': '止めた',
    'style IDs are listed at https://www.zotero.org/styles': 'スタイル ID は https://www.zotero.org/styles で確認できる',
    'substituted {n}': '{n} 個を差し込んだ',
    'sudo apt install fontconfig': 'sudo apt install fontconfig',
    'sudo apt install fonts-noto-cjk (then fc-cache -f). For a font kept elsewhere, point TYPST_FONT_PATHS at its folder': 'sudo apt install fonts-noto-cjk（入れた後 fc-cache -f）。別の場所のフォントなら TYPST_FONT_PATHS でそのフォルダを指す',
    'sudo apt install fonts-noto-cjk fonts-noto-cjk-extra': 'sudo apt install fonts-noto-cjk fonts-noto-cjk-extra',
    'sudo apt install latexmk': 'sudo apt install latexmk',
    'sudo apt install pandoc (if it is old, take the .deb from GitHub)': 'sudo apt install pandoc（古ければ GitHub の .deb を入れる）',
    'sudo apt install texlive-lang-japanese': 'sudo apt install texlive-lang-japanese',
    'sudo apt install texlive-latex-extra (or set beamer_theme to default if you do not use it)': 'sudo apt install texlive-latex-extra（使わないなら beamer_theme を default に）',
    'sudo apt install texlive-latex-recommended': 'sudo apt install texlive-latex-recommended',
    'sudo apt install texlive-luatex texlive-lang-japanese': 'sudo apt install texlive-luatex texlive-lang-japanese',
    'table files': '表のファイル',
    'take a newer .deb from https://github.com/jgm/pandoc/releases': 'https://github.com/jgm/pandoc/releases から新しい .deb を入れる',
    'talk to Zotero': 'Zotero との受け渡し',
    'template leftovers': 'ひな型の残り',
    'that name will not do: {name} (no spaces, no / or \\, and it cannot start with a dot)': 'この名前は使えない: {name}（空白・/・\\ を含まず、. で始まらない名前にする）',
    'the .docx that came back': '戻ってきた .docx',
    'the A4 handout, through to PDF': 'A4 プリントを PDF まで',
    'the CJK font in slides_font must be installed (check with: octavo doctor)': 'slides_font の日本語フォントが入っていること（octavo doctor で確認）',
    'the CSL style {id} is not in the local cache.': 'CSL スタイル {id} がローカルにない。',
    'the Zotero local API is unavailable ({why}).': 'Zotero のローカル API が使えない（{why}）。',
    'the analysis failed. Building around stale numbers would contradict the text, so this stops here.': '分析が失敗した。数値が古いまま変換すると本文と食い違うので止める。',
    'the analysis has never run: {files} {n|is|are} the starter values octavo wrote': '分析を1度も実行していない: {files} は octavo が置いた仮の値',
    'the bibliography is unreadable or empty: {path}': '書誌が読めない、または空: {path}',
    'the cache is empty. Fetch one with e.g. octavo csl get apa': 'キャッシュは空。octavo csl get apa などで取得できる',
    'the document name (it becomes the file or folder name)': '文書の名前（ファイル名・フォルダ名になる）',
    "the journal's style (CSL)": '雑誌の書式（CSL スタイル）',
    'the slides, one PDF per session': 'スライドを回ごとに PDF まで',
    'the slides, through to PDF': 'スライドを PDF まで',
    'the style to try': '試す書式',
    'available: {names}': 'ある: {names}',
    'there was no data/HASHES.json, so it was written': 'data/HASHES.json がなかったので作った',
    'these are real values': '本物の値が入っている',
    'no values yet (the analysis writes them)': 'まだ値がない（分析が書く）',
    'this is the main.* arrangement, so --compile does not typeset it ({next})': 'main.* 方式なので --compile では組まない（{next}）',
    'main.tex does not define the CSLReferences environment the bibliography uses — octavo template copy paper/csl-preamble.tex has the definition': 'main.tex に、書誌が使う CSLReferences 環境の定義がない — 定義は octavo template copy paper/csl-preamble.tex にある',
    'to mark a version, tag it: git tag v1-submitted': '版に目印を付けるには git tag を使う: git tag v1-submitted',
    'to place it by hand: {path}': '手で置く場合: {path}',
    'total (without duplicates): {n}': '合計（重複を除く）: {n} 件',
    'treat warnings as failures too (for CI)': '注意も失敗として扱う（CI 向け）',
    'two documents share the name {name}': '文書の名前がぶつかっている: {name}',
    'two files share the name {name} ({a} and {b}) — rename one': '同じ名前のファイルが2つある: {name}（{a} と {b}）— 片方を改名すること',
    'typeset it as well (latexmk / typst compile)': '組版まで実行する（latexmk / typst compile）',
    'typeset main.typ through to PDF': 'main.typ を組んで PDF まで',
    'typst': 'typst',
    'unknown formats in figure_ext: {names}': 'figure_ext に不明な形式: {names}',
    'unknown formats in out_dirs: {names}': 'out_dirs に不明な形式: {names}',
    'unknown kind: {kind} (one of {allowed})': '不明な種類: {kind}（{allowed}）',
    'unresolved {ref} — not reachable from the output ({dir}/)': '{ref} が見つからない — 出力（{dir}/）から辿れない',
    'upgrade Typst (octavo setup installs the version this was tested on)': 'Typst を更新する（octavo setup が、動作確認済みの版を入れる）',
    'upgrade to pandoc 2.11 or newer (CSL citations need it)': 'pandoc 2.11 以上に更新する（CSL 引用に必要）',
    'upgrade to pandoc 3.1 or newer': 'pandoc 3.1 以上に更新する',
    'using the styles from {file}': '{file} のスタイルを使う',
    'value files': '値のファイル',
    'value files with no matching .qmd:': '対応する .qmd がない値のファイル:',
    'values nothing uses:': '使っていない値:',
    'warning: unknown keys in the config (ignored): {keys}': '警告: 設定に不明なキーがある（無視する）: {keys}',
    'watch the manuscripts and rebuild': '原稿の変更を監視して作り直す',
    'watching: {files}': '監視中: {files}',
    'what came back is not a CSL (check the ID)': '取得したものが CSL ではない（ID の綴りを確認）',
    'what changed since the analysis last ran; pass a git tag or commit to compare with that version': '前に分析を実行したときからの変化。git のタグやコミットを渡すとその版と比べる',
    'what moved since last time (or a git version)': '前回（か git の版）からの数値の変化',
    'where to write it (default: bib_file from the config)': '出力先（既定: config の bib_file）',
    'where to write it (default: submission-<name>.zip)': '出力先（既定: submission-<名前>.zip）',
    'which paper to pack (you can leave this out if there is only one)': 'まとめる論文の名前（論文が1本だけなら省略できる）',
    'within the limits': '規定の範囲に収まっている',
    "without Word's Track Changes on, edits leave no trace": 'Word の「変更履歴の記録」が入っていないと、直した跡は残らない',
    'words (without/with tables): {excl} / {incl}   characters (without spaces): {chars}': '語数（表除く/含む）: {excl} / {incl}\u3000文字数（空白等除く）: {chars}',
    'working in: {path}': '作業場所: {path}',
    'write  csl = "{id}"  in octavo.toml': 'octavo.toml に  csl = "{id}"  と書く',
    'write a Word reference .docx': 'Word のスタイル定義用 .docx を作る',
    'write a project skeleton': 'プロジェクトのひな型を作る',
    'write a project skeleton (add manuscripts with octavo new)': 'プロジェクトのひな型を作る（原稿は octavo new で足す）',
    'wrote {n} {n|entry|entries} to {path} (from {source})': '{n} 件を {path} に書いた（{source}）',
    '{files} {n|is|are} still the starter values octavo wrote.': '{files} は octavo が置いた仮の値のまま。',
    '{file} has no `#` headings, so the slides cannot be split by session': '{file} に `#` 見出しがないのでスライドを回ごとに分けられない',
    '{file} has no session {part} (the `#` heading is gone, or its {#id} changed)': '{file} に「{part}」の回がない（`#` 見出しが消えたか、{#id} が変わった）',
    '{file} is not a dictionary (ignored)': '{file} の中身が辞書でない（無視する）',
    '{file} is still the starter values octavo wrote. The numbers in the text are fake (octavo analysis run makes them real)': '{file} は octavo が置いた仮の値のまま。本文の数字は仮のもの（octavo analysis run で本物にする）',
    '{file} switches on {guard}, so it does not reach the typeset output. But **{needle} is still in the source file** — delete it if the journal wants the .tex itself': '{file} は {guard} で切り替えているので組版には出ない。ただし**原稿ファイルの中には「{needle}」が残る** — .tex ごと出す雑誌なら消すこと',
    '{id} is a dependent style -> fetching its parent {parent}': '{id} は従属スタイル -> 親の {parent} を取得する',
    '{key} must be a list (got {got})': '{key} はリストで書く（いま {got}）',
    '{key} must be {allowed} (got {got})': '{key} は {allowed}（いま {got}）',
    '{label} {n}:': '{label} {n} 件:',
    '{label}: {got}{unit} (limit {limit}{unit}, over by {excess}{unit})': '{label}: {got}{unit}（上限 {limit}{unit}、超過 {excess}{unit}）',
    '{lines} {lines|line|lines} of text / {files} table {files|file|files} — {hint}': '本文 {lines} 行 / 表 {files} ファイル — {hint}',
    '{name} is in both {first} and {second} ({second} wins)': '{name} が {first} と {second} の両方にある（{second} を採る）',
    '{name} is not in {dir}/ (left as it is)': '{name} が {dir}/ にない（そのまま残した）',
    '{needle} is still in {file} (guard it with {guard}, or delete it by hand)': '{file} に「{needle}」が残っている（{guard} で囲むか、手で消すこと）',
    '{n} {n|is|are} in the .bib but never cited ({n|it does|they do} not reach the output)': '.bib にあって引いていないもの {n} 件（残っていても組版には出ない）',
    '{n} {n|is|are} over the limit': '{n} 件が規定を超えている',
    '{n} {n|is|are} stale. Run {n|it|them} with octavo analysis run (octavo build runs {n|it|them} too)': '{n} 本が古い。octavo analysis run で実行する（octavo build でも自動で実行される）',
    '{n} {n|is still a placeholder|are still the placeholders} octavo wrote': '{n} 件が、octavo が置いた仮の図のまま',
    '{n} cached': '{n} 件キャッシュ済み',
    '{n} {n|candidate|candidates}': '候補 {n} 件',
    '{n} {n|change|changes} in {paras} {paras|paragraph|paragraphs}': '{n} 件（{paras} 段落）',
    '{n} {n|citation|citations}': '引用 {n} 件',
    '{n} {n|differs|differ} from the record': '記録と違う {n} 件',
    '{n} {n|difference|differences}:': '食い違い {n} 件:',
    '{n} {n|entry|entries}': '{n} 件',
    '{n} failed': '失敗 {n} 件',
    '{n} {n|family|families}': '{n} 系統',
    '{n} fatal. Typesetting this would be wrong': '致命的 {n} 件。このままでは組んでも間違う',
    '{n} found': '{n} 件',
    '{n} {n|frame|frames}': 'frame {n} 枚',
    '{n} {n|frame looks|frames look} likely to overflow (over {limit} lines) — split {n|it|them}, or use a smaller font': '内容が多くて収まりきらなそうな frame が {n} 枚（{limit} 行超）— 分割するか、小さめのフォントにする',
    '{n} octavo:example {n|mark|marks}': 'octavo:example の印が {n} 箇所',
    '{n} {n|key is|keys are} not in the .bib': '.bib にないキー {n} 件',
    '{n} {n|key is|keys are} not in the .bib — {n|it typesets|they typeset} as ??': '.bib にないキー {n} 件 — 組版で ?? になる',
    '{n} {n|looks like a hand-typed number|look like hand-typed numbers} (if {n|it is a result, move it|they are results, move them} to ov_value() in the .qmd)': '手入力された数値らしきもの {n} 件（分析結果なら .qmd の ov_value() に移す）',
    '{n} missing': '不足 {n} 件',
    '{n} missing — typesetting will fail as it is': '{n} 件足りない — このまま組版すると失敗する',
    '{n} {n|pair looks|pairs look} like the same reference twice': '同じ文献が二重に入っていそう {n} 組',
    '{n} {n|place is|places are} still the template (replace {n|it|them} with your own content and delete the octavo:example {n|mark|marks})': 'ひな型のままの箇所 {n} 件（自分の内容に置き換えて octavo:example の印ごと消す）',
    '{n} possible {n|self-citation|self-citations}: {keys} (whether to mask {n|it|them} depends on the journal)': '自己引用の候補 {n} 件: {keys}（伏せるかどうかは雑誌の規定で判断すること）',
    '{n} {n|reference points|references point} nowhere — typesetting will fail as it is': '指し先を解決できない参照 {n} 件 — このまま組版すると落ちる',
    '{n} {n|slide|slides} (title and section slides not counted)': '{n} 枚（タイトルスライドと節の区切りを除く）',
    '{n} to deal with': '要対応 {n} 件',
    '{n} to look at': '要注意 {n} 件',
    '{n} unresolved': '未解決 {n} 件',
    '{n} {n|value|values} changed:': '変わった値 {n} 件:',
    '{n} {n|value|values} in {path} ({files} {files|file|files})': '{path} の値 {n} 個（{files} ファイル）',
    '{n} with no matching .qmd': '対応する .qmd がないもの {n} 件',
    '{n} — fix {n|it|them} in Zotero and export again': '{n} 件 — Zotero 側で直してエクスポートし直す',
    '{n} — listed in bib_accepted as not worth fixing': '{n} 件 — bib_accepted で直さないと決めたもの',
    '{path} has no CONFIG dictionary': '{path} に CONFIG 辞書がない',
    '{stale} of {n} {stale|is|are} stale': '{n} 本中 {stale} 本が古い',
    '{values} {values|value|values} in {files} {files|file|files}': '値 {values} 個 / ファイル {files} 個',
    '{who}: {n}': '{who}: {n} 件',
    '{{…}} in the text': '本文の {{…}}',
    '— fetch one with e.g. octavo csl get apa': '— octavo csl get apa などで取得できる',
    '— set OCTAVO_LANG=ja for Japanese': '— 日本語にするなら OCTAVO_LANG=ja',
    '…and {n} more (--verbose for all of them)': '…ほか {n} 件（--verbose で全部）',
    'installed': '入っている',
    'not installed': '入っていない',
    '      └ renv': '      └ renv',
    '      └ packages': '      └ パッケージ',
    '      └ package source': '      └ パッケージの取得先',
    '      └ system libraries': '      └ システムのライブラリ',
    'not set (Octavo takes ready-made packages from Posit Package Manager)': '未設定（Octavo は Posit Package Manager のビルド済みを使う）',
    'Posit Package Manager (ready-made Linux packages)': 'Posit Package Manager（Linux 用のビルド済み）',
    '{url}: every package is compiled from source here (slow, needs build tools)': '{url}: ここではすべてのパッケージをソースからコンパイルする（遅く、ビルド用のツールも要る）',
    'To take ready-made packages on Linux, put this in ~/.Rprofile (renv turns it into the binaries for your Ubuntu):': 'Linux でビルド済みのパッケージを使うには、~/.Rprofile に次を書く（renv が、お使いの Ubuntu 用のビルド済みに読み替える）:',
    'all load': 'すべて読み込める',
    '{n} {n|package|packages} built for an older R ({versions}) {n|does|do} not load': '古い R（{versions}）向けのパッケージ {n} 個が読み込めない',
    'To rebuild the R packages built for an older R (projects with renv are not affected):': '古い R 向けの R パッケージを入れ直す（renv を使うプロジェクトには影響しない）:',
    ' none ': ' 不足 ',
    'all there: {names}': '揃っている: {names}',
    'fetching the fonts the layouts use ({names}); only this once':
        'レイアウトが使うフォント（{names}）を取得しています（初回だけです）',
    'the fonts {names} could not be fetched ({why}); a fallback font is used, so the pages may break differently':
        'フォント {names} を取得できませんでした（{why}）。代わりのフォントで組むので、頁の区切りが変わることがあります',
    'no answer': '応答なし',
    'missing: {names} (a fallback font is used instead)': 'ない: {names}（代わりのフォントで組む）',
    '  └ default typefaces': '  └ 既定の書体',
    'For the default typefaces:': '既定の書体を入れるなら:',
    'sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter (then fc-cache -f)': 'sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter（入れた後 fc-cache -f）',
    'show or change the common settings': 'よく使う設定を見る・変える',
    'usage: octavo config set KEY VALUE / octavo config unset KEY': '使い方: octavo config set キー 値 / octavo config unset キー',
    '{key} = {value}  ({path})': '{key} = {value}  （{path}）',
    '(default)': '（既定）',
    'Language of the documents': '文書の言語',
    'Citation style (CSL)': '引用の書式（CSL）',
    'Aspect ratio': '縦横比',
    'Accent colour': 'アクセントカラー',
    'Section name in the top-left corner': '左上の節名',
    'Divider slide for each section': '節ごとの区切りスライド',
    'Heading numbers': '見出しの番号',
    'Word limit (text)': '語数の上限（本文）',
    'Character limit (text)': '文字数の上限（本文）',
    'Word limit (abstract)': '語数の上限（要旨）',
    'Character limit (abstract)': '文字数の上限（要旨）',
    'Documents': '原稿全般',
    'Citations': '引用',
    'Writing': '書き方',
    'AI': 'AI',
    'Zotero': 'Zotero',
    'Slides': 'スライド',
    'Submission limits': '投稿規定',
    '{key} cannot be changed from here — edit octavo.toml': '{key} はここからは変えられない。octavo.toml を直すこと',
    '{key} cannot be empty': '{key} は空にできない',
    '{key} takes true or false': '{key} は true か false',
    '{key} takes a whole number': '{key} は正の整数',
    '{key} takes one of {allowed}': '{key} は {allowed} のどれか',
    '{key} spans several lines in octavo.toml — edit it by hand': '{key} は octavo.toml で複数行にまたがっている。手で直すこと',
    'could not find the end of CONFIG in octavo.toml': 'octavo.toml の CONFIG の終わりが見つからない',
    'the result is not a valid config': '書き換えると設定として読めなくなる',

    # ---- octavo template -------------------------------------------------
    'list, copy or compare the templates you can override': '上書きできるテンプレートの一覧・コピー・同梱版との差分',
    'the template, e.g. slides/typst-slides.typ': 'テンプレートの名前（例: slides/typst-slides.typ）',
    'copy it for all your projects (~/.config/octavo/templates)': '自分の全プロジェクト用にコピーする（~/.config/octavo/templates）',
    'which templates are in use, and how to make your own': 'どのテンプレートが使われているか・自分用の作り方',
    'not a template name: {name}': 'テンプレートの名前として読めない: {name}',
    'this project': 'このプロジェクト',
    'yours': '自分用',
    'Looked for in this order (the first one found is used):': 'この順に探し、最初に見つかったものを使う:',
    'Start your own with octavo template copy <name> [--user].': '自分用は octavo template copy <名前> [--user] で作り始める。',
    'which template? (octavo template list shows them)': 'どのテンプレートか（octavo template list で一覧が出る）',
    'no bundled template called {name} (octavo template list shows them)': '{name} という同梱のテンプレートはない（octavo template list で一覧が出る）',
    'not inside a project (no octavo.toml here) — add --user to copy it for all your projects': 'プロジェクトの中ではない（octavo.toml がない）— 全プロジェクト用にコピーするなら --user を付ける',
    '{path} is already there (--force overwrites it)': '{path} はもうある（--force で上書き）',
    'wrote {path} — edit it; it is used instead of the bundled one': '{path} にコピーした。これを直せば、同梱のものの代わりにこちらが使われる',
    '{name} is not overridden — the bundled one is in use': '{name} は上書きされていない（同梱のものを使っている）',
    '{path} is the same as the bundled one': '{path} は同梱のものと同じ',
    'keep luatexja-preset in the Beamer header (templates/slides/beamer-header-ja.tex)': 'Beamer のヘッダーに luatexja-preset を残すこと（templates/slides/beamer-header-ja.tex）',

    # ---- octavo release --------------------------------------------------
    'tag this version and put its PDF on a GitHub Release': 'この版にタグを打ち、PDF を GitHub Release に置く',
    'tag this version, PDF to a GitHub Release': 'この版にタグ、PDF を GitHub Release へ',
    'the document name': '文書の名前',
    'what this version is, e.g. v1-submitted (the tag becomes <document>-<label>)': '何の版か。例: v1-submitted（タグは <文書>-<ラベル> になる）',
    "formats (default: the document's targets)": '形式（既定は文書の targets）',
    'check and build, but tag, push and upload nothing': '確認と組版だけして、タグ・push・アップロードはしない',
    'git is not installed': 'git が入っていない',
    'this project is not a git repository (git init, then commit)': 'このプロジェクトは git のリポジトリではない（git init してコミットする）',
    'no document called {name}': '{name} という文書はない',
    'documents: {names}': 'ある文書: {names}',
    '(none)': '（なし）',
    'to add a manuscript: octavo new paper|slides|lecture <name>': '原稿を足すなら: octavo new paper|slides|lecture <名前>',
    '{tag} cannot be a git tag name': '{tag} は git のタグ名にできない',
    'the tag {tag} already exists': 'タグ {tag} はもうある',
    'there are uncommitted changes — commit them first, so the tag points at what gets typeset:': 'コミットしていない変更がある。先にコミットする（タグが組版したものを指すように）:',
    'the analysis values are still the placeholders octavo wrote — run the analysis first': '分析の値が、octavo が置いた仮の値のまま。先に分析を実行する',
    'the analysis is stale ({files}) — run octavo analysis run, commit assets/values/, then release': '分析が古い（{files}）。octavo analysis run のあと assets/values/ をコミットしてから出す',
    'there is no remote called origin to push the tag to': 'タグを push する先（origin）がない',
    'the GitHub CLI (gh) is not installed: https://cli.github.com/ (then gh auth login)': 'GitHub CLI（gh）が入っていない: https://cli.github.com/（入れたら gh auth login）',
    'gh is not logged in (gh auth login)': 'gh にログインしていない（gh auth login）',
    'not released:': '出さなかった:',
    'not released: the build failed': '出さなかった: 組版に失敗した',
    'not released: nothing was typeset to attach (no PDF or Word file)': '出さなかった: 添付するもの（PDF か Word）が組み上がっていない',
    'tag {tag} on {sha}, with:': 'タグ {tag}（{sha}）に添付するもの:',
    '(dry run — nothing tagged, pushed or uploaded)': '（試しに組んだだけ。タグ・push・アップロードはしていない）',
    'the tag was created locally but not pushed: git push origin {tag}': 'タグは手元に打ったが push できなかった: git push origin {tag}',
    'the tag {tag} is pushed, but the release was not made. Run octavo release again after deleting the tag (git tag -d {tag} && git push origin :refs/tags/{tag}), or attach the files by hand with gh release create': 'タグ {tag} は push したが、Release は作れなかった。タグを消してから octavo release をやり直す（git tag -d {tag} && git push origin :refs/tags/{tag}）か、gh release create で手で添付する',

    # ---- octavo selftest の判定 -------------------------------------------
    'frames are created': 'frame ができている',
    'the layout template is included': '体裁のテンプレートが入っている',
    'the analysis values are filled in': '分析の数値が差し込まれている',
    'the figure is in, with its label': '図がラベルつきで入っている',
    'the figure, table and equation carry their labels': '図・表・式にラベルが付いている',
    'the labelled equation is numbered': 'ラベルのある式に番号が付く',
    'numbers are written in (Word does not number)': '番号が文字で入っている（Word は番号を振らない）',
    'citations are resolved by CSL': '引用が CSL で解決されている',
    'citations are resolved': '引用が解決されている',
    'the Japanese text is there': '日本語が入っている',
    'the bibliography is there': '参考文献リストが出ている',
    'the speaker notes are kept': '発表者ノートが残っている',
    'the speaker notes are dropped': '発表者ノートが落ちている',
    'cross-references are #ref(<label>)': '相互参照が #ref(<label>) になっている',
    'cross-references are \\ref': '相互参照が \\ref になっている',
    '(cannot read it: {error})': '(読めない: {error})',
    # ツールを入れる（octavo setup）・プロジェクトの環境（octavo env）
    '  └ uv (Python)': '  └ uv（Python）',
    'not found (sets up .venv for a Python .qmd)': 'ない（Python の .qmd に使う .venv を作る）',
    'For the analysis ({what}): {cmd}': '分析に使うもの（{what}）: {cmd}',
    'install the tools (Typst, quarto, R, uv, fonts; pandoc only if needed)': 'ツールを入れる（Typst・Quarto・R・uv・フォント。pandoc は要るときだけ）',
    'pandoc too (for Word and LaTeX)': 'pandoc も（Word と LaTeX に要る）',
    'put pandoc, uv, quarto or octavo itself (octavo-kit) in ~/.local/bin, or fetch the fonts ahead (all, or those of one language), without administrator rights': 'pandoc・uv・quarto・octavo 本体（octavo-kit）を ~/.local/bin に入れるか、書体を先に取り寄せる（全部か、言語ごと）。管理者の権限は要らない',
    'this needs the Rust octavo (in the octavo-kit wheel for Linux, macOS and Windows, or the VS Code extension); install {tool} yourself instead': 'これには Rust の octavo（Linux・macOS・Windows 用の octavo-kit の wheel か、VS Code の拡張機能に入っている）が要る。代わりに {tool} を自分で入れること',
    "set up this project's R and Python packages for the analysis (.venv and renv)":
        'このプロジェクトの分析で使う R と Python のパッケージを整える（.venv と renv）',
    'TeX Live too (several GB)': 'TeX Live も入れる（数 GB）',
    'leave out quarto': 'Quarto を入れない',
    'leave out R': 'R を入れない',
    'only show what would be installed': '何を入れるか見るだけ',
    'setup.sh or bash is missing, so this cannot run here': 'setup.sh か bash がないので、ここでは動かせない',
    '.venv is already there': '.venv はもうある',
    'requirements.txt lists nothing yet: add a package there, then run this again': 'requirements.txt にはまだ何も書いていない。パッケージを書いたら、もう一度これを実行する',
    'uv is not installed, so this was skipped. octavo setup installs it': 'uv がないので飛ばした。octavo setup が入れる',
    'R is not installed, so this was skipped. octavo setup installs it': 'R がないので飛ばした。octavo setup が入れる',
    'Something failed (see above). Fix it and run octavo env again.': 'うまくいかなかったものがある（上を見る）。直してから octavo env をもう一度',
    'Neither uv nor R is installed. Run octavo setup first.': 'uv も R もない。先に octavo setup を',
    'Windows: LuaLaTeX finds the system fonts itself': 'Windows: LuaLaTeX はシステムのフォントを自分で探す',
    'On Windows, octavo setup does not install TeX. Install MiKTeX or TeX Live yourself if you need LaTeX / Beamer.': 'Windows では octavo setup は TeX を入れない。LaTeX / Beamer が要るなら MiKTeX か TeX Live を自分で入れる',
    'setup.ps1 is missing, so this cannot run here': 'setup.ps1 がないので、ここでは動かせない',
    'the analysis environment (.venv and renv)': '分析の環境（.venv と renv）',
    'The analysis environment is ready. Commit requirements.txt and renv.lock.': '分析の環境ができた。requirements.txt と renv.lock を commit する',
    # 相互参照（crossref.py）
    'write the label on the figure, table, equation or heading: {example}': '図・表・式・見出しにラベルを付ける: {example}',
    'cross-references': '相互参照',
    '{n} {n|label is|labels are} used twice': '{n} 個のラベルが2回使われている',
    'no such {n|label|labels}: {names} (written as ??)': '存在しないラベル: {names}（?? と書いた）',
    '{n} {n|reference points|references point} at no label': '{n} か所の参照の先にラベルがない',
    'octavo analysis run (ov_figure() / ov_table() in the .qmd rewrite them)': 'octavo analysis run（.qmd の ov_figure() / ov_table() が書き直す）',
    'every labelled figure, table and equation is referred to': 'ラベルを付けた図・表・式はどれも参照されている',
    '{n} {n|figure, table or equation is|figures, tables or equations are} never referred to': '{n} 個の図・表・式がどこからも参照されていない',
    'placeholder figures and tables': '仮の図・表',
    'unused labels': '使われていないラベル',
    'refer to it with @label, or drop the label': '@ラベル で参照するか、ラベルを外す',
    'the label {label} is used twice': 'ラベル {label} が2回使われている',
    'every @fig- / @tbl- / @eq- / @sec- has its label': '@fig- / @tbl- / @eq- / @sec- の参照先はすべてある',
    'typeset the example (fake data — for looking only)': '見本を組む（仮のデータ。眺めるためのもの）',
    'what to start with, comma-separated: analysis, paper, slides, lecture (name one as paper=NAME)': '最初に置くもの（カンマ区切り）: analysis, paper, slides, lecture（名前は paper=名前 のように）',
    'make them examples (alone: an analysis of made-up data and an example paper)': '見本にする（これだけなら、仮のデータの分析と見本の論文1本）',
    '(example entries)': '（見本の書誌）',
    'see the values it wrote': '書いた値を見る',
    'typeset it through to PDF': 'PDF まで組む',
    'add a manuscript, an analysis, a figure or a table': '原稿・分析・図・表を足す',
    'paper=a paper / slides=talk slides / lecture=lecture notes (an A4 handout + a deck per session) / analysis=a .qmd / figure=a figure drawn in Typst (figures/<name>.typ) / table=a table made by hand (tables/<name>.csv)': 'paper=論文 / slides=発表スライド / lecture=講義ノート（A4 プリント + 回ごとのスライド） / analysis=分析（.qmd） / figure=Typst で描く図（figures/<名前>.typ） / table=手で作る表（tables/<名前>.csv）',
    'add an analysis (.qmd)': '分析（.qmd）を足す',
    '({section} section)': '（{section} の節）',
    'start with all four: an analysis, a paper, slides and lecture notes': '4つとも置く（分析・論文・スライド・講義ノート）',
    'run it': '実行する',
    'unknown part: {part} (one of {allowed})': '不明な部品: {part}（{allowed} のどれか）',
    'write an example rather than the bare frame': '骨組みではなく見本を置く',
    'appended': '書き足した',
    'no analysis yet. Add one with: {cmd}': 'まだ分析がない。足すなら: {cmd}',
    'There is no analysis in this project, so there is nothing to set up. Add one with: {cmd}': 'このプロジェクトには分析がないので、用意するものはない。足すなら: {cmd}',
    '{key} spans several lines in the manuscript — edit it by hand': '{key} は原稿の中で複数行にまたがっている。手で直す',
    'from the manuscript: {settings}': '原稿の冒頭から: {settings}',
    '{wrote} is not a setting and is ignored — did you mean {key}?':
        '{wrote} という設定は無いので効かない — {key} のことか',
    '{key} cannot be set per document for this kind of manuscript': '{key} はこの種類の原稿では文書ごとに変えられない',
    "this document's own settings (written at the top of its manuscript)": 'その文書だけの設定（原稿の冒頭に書く）',
    '[settings]': '[設定]',
    '{key} takes one or more of {allowed}': '{key} には {allowed} から1つ以上を書く',
    '{file}: {key} has unknown outputs: {bad}': '{file}: {key} に不明な出力がある: {bad}',
    '{file}: both outputs and targets are written; outputs is used':
        '{file}: outputs と targets の両方が書いてある。outputs を使う',
    '{file}: {key} must be true or false (got {got})': '{file}: {key} は true か false（いまは {got}）',
    'What to make': '作るもの',
    'Made of sessions (one deck each)': '回でできている（回ごとのスライド）',
    '{key} is set per document — use --doc NAME': '{key} は文書ごとに変える。--doc 名前 を付ける',
    '{file}: {key} must be a whole number (got {got})': '{file}: {key} は整数（いまは {got}）',
    'Typst is not installed, so {n|this figure was|these # figures were} not drawn: {files}': 'Typst が入っていないので、図を組まなかった: {files}',
    'could not draw {file}': '{file} を組めなかった',
    'drew {file} -> .pdf, .png': '{file} を組んだ -> .pdf, .png',
    'Figures drawn in Typst': 'Typst で描いた図',
    'a figure could not be drawn, so this stops here (the PDF would show the old one). Fix the .typ above, then build again.': '図を組めなかったので、ここで止める（このまま組むと古い図が載る）。上の .typ を直してから、もう一度 build する。',
    '{path} is already there (a figure from the analysis?) — drawing {name}.typ would overwrite it. Pick another name': '{path} がもうある（分析が書いた図？）。{name}.typ を組むと上書きしてしまうので、別の名前にする',
    'draws it into {files}': '{files} に組まれる',
    'these figures have not been drawn since their .typ changed ({files}) — run octavo build, commit assets/figures/, then release': '.typ を直したあと組まれていない図がある（{files}）。octavo build を実行し、assets/figures/ をコミットしてからリリースする',
    'these tables have not been made since their .csv changed ({files}) — run octavo build, commit assets/tables/, then release': '.csv を直したあと作られていない表がある（{files}）。octavo build を実行し、assets/tables/ をコミットしてからリリースする',
    '{path} is missing (octavo analysis run, or write {csv} and octavo build)': '{path} がない（octavo analysis run か、{csv} を書いて octavo build）',
    'every table the text uses is there': '本文が使う表はすべてある',
    'octavo analysis run (or octavo build, for a table made by hand)': 'octavo analysis run（手で作る表は octavo build）',
    'tables made by hand': '手で作った表',
    'Tables made by hand': '手で作った表',
    '{n} also made by the analysis': '{n} 個は分析も同じ名前で作っている',
    '{n} not made since {n|its .csv|their .csv} changed': '.csv を直したあと作られていないものが {n} 個',
    'rename the .csv or the ov_table() name': '.csv か ov_table() の名前を変える',
    'octavo build makes them': 'octavo build で作られる',
    'could not read {file}: {why}': '{file} を読めない: {why}',
    'the table is empty': '表が空',
    '{file} is neither UTF-8 nor Shift_JIS — save it as UTF-8 CSV': '{file} は UTF-8 でも Shift_JIS でもない。CSV UTF-8 で保存し直す',
    '(read as Shift_JIS)': '（Shift_JIS として読んだ）',
    'made {file} -> .typ, .tex, .md': '{file} -> .typ, .tex, .md を作った',
    '{file} and the analysis both make the table {name} — rename one of them': '{file} と分析が同じ名前の表 {name} を作っている。どちらかの名前を変える',
    'a table could not be made, so this stops here (the PDF would show the old one). Fix the .csv above, then build again.': '表を作れなかったので、ここで止める（組むと古い表のままになる）。上の .csv を直してから、もう一度組む。',
    '{path} is already there (a table from the analysis?) — making {name}.csv would overwrite it. Pick another name': '{path} がもうある（分析が書いた表？）。{name}.csv を作ると上書きしてしまうので、別の名前にする',
    'fill it in (in VS Code, the Edit as a Table button; Excel works too)': '中身を書く（VS Code では「表として編集」ボタン。Excel でもよい）',
    'the caption line in the manuscript places it': '原稿のこの表題の行が、表を置く',
    'makes {files}': '{files} が作られる',
    'in a paper (from slides or lecture notes: ../{folder}/)': '論文の原稿に書く（スライド・講義ノートからは ../{folder}/）',
    'figures drawn in Typst': 'Typst で描いた図',
    '{n} not drawn since {n|its .typ|their .typ} changed': '{n} 個が、.typ を直したあと組まれていない',
    '{n|the one is|all # are} up to date': 'すべて最新',
    'octavo build draws them': 'octavo build で組まれる',
    '[pages]': '[ページ]',
    '[handout]': '[配布資料]',
    'typst is needed to cut the handout (octavo setup installs it)': '講義ノートを切り分けるには typst が要る（octavo setup で入る）',
    "a table of citation keys, each 'first' or 'style'": "引用キーの表（それぞれ 'first' か 'style'）",
    'a whole number, 0 or more': '0 以上の整数',
    'cut these printed page numbers instead (12-19,21)': '回の代わりに、このページ番号（印字の番号）で切る（12-19,21）',
    'typst failed:': 'typst が失敗した:',
    'the lecture notes (document name)': '講義ノート（文書名）',
    'cut the lecture handout into one PDF per session': '講義ノートを回ごとの PDF に切り分ける',
    '{file} has no page marks (was it written by octavo build --to typst from a lecture handout?)': '{file} にページの目印がない（講義ノートを octavo build --to typst で組んだものか）',
    "a size in points like '11pt'": "'11pt' のようなポイントの大きさ",
    'only these sessions (their ids, comma-separated; several make one PDF)': 'この回だけ（区切りの id をカンマ区切りで。複数なら1つの PDF にまとめる）',
    'handouts per session': '回ごとの配布資料',
    'print the result as machine-readable JSON': '結果を機械で読める JSON で出す',
    '{name} is not lecture notes (profile handout); only a lecture handout can be cut into sessions': '{name} は講義ノート（profile handout）ではない。回ごとに切り分けられるのは講義ノートだけ',
    '--pages takes page numbers like 12-19 or 3,5 (got {got})': '--pages には 12-19 や 3,5 のようにページ番号を書く（{got} だった）',
    '{key}: pages {pages} -> {file}': '{key}: {pages} ページ -> {file}',
    'no session {names} in {file} (sessions: {known})': '{file} に回 {names} がない（ある回: {known}）',
    '{file} has no session markers (::: {.session #id}), so there is nothing to cut. --pages 12-19 cuts by page number': '{file} に回の区切り（::: {.session #id}）がないので、切り分けられない。--pages 12-19 ならページ番号で切れる',
    'nothing to restate for {names} (no block with that label)': '{names} は再掲できない（そのラベルのブロックがない）',
    'put the cover and the contents in front': '表紙と目次を前に付ける',
    'a different width from the rest of this file': 'この原稿のほかの箇所と字下げの幅が違う',
    'Date format': '日付の書式',
    'Font size': '文字の大きさ',
    '{n} nested list {n|item is|items are} out of line (line a nested item up with its parent\'s text: 2 spaces under "- ", 3 under "1. ")': '入れ子の箇条書きで字下げが揃っていないものが {n} 個ある（子の項目は親の本文の桁に揃える: 「- 」の下なら 2 字、「1. 」の下なら 3 字）',
    'PDF (built-in layout)': 'PDF（組み込みの体裁）',
    'Table of contents': '目次',
    'Body font': '本文の書体',
    'Number of the first section': '最初の節の番号',
    'New page at': '改ページする位置',
    'too shallow to nest (it becomes a separate list)': '字下げが足りず入れ子にならない（別の箇条書きになる）',
    'a full-width space in the indent (not read as a list item; use half-width spaces)':
        '字下げに全角の空白がある（箇条書きにならない。半角の空白にする）',
    'Japanese and English works in their own forms': '日本語と英語の文献を別の形で組む',
    'Form of Japanese works': '日本語の文献の形',
    'unknown engine: {engine} (one of {allowed})': '不明なエンジン: {engine}（{allowed} のどれか）',
    '(for Python analyses)': '（Python の分析用）',
    'uv is not installed. Run octavo setup first.': 'uv がない。先に octavo setup を',
    'analysis: the language of the .qmd — r (default) or python (brings octavo_helper.py and what Quarto needs to run Python)': 'analysis: .qmd の言語。r（既定）か python（octavo_helper.py と、Quarto が Python を動かすのに要るものを置く）',
    'the analysis part: the language of the .qmd — r (default) or python (brings octavo_helper.py and what Quarto needs to run Python)': '分析の部分: .qmd の言語。r（既定）か python（octavo_helper.py と、Quarto が Python を動かすのに要るものを置く）',
    'analysis: set up the analysis environment (octavo env) right after': 'analysis: 作ったあと、そのまま分析の環境（octavo env）を整える',
    'with an analysis: set up its environment (octavo env) right after': '分析を作るとき: そのまま環境（octavo env）を整える',
    'The analysis environment is ready. Commit requirements.txt.': '分析の環境が整った。requirements.txt をコミットしておく。',
    'AGENTS.md is already there, so there is nothing to move.': 'AGENTS.md はもうあるので、移すものはない。',
    'There is no CLAUDE.md, so there is nothing to move.': 'CLAUDE.md がないので、移すものはない。',
    'CLAUDE.md already only points at AGENTS.md.': 'CLAUDE.md はもう AGENTS.md を指すだけになっている。',
    'Moved the rules from CLAUDE.md to AGENTS.md; CLAUDE.md now points at it.': 'CLAUDE.md の約束を AGENTS.md に移した。CLAUDE.md は AGENTS.md を読むだけの1行にした。',
    'dry run': '実行はしていない',
    'bring an older project up to date: its CLAUDE.md rules into AGENTS.md, or with --docs its manuscripts into docs/':
        '前からのプロジェクトを今の形にする: CLAUDE.md の約束を AGENTS.md へ、--docs なら原稿を docs/ へ',
    'move the manuscripts from papers/, slides/ and lectures/ into docs/<name>/<name>.md':
        'papers/・slides/・lectures/ の原稿を docs/<名前>/<名前>.md へ移す',
    '{name}: the text before the first heading used to be left out of a paper; it will now be typeset (delete it if it was a note)':
        '{name}: 最初の見出しより前の文は、論文では組まれていなかった。これからは組まれる（メモなら消す）',
    'cites: list the references you cite': 'cites: 引いている文献を並べる',
    'just one of the checks: values ({{…}} against the analysis), cites (citation keys against the .bib) or lint (results typed into the text)':
        '検査を1つだけ: values（{{…}} と分析の値）、cites（引用キーと .bib）、lint（本文に手入力された結果）',
    'values: what changed since the analysis last ran, or since a git version':
        'values: 分析を最後に実行してから、または git の版から、何が変わったか',
    'also cut lecture notes into one PDF per session (build/handouts/; what octavo extract does)':
        '講義ノートを回ごとの PDF にも切り出す（build/handouts/。octavo extract と同じ）',
    'wrote {path} — open it in Word and set up the styles (Heading 1, Body Text, Table Caption and so on); Word output uses it from now on':
        '{path} を書いた。Word で開いてスタイル（見出し 1・本文・表のキャプションなど）を整える。以後の Word の出力はこれを使う',
    'values / cites: also list what the text does not use': 'values / cites: 本文が使っていないものも並べる',
    "columns x rows, like '2x3'": "列×行（'2x3' のように）",
    'the cell {name} has no room left in the {cols}×{rows} grid — make the grid bigger (poster_grid) or join fewer cells':
        'マス「{name}」が {cols}×{rows} の格子に入りきらない。格子を大きくする（poster_grid）か、結合を減らす',
    "'a0'/'a1'/'a2'/'b0'/'b1' or a size like '1189x841mm'": "'a0'/'a1'/'a2'/'b0'/'b1' か、'1189x841mm' のような寸法",
    'the CJK font in poster_font must be installed (check with: octavo doctor)':
        'poster_font の日本語フォントが入っていること（octavo doctor で確認）',
    'the cell {name} overflows by about {mm} mm — shorten it, make the cell bigger (span=, rows=, poster_rows) or the text smaller':
        'マス「{name}」が {mm} mm ほどはみ出している。短くするか、マスを大きくする（span=・rows=・poster_rows）か、文字を小さくする',
    'one positive number per row of poster_grid, like [1, 2, 1]': 'poster_grid の行の数だけの正の数（[1, 2, 1] のように）',
    'the cell {name} does not fit at {at} in the {cols}×{rows} grid (it is outside the grid or on top of another cell)':
        'マス「{name}」を {cols}×{rows} の格子の {at} に置けない（格子の外か、ほかのマスと重なる）',
    '{n} {n|cell|cells} in a {cols}×{rows} grid': '{cols}×{rows} の格子に {n} マス',
    'the poster, through to PDF': 'ポスターを PDF まで',
    'Paper size': '判型',
    'Orientation': '向き',
    'Grid (columns x rows)': 'マスの格子（列×行）',
    'Poster': 'ポスター',
    'only the parts marked .{mark} ({key}: marked)': '.{mark} の印の所だけ（{key}: marked）',
    'session {key} has nothing marked .{mark}, so it gets no slides': '回「{key}」には .{mark} の印がないので、スライドを作らない',
    '[select]': '[抜き出し]',
    'What goes on the slides': 'スライドに出すもの',
    'What goes on the poster': 'ポスターに出すもの',
    'front matter: {lines}': '冒頭に書く: {lines}',
    'where manuscripts live': '原稿の置き場所',
    '{n} {n|manuscript is|manuscripts are} in the older places ({files}); octavo migrate --docs moves them into docs/<name>/':
        '{n} 本が前からの置き場所にある（{files}）。octavo migrate --docs で docs/<名前>/ に移せる',
    '{name}: docs/{name}/ is already there, so it was left alone': '{name}: docs/{name}/ がもうあるので、そのままにした',
    'nothing to move: every manuscript is already in docs/': '移すものはない（原稿はすべて docs/ にある）',
    'add this to documents in octavo.toml so docs/ is read:':
        'docs/ を読むように、octavo.toml の documents にこれを足す:',
    'moved {n} {n|manuscript|manuscripts} into docs/. The document names are the same, so builds, tags and the preview carry on as before':
        '原稿 {n} 本を docs/ に移した。文書の名前は同じなので、組版・タグ・プレビューは今までどおり',
    'there are uncommitted changes in the manuscripts or the config — commit them first, then run this again':
        '原稿か設定にコミットしていない変更がある。先にコミットしてから、もう一度実行する',
    'next: {commit}, then {migrate} (or {dirty} to move them as they are)':
        '次は {commit} のあと {migrate}（今のまま移すなら {dirty}）',
    "go ahead even with uncommitted changes":
        "コミットしていない変更があっても進める",
    "rewrite the older notation in the manuscripts (::: {.session}, ::: {.slide}, .handout-only) into the current one, checking that every output stays the same":
        "原稿の前からの書き方（::: {.session}、::: {.slide}、.handout-only）を今の書き方に書き換える（出力が変わらないことを確かめる）",
    "replace Octavo's sections of AGENTS.md with the current ones":
        "AGENTS.md の Octavo の節を、今の版に差し替える",
    "to bring its Octavo sections up to date: {cmd}":
        "Octavo の節を今の版にするなら: {cmd}",
    "There is no AGENTS.md (or CLAUDE.md with rules), so there is nothing to update.":
        "AGENTS.md（か約束を書いた CLAUDE.md）がないので、差し替えるものはない。",
    "{file}: every Octavo section is already current":
        "{file}: Octavo の節はどれも今の版",
    "sections to replace: {names}":
        "差し替える節: {names}",
    "anything you wrote inside these sections is replaced too — copy it out first if you want to keep it (text before the first section is kept)":
        "これらの節の中に書き足したところも差し替わる — 残したいなら先に書き写しておく（最初の節より前は残る）",
    "nothing was changed (drop --dry-run to update it)":
        "何も変えていない（差し替えるには --dry-run を外す）",
    "{file} has uncommitted changes — commit them first (so git can show and undo the update), or add --allow-dirty":
        "{file} にコミットしていない変更がある — 先にコミットする（差し替えを git で見て戻せるように）か、--allow-dirty を付ける",
    "the previous version is kept as {file}":
        "前の版は {file} に残した",
    "updated {file}":
        "{file} を差し替えた",
    "git diff shows the change, git checkout undoes it":
        "変更は git diff で見られ、git checkout で戻せる",
    "a session marker with attributes the one-line form cannot hold":
        "1行の書き方では書けない属性のある回の区切り",
    "a slide marker with contents or other attributes":
        "中身かほかの属性のあるスライドの区切り",
    ".handout-only: this document is not in the handout layout, so .handout-only shows in none of its outputs — left as it is":
        ".handout-only: この文書はプリントの体裁ではないので、.handout-only はどの出力にも出ない — そのままにした",
    ".handout-only: this document also makes a poster, where .no-slides shows but .handout-only does not — left as it is":
        ".handout-only: この文書はポスターも作り、そこには .no-slides は出るが .handout-only は出ない — そのままにした",
    "left as it is":
        "そのまま",
    "nothing to rewrite: the manuscripts already use the current notation":
        "書き換えるものはない: 原稿はもう今の書き方",
    "line removed":
        "行を消す",
    "nothing was changed (drop --dry-run to rewrite them)":
        "何も変えていない（書き換えるには --dry-run を外す）",
    "there are uncommitted changes in the manuscripts — commit them first, so the rewrite is a change of its own":
        "原稿にコミットしていない変更がある — 書き換えが1つの変更になるよう、先にコミットする",
    "next: {commit}, then {migrate} (or {dirty} to rewrite them as they are)":
        "次は {commit} のあと {migrate}（今のまま書き換えるなら {dirty}）",
    "pandoc is not found, so the outputs could not be compared before and after":
        "pandoc がないので、書き換えの前と後の出力を比べられなかった",
    "rewrote {name}":
        "{name} を書き換えた",
    "{name}: the outputs changed, so it was put back as it was:":
        "{name}: 出力が変わったので、元に戻した:",
    "rewrote {name} — every output is the same as before ({n} {n|file|files})":
        "{name} を書き換えた — 出力は前とすべて同じ（{n} ファイル）",
    'nothing was changed (drop --dry-run to move them)': '何も変えていない（移すには --dry-run を外す）',
    'say what would change, and change nothing': '何が変わるかだけ言い、何も変えない',
    "installed (for VS Code's R extension)": '入っている（VS Code の R 拡張機能用）',
    "not installed (VS Code's R extension asks for it): {cmd}": '入っていない（VS Code の R 拡張機能が求める）: {cmd}',
    '      └ languageserver': '      └ languageserver',
    "knitr, rmarkdown and languageserver are in your own R library. In VS Code, add that library to the R extension's r.libPaths so renv projects find languageserver too.": 'knitr・rmarkdown・languageserver を自分の R のライブラリに入れた。VS Code では、R 拡張機能の r.libPaths にそのライブラリを足すと、renv のプロジェクトでも languageserver が使われる。',
    'Could not install them (see above).': '入れられなかった（上を参照）。',
    "only install the R packages used outside a project (knitr and rmarkdown for Quarto, languageserver for VS Code's R extension) into your own R library": 'プロジェクトの外で使う R のパッケージ（Quarto 用の knitr・rmarkdown、VS Code の R 拡張機能用の languageserver）だけを自分の R のライブラリに入れる',
    'not installed (Quarto needs them to run an R .qmd outside a project): {cmd}': '入っていない（プロジェクトの外で Quarto が R の .qmd を組むのに要る）: {cmd}',
    '      └ knitr, rmarkdown': '      └ knitr・rmarkdown',
    'How the citations read (CSL {csl}, as typeset)': '引用の組まれ方（CSL {csl}、組み上がりのとおり）',
    'could not show them: {why}': '見せられなかった: {why}',
    'In the text': '本文',
    'Bibliography': '文献一覧',
    'Japanese name without a comma (the given name is read as the family name)': '日本語の名前に読点がない（名が姓として読まれる）',
    'the slides are placed as pictures': 'スライドが絵として置かれている',
    'If renv::status() says "out-of-sync" only for packages the code does not use (MASS or boot, which come with R, or ones you stopped using), that is harmless: nothing is missing.': 'renv::status() が「out-of-sync」と言っても、それがコードで使っていないパッケージ（R に付いてくる MASS や boot、使わなくなったもの）だけなら無害。足りないものはない。',
    '{n} {n|line breaks|lines break} in the middle of a sentence (manuscripts are one sentence per line — octavo fmt joins them)': '文の途中で改行している行が {n} 行ある（原稿は1文1行。octavo fmt でつなげる）',
    '… and {n} more': '… ほか {n} 行',
    'put the manuscripts one sentence to a line': '原稿を1文1行にそろえる',
    'document names (default: every manuscript)': '文書の名前（省略すると、すべての原稿）',
    'rewrite the files (without it, only the changes are shown)': 'ファイルを書き換える（付けなければ、変更を見せるだけ）',
    'only join lines broken mid-sentence; do not break a Japanese line after each 。': '文の途中の改行をつなぐだけにする（和文を「。」ごとに改行しない）',
    'no document {names}': '{names} という文書はない',
    'every manuscript is already one sentence to a line': 'どの原稿もすでに1文1行になっている',
    'nothing was changed (add --apply to rewrite {n} {n|file|files})': '何も変えていない（--apply を付けると {n} 個のファイルを書き換える）',
    '(or add --allow-dirty to rewrite them as they are)': '（このまま書き換えるなら --allow-dirty を付ける）',
    'rewrote {n} {n|file|files} — git diff shows the change, git checkout undoes it': '{n} 個のファイルを書き換えた。git diff で変更が見え、git checkout で戻せる',
    'Heading of the reference list': '参考文献一覧の見出し',
    "the language this document is written in (default: the manuscript's own lang, else the project's); it picks the template, and a different one is written to the manuscript's front matter": '文書を書く言語（省略すると、原稿の冒頭の lang、なければプロジェクトの言語）。ひな型がこれで決まり、プロジェクトと違うときは原稿の冒頭に書く',
    'Appendix after the reference list': '付録を参考文献一覧の後ろに置く',
    'could not find where the appendix starts, so it stays in the same PDF (a templates/typst/crossref.typ of your own may need updating)': '付録の始まりが見つからなかったので、同じ PDF に入れたままにした（自分で用意した templates/typst/crossref.typ は更新が要るかもしれない）',
    'the appendix is a PDF of its own: {path}': '付録は別の PDF にした: {path}',
    'usage: octavo data track data/raw/<file> …': '使い方: octavo data track data/raw/<ファイル> …',
    '{path} is not inside the project': '{path} はプロジェクトの外にある',
    '{path} is not under data/raw or data/derived (only those are ignored)': '{path} は data/raw でも data/derived でもない（除外しているのはそこだけ）',
    'no such file: {path}': 'そのファイルはない: {path}',
    'added to .gitignore:': '.gitignore に足した:',
    '.gitignore already lets these through': '.gitignore はすでにこれらを通している',
    '{path} is still ignored — check .gitignore': '{path} はまだ除外されている。.gitignore を確かめる',
    'status=check against the record (default) / hash=write the record / track=let git take files under data/ (octavo data track data/raw/x.csv) / inputs=the declared inputs (other projects and folders)': 'status=記録と照らす（既定）/ hash=記録を書く / track=data/ の中のファイルを git に入れる（octavo data track data/raw/x.csv）/ inputs=宣言した入力（ほかのプロジェクトやフォルダー）',
    'track: the files to put in git / inputs: one name, to print its folder': 'track: git に入れるファイル / inputs: 名前を1つ（その場所を表示する）',
    'inputs: machine-readable JSON': 'inputs: 機械可読な JSON',
    'inputs:': '入力:',
    'folder': 'フォルダー',
    'Octavo project': 'Octavo のプロジェクト',
    'no such folder (set {env}, or fix inputs in octavo.toml)': 'フォルダーがありません（{env} を設定するか、octavo.toml の inputs を直す）',
    'input {name}: {n} {n|file|files}': '入力 {name}: {n} 件',
    'no inputs are declared. To use data from another project or folder, write this in octavo.toml:': '入力は宣言されていません。ほかのプロジェクトやフォルダーのデータを使うには、octavo.toml にこう書きます:',
    'from {env} (octavo.toml says {declared})': '{env} から（octavo.toml では {declared}）',
    '{n} of the deps {n|matches|match} no file': 'deps のうち {n} 件が、どのファイルにも当たりません',
    '{dep}: matches no file': '{dep}: どのファイルにも当たりません',
    'every one of the deps matches a file': 'deps はすべてファイルに当たっています',
    'input {name}: its folder is not there, so nothing of it goes in': '入力 {name}: フォルダーが無いので、何も入れません',
    '{dep}: no input of that name is declared (inputs in octavo.toml)': '{dep}: その名前の入力は宣言されていません（octavo.toml の inputs）',
    'no input named {name} (inputs in octavo.toml)': '{name} という入力はありません（octavo.toml の inputs）',
    'analysis inputs': '分析の入力',
    '(with uncommitted changes)': '（コミットしていない変更あり）',
    'input name {name}: use two or more letters, digits, - or _, starting with a letter': '入力の名前 {name}: 英字で始まる2文字以上の英数字・-・_ にしてください',
    'data/HASHES.json does not record the inputs yet: octavo data hash records them': 'data/HASHES.json に入力の記録がまだありません。octavo data hash で記録できます',
    'commit {commit}': 'コミット {commit}',
    "inputs takes names and folders: {{'prep': '../survey-prep'}}": "inputs には名前とフォルダーを書きます: {{'prep': '../survey-prep'}}",
    'input {name}: give the folder as text': '入力 {name}: フォルダーを文字列で書いてください',
    '{dep}: the folder of input {name} is not there (set {env}, or fix inputs in octavo.toml)': '{dep}: 入力 {name} のフォルダーがありません（{env} を設定するか、octavo.toml の inputs を直す）',
    '{unit} there has changed since it last ran (run it in that project; octavo does not run it from here)': 'そちらの {unit} は、最後の実行のあとで変わっています（そのプロジェクトで実行してください。ここからは実行しません）',
    'check the spelling, or run the analysis that makes the file': '綴りを確かめるか、そのファイルを作る分析を実行してください',
    'the files of input {name} are not included ({n} named in deps; --with-raw-data adds them, once you have checked they may be shared)': '入力 {name} のファイルは入れていません（deps にあるのは {n} 件。配ってよいか確かめたうえで --with-raw-data を付けると入ります）',
    'let git take a file under data/ (it is ignored by default)': 'data/ の中のファイルを git に入れる（既定では除外されている）',
    'R could not load {lib}, a system library an R package needs. Install it with: {cmd} (octavo setup installs it too)': 'R のパッケージが使うシステムのライブラリ {lib} を読み込めなかった。{cmd} で入れる（octavo setup でも入る）',
    'R could not load {lib}, a system library an R package needs. Install the apt package that has it (apt-file search {lib} names it; the -dev one brings it too)': 'R のパッケージが使うシステムのライブラリ {lib} を読み込めなかった。それを含む apt のパッケージを入れる（apt-file search {lib} でわかる。-dev の付いたものを入れても入る）',
    'could not check (no ldconfig)': '調べられなかった（ldconfig がない）',
    'present': 'ある',
    '{libs} not found: {pkgs} would install but not load': '{libs} がない: {pkgs} は入っても読み込めない',
    'For the system libraries R packages load:': 'R のパッケージが読み込むシステムのライブラリ:',
    'the reference is not installed with this octavo': 'この octavo にはリファレンスが入っていない',
    'nothing in the reference mentions {word}': 'リファレンスに {word} の出てくる所はない',
    'octavo docs <number or words> shows a section (octavo docs 3.2, octavo docs posters); --search WORD finds a word; --all prints everything': 'octavo docs <番号か言葉> で1つの節を表示（octavo docs 3.2、octavo docs posters）。--search 言葉 で言葉を探し、--all で全部を表示',
    'no section called {name}: octavo docs lists them': '{name} という節はない。octavo docs で一覧が出る',
    'the reference for AI assistants, section by section': 'AI アシスタント向けのリファレンスを節ごとに',
    'a section number (3.2) or words from its heading': '節の番号（3.2）か、見出しの言葉',
    'every section that mentions WORD': 'WORD が出てくる節すべて',
    'the whole reference': 'リファレンス全体',
    'the language (default: the display language)': '言語（既定は表示の言語）',
    'the reference for AI assistants (octavo docs --search WORD)': 'AI アシスタント向けのリファレンス（octavo docs --search 言葉）',
    'it is part of a larger expression': '式の一部になっている',
    'it has no plain equivalent here': '置き換える先がない',
    'it does not start its line': '行の頭から始まっていない',
    'it is inside a function or a block': '関数かブロックの中にある',
    'it continues the line before': '前の行から続いている',
    'it continues on the line after': '次の行へ続いている',
    'its values have no names': '値に名前が付いていない',
    'it has an argument Octavo does not know': 'Octavo の知らない引数がある',
    'its name is not written as a string': '名前が文字列で書かれていない',
    'its format is not written as a string': '書式が文字列で書かれていない',
    'it cannot tell what kind of figure this is': '図の種類が分からない',
    'its formats are not written out': '形式が具体的に書かれていない',
    'only one of width and height is given': '幅と高さの片方しか指定されていない',
    'it may be a ready-made table, not a data frame': 'データフレームではなく、出来合いの表かもしれない',
    'it is inline code in the prose': '本文の中のインラインコードである',
    'the helper is loaded in a way Octavo does not recognise': 'Octavo が判別できない書き方でヘルパーを読み込んでいる',
    '{file}: replaced {n} {n|call|calls}, left {m}': '{file}: {n} 件を置き換え、{m} 件を残した',
    '{file} uses the helper; it is left as it is': '{file} はヘルパーを使っているので、そのままにした',
    'name one .qmd: octavo analysis prose <qmd>': '.qmd を1つ指定してください: octavo analysis prose <qmd>',
    'with run: keep the results for analysis prose (Python needs jupyter-cache)': 'run と一緒に: 結果を analysis prose のために残す（Python は jupyter-cache が必要）',
    '{unit} ran without keeping its results, because jupyter-cache is not installed: add jupyter-cache to requirements.txt and run octavo env': '{unit} は結果を残さずに実行した（jupyter-cache が入っていない）。requirements.txt に jupyter-cache を足して octavo env を実行する',
    '{unit} has not changed': '{unit} は変わっていない',
    'the language of the --replication package (default: en). en lists the Japanese lines of the analysis in translation files and applies what is translated; ja translates nothing': '--replication のパッケージの言語（既定は en）。en は分析の日本語の行を翻訳ファイルに書き出し、訳のあるものを当てる。ja は何も訳さない',
    '{file}: {n} {n|setting has|settings have} Japanese values; to do in {table}': '{file}: 日本語の値が {n} 件ある。{table} で訳す',
    'Japanese remains in these files, which Octavo does not translate (they come from the analysis or the settings): {files}': '次のファイルに日本語が残っている（分析や設定から来たもので、Octavo は訳さない）: {files}',
    '{unit} is not in the package: only analysis/ goes in': '{unit} はパッケージに入っていない（入るのは analysis/ だけ）',
    '{unit} needs data/raw, which is not in the package. Readers must get it themselves (--with-raw-data adds it, once you have checked it may be shared)': '{unit} には data/raw が要るが、パッケージに入っていない。読む人が自分で用意することになる（再配布してよいと確かめたら --with-raw-data で入る）',
    'checked {n} of {total} analyses; {m} not run (manual)': '{total} 本のうち {n} 本を確かめた。{m} 本は実行していない（手動）',
    'nothing was checked, so this says nothing about the package': '1本も確かめていないので、パッケージについては何も分からない',
    '{unit}: the rewritten .qmd runs': '{unit}: 書き換えた .qmd は実行できる',
    'not made again by the rewritten analyses: {names} (left over from an older run, or a part of the package that does not run)': '書き換えた分析では作られなかった: {names}（古い実行の残りか、動いていない部分）',
    '{path} holds this project, so it cannot be the output': '{path} にはこのプロジェクトが入っているので、出力先にできない',
    '{path} is a file. Choose another --out': '{path} はファイルである。別の --out を指定する',
    '{path} already exists and has files Octavo did not write, so it was left alone. Choose another --out, or move it': '{path} はすでにあり、Octavo が書いていないファイルが入っているので、触らなかった。別の --out を指定するか、移動する',
    '{path} is a folder, so the zip cannot go there. Choose another --out, or move the folder': '{path} はフォルダなので、そこに zip は作れない。別の --out を指定するか、フォルダを移動する',
    '{path} already exists and is not a zip, so it was left alone. Choose another --out': '{path} はすでにあり、zip ではないので、触らなかった。別の --out を指定する',
    'the package did not pass --verify, so no zip was made. Fix what is above and run it again': 'パッケージが --verify を通らなかったので、zip は作っていない。上の内容を直して、もう一度実行する',
    'the package did not pass --verify. Fix what is above before sending it': 'パッケージが --verify を通らなかった。送る前に上の内容を直す',
    'with --replication: run the package itself in a temporary folder and compare the values with the record': '--replication と一緒に: パッケージそのものを一時フォルダで実行し、数値を記録と比べる',
    '--lang and --verify go with --replication': '--lang と --verify は --replication と一緒に使う',
    '{file}: {n} of {total} Japanese lines translated; to do: {prose} prose, {comments} comments, {code} in code ({table})': '{file}: 日本語の {total} 行のうち {n} 行を訳した。残りは地の文 {prose}、コメント {comments}、コード内 {code}（{table}）',
    '{table}: {n} {n|entry is|entries are} no longer in the .qmd': '{table}: {n} 件は .qmd にもうない',
    'cannot read {file}: {why}': '{file} を読めない: {why}',
    'no quarto, so nothing was checked': 'Quarto がないので照合していない',
    '{unit}: not run (manual)': '{unit}: 実行していない（手動）',
    '{unit}: ran; it records no values': '{unit}: 実行した（記録する数値はない）',
    '{unit}: {n} of {total} values differ: {names}': '{unit}: {total} 個のうち {n} 個の数値が違う: {names}',
    '{unit}: all {n} values match': '{unit}: {n} 個の数値がすべて一致',
    '{unit} has no kept results yet: run the analysis once with this setting on, and saving will update the HTML': '{unit} の実行結果がまだ残っていない。この設定をオンにして分析を1度実行すると、保存で HTML が更新される',
    'the code or the inputs of {unit} changed: run the analysis to update the HTML': '{unit} のコードか入力が変わった。HTML を更新するには分析を実行する',
    '{unit} has a chunk with cache: false, which would run on every save: run the analysis to update the HTML': '{unit} には cache: false のチャンクがあり、保存のたびに動いてしまう。HTML を更新するには分析を実行する',
    '{unit}: a chunk ran although its code did not change. Its values were not kept: run the analysis': '{unit}: コードは同じなのにチャンクが動いた。その値は残していない。分析を実行する',
    '{unit}: updated the HTML without running the code': '{unit}: コードを実行せずに HTML を更新した',
    'some analyses still use the helper, so it stays in the package and they run as they are': 'ヘルパーを使う分析が残っているので、ヘルパーはパッケージに残した（そのまま実行できる）',
    '--standalone goes with --replication': '--standalone は --replication と一緒に使う',
    'in the --replication package, rewrite the .qmd files so they do not need the helpers': '--replication のパッケージの中の .qmd を、ヘルパーなしで動くように書き換える',
    # octavo migrate --helper / --json
    'This project has no analysis, so there is no helper to update.': 'このプロジェクトには分析がないので、更新するヘルパーはない。',
    '{file}: already the current version': '{file}: すでに今の版',
    '{file}: left as it is — it matches no version Octavo has shipped, so it has been edited. To take the current version anyway, delete it and run this again (the current one, to compare: {template})':
        '{file}: そのままにした — Octavo が出したどの版とも違うので、手を入れてある。それでも今の版にするなら、消してからもう一度実行する（見比べるための今の版: {template}）',
    '{file}: would be put back (an analysis here uses it)': '{file}: 置き直す（ここの分析が使っている）',
    '{file}: put back (an analysis here uses it)': '{file}: 置き直した（ここの分析が使っている）',
    '{file}: would be replaced with the current version': '{file}: 今の版に置き換える',
    '{file}: replaced with the current version': '{file}: 今の版に置き換えた',
    'note: the old copy wrote values to results/ and figures and tables to figures/ and tables/; the current one writes where octavo.toml says (assets/ unless set)':
        '注意: 前の版は数値を results/ に、図表を figures/・tables/ に書いていた。今の版は octavo.toml の置き場（指定がなければ assets/）に書く',
    'The results on disk were made by the old copy; to make them again: {cmd}': 'いまある結果は前の版で作ったもの。作り直すなら: {cmd}',
    '{files}: an older copy of the analysis helper; to update it: {cmd}': '{files}: 分析のヘルパーが前の版。更新するなら: {cmd}',
    'replace analysis/octavo.R and octavo_helper.py with the current version, unless you have edited them':
        'analysis/octavo.R と octavo_helper.py を今の版に置き換える（手を入れてあるものはそのまま）',
    'list what could be brought up to date, as JSON, and change nothing': '今の形にできるものを JSON で出す（何も変えない）',
    'Move the rules from CLAUDE.md to AGENTS.md': '約束事を CLAUDE.md から AGENTS.md に移す',
    'Move the manuscripts into docs/': '原稿を docs/ に移す',
    'Rewrite the older notation in the manuscripts': '原稿の前からの書き方を今の書き方に書き換える',
    "Replace Octavo's sections of {file} with the current ones": '{file} の Octavo の節を今の版に差し替える',
    'Update the analysis helper': '分析のヘルパーを今の版にする',
    '{file}: an edited copy of the analysis helper, so it is left as it is': '{file}: 分析のヘルパーに手を入れてあるので、そのままにする',
    '{file}: the {names} {n|section has|sections have} your own edits, so {n|it is|they are} not counted; octavo migrate --rules --dry-run shows what replacing {n|it|them} would change':
        '{file}: {names} の節には手が入っているので数えない（差し替えると何が変わるかは octavo migrate --rules --dry-run で見られる）',
    # 日本語の文献の形（jaforms.py）
    'japanese_citation_forms: {name} is its own base': 'japanese_citation_forms: {name} の base をたどると {name} に戻る',
    'japanese_citation_forms: {name} must be a dictionary': 'japanese_citation_forms: {name} は辞書（{…}）で書く',
    'japanese_citation_forms: the base of {name} ({base}) is not a form': 'japanese_citation_forms: {name} の base（{base}）という形はない',
    'japanese_citation_forms: {name} has an unknown part {part} (the parts: {parts})':
        'japanese_citation_forms: {name} の {part} という部品はない（部品: {parts}）',
    'japanese_citation_forms: {name}.{part} must be a string': 'japanese_citation_forms: {name}.{part} は文字列で書く',
    'japanese_citation_forms: {name}.{part} cannot use {slot} (it can use: {slots})':
        'japanese_citation_forms: {name}.{part} には {slot} を使えない（使えるもの: {slots}）',
    'japanese_citation_forms: {name} lacks {parts} (give a base, or write them)':
        'japanese_citation_forms: {name} に {parts} がない（base を書くか、その部品を書く）',
    'japanese_citation_forms must be a dictionary of forms': 'japanese_citation_forms は、形の名前と中身の辞書で書く',
    # 見出しの段（slide_level / slide_deeper_headings）
    'Heading level of one slide (# count; empty = from the manuscript)': '1枚のスライドになる見出しの段（# の数。空なら原稿から決める）',
    'Headings deeper than a slide (subheading = inside it, slide = one each)': 'それより深い見出し（subheading = 1枚の中の小見出し、slide = それぞれ1枚）',
    'a whole number from 1 to 6, or "none"': '1 から 6 の整数か "none"',
    # Zotero（zotero.py）
    'Better BibTeX did not export the references ({why}).': 'Better BibTeX が文献を書き出しませんでした（{why}）。',
    'Octavo does not switch to another way of reading Zotero here, because the citation keys could change. Try again (a large collection can take a while the first time), or use --source web.':
        'ここでほかの読み方に切り替えると引用キーが変わることがあるので、切り替えない。やり直すか（大きなコレクションは、初めての書き出しに時間がかかる）、--source web を使う。',
    'Better BibTeX answered with something that is not BibTeX: {start}': 'Better BibTeX が BibTeX でないものを返した: {start}',
    'Zotero gave no references ({source}), so {path} was left as it is. If the collection really is empty now, delete the file and pull again.':
        'Zotero から文献が1つも来なかった（{source}）ので、{path} はそのままにした。コレクションが本当に空なら、ファイルを消してからもう一度取ってくる。',
    'cited but in neither the main nor the linked collections ({n}): {keys} (octavo bib tidy --library looks in the whole library)':
        '引いているが、メインにも関連のコレクションにもない（{n}）: {keys}（octavo bib tidy --library でライブラリ全体を探す）',
    'tidy: also look in the whole library for cited works (slow the first time)': 'tidy: 引いている文献をライブラリ全体からも探す（1回目は時間がかかる）',
    'no manuscript has a version in another language (docs/<name>/<name>.en.md or .ja.md; octavo new paper <name> --lang en adds one)':
        '別の言語の版がある原稿はない（docs/<名前>/<名前>.en.md か .ja.md。octavo new paper <名前> --lang en で足す）',
    'The main manuscript ({main_lang}) and the one in {other_lang} should say the same thing. Translate or adjust the side that is behind; keep every label, reference (@fig-…), citation and {{value}} exactly as it is; do not translate them.':
        '主の原稿（{main_lang}）と {other_lang} の原稿は同じことを述べる。遅れている側を訳すか直す。ラベル・参照（@fig-…）・引用・{{値}} は書いてあるとおりに残し、訳さない。',
    'never matched':
        'まだ合わせていない',
    'no section called {key} (octavo translation {doc} lists them)':
        '{key} という節はない（octavo translation {doc} で一覧が出る）',
    '# Section {key}: {state}':
        '# 節 {key}: {state}',
    'only in the main manuscript: {items}':
        '主の原稿にだけある: {items}',
    '{name} has no manuscript in another language (add one with: octavo new {kind} {name} --lang {lang})':
        '{name} には別の言語の原稿がない（足すなら: octavo new {kind} {name} --lang {lang}）',
    'matched':
        '合わせてある',
    'which language, when there are several':
        'どの言語か（いくつもあるとき）',
    'citations':
        '引用',
    'labels':
        'ラベル',
    'both changed':
        '両方が変わった',
    'title and abstract':
        '題名と要旨',
    'the main manuscript changed':
        '主の原稿が変わった',
    'octavo translation {doc} --print <key> gives what is needed to bring a section in line; --mark <key> records it as matched':
        'octavo translation {doc} --print <鍵> で節を揃えるための材料が出る。--mark <鍵> で「合わせた」と記録する',
    'only in this language':
        'こちらの言語にだけある',
    '{name} has manuscripts in several languages; say which with --lang':
        '{name} には複数の言語の原稿がある。--lang でどれかを指定する',
    'no section in both manuscripts: {keys}':
        '両方の原稿にある節ではない: {keys}',
    'the document (the main one, or the one in another language)':
        '文書（主の原稿でも、別の言語の原稿でも）',
    'before the first heading':
        '最初の見出しの前',
    'this language changed':
        'こちらの言語が変わった',
    '(not written yet)':
        '（まだ書いていない）',
    'Main manuscript':
        '主の原稿',
    '## Terms ({file})':
        '## 対訳表（{file}）',
    '{n} {n|point|points}':
        '{n} 件',
    'recorded {n} {n|section|sections} as matched in {file}':
        '{n} 節を「合わせた」と {file} に記録した',
    'When the two agree, record it with: octavo translation {doc} --mark {key}':
        '両方がそろったら記録する: octavo translation {doc} --mark {key}',
    'other languages':
        '別の言語の版',
    'a manuscript and its version in another language, section by section':
        '原稿と別の言語の版の、節ごとの対応',
    'record these sections (default: every section in both) as matched as they are now':
        'これらの節（省けば両方にある節すべて）を、今の中身で「合わせた」と記録する',
    '{n} of {total} {total|section|sections} to look at':
        '{total} 節のうち {n} 節を確認',
    'which sections the two manuscripts still differ in':
        '2つの原稿でまだ違う節',
    'only in the main manuscript':
        '主の原稿にだけある',
    'changed since they were last matched: {keys}':
        '最後に合わせてから変わった: {keys}',
    'octavo translation <document> shows them section by section':
        'octavo translation <文書> で節ごとに出る',
    'only in this language: {items}':
        'こちらの言語にだけある: {items}',
    'Manuscript in {lang}':
        '{lang} の原稿',
    '## What differs':
        '## 食い違い',
    'typeset this language through to PDF':
        'この言語の版を PDF まで組む',
    'values':
        '値',
    'every section matches ({names})':
        'すべての節が合っている（{names}）',
    'references':
        '参照',
    'what is needed to bring one section in line (for the AI)':
        '1つの節を揃えるための材料（AI 向け）',
    'no section {key} in {file} (sections: {keys})':
        '{file} に節 {key} はない（節: {keys}）',
    'run: replace a file octavo ai did not write':
        'run: octavo ai が書いたのではないファイルも置き換える',
    'add one: octavo template copy ai/proofread.md, then rename and edit the copy':
        '足すには: octavo template copy ai/proofread.md で写し、名前を変えて直す',
    'a list of strings':
        '文字列の並び',
    'it answers':
        '応答あり',
    'an http:// or https:// address, or "none"':
        'http:// か https:// のアドレス、または "none"',
    'pdftoppm could not read {file}':
        'pdftoppm が {file} を読めなかった',
    'the task {task} does not take images (it takes: {kinds})':
        '仕事 {task} は画像を受け取らない（受け取るもの: {kinds}）',
    'this machine':
        'この機械',
    'hand a set task (proofread, summarize, ocr, …) to an AI; the answer is written to a file':
        '決まった頼みごと（校正・要約・文字起こし…）を AI に渡す。答えはファイルに書く',
    'AI address (OpenAI-compatible, e.g. http://localhost:11434/v1)':
        'AI のアドレス（OpenAI 互換。例: http://localhost:11434/v1）',
    'the AI at {url} did not answer in JSON':
        '{url} の AI が JSON で答えなかった',
    'none':
        'なし',
    '{file} is already there and octavo ai did not write it — pass --out, or --force to replace it':
        '{file} は既にあり、octavo ai が書いたものではない。--out で別の場所に書くか、--force で置き換える',
    'would send {file} ({kind}) to the task {task} and write {out}':
        '{file}（{kind}）を仕事 {task} に送り、{out} に書くところ',
    'wrote {file}':
        '{file} に書いた',
    'run: only these lines of a text file':
        'run: テキストのこの行だけ',
    'AI model':
        'AI のモデル',
    'the task {task} does not take text files (it takes: {kinds})':
        '仕事 {task} はテキストを受け取らない（受け取るもの: {kinds}）',
    'run: only this section of a manuscript (its label)':
        'run: 原稿のこの節だけ（ラベル）',
    'elsewhere (files in {paths} are not sent there)':
        'ほかの機械（{paths} のファイルは送らない）',
    'could not reach the AI at {url} ({reason}) — is the server running?':
        '{url} の AI につながらない（{reason}）。サーバーは動いているか',
    'AI: {url}, model {model} ({where})':
        'AI: {url}、モデル {model}（{where}）',
    'a whole number of seconds':
        '秒数（整数）',
    'asking {model} at {url} ({task}) …':
        '{url} の {model} に頼んでいる（{task}）…',
    'run: the task':
        'run: 仕事',
    'the AI at {url} answered {code}: {detail}':
        '{url} の AI の答えは {code}: {detail}',
    '--lines takes FROM-TO, such as 12-40':
        '--lines は 始め-終わり（例: 12-40）',
    'no AI is set: write ai_url (and ai_model) in octavo.toml, or AI_URL (and AI_MODEL) in {path}, or set OCTAVO_AI_URL (for example http://localhost:11434/v1 for Ollama)':
        'AI が設定されていない。octavo.toml に ai_url（と ai_model）を書くか、{path} に AI_URL（と AI_MODEL）を書くか、OCTAVO_AI_URL を設定する（Ollama なら例えば http://localhost:11434/v1）',
    'page {n} of {total}':
        '{total} ページ中 {n} ページ目',
    '{file} is in {where}, which is sent only to an AI on this machine (localhost, or ai_allow); {url} is not':
        '{file} は {where} にあり、この機械の AI（localhost か ai_allow）にしか送らない。{url} はそうではない',
    'no task called {task} (the tasks: {names})':
        '{task} という仕事はない（仕事: {names}）',
    'run: the file to send (text, PDF or image)':
        'run: 送るファイル（テキスト・PDF・画像）',
    'the AI at {url} answered without a message':
        '{url} の AI の答えに本文がなかった',
    'no such file: {file}':
        'ファイルがない: {file}',
    'reading the pages of a PDF needs pdftoppm (poppler-utils / poppler)':
        'PDF のページを読むには pdftoppm（poppler-utils / poppler）が要る',
    'reading a PDF needs pdftotext (poppler-utils / poppler)':
        'PDF を読むには pdftotext（poppler-utils / poppler）が要る',
    'no AI model is set: write ai_model in octavo.toml, or AI_MODEL in {path}, or set OCTAVO_AI_MODEL':
        'AI のモデルが設定されていない。octavo.toml に ai_model を書くか、{path} に AI_MODEL を書くか、OCTAVO_AI_MODEL を設定する',
    'octavo ai run <task> <file>; the tasks: {names}':
        'octavo ai run <仕事> <ファイル>。仕事: {names}',
    '{file} has no text to read (a scan? transcribe it with the ocr task first, or install Refolio: pip install refolio)':
        '{file} には読める文字がない（スキャンなら、先に ocr の仕事で文字起こしするか、Refolio を入れる: pip install refolio）',
    'reading {file} with refolio text ({engine}) …': '{file} を refolio text（{engine}）で読んでいる…',
    'refolio could not read {file}: {why}': 'refolio が {file} を読めなかった: {why}',
    'refolio: {done} of {total} ({stage})': 'refolio: {done}/{total}（{stage}）',
    'this refolio has no text command (Refolio 0.1.6 or later); asking the AI page by page':
        'この refolio には text コマンドがない（Refolio 0.1.6 以降）。AI に1ページずつ頼む',
    '{file} has no text layer, and this refolio has no text command (Refolio 0.1.6 or later)':
        '{file} には文字層がなく、この refolio には text コマンドがない（Refolio 0.1.6 以降）',
    '{path} can be read by other users; it should be mode 600 (chmod 600 {path})':
        '{path} はほかの利用者にも読める。権限は 600 にする（chmod 600 {path}）',
    'Settings shared with Priorwork and Refolio': 'Priorwork・Refolio と共通の設定',
    'file: {path} ({state})': 'ファイル: {path}（{state}）',
    'mode 600': '権限 600',
    'can be read by other users (chmod 600)': 'ほかの利用者にも読める（chmod 600 にする）',
    'not there': 'ない',
    'not set': '設定されていない',
    '{key}: {where}': '{key}: {where}',
    'AI in the file: {keys} (octavo.toml and OCTAVO_AI_* come first)':
        'ファイルの AI の設定: {keys}（octavo.toml と OCTAVO_AI_* が先）',
    'refolio (text from scanned PDFs): {where}': 'refolio（スキャンした PDF の文字）: {where}',
    'from: {list}': 'どこから: {list}',
    'environment variable': '環境変数',
    'default': '既定',
    'the shared file': '共通の設定ファイル',
    '~/.config/octavo/zotero.env (older)': '~/.config/octavo/zotero.env（前の版）',
    'the server does not list the model {model}':
        'サーバーの一覧にモデル {model} がない',
    'the task {task} does not take PDFs (it takes: {kinds})':
        '仕事 {task} は PDF を受け取らない（受け取るもの: {kinds}）',
    'run: write the answer here instead':
        'run: 答えを代わりにここに書く',
    '{file} is a manuscript (or the file sent); octavo ai never writes over it':
        '{file} は原稿（か送ったファイル）。octavo ai は上書きしない',
    'list the tasks, check the connection, or run a task':
        '仕事の一覧、つながるかの確認、仕事の実行',
    # 推敲（revise.py）・パックの点検・直しの材料（harvest.py）
    'a long sentence':
        '長い文',
    '(no paragraph changed since the last pass; --all for every paragraph)':
        '（前の回から変わった段落はない。--all ですべての段落）',
    '{key} matches several findings; give more of it':
        '{key} に当たる指摘がいくつもある。もっと長く書く',
    'no writing packs found':
        'パックが見つからない',
    '(no sentence changed)':
        '（変わった文はない）',
    'rule':
        'ルール',
    'a line broken in the middle of a sentence':
        '文の途中の改行',
    '{doc}: {n} {n|line matches|lines match} a Flag of the writing rules (octavo revise {doc})':
        '{doc}: 文章のルールの Flag に当たる行が {n} 件（octavo revise {doc}）',
    'the sentences revised since this git version, as material for new rules':
        'この git の版から直した文（ルールの案の材料）',
    'with --verdict: what the finding was':
        '--verdict と一緒に: どんな指摘だったか',
    'Already judged fine (do not raise again)':
        'これでよいと判断済み（もう一度挙げない）',
    "record the author's decision on a finding the AI raised: fixed or fine":
        'AI が挙げた指摘への著者の判断を記録する: fixed（直した）か fine（これでよい）',
    '--verdict takes RULE LINE fixed|fine':
        '--verdict には ルール 行 fixed|fine を渡す',
    "A coauthor's changes and comments in {file}":
        '{file} の共著者の変更とコメント',
    'rules with a Flag or Count that have never matched in a recorded pass:':
        '記録した回で一度も当たっていない、Flag か Count のあるルール:',
    'also the findings judged fine, and every paragraph (not only those changed since the last pass)':
        'これでよいとした指摘も、すべての段落も（前の回から変わった段落だけでなく）',
    'nothing to fix':
        '直すところはない',
    'machine-readable JSON (without --print, records no pass)':
        '機械可読な JSON（--print なしなら回を記録しない）',
    'Rules to check':
        '当てるルール',
    '{n} {n|problem|problems} in the packs (octavo writing --check)':
        'パックに問題が {n} 件（octavo writing --check）',
    'the Flag misses the Bad example: {text}':
        'Flag が悪い例に当たらない: {text}',
    '{n} paragraphs in a row open with {text}':
        '{text} で始まる段落が {n} つ続く',
    'git show {ref}:{file} failed':
        'git show {ref}:{file} が失敗した',
    '{n} judged fine are not shown (--all shows them)':
        'これでよいとした {n} 件は出していない（--all で出る）',
    'planned: {kind} | {claim}':
        '計画: {kind} | {claim}',
    'a question for the author':
        '著者への問い',
    'for each rule, how often octavo revise found it, and how often it was fixed or judged fine':
        'ルールごとに、octavo revise が当てた数と、直した数・これでよいとした数',
    'Text':
        '本文',
    'in {n} {n|pass|passes}: {titles}':
        '{n} 回に分けて: {titles}',
    'the same opening again and again':
        '同じ書き出しの連続',
    'only this file (the manuscript or its appendix)':
        'このファイルだけ（原稿か付録）',
    '--pack-dir goes with --check':
        '--pack-dir は --check と一緒に使う',
    'fine':
        'これでよい',
    'the same phrase-bank line twice':
        '同じフレーズの行を二度',
    'found':
        '当たった',
    'also at line {lines}':
        '{lines} 行目にも',
    'only the paragraphs in these lines (60-120)':
        'この行の範囲の段落だけ（60-120）',
    'do not record this pass':
        'この回を記録しない',
    'the manuscript (document name)':
        '原稿（文書の名前）',
    '{n} sentences in a row open with {text}':
        '{text} で始まる文が {n} つ続く',
    'Sentences the author revised since {ref}':
        '{ref} から著者が直した文',
    'the same sentence ending again and again':
        '同じ文末の連続',
    'Places Octavo found (read each; most may be fine)':
        'Octavo が見つけた所（一つずつ読む。多くはこのままでよい）',
    'the places to reread in a manuscript, and what to hand the AI to revise it':
        '原稿の読み直す所と、推敲を AI に頼むときに渡すもの',
    '{id}: Replaces {target}, but there is no such entry':
        '{id}: Replaces に {target} とあるが、そういう項目はない',
    'check the packs: fields, regular expressions, each Flag against its Good and Bad examples, Replaces':
        'パックの点検: 欄、正規表現、Flag を良い例・悪い例に当てる、Replaces',
    'a variant of a term in terms.csv':
        'terms.csv の別表記',
    'fixed':
        '直した',
    'nothing recorded yet: octavo revise DOC records each pass':
        'まだ記録がない。octavo revise 文書 が回ごとに記録する',
    '{n} words (revise_sentence_words: {limit})':
        '{n} 語（revise_sentence_words: {limit}）',
    'what to hand the AI: the rules to check, pass by pass, with the text':
        'AI に渡すもの: 当てるルールを回に分けて、本文と一緒に',
    'the Count {pattern} is not a regular expression ({why})':
        'Count の {pattern} は正規表現ではない（{why}）',
    'the Flag matches the Good example: {text}':
        'Flag が良い例に当たる: {text}',
    'pass {n} of {total}':
        '{total} 回のうち {n} 回目',
    'unknown Stage {value} (stages: {names})':
        '知らない Stage {value}（使えるもの: {names}）',
    'sentences and paragraphs':
        '文と段落',
    '(fine)':
        '（これでよい）',
    '{file}: the Count under "{title}" is not a regular expression ({pattern}: {why})':
        '{file}: 「{title}」の Count が正規表現ではない（{pattern}: {why}）',
    'Stage: lookup needs a Flag: the entry is read only when its Flag matches the text':
        'Stage: lookup には Flag が要る（Flag が本文に当たったときだけ読まれるので）',
    'pass {i} of {n}: {what}':
        '{n} 回のうち {i} 回目: {what}',
    'a whole number (0 to turn it off)':
        '整数（0 なら使わない）',
    '{doc}: {n} {n|place|places} to reread in {p} {p|paragraph|paragraphs} ({c} changed{since})':
        '{doc}: 段落 {p} のうち、読み直す所が {n} 件（{since}変わった段落 {c}）',
    ' since the last pass ({when})':
        '前の回（{when}）から',
    'terms.csv writes {term}':
        'terms.csv では {term}',
    '{n} characters (revise_sentence_chars: {limit})':
        '{n} 文字（revise_sentence_chars: {limit}）',
    'with --print: only pass N':
        '--print と一緒に: N 回目だけ',
    'line {line} is not in a paragraph of {doc}':
        '{line} 行目は {doc} の段落の中ではない',
    '{n} sentences in a row end with {text}':
        '「{text}」で終わる文が {n} つ続く',
    'no finding {key}':
        '指摘 {key} はない',
    '{abbr} is defined later, at {file}:{line}':
        '{abbr} の定義はこの後（{file}:{line}）',
    'the whole manuscript':
        '原稿全体',
    'Count should read "<pattern> per paragraph > N" (sentence, paragraph or section): {value}':
        'Count は「<正規表現> per paragraph > N」の形で書く（sentence・paragraph・section）: {value}',
    'sections':
        '節',
    'with --check: the packs in this folder, outside any project':
        '--check と一緒に: このフォルダのパック（プロジェクトの外で）',
    'recorded: {rule} at line {line} — {verdict}':
        '記録した: {rule}（{line} 行目）— {verdict}',
    'List each problem with its line, the rule id, the words quoted and a proposed wording. Do not rewrite the text, and do not ask for new analysis.':
        '問題ごとに、行・ルールの id・その言葉の引用・直す案を挙げる。本文を書き直さない。新しい分析を求めない。',
    'record these findings as needing no change (they stay hidden until their sentence changes)':
        'この指摘をこれでよいと記録する（その文が変わるまで出ない）',
    'Id {id} is used twice in this file':
        'Id {id} がこのファイルで二度使われている',
    '{n} matches of {pattern} in one {unit}; the rule allows {limit}':
        '1つの {unit} に {pattern} が {n} 回（ルールでは {limit} まで）',
    'only this section (introduction, results, …)':
        'この節だけ（introduction・results など）',
    "with --harvest: also a coauthor's changes in this .docx":
        '--harvest と一緒に: この .docx の共著者の変更も',
    'Replaces {target}, but there is no such entry':
        'Replaces に {target} とあるが、そういう項目はない',
    'the Flag {pattern} is not a regular expression ({why})':
        'Flag の {pattern} は正規表現ではない（{why}）',
    '* new since the last pass. Mark one that needs no change with octavo revise {doc} --fine KEY':
        '* は前の回から新しく出たもの。直さなくてよいものは octavo revise {doc} --fine キー',
    'there {n|is|are} {n} {n|pass|passes}':
        '回は {n} つ',
    'unknown Scope {value} (scopes: {names})':
        '知らない Scope {value}（使えるもの: {names}）',
    'an abbreviation used before it is defined':
        '定義より前に使った略語',
    '(cited as {mark}, found by its DOI)':
        '（原稿では {mark} として引用。DOI で見つけた）',
    'cited keys not found, with a key in Zotero that looks close — a typo in the manuscript? ({n}):':
        '見つからないキーのうち、Zotero に近いキーのあるもの — 原稿の打ち間違いでは？（{n}）:',
    'stay running for the VS Code preview: build on request, keeping Typst warm (JSON lines on stdin/stdout)':
        'VS Code のプレビューのために動き続ける: 頼まれたら組む。Typst を動かしたままにする（標準入出力に1行1つの JSON）',
    'a figure or table could not be made (octavo build says why)':
        '図か表を作れなかった（octavo build で理由が分かる）',
    'typst watch stopped':
        'typst watch が止まった',
    'would write {new} and remove {old}': '{new} を書き、{old} を消す',
    '{path} is not valid TOML: {error}': '{path} は TOML として読めない: {error}',
    'renamed: {pairs}': '名前を変えた鍵: {pairs}',
    'could not convert {path}: {error}': '{path} を書き換えられなかった: {error}',
    'no {file} here': 'ここに {file} はない',
    'wrote {new} (from {old}, now removed)': '{new} を書いた（{old} から。{old} は消した）',
    'Turn octavo.config.py into octavo.toml': 'octavo.config.py を octavo.toml に書き換える',
    'turn the old settings file octavo.config.py into octavo.toml': '前の設定ファイル octavo.config.py を octavo.toml に書き換える',
    '{file} is already the settings file': '設定ファイルは既に {file}',
    '{path} computes some values; octavo.toml gets their results': '{path} は値を計算している。octavo.toml には計算した結果を書く',
    'note: {path} is the old settings file; `octavo migrate --toml` turns it into octavo.toml': '注意: {path} は前の形の設定ファイル。`octavo migrate --toml` で octavo.toml に書き換えられる',
    'dropped (the current name is also written): {keys}': '今の名前でも書いてあるので落とした鍵: {keys}',
    'the converted settings differ from {path}; nothing was changed': '書き換えた設定が {path} と食い違う。何も変えていない',
    'the settings file, octavo.toml, or its folder (default: here)': '設定ファイル octavo.toml か、そのフォルダ（既定: ここ）',
    'a {kind} needs the docs/ layout: run octavo migrate --docs first, or add [documents.docs] src = "docs/*/" to octavo.toml': '{kind} は docs/ の置き方でしか作れない。先に octavo migrate --docs を実行するか、octavo.toml に [documents.docs] src = "docs/*/" を足す',
    '{n} new {n|key is|keys are} not in {path} yet: octavo bib pull': '新しいキー {n} 件がまだ {path} に無い: octavo bib pull',
    'usage: octavo bib rekey FILE (a record of renamed keys)': '使い方: octavo bib rekey ファイル（付け替えたキーの記録）',
    "rekey: the record of renamed keys (Priorwork's zotero-keys.json)": 'rekey: 付け替えたキーの記録（Priorwork の zotero-keys.json）',
    'rekey: count only, write nothing': 'rekey: 数えるだけで、何も書かない',
    'would change {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record); nothing written': '引用 {n} 件を直すことになる（記録の付け替え {m} 件）。何も書いていない',
    '  [skipped] {key}: the .bib already has {new}': '  [飛ばした] {key}: .bib にもう {new} がある',
    'changed {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record)': '引用 {n} 件を直した（記録の付け替え {m} 件）',
    'rekey: also rename the entries in the .bib': 'rekey: .bib の項目のキーも直す',
}
