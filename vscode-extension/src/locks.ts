// locks.ts — 確定した文章のロック（`octavo lock`）。
//
// 印（<!-- lock: … -->）を入れるのも、変わったかを決めるのも、元に戻すのも CLI（rust/src/locks.rs）。
// ここは、ロックした所に印と色を付け、変わったら知らせて、どうするかを聞くだけ。
import * as path from 'path';
import * as vscode from 'vscode';
import { dirOf, findConfig, resolvePathFromTool, runCapture } from './runner';

export interface LockRow {
    id: string;
    doc: string;
    path: string;
    file: string;                 // プロジェクトからの相対パス
    scope: string;                // paragraph | section | document
    state: string;                // same | changed | unmarked | gone | new
    what: string;                 // 状態を言葉で（表示の言語）
    excerpt: string;
    mark_line: number | null;     // 印の行（1から）
    line: number | null;          // ロックした所の最初と最後の行（1から）
    end_line: number | null;
    text: string | null;          // ロックしたときの文章
    current: string;
    locked_at: string | null;
    other_changed: boolean;       // もう片方の言語の同じ節が、合わせたあとに変わった
}

export interface LockReport {
    locks: LockRow[];
    changed: number;
    added: string[];
}

const SCHEME = 'octavo-lock';

export class Locks implements vscode.Disposable, vscode.CodeLensProvider, vscode.TextDocumentContentProvider {
    private rows: LockRow[] = [];
    private cwd = '';
    private lastWhy = '';
    /** もう知らせたもの（ファイル・id と、そのときの文章）。同じことは二度聞かない。 */
    private readonly told = new Map<string, string>();
    /** VS Code の中で保存した時刻。それ以外の書き換えは「外で」と言う。 */
    private readonly saved = new Map<string, number>();
    private timer: NodeJS.Timeout | undefined;
    private readonly lensEmitter = new vscode.EventEmitter<void>();
    readonly onDidChangeCodeLenses = this.lensEmitter.event;
    private readonly problems = vscode.languages.createDiagnosticCollection('octavo-lock');
    private readonly same: vscode.TextEditorDecorationType;
    private readonly odd: vscode.TextEditorDecorationType;
    private readonly subs: vscode.Disposable[] = [];

    constructor(context: vscode.ExtensionContext, private readonly log: (s: string) => void) {
        const icon = (name: string): vscode.Uri => vscode.Uri.joinPath(context.extensionUri, 'media', name);
        const look = (file: string, color: string): vscode.TextEditorDecorationType =>
            vscode.window.createTextEditorDecorationType({
                isWholeLine: true, gutterIconPath: icon(file), gutterIconSize: '70%',
                overviewRulerColor: new vscode.ThemeColor(color), overviewRulerLane: vscode.OverviewRulerLane.Left,
                borderWidth: '0 0 0 2px', borderStyle: 'solid', borderColor: new vscode.ThemeColor(color),
            });
        this.same = look('lock.svg', 'editorLineNumber.foreground');
        this.odd = look('lock-changed.svg', 'editorWarning.foreground');
        const watcher = vscode.workspace.createFileSystemWatcher('**/{*.md,locks.json}');
        const command = (name: string, fn: (...a: never[]) => unknown): vscode.Disposable =>
            vscode.commands.registerCommand(name, fn);
        this.subs.push(this.same, this.odd, this.problems, this.lensEmitter, watcher,
            watcher.onDidChange(() => this.soon()), watcher.onDidCreate(() => this.soon()), watcher.onDidDelete(() => this.soon()),
            vscode.workspace.onDidSaveTextDocument((d) => {
                if (d.languageId === 'markdown') {
                    this.saved.set(d.uri.fsPath, Date.now());
                    this.soon();
                }
            }),
            vscode.window.onDidChangeVisibleTextEditors(() => this.paint()),
            vscode.window.onDidChangeTextEditorSelection((e) => this.context(e.textEditor)),
            vscode.window.onDidChangeActiveTextEditor((e) => {
                this.context(e);
                if (e?.document.languageId === 'markdown') this.soon();
            }),
            vscode.languages.registerCodeLensProvider({ language: 'markdown' }, this),
            vscode.workspace.registerTextDocumentContentProvider(SCHEME, this),
            command('octavo.lockParagraph', () => this.add([])),
            command('octavo.lockSection', () => this.add(['--section'])),
            command('octavo.lockDocument', () => this.add(['--document'])),
            command('octavo.lockRecord', (row: LockRow) => this.record(row)),
            command('octavo.unlock', (row?: LockRow) => this.act('--unlock', row)),
            command('octavo.lockAccept', (row?: LockRow) => this.act('--accept', row)),
            command('octavo.lockRestore', (row?: LockRow) => this.act('--restore', row)),
            command('octavo.lockDiff', (row?: LockRow) => this.diff(row)));
        this.soon();
    }

