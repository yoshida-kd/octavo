// setup.ts — 道具がそろっているかを見て、足りなければ「セットアップ」を出す。
//
// そろっているかは `octavo doctor --json` が決める（ここで which を並べ直したりしない）。
// 入れるのは .vsix に同梱した setup.sh（リポジトリ直下のもののコピー）。sudo の
// パスワードを打ってもらうのでターミナルで実行し、閉じたらもう一度確かめる。
// octavo 本体も setup.sh が PyPI から入れるので、拡張機能を入れたあとは
// ボタン1つで済む（clone も pip も要らない）。
import * as os from 'os';
import * as vscode from 'vscode';
import { fetchTool } from './needs';
import { Askpass } from './askpass';
import { bundledRustPath, canSetupInBackground, spawnSetupScript, refreshWindowsPath, runCapture, runCliUpdate, runSetupScript, runStreaming } from './runner';

/** `octavo doctor --json` のうち、ここで読むもの。 */
export interface DoctorReport {
    version: string;
    /** clone から動いていればその場所。setup は clone を入れ替えない。 */
    clone: string | null;
    ready: boolean;
    missing: string[];
    analysis: Record<string, boolean>;
    /** VS Code の R 拡張機能用（R がなければ null、古い CLI にはない）。 */
    r_editor?: REditor | null;
}

/** `octavo doctor --json` の r_editor。 */
export interface REditor {
    languageserver: boolean;
    /** 利用者の R のライブラリ（R_LIBS_USER）。R 拡張機能の r.libPaths に足す。 */
    library: string | null;
}

/** doctor --json の analysis のキーを、「足りないもの」の一覧に出す名前にする。 */
function analysisLabel(key: string): string {
    // セットアップ（setup.sh）が apt で入れる、R のパッケージが読み込むライブラリ（libglpk など）
    if (key === 'r_syslibs') { return vscode.l10n.t('system libraries for R packages'); }
    return key;
}

/**
 * CLI が古くて、渡した引数やコマンドを知らないとき（argparse のエラー）の説明。
 * 拡張機能が先に新しくなると起きる。生のエラーを見せても何が起きたか分からないので言い換える。
 */
export function oldCliMessage(text: string): string | undefined {
    return /unrecognized arguments|invalid choice/.test(text)
        ? vscode.l10n.t('Octavo: the octavo command is older than this extension and does not know this yet. Update it (Environment → Update the Environment), then try again.')
        : undefined;
}

/** 古い CLI なら説明とセットアップのボタンを出して true を返す。 */
export function showIfOldCli(text: string): boolean {
    const msg = oldCliMessage(text);
    if (!msg) {
        return false;
    }
    const act = vscode.l10n.t('Set up');
    void vscode.window.showWarningMessage(msg, act).then((p) => {
        if (p === act) {
            void vscode.commands.executeCommand('octavo.setup');
        }
    });
    return true;
}

export type ToolState =
    | { kind: 'ok'; report: DoctorReport }
    | { kind: 'no-cli' }
    // Python の octavo は無いが、同梱の Rust の octavo で PDF とプレビューは足りる。
    // 起動時には何も言わず、Word・分析など要るときに入れるかを聞く（needs.ts）
    | { kind: 'core' }
    | { kind: 'outdated'; have: string; clone?: string }
    | { kind: 'incomplete'; report: DoctorReport; lacks: string[] };

/** '0.1.10' と '0.1.9' を数として比べる。a < b なら負。 */
export function compareVersions(a: string, b: string): number {
    const pa = a.split('.').map((x) => parseInt(x, 10) || 0);
    const pb = b.split('.').map((x) => parseInt(x, 10) || 0);
    for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
        const d = (pa[i] ?? 0) - (pb[i] ?? 0);
        if (d !== 0) {
            return d;
        }
    }
    return 0;
}

export class SetupManager {
    private running = false;

    constructor(private readonly context: vscode.ExtensionContext,
                private readonly output: vscode.OutputChannel,
                private readonly onReady: () => void) {}

