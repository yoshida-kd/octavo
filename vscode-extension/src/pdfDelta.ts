/**
 * What of a PDF is new since the last one a viewer got. The viewer runs where the user sits, the PDF is made where the
 * manuscript is (Remote-SSH): sending all of it after every save takes longer than making and drawing it. Typst writes
 * an unchanged object byte for byte the same, so the PDF is cut at the ends of its objects and only the pieces the
 * last PDF did not have are sent. media/preview.js puts it together again (`joined`).
 *
 * No `vscode` here: the test suite runs this file with node.
 */

/** [from, length] of the last PDF; from = -1: the next `length` bytes of `fresh`. */
export type Part = [number, number];
export interface Delta { parts: Part[]; fresh: Uint8Array; }

/** Larger ones are sent whole: the last PDF is kept in memory for the comparison. */
export const LARGEST = 64e6;

function pieces(b: Uint8Array, each: (from: number, key: string) => void): void {
    const buf = Buffer.from(b.buffer, b.byteOffset, b.byteLength);
    for (let from = 0; from < buf.length;) {
        const at = buf.indexOf('endobj', from, 'latin1');
        const to = at < 0 ? buf.length : at + 6;
        each(from, buf.toString('latin1', from, to));
        from = to;
    }
}

/** undefined: not worth it, send the whole PDF. */
export function delta(last: Uint8Array, next: Uint8Array): Delta | undefined {
    if (last.length > LARGEST || next.length > LARGEST) {
        return undefined;
    }
    const had = new Map<string, number>();
    pieces(last, (from, key) => had.set(key, from));
    const parts: Part[] = [];
    const news: Uint8Array[] = [];
    let size = 0;
    pieces(next, (from, key) => {
        const old = had.get(key);
        const before = parts[parts.length - 1];
        if (old === undefined) {
            news.push(next.subarray(from, from + key.length));
            size += key.length;
            if (before && before[0] < 0) { before[1] += key.length; } else { parts.push([-1, key.length]); }
        } else if (before && before[0] >= 0 && before[0] + before[1] === old) {
            before[1] += key.length;
        } else {
            parts.push([old, key.length]);
        }
    });
    if (size > next.length * 0.8) {
        return undefined;
    }
    const fresh = new Uint8Array(size);
    let at = 0;
    for (const n of news) {
        fresh.set(n, at);
        at += n.length;
    }
    return { parts, fresh };
}
