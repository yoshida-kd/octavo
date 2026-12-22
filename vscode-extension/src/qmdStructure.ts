// .qmd の形（冒頭の YAML、見出し、コードのブロック）を行から読む。vscode に頼らない（node だけで試せる）。
// 目次（アウトライン・パンくず）、折りたたみ、今のセルの背景が使う。

export interface Block {
    open: number;          // ``` の行
    close: number;         // 閉じる ``` の行（閉じていなければ最後の行）
    lang: string | null;   // ```{r} の r。`{` の無いコードブロックは null
    label: string | null;  // `#| label: x`、または ```{r x}
}

export interface Heading {
    line: number;
    level: number;
    text: string;
}

const FENCE = /^(\s*)(`{3,}|~{3,})\s*(.*)$/;
const ATX = /^(#{1,6})\s+(.*?)\s*#*\s*$/;

/** 冒頭の YAML（--- から --- か ... まで）。無ければ null。 */
export function frontMatter(lines: string[]): [number, number] | null {
    if (lines.length === 0 || lines[0].trim() !== '---') {
        return null;
    }
    for (let i = 1; i < lines.length; i++) {
        const t = lines[i].trim();
        if (t === '---' || t === '...') {
            return [0, i];
        }
    }
    return null;
}

/** コードのブロック（```{r} のセルも、言語の無い ``` も）。 */
export function blocksOf(lines: string[]): Block[] {
    const out: Block[] = [];
    const fm = frontMatter(lines);
    for (let i = fm ? fm[1] + 1 : 0; i < lines.length; i++) {
        const m = FENCE.exec(lines[i]);
        if (!m) {
            continue;
        }
        const indent = m[1], fence = m[2], info = m[3].trim();
        let j = i + 1;
        const closeRe = new RegExp(`^${indent}${fence[0]}{${fence.length},}\\s*$`);
        while (j < lines.length && !closeRe.test(lines[j])) {
            j++;
        }
        const close = Math.min(j, lines.length - 1);
        const braced = /^\{\s*([A-Za-z][\w-]*)([^}]*)\}/.exec(info);
        let label: string | null = null;
        if (braced) {
            // ```{r name} / ```{r, label="name"}
            const rest = braced[2];
            const named = /label\s*=\s*["']?([^"',\s}]+)/.exec(rest)
                ?? /^\s+([^\s,=}]+)(?=\s*(,|$))/.exec(rest);
            label = named ? named[1] : null;
            for (let k = i + 1; k < close && /^\s*#\|/.test(lines[k]); k++) {
                const opt = /^\s*#\|\s*label\s*:\s*["']?([^"'\s]+)/.exec(lines[k]);
                if (opt) {
                    label = opt[1];
                }
            }
        }
        out.push({ open: i, close, lang: braced ? braced[1].toLowerCase() : null, label });
        i = close;
    }
    return out;
}

/** コードと冒頭の YAML の外の、# の見出し。 */
export function headingsOf(lines: string[], blocks = blocksOf(lines)): Heading[] {
    const skip = new Set<number>();
    for (const b of blocks) {
        for (let k = b.open; k <= b.close; k++) {
            skip.add(k);
        }
    }
    const fm = frontMatter(lines);
    const out: Heading[] = [];
    for (let i = fm ? fm[1] + 1 : 0; i < lines.length; i++) {
        if (skip.has(i)) {
            continue;
        }
        const m = ATX.exec(lines[i]);
        if (m) {
            // 見出しの後ろの {#sec-x .unnumbered} は目次に要らない
            const text = m[2].replace(/\s*\{[^}]*\}\s*$/, '').trim();
            out.push({ line: i, level: m[1].length, text: text || m[1] });
        }
    }
    return out;
}

/** 見出しの節の終わり（次の同じか浅い見出しの手前。無ければ文書の終わり）。空行は含めない。 */
export function sectionEnd(lines: string[], headings: Heading[], index: number): number {
    const h = headings[index];
    let end = lines.length - 1;
    for (let k = index + 1; k < headings.length; k++) {
        if (headings[k].level <= h.level) {
            end = headings[k].line - 1;
            break;
        }
    }
    while (end > h.line && lines[end].trim() === '') {
        end--;
    }
    return end;
}

/** 折りたためる範囲 [始め, 終わり]: 冒頭の YAML、コードのブロック、見出しの節。 */
export function foldsOf(lines: string[]): [number, number][] {
    const blocks = blocksOf(lines);
    const heads = headingsOf(lines, blocks);
    const out: [number, number][] = [];
    const fm = frontMatter(lines);
    if (fm) {
        out.push(fm);
    }
    for (const b of blocks) {
        if (b.close > b.open) {
            out.push([b.open, b.close]);
        }
    }
    heads.forEach((h, i) => {
        const end = sectionEnd(lines, heads, i);
        if (end > h.line) {
            out.push([h.line, end]);
        }
    });
    return out;
}

/** 目次に出すセルの名前。 */
export function cellName(b: Block): string {
    return b.label ? `${b.lang} · ${b.label}` : `${b.lang} (${b.open + 1})`;
}

/**
 * そのセルの言語の行だけを残した本文（ほかは空行）。
 * R は書き方の検査（lintr）を止める印で囲む: 検査の注意は、ファイルを消したあとも「問題」パネルに残る。
 * 最初の行はセルの中ではありえない（文か ``` の行）ので、行はずれない。
 */
export function embeddedText(lines: string[], lang: string): string {
    const keep = new Set<number>();
    for (const b of blocksOf(lines)) {
        if (b.lang === lang) {
            for (let k = b.open + 1; k < b.close; k++) {
                keep.add(k);
            }
        }
    }
    const out = lines.map((l, i) => keep.has(i) ? l : '');
    if (lang === 'r') {
        out[0] = '# nolint start';
        out.push('# nolint end');
    }
    return out.join('\n');
}

/** 新しいセルの言語: その文書でいちばん多いもの（同数なら先に出たもの）。セルが無ければ r。 */
export function cellLanguage(lines: string[]): string {
    const count = new Map<string, number>();
    for (const b of blocksOf(lines)) {
        if (b.lang === 'r' || b.lang === 'python') {
            count.set(b.lang, (count.get(b.lang) ?? 0) + 1);
        }
    }
    let best = 'r', most = 0;
    for (const [lang, n] of count) {
        if (n > most) {
            best = lang;
            most = n;
        }
    }
    return best;
}

/** 新しいセルを入れる行: セルの中なら、そのセルの閉じる行の次。外なら、空行ならその行、
 *  何か書いてあれば次の行。 */
export function insertLine(lines: string[], at: number): number {
    const b = blocksOf(lines).find((x) => at >= x.open && at <= x.close);
    if (b) {
        return b.close + 1;
    }
    return at < lines.length && lines[at].trim() !== '' ? at + 1 : at;
}

export interface Insertion {
    line: number;        // この行の頭に入れる（atEnd なら、この行の終わりに）
    atEnd: boolean;
    text: string;
    cursor: number;      // 入れたあとカーソルを置く行（セルの中の空行）
}

/** 新しいセルを入れる場所と文字列。前後が文ならそれぞれ空行を挟む（段落とくっつかないように）。 */
export function cellInsertion(lines: string[], at: number, lang: string): Insertion {
    const line = insertLine(lines, at);
    const gap = line > 0 && (lines[line - 1] ?? '').trim() !== '' ? '\n' : '';
    const body = `${gap}\`\`\`{${lang}}\n\n\`\`\``;
    const skip = gap ? 2 : 1;
    if (line >= lines.length) {
        return { line: lines.length - 1, atEnd: true, text: '\n' + body, cursor: lines.length + skip };
    }
    const after = lines[line].trim() !== '' ? '\n' : '';
    return { line, atEnd: false, text: `${body}\n${after}`, cursor: line + skip };
}
