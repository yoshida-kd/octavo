// preview.ts — 原稿の左、組み上がった PDF を右で見る。
//
// 判断はぜんぶ CLI に寄せてある（bib.ts と同じ方針）:
//   octavo documents --json           どのファイルがどの文書か。講義は回ごとの行範囲つき
//   octavo build … --compile --json   組んで、**できた PDF の場所**を返す
// ここでやるのは「どの文書のどの形式を、いつ組み直し、どの列に出すか」だけ。
// out_dirs や拡張子から出力先を組み立て直さない — ずれると静かに古い PDF を
// 映し続けることになるので、場所は必ず build の結果から取る。
//
// 講義ノート（split_slides）は3列にできる: 原稿 | A4プリント | その回のスライド。
// 3列目はカーソルのある `#` の回に追従し、スライドと台本（typst-notes）を
// 切り替えられる。2列だけにしたいときは「出さない」にする。
//
// **プレビューは分析（.qmd）を実行しない**（build に --no-analysis）。重い推定や
// データの整形が保存のたびに走ると待たされるうえ、時間切れで失敗に見える。
// 代わりに古い分析があれば帯を出し、ボタンで実行する（analysis.ts）。
import * as path from 'path';
import * as vscode from 'vscode';
import { AnalysisReport, fetchAnalysis } from './analysis';
import { dirOf, findConfig, readToolFile, resolvePathFromTool, runCapture, spawnTool } from './runner';
import * as cp from 'child_process';
import { showIfOldCli } from './setup';

export interface Part {
    name: string;
    key: string;
    title: string;
    start_line: number;      // 1 始まり
    end_line: number;
}

export interface DocInfo {
    name: string;
    src: string;             // 実行環境側の絶対パス
    rel: string;
    appendix: string | null;
    profile: string;
    targets: string[];       // 中の形式の名前（typst など）
    outputs: string[];       // 作るもの（pdf / slides / … 原稿の冒頭の outputs:）
    sessions: boolean;       // 回でできているか（スライドは回ごと）
    split_slides: boolean;
    exists: boolean;
    parts: Part[];
    handouts: boolean;       // 回の区切りがあり、回ごとの配布資料に切り出せる
    translation_of: string | null;   // 言語違いの原稿（<名前>.en.md）なら主の文書の名前
    lang: string;            // 原稿の言語（ja / en）
}

interface DocumentsReport { root: string; config: string | null; documents: DocInfo[] }
interface BuildOne { doc: string; target: string; ok: boolean; outputs: string[];
                     compiled: string | null; report: string[] }
interface BuildReport { ok: boolean; results: BuildOne[] }

/** 3列目に何を出すか。 */
export type SideMode = 'slides' | 'notes' | 'none';

// PDF を出せる形式。前にあるものほど「本文の列」に向く（docx は PDF にならない）。
const MAIN_ORDER = ['typst', 'typst-poster', 'latex', 'beamer', 'typst-slides', 'typst-notes'];
const SLIDE_ORDER = ['typst-slides', 'beamer'];

/** stdout に警告が混じることがあるので、最後の JSON だけを読む（bib.ts と同じ）。 */
function lastJson<T>(text: string): T | undefined {
    const t = text.trim();
    if (!t) {
        return undefined;
    }
    const at = t.lastIndexOf('\n{');
    try {
        return JSON.parse(at >= 0 ? t.slice(at + 1) : t) as T;
    } catch {
        return undefined;
    }
}

export function samePath(a: string | undefined, b: string | undefined): boolean {
    if (!a || !b) {
        return false;
    }
    const norm = (s: string): string => s.replace(/\\/g, '/').replace(/\/+$/, '');
    const x = norm(a);
    const y = norm(b);
    return process.platform === 'win32' ? x.toLowerCase() === y.toLowerCase() : x === y;
}

/** 実行環境側の絶対パスを、エディタ側のパスと比べられる形にする。 */
export function editorPath(toolPath: string | null | undefined): string | undefined {
    return toolPath ? resolvePathFromTool(toolPath)?.fsPath : undefined;
}

// --------------------------------------------------------------------- 常駐
/**
 * `octavo preview-server`: プレビューのあいだ動かしておく CLI。Typst を動かしたままにして
 * （typst watch）、保存のたびの組み直しを速くする。1行1つの JSON で頼み、答えを受け取る。
 * 組んだあとでスライドを分けて PDF が変われば `updated` が来る。
 * 起動できない（古い CLI など）ときは undefined を返し、呼ぶ側は `octavo build --json` に戻る。
 */
class PreviewServer {
    private child?: cp.ChildProcess;
    private buf = '';
    private next = 1;
    private failed = false;
    private readonly waiting = new Map<number, (r: BuildReport | undefined) => void>();

    constructor(private readonly cwd: string, private readonly log: (s: string) => void,
                private readonly onUpdated: (compiled: string) => void) {}

    get usable(): boolean {
        return !this.failed;
    }

    private start(): cp.ChildProcess | undefined {
        if (this.child && this.child.exitCode === null && !this.child.killed) {
            return this.child;
        }
        if (this.failed) {
            return undefined;
        }
        const child = spawnTool(this.cwd, ['preview-server']);
        this.child = child;
        this.buf = '';
        let err = '';
        child.stdout?.on('data', (b: Buffer) => this.onData(b.toString()));
        child.stderr?.on('data', (b: Buffer) => { err = (err + b.toString()).slice(-4000); });
        const gone = (): void => {
            if (this.child === child) {
                this.child = undefined;
            }
            if (/invalid choice|preview-server/.test(err) && /usage:/.test(err)) {
                this.failed = true;          // この CLI には常駐がない: いつもの build に戻る
            }
            if (err.trim()) {
                this.log(`[preview] octavo preview-server: ${err.trim().split('\n').slice(-5).join('\n')}`);
            }
            for (const done of this.waiting.values()) {
                done(undefined);
            }
            this.waiting.clear();
        };
        child.on('error', () => { this.failed = true; gone(); });
        child.on('close', gone);
        return child;
    }

