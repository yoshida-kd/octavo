// sidebar.ts — アクティビティバーの Octavo。原稿・設定・道具を1か所に並べる。
//
// 中身はぜんぶ CLI から取る（bib.ts / preview.ts と同じ方針）:
//   原稿   octavo documents --json   （講義ノートは回ごとの行範囲つき）
//   設定   octavo config --json      （画面に出す鍵・型・選択肢・既定かどうか）
//   変更   octavo config set|unset   （octavo.toml のその1行だけを書き換え、
//                                    設定として読めるか確かめてから保存する）
//   分析   octavo analysis --json    （.qmd ごとの 最新/古い/手動。実行するのは analysis.ts）
//   文章   octavo writing --for DOC --all --json（原稿ごとの、文章のルールのパック。writing.ts）
// どの鍵を出すか、値として正しいかは confedit.py が決める。ここでは判断しない。
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { AnalysisReport, AnalysisUnit, fetchAnalysis } from './analysis';
import { priorworkWorkspace } from './literature';
import { DocInfo, Part } from './preview';
import { dirOf, findConfig, isConfigFile, resolvePathFromTool, runCapture } from './runner';
import { MigrateReport, fetchUpdates } from './migrate';
import { usesR } from './rproject';
import { fetchRevise, findingIcon, ReviseFinding, ReviseReport } from './revise';
import { choosePacks, fetchWriting, showHere, toggleItem, WritingFile, WritingItem, WritingReport } from './writing';
import { fetchTranslation, stateIcon, stateLabel, TranslationReport, TranslationSection } from './translation';

export interface Setting {
    key: string;
    section: string;
    section_label: string;
    label: string;
    kind: string;                   // 'choice' | 'bool' | 'color' | 'int' | 'text'
    choices: (string | null)[];
    samples: string[];              // 選択肢ごとの見本（choices と同じ順。なければ空）
    value: unknown;
    default: unknown;
    explicit: boolean;
}

interface ConfigReport { config: string; settings: Setting[] }
interface SetReport { ok: boolean; error?: string }
interface DocumentsReport { documents: DocInfo[] }

/** `octavo priorwork --json` の1つ（Priorwork から受け取ったサーベイ。literature/priorwork/） */
export interface Survey {
    json: string; warnings: string[]; survey?: string; topic?: string; kind?: string; lang?: string;
    written_at?: string; text?: string; exists?: boolean; edited?: boolean; marks?: number;
    resolvable?: number; collection?: string | null; collection_in?: string | null;
}
/** Octavo と Priorwork をつなぐもの（どのコレクションで）。`octavo priorwork --json` の connection */
export interface Connection { main: string[]; linked: string[]; zotero_key: boolean; inbox_exists: boolean }
interface PriorworkReport { inbox: string; surveys: Survey[]; connection?: Connection }
/** `octavo priorwork requests --json` の1つ（Octavo から Priorwork に送った依頼と、その結果） */
export interface PriorworkRequest {
    id: string; kind: string; created_at: string; status: string; survey: string | null; note: string | null;
}
interface RequestsReport { ok: boolean; requests?: PriorworkRequest[] }

type Node =
    | { kind: 'group'; id: 'docs' | 'analysis' | 'literature' | 'settings' | 'tools' }
    // 文献の欄の中の見出し: Zotero / メインのコレクション / 関連のコレクション / Priorwork / 送った依頼
    | { kind: 'sub'; id: 'zotero' | 'main' | 'linked' | 'priorwork' | 'requests' | 'envcheck' }
    // コレクション1つ（名前が行の名前、親のパスは後ろに。長いパスでも名前が切れないように）
    | { kind: 'collection'; path: string; role: 'main' | 'linked' }
    | { kind: 'survey'; s: Survey }
    | { kind: 'request'; q: PriorworkRequest }
    | { kind: 'info'; label: string; description?: string; icon: string; tooltip?: string;
        command?: string; args?: unknown[] }
    | { kind: 'unit'; u: AnalysisUnit }
    | { kind: 'doc'; doc: DocInfo }
    | { kind: 'part'; doc: DocInfo; part: Part }
    | { kind: 'file'; label: string; path: string; icon: string }
    | { kind: 'section'; label: string; items: Setting[]; doc?: string }
    | { kind: 'setting'; s: Setting; doc?: string }
    | { kind: 'docSettings'; doc: DocInfo }
    | { kind: 'writing'; doc: DocInfo }
    // 推敲の読み直す所（octavo revise）
    | { kind: 'revise'; doc: DocInfo }
    | { kind: 'rfinding'; doc: DocInfo; f: ReviseFinding }
    // 言語違いの原稿（<名前>.en.md）との節ごとの対応。other は言語違いの文書の名前
    | { kind: 'trans'; doc: DocInfo; other: string }
    | { kind: 'tsec'; other: string; s: TranslationSection }
    | { kind: 'pack'; doc: DocInfo; name: string; report: WritingReport }
    | { kind: 'wfile'; doc: DocInfo; f: WritingFile; report: WritingReport }
    | { kind: 'witem'; doc: DocInfo; f: WritingFile; it: WritingItem; report: WritingReport }
    | { kind: 'action'; label: string; command: string; icon: string; args?: unknown[]; tooltip?: string;
        description?: string }
    | { kind: 'message'; label: string };

/** `octavo doctor --json` のうち、環境の確認に使うところ。 */
interface DoctorJson {
    version: string;
    native?: boolean;        // 同梱の octavo が答えた（Python の octavo コマンドは無い）
    clone: string | null;
    analysis?: Record<string, boolean>;
    formats?: Record<string, boolean>;
    tools?: Record<string, { ok: boolean; detail: string }>;
}

/** a が b より古い版か（数字の並びで比べる）。 */
function older(a: string, b: string): boolean {
    const x = a.split(/[.-]/).map((n) => parseInt(n, 10) || 0);
    const y = b.split(/[.-]/).map((n) => parseInt(n, 10) || 0);
    for (let i = 0; i < Math.max(x.length, y.length); i++) {
        if ((x[i] ?? 0) !== (y[i] ?? 0)) {
            return (x[i] ?? 0) < (y[i] ?? 0);
        }
    }
    return false;
}

function lastJson<T>(text: string): T | undefined {
    const s = text.trim();
    const at = s.lastIndexOf('\n{');
    try {
        return JSON.parse(at >= 0 ? s.slice(at + 1) : s) as T;
    } catch {
        return undefined;
    }
}

function show(v: unknown): string {
    if (v === null || v === undefined) {
        return vscode.l10n.t('none');
    }
    if (typeof v === 'boolean') {
        return v ? vscode.l10n.t('on') : vscode.l10n.t('off');
    }
    return String(v);
}

const DOC_ICON: Record<string, string> = { paper: 'book', slides: 'vm', handout: 'mortar-board' };

export class OctavoTree implements vscode.TreeDataProvider<Node>, vscode.Disposable {
    private readonly changed = new vscode.EventEmitter<Node | undefined>();
    readonly onDidChangeTreeData = this.changed.event;
    private configUri?: vscode.Uri;
    private docs?: DocInfo[];
    private settings?: Setting[];
    private analysis?: AnalysisReport | null;       // null = 読めなかった
    private surveys?: Survey[];
    private connection?: Connection;
    private requests?: PriorworkRequest[];
    private updates?: MigrateReport | null;         // null = 読めなかった（古い CLI）
    private env?: Node[];                            // 環境の確認の行（doctor --json から）
    private readonly writing = new Map<string, WritingReport | null>();     // null = 読めなかった
    private readonly translation = new Map<string, TranslationReport | null>();
    private readonly revising = new Map<string, ReviseReport | null>();
    private readonly subs: vscode.Disposable[] = [];