    private get version(): string {
        return String(this.context.extension.packageJSON.version ?? '0');
    }

    /** 準備を済ませたかを覚えておくキー。Remote-SSH ならサーバごとに別。 */
    private get hostKey(): string {
        return `${vscode.env.remoteName ?? 'local'}:${os.hostname()}:${this.version}`;
    }

    /** 最後に確かめた結果（プレビューを開いたときの知らせに使う）。 */
    private lastState: ToolState | undefined;
    /** この窓で、古い octavo コマンドのことをプレビューで知らせたか。 */
    private warnedOutdated = false;

    async check(): Promise<ToolState> {
        this.lastState = await this.checkNow();
        return this.lastState;
    }

    private async checkNow(): Promise<ToolState> {
        const r = await runCapture(os.homedir(), ['doctor', '--json'], 90000);
        const text = r.stdout.trim();
        const at = text.lastIndexOf('\n{');
        try {
            const report = JSON.parse(at >= 0 ? text.slice(at + 1) : text) as DoctorReport;
            if (compareVersions(report.version, this.version) < 0) {
                return { kind: 'outdated', have: report.version, clone: report.clone ?? undefined };
            }
            const lacks = [...report.missing,
                ...Object.entries(report.analysis).filter(([, ok]) => !ok).map(([k]) => analysisLabel(k))];
            return lacks.length ? { kind: 'incomplete', report, lacks } : { kind: 'ok', report };
        } catch {
            // --json に対応していない古い octavo か、octavo そのものがない
            const v = await runCapture(os.homedir(), ['--version'], 20000);
            const m = /octavo (\S+)/.exec(v.stdout);
            if (m) {
                return { kind: 'outdated', have: m[1] };
            }
            return bundledRustPath() ? { kind: 'core' } : { kind: 'no-cli' };
        }
    }

    private describe(state: ToolState): string {
        switch (state.kind) {
            case 'no-cli':
            case 'core':
                return vscode.l10n.t('Octavo: the tools it needs (Typst, Quarto, R, …) are not installed yet.');
            case 'outdated':
                if (state.clone) {
                    return vscode.l10n.t('Octavo: the octavo command ({0}) is older than this extension ({1}). '
                        + 'It runs from the git clone {2}, which the setup leaves alone: update it with git pull.',
                        state.have, this.version, state.clone);
                }
                return vscode.l10n.t('Octavo: the octavo command ({0}) is older than this extension ({1}).',
                    state.have, this.version);
            case 'incomplete':
                return vscode.l10n.t('Octavo: some tools are missing: {0}', state.lacks.join(', '));
            default:
                return '';
        }
    }

    /** 起動時に一度。そろっていれば黙る。済ませた・断ったことは覚えておく。 */
    async checkOnStartup(): Promise<void> {
        const done = this.context.globalState.get<string[]>('octavo.setupDone', []);
        const dismissed = this.context.globalState.get<string[]>('octavo.setupDismissed', []);
        if (done.includes(this.hostKey) || dismissed.includes(this.hostKey)) {
            return;
        }
        const state = await this.check();
        if (state.kind === 'ok') {
            await this.remember('octavo.setupDone');
            return;
        }
        if (state.kind === 'core') {
            return;
        }
        const later = vscode.l10n.t('Not now');
        const never = vscode.l10n.t('Don\'t ask again');
        // clone は setup では更新されないので、「セットアップ」の代わりに git pull を渡す
        const clone = state.kind === 'outdated' ? state.clone : undefined;
        const update = state.kind === 'outdated' && !clone;
        const act = clone ? vscode.l10n.t('Copy the git pull command')
            : update ? vscode.l10n.t('Update octavo') : vscode.l10n.t('Set up');
        if (update) {
            this.warnedOutdated = true;
        }
        const picked = await vscode.window.showWarningMessage(this.describe(state), act, later, never);
        if (picked === act) {
            if (clone) {
                await this.copyPull(clone);
            } else if (update) {
                this.updateCli();
            } else {
                this.runSetup();
            }
        } else if (picked === never) {
            await this.remember('octavo.setupDismissed');
        }
    }