    private onData(text: string): void {
        this.buf += text;
        let i: number;
        while ((i = this.buf.indexOf('\n')) >= 0) {
            const line = this.buf.slice(0, i).trim();
            this.buf = this.buf.slice(i + 1);
            if (!line) {
                continue;
            }
            let msg: { id?: number; event?: string; compiled?: string; error?: string } & Partial<BuildReport>;
            try {
                msg = JSON.parse(line);
            } catch {
                continue;
            }
            if (msg.event === 'updated') {
                if (msg.compiled) {
                    this.onUpdated(msg.compiled);
                }
                continue;
            }
            const done = msg.id !== undefined ? this.waiting.get(msg.id) : undefined;
            if (done && msg.id !== undefined) {
                this.waiting.delete(msg.id);
                if (msg.results && !msg.results.length && msg.error) {
                    // 組む前に止まった（文書の名前が無い、図を作れないなど）: 理由を列に出す
                    done({ ok: false, results: [{ doc: '', target: '', ok: false, outputs: [],
                                                  compiled: null, report: [msg.error] }] });
                } else {
                    done(msg.results ? (msg as BuildReport) : undefined);
                }
            }
        }
    }

    build(doc: string, to: string): Promise<BuildReport | undefined> {
        const child = this.start();
        if (!child?.stdin) {
            return Promise.resolve(undefined);
        }
        const id = this.next++;
        return new Promise((resolve) => {
            const timer = setTimeout(() => {
                this.waiting.delete(id);
                resolve(undefined);
            }, 180000);
            this.waiting.set(id, (r) => { clearTimeout(timer); resolve(r); });
            child.stdin?.write(JSON.stringify({ id, doc, to }) + '\n');
        });
    }

    dispose(): void {
        const child = this.child;
        this.child = undefined;
        if (child && child.exitCode === null) {
            try {
                child.stdin?.write('{"quit": true}\n');
                child.stdin?.end();
            } catch {
                // もう閉じている
            }
            setTimeout(() => { if (child.exitCode === null) { child.kill(); } }, 3000);
        }
    }
}

// --------------------------------------------------------------------- 表示
/** PDF を1つ映す webview。中身の差し替えでスクロール位置は保つ。 */
export class PdfPanel {
    readonly panel: vscode.WebviewPanel;
    private ready = false;
    private queued: unknown[] = [];

    /** place: 新しく開く列、または VS Code が渡した画面（PDF のエディタ、pdfView.ts）。
     *  原稿のないとき（PDF のエディタ）は「カーソルに合わせる」のボタンを出さない。 */
    constructor(private readonly media: vscode.Uri, place: vscode.ViewColumn | vscode.WebviewPanel,
                title: string, onDispose: () => void, onToggleFollow: () => void,
                onStale: (action: 'mark' | 'dismiss') => void, private readonly followable = true,
                log?: (s: string) => void) {
        if (typeof place === 'number') {
            this.panel = vscode.window.createWebviewPanel(
                'octavo.preview', title, { viewColumn: place, preserveFocus: true },
                // enableFindWidget: 画面をクリックして Ctrl+F（Mac は Cmd+F）で、PDF の文字（PDFium の
                // 字の位置から作る文字の層）を探せる。retainContextWhenHidden が要る（付けている）
                { enableScripts: true, retainContextWhenHidden: true, enableFindWidget: true,
                  localResourceRoots: [media] });
        } else {
            this.panel = place;
            this.panel.webview.options = { enableScripts: true, localResourceRoots: [media] };
        }
        this.panel.webview.html = this.html();
        this.panel.webview.onDidReceiveMessage((m: { type?: string; url?: string; text?: string }) => {
            if (m?.type === 'timing' && typeof m.text === 'string') {
                log?.(`[preview] ${m.text}`);
                return;
            }
            if (m?.type === 'open' && typeof m.url === 'string'
                    && /^(https?|mailto):/i.test(m.url)) {
                // PDF の中の URL は、ふつうのブラウザ（メールなら既定のアプリ）で開く
                void vscode.env.openExternal(vscode.Uri.parse(m.url));
                return;
            }
            if (m?.type === 'password') {
                // パスワードのある PDF: 入力欄は VS Code の側に出す（空のまま閉じれば読み込みをやめる）
                void vscode.window.showInputBox({
                    password: true, ignoreFocusOut: true,
                    prompt: (m as { incorrect?: boolean }).incorrect
                        ? vscode.l10n.t('Wrong password. Enter the password of {0} again.', title)
                        : vscode.l10n.t('The PDF is protected by a password. Enter it to open {0}.', title),
                }).then((pw) => {
                    void this.panel.webview.postMessage({ type: 'password', password: pw });
                    if (typeof pw !== 'string') {
                        // ビューアは何も出さずに開くのをやめる。知らせはホストが出す（Refolio と同じ文）
                        this.post({ type: 'error', message: vscode.l10n.t(
                            '{0} was not opened: no password was given.', title) });
                    }
                });
                return;
            }
            if (m?.type === 'toggleFollow') {
                onToggleFollow();
                return;
            }
            if (m?.type === 'runAnalysis') {
                void vscode.commands.executeCommand('octavo.analysisRun');
                return;
            }
            if (m?.type === 'markFresh' || m?.type === 'dismissStale') {
                onStale(m.type === 'markFresh' ? 'mark' : 'dismiss');
                return;
            }
            if (m?.type === 'ready') {
                this.ready = true;
                for (const msg of this.queued) {
                    void this.panel.webview.postMessage(msg);
                }
                this.queued = [];
            }
        });
        this.panel.onDidDispose(onDispose);
    }

