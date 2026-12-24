// bothLanguages.ts — 日本語版と英語版の原稿と PDF を並べる。何を左から並べるかは利用者が選ぶ
// （設定 octavo.sideBySide。はじめは 日本語の原稿・英語の原稿・触っているほうの PDF）。
//
// どの節がどの節に当たるか、どちらが変わったかは CLI（octavo translation <文書> --json）が決める。
// ここは、カーソルのある所をもう片方でも見えるようにし、合っていない節の見出しに印を付けるだけ。
import * as vscode from 'vscode';
import type { DocInfo, DocumentsReport, PreviewManager } from './preview';
import { dirOf, findConfig, resolvePathFromTool, runCapture } from './runner';
import { fetchTranslation, stateLabel } from './translation';

/** 対応する節: それぞれの原稿での見出しの行（0 始まり。編集に合わせてずらす）。無い側は undefined。 */
interface Pair {
    lines: [number | undefined, number | undefined];
    state: string;
}

const HEADING = /^#{1,6}\s/;

/** 1つの列に置くもの。pdf は、最後に触った原稿の PDF。 */
export type Column = 'ja' | 'en' | 'pdf' | 'ja-pdf' | 'en-pdf';
const COLUMNS: Column[] = ['ja', 'en', 'pdf', 'ja-pdf', 'en-pdf'];
const PRESETS: Column[][] = [['ja', 'en', 'pdf'], ['en', 'en-pdf', 'ja-pdf'], ['ja', 'ja-pdf', 'en-pdf'],
                             ['ja', 'en', 'ja-pdf', 'en-pdf']];
const isPdf = (c: Column): boolean => c === 'pdf' || c.endsWith('-pdf');

/** 並べられる組か: 原稿が1つ以上、PDF は2つまで、同じものは1度だけ、4列まで。 */
export function usable(c: unknown): c is Column[] {
    return Array.isArray(c) && c.length > 0 && c.length <= 4 && c.every((x) => COLUMNS.includes(x as Column))
        && new Set(c).size === c.length && c.some((x) => !isPdf(x as Column)) && c.filter((x) => isPdf(x as Column)).length <= 2;
}

function columnName(c: Column): string {
    switch (c) {
        case 'ja': return vscode.l10n.t('Japanese manuscript');
        case 'en': return vscode.l10n.t('English manuscript');
        case 'ja-pdf': return vscode.l10n.t('Japanese PDF');
        case 'en-pdf': return vscode.l10n.t('English PDF');
        default: return vscode.l10n.t('PDF of the one you are editing');
    }
}