    /**
     * プレビューを開くとき。octavo コマンドが拡張機能より古ければ、この窓で一度だけ知らせる
     * （古いコマンドは速いプレビューの仕組みを持たない。起動時の知らせは見落とされやすい）。
     */
    async warnIfOutdated(): Promise<void> {
        const dismissed = this.context.globalState.get<string[]>('octavo.setupDismissed', []);
        if (this.warnedOutdated || dismissed.includes(this.hostKey)) {
            return;
        }
        this.warnedOutdated = true;
        const state = this.lastState ?? await this.check();
        if (state.kind !== 'outdated') {
            return;
        }
        const act = state.clone ? vscode.l10n.t('Copy the git pull command') : vscode.l10n.t('Update octavo');
        const picked = await vscode.window.showWarningMessage(vscode.l10n.t(
            'Octavo: the octavo command ({0}) is older than this extension ({1}), so the preview runs the old, slower way. Update it, then reload the window.',
            state.have, this.version), act);
        if (picked === act) {
            if (state.clone) {
                await this.copyPull(state.clone);
            } else {
                this.updateCli();
            }
        }
    }

    /** octavo コマンドだけを拡張機能と同じ版に入れ替える。同梱の octavo があれば、ターミナルを開かずに
     *  `octavo tool-get octavo-kit`（uv も無ければ取ってくる）。無ければ今までどおりターミナルで uv。 */
    updateCli(): void {
        if (this.running) {
            void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: the setup is already running.'));
            return;
        }
        this.running = true;
        if (bundledRustPath()) {
            void fetchTool('octavo-kit', this.output, true).then(async (ok) => {
                this.running = false;
                if (ok) {
                    await this.afterSetup();
                }
            });
            return;
        }
        runCliUpdate(this.version, vscode.l10n.t('Press Enter to close this terminal'), () => {
            this.running = false;
            void this.afterSetup();
        });
    }

    private async copyPull(clone: string): Promise<void> {
        await vscode.env.clipboard.writeText(`git -C "${clone}" pull`);
        void vscode.window.showInformationMessage(vscode.l10n.t(
            'Octavo: copied. Run it in a terminal, then reload the window.'));
    }

    private async remember(key: string): Promise<void> {
        const list = this.context.globalState.get<string[]>(key, []);
        if (!list.includes(this.hostKey)) {
            await this.context.globalState.update(key, [...list, this.hostKey]);
        }
    }

    /** setup.sh を実行する。この機械の Linux / macOS なら裏で（パスワードは VS Code の入力欄）、
     *  ほか（Windows、WSL）はターミナルで。終わったら確かめ直して結果を知らせる。 */
    runSetup(): void {
        if (this.running) {
            void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: the setup is already running.'));
            return;
        }
        this.running = true;
        // setup/ には setup.sh と setup.ps1（Windows で直接動かすとき）がある
        const dir = this.context.asAbsolutePath('setup');
        if (canSetupInBackground()) {
            void this.runSetupInBackground(dir).then(() => {
                this.running = false;
                return this.afterSetup();
            });
            return;
        }
        const pressEnter = vscode.l10n.t('Press Enter to close this terminal');
        runSetupScript(dir, this.version, pressEnter, () => {
            this.running = false;
            void this.afterSetup();
        });
        void vscode.window.showInformationMessage(process.platform === 'win32'
            ? vscode.l10n.t('Octavo: the setup runs in the terminal. Windows may ask for '
                + 'permission for some installers. Close the terminal when it is done.')
            : vscode.l10n.t('Octavo: the setup runs in the terminal. It asks for your password '
                + 'once (sudo). Close the terminal when it is done.'));
    }