    private post(msg: unknown): void {
        if (this.ready) {
            void this.panel.webview.postMessage(msg);
        } else {
            this.queued.push(msg);
        }
    }

    /** 原稿のカーソルに合わせてスクロールするか（ツールバーのボタンの見た目も合わせる）。 */
    follow(on: boolean): void {
        this.post({ type: 'follow', on });
    }

    /** 原稿のカーソルの位置へ。needles は PDF の文字から探す文字列（先に出てくるものから）、
     *  ratio は文書の中の割合（探して見つからないときの代わり）。 */
    sync(needles: string[], ratio: number): void {
        this.post({ type: 'sync', needles, ratio });
    }

    /** どの原稿のプレビューかを webview に覚えさせる（VS Code を開き直したとき、
     *  PreviewManager.restore がそれを読んで組み直す）。 */
    remember(src: string): void {
        this.post({ type: 'state', src });
    }

    setTitle(title: string): void {
        this.panel.title = title;
    }

    busy(on: boolean): void {
        this.post({ type: 'busy', on });
    }

    /** PDF の中身を渡す。ただの Uint8Array に写して送る（Refolio と同じ形）: 型付き配列は postMessage で
     *  JSON にならずにバイト列のまま渡るので、base64 より速い（5 MB で数ミリ秒と約 30 ミリ秒）。
     *  Node の Buffer をそのまま渡すと、SSH などでつないだ VS Code では JSON の {type, data} になり、
     *  空の PDF が届いた（Buffer はプールの一部を指すことがあるので、写しにする）。 */
    show(bytes: Uint8Array, label: string, timing?: string): void {
        this.post({ type: 'pdf', label, timing, data: new Uint8Array(bytes) });
    }

    error(message: string): void {
        this.post({ type: 'error', message });
    }

    /** 古い分析があることを帯で知らせる（text が空なら帯を消す）。 */
    stale(text: string): void {
        this.post({ type: 'stale', text, button: vscode.l10n.t('Run the analysis'),
                    mark: vscode.l10n.t('Mark as up to date'),
                    markTitle: vscode.l10n.t('Record it as up to date without running it (when you know nothing it uses has changed)'),
                    close: vscode.l10n.t('Hide until something else changes') });
    }

    dispose(): void {
        this.panel.dispose();
    }

    private html(): string {
        const w = this.panel.webview;
        const nonce = Array.from({ length: 32 },
            () => 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'[
                Math.floor(Math.random() * 62)]).join('');
        const uri = (f: string): vscode.Uri => w.asWebviewUri(vscode.Uri.joinPath(this.media, f));
        // ビューア（Refolio の写し）は PDFium の WebAssembly を blob の module worker で動かす。script-src に nonce と
        // 'wasm-unsafe-eval'、worker-src に blob:、connect-src に cspSource（engine.js が pdfium/ と fonts/ を fetch する）。
        const csp = [
            `default-src 'none'`,
            `img-src ${w.cspSource} blob: data:`,
            `style-src ${w.cspSource} 'unsafe-inline'`,
            `script-src 'nonce-${nonce}' ${w.cspSource} 'wasm-unsafe-eval'`,
            `worker-src ${w.cspSource} blob:`,
            `connect-src ${w.cspSource} blob:`,
            `font-src ${w.cspSource} data:`,
        ].join('; ');
        return `<!DOCTYPE html>
<html lang="${vscode.env.language}">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<link rel="stylesheet" href="${uri('preview.css')}">
</head>
<body>
<div id="bar">
  <span id="label"></span>
  <span id="spacer"></span>
  <button id="follow" title="${vscode.l10n.t('Scroll along with the cursor in the manuscript')}"${this.followable ? '' : ' style="display:none"'}>⇅</button>
  <button id="out" title="${vscode.l10n.t('Zoom out')}">−</button>
  <button id="fit" title="${vscode.l10n.t('Fit to width')}">⤢</button>
  <button id="in" title="${vscode.l10n.t('Zoom in')}">＋</button>
  <button id="toc" title="${vscode.l10n.t('Bookmarks')}" style="display:none">☰</button>
  <span id="pages"></span>
</div>
<div id="outline"></div>
<div id="stale"><span id="stale-text"></span><button id="stale-run"></button><button id="stale-mark" class="secondary"></button><button id="stale-close" class="close">×</button></div>
<div id="view"><div id="pages-host"></div></div>
<div id="message"></div>
<script nonce="${nonce}" type="module" src="${uri('preview.js')}"></script>
</body>
</html>`;
    }
}