    constructor(private readonly log: (s: string) => void) {
        // 設定や原稿が変わったら読み直す（新しい原稿は octavo new で増える）
        const watcher = vscode.workspace.createFileSystemWatcher('**/{octavo.toml,octavo.config.py,*.md}');
        // Priorwork が受け取り場所に書いたら（添え状 literature/priorwork/*.json）
        const inbox = vscode.workspace.createFileSystemWatcher('**/literature/priorwork/*.json');
        const surveys = (): void => { this.surveys = undefined; this.changed.fire(undefined); };
        this.subs.push(inbox, inbox.onDidCreate(surveys), inbox.onDidChange(surveys), inbox.onDidDelete(surveys));
        this.subs.push(watcher, watcher.onDidCreate(() => this.refresh()),
                       watcher.onDidDelete(() => this.refresh()),
                       vscode.workspace.onDidSaveTextDocument((d) => {
                           if (isConfigFile(d.uri.fsPath)) {
                               this.refresh();
                           } else if (/\.qmd$/i.test(d.uri.fsPath)) {
                               this.refreshAnalysis();      // 保存した .qmd は「古い」になる
                           } else if (/\.md$/i.test(d.uri.fsPath) && (this.translation.size || this.revising.size)) {
                               this.refreshTranslation();   // 保存した節は「変わった」になる
                           }
                       }));
    }

    dispose(): void {
        for (const s of this.subs) {
            s.dispose();
        }
        this.changed.dispose();
    }

    refresh(): void {
        this.docs = undefined;
        this.settings = undefined;
        this.analysis = undefined;
        this.surveys = undefined;
        this.requests = undefined;
        this.updates = undefined;
        this.env = undefined;
        this.writing.clear();
        this.translation.clear();
        this.revising.clear();
        this.changed.fire(undefined);
    }

    /** 言語違いの原稿の対応と、推敲の読み直す所だけ読み直す（保存したあと・記録したあと）。 */
    refreshTranslation(): void {
        this.translation.clear();
        this.revising.clear();
        this.changed.fire(undefined);
    }

    /** 文書の名前から、その原稿の情報（サイドバーの右クリックのため）。 */
    findDoc(name: string): DocInfo | undefined {
        return this.docs?.find((d) => d.name === name);
    }

    /** 分析の状態だけ読み直す（実行したあと・.qmd を保存したあと）。 */
    refreshAnalysis(): void {
        this.analysis = undefined;
        this.changed.fire(undefined);
    }

    // -- 読む ------------------------------------------------------------
    private async cwd(): Promise<string | undefined> {
        this.configUri = await findConfig();
        return this.configUri ? dirOf(this.configUri) : undefined;
    }

    private async loadDocs(): Promise<DocInfo[] | undefined> {
        const cwd = await this.cwd();
        if (!cwd) {
            return undefined;
        }
        if (!this.docs) {
            const r = await runCapture(cwd, ['documents', '--json'], 30000);
            const got = lastJson<DocumentsReport>(r.stdout);
            if (!got) {
                this.log(`[sidebar] octavo documents --json: ${r.stderr.trim()}`);
            }
            this.docs = got?.documents ?? [];
        }
        return this.docs;
    }

    private async loadSettings(): Promise<Setting[] | undefined> {
        const cwd = await this.cwd();
        if (!cwd) {
            return undefined;
        }
        if (!this.settings) {
            const r = await runCapture(cwd, ['config', '--json'], 30000);
            const got = lastJson<ConfigReport>(r.stdout);
            if (!got) {
                this.log(`[sidebar] octavo config --json: ${r.stderr.trim()}`);
            }
            this.settings = got?.settings ?? [];
        }
        return this.settings;
    }

    /** その文書の設定（原稿の冒頭に書いたもの + プロジェクトの値）。 */
    private async loadDocSettings(name: string): Promise<Setting[]> {
        const cwd = await this.cwd();
        if (!cwd) {
            return [];
        }
        const r = await runCapture(cwd, ['config', '--doc', name, '--json'], 30000);
        const got = lastJson<ConfigReport>(r.stdout);
        if (!got) {
            this.log(`[sidebar] octavo config --doc ${name} --json: ${r.stderr.trim()}`);
        }
        return got?.settings ?? [];
    }

    private async loadAnalysis(): Promise<AnalysisReport | null | undefined> {
        const cwd = await this.cwd();
        if (!cwd) {
            return undefined;
        }
        if (this.analysis === undefined) {
            const got = await fetchAnalysis(cwd);
            if (!got) {
                this.log('[sidebar] octavo analysis --json returned nothing');
            }
            this.analysis = got ?? null;
        }
        return this.analysis;
    }

    /** octavo migrate で今の形にできるもの。プロジェクトがない・古い CLI なら null。 */
    private async loadUpdates(): Promise<MigrateReport | null> {
        const cwd = await this.cwd();
        if (!cwd) {
            return null;
        }
        if (this.updates === undefined) {
            this.updates = await fetchUpdates(cwd) ?? null;
        }
        return this.updates;
    }