    private soon(): void {
        clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.refresh(), 400);
    }

    private async run(args: string[]): Promise<LockReport | undefined> {
        const r = await runCapture(this.cwd, ['lock', ...args, '--json'], 30000);
        const at = r.stdout.lastIndexOf('\n{');
        try {
            return JSON.parse(at >= 0 ? r.stdout.slice(at + 1) : r.stdout) as LockReport;
        } catch {
            const why = r.stderr.trim();
            if (why && why !== this.lastWhy) this.log(why);
            this.lastWhy = why;
            if (args.length) {
                void vscode.window.showErrorMessage(why || vscode.l10n.t('Could not lock it (see the output).'));
            }
            return undefined;
        }
    }

    async refresh(): Promise<void> {
        const config = await findConfig();
        if (!config) return;
        this.cwd = dirOf(config);
        const got = await this.run([]);
        if (got) {
            this.take(got);
            void this.tell();
        }
    }

    private take(got: LockReport): void {
        this.rows = got.locks;
        this.paint();
        this.context(vscode.window.activeTextEditor);
        this.lensEmitter.fire();
        this.problems.clear();
        const by = new Map<string, vscode.Diagnostic[]>();
        for (const r of this.rows.filter((x) => x.state !== 'same')) {
            const uri = resolvePathFromTool(r.path);
            if (!uri) continue;
            const d = new vscode.Diagnostic(this.range(r), `${r.excerpt} — ${r.what}`,
                r.state === 'new' ? vscode.DiagnosticSeverity.Information : vscode.DiagnosticSeverity.Warning);
            d.source = 'Octavo';
            by.set(uri.toString(), [...(by.get(uri.toString()) ?? []), d]);
        }
        by.forEach((list, uri) => this.problems.set(vscode.Uri.parse(uri), list));
    }

    /** ロックした所の行（消えていればその印か、先頭）。 */
    private range(r: LockRow): vscode.Range {
        const from = (r.line ?? r.mark_line ?? 1) - 1;
        return new vscode.Range(from, 0, Math.max(from, (r.end_line ?? from + 1) - 1), Number.MAX_SAFE_INTEGER);
    }

    private of(uri: vscode.Uri): LockRow[] {
        return this.rows.filter((r) => resolvePathFromTool(r.path)?.fsPath === uri.fsPath);
    }

    private paint(): void {
        for (const e of vscode.window.visibleTextEditors.filter((x) => x.document.languageId === 'markdown')) {
            const rows = this.of(e.document.uri).filter((r) => r.line !== null);
            const hover = (r: LockRow): vscode.DecorationOptions => ({
                range: this.range(r),
                hoverMessage: [r.what, r.other_changed
                    ? vscode.l10n.t('The same section in the other language has changed since the two were matched.') : '']
                    .filter(Boolean).join('  \n'),
            });
            e.setDecorations(this.same, rows.filter((r) => r.state === 'same').map(hover));
            e.setDecorations(this.odd, rows.filter((r) => r.state !== 'same').map(hover));
        }
    }

    /** カーソルがロックした所にあるか（右クリックの「ロックを外す」を出すため）。 */
    private context(e: vscode.TextEditor | undefined): void {
        void vscode.commands.executeCommand('setContext', 'octavo.lockHere', !!e && !!this.here(e));
    }

    /** カーソルのある、いちばん内側のロック。 */
    private here(e: vscode.TextEditor): LockRow | undefined {
        const n = e.selection.active.line + 1;
        const from = (r: LockRow): number => Math.min(r.mark_line ?? Infinity, r.line ?? Infinity);
        return this.of(e.document.uri)
            .filter((r) => from(r) <= n && n <= (r.end_line ?? r.mark_line ?? 0))
            .sort((a, b) => from(b) - from(a))[0];
    }

    provideCodeLenses(doc: vscode.TextDocument): vscode.CodeLens[] {
        const out: vscode.CodeLens[] = [];
        for (const r of this.of(doc.uri)) {
            const line = Math.min((r.mark_line ?? r.line ?? 1) - 1, doc.lineCount - 1);
            const lens = (title: string, command: string): number =>
                out.push(new vscode.CodeLens(new vscode.Range(line, 0, line, 0), { title, command, arguments: [r] }));
            const unlock = (): number => lens(vscode.l10n.t('Unlock'), 'octavo.unlock');
            if (r.state === 'same') {
                lens('$(lock) ' + (r.scope === 'document' ? vscode.l10n.t('Locked (the whole document)')
                    : r.scope === 'section' ? vscode.l10n.t('Locked (the section)') : vscode.l10n.t('Locked')), '');
                if (r.other_changed) lens('$(info) ' + vscode.l10n.t('The other language has changed'), '');
                unlock();
            } else if (r.state === 'new') {
                // 手で書いた印と、段落ごと写された印。控えを取り、自分の id を付ける
                lens('$(lock) ' + vscode.l10n.t('Lock the text as it is'), 'octavo.lockRecord');
            } else {
                lens(`$(warning) ${r.excerpt.slice(0, 20)} — ${r.what}`, 'octavo.lockDiff');
                lens(vscode.l10n.t('Put it back'), 'octavo.lockRestore');
                lens(vscode.l10n.t('Keep the change'), 'octavo.lockAccept');
                if (r.mark_line !== null) unlock();
            }
        }
        return out;
    }

    /** 新しく変わったものを、一度だけ聞く。 */
    private async tell(): Promise<void> {
        const key = (r: LockRow): string => `${r.path}\n${r.id}`;
        const odd = this.rows.filter((r) => !['same', 'new'].includes(r.state));
        const news = odd.filter((r) => this.told.get(key(r)) !== r.state + r.current);
        const now = new Set(odd.map(key));
        for (const k of [...this.told.keys()]) if (!now.has(k)) this.told.delete(k);
        for (const r of odd) this.told.set(key(r), r.state + r.current);
        if (!news.length) return;
        const inside = news.every((r) => {
            const at = this.saved.get(resolvePathFromTool(r.path)?.fsPath ?? '');
            return at !== undefined && Date.now() - at < 5000;
        });
        const [see, back, keep] = [vscode.l10n.t('See the Change'), vscode.l10n.t('Put It Back'), vscode.l10n.t('Keep the Change')];
        const one = news.length === 1 ? news[0] : undefined;
        const what = one ? `${one.file}: ${one.excerpt}` : vscode.l10n.t('{0} places', news.length);
        const pick = await vscode.window.showWarningMessage(inside
            ? vscode.l10n.t('Locked text was changed ({0}). Keep the change?', what)
            : vscode.l10n.t('Locked text was changed outside this editor ({0}). Keep the change?', what),
            ...(one ? [see] : []), back, keep);
        if (pick === see) await this.diff(one);
        if (pick === back) await this.act('--restore', ...news);
        if (pick === keep) await this.act('--accept', ...news);
    }

    /** 保存していない変更を先に書き出す（CLI はディスクの上のファイルを読む）。 */
    private async save(uri: vscode.Uri | undefined): Promise<void> {
        const doc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === uri?.fsPath);
        if (doc?.isDirty) await doc.save();
    }

    private async add(extra: string[]): Promise<void> {
        const e = vscode.window.activeTextEditor;
        const config = await findConfig();
        if (!e || e.document.languageId !== 'markdown' || !config) return;
        this.cwd = dirOf(config);
        await this.lock(e.document.uri, e.selection.active.line + 1, extra);
    }

    private async lock(uri: vscode.Uri, line: number, extra: string[]): Promise<void> {
        await this.save(uri);
        const file = path.relative(this.cwd, uri.fsPath).split(path.sep).join('/');
        const got = await this.run(['--file', file, '--line', String(line), ...extra]);
        if (got) this.take(got);
    }

    private async record(r: LockRow): Promise<void> {
        const uri = resolvePathFromTool(r.path);
        if (uri && r.line !== null) await this.lock(uri, r.line, r.scope === 'paragraph' ? [] : [`--${r.scope}`]);
    }

    private async act(option: string, ...given: (LockRow | undefined)[]): Promise<void> {
        const e = vscode.window.activeTextEditor;
        const rows = given.filter((r): r is LockRow => !!r?.id);
        if (!rows.length && e) rows.push(...[this.here(e)].filter((r): r is LockRow => !!r));
        if (!rows.length) {
            void vscode.window.showInformationMessage(vscode.l10n.t('Nothing is locked where the cursor is.'));
            return;
        }
        for (const doc of new Set(rows.map((r) => r.doc))) {
            const mine = rows.filter((r) => r.doc === doc);
            for (const r of mine) await this.save(resolvePathFromTool(r.path));
            const got = await this.run([doc, option, ...mine.map((r) => r.id)]);
            if (!got) return;
        }
        await this.refresh();
    }

    /** ロックしたときの文章と、いまの文章を並べて見せる。 */
    private async diff(row?: LockRow): Promise<void> {
        const e = vscode.window.activeTextEditor;
        const r = row?.id ? row : e && this.here(e);
        if (!r) return;
        const side = (which: string): vscode.Uri =>
            vscode.Uri.from({ scheme: SCHEME, path: `/${which}/${r.id}.md`, query: String(Date.now()) });
        const [a, b] = [side('locked'), side('now')];
        this.shown.set(a.toString(), r.text ?? '');
        this.shown.set(b.toString(), r.current);
        await vscode.commands.executeCommand('vscode.diff', a, b,
            vscode.l10n.t('{0}: as locked ↔ now', r.file), { preview: true });
    }

    private readonly shown = new Map<string, string>();

    provideTextDocumentContent(uri: vscode.Uri): string {
        return this.shown.get(uri.toString()) ?? '';
    }

    dispose(): void {
        clearTimeout(this.timer);
        this.subs.forEach((s) => s.dispose());
    }
}