// --------------------------------------------------------------------- 本体
export class PreviewManager implements vscode.Disposable {
    private main?: PdfPanel;
    /** 帯に出している古い分析と、利用者が「隠す」を押したときの並び（同じ並びなら出さない） */
    private staleShown: string[] = [];
    private staleHidden = '';
    private side?: PdfPanel;
    private doc?: DocInfo;
    private configUri?: vscode.Uri;
    private sideOverride?: SideMode;
    private part?: Part;
    private building = false;
    private again = false;
    private followOverride?: boolean;       // ツールバーで切り替えたら、その回だけ設定より優先
    private syncTimer?: NodeJS.Timeout;
    private lastSyncLine = -1;
    private readonly subs: vscode.Disposable[] = [];
    private readonly media: vscode.Uri;
    private readonly mdWatcher = vscode.workspace.createFileSystemWatcher('**/*.md');
    /** 原稿のフォルダーだけを見る監視（ワークスペースの外にある原稿にも届く） */
    private docWatcher?: vscode.FileSystemWatcher;
    private docWatchDir = '';
    private restoreSrc?: string;
    /** 列ごとの常駐（本文の列と3列目を同時に組む。1つの常駐は頼みを順に片付けるので） */
    private readonly servers = new Map<'main' | 'side', PreviewServer>();
    private serverCwd = '';
    private readonly shown = new Map<PdfPanel, string>();
    private restoreTimer?: NodeJS.Timeout;
    /** 原稿ごとに、最後に組んだときの中身（保存で組んだあと、同じ中身で二度組まない） */
    private readonly lastText = new Map<string, string>();
    private readonly busyEmitter = new vscode.EventEmitter<boolean>();
    /** 組んでいるあいだ true。回ごとの配布資料の更新は、これが false になるまで待つ
     *  （同じ build/pdf/<名前>.typ を書くので、同時には実行しない）。 */
    readonly onBusy = this.busyEmitter.event;

    constructor(context: vscode.ExtensionContext,
                private readonly log: (s: string) => void) {
        this.media = vscode.Uri.joinPath(context.extensionUri, 'media');
        this.subs.push(
            vscode.workspace.onDidSaveTextDocument((d) => this.onSave(d)),
            vscode.window.registerWebviewPanelSerializer('octavo.preview', {
                deserializeWebviewPanel: async (panel, state) => this.restore(panel, state),
            }),
            // AI や別のツールがディスク上の原稿を書き換えたとき（保存の出来事は起きない）
            this.mdWatcher,
            this.mdWatcher.onDidChange((u) => void this.onDiskChange(u)),
            // AI のツールは別の名前に書いてから置き換えることが多く、そのときは「作られた」が届く
            this.mdWatcher.onDidCreate((u) => void this.onDiskChange(u)),
            // 監視が届かなくても、VS Code がエディタをディスクの中身で読み直せばここに来る
            vscode.workspace.onDidChangeTextDocument((e) => {
                if (e.contentChanges.length && !e.document.isDirty) {
                    void this.onDiskChange(e.document.uri);
                }
            }),
            vscode.window.onDidChangeTextEditorSelection((e) => this.onCursor(e)),
            vscode.window.tabGroups.onDidChangeTabs((e) => this.onTabsChanged(e)),
            vscode.workspace.onDidChangeConfiguration((e) => {
                if (e.affectsConfiguration('octavo.previewFast')
                        && !vscode.workspace.getConfiguration('octavo').get<boolean>('previewFast', true)) {
                    this.stopServers();              // 止めたらすぐに常駐を終える
                }
                if (e.affectsConfiguration('octavo.previewFollowCursor')) {
                    this.followOverride = undefined;
                    this.pushFollow();
                }
            }),
        );
    }

