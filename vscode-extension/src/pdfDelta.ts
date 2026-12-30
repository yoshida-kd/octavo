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

/** What two PDFs have in common, down to blocks of BLOCK bytes: with a page more, every object has another number, and none is
 *  as it was. As rsync does it: the last one's blocks by a sum that rolls along the next one. (The pages in view after a key are
 *  compared the same way in rust/src/quick.rs.) */
const BLOCK = 48;

export function fineDelta(last: Uint8Array, next: Uint8Array): Delta {
    const had = new Map<number, number>();
    const BASE = 31, TOP = pow(BASE, BLOCK - 1);
    const sum = (b: Uint8Array, at: number): number => {
        let h = 0;
        for (let i = 0; i < BLOCK; i++) { h = (Math.imul(h, BASE) + b[at + i]) | 0; }
        return h;
    };
    for (let at = 0; at + BLOCK <= last.length; at += BLOCK) {
        had.set(sum(last, at), at);
    }
    const parts: Part[] = [];
    const news: Uint8Array[] = [];
    let size = 0;
    const fresh = (from: number, to: number): void => {
        if (to > from) { news.push(next.subarray(from, to)); size += to - from; parts.push([-1, to - from]); }
    };
    let sent = 0, at = 0;
    let h = next.length >= BLOCK ? sum(next, 0) : 0;
    while (at + BLOCK <= next.length) {
        let old = had.get(h);
        if (old !== undefined) {
            let n = 0;
            while (old + n < last.length && at + n < next.length && last[old + n] === next[at + n]) { n++; }
            if (n >= BLOCK) {
                while (at > sent && old > 0 && last[old - 1] === next[at - 1]) { old--; at--; n++; }
                fresh(sent, at);
                parts.push([old, n]);
                at += n;
                sent = at;
                if (at + BLOCK <= next.length) { h = sum(next, at); }
                continue;
            }
        }
        if (at + BLOCK < next.length) { h = (Math.imul(h - Math.imul(next[at], TOP), BASE) + next[at + BLOCK]) | 0; }
        at++;
    }
    fresh(sent, next.length);
    return { parts, fresh: joinAll(news, size) };
}

/** `fineDelta`, where it is worth it. */
export function shifted(last: Uint8Array, next: Uint8Array): Delta | undefined {
    if (Math.max(last.length, next.length) > 16e6) {
        return undefined;
    }
    const d = fineDelta(last, next);
    return d.fresh.length < next.length * 0.8 ? d : undefined;
}

function pow(base: number, n: number): number {
    let x = 1;
    for (let i = 0; i < n; i++) { x = Math.imul(x, base); }
    return x;
}

function joinAll(news: Uint8Array[], size: number): Uint8Array {
    const out = new Uint8Array(size);
    let at = 0;
    for (const n of news) {
        out.set(n, at);
        at += n.length;
    }
    return out;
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
    return { parts, fresh: joinAll(news, size) };
}
