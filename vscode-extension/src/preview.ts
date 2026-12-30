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
import { LARGEST, delta, shifted } from './pdfDelta';
import { dirOf, findConfig, readToolFile, resolvePathFromTool, runCapture, spawnTool } from './runner';
import * as cp from 'child_process';
import { neededTools, offerTool } from './needs';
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
    // 形式ごとに、その PDF に載らない囲みの行範囲 [開き, 閉じ]（1 始まり）。CLI が決める
    hidden: Record<string, number[][]>;
}

export interface DocumentsReport { root: string; config: string | null; documents: DocInfo[] }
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
    private readonly pages = new Map<number, (p: Pages) => void>();
    /** 語を直しただけの頼み（quick）の返事を待つもの */
    private readonly asked = new Map<number, (made: boolean) => void>();

    constructor(private readonly cwd: string, private readonly log: (s: string) => void,
                private readonly onUpdated: (compiled: string, lines?: number[][]) => void) {}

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
            for (const done of this.asked.values()) {
                done(false);
            }
            this.asked.clear();
            this.held = undefined;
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
            let msg: { id?: number; event?: string; compiled?: string; error?: string;
                       lines?: number[][] } & Partial<BuildReport>;
            try {
                msg = JSON.parse(line);
            } catch {
                continue;
            }
            if (msg.event === 'pages') {
                const p = msg as unknown as Omit<Pages, 'packed'> & { id: number; packed: string };
                this.pages.get(p.id)?.({ ...p, packed: new Uint8Array(Buffer.from(p.packed, 'base64')) });
                continue;
            }
            if (msg.event === 'updated') {
                if (msg.compiled) {
                    this.onUpdated(msg.compiled, msg.lines ?? undefined);
                }
                continue;
            }
            if (msg.id !== undefined && this.asked.has(msg.id)) {
                if ((msg as { held?: boolean }).held === false) {
                    this.held = undefined;           // 控えが食い違った: 次は全文を渡す
                }
                this.asked.get(msg.id)?.((msg as { quick?: boolean }).quick === true);
                this.asked.delete(msg.id);
                this.pages.delete(msg.id);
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

    /** texts: まだ保存していない原稿（パス -> 中身）。それで組めたときだけ、答えに draft: true が付く。 */
    build(doc: string, to: string, draft?: Draft, near?: Near,
          onPages?: (p: Pages) => void, settled = false, known?: number): Promise<BuildReport & { draft?: boolean } | undefined> {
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
            if (near && onPages) {
                this.pages.set(id, onPages);
            }
            this.waiting.set(id, (r) => { clearTimeout(timer); this.pages.delete(id); resolve(r); });
            // settled: もう近道で見えている文章なので、スライドを切り直してから答えてよい
            // yields: 書いている途中の文章で組むのは、次の打鍵が来たら途中でやめてよい
            child.stdin?.write(JSON.stringify({ id, doc, to, ...this.whole(draft), near, known, yields: draft ? true : undefined, settled: settled || undefined }) + '\n');
        });
    }

    /** 最後に渡した文章。次は、そこから打った分だけを渡す（長い原稿を打つたびに渡すと、それだけで数ミリ秒かかる） */
    private held?: { path: string; text: string; n: number };
    private texts = 0;

    private whole(draft: Draft | undefined): object {
        if (!draft) {
            return {};
        }
        this.held = { path: draft.path, text: draft.text, n: ++this.texts };
        return { texts: { [draft.path]: draft.text }, n: this.held.n };
    }

    private typed(draft: Draft | undefined): object {
        const last = this.held;
        if (!draft || last?.path !== draft.path) {
            return this.whole(draft);
        }
        const [a, b] = [last.text, draft.text];
        const most = Math.min(a.length, b.length);
        let at = 0;
        while (at < most && a.charCodeAt(at) === b.charCodeAt(at)) { at++; }
        let end = 0;
        while (end < most - at && a.charCodeAt(a.length - 1 - end) === b.charCodeAt(b.length - 1 - end)) { end++; }
        // 絵文字などの、2 つで 1 字の途中では切らない
        const low = (s: string, i: number): boolean => i < s.length && (s.charCodeAt(i) & 0xfc00) === 0xdc00;
        if (low(a, at) || low(b, at)) { at--; }
        if (end && (low(a, a.length - end) || low(b, b.length - end))) { end--; }
        this.held = { path: draft.path, text: b, n: ++this.texts };
        return { edit: { path: draft.path, base: last.n, n: this.held.n, at, cut: a.length - end - at, add: b.slice(at, b.length - end) } };
    }

    /** 語を直しただけなら、見えている頁だけをすぐに（数ミリ秒で）作ってもらう。作れなければ false。
     *  draft が無ければ、見えている頁のまま（次の差のもと）。 */
    quick(doc: string, to: string, draft: Draft | undefined, near: Near, known: number | undefined, onPages: (p: Pages) => void): Promise<boolean> {
        const child = this.child;
        if (!child?.stdin || child.exitCode !== null) {
            return Promise.resolve(false);
        }
        const id = this.next++;
        return new Promise((resolve) => {
            this.pages.set(id, onPages);
            this.asked.set(id, resolve);
            child.stdin?.write(JSON.stringify({ id, doc, to, ...this.typed(draft), near, known, quick: true }) + '\n');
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

/** 画面に見えている頁（1 から）と、その PDF の頁数。長い文書では、これを先に組んでもらう */
interface Near { from: number; to: number; pages: number; }
/** 先に届く頁だけの PDF。base があれば、画面が持っている base 番との差（parts は [元の位置, 長さ]、位置 -1 は packed から）と、
 *  描き直す帯（頁 -> 上端から下端までの割合）。packed は縮めてある（deflate）。作るのは rust/src/quick.rs の news。 */
interface Pages {
    from: number; pages: number; seq: number; size: number; packed: Uint8Array;
    base?: number; parts?: [number, number][]; bands?: Record<string, [number, number]>;
}
/** 見えている頁が正しいとき、まるごとの PDF に差し替えるまでの、手の止まり */
const WHOLE_AFTER = 1500;
/** これより短い文書は、まるごとでも十分に速い */
const NEAR_FROM = 20;

/** 保存していない原稿 */
interface Draft { path: string; text: string; /** 近道で映せなかった列だけ、すぐに */ early?: boolean; }
/** 控えに、どの文章のものかを添える（計測のときだけ: tools/vscode_ssh_test.py） */
const which = (d?: Draft): string => d && process.env.OCTAVO_PREVIEW_LOG === 'all' ? ` #${d.text.length}` : '';

const frontMatter = (text: string): string => /^---\r?\n[\s\S]*?\n(---|\.\.\.)\s*?\n/.exec(text)?.[0] ?? '';

// --------------------------------------------------------------------- 表示
/** PDF を1つ映す webview。中身の差し替えでスクロール位置は保つ。 */
/** ビューアが知らせてくる今の様子（エディタ上部のボタン・ステータスバーが使う。viewerControls.ts）。 */
export interface ViewerState {
    page: number;
    pageCount: number;
    /** 画面に出ている最初と最後の頁 */
    first?: number;
    last?: number;
    labels: string[] | null;
    zoom: number;
    fit: string | null;
    outline: { title: string; level: number; page: number | null }[];
    back: boolean;
    forward: boolean;
}

export class PdfPanel {
    /** 最後に前に出たビューア（エディタ上部のボタンは、ほかの列にいるあいだも出ているので、
     *  前に出ていなくてもこれに効く。閉じたら残りの一つ） */
    static active: PdfPanel | undefined;
    private static readonly all = new Set<PdfPanel>();
    /** 組んでいる最中のビューア */
    static readonly busyPanels = new Set<PdfPanel>();
    private static readonly changedEmitter = new vscode.EventEmitter<void>();
    /** どれかのビューアの様子・前後・組んでいるかが変わった */
    static readonly onChanged = PdfPanel.changedEmitter.event;

    readonly panel: vscode.WebviewPanel;
    readonly state: ViewerState = { page: 1, pageCount: 0, labels: null, zoom: 100, fit: null, outline: [],
                                    back: false, forward: false };
    /** カーソルに合わせて動くか（原稿の無い PDF のエディタでは undefined） */
    following: boolean | undefined;
    private ready = false;
    private queued: unknown[] = [];
    /** 画面に送った最後の PDF（次は、これとの差だけを送る） */
    private shown?: { id: number; data: Uint8Array };
    private sends = 0;
    private resend?: () => void;
    private sending?: { at: number; size: number; sent: number };
    /** 画面が最後に受け取った、見えている頁だけの PDF の番号（次はこれとの差が来る） */
    known?: number;
    private told = 0;
    /** 最後に送った「ここへ」（新しい PDF を読み終えたら送り直す） */
    private lastSync?: { type: string; needles: string[]; ratio: number; at?: { page: number; y: number } };

    /** place: 新しく開く列、または VS Code が渡した画面（PDF のエディタ、pdfView.ts）。
     *  原稿のないとき（PDF のエディタ）は「カーソルに合わせる」のボタンを出さない。 */
    constructor(private readonly media: vscode.Uri, place: vscode.ViewColumn | vscode.WebviewPanel,
                title: string, onDispose: () => void, readonly toggleFollow: () => void,
                onStale: (action: 'mark' | 'dismiss') => void, followable = true,
                log?: (s: string) => void) {
        this.following = followable ? false : undefined;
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
        if (this.panel.viewType === 'octavo.preview') {
            this.panel.iconPath = vscode.Uri.joinPath(media, 'icon.png');      // the tab (a restored one too)
        }
        this.panel.webview.html = this.html();
        // 前に出たビューアを覚える（エディタ上部のボタンとステータスバーは、それに効く）
        const focus = () => {
            if (this.panel.active || !PdfPanel.active) {
                PdfPanel.active = this;
            }
            PdfPanel.changedEmitter.fire();
        };
        PdfPanel.all.add(this);
        this.panel.onDidChangeViewState(focus);
        focus();
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        this.panel.webview.onDidReceiveMessage((m: any) => {
            if (m?.type === 'view' && m.labels !== undefined && this.lastSync) {
                // 新しい PDF を並べ終えた（labels が付くのはそのときだけ）。読み込み中に届いた
                // 「ここへ」はビューアが捨てていることがあるので、最後のものを送り直す
                this.post(this.lastSync);
            }
            // ビューアの様子（Refolio の pdfView.ts と同じ受け取り方）
            if (m?.type === 'view') {
                this.state.page = Number(m.page) || 1;
                this.state.pageCount = Number(m.pageCount) || 0;
                this.state.first = Number(m.first) || undefined;
                this.state.last = Number(m.last) || undefined;
                this.state.zoom = Number(m.zoom) || 100;
                this.state.fit = typeof m.fit === 'string' ? m.fit : null;
                if (Array.isArray(m.labels) || m.labels === null) {
                    this.state.labels = m.labels;
                }
                focus();
                return;
            }
            if (m?.type === 'outline' && Array.isArray(m.items)) {
                this.state.outline = m.items;
                focus();
                return;
            }
            if (m?.type === 'history') {
                this.state.back = !!m.back;
                this.state.forward = !!m.forward;
                focus();
                return;
            }
            if (m?.type === 'askPage') {
                void vscode.commands.executeCommand('octavo.pdf.goToPage');
                return;
            }
            if (m?.type === 'pagesShown' && typeof m.text === 'string') {
                // 打つたびに来るので、控えは 1 秒に 1 つまで
                if (Date.now() - this.told > 1000 || process.env.OCTAVO_PREVIEW_LOG === 'all') {
                    this.told = Date.now();
                    // 描いた時刻は画面のほうの時計（計測では同じ機械）
                    log?.(`[preview] ${m.text}, on screen after ${Date.now() - Number(m.at)} ms`
                        + (process.env.OCTAVO_PREVIEW_LOG === 'all' ? ` @${m.drawn}` : ''));
                }
                return;
            }
            if (m?.type === 'pagesUnknown') {
                this.known = undefined;            // 差のもとを画面が持っていない。次は全部を送る（いまのは、まるごとの PDF が来る）
                return;
            }
            if (m?.type === 'timing' && typeof m.text === 'string') {
                // 「shown in」は届いてから。送り始めてからの時間も出す（SSH の先では、送る時間のほうが長い）
                const s = this.sending;
                log?.(`[preview] ${m.text}` + (s ? `; sent ${s.sent} of ${s.size} KB, on screen after ${Date.now() - s.at} ms` : ''));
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
                this.toggleFollow();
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
            if (m?.type === 'resend') {
                // 差分のもとになる PDF を画面が持っていなかった: まるごと送り直す
                const again = this.resend;
                this.shown = undefined;
                again?.();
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
        this.panel.onDidDispose(() => {
            PdfPanel.busyPanels.delete(this);
            PdfPanel.all.delete(this);
            if (PdfPanel.active === this) {
                PdfPanel.active = [...PdfPanel.all].pop();
            }
            PdfPanel.changedEmitter.fire();
            onDispose();
        });
    }

    /** エディタ上部のボタンから: ビューアへの頼み（zoom・history・thumbnails・goToPage・goToOutline）。 */
    send(msg: unknown): void {
        this.post(msg);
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
        if (this.following !== undefined) {
            this.following = on;
            PdfPanel.changedEmitter.fire();
        }
        this.post({ type: 'follow', on });
    }

    /** 原稿のカーソルの位置へ。needles は PDF の文字から探す文字列（先に出てくるものから）、
     *  ratio は文書の中の割合（探して見つからないときの代わり）。 */
    sync(needles: string[], ratio: number, place?: number[]): void {
        // place = [行, 頁（1 始まり）, 頁の上からの割合]: 組んだときに分かった本当の位置。あれば探さずにそこへ
        this.lastSync = place
            ? { type: 'sync', needles, ratio, at: { page: place[1] - 1, y: place[2] } }
            : { type: 'sync', needles, ratio };
        this.post(this.lastSync);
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
        // 印はステータスバーに（viewerControls.ts。短い組み直しでは出さない）
        if (on) {
            PdfPanel.busyPanels.add(this);
        } else {
            PdfPanel.busyPanels.delete(this);
        }
        PdfPanel.changedEmitter.fire();
    }

    /** PDF の中身を渡す。ただの Uint8Array に写して送る: 型付き配列は postMessage で
     *  JSON にならずにバイト列のまま渡るので、base64 より速い（5 MB で数ミリ秒と約 30 ミリ秒）。
     *  Node の Buffer をそのまま渡すと、SSH などでつないだ VS Code では JSON の {type, data} になり、
     *  空の PDF が届いた（Buffer はプールの一部を指すことがあるので、写しにする）。
     *  前に送った PDF があれば、変わったところだけを送る（pdfDelta.ts）。 */
    show(bytes: Uint8Array, label: string, timing?: string): void {
        const data = new Uint8Array(bytes);
        const last = this.shown;
        // 頁が増えると、中の番号がみなずれる: 物ごとの差では丸ごとになるので、細かく比べる
        const d = this.ready && last ? delta(last.data, data) ?? shifted(last.data, data) : undefined;
        const id = ++this.sends;
        this.resend = () => this.show(data, label, timing);
        this.sending = { at: Date.now(), size: Math.ceil(data.length / 1000),
                         sent: Math.ceil((d ? d.fresh.length : data.length) / 1000) };
        if (d && last) {
            this.post({ type: 'pdfParts', label, timing, id, base: last.id, size: data.length, parts: d.parts, fresh: d.fresh });
        } else {
            this.post({ type: 'pdf', label, timing, id, data });
        }
        this.shown = data.length <= LARGEST ? { id, data } : undefined;
    }

    /** 画面に見えている頁。 */
    get onScreen(): Near | undefined {
        const s = this.state;
        return this.ready && s.pageCount && s.first && s.last ? { from: s.first, to: s.last, pages: s.pageCount } : undefined;
    }

    /** 長い文書で、先に組んでほしい頁。 */
    get visible(): Near | undefined {
        return this.state.pageCount >= NEAR_FROM ? this.onScreen : undefined;
    }

    /** 見えている頁だけを先に差し替える（続けてまるごとの PDF が来る）。prime: 描かずに、次の差のもととして持っておくだけ */
    showPages(p: Pages, timing: string, prime = false): void {
        this.known = p.seq;
        this.post({ type: 'pages', prime, from: p.from, pages: p.pages, id: p.seq, base: p.base, size: p.size, parts: p.parts,
                    bands: p.bands, packed: p.packed, at: Date.now(), timing: `${timing}; sent ${Math.ceil(p.packed.length / 1000)} KB` });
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
        // ビューアは PDFium の WebAssembly を blob の module worker で動かす。script-src に nonce と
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
<div id="bar" style="display:none">
  <span id="label"></span>
  <button id="thumbs" title="${vscode.l10n.t('Page thumbnails')}">▤</button>
  <span id="spacer"></span>
  <button id="back" title="${vscode.l10n.t('Back (Alt+Left)')}" disabled>←</button>
  <button id="forward" title="${vscode.l10n.t('Forward (Alt+Right)')}" disabled>→</button>
  <button id="follow" style="display:none">⇅</button>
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

/** 2つの言語の原稿を並べるときの、PDF の置き方。 */
export interface PairView {
    docs: [DocInfo, DocInfo];
    /** PDF の列（2つまで）。'active' は、最後に触った原稿のもの */
    pdfs: { doc: DocInfo | 'active'; column: number }[];
    /** from の原稿の行に当たる、to の原稿の行（どちらも 0 始まり） */
    match(from: DocInfo, to: DocInfo, line: number): number | undefined;
}

// --------------------------------------------------------------------- 本体
export class PreviewManager implements vscode.Disposable {
    private main?: PdfPanel;
    /** 帯に出している古い分析と、利用者が「隠す」を押したときの並び（同じ並びなら出さない） */
    private staleShown: string[] = [];
    private staleHidden = '';
    private side?: PdfPanel;
    private doc?: DocInfo;
    /** 2つの言語の原稿を並べているあいだ、その2つと、PDF の置き方（bothLanguages.ts が決める） */
    private pair?: PairView;
    private configUri?: vscode.Uri;
    private sideOverride?: SideMode;
    private part?: Part;
    private building = false;
    private again = false;
    /** 組んでいるあいだに来た頼みが、どれも3列目だけだったか（1つでも全体なら、次の周は全体を組む） */
    private againSideOnly = true;
    /** いま走っている組版（終わるのを待てるように） */
    private running: Promise<void> = Promise.resolve();
    /** 3列目を別の回に組み直している最中（そのあいだ3列目には位置を送らない） */
    private sideSwitching = false;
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
    // 列ごとの「原稿の行 → PDF の位置」[行, 頁, 割合]（常駐の Rust octavo が組んだときだけ）
    private readonly places = new Map<PdfPanel, number[][]>();
    private restoreTimer?: NodeJS.Timeout;
    /** 原稿ごとに、最後に組んだときの中身（保存で組んだあと、同じ中身で二度組まない） */
    private readonly lastText = new Map<string, string>();
    /** 原稿ごとに、エディタが最後に保存した時刻 */
    private readonly savedAt = new Map<string, number>();
    /** 保存を待たずに組むもの（自動保存、autoSave.ts）: 次に組むもの・組んでいるもの・画面に出たもの */
    private draftNext?: Draft;
    private draftNow?: Draft;
    private draftShown?: Draft;
    /** 列ごとに、近道（quick）で最後に映した文章とその時刻 */
    /** 手が止まるのを待っている、まるごとの PDF */
    private readonly whole = new Map<PdfPanel, { timer: NodeJS.Timeout; show: () => void }>();
    private readonly readied = new WeakMap<PdfPanel, string>();
    private readyTimer?: NodeJS.Timeout;
    private readonly quickly = new WeakMap<PdfPanel, Draft & { at: number }>();
    private readonly busyEmitter = new vscode.EventEmitter<boolean>();
    /** 組んでいるあいだ true。回ごとの配布資料の更新は、これが false になるまで待つ
     *  （同じ build/pdf/<名前>.typ を書くので、同時には実行しない）。 */
    readonly onBusy = this.busyEmitter.event;

    constructor(context: vscode.ExtensionContext,
                private readonly log: (s: string) => void,
                private readonly output?: vscode.OutputChannel) {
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
            PdfPanel.onChanged(() => this.readySoon()),
            vscode.workspace.onDidChangeConfiguration((e) => { if (e.affectsConfiguration('octavo.previewAutoSave')) this.readySoon(); }),
            vscode.window.onDidChangeActiveTextEditor((e) => void this.onActive(e)),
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
        void vscode.commands.executeCommand('setContext', 'octavo.previewOpen', this.live);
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
        this.remember();
        this.ensurePanels();
        await this.build();
        this.lastSyncLine = -1;
        this.scheduleSync(0);
    }

    /** 2つの言語の原稿を並べたときのプレビュー（3列目に1つ。bothLanguages.ts）。 */
    async openPair(pair: PairView, first: DocInfo): Promise<void> {
        this.configUri = await findConfig();
        this.pair = pair;
        this.doc = first;
        this.part = undefined;
        this.remember();
        this.ensurePanels();
        await this.build();
        this.lastSyncLine = -1;
        this.scheduleSync(0);
    }

    /** 並べるのをやめる。残った原稿があれば、そのプレビューとして続ける。 */
    endPair(rest?: DocInfo): void {
        const other = this.pair && rest;
        this.pair = undefined;
        if (!rest) {
            this.closePanels();
        }
        this.side?.dispose();                        // もう片方の PDF
        this.side = undefined;
        if (other && this.live) {
            this.doc = rest;
            void this.build();
        }
    }

    /** いまの中身を「最後に組んだもの」として覚える（開いた直後に届くファイルの知らせを、書き換えと取らない）。 */
    private remember(): void {
        const p = editorPath(this.doc?.src);
        const open = vscode.workspace.textDocuments.find((d) => samePath(d.uri.fsPath, p));
        if (open && !open.isDirty) {
            this.lastText.set(open.uri.fsPath, open.getText());
        }
    }

    closePanels(): void {
        this.pair = undefined;
        this.main?.dispose();
        this.side?.dispose();
        this.main = undefined;
        this.side = undefined;
        this.syncContext();
    }

    /** 並べているとき、もう片方の原稿に移ったら、その PDF に替える。 */
    private async onActive(e: vscode.TextEditor | undefined): Promise<void> {
        const p = e?.document.uri.fsPath;
        const next = p && this.live ? this.pair?.docs.find((d) => samePath(editorPath(d.src), p)) : undefined;
        if (!next || next.name === this.doc?.name) {
            return;
        }
        this.doc = next;
        this.part = undefined;
        this.remember();
        if (!this.pair?.pdfs.some((x) => x.doc === 'active')) {
            this.lastSyncLine = -1;                  // どちらの PDF も出ている。位置だけ合わせる
            this.scheduleSync(0);
            return;
        }
        for (const panel of [this.main, this.side]) {
            if (panel && this.pairDoc(panel) === next) this.places.delete(panel);
        }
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
        const parts = this.doc.parts;
        return parts.find((p) => line >= p.start_line && line <= p.end_line)
            ?? (parts.length && line > parts[parts.length - 1].end_line ? parts[parts.length - 1] : parts[0]);
    }

    // -- 何をどの列に ---------------------------------------------------
    private mainTarget(): string | undefined {
        const t = this.doc?.targets ?? [];
        return MAIN_ORDER.find((x) => t.includes(x));
    }

    /** 並べているとき、その列の PDF はどちらの原稿のものか。 */
    private pairDoc(panel: PdfPanel | undefined): DocInfo | undefined {
        const at = this.pair?.pdfs[panel && panel === this.side ? 1 : 0]?.doc;
        return at === 'active' ? this.doc : at;
    }

    private pairTarget(doc: DocInfo | undefined): string | undefined {
        return [...MAIN_ORDER, ...SLIDE_ORDER].find((x) => doc?.targets.includes(x));
    }

    private sideTarget(): string | undefined {
        if (!this.doc || this.pair || this.sideMode === 'none' || !this.slideish) {
            return undefined;
        }
        if (this.sideMode === 'notes') {
            // targets になくても --to で指せる（台本は「要るときだけ」でよい）
            return 'typst-notes';
        }
        const t = SLIDE_ORDER.find((x) => this.doc?.targets.includes(x));
        return t && t !== this.mainTarget() ? t : undefined;
    }

    /** ビューアの列が閉じた。残りが原稿と PDF の 2 列なら、幅を半分ずつにする（VS Code 任せだと、閉じる前の幅が
     *  ぴったり同じときだけ均等になり、少しでも違えば、空いた分が全部となりの列へ行く）。 */
    private columnClosed(): void {
        this.syncContext();
        this.stopServerIfClosed();
        if (!this.main && !this.side) {
            return;
        }
        const before = vscode.window.tabGroups.all.length;
        const gone = vscode.window.tabGroups.onDidChangeTabGroups((e) => {
            if (e.closed.length) {
                even();
            }
        });
        const timer = setTimeout(() => gone.dispose(), 1000);
        const even = (): void => {
            clearTimeout(timer);
            gone.dispose();
            if (vscode.window.tabGroups.all.length === 2 && (this.main || this.side)) {
                void vscode.commands.executeCommand('workbench.action.evenEditorWidths');
            }
        };
        if (before === 2) {                          // 列はもう消えている
            even();
        }
    }

    private ensurePanels(): void {
        if (this.pair) {
            const [first, second] = this.pair.pdfs;
            const make = (column: number, gone: () => void): PdfPanel => {
                const panel = new PdfPanel(this.media, column, 'Octavo', () => { gone(); this.columnClosed(); },
                                           () => this.toggleFollow(), (a) => void this.onStale(a), true, this.log);
                panel.follow(this.following);
                return panel;
            };
            if (first && !this.main) this.main = make(first.column, () => { this.main = undefined; });
            if (second && !this.side) this.side = make(second.column, () => { this.side = undefined; });
            this.syncContext();
            return;
        }
        const main = this.mainTarget();
        if (main && !this.main) {
            this.main = new PdfPanel(this.media, vscode.ViewColumn.Two, 'Octavo',
                                     () => { if (this.main) this.wait(this.main, undefined); this.main = undefined; this.columnClosed(); },
                                     () => this.toggleFollow(), (a) => void this.onStale(a), true, this.log);
            this.main.follow(this.following);
        }
        if (this.sideTarget() && !this.side) {
            this.side = new PdfPanel(this.media, vscode.ViewColumn.Three, 'Octavo',
                                     () => { if (this.side) this.wait(this.side, undefined); this.side = undefined; this.columnClosed(); },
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
            // 走っているあいだの頼みは1回にまとめる。呼んだ側は、その周が終わるまで待てる
            this.againSideOnly = this.again ? this.againSideOnly && !!opt.sideOnly : !!opt.sideOnly;
            this.again = true;
            return this.running;
        }
        this.running = this.buildLoop(!!opt.sideOnly);
        return this.running;
    }

    private async buildLoop(firstSideOnly: boolean): Promise<void> {
        if (!this.doc || !this.configUri) {
            return;
        }
        let sideOnly = firstSideOnly;
        this.watchDocFolder();
        this.main?.remember(this.doc.src);
        this.side?.remember(this.doc.src);
        this.building = true;
        this.busyEmitter.fire(true);
        try {
            do {
                this.again = false;
                this.againSideOnly = true;
                // 2つの列は別々の出力（build/ の別のフォルダー）なので、同時に組む
                // （図・表を書き直すときは、CLI が別の名前に書いてから置き換える）
                const part = this.part?.name ?? this.doc.name;
                const draft = this.draftNow = this.draftNext;
                this.draftNext = undefined;
                this.draftShown = undefined;
                if (draft) {
                    const made = await Promise.all([this.draftInto(this.main, this.doc.name, this.mainTarget(), draft),
                                                    this.draftInto(this.side, part, this.sideTarget(), draft)]);
                    this.draftShown = made.every(Boolean) ? draft : undefined;
                    this.draftNow = undefined;
                    sideOnly = this.againSideOnly;
                    continue;
                }
                await Promise.all(this.pair ? [this.main, this.side].map((panel) => {
                    const doc = this.pairDoc(panel);
                    return doc ? this.buildInto(panel, doc.name, this.pairTarget(doc)) : Promise.resolve();
                }) : [
                    sideOnly ? Promise.resolve()
                        : this.buildInto(this.main, this.doc.name, this.mainTarget()),
                    this.buildInto(this.side, part, this.sideTarget()),
                ]);
                await this.showStale();
                sideOnly = this.againSideOnly;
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

    /** 保存していない文章で組んで見せる。書きかけで組めないときは、前の PDF のままにして false。 */
    private async draftInto(panel: PdfPanel | undefined, docName: string, target: string | undefined, draft: Draft): Promise<boolean> {
        if (!panel || !target || !this.configUri) {
            return true;
        }
        const t0 = Date.now();
        // もう近道で見えている文章なら、見えている頁を先に、とは頼まない。頼まないときも、近道の用意のために知らせる
        const seen = this.quickly.get(panel);
        const settled = seen?.path === draft.path && seen.text === draft.text;
        if (settled && draft.early) {
            return false;                            // この列はもう映っている。全体は手が止まってから
        }
        const near = settled ? undefined : panel.visible;
        const got = await this.previewServer(dirOf(this.configUri), panel === this.side ? 'side' : 'main')
            .build(docName, target, draft, near, (p) => {
                this.quickly.set(panel, { ...draft, at: Date.now() });
                this.pagesFirst(panel, docName, t0, p, draft);
            }, settled, panel.known);
        const one = got?.draft ? got.results.find((x) => x.compiled) : undefined;
        const bytes = one?.ok && one.compiled ? await readToolFile(one.compiled) : undefined;
        if (!one?.compiled || !bytes) {
            return false;
        }
        // 読んでいるあいだに、その先の文章がもう見えている: 戻さない（手が止まれば、また全体を組む）
        const newer = this.quickly.get(panel);
        if (newer && newer.at > t0 && newer.text !== draft.text) {
            return false;
        }
        const name = one.compiled.split(/[\\/]/).pop() ?? docName;
        const took = `${name}: preview-server (before saving)${which(draft)} ${((Date.now() - t0) / 1000).toFixed(2)} s`;
        const show = (): void => panel.show(bytes, name, took);
        // 見えている頁がもうこの文章なら、まるごとの PDF は急がない: 送るにも開き直すにも時間がかかり（長い文書を遅い機械で
        // 0.5 秒）、そのあいだ打った分が映らない。手がしっかり止まってから
        if (this.quickly.get(panel)?.text === draft.text) {
            this.wait(panel, show);
        } else {
            this.wait(panel, undefined);
            show();
        }
        this.shown.set(panel, one.compiled);
        this.places.set(panel, (one as BuildOne & { lines?: number[][] | null }).lines ?? []);
        return true;
    }

    /** まるごとの PDF を、WHOLE_AFTER のあいだ打鍵がなければ見せる（show が無ければ、待っていたものをやめる）。 */
    private wait(panel: PdfPanel, show: (() => void) | undefined): void {
        clearTimeout(this.whole.get(panel)?.timer);
        this.whole.delete(panel);
        if (show) {
            const timer = setTimeout(() => {
                this.whole.delete(panel);
                show();
            }, WHOLE_AFTER);
            this.whole.set(panel, { timer, show });
        }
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
        let got = fast ? await this.previewServer(cwd, slot).build(
            docName, target, undefined, this.shown.get(panel) ? panel.visible : undefined, (p) => this.pagesFirst(panel, docName, t0, p), false, panel.known) : undefined;
        let how = 'preview-server';
        let r: { stdout: string; stderr: string; code?: number | null } = { stdout: '', stderr: '' };
        if (!got) {
            how = 'build';
            r = await runCapture(cwd, ['build', docName, '--to', target, '--compile', '--json',
                                       '--no-analysis'], 180000);
            got = lastJson<BuildReport>(r.stdout);
        }
        panel.busy(false);
        // 足りない道具（pandoc）は、入れるかを聞いて、入れたら組み直す
        if (this.output && got && neededTools(got).length) {
            void offerTool('pandoc', this.output, () => this.rebuildIfOpen());
        }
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
        // 常駐の Rust octavo は、原稿の各行が PDF のどこに組まれたかを返す（ほかの組み方では無い）
        this.places.set(panel, (one as BuildOne & { lines?: number[][] | null }).lines ?? []);
    }

    private pagesFirst(panel: PdfPanel, docName: string, t0: number, p: Pages, draft?: Draft): void {
        panel.showPages(p, `${docName}${which(draft)}: the pages in view first ${((Date.now() - t0) / 1000).toFixed(2)} s`);
    }

    private previewServer(cwd: string, slot: 'main' | 'side'): PreviewServer {
        if (this.serverCwd !== cwd) {
            this.stopServers();
            this.serverCwd = cwd;
        }
        let server = this.servers.get(slot);
        if (!server) {
            server = new PreviewServer(cwd, this.log,
                                       (compiled, lines) => void this.reloadShown(compiled, lines));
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
    private async reloadShown(compiled: string, lines?: number[][]): Promise<void> {
        for (const [panel, path_] of this.shown) {
            if (path_ === compiled) {
                this.places.set(panel, lines ?? []);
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
            this.places.clear();
        }
    }

    // -- きっかけ -------------------------------------------------------
    /** 原稿（と付録）のタブがどこにも残っていなければ、プレビューも閉じる
     *  （設定 octavo.previewCloseWithManuscript で止められる）。 */
    private onTabsChanged(e: vscode.TabChangeEvent): void {
        if (!this.live || !this.doc || this.pair || e.closed.length === 0) {
            return;                                  // 並べているあいだは bothLanguages.ts が見る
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

    /** 組み直しのもとになる原稿と付録。 */
    private sources(): (string | null)[] {
        return (this.pair?.docs ?? (this.doc ? [this.doc] : [])).flatMap((d) => [d.src, d.appendix]);
    }

    /** この文書は、いまプレビューに出ている原稿（か付録）か（自動保存が聞く）。 */
    shows(doc: vscode.TextDocument): boolean {
        return this.live && doc.uri.scheme === 'file'
            && this.sources().some((s) => samePath(editorPath(s), doc.uri.fsPath));
    }

    private readySoon(): void {
        clearTimeout(this.readyTimer);
        this.readyTimer = setTimeout(() => [this.main, this.side].forEach((p) => p && this.readyFor(p)), 200);
    }

    /** 見えている頁が変わったら、そこを直したときにすぐ映せるように、用意しておいてもらう（自動保存のときだけ）。 */
    private readyFor(panel: PdfPanel): void {
        const near = panel.onScreen;
        const side = panel === this.side;
        const target = side ? this.sideTarget() : this.mainTarget();
        if (!near || !target || !this.doc || !this.configUri || this.building || (!side && panel !== this.main) || this.pair
                || !vscode.workspace.getConfiguration('octavo', vscode.Uri.file(this.doc.src)).get<boolean>('previewAutoSave', false)) {
            return;
        }
        const what = JSON.stringify([near, target]);
        if (this.readied.get(panel) !== what) {
            this.readied.set(panel, what);
            void this.previewServer(dirOf(this.configUri), side ? 'side' : 'main').quick(
                side ? this.part?.name ?? this.doc.name : this.doc.name, target, undefined, near, panel.known, (p) => panel.showPages(p, '', true));
        }
    }

    /** 打つたびに: 語を直しただけなら、見えている頁だけをすぐに映す。どの列でもできたら true。 */
    async quick(doc: vscode.TextDocument): Promise<boolean> {
        const draft = this.draftOf(doc);
        if (!draft || !this.doc || !this.configUri) {
            return false;
        }
        const cwd = dirOf(this.configUri);
        const columns: [PdfPanel | undefined, string, string | undefined][] = [
            [this.main, this.doc.name, this.mainTarget()], [this.side, this.part?.name ?? this.doc.name, this.sideTarget()]];
        const made = await Promise.all(columns.map(async ([panel, name, target]) => {
            const held = panel && this.whole.get(panel);
            if (panel && held) {
                this.wait(panel, held.show);             // まだ打っている
            }
            const near = panel?.onScreen;
            if (!panel || !target) {
                return true;
            }
            if (!near) {
                return false;
            }
            const t0 = Date.now();
            const ok = await this.previewServer(cwd, panel === this.side ? 'side' : 'main').quick(
                name, target, draft, near, panel.known, (p) => {
                    this.quickly.set(panel, { ...draft, at: Date.now() });
                    this.pagesFirst(panel, name, t0, p, draft);
                });
            return ok;
        }));
        return made.every(Boolean);
    }

    /** 保存していない文章のうち、組んでよいもの。
     *  設定（front matter）を直しているあいだは待つ: 文書の一覧や出力の種類も変わりうる */
    private draftOf(doc: vscode.TextDocument): Draft | undefined {
        const text = doc.getText();
        const p = doc.uri.fsPath;
        return this.shows(doc) && !this.pair && vscode.workspace.getConfiguration('octavo').get<boolean>('previewFast', true)
            && frontMatter(text) === frontMatter(this.lastText.get(p) ?? '') ? { path: p, text } : undefined;
    }

    /** 保存を待たずに、エディタにある文章で組む。組めなければ何もしない（保存したときに組む）。 */
    draft(doc: vscode.TextDocument, early = false): void {
        const draft = this.draftOf(doc);
        const same = (d?: Draft): boolean => d !== undefined && d.path === draft?.path && d.text === draft.text;
        if (!draft || same(this.draftNow) || (!this.building && same(this.draftShown))) {
            return;
        }
        this.draftNext = { ...draft, early };
        void this.build();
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
        const mine = this.sources().some((s) => samePath(editorPath(s), p))
            || (inProject && /\.(bib|qmd|typ|tex|csl|csv)$/i.test(p));
        if (!mine) {
            return;
        }
        this.lastText.set(p, saved.getText());
        this.savedAt.set(p, Date.now());
        this.rebuildFor(p);
    }

    /** 原稿が組み直しの理由のとき。すぐに組み、そのあいだに文書のことを引き直す。回の区切りや出力が
     *  動いていたときだけ、もう一度組む（待ってから組むと、保存のたびにその分だけ遅れる）。 */
    private rebuildFor(p: string): void {
        void (async () => {
            if (this.pair) {
                // 載らない囲みの行などが変わっているかもしれないので、両方とも引き直す
                const now = await this.documents();
                const fresh = (d: DocInfo): DocInfo => now.find((x) => x.name === d.name) ?? d;
                this.pair.docs = [fresh(this.pair.docs[0]), fresh(this.pair.docs[1])];
                this.pair.pdfs.forEach((x) => { if (x.doc !== 'active') x.doc = fresh(x.doc); });
                if (this.doc) this.doc = fresh(this.doc);
            } else if (samePath(editorPath(this.doc?.src), p)) {
                const what = (): string => JSON.stringify([this.doc?.name, this.part?.name, this.mainTarget(), this.sideTarget()]);
                const before = what();
                // 同じ文章で、保存を待たずにもう組んであれば組み直さない
                const same = (d?: Draft): boolean => d !== undefined && d.path === p && d.text === this.lastText.get(p);
                if (same(this.draftNow)) {
                    await this.running;
                }
                const first = same(this.draftShown) ? Promise.resolve() : this.build();
                const fresh = await this.findDocument(p);
                if (fresh && !this.pair) {
                    this.doc = fresh;
                    const line = vscode.window.activeTextEditor?.selection.active.line;
                    this.part = this.partAt((line ?? 0) + 1);
                }
                if (what() === before) {
                    return first;
                }
            }
            return this.build();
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
        if (!this.sources().some((s) => samePath(editorPath(s), p))) {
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
        // 保存の途中にも字が打たれると、控え（lastText）は書かれたものより先に進んでいる。ぶつかったのではない
        if (open?.isDirty && Date.now() - (this.savedAt.get(p) ?? 0) > 1500) {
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
            // 別の回に移った: 3列目をその回のスライドに差し替え、組めたらその位置へ。
            // A4 の列は組み直しを待たずに付いていく。ほかの組版の最中でも、その回のスライドが
            // 組み上がるまで待ってから送る（build はまとめた周が終わると解ける）
            this.part = part;
            this.sideSwitching = true;
            void this.build({ sideOnly: true }).finally(() => {
                if (this.part === part) {
                    this.sideSwitching = false;
                    this.lastSyncLine = -1;
                    this.scheduleSync(0);
                }
            });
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
        if (this.pair) {
            void this.syncPair(editor.document, line);
            return;
        }
        // その列の PDF に載らない囲みの中の文は探さない（同じ語が遠くの別の所で見つかってしまう）
        const hiddenIn = (target: string | undefined): number[][] =>
            (target && this.doc?.hidden?.[target]) || [];
        const last = Math.max(1, editor.document.lineCount - 1);
        const part = this.doc?.parts.find((x) => line + 1 >= x.start_line && line + 1 <= x.end_line);
        const span = part ? [part.start_line, part.end_line] : undefined;
        if (this.main) {
            const hidden = hiddenIn(this.mainTarget());
            this.main.sync(syncNeedles(editor.document, line, hidden), line / last,
                           placeAt(this.places.get(this.main) ?? [], editor.document, line, hidden,
                                   { span }));
        }
        if (this.side && !this.sideSwitching) {
            // 3列目は「その回」の中での位置の割合
            const p = this.partAt(line + 1);
            const span = p ? Math.max(1, p.end_line - p.start_line) : last;
            const within = p ? (line + 1 - p.start_line) / span : line / last;
            const hidden = hiddenIn(this.sideTarget());
            this.side.sync(syncNeedles(editor.document, line, hidden), within,
                           placeAt(this.places.get(this.side) ?? [], editor.document, line, hidden,
                                   { span: p ? [p.start_line, p.end_line] : undefined, deck: true }));
        }
    }

    /** 並べているとき: それぞれの PDF を、その原稿の当たる行へ。 */
    private async syncPair(from: vscode.TextDocument, line: number): Promise<void> {
        for (const panel of [this.main, this.side]) {
            const doc = this.pairDoc(panel);
            if (!panel || !doc || !this.doc) continue;
            const mine = doc.name === this.doc.name;
            const uri = resolvePathFromTool(doc.src);
            const at = mine ? line : this.pair?.match(this.doc, doc, line);
            if (at === undefined || !uri) continue;
            const text = mine ? from : await vscode.workspace.openTextDocument(uri);
            const n = Math.min(at, text.lineCount - 1);
            const target = this.pairTarget(doc);
            const hidden = (target && doc.hidden?.[target]) || [];
            panel.sync(syncNeedles(text, n, hidden), n / Math.max(1, text.lineCount - 1),
                       placeAt(this.places.get(panel) ?? [], text, n, hidden));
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

const HEADING_LINE = /^(#{1,6}\s+\S|\\session\{|\\newslide\b)/;

/**
 * カーソルの行（0 始まり）に合う本当の位置 [行, 頁, 割合]。places は組んだときに分かった
 * 段落・箇条書きの頭の位置（行の順）。印の無い行（見出し、空行、囲みの行、続きの行）は:
 * 前の印との間に見出しが無ければ前の印、あれば次の印（その見出しの中身の頭。同じ回の中に限る）。
 * 表示中の PDF に載らない囲み（hidden）の中なら、囲みの手前の行として扱う。無ければ undefined。
 */
export function placeAt(places: number[][], doc: { lineAt(i: number): { text: string }; lineCount: number },
                        line: number, hidden: number[][] = [],
                        opts: { span?: number[]; deck?: boolean } = {}): number[] | undefined {
    if (!places.length) {
        return undefined;
    }
    let l = line + 1;
    // 冒頭の設定（front matter）は表紙、スライドの \session{…} はその回の表紙（どちらも 1 頁目）
    if (doc.lineCount > 0 && doc.lineAt(0).text.trim() === '---') {
        for (let n = 1; n < Math.min(doc.lineCount, 200); n++) {
            if (['---', '...'].includes(doc.lineAt(n).text.trim())) {
                if (l <= n + 1) {
                    return [l, 1, 0];
                }
                break;
            }
        }
    }
    if (opts.deck && /^\\session\{/.test(doc.lineAt(l - 1).text)) {
        return [l, 1, 0];
    }
    for (let h = hiddenAt(hidden, l - 1); h && l > 0; h = hiddenAt(hidden, l - 1)) {
        l = h[0] - 1;
    }
    const heading = (n: number): boolean => n >= 1 && HEADING_LINE.test(doc.lineAt(n - 1).text);
    const headingIn = (from: number, to: number): boolean => {     // from < n <= to
        for (let n = from + 1; n <= to; n++) {
            if (heading(n)) {
                return true;
            }
        }
        return false;
    };
    let lo = 0;
    let hi = places.length;
    while (lo < hi) {                       // 行が l 以上の最初の印
        const mid = (lo + hi) >> 1;
        if (places[mid][0] < l) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if (lo < places.length && places[lo][0] === l) {
        return places[lo];
    }
    const prev = lo > 0 ? places[lo - 1] : undefined;
    const next = lo < places.length ? places[lo] : undefined;
    if (prev && !headingIn(prev[0], l)) {
        return prev;
    }
    // 次の印はその回の中にあるときだけ（中身の無い章から、参考文献を越えて次の回へ飛ばない）
    if (next && (!opts.span || next[0] <= opts.span[1])) {
        return next;
    }
    return prev ?? next;
}

/** 0 始まりの行が、[開き, 閉じ]（1 始まり）のどれかの中にあれば、その範囲。 */
function hiddenAt(hidden: number[][], line: number): number[] | undefined {
    return hidden.find(([a, b]) => line + 1 >= a && line + 1 <= b);
}

/**
 * カーソルの行 → 探す文字列の候補（その行の頭、なければ直前の見出し）。
 * `hidden`（表示中の PDF に載らない囲み）の中にいれば、その囲みの手前の、載る行から探す。
 */
export function syncNeedles(doc: { lineAt(i: number): { text: string } }, line: number,
                            hidden: number[][] = []): string[] {
    let moved = false;
    for (let h = hiddenAt(hidden, line); h && line >= 0; h = hiddenAt(hidden, line)) {
        line = h[0] - 2;                    // 開きの行の1つ上（0 始まり）
        moved = true;
    }
    const out: string[] = [];
    if (line < 0) {
        return out;
    }
    let here = plainText(doc.lineAt(line).text);
    // 囲みの手前に出たときは、その上の、PDF に載る文のある行まで上がる（見出しで止まる）
    for (let i = line; moved && here.length < 3 && i > 0
            && !/^#{1,6}\s+\S/.test(doc.lineAt(i).text); ) {
        i--;
        const h = hiddenAt(hidden, i);
        if (h) {
            i = h[0] - 1;
            continue;
        }
        here = /^\s*(```|~~~)/.test(doc.lineAt(i).text) ? '' : plainText(doc.lineAt(i).text);
    }
    if (here.length >= 3) {
        out.push(here);
    }
    let fence = false;
    for (let i = line; i >= 0; i--) {
        const h = hiddenAt(hidden, i);
        if (h) {
            i = h[0] - 1;                   // 載らない囲みの見出しは使わない（次は開きの上の行）
            continue;
        }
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
function tabsOf(uri: vscode.Uri): vscode.Tab[] {
    return vscode.window.tabGroups.all.flatMap(g => g.tabs).filter(t =>
        t.input instanceof vscode.TabInputText && t.input.uri.toString() === uri.toString());
}

function columnOf(uri: vscode.Uri): vscode.ViewColumn | undefined {
    const shown = vscode.window.visibleTextEditors.find(e => e.document.uri.toString() === uri.toString());
    if (shown?.viewColumn) {
        return shown.viewColumn;
    }
    const tab = tabsOf(uri)[0];
    return tab?.group.viewColumn;
}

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
    // すでに開いている列で前に出す（列を渡さないと、いま使っている列（AI の会話や
    // プレビューの列）に同じ原稿のタブがもう1つ開く）。裏に隠れたタブは
    // visibleTextEditors に出ないので tabGroups から探す
    const column = columnOf(doc.uri);
    const tabsBefore = column === undefined ? tabsOf(doc.uri).length : -1;
    await vscode.window.showTextDocument(doc, { preview: false, preserveFocus: false, viewColumn: column });
    await vscode.commands.executeCommand('workbench.action.files.revert');
    if (column === undefined && tabsBefore === 0) {
        // どこにも開いていなかった原稿は、読み直しのために開いたタブを閉じる
        const opened = tabsOf(doc.uri);
        if (opened.length) {
            await vscode.window.tabGroups.close(opened, true);
        }
    }
    if (before && before.document !== doc) {
        await vscode.window.showTextDocument(before.document,
            { viewColumn: before.viewColumn, preserveFocus: false });
    }
}