    /**
     * 環境の確認: `octavo doctor --json` を、一行ずつの ✓ / ⚠ にする。足りないものには、その場で
     * 直すボタン（pandoc・Quarto・uv・octavo コマンドは取ってくる、R などは環境の更新）。詳しい報告は
     * 最後の行から出力パネルへ。Python の部分が無ければ、同梱の octavo が調べて答える。
     */
    private async envRows(): Promise<Node[]> {
        if (this.env) {
            return this.env;
        }
        const ok = (label: string, detail?: string): Node =>
            ({ kind: 'info', icon: 'check', label, description: detail });
        const bad = (label: string, why: string, command: string, args: unknown[] = [], tooltip?: string): Node =>
            ({ kind: 'info', icon: 'warning', label, description: why, command, args, tooltip });
        const optional = (label: string, why: string, command: string, args: unknown[]): Node =>
            ({ kind: 'info', icon: 'circle-outline', label, description: why, command, args });
        const r = await runCapture(os.homedir(), ['doctor', '--json'], 90000);
        const d = lastJson<DoctorJson>(r.stdout);
        const rows: Node[] = [];
        if (!d) {
            rows.push(ok(vscode.l10n.t('PDF, slides and the preview'), vscode.l10n.t('built into the extension')),
                      bad(vscode.l10n.t('The Python part of Octavo'),
                          vscode.l10n.t('missing: needed for Word and these checks'),
                          'octavo.fetchTool', ['octavo-kit']));
            this.env = rows;
            return rows;
        }
        const detail = (k: string) => d.tools?.[k]?.detail?.replace(/\s{2,}\(.*\)$/, '');       // 後ろの「  (置き場)」だけ
        const mine = String(vscode.extensions.getExtension('yoshida-kd.octavo')?.packageJSON?.version ?? '');
        if (d.native) {
            rows.push(bad(vscode.l10n.t('The Python part of Octavo'),
                          vscode.l10n.t('missing: needed for Word, LaTeX, Zotero, writing support and bundles; click to install it'),
                          'octavo.fetchTool', ['octavo-kit']));
        } else if (mine && older(d.version, mine) && !d.clone) {
            rows.push(bad(vscode.l10n.t('The octavo command'), vscode.l10n.t('{0}, older than the extension ({1})', d.version, mine),
                          'octavo.updateCli'));
        } else {
            rows.push(ok(vscode.l10n.t('The octavo command'), d.clone ? `${d.version} (git clone)` : d.version));
        }
        const f = d.formats ?? {};
        const typst = ['typst', 'typst-slides', 'typst-notes'].every((k) => f[k] !== false);
        rows.push(typst ? ok(vscode.l10n.t('PDF and slides'))
            : bad(vscode.l10n.t('PDF and slides'), vscode.l10n.t('cannot be made'), 'octavo.setup'));
        rows.push(f.docx !== false ? ok(vscode.l10n.t('Word'), detail('pandoc') ? `pandoc ${detail('pandoc')}` : undefined)
            : bad(vscode.l10n.t('Word'), vscode.l10n.t('needs pandoc: click to fetch it'), 'octavo.fetchTool', ['pandoc']));
        rows.push(f.latex !== false ? ok('LaTeX')
            : optional('LaTeX', vscode.l10n.t('only if you use LaTeX; click to install TeX'), 'octavo.addTool', ['tex']));
        const a = d.analysis ?? {};
        rows.push(a.quarto ? ok('Quarto', detail('quarto'))
            : bad('Quarto', vscode.l10n.t('missing: needed to run an analysis; click to fetch it'), 'octavo.fetchTool', ['quarto']));
        rows.push(a.R ? ok('R', detail('R')?.replace(/^Rscript \(R\) version /, ''))
            : await usesR(await this.cwd()) ? bad('R', vscode.l10n.t('missing: this project uses it; click to install it'), 'octavo.addTool', ['r'])
                : optional('R', vscode.l10n.t('only if you use R; click to install it'), 'octavo.addTool', ['r']));
        if (a.R) {
            rows.push(a.renv ? ok('renv')
                : bad('renv', vscode.l10n.t('missing: click to update the environment'), 'octavo.setup'));
            rows.push(a.r_syslibs !== false ? ok(vscode.l10n.t('Libraries for R packages'))
                : bad(vscode.l10n.t('Libraries for R packages'), vscode.l10n.t('missing: click to update the environment'), 'octavo.setup'));
        }
        rows.push(a.uv ? ok('uv', detail('uv')?.replace(/^uv /, '').replace(/ \(.*$/, ''))
            : bad('uv', vscode.l10n.t('missing: needed for the analysis environment; click to fetch it'), 'octavo.fetchTool', ['uv']));
        rows.push({ kind: 'action', label: vscode.l10n.t('Show the Full Report'), command: 'octavo.doctor', icon: 'output' });
        this.env = rows;
        this.changed.fire(undefined);   // 見出しの「足りないもの n」を出し直す
        return rows;
    }

    /** Priorwork から受け取ったもの（無ければ空）。 */
    private async loadSurveys(): Promise<Survey[]> {
        const cwd = await this.cwd();
        if (!cwd) {
            return [];
        }
        if (!this.surveys) {
            const r = await runCapture(cwd, ['priorwork', '--json'], 30000);
            const got = lastJson<PriorworkReport>(r.stdout);
            this.surveys = got?.surveys ?? [];                       // 古い CLI なら出さない
            this.connection = got?.connection;
        }
        return this.surveys;
    }

    /** Priorwork とのつながり（コレクション・キー）。loadSurveys のあとで読める。 */
    private connect(): Connection | undefined {
        return this.connection;
    }

    /** Priorwork に送った依頼（ワークスペースを設定していなければ空）。 */
    private async loadRequests(): Promise<PriorworkRequest[]> {
        const cwd = await this.cwd();
        const ws = priorworkWorkspace();
        if (!cwd || !ws) {
            return [];
        }
        if (!this.requests) {
            const r = await runCapture(cwd, ['priorwork', 'requests', '--workspace', ws, '--json'], 30000);
            this.requests = lastJson<RequestsReport>(r.stdout)?.requests ?? [];
        }
        return this.requests;
    }

    /** 文献の欄の Zotero: メイン・関連のコレクション、ウェブ API のキー、取ってくる・整える・検査する。 */
    private async zoteroRows(): Promise<Node[]> {
        const c = this.connect();
        const rows: Node[] = [{ kind: 'sub', id: 'main' }, { kind: 'sub', id: 'linked' }];
        if (c && (c.main.length || c.linked.length) && !c.zotero_key) {
            rows.push({ kind: 'info', icon: 'key', command: 'octavo.zoteroLogin',
                        label: vscode.l10n.t('Set the Zotero Web API Key…'),
                        tooltip: vscode.l10n.t('needed when Zotero is not running on this machine') });
        }
        rows.push(
            { kind: 'action', label: vscode.l10n.t('Pull References from Zotero (bib pull)'),
              command: 'octavo.bibPull', icon: 'cloud-download',
              tooltip: vscode.l10n.t('Write the main collection to the .bib') },
            { kind: 'action', label: vscode.l10n.t('Tidy the Main Zotero Collection (bib tidy)'),
              command: 'octavo.bibTidy', icon: 'sparkle',
              tooltip: vscode.l10n.t('Make the main collection hold exactly what the manuscripts cite') },
            { kind: 'action', label: vscode.l10n.t('Check the Bibliography (checkbib)'),
              command: 'octavo.checkbib', icon: 'book' });
        // Zotero の設定のうち、コレクション（上の二つの見出し）でないもの
        for (const st of (await this.loadSettings()) ?? []) {
            if (st.section === 'literature' && st.kind !== 'collections') {
                rows.push({ kind: 'setting', s: st });
            }
        }
        return rows;
    }

    /** 文献の欄の Priorwork: ワークスペース、受け取ったもの、送った依頼。 */
    private async priorworkRows(): Promise<Node[]> {
        const ws = priorworkWorkspace();
        const rows: Node[] = [];
        if (ws) {
            const ok = fs.existsSync(path.join(ws, '.priorwork'));
            rows.push({ kind: 'info', icon: ok ? 'plug' : 'warning', command: 'octavo.setPriorworkWorkspace',
                        label: path.basename(ws) || ws, description: vscode.l10n.t('workspace'),
                        tooltip: ok ? vscode.l10n.t('{0}\nRequests go here as files; Priorwork lists them under "Requests from Octavo". Click to change.', ws)
                            : vscode.l10n.t('{0} has no .priorwork/ folder — is it a Priorwork workspace?', ws) });
        } else {
            rows.push({ kind: 'info', icon: 'debug-disconnect', command: 'octavo.setPriorworkWorkspace',
                        label: vscode.l10n.t('Choose the Priorwork Workspace…'), description: vscode.l10n.t('not set'),
                        tooltip: vscode.l10n.t('With a workspace, requests go to Priorwork as files and their progress shows here; without one they are copied to the clipboard') });
        }
        rows.push({ kind: 'action', label: vscode.l10n.t('Ask Priorwork for the Literature…'),
                    command: 'octavo.askPriorwork', icon: 'comment-discussion',
                    tooltip: vscode.l10n.t('For the manuscript open in the editor (or right-click a paper above)') });
        for (const s of await this.loadSurveys()) {
            rows.push(s.survey ? { kind: 'survey', s }
                : { kind: 'message', label: `${s.json.split(/[\\/]/).pop()}: ${s.warnings.join('; ')}` });
        }
        if ((await this.loadRequests()).length) {
            rows.push({ kind: 'sub', id: 'requests' });
        }
        return rows;
    }

    // -- 木 --------------------------------------------------------------
    async getChildren(node?: Node): Promise<Node[]> {
        if (!node) {
            await this.cwd();           // 見出しにどのプロジェクトかを出すため
            // プロジェクトがなければ空にする（package.json の viewsWelcome が「新しいプロジェクト」を出す）
            if (!this.configUri) {
                return [];
            }
            await this.loadSurveys();       // コレクションの設定（connection）もここで読む
            return [{ kind: 'group', id: 'analysis' }, { kind: 'group', id: 'docs' }, { kind: 'group', id: 'literature' },
                    { kind: 'group', id: 'settings' }, { kind: 'group', id: 'tools' }];
        }
        if (node.kind === 'group' && node.id === 'literature') {
            await this.loadSurveys();
            return [{ kind: 'sub', id: 'zotero' }, { kind: 'sub', id: 'priorwork' }];
        }
        if (node.kind === 'sub') {
            const c = this.connect();
            switch (node.id) {
                case 'zotero':
                    return this.zoteroRows();
                case 'priorwork':
                    return this.priorworkRows();
                case 'envcheck':
                    return this.envRows();
                case 'requests':        // 新しいものから、全部
                    return (await this.loadRequests()).map((q): Node => ({ kind: 'request', q }));
                case 'main':
                case 'linked': {
                    const list = (node.id === 'main' ? c?.main : c?.linked) ?? [];
                    if (list.length) {
                        return list.map((p): Node => ({ kind: 'collection', path: p, role: node.id as 'main' | 'linked' }));
                    }
                    return [node.id === 'main'
                        ? { kind: 'action', label: vscode.l10n.t('Choose the Main Zotero Collection'),
                            command: 'octavo.chooseZoteroCollection', icon: 'add' }
                        : { kind: 'action', label: vscode.l10n.t('Choose the Linked Zotero Collections'),
                            command: 'octavo.chooseLinkedCollections', icon: 'add' }];
                }
            }
        }
        if (node.kind === 'survey') {
            const s = node.s;
            const rows: Node[] = [];
            if (s.text && s.exists) {
                rows.push({ kind: 'file', label: vscode.l10n.t('Open the text'), path: s.text, icon: 'go-to-file' });
            }
            rows.push({ kind: 'action', label: vscode.l10n.t('Copy a Request to Take It into the Manuscript'),
                        command: 'octavo.priorworkRequest', icon: 'copy', args: [s] });
            if (s.marks) {
                rows.push({ kind: 'action',
                            label: vscode.l10n.t('Replace the Marks with the .bib Keys ({0} of {1} now)', s.resolvable ?? 0, s.marks),
                            command: 'octavo.priorworkResolve', icon: 'replace-all',
                            tooltip: vscode.l10n.t('@PRIORWORK:<DOI> marks papers not in the .bib yet: put them in Zotero and pull, then replace') });
            }
            if (s.collection && !s.collection_in) {
                rows.push({ kind: 'action', label: vscode.l10n.t('Link Its Zotero Collection ({0})', s.collection),
                            command: 'octavo.priorworkLink', icon: 'link', args: [s.survey] });
            }
            for (const w of s.warnings) {
                rows.push({ kind: 'message', label: w });
            }
            return rows;
        }
        if (node.kind === 'group' && node.id === 'docs') {
            const docs = await this.loadDocs();
            if (docs === undefined) {
                return [{ kind: 'message', label: vscode.l10n.t('No octavo.toml in this workspace.') },
                        { kind: 'action', label: vscode.l10n.t('New project'), command: 'octavo.init',
                          icon: 'new-folder' }];
            }
            const rows: Node[] = docs.map((d) => ({ kind: 'doc', doc: d }));
            rows.push({ kind: 'action', label: vscode.l10n.t('Add a manuscript…'),
                        command: 'octavo.new', icon: 'add', args: ['manuscript'] },
                      { kind: 'action', label: vscode.l10n.t('Check before submitting (check)'),
                        command: 'octavo.check', icon: 'checklist' });
            return rows;
        }
        if (node.kind === 'doc') {
            // 文書の中: 講義の回、論文の付録（なければ足すボタン。main.tex は右クリック）、
            // その文書の設定（投稿先・発表ごとに変わるもの。原稿の冒頭に書く）
            const rows: Node[] = node.doc.parts.map((p) => ({ kind: 'part', doc: node.doc, part: p }));
            if (node.doc.profile === 'paper') {
                rows.push(node.doc.appendix
                    ? { kind: 'file', label: vscode.l10n.t('Appendix'), path: node.doc.appendix,
                        icon: 'file-add' }
                    : { kind: 'action', label: vscode.l10n.t('Add an appendix'),
                        command: 'octavo.addAppendix', icon: 'add', args: [{ doc: node.doc }] });
            }
            // 回の区切りのある講義ノートは、回ごとの配布資料（build/handouts/）を作れる。
            // 保存のたびにも作り直される（octavo.updateHandoutsOnSave）
            if (node.doc.handouts) {
                rows.push({ kind: 'action', label: vscode.l10n.t('Make the session handouts'),
                            command: 'octavo.extract', icon: 'files', args: [{ doc: node.doc }],
                            tooltip: vscode.l10n.t('One PDF per session in build/handouts/. They are also remade each time you save the notes (setting: Update Handouts On Save).') });
            }
            // 言語違いの原稿: 主の原稿にはその言語ごと、言語違いの原稿には主の原稿との対応
            const others = node.doc.translation_of ? [node.doc.name]
                : (this.docs ?? []).filter((d) => d.translation_of === node.doc.name).map((d) => d.name);
            for (const other of others) {
                rows.push({ kind: 'trans', doc: node.doc, other });
            }
            if (!node.doc.translation_of && !others.length && ['paper', 'handout'].includes(node.doc.profile)) {
                const lang = node.doc.lang === 'ja' ? 'en' : 'ja';
                rows.push({ kind: 'action', icon: 'globe', command: 'octavo.addTranslation', args: [{ doc: node.doc, lang }],
                            label: lang === 'en' ? vscode.l10n.t('Add an English Version') : vscode.l10n.t('Add a Japanese Version'),
                            tooltip: vscode.l10n.t('A manuscript in the other language beside this one ({0}); the analysis, figures, tables and bibliography are shared', `${node.doc.name}.${lang}.md`) });
            }
            rows.push({ kind: 'writing', doc: node.doc });
            rows.push({ kind: 'revise', doc: node.doc });
            rows.push({ kind: 'docSettings', doc: node.doc });
            return rows;
        }
        if (node.kind === 'trans') {
            const r = await this.loadTranslation(node.other);
            if (!r) {
                return [{ kind: 'message', label: vscode.l10n.t('Could not read the sections (see the output).') }];
            }
            const rows: Node[] = [{ kind: 'action', label: vscode.l10n.t('Edit Side by Side'), icon: 'split-horizontal',
                                    command: 'octavo.bothLanguages', args: [{ doc: { name: node.other } }],
                                    tooltip: vscode.l10n.t('The two manuscripts and the PDF in three columns; the other one follows the cursor') }];
            rows.push(...r.sections.map((s): Node => ({ kind: 'tsec', other: node.other, s })));
            rows.push({ kind: 'action', label: vscode.l10n.t('Record Every Section as Matched'), icon: 'check-all',
                        command: 'octavo.translationMark', args: [{ other: node.other }],
                        tooltip: vscode.l10n.t('After the two agree; a section changed later shows again') });
            return rows;
        }
        if (node.kind === 'writing') {
            const r = await this.loadWriting(node.doc.name);
            const rows: Node[] = [
                { kind: 'action', label: vscode.l10n.t('Show the Rules for Where the Cursor Is'),
                  command: 'octavo.writingShow', icon: 'open-preview',
                  tooltip: vscode.l10n.t('What the AI reads before writing there: the rules, and the phrases of that section') },
                { kind: 'action', label: vscode.l10n.t('Choose the Packs…'), command: 'octavo.choosePacks',
                  icon: 'list-ordered', args: [{ doc: node.doc }],
                  tooltip: vscode.l10n.t('General first; where two disagree, the later one wins. Written at the top of the manuscript.') },
            ];
            if (!r) {
                rows.push({ kind: 'message', label: vscode.l10n.t('Could not read the writing rules (see the output).') });
                return rows;
            }
            for (const w of r.warnings) {
                rows.push({ kind: 'message', label: w });
            }
            if (!r.packs.length) {
                rows.push({ kind: 'message', label: vscode.l10n.t('No packs yet (~/.config/octavo/writing/ or notes/writing/)') });
            }
            return rows.concat(r.packs.map((name): Node => ({ kind: 'pack', doc: node.doc, name, report: r })));
        }
        if (node.kind === 'revise') {
            const r = await this.loadRevise(node.doc.name);
            if (!r) {
                return [{ kind: 'message', label: vscode.l10n.t('Could not read the places to reread (see the output).') }];
            }
            const rows: Node[] = r.warnings.map((w): Node => ({ kind: 'message', label: w }));
            if (!r.findings.length) {
                rows.push({ kind: 'message', label: vscode.l10n.t('Nothing to reread') });
            }
            return rows.concat(r.findings.map((f): Node => ({ kind: 'rfinding', doc: node.doc, f })));
        }
        if (node.kind === 'pack') {
            return node.report.files.filter((f) => f.pack === node.name)
                .map((f): Node => ({ kind: 'wfile', doc: node.doc, f, report: node.report }));
        }
        if (node.kind === 'wfile') {
            return node.f.items.map((it): Node => ({ kind: 'witem', doc: node.doc, f: node.f, it, report: node.report }));
        }
        if (node.kind === 'docSettings') {
            const items = await this.loadDocSettings(node.doc.name);
            return items.map((s) => ({ kind: 'setting', s, doc: node.doc.name }));
        }
        if (node.kind === 'group' && node.id === 'analysis') {
            const a = await this.loadAnalysis();
            if (a === undefined) {
                return [{ kind: 'message', label: vscode.l10n.t('No octavo.toml in this workspace.') }];
            }
            if (a === null) {
                return [{ kind: 'message', label: vscode.l10n.t('Could not read the analysis (see the output).') }];
            }
            const add: Node = { kind: 'action', label: vscode.l10n.t('Add an analysis (.qmd)…'),
                                command: 'octavo.new', icon: 'add', args: ['analysis'] };
            // 図は分析が書くほか、Typst で描いて足せる（figures/<名前>.typ）
            const draw: Node = { kind: 'action', label: vscode.l10n.t('Add a figure drawn in Typst…'),
                                 command: 'octavo.new', icon: 'type-hierarchy', args: ['figure'] };
            // 表も分析が書くほか、手で作って足せる（tables/<名前>.csv、表の画面で編集）
            const table: Node = { kind: 'action', label: vscode.l10n.t('Add a table made by hand…'),
                                  command: 'octavo.new', icon: 'table', args: ['table'] };
            // このプロジェクトの .venv と renv を作る・そろえる（分析を足すと自動でも走る）
            const env: Node = { kind: 'action', label: vscode.l10n.t('Set Up This Project\'s Analysis Environment (env)'),
                                command: 'octavo.envSetup', icon: 'package' };
            if (!a.units.length) {
                return [{ kind: 'message', label: vscode.l10n.t('No analysis yet.') }, add, draw, table];
            }
            const rows: Node[] = a.units.map((u) => ({ kind: 'unit', u }));
            if (!a.quarto) {
                rows.push({ kind: 'message',
                            label: vscode.l10n.t('Quarto is not installed: running an analysis offers to fetch it.') });
            } else if (a.stale) {
                rows.push({ kind: 'action', label: vscode.l10n.t('Run the stale ones ({0})', a.stale),
                            command: 'octavo.analysisRun', icon: 'run-all' });
            }
            rows.push(add, draw, table, env);
            return rows;
        }
        if (node.kind === 'group' && node.id === 'settings') {
            const settings = await this.loadSettings();
            if (settings === undefined) {
                return [{ kind: 'message', label: vscode.l10n.t('No octavo.toml in this workspace.') }];
            }
            // 何に効くかの欄ごとに、決まった順に。Zotero の設定は「文献」の欄に出す
            const sections: Node[] = [];
            const order = ['document', 'citations', 'handout', 'slides', 'poster', 'limits', 'writing', 'ai'];
            const rank = (k: string) => (order.indexOf(k) + order.length + 1) % (order.length + 1);
            const bySection = new Map<string, Setting[]>();
            for (const s of settings) {
                if (s.section === 'literature') {
                    continue;
                }
                bySection.set(s.section, [...(bySection.get(s.section) ?? []), s]);
            }
            for (const key of [...bySection.keys()].sort((a, b) => rank(a) - rank(b))) {
                const items = bySection.get(key) ?? [];
                sections.push({ kind: 'section', label: items[0].section_label, items });
            }
            sections.push({ kind: 'action', label: vscode.l10n.t('Open octavo.toml'),
                            command: 'octavo.openConfig', icon: 'go-to-file' });
            return sections;
        }
        if (node.kind === 'section') {
            return node.items.map((s) => ({ kind: 'setting', s }));
        }
        if (node.kind === 'group' && node.id === 'tools') {
            // 環境: 確かめる（開くと一行ずつ）→ 足りないものを入れる → このプロジェクトを今の形に
            const up = await this.loadUpdates();
            return [
                { kind: 'sub', id: 'envcheck' },
                { kind: 'action', label: vscode.l10n.t('Update the Environment'),
                  command: 'octavo.setup', icon: 'tools',
                  tooltip: vscode.l10n.t('Install what is missing or old on this machine (Quarto, fonts, uv, the octavo command, and R if you use it). It asks for your password once.') },
                { kind: 'action', label: vscode.l10n.t('Update the Project'),
                  command: 'octavo.migrate', icon: 'arrow-circle-up',
                  description: !up ? undefined : up.updates.length ? vscode.l10n.t('{0} to update', up.updates.length)
                      : vscode.l10n.t('up to date'),
                  tooltip: up?.updates.length
                      ? up.updates.map((u) => u.detail ? `${u.label} (${u.detail})` : u.label).join('\n')
                      : vscode.l10n.t('What an older project can take from the current Octavo: where the manuscripts are, the notation, the rules file, the analysis helper') },
            ];
        }
        return [];
    }

    getTreeItem(node: Node): vscode.TreeItem {
        const C = vscode.TreeItemCollapsibleState.Collapsed;
        const N = vscode.TreeItemCollapsibleState.None;
        switch (node.kind) {
            case 'group': {
                const label = { docs: vscode.l10n.t('Manuscripts'), analysis: vscode.l10n.t('Analysis'),
                                literature: vscode.l10n.t('Literature'),
                                settings: vscode.l10n.t('Project Settings'), tools: vscode.l10n.t('Environment') }[node.id];
                // どの項目も畳んだ状態で始める（開いた項目は VS Code が覚えておく）
                const it = new vscode.TreeItem(label, C);
                it.id = `octavo.group.${node.id}`;
                if (node.id === 'settings') {
                    it.description = vscode.l10n.t('each manuscript\'s own settings win');
                    it.tooltip = vscode.l10n.t('Settings in octavo.toml, for the whole project. A manuscript\'s own settings (under the manuscript, in Manuscripts) win over these.');
                }
                // プロジェクトがいくつもあるワークスペースでは、どれを見ているかを出す
                // （開いているファイルのプロジェクト。runner.pickConfig）
                if (node.id === 'literature') {
                    it.description = 'Zotero · Priorwork';
                }
                if (node.id === 'docs' && this.configUri) {
                    const rel = vscode.workspace.asRelativePath(dirOf(this.configUri));
                    it.description = rel === dirOf(this.configUri) ? '' : rel;
                    it.tooltip = this.configUri.fsPath;
                }
                return it;
            }
            case 'doc': {
                const paper = node.doc.profile === 'paper';
                // どの原稿にも、その文書の設定と文章のルールがある
                const it = new vscode.TreeItem(node.doc.name, C);
                it.description = node.doc.rel;
                it.iconPath = new vscode.ThemeIcon(DOC_ICON[node.doc.profile] ?? 'file');
                // 論文だけ右クリックに「付録を足す」「main.tex を足す」、講義ノートだけ
                // 「回ごとの配布資料を作る」が出る
                it.contextValue = paper ? 'octavo.doc.paper'
                    : node.doc.handouts ? 'octavo.doc.lecture' : 'octavo.doc';
                it.tooltip = `${node.doc.rel} · ${(node.doc.outputs ?? node.doc.targets).join(', ')}`;
                const uri = resolvePathFromTool(node.doc.src);
                if (uri) {
                    it.resourceUri = uri;
                    it.command = { command: 'vscode.open', title: '', arguments: [uri] };
                }
                return it;
            }
            case 'sub': {
                const c = this.connect();
                const n = (node.id === 'main' ? c?.main : node.id === 'linked' ? c?.linked : undefined)?.length ?? 0;
                const label = {
                    zotero: 'Zotero', priorwork: 'Priorwork', envcheck: vscode.l10n.t('Check the Environment'),
                    main: vscode.l10n.t('Main collection (the .bib)'),
                    linked: vscode.l10n.t('Linked collections (surveys)'),
                    requests: vscode.l10n.t('Requests sent'),
                }[node.id];
                const it = new vscode.TreeItem(label, C);
                it.id = `octavo.sub.${node.id}`;
                it.iconPath = new vscode.ThemeIcon({ zotero: 'library', priorwork: 'telescope', main: 'book',
                                                     linked: 'references', requests: 'mail',
                                                     envcheck: 'pulse' }[node.id]);
                if (node.id === 'envcheck') {
                    it.tooltip = vscode.l10n.t('What is installed on this machine and what each output needs. Open it to see.');
                    if (this.env) {
                        const bad = this.env.filter((r) => r.kind === 'info' && r.icon === 'warning').length;
                        it.description = bad ? vscode.l10n.t('{0} missing', bad) : vscode.l10n.t('ready');
                    }
                }
                if (node.id === 'linked' || node.id === 'main') {
                    // 見出しの行の ＋ で、いつでも選び直せる・足せる（今のものに印が付いた一覧が開く）
                    it.contextValue = `octavo.collections.${node.id}`;
                    it.description = n ? String(n) : vscode.l10n.t('not set');
                    it.tooltip = node.id === 'main'
                        ? vscode.l10n.t('The collection octavo bib pull fetches the .bib from (Priorwork uses it too)')
                        : vscode.l10n.t('Collections of your surveys: never in the .bib, but octavo bib tidy finds cited papers there');
                } else if (node.id === 'requests') {
                    it.description = String(this.requests?.length ?? 0);
                }
                return it;
            }
            case 'collection': {
                const parts = node.path.split('/').map((x) => x.trim()).filter(Boolean);
                const it = new vscode.TreeItem(parts.pop() ?? node.path, N);
                it.description = parts.join(' / ');
                it.tooltip = node.path + '\n' + (node.role === 'main'
                    ? vscode.l10n.t('Click to choose another main collection')
                    : vscode.l10n.t('Click to choose the linked collections'));
                it.iconPath = new vscode.ThemeIcon('folder-library');
                it.command = { command: node.role === 'main' ? 'octavo.chooseZoteroCollection'
                                                             : 'octavo.chooseLinkedCollections', title: '' };
                return it;
            }
            case 'request': {
                const q = node.q;
                const it = new vscode.TreeItem(q.kind === 'start' ? vscode.l10n.t('Request: a survey from the manuscript')
                    : q.kind === 'use-surveys' ? vscode.l10n.t('Request: use surveys already there')
                        : vscode.l10n.t('Request'), N);
                it.description = q.status === 'done' ? vscode.l10n.t('done ({0})', q.survey ?? '')
                    : q.status === 'declined' ? vscode.l10n.t('declined ({0})', q.note ?? '')
                        : vscode.l10n.t('received');
                it.tooltip = `${q.id} · ${q.created_at}${q.note ? '\n' + q.note : ''}`;
                it.iconPath = new vscode.ThemeIcon(q.status === 'done' ? 'pass' : q.status === 'declined' ? 'circle-slash' : 'mail');
                return it;
            }
            case 'survey': {
                const s = node.s;
                const it = new vscode.TreeItem(s.topic || s.survey || '', vscode.TreeItemCollapsibleState.Collapsed);
                // どのコレクションでこのプロジェクトにつながっているか（主 / 紐づけ / まだ）
                const via = !s.collection ? ''
                    : s.collection_in === 'main' ? vscode.l10n.t('main collection')
                    : s.collection_in === 'linked' ? vscode.l10n.t('linked collection')
                    : vscode.l10n.t('not linked');
                it.description = [s.kind, s.collection ? `${s.collection} (${via})` : '',
                                  s.edited ? vscode.l10n.t('edited') : '',
                                  s.marks ? vscode.l10n.t('{0} not in the .bib', s.marks) : ''].filter(Boolean).join(' · ');
                it.tooltip = `${s.survey} · ${s.written_at ?? ''}`;
                it.iconPath = new vscode.ThemeIcon(s.warnings.length ? 'warning' : 'library');
                return it;
            }
            case 'part': {
                const it = new vscode.TreeItem(node.part.title, N);
                it.description = node.part.name;
                it.iconPath = new vscode.ThemeIcon('symbol-number');
                const uri = resolvePathFromTool(node.doc.src);
                if (uri) {
                    const at = new vscode.Position(Math.max(0, node.part.start_line - 1), 0);
                    it.command = { command: 'vscode.open', title: '',
                                   arguments: [uri, { selection: new vscode.Range(at, at) }] };
                }
                return it;
            }
            case 'unit': {
                const u = node.u;
                const it = new vscode.TreeItem(u.key.split('/').pop() ?? u.key, N);
                const state = !u.exists ? vscode.l10n.t('missing')
                    : u.stale ? vscode.l10n.t('stale') : vscode.l10n.t('up to date');
                it.description = u.manual ? `${state} · ${vscode.l10n.t('manual')}` : state;
                it.iconPath = new vscode.ThemeIcon(!u.exists ? 'error' : u.stale ? 'warning' : 'pass');
                it.tooltip = u.manual
                    ? vscode.l10n.t('{0} — runs only when you run it (manual)', u.key)
                    : u.key;
                it.contextValue = 'octavo.analysisUnit';
                const uri = resolvePathFromTool(u.src);
                if (uri) {
                    it.command = { command: 'vscode.open', title: '', arguments: [uri] };
                }
                return it;
            }
            case 'file': {
                const it = new vscode.TreeItem(node.label, N);
                it.iconPath = new vscode.ThemeIcon(node.icon);
                const uri = resolvePathFromTool(node.path);
                if (uri) {
                    it.resourceUri = uri;
                    it.description = uri.path.split('/').pop();
                    it.command = { command: 'vscode.open', title: '', arguments: [uri] };
                }
                return it;
            }
            case 'section':
                return new vscode.TreeItem(node.label, C);
            case 'docSettings': {
                const it = new vscode.TreeItem(vscode.l10n.t('Settings for this document'), C);
                it.iconPath = new vscode.ThemeIcon('settings-gear');
                it.tooltip = vscode.l10n.t('Written at the top of the manuscript; what is not written there follows the project');
                return it;
            }
            case 'trans': {
                const r = this.translation.get(node.other);
                const it = new vscode.TreeItem(node.doc.translation_of
                    ? vscode.l10n.t('Against {0}', node.doc.translation_of)
                    : vscode.l10n.t('In {0}', node.other.split('.').pop() ?? ''), C);
                it.iconPath = new vscode.ThemeIcon('globe');
                if (r) {
                    const behind = r.sections.filter((s) => s.state !== 'synced').length;
                    it.description = behind ? vscode.l10n.t('{0} of {1} sections to look at', behind, r.sections.length)
                        : vscode.l10n.t('every section matches');
                }
                it.tooltip = vscode.l10n.t('Section by section: whether the two manuscripts match, and which changed since they were last matched (octavo translation)');
                return it;
            }
            case 'tsec': {
                const s = node.s;
                const it = new vscode.TreeItem((s.other ?? s.main)?.title ?? s.key, N);
                it.description = stateLabel(s.state);
                it.iconPath = new vscode.ThemeIcon(stateIcon(s.state));
                const differs = Object.entries(s.differs).map(([k, v]) =>
                    `${k}: ${[...v.main_only.map((x) => '−' + x), ...v.other_only.map((x) => '+' + x)].join(', ')}`);
                it.tooltip = [s.key, ...differs].join('\n');
                it.contextValue = s.main && s.other ? 'octavo.translationSection' : 'octavo.translationLone';
                it.command = { command: 'octavo.translationOpen', title: '', arguments: [node] };
                return it;
            }
            case 'revise': {
                const it = new vscode.TreeItem(vscode.l10n.t('Revising'), C);
                it.iconPath = new vscode.ThemeIcon('checklist');
                const r = this.revising.get(node.doc.name);
                if (r) {
                    it.description = vscode.l10n.t('{0} to reread', String(r.findings.length));
                }
                it.tooltip = vscode.l10n.t('The places to reread (octavo revise): where a rule applies, long sentences, abbreviations before their definition, and more. A dot marks one new since the last recorded pass.');
                return it;
            }
            case 'rfinding': {
                const f = node.f;
                const it = new vscode.TreeItem(f.title, N);
                it.description = `${f.line}  ${f.text}`;
                it.iconPath = new vscode.ThemeIcon(findingIcon(f));
                it.tooltip = [`${f.file}:${f.line}`, f.rule, f.note, f.text].filter((x) => x).join('\n');
                it.contextValue = 'octavo.reviseFinding';
                it.command = { command: 'octavo.reviseOpen', title: '', arguments: [node] };
                return it;
            }
            case 'writing': {
                const it = new vscode.TreeItem(vscode.l10n.t('Writing rules'), C);
                it.iconPath = new vscode.ThemeIcon('whole-word');
                const r = this.writing.get(node.doc.name);
                if (r) {
                    it.description = (r.packs.join(' → ') || vscode.l10n.t('none'))
                        + (r.chosen_here ? '' : r.chosen ? '  ' + vscode.l10n.t('(project)') : '  ' + vscode.l10n.t('(every pack)'));
                }
                it.tooltip = vscode.l10n.t('The rules and phrase bank the AI follows for this manuscript (octavo writing)');
                return it;
            }
            case 'pack': {
                const files = node.report.files.filter((f) => f.pack === node.name);
                const it = new vscode.TreeItem(node.name, C);
                it.iconPath = new vscode.ThemeIcon('package');
                it.description = vscode.l10n.t('{0} of {1} files used here', files.filter((f) => f.used).length, files.length);
                return it;
            }
            case 'wfile': {
                const f = node.f;
                const it = new vscode.TreeItem(f.title, f.items.length ? C : N);
                const why = { applies: vscode.l10n.t('another kind of document'), lang: vscode.l10n.t('another language'),
                              off: vscode.l10n.t('turned off'), section: '' }[f.skipped ?? ''] ?? f.skipped;
                const secs = f.section.filter((x) => x !== 'all');
                it.description = [f.kind === 'rules' ? vscode.l10n.t('rules') : vscode.l10n.t('phrases'),
                                  secs.length ? secs.join(', ') : vscode.l10n.t('every section'),
                                  why ? vscode.l10n.t('not used: {0}', why) : ''].filter(Boolean).join(' · ');
                it.iconPath = new vscode.ThemeIcon(f.skipped && f.skipped !== 'section' ? 'circle-slash'
                    : f.kind === 'rules' ? 'law' : 'quote');
                it.tooltip = f.path;
                const uri = resolvePathFromTool(f.path);
                if (uri) {
                    it.command = { command: 'vscode.open', title: '', arguments: [uri] };
                }
                return it;
            }
            case 'witem': {
                const off = node.it.off;
                const it = new vscode.TreeItem(node.it.title, N);
                it.description = off ? vscode.l10n.t('turned off') : '';
                it.iconPath = new vscode.ThemeIcon(off ? 'circle-slash' : 'circle-small-filled');
                it.tooltip = node.it.id;
                it.contextValue = off ? 'octavo.writingItemOff' : 'octavo.writingItem';
                const uri = resolvePathFromTool(node.f.path);
                if (uri) {
                    const at = new vscode.Range(node.it.line - 1, 0, node.it.line - 1, 0);
                    it.command = { command: 'vscode.open', title: '', arguments: [uri, { selection: at }] };
                }
                return it;
            }
            case 'setting': {
                const it = new vscode.TreeItem(node.s.label, N);
                // 文書の設定なら「この原稿に書いた値」か「プロジェクトの値」か、
                // プロジェクトの設定なら「書いた値」か「既定」か
                const inherited = node.doc ? vscode.l10n.t('(project)') : vscode.l10n.t('(default)');
                it.description = show(node.s.value) + (node.s.explicit ? '' : '  ' + inherited);
                it.tooltip = `${node.s.key} = ${JSON.stringify(node.s.value)}`;
                it.iconPath = new vscode.ThemeIcon(node.s.explicit ? 'circle-filled' : 'circle-outline');
                it.command = { command: 'octavo.editSetting', title: '',
                               arguments: [node.s, node.doc] };
                return it;
            }
            case 'action': {
                const it = new vscode.TreeItem(node.label, N);
                it.iconPath = new vscode.ThemeIcon(node.icon);
                it.tooltip = node.tooltip;
                it.description = node.description;
                it.command = { command: node.command, title: node.label,
                               arguments: node.args ?? [] };
                return it;
            }
            case 'message':
                return new vscode.TreeItem(node.label, N);
            case 'info': {
                const it = new vscode.TreeItem(node.label, N);
                it.description = node.description;
                it.tooltip = node.tooltip;
                it.iconPath = new vscode.ThemeIcon(node.icon);
                if (node.command) {
                    it.command = { command: node.command, title: node.label, arguments: node.args ?? [] };
                }
                return it;
            }
        }
    }

    // -- 変える ----------------------------------------------------------
    /** 1つの設定を選ばせて書き換える。値の検査は CLI（confedit.py）がやる。 */
    async edit(s: Setting, doc?: string): Promise<boolean> {
        const back = doc
            ? vscode.l10n.t('Follow the project ({0})', show(s.default))
            : vscode.l10n.t('Back to the default ({0})', show(s.default));
        let raw: string | null | undefined;          // null = 既定（文書ならプロジェクト）に戻す
        if (doc) {
            // 文書の設定は原稿の冒頭を書き換える。未保存の編集があるとぶつかるので先に保存させる
            const src = this.docs?.find((d) => d.name === doc)?.src;
            const open = src ? vscode.workspace.textDocuments.find(
                (d) => d.uri.fsPath === resolvePathFromTool(src)?.fsPath) : undefined;
            if (open?.isDirty) {
                void vscode.window.showWarningMessage(vscode.l10n.t(
                    'Save {0} first: its settings are written at the top of the manuscript.',
                    open.uri.path.split('/').pop() ?? doc));
                return false;
            }
        }
        const title = doc ? `${doc}: ${s.label} (${s.key})` : `${s.label} (${s.key})`;
        if (s.kind === 'packs') {
            // 文章のルールのパック: 一般的なものから1つずつ選ぶ
            const d = doc ? this.docs?.find((x) => x.name === doc) : undefined;
            const cwd = await this.cwd();
            if (!cwd || (doc && !d)) {
                return false;
            }
            const done = await choosePacks(cwd, d, Array.isArray(s.value) ? s.value as string[] : null);
            if (done) {
                this.refresh();
            }
            return done;
        }
        if (s.kind === 'collections') {
            // Zotero のコレクション: Zotero の一覧（木）から選ぶ専用の画面で
            await vscode.commands.executeCommand(s.key === 'zotero_linked' ? 'octavo.chooseLinkedCollections'
                                                                            : 'octavo.chooseZoteroCollection');
            return true;
        }
        if (s.kind === 'multi') {
            // 出力形式など: いくつでも選ぶ。何も選ばなければプロジェクトの値に戻す
            const now = Array.isArray(s.value) ? s.value as string[] : [];
            const picked = await vscode.window.showQuickPick(
                s.choices.filter((c): c is string => c !== null)
                    .map((c) => ({ label: c, picked: now.includes(c) })),
                { canPickMany: true, title,
                  placeHolder: vscode.l10n.t('Pick none to go back ({0})', show(s.default)) });
            if (!picked) {
                return false;
            }
            raw = picked.length ? picked.map((p) => p.label).join(',') : null;
        } else if (s.kind === 'suggest') {
            // 引用の書式など: よく使うものから選ぶか、名前を打つ
            const items: (vscode.QuickPickItem & { raw: string | null | 'ask' })[] =
                s.choices.filter((c): c is string => c !== null).map((c) => ({
                    label: c, raw: c, description: c === s.value ? vscode.l10n.t('now') : undefined }));
            items.push({ label: vscode.l10n.t('Enter another…'), raw: 'ask' },
                       { label: back, raw: null });
            const picked = await vscode.window.showQuickPick(items, {
                title, placeHolder: vscode.l10n.t('now: {0}', show(s.value)) });
            if (!picked) {
                return false;
            }
            if (picked.raw === 'ask') {
                const typed = await vscode.window.showInputBox({
                    title, value: typeof s.value === 'string' ? s.value : '' });
                if (!typed?.trim()) {
                    return false;
                }
                raw = typed.trim();
            } else {
                raw = picked.raw;
            }
        } else if (s.kind === 'bool' || s.kind === 'choice' || s.kind === 'color') {
            const items: (vscode.QuickPickItem & { raw: string | null | 'ask' })[] = [];
            if (s.kind === 'bool') {
                items.push({ label: vscode.l10n.t('on'), raw: 'true' },
                           { label: vscode.l10n.t('off'), raw: 'false' });
            } else if (s.kind === 'choice') {
                s.choices.forEach((c, i) => {
                    items.push({ label: c === null ? vscode.l10n.t('none') : c,
                                 description: s.samples?.[i],
                                 raw: c === null ? 'none' : c });
                });
            } else {
                items.push({ label: vscode.l10n.t('Enter a colour (#RRGGBB)…'), raw: 'ask' },
                           { label: vscode.l10n.t('No accent (plain black)'), raw: 'none' });
            }
            items.push({ label: back, raw: null });
            const picked = await vscode.window.showQuickPick(items, {
                title,
                placeHolder: vscode.l10n.t('now: {0}', show(s.value)),
            });
            if (!picked) {
                return false;
            }
            if (picked.raw === 'ask') {
                raw = await vscode.window.showInputBox({
                    title,
                    value: typeof s.value === 'string' ? s.value : '#0e2f92',
                    validateInput: (v) => (/^#[0-9a-fA-F]{6}$/.test(v.trim()) ? undefined
                        : vscode.l10n.t('Write it as #RRGGBB')),
                });
                if (raw === undefined) {
                    return false;
                }
            } else {
                raw = picked.raw;
            }
        } else {
            const typed = await vscode.window.showInputBox({
                title,
                value: s.value === null || s.value === undefined ? '' : String(s.value),
                prompt: doc
                    ? vscode.l10n.t('Leave it empty to follow the project ({0})', show(s.default))
                    : vscode.l10n.t('Leave it empty to go back to the default ({0})',
                                    show(s.default)),
            });
            if (typed === undefined) {
                return false;
            }
            raw = typed.trim() === '' ? null : typed.trim();
        }

        const cwd = await this.cwd();
        if (!cwd) {
            return false;
        }
        const args = raw === null ? ['config', 'unset', s.key, '--json']
                                  : ['config', 'set', s.key, raw, '--json'];
        if (doc) {
            args.push('--doc', doc);
        }
        const r = await runCapture(cwd, args, 30000);
        const got = lastJson<SetReport>(r.stdout);
        if (!got || !got.ok) {
            void vscode.window.showErrorMessage(
                got?.error ?? (r.stderr.trim() || vscode.l10n.t('Could not change {0}.', s.key)));
            return false;
        }
        this.refresh();
        return true;
    }

    // -- 文章のルール ------------------------------------------------------
    private async loadTranslation(other: string): Promise<TranslationReport | null> {
        if (!this.translation.has(other)) {
            const cwd = await this.cwd();
            this.translation.set(other, cwd ? (await fetchTranslation(cwd, other, this.log)) ?? null : null);
        }
        return this.translation.get(other) ?? null;
    }

    private async loadRevise(doc: string): Promise<ReviseReport | null> {
        if (!this.revising.has(doc)) {
            const cwd = await this.cwd();
            this.revising.set(doc, cwd ? (await fetchRevise(cwd, doc, this.log)) ?? null : null);
        }
        return this.revising.get(doc) ?? null;
    }

    /** 設定のあるフォルダ（CLI を動かす場所）。 */
    async workdir(): Promise<string | undefined> {
        return this.cwd();
    }

    private async loadWriting(doc: string): Promise<WritingReport | null> {
        if (!this.writing.has(doc)) {
            const cwd = await this.cwd();
            this.writing.set(doc, cwd ? (await fetchWriting(cwd, doc, this.log)) ?? null : null);
        }
        return this.writing.get(doc) ?? null;
    }

    async choosePacks(doc?: DocInfo): Promise<boolean> {
        const cwd = await this.cwd();
        if (!cwd) {
            return false;
        }
        const now = doc ? (await this.loadWriting(doc.name))?.packs ?? null : null;
        const done = await choosePacks(cwd, doc, now);
        if (done) {
            this.refresh();
        }
        return done;
    }

    async toggleWriting(node: { doc: DocInfo; it: WritingItem; report: WritingReport }): Promise<void> {
        const cwd = await this.cwd();
        if (cwd && await toggleItem(cwd, node.doc, node.report, node.it.id)) {
            this.writing.delete(node.doc.name);
            this.changed.fire(undefined);
        }
    }

    async writingShow(): Promise<void> {
        const cwd = await this.cwd();
        const docs = await this.loadDocs();
        if (cwd && docs) {
            await showHere(cwd, docs);
        }
    }

    async openConfig(): Promise<void> {
        await this.cwd();
        if (this.configUri) {
            await vscode.window.showTextDocument(this.configUri);
        }
    }
}