    /** 開いている原稿のフォルダーを見る（変わったときだけ張り直す）。 */
    private watchDocFolder(): void {
        const src = this.doc?.src ? resolvePathFromTool(this.doc.src) : undefined;
        const dir = src ? vscode.Uri.joinPath(src, '..') : undefined;
        const key = dir?.toString() ?? '';
        if (key === this.docWatchDir) {
            return;
        }
        this.docWatcher?.dispose();
        this.docWatcher = undefined;
        this.docWatchDir = key;
        if (!dir) {
            return;
        }
        const w = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(dir, '*.md'));
        w.onDidChange((u) => void this.onDiskChange(u));
        w.onDidCreate((u) => void this.onDiskChange(u));
        this.docWatcher = w;
    }

    dispose(): void {
        clearTimeout(this.syncTimer);
        clearTimeout(this.restoreTimer);
        this.docWatcher?.dispose();
        this.stopServers();
        for (const s of this.subs) {
            s.dispose();
        }
        this.busyEmitter.dispose();
        this.main?.dispose();
        this.side?.dispose();
    }

    get busy(): boolean {
        return this.building;
    }

    private get live(): boolean {
        return this.main !== undefined || this.side !== undefined;
    }

    /** カーソルに合わせてスクロールするか。ツールバーで切り替えていればそれ、なければ設定の値。 */
    private get following(): boolean {
        return this.followOverride ?? vscode.workspace.getConfiguration('octavo')
            .get<boolean>('previewFollowCursor', true);
    }

    private pushFollow(): void {
        this.main?.follow(this.following);
        this.side?.follow(this.following);
    }

    private toggleFollow(): void {
        this.followOverride = !this.following;
        this.pushFollow();
        if (this.following) {
            this.lastSyncLine = -1;
            this.scheduleSync(0);          // 入れ直したら、いまのカーソルの位置へ
        }
    }

    /** このセッションで選び直していればそれ、なければ設定の値。 */
    private get sideMode(): SideMode {
        return this.sideOverride ?? vscode.workspace.getConfiguration('octavo')
            .get<SideMode>('previewLectureColumn', 'slides');
    }

    /**
     * タイトルバーの「3列目」ボタンを出すかどうか（package.json の when 句が読む）。
     * 出すのは**スライドのある文書のプレビューが開いているとき**だけ。常に出すと
     * VS Code 標準の Markdown プレビューのボタンと並んで、似たものが3つになる。
     */
    private syncContext(): void {
        void vscode.commands.executeCommand('setContext', 'octavo.previewCanChooseColumn',
                                            this.live && this.slideish);
    }

    /** スライドを出す文書か（論文に台本やスライドの列は要らない）。 */
    private get slideish(): boolean {
        const t = this.doc?.targets ?? [];
        return this.doc?.split_slides === true
            || t.some((x) => SLIDE_ORDER.includes(x) || x === 'typst-notes');
    }

    // -- 開き直したとき ---------------------------------------------------
    /**
     * VS Code を開き直す（SSH でつなぎ直すなど）と、プレビューのタブだけが中身なしで戻る。
     * そのタブは閉じ、覚えていた原稿があれば、その原稿を開いてプレビューを組み直す。
     * 原稿が分からない（前の版で開いたタブ）・もうないときは閉じるだけ。
     * 2つの列が別々に戻ってくるので、少し待ってから1回だけ組み直す。
     */
    restore(panel: vscode.WebviewPanel, state: unknown): void {
        const src = (state as { src?: unknown } | undefined)?.src;
        if (typeof src === 'string' && src) {
            this.restoreSrc = src;
        }
        panel.dispose();
        clearTimeout(this.restoreTimer);
        this.restoreTimer = setTimeout(() => void this.reopen(), 500);
    }

    private async reopen(): Promise<void> {
        const src = this.restoreSrc;
        this.restoreSrc = undefined;
        if (!src || this.live) {
            return;
        }
        const uri = resolvePathFromTool(src);
        if (!uri) {
            return;
        }
        try {
            await vscode.workspace.fs.stat(uri);
        } catch {
            return;                                 // 原稿がもうない: 閉じたままにする
        }
        const shown = vscode.window.visibleTextEditors.find((e) => samePath(e.document.uri.fsPath, uri.fsPath));
        await vscode.window.showTextDocument(uri, { viewColumn: shown?.viewColumn ?? vscode.ViewColumn.One });
        await this.open();
    }

    // -- 開く -----------------------------------------------------------
    async open(): Promise<void> {
        const editor = vscode.window.activeTextEditor;
        if (!editor || editor.document.languageId !== 'markdown') {
            void vscode.window.showWarningMessage(
                vscode.l10n.t('Octavo: open the manuscript (.md) first.'));
            return;
        }
        const configUri = await findConfig();
        if (!configUri) {
            void vscode.window.showWarningMessage(
                vscode.l10n.t('No octavo.toml in this workspace.'));
            return;
        }
        this.configUri = configUri;
        const doc = await this.findDocument(editor.document.uri.fsPath);
        if (!doc) {
            void vscode.window.showWarningMessage(vscode.l10n.t(
                'Octavo: {0} is not registered in octavo.toml.',
                editor.document.uri.fsPath));
            return;
        }
        this.doc = doc;
        this.part = this.partAt(editor.selection.active.line + 1);
        this.ensurePanels();
        await this.build();
        this.lastSyncLine = -1;
        this.scheduleSync(0);
    }

    /** 3列目を「スライド / 台本 / 出さない」から選ぶ（2分割と3分割の切り替え）。 */
    async chooseSide(): Promise<void> {
        const items: (vscode.QuickPickItem & { mode: SideMode })[] = [
            { label: vscode.l10n.t('Slides'), mode: 'slides',
              description: vscode.l10n.t('the deck for the session the cursor is in') },
            { label: vscode.l10n.t('Speaker script'), mode: 'notes',
              description: vscode.l10n.t('the same deck on A4 with ::: notes underneath') },
            { label: vscode.l10n.t('Nothing (two columns)'), mode: 'none',
              description: vscode.l10n.t('manuscript and one PDF only') },
        ];
        const picked = await vscode.window.showQuickPick(items,
            { title: vscode.l10n.t('What goes in the third column?') });
        if (!picked) {
            return;
        }
        if (picked.mode !== 'none' && this.doc && !this.slideish) {
            void vscode.window.showInformationMessage(vscode.l10n.t(
                'Octavo: {0} has no slides, so there is nothing for a third column.',
                this.doc.name));
            return;
        }
        this.sideOverride = picked.mode;
        if (!this.live) {
            await this.open();
            return;
        }
        if (this.sideMode === 'none') {
            this.side?.dispose();
            this.side = undefined;
            return;
        }
        this.ensurePanels();
        await this.build({ sideOnly: true });
    }

    /** 開いていれば組み直す（サイドバーで設定を変えたあとなど）。開いていなければ何もしない。 */
    async rebuildIfOpen(): Promise<void> {
        if (this.live) {
            await this.build();
        }
    }

    /** 手で組み直す。 */
    async refresh(): Promise<void> {
        if (!this.live) {
            await this.open();
            return;
        }
        await this.build();
    }

    // -- 文書を引く -----------------------------------------------------
    private async documents(): Promise<DocInfo[]> {
        if (!this.configUri) {
            return [];
        }
        const r = await runCapture(dirOf(this.configUri), ['documents', '--json'], 30000);
        const got = lastJson<DocumentsReport>(r.stdout);
        if (!got) {
            this.log(`[preview] octavo documents --json: ${r.stderr.trim() || r.stdout.trim()}`);
            return [];
        }
        return got.documents;
    }

    private async findDocument(fsPath: string): Promise<DocInfo | undefined> {
        for (const d of await this.documents()) {
            if (samePath(editorPath(d.src), fsPath) || samePath(editorPath(d.appendix), fsPath)) {
                return d;
            }
        }
        return undefined;
    }

    private partAt(line: number): Part | undefined {
        if (!this.doc?.split_slides) {
            return undefined;
        }
        return this.doc.parts.find((p) => line >= p.start_line && line <= p.end_line)
            ?? this.doc.parts[0];
    }

    // -- 何をどの列に ---------------------------------------------------
    private mainTarget(): string | undefined {
        const t = this.doc?.targets ?? [];
        return MAIN_ORDER.find((x) => t.includes(x));
    }

    private sideTarget(): string | undefined {
        if (!this.doc || this.sideMode === 'none' || !this.slideish) {
            return undefined;
        }
        if (this.sideMode === 'notes') {
            // targets になくても --to で指せる（台本は「要るときだけ」でよい）
            return 'typst-notes';
        }
        const t = SLIDE_ORDER.find((x) => this.doc?.targets.includes(x));
        return t && t !== this.mainTarget() ? t : undefined;
    }

    private ensurePanels(): void {
        const main = this.mainTarget();
        if (main && !this.main) {
            this.main = new PdfPanel(this.media, vscode.ViewColumn.Two, 'Octavo',
                                     () => { this.main = undefined; this.syncContext(); this.stopServerIfClosed(); },
                                     () => this.toggleFollow(), (a) => void this.onStale(a), true, this.log);
            this.main.follow(this.following);
        }
        if (this.sideTarget() && !this.side) {
            this.side = new PdfPanel(this.media, vscode.ViewColumn.Three, 'Octavo',
                                     () => { this.side = undefined; this.syncContext(); this.stopServerIfClosed(); },
                                     () => this.toggleFollow(), (a) => void this.onStale(a), true, this.log);
            this.side.follow(this.following);
        }
        this.syncContext();
    }

    // -- 組む -----------------------------------------------------------
    private async build(opt: { sideOnly?: boolean } = {}): Promise<void> {
        if (!this.doc || !this.configUri || !this.live) {
            return;
        }
        if (this.building) {
            this.again = true;          // 走っているあいだの保存は1回にまとめる
            return;
        }
        this.watchDocFolder();
        this.main?.remember(this.doc.src);
        this.side?.remember(this.doc.src);
        this.building = true;
        this.busyEmitter.fire(true);
        try {
            do {
                this.again = false;
                // 2つの列は別々の出力（build/ の別のフォルダー）なので、同時に組む
                // （図・表を書き直すときは、CLI が別の名前に書いてから置き換える）
                const part = this.part?.name ?? this.doc.name;
                await Promise.all([
                    opt.sideOnly ? Promise.resolve()
                        : this.buildInto(this.main, this.doc.name, this.mainTarget()),
                    this.buildInto(this.side, part, this.sideTarget()),
                ]);
                await this.showStale();
            } while (this.again);
        } finally {
            this.building = false;
            this.busyEmitter.fire(false);
        }
    }

    /** 古い分析があれば、開いている列に帯を出す（なければ消す）。 */
    private async showStale(): Promise<void> {
        if (!this.configUri) {
            return;
        }
        const text = staleText(await fetchAnalysis(dirOf(this.configUri)), (names) => {
            this.staleShown = names;
            return names.join('\n') === this.staleHidden;
        });
        this.main?.stale(text);
        this.side?.stale(text);
    }

    /** 帯のボタン: 実行せずに最新と記録する（mark）／次に変わるまで隠す（dismiss）。 */
    private async onStale(action: 'mark' | 'dismiss'): Promise<void> {
        const names = this.staleShown;
        if (action === 'dismiss' || !this.configUri || !names.length) {
            this.staleHidden = names.join('\n');
            this.main?.stale('');
            this.side?.stale('');
            return;
        }
        const r = await runCapture(dirOf(this.configUri), ['analysis', 'mark-fresh', ...names], 30000);
        if (r.code !== 0 && !showIfOldCli(r.stderr + r.stdout)) {
            void vscode.window.showErrorMessage((r.stderr || r.stdout).trim());
        }
        await this.showStale();
    }

    private async buildInto(panel: PdfPanel | undefined, docName: string,
                            target: string | undefined): Promise<void> {
        if (!panel || !target || !this.configUri) {
            return;
        }
        panel.setTitle(`${docName} · ${target}`);
        panel.busy(true);
        const cwd = dirOf(this.configUri);
        // 常駐（octavo preview-server）に頼む。設定で止めてあるか使えなければ、いつもの build を起こす
        const fast = vscode.workspace.getConfiguration('octavo').get<boolean>('previewFast', true);
        if (!fast) {
            this.stopServers();
        }
        const t0 = Date.now();
        const slot = panel === this.side ? 'side' : 'main';
        let got = fast ? await this.previewServer(cwd, slot).build(docName, target) : undefined;
        let how = 'preview-server';
        let r = { stdout: '', stderr: '' };
        if (!got) {
            how = 'build';
            r = await runCapture(cwd, ['build', docName, '--to', target, '--compile', '--json',
                                       '--no-analysis'], 180000);
            got = lastJson<BuildReport>(r.stdout);
        }
        panel.busy(false);
        if (!got) {
            const why = (r.stderr.trim() || r.stdout.trim()).split('\n').slice(-12).join('\n');
            panel.error(why || vscode.l10n.t('octavo build --json returned nothing'));
            return;
        }
        const one = got.results.find((x) => x.compiled) ?? got.results[0];
        if (!one || !one.ok || !one.compiled) {
            const lines = got.results.flatMap((x) => x.report);
            panel.error(lines.slice(-14).join('\n')
                        || vscode.l10n.t('Could not build {0}.', docName));
            return;
        }
        const bytes = await readToolFile(one.compiled);
        if (!bytes) {
            panel.error(vscode.l10n.t('Built it, but could not read {0}.', one.compiled));
            return;
        }
        const name = one.compiled.split(/[\\/]/).pop() ?? docName;
        // 組むのにかかった時間。描くのにかかった時間は、描き終えた webview が足して「出力」に出す
        panel.show(bytes, name, `${name}: ${how} ${((Date.now() - t0) / 1000).toFixed(2)} s`);
        this.shown.set(panel, one.compiled);
    }

    private previewServer(cwd: string, slot: 'main' | 'side'): PreviewServer {
        if (this.serverCwd !== cwd) {
            this.stopServers();
            this.serverCwd = cwd;
        }
        let server = this.servers.get(slot);
        if (!server) {
            server = new PreviewServer(cwd, this.log, (compiled) => void this.reloadShown(compiled));
            this.servers.set(slot, server);
        }
        return server;
    }

    private stopServers(): void {
        for (const s of this.servers.values()) {
            s.dispose();
        }
        this.servers.clear();
    }

    /** 常駐が組んだあとで PDF を書き換えた（入りきらないスライドを分けた）: その PDF の列を読み直す。 */
    private async reloadShown(compiled: string): Promise<void> {
        for (const [panel, path_] of this.shown) {
            if (path_ === compiled) {
                const bytes = await readToolFile(compiled);
                if (bytes) {
                    const name = compiled.split(/[\\/]/).pop() ?? compiled;
                    panel.show(bytes, name, `${name}: preview-server (updated)`);
                }
            }
        }
    }

    private stopServerIfClosed(): void {
        if (!this.live) {
            this.stopServers();
            this.shown.clear();
        }
    }

    // -- きっかけ -------------------------------------------------------
    /** 原稿（と付録）のタブがどこにも残っていなければ、プレビューも閉じる
     *  （設定 octavo.previewCloseWithManuscript で止められる）。 */
    private onTabsChanged(e: vscode.TabChangeEvent): void {
        if (!this.live || !this.doc || e.closed.length === 0) {
            return;
        }
        if (!vscode.workspace.getConfiguration('octavo').get<boolean>('previewCloseWithManuscript', true)) {
            return;
        }
        const mine = (t: vscode.Tab): boolean => {
            const input = t.input;
            if (!(input instanceof vscode.TabInputText)) {
                return false;
            }
            const p = input.uri.fsPath;
            return samePath(editorPath(this.doc?.src), p) || samePath(editorPath(this.doc?.appendix), p);
        };
        if (!e.closed.some(mine)) {
            return;
        }
        const open = vscode.window.tabGroups.all.some((g) => g.tabs.some(mine));
        if (open) {
            return;
        }
        this.main?.dispose();
        this.side?.dispose();
        this.main = undefined;
        this.side = undefined;
        this.syncContext();
    }

    private onSave(saved: vscode.TextDocument): void {
        if (!this.live || !this.doc) {
            return;
        }
        const p = saved.uri.fsPath;
        // 巻き込みで組み直すのはプロジェクトの中のものだけ。関係のないフォルダの
        // .tex を保存しただけで組み直しが走るのは驚きなので、配下かどうかを見る。
        const root = this.configUri ? dirOf(this.configUri) : '';
        const inProject = root !== '' && !path.relative(root, p).startsWith('..');
        const mine = samePath(editorPath(this.doc.src), p)
            || samePath(editorPath(this.doc.appendix), p)
            || (inProject && /\.(bib|qmd|typ|tex|csl|csv)$/i.test(p));
        if (!mine) {
            return;
        }
        this.lastText.set(p, saved.getText());
        this.rebuildFor(p);
    }

    /** 原稿が組み直しの理由のとき。回の区切りが動いているかもしれないので引き直してから組む。 */
    private rebuildFor(p: string): void {
        void (async () => {
            if (samePath(editorPath(this.doc?.src), p)) {
                const fresh = await this.findDocument(p);
                if (fresh) {
                    this.doc = fresh;
                    const line = vscode.window.activeTextEditor?.selection.active.line;
                    this.part = this.partAt((line ?? 0) + 1);
                }
            }
            await this.build();
        })();
    }

    /**
     * 開いている原稿（か付録）が、エディタの保存を通らずに書き換えられた。
     * 中身が最後に組んだときと違えば組み直す。エディタに保存していない変更があれば、
     * ぶつかっていることを知らせる（VS Code はそのときエディタを読み直さない）。
     */
    private async onDiskChange(uri: vscode.Uri): Promise<void> {
        if (!this.live || !this.doc) {
            return;
        }
        const p = uri.fsPath;
        if (!(samePath(editorPath(this.doc.src), p) || samePath(editorPath(this.doc.appendix), p))) {
            return;
        }
        let text: string;
        try {
            text = Buffer.from(await vscode.workspace.fs.readFile(uri)).toString('utf8');
        } catch {
            return;
        }
        if (this.lastText.get(p) === text) {
            return;
        }
        this.lastText.set(p, text);
        this.rebuildFor(p);
        const open = vscode.workspace.textDocuments.find((d) => samePath(d.uri.fsPath, p));
        if (open && !open.isDirty && open.getText() !== text) {
            // 保存していない変更はないのに、エディタがディスクの中身を読み直していない
            // （ファイルの監視が届かない環境がある）。読み直しても失うものはない
            await reloadFromDisk(open, text);
            return;
        }
        if (open?.isDirty) {
            const compare = vscode.l10n.t('Compare');
            const disk = vscode.l10n.t('Use the file on disk');
            const pick = await vscode.window.showWarningMessage(vscode.l10n.t(
                '{0} was changed on disk (by an AI assistant or another tool) while it has unsaved edits here. The preview shows the file on disk.',
                path.basename(p)), compare, disk);
            if (pick) {
                await vscode.window.showTextDocument(open, { preview: false });
                await vscode.commands.executeCommand(pick === compare
                    ? 'workbench.files.action.compareWithSaved' : 'workbench.action.files.revert');
            }
        }
    }

    private onCursor(e: vscode.TextEditorSelectionChangeEvent): void {
        if (!this.live || !this.doc) {
            return;
        }
        if (!samePath(editorPath(this.doc.src), e.textEditor.document.uri.fsPath)) {
            return;
        }
        const line = e.selections[0].active.line;
        const part = this.partAt(line + 1);
        if (this.doc.split_slides && this.side && part && part.name !== this.part?.name) {
            // 別の回に移った: 3列目をその回のスライドに差し替え、組めたらその位置へ
            this.part = part;
            void this.build({ sideOnly: true }).then(() => {
                this.lastSyncLine = -1;
                this.scheduleSync(0);
            });
            return;
        }
        this.scheduleSync(150);
    }

    // -- カーソルに合わせてスクロール ------------------------------------
    /** 少し待ってから合わせる（矢印キーを押しっぱなしにしたときに追いかけ続けないように）。 */
    private scheduleSync(wait: number): void {
        clearTimeout(this.syncTimer);
        this.syncTimer = setTimeout(() => this.syncNow(), wait);
    }

    private syncNow(): void {
        const editor = vscode.window.activeTextEditor;
        if (!this.live || !this.doc || !this.following || !editor
                || !samePath(editorPath(this.doc.src), editor.document.uri.fsPath)) {
            return;
        }
        const line = editor.selection.active.line;
        if (line === this.lastSyncLine) {
            return;                         // 同じ行の中で動いただけなら、画面は動かさない
        }
        this.lastSyncLine = line;
        const needles = syncNeedles(editor.document, line);
        const last = Math.max(1, editor.document.lineCount - 1);
        this.main?.sync(needles, line / last);
        if (this.side) {
            // 3列目は「その回」の中での位置の割合
            const p = this.partAt(line + 1);
            const span = p ? Math.max(1, p.end_line - p.start_line) : last;
            const within = p ? (line + 1 - p.start_line) / span : line / last;
            this.side.sync(needles, within);
        }
    }
}