/** from 行から始まる節の、段落・見出し・表などのかたまり [最初の行, 最後の行]。 */
export function blocksIn(text: (n: number) => string, from: number, to: number): [number, number][] {
    const out: [number, number][] = [];
    let open: number | undefined;
    let fence = '';
    for (let n = from; n <= to; n++) {
        const line = n < to ? text(n) : '';
        const mark = /^\s*(```|~~~)/.exec(line)?.[1] ?? '';
        const blank = !fence && line.trim() === '';
        if (mark) fence = fence ? (fence === mark ? '' : fence) : mark;
        if (/^\s*<!--.*-->\s*$/.test(line) && !fence) continue;       // 印は、どちらか片方にしか無いことがある
        if (!blank && open === undefined) open = n;
        if ((blank || n === to) && open !== undefined) {
            out.push([open, n - 1]);
            open = undefined;
        }
    }
    return out;
}

/** 片方の行が、もう片方のどの行に当たるか。かたまりの数が同じなら順番で、違えば割合で。 */
export function matchLine(line: number, mine: [number, number][], theirs: [number, number][]): number | undefined {
    if (!mine.length || !theirs.length) return undefined;
    let i = mine.findIndex(([, end]) => line <= end);
    if (i < 0) i = mine.length - 1;
    const j = mine.length === theirs.length ? i
        : Math.min(theirs.length - 1, Math.round(i * (theirs.length - 1) / Math.max(1, mine.length - 1)));
    const [a, b] = mine[i];
    const [c, d] = theirs[j];
    const within = b > a ? Math.min(1, Math.max(0, (line - a) / (b - a))) : 0;
    return c + Math.round(within * (d - c));
}

export class BothLanguages implements vscode.Disposable {
    private docs?: [DocInfo, DocInfo];
    private uris: vscode.Uri[] = [];
    /** 2つの原稿の中身（画面に出していないほうも、行の対応を取るのに要る） */
    private texts: vscode.TextDocument[] = [];
    private columns: Column[] = PRESETS[0];
    private pairs: Pair[] = [];
    private cwd = '';
    private timer: NodeJS.Timeout | undefined;
    private lookTimer: NodeJS.Timeout | undefined;
    private readonly here = vscode.window.createTextEditorDecorationType({
        isWholeLine: true, backgroundColor: new vscode.ThemeColor('editor.rangeHighlightBackground') });
    private readonly note = vscode.window.createTextEditorDecorationType({
        after: { margin: '0 0 0 1.5em', color: new vscode.ThemeColor('editorWarning.foreground') } });
    private readonly subs: vscode.Disposable[] = [];

    constructor(private readonly preview: PreviewManager, private readonly log: (s: string) => void) {
        const watcher = vscode.workspace.createFileSystemWatcher('**/{*.md,translation.json}');
        const changed = (u: vscode.Uri): void => { if (this.docs && !this.isMine(u, true)) return; this.reload(); };
        this.subs.push(this.here, this.note, watcher, watcher.onDidChange(changed), watcher.onDidCreate(changed),
            vscode.commands.registerCommand('octavo.bothLanguages', (node?: { doc?: { name: string } }) => this.open(node?.doc?.name)),
            vscode.commands.registerCommand('octavo.bothLanguagesColumns', () => this.choose()),
            vscode.window.onDidChangeTextEditorSelection((e) => this.follow(e.textEditor)),
            vscode.window.onDidChangeTextEditorVisibleRanges((e) => this.follow(e.textEditor)),
            vscode.window.onDidChangeActiveTextEditor((e) => { this.look(e); this.follow(e); }),
            vscode.workspace.onDidChangeTextDocument((e) => this.shift(e)),
            vscode.window.tabGroups.onDidChangeTabs((e) => { if (e.closed.length) this.closed(); }));
        this.look(vscode.window.activeTextEditor);
    }

    /** エディタ上部のボタンは、もう片方の言語の原稿があるときだけ出す。 */
    private look(e: vscode.TextEditor | undefined): void {
        clearTimeout(this.lookTimer);
        this.lookTimer = setTimeout(async () => {
            const has = e?.document.languageId === 'markdown' && !!(await this.find(e.document.uri));
            void vscode.commands.executeCommand('setContext', 'octavo.hasOtherLanguage', has);
        }, 300);
    }

    /** その原稿（か文書の名前）と、もう片方の言語の原稿。日本語が先。 */
    private async find(at: vscode.Uri | string): Promise<[DocInfo, DocInfo] | undefined> {
        const config = await findConfig(typeof at === 'string' ? undefined : at);
        if (!config) return undefined;
        this.cwd = dirOf(config);
        const r = await runCapture(this.cwd, ['documents', '--json'], 30000);
        let all: DocInfo[];
        try {
            all = (JSON.parse(r.stdout.slice(Math.max(0, r.stdout.lastIndexOf('\n{')))) as DocumentsReport).documents;
        } catch {
            return undefined;
        }
        const is = (p: string | null): boolean => typeof at !== 'string' && !!p && resolvePathFromTool(p)?.fsPath === at.fsPath;
        const doc = all.find((d) => (typeof at === 'string' ? d.name === at : is(d.src) || is(d.appendix)));
        const main = doc?.translation_of ? all.find((d) => d.name === doc.translation_of) : doc;
        const other = doc?.translation_of ? doc : all.find((d) => doc && d.translation_of === doc.name);
        if (!main || !other) return undefined;
        return other.lang === 'ja' ? [other, main] : [main, other];
    }

    async open(name?: string): Promise<void> {
        const e = vscode.window.activeTextEditor;
        const docs = await this.find(name ?? e?.document.uri ?? '');
        if (!docs) {
            void vscode.window.showInformationMessage(
                vscode.l10n.t('This manuscript has no version in another language yet. Add one from the sidebar, under the document.'));
            return;
        }
        const uris = docs.map((d) => resolvePathFromTool(d.src));
        if (!uris[0] || !uris[1]) return;
        const saved = vscode.workspace.getConfiguration('octavo').get<unknown>('sideBySide');
        const columns = usable(saved) ? saved : await this.pick();
        if (!columns) return;
        const from = uris.findIndex((u) => u?.fsPath === e?.document.uri.fsPath);
        const was = from >= 0 && e ? e.selection.active.line : 0;
        this.docs = undefined;
        this.preview.closePanels();
        await vscode.commands.executeCommand('vscode.setEditorLayout', { orientation: 0, groups: columns.map(() => ({})) });
        this.uris = uris as vscode.Uri[];
        this.columns = columns;
        // 列の中身 → どちらの原稿か（日本語が先。docs の並びと同じ）
        const side = (c: Column): number => (c.startsWith('ja') ? 0 : 1);
        const shown = columns.map((c, i) => ({ c, column: i + 1 })).filter((x) => !isPdf(x.c));
        for (const x of shown) {
            await vscode.window.showTextDocument(this.uris[side(x.c)], { viewColumn: x.column, preview: false });
        }
        // 前から開いていた同じ原稿のタブが、PDF を置く列に残らないように
        const extra = vscode.window.tabGroups.all.flatMap((g) => g.tabs.filter((t) => t.input instanceof vscode.TabInputText
            && this.isMine(t.input.uri) && !shown.some((x) => x.column === g.viewColumn
                && this.uris[side(x.c)].fsPath === (t.input as vscode.TabInputText).uri.fsPath)));
        await vscode.window.tabGroups.close(extra.filter((t) => !t.isDirty), true);
        this.docs = docs;
        const first = shown.find((x) => side(x.c) === from) ?? shown[0];
        const at = side(first.c);
        await this.load();
        const line = from < 0 || from === at ? was : this.match(from, at, was) ?? 0;
        const active = await vscode.window.showTextDocument(this.uris[at], { viewColumn: first.column, preview: false });
        active.selection = new vscode.Selection(line, 0, line, 0);
        active.revealRange(active.selection, vscode.TextEditorRevealType.InCenterIfOutsideViewport);
        this.follow(active);
        const pdfs = columns.map((c, i) => ({ doc: c === 'pdf' ? 'active' as const : docs[side(c)], column: i + 1 }))
            .filter((_, i) => isPdf(columns[i]));
        if (pdfs.length) {
            const index = (d: DocInfo): number => (d.name === docs[0].name ? 0 : 1);
            await this.preview.openPair({ docs, pdfs, match: (a, b, l) => this.match(index(a), index(b), l) }, docs[at]);
        }
    }

    /** 何を並べるかを選ばせて、覚える。 */
    private async pick(): Promise<Column[] | undefined> {
        const row = (c: Column[]): string => c.map(columnName).join(' | ');
        const own = vscode.l10n.t('Choose column by column…');
        const picked = await vscode.window.showQuickPick(
            [...PRESETS.map((c) => ({ label: row(c), c })), { label: own, c: undefined }],
            { title: vscode.l10n.t('What to put side by side, from the left') });
        if (!picked) return undefined;
        let columns = picked.c;
        if (!columns) {
            columns = [];
            while (columns.length < 4) {
                const so: Column[] = columns;
                const left = COLUMNS.filter((c) => !so.includes(c) && (!isPdf(c) || so.filter(isPdf).length < 2));
                const done = usable(so) ? [{ label: vscode.l10n.t('That is all'), c: undefined }] : [];
                const next = await vscode.window.showQuickPick([...done, ...left.map((c) => ({ label: columnName(c), c }))],
                    { title: vscode.l10n.t('Column {0}', so.length + 1), placeHolder: row(so) });
                if (!next) return undefined;
                if (!next.c) break;
                columns = [...so, next.c];
            }
            if (!usable(columns)) {
                void vscode.window.showWarningMessage(vscode.l10n.t('Put at least one manuscript side by side.'));
                return undefined;
            }
        }
        await vscode.workspace.getConfiguration('octavo').update('sideBySide', columns, vscode.ConfigurationTarget.Global);
        return columns;
    }

    /** 並べ方を選び直す（並べているときは、すぐに並べ直す）。 */
    private async choose(): Promise<void> {
        const other = this.docs?.find((d) => d.translation_of)?.name;
        if (await this.pick() && (other || vscode.window.activeTextEditor)) await this.open(other);
    }

    private isMine(u: vscode.Uri, record = false): boolean {
        return this.uris.some((x) => x.fsPath === u.fsPath) || (record && u.path.endsWith('/translation.json'));
    }

    private reload(): void {
        clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.load(), 500);
    }

    /** 節の対応を CLI から引く。 */
    private async load(): Promise<void> {
        const docs = this.docs;
        const other = docs?.find((d) => d.translation_of);
        if (!docs || !other) return;
        const r = await fetchTranslation(this.cwd, other.name, this.log);
        if (!r || this.docs !== docs) return;
        this.texts = await Promise.all(this.uris.map((u) => vscode.workspace.openTextDocument(u)));
        const flip = docs[0] === other;                     // 主の原稿が中央（左が言語違い）
        const line = (s: { line: number; file: string } | null, d: DocInfo): number | undefined =>
            (s && s.file === d.rel ? s.line - 1 : undefined);      // 付録の節は、並べた原稿には無い
        const [main, second] = flip ? [docs[1], docs[0]] : docs;
        this.pairs = r.sections.map((s) => {
            const both: [number | undefined, number | undefined] = [line(s.main, main), line(s.other, second)];
            return { lines: flip ? [both[1], both[0]] : both, state: s.state };
        });
        this.paint();
        this.follow(vscode.window.activeTextEditor);
    }

    /** 書いているあいだも、節の行を編集に合わせてずらす（引き直すのは保存のあと）。 */
    private shift(e: vscode.TextDocumentChangeEvent): void {
        const side = this.docs ? this.uris.findIndex((u) => u.fsPath === e.document.uri.fsPath) : -1;
        if (side < 0) return;
        for (const c of e.contentChanges) {
            const by = c.text.split('\n').length - 1 - (c.range.end.line - c.range.start.line);
            if (!by) continue;
            for (const p of this.pairs) {
                const l = p.lines[side];
                if (l !== undefined && (l > c.range.end.line || (l === c.range.end.line && c.range.end.character === 0 && !c.range.isEmpty)
                        || (l === c.range.start.line && c.range.isEmpty && c.range.start.character === 0))) {
                    p.lines[side] = Math.max(0, l + by);
                }
            }
        }
        if (e.contentChanges.length) this.paint();
    }

    private editor(side: number): vscode.TextEditor | undefined {
        return vscode.window.visibleTextEditors.find((e) => e.document.uri.fsPath === this.uris[side]?.fsPath);
    }

    /** 合っていない節の見出しに、どうなっているかを書く。 */
    private paint(): void {
        for (const side of [0, 1]) {
            const e = this.editor(side);
            e?.setDecorations(this.note, this.docs ? this.pairs.flatMap((p) => {
                const l = p.lines[side];
                if (l === undefined || ['synced', 'unsynced'].includes(p.state) || l >= e.document.lineCount
                    || !HEADING.test(e.document.lineAt(l).text)) return [];
                const end = e.document.lineAt(l).range.end;
                return [{ range: new vscode.Range(end, end), renderOptions: { after: { contentText: '● ' + stateLabel(p.state) } } }];
            }) : []);
        }
    }

    /** いま触っている側のカーソルの所を、もう片方でも同じ高さに出す。 */
    private follow(e: vscode.TextEditor | undefined): void {
        if (!this.docs || !e || e !== vscode.window.activeTextEditor) return;
        const side = this.uris.findIndex((u) => u.fsPath === e.document.uri.fsPath);
        const other = side >= 0 ? this.editor(1 - side) : undefined;
        const seen = e.visibleRanges[0];
        if (!other || !seen) return;
        e.setDecorations(this.here, []);
        // カーソルが見えていればそこ、スクロールして見えなくなっていれば画面の真ん中
        const cursor = e.selection.active.line;
        const line = seen.contains(new vscode.Position(cursor, 0)) ? cursor : (seen.start.line + seen.end.line) >> 1;
        const target = this.match(side, 1 - side, line);
        if (target === undefined) {
            other.setDecorations(this.here, []);
            return;
        }
        const n = Math.min(target, other.document.lineCount - 1);
        const block = blocksIn((i) => other.document.lineAt(i).text, n, Math.min(other.document.lineCount, n + 200))[0];
        const range = new vscode.Range(n, 0, Math.max(n, block?.[0] === n ? block[1] : n), 0);
        other.setDecorations(this.here, [range]);
        const top = Math.max(0, n - (line - seen.start.line));
        other.revealRange(new vscode.Range(top, 0, top, 0), vscode.TextEditorRevealType.AtTop);
    }

    private match(side: number, to: number, line: number): number | undefined {
        if (side === to) return line;
        // 両方にある節のうち、カーソルの手前でいちばん近いもの
        const both = this.pairs.filter((p) => p.lines[0] !== undefined && p.lines[1] !== undefined);
        const before = both.filter((p) => (p.lines[side] as number) <= line)
            .sort((a, b) => (b.lines[side] as number) - (a.lines[side] as number))[0];
        if (!before) return line < 1 || !both.length ? 0 : undefined;
        const part = (s: number): [number, number][] => {
            const doc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === this.uris[s]?.fsPath) ?? this.texts[s];
            if (!doc) return [];
            const from = before.lines[s] as number;
            const next = this.pairs.map((p) => p.lines[s]).filter((l): l is number => l !== undefined && l > from);
            return blocksIn((i) => doc.lineAt(i).text, from, Math.min(doc.lineCount, ...next));
        };
        return matchLine(line, part(side), part(to));
    }

    /** 並べた原稿を閉じたら、並べるのをやめる（残った原稿があれば、そのプレビューは続ける）。 */
    private closed(): void {
        if (!this.docs) return;
        const open = (u: vscode.Uri): boolean => vscode.window.tabGroups.all.some((g) =>
            g.tabs.some((t) => t.input instanceof vscode.TabInputText && t.input.uri.fsPath === u.fsPath));
        if (this.uris.every((u, i) => open(u) || !this.columns.includes(i === 0 ? 'ja' : 'en'))) return;
        [0, 1].forEach((s) => {
            this.editor(s)?.setDecorations(this.here, []);
            this.editor(s)?.setDecorations(this.note, []);
        });
        const left = this.uris.findIndex(open);
        const rest = left >= 0 ? this.docs[left] : undefined;
        this.docs = undefined;
        this.uris = [];
        this.pairs = [];
        this.preview.endPair(rest);
    }

    dispose(): void {
        clearTimeout(this.timer);
        clearTimeout(this.lookTimer);
        this.subs.forEach((s) => s.dispose());
    }
}
