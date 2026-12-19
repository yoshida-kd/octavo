// linemap.ts — 組んだ .typ の行を、原稿（.md）の行に戻す。
//
// Rust の octavo は .typ を書くとき、その横に `<名前>.typ.octavo-lines.json` を置く:
// {"source": 原稿, "sha256": .typ の中身の SHA-256, "lines": [[typの行, 原稿の行(, 原稿)], …]}。
// 項目 [t, m] は「.typ の t 行目は原稿の m 行目から。次の項目までは t+k 行目が m+k 行目」。
// .typ が書き換わっていれば（SHA-256 が違えば）使わない。対応が無ければ .typ の行のまま。
import * as crypto from 'crypto';
import * as fs from 'fs';

interface LineMap {
    source: string;
    sha256: string;
    lines: [number, number, string?][];
}

/** .typ の file:line に当たる原稿の場所（分からなければ file:line のまま）。 */
export function manuscriptPlace(file: string, line: number): { file: string; line: number } {
    try {
        const map = JSON.parse(fs.readFileSync(`${file}.octavo-lines.json`, 'utf8')) as LineMap;
        const sum = crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
        if (sum !== map.sha256 || !Array.isArray(map.lines)) {
            return { file, line };
        }
        let at: [number, number, string?] | undefined;
        for (const e of map.lines) {
            if (e[0] <= line && (!at || e[0] >= at[0])) {
                at = e;
            }
        }
        if (!at) {
            return { file, line };
        }
        const source = at[2] ?? map.source;
        return fs.existsSync(source) ? { file: source, line: at[1] + (line - at[0]) } : { file, line };
    } catch {
        return { file, line };
    }
}