const TEXT_HOLE = '\u0000';

/** Markdown の1行から、PDF の中で探す文字列を作る（記号・リンク・属性・{{値}} を除く）。 */
export function plainText(line: string): string {
    const s = line
        .replace(/<!--.*?-->/g, ' ')
        .replace(/\{\{[^}]*\}\}/g, TEXT_HOLE)                 // 値は組むと変わる。そこで切る
        .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
        .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
        .replace(/\{[#.=][^}]*\}/g, ' ')
        .replace(/^[\s>#*+:\-]+/, '')
        .replace(/^\d+[.)]\s+/, '')
        .replace(/[*_`~$\\]/g, '');
    // いちばん長い断片の頭だけを使う（折り返しで行が分かれても頭は同じ行にある）
    const longest = s.split(TEXT_HOLE).map((x) => x.trim()).sort((a, b) => b.length - a.length)[0] ?? '';
    return longest.slice(0, 14);
}

/** カーソルの行 → 探す文字列の候補（その行の頭、なければ直前の見出し）。 */
export function syncNeedles(doc: vscode.TextDocument, line: number): string[] {
    const out: string[] = [];
    const here = plainText(doc.lineAt(line).text);
    if (here.length >= 3) {
        out.push(here);
    }
    let fence = false;
    for (let i = line; i >= 0; i--) {
        const t = doc.lineAt(i).text;
        if (/^\s*(```|~~~)/.test(t)) {
            fence = !fence;
            continue;
        }
        if (!fence && /^#{1,6}\s+\S/.test(t)) {
            const h = plainText(t);
            if (h.length >= 3 && !out.includes(h)) {
                out.push(h);
            }
            break;
        }
    }
    return out;
}

/**
 * 帯の文。古いものがなければ空。hidden(並び) が true なら（利用者が隠した並びと同じ）空。
 * 手動実行の分析だけが古いなら、実行は利用者が決めることなので言い方を変える。
 */
export function staleText(report: AnalysisReport | undefined,
                          hidden: (names: string[]) => boolean): string {
    const units = (report?.units ?? []).filter((u) => u.exists && u.stale);
    const names = units.map((u) => u.key);
    if (!names.length || hidden(names)) {
        return '';
    }
    const short = names.map((n) => n.split('/').pop()).join(', ');
    return units.every((u) => u.manual)
        ? vscode.l10n.t('A manually run analysis has changed since it last ran ({0}). It runs only when you choose.', short)
        : vscode.l10n.t('The analysis is out of date ({0}), so the numbers, figures and tables may be old.', short);
}

/**
 * 保存していない変更のないエディタを、ディスクの中身に読み直す。まず URI を渡して
 * 「元に戻す」を実行し、まだ違えば、そのエディタを一度前に出して実行してから元の
 * エディタに戻す。
 */
async function reloadFromDisk(doc: vscode.TextDocument, disk: string): Promise<void> {
    try {
        await vscode.commands.executeCommand('workbench.action.files.revert', doc.uri);
    } catch {
        // URI を受け取らない版では、下で前に出してから実行する
    }
    if (doc.isDirty || doc.getText() === disk) {
        return;
    }
    const before = vscode.window.activeTextEditor;
    await vscode.window.showTextDocument(doc, { preview: false, preserveFocus: false });
    await vscode.commands.executeCommand('workbench.action.files.revert');
    if (before && before.document !== doc) {
        await vscode.window.showTextDocument(before.document,
            { viewColumn: before.viewColumn, preserveFocus: false });
    }
}