    private async runSetupInBackground(dir: string): Promise<void> {
        const askpass = Askpass.start(this.context.extensionPath);
        const title = vscode.l10n.t('Octavo: installing the tools');
        this.output.appendLine(`\n== ${title}`);
        try {
            const code = await vscode.window.withProgress(
                { location: vscode.ProgressLocation.Notification, title, cancellable: true },
                (progress, token) => new Promise<number | null>((resolve) => {
                    const child = spawnSetupScript(dir, this.version, askpass.script);
                    const onText = (b: Buffer) => {
                        // 色の指定（ESC[…m）は出力パネルでは読めないので外す
                        const text = b.toString().replace(/\x1b\[[0-9;]*m/g, '');
                        this.output.append(text);
                        const last = text.trim().split('\n').pop()?.trim();
                        if (last) {
                            progress.report({ message: last.slice(0, 120) });
                        }
                    };
                    child.stdout?.on('data', onText);
                    child.stderr?.on('data', onText);
                    token.onCancellationRequested(() => child.kill());
                    child.on('error', (e) => {
                        this.output.appendLine(e.message);
                        resolve(null);
                    });
                    child.on('close', (c) => resolve(c));
                }));
            // 失敗のわけは afterSetup が確かめ直して言う。パスワードを取り消したときだけ、ここで
            if (code !== 0 && askpass.cancelled) {
                void vscode.window.showWarningMessage(vscode.l10n.t('Octavo: the setup was stopped (no password).'));
            }
        } finally {
            askpass.dispose();
        }
    }

    private async afterSetup(): Promise<void> {
        await refreshWindowsPath();   // winget が足した PATH を拾う（Windows だけ）
        const state = await this.check();
        if (state.kind === 'ok') {
            await this.remember('octavo.setupDone');
            void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: everything is ready.'));
            this.onReady();
            return;
        }
        if (state.kind === 'outdated' && !state.clone) {
            // doctor --json に対応していない古い clone だと、どこから動いているかは分からない
            void vscode.window.showWarningMessage(vscode.l10n.t(
                'Octavo: the octavo command is still {0} after the setup. If it runs from a git clone, '
                + 'the setup leaves it alone (the terminal says where): update the clone with git pull.',
                state.have));
            return;
        }
        if (state.kind === 'outdated' && state.clone) {
            const copy = vscode.l10n.t('Copy the git pull command');
            const clone = state.clone;
            const p = await vscode.window.showWarningMessage(this.describe(state), copy);
            if (p === copy) {
                await this.copyPull(clone);
            }
            return;
        }
        const again = vscode.l10n.t('Run it again');
        const doctor = vscode.l10n.t('Check the Environment');
        const picked = await vscode.window.showWarningMessage(this.describe(state), again, doctor);
        if (picked === again) {
            this.runSetup();
        } else if (picked === doctor) {
            void vscode.commands.executeCommand('octavo.doctor');
        }
    }

    /**
     * 分析を足したときの環境づくり。道具（uv、なければ octavo そのもの）がなければ、
     * 失敗させる代わりにセットアップを勧める（分析を足すたびに失敗の通知が出ないように）。
     */
    async setupProjectEnvIfReady(cwd: string): Promise<boolean> {
        const state = await this.check();
        const noUv = (state.kind === 'ok' || state.kind === 'incomplete') && !state.report.analysis.uv;
        if (state.kind === 'no-cli' || state.kind === 'core' || noUv) {
            const act = vscode.l10n.t('Set up');
            const p = await vscode.window.showWarningMessage(vscode.l10n.t(
                'Octavo: the analysis environment needs uv (and R for an R analysis), which is not installed yet. Update the environment first; then set it up from Analysis → Set Up This Project\'s Analysis Environment.'),
                act);
            if (p === act) {
                this.runSetup();
            }
            return false;
        }
        return this.setupProjectEnv(cwd);
    }

    /**
     * VS Code の R 拡張機能は、補完などに languageserver を使う。renv のプロジェクトでは R が
     * プロジェクト専用のライブラリしか見ないので、プロジェクトごとに「入れますか」と聞かれ続ける。
     * 利用者のライブラリに依存ごと一度だけ入れ（octavo setup --r-editor）、R 拡張機能の
     * r.libPaths にそのライブラリを足すことを、一度だけ勧める。
     */
    async checkREditor(): Promise<void> {
        if (!vscode.extensions.getExtension('REditorSupport.r')) {
            return;
        }
        const dismissed = this.context.globalState.get<string[]>('octavo.rEditorDismissed', []);
        if (dismissed.includes(this.hostKey)) {
            return;
        }
        const state = await this.check();
        if (state.kind !== 'ok' && state.kind !== 'incomplete') {
            return;
        }
        const re = state.report.r_editor;
        if (!re || !re.library || !state.report.analysis.R) {
            return;
        }
        const conf = vscode.workspace.getConfiguration('r');
        const libs = conf.get<string[]>('libPaths', []) ?? [];
        if (re.languageserver && libs.includes(re.library)) {
            return;
        }
        const act = vscode.l10n.t('Do it');
        const later = vscode.l10n.t('Not now');
        const never = vscode.l10n.t('Don\'t ask again');
        const picked = await vscode.window.showInformationMessage(vscode.l10n.t(
            'Octavo: VS Code\'s R extension looks for the languageserver package inside each renv project, so it keeps asking to install it. Install it once in your own R library ({0}) and let the R extension use it?',
            re.library), act, later, never);
        if (picked === never) {
            await this.remember('octavo.rEditorDismissed');
            return;
        }
        if (picked !== act) {
            return;
        }
        if (!re.languageserver) {
            const title = vscode.l10n.t('Octavo: installing languageserver for the R extension');
            this.output.appendLine(`\n== ${title}`);
            const code = await vscode.window.withProgress(
                { location: vscode.ProgressLocation.Notification, title, cancellable: true },
                (progress, token) => runStreaming(os.homedir(), ['setup', '--r-editor'], (text) => {
                    this.output.append(text);
                    const last = text.trim().split('\n').pop()?.trim();
                    if (last) {
                        progress.report({ message: last.slice(0, 120) });
                    }
                }, token));
            if (code !== 0) {
                const show = vscode.l10n.t('Show the output');
                void vscode.window.showErrorMessage(
                    vscode.l10n.t('Octavo: could not install languageserver.'), show)
                    .then((p) => { if (p === show) { this.output.show(); } });
                return;
            }
        }
        if (!libs.includes(re.library)) {
            await conf.update('libPaths', [...libs, re.library], vscode.ConfigurationTarget.Global);
        }
        void vscode.window.showInformationMessage(vscode.l10n.t(
            'Octavo: done. Reopen an R file (or reload the window) and the R extension stops asking.'));
    }

    /** `octavo env`: プロジェクトの .venv と renv を用意する。出力は出力パネルへ。 */
    async setupProjectEnv(cwd: string): Promise<boolean> {
        const title = vscode.l10n.t('Octavo: setting up this project\'s analysis environment');
        this.output.appendLine(`\n== ${title}`);
        const code = await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Notification, title, cancellable: true },
            (progress, token) => runStreaming(cwd, ['env'], (text) => {
                this.output.append(text);
                const last = text.trim().split('\n').pop()?.trim();
                if (last) {
                    progress.report({ message: last.slice(0, 120) });
                }
            }, token));
        if (code === 0) {
            void vscode.window.showInformationMessage(vscode.l10n.t(
                'Octavo: the analysis environment is ready. Commit the records: requirements.txt, and renv.lock if you use R.'));
            return true;
        }
        const show = vscode.l10n.t('Show the output');
        void vscode.window.showErrorMessage(
            vscode.l10n.t('Octavo: setting up the analysis environment failed.'), show)
            .then((p) => { if (p === show) { this.output.show(); } });
        return false;
    }
}
