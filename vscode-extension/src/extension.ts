// extension.ts — 入口。コマンド登録とプロバイダの配線だけをここに置く。
//
// 実際のロジックは:
//   runner.ts       octavo CLI をどこで・どう実行するか（WSL 越し／直接）
//   bib.ts          `octavo checkbib --json` のキャッシュ
//   citations.ts    @key の補完・ホバー・挿入
//   diagnostics.ts  存在しない引用キー・書誌の傷への警告
//   values.ts       `octavo values --json` のキャッシュ
//   valueui.ts      {{名前}} の補完・ホバー・未解決への警告
//   setup.ts        道具がそろっているかを見て、足りなければ setup.sh を実行する
//   handouts.ts     講義ノートの回ごとの配布資料（手で、また保存のたびに）

import { fetchFonts } from './fonts';
import * as path from 'path';
import * as vscode from 'vscode';
import { BothLanguages } from './bothLanguages';
import { Runs } from './runs';
import { AnalysisUnit, fetchAnalysis, runAnalysisWithProgress } from './analysis';
import { BibCache } from './bib';
import { CitationCompletionProvider, CitationHoverProvider, fixMissingReferences, insertCitationCommand } from './citations';
import { DiagnosticsManager } from './diagnostics';
import { exportDocument } from './exportDoc';
import { AutoSave, setAutoSave } from './autoSave';
import { HandoutManager } from './handouts';
import { CardCache, CardHoverProvider } from './cards';
import { askPriorwork, chooseCollection, choosePriorworkWorkspace, currentCollections, login, priorworkLink,
         priorworkRequest, priorworkResolve, tidyCollection, whenRequestSent } from './literature';
import { Locks } from './locks';
import { DocInfo, PreviewManager } from './preview';
import { TableEditorProvider } from './tableEditor';
import { PdfViewProvider, openPdfWhenReady } from './pdfView';
import { registerViewerControls } from './viewerControls';
import { showProjectForm } from './projectForm';
import { QmdPreview } from './qmdPreview';
import { registerQmdCells } from './qmdCells';
import { registerQmdOutline } from './qmdOutline';
import { registerQmdEmbedded } from './qmdEmbedded';
import { FolderCheck } from './folderCheck';
import { Watches } from './watches';
import { fetchTool, Tool } from './needs';
import { RPackageCheck } from './rpackages';
import { quietVenvActivation } from './venvActivation';
import { migrateProject } from './migrate';
import { AddKind, addToProject } from './scaffold';
import { OctavoTree, Setting } from './sidebar';
import { copyMaterial, markMatched, openSection, TranslationSection } from './translation';
import { runTask } from './ai';
import { markFine, openFinding, ReviseFinding } from './revise';
import {
    CONFIG_GLOB, describeMode, dirOf, extraPathDirs, findBundledRust, findConfig, isConfigFile, refreshWindowsPath,
    resolvePathFromTool,
    runStreaming,
} from './runner';
import { Extra, SetupManager } from './setup';
import { ValuesCache } from './values';
import { ValueCompletionProvider, ValueDiagnostics, ValueHoverProvider } from './valueui';

// rust/src/config/tables.json の outputs（出力の名前）と手で合わせる（自動生成ではない）。
// 翻訳を引くので定数ではなく関数にしてある。
function targetItems(): (vscode.QuickPickItem & { id: string })[] {
    return [
        { id: 'pdf', label: '$(file-pdf) pdf', description: vscode.l10n.t('The PDF (your main.typ beside the manuscript, or the built-in layout)') },
        { id: 'slides', label: '$(vm) slides', description: vscode.l10n.t('Slides (one deck per session for lecture notes)') },
        { id: 'slides-handout', label: '$(vm) slides-handout', description: vscode.l10n.t('Slides to hand out: the same deck without .screen-only parts (answers), with .no-screen ones') },
        { id: 'poster', label: '$(layout) poster', description: vscode.l10n.t('A poster (A0 by default; the top-level headings make the cells)') },
        { id: 'script', label: '$(note) script', description: vscode.l10n.t('The speaker script for a deck (A4, with ::: notes)') },
        { id: 'word', label: '$(file) word', description: 'Word' },
        { id: 'tex', label: '$(file-text) tex', description: vscode.l10n.t('LuaLaTeX (needs TeX; body.tex, or a standalone .tex for handouts)') },
        { id: 'beamer', label: '$(vm) beamer', description: vscode.l10n.t('Talk and lecture slides (needs TeX; a standalone .tex)') },
    ];
}

export function activate(context: vscode.ExtensionContext): void {
    findBundledRust(context.extensionPath);
    const output = vscode.window.createOutputChannel('Octavo');
    // ビルド・チェック・診断はターミナルを開かず、出力パネルと「問題」欄に出す
    const runs = new Runs(output, () => tree.refresh());
    const watches = new Watches(output);
    context.subscriptions.push(watches);
    context.subscriptions.push(runs);
    // レイアウトのフォントが機械に無ければ取ってくる（裏で。済んでいれば何もしない）
    void fetchFonts(output);
    // 文献の操作はターミナルを開かずに走らせ、出力は出力パネルに残す。
    // 進み具合は通知に、失敗したら出力を見るボタンを出す
    let lastLine = '';
    const runLogged = async (cwd: string, args: string[], title: string,
                             notify: boolean): Promise<number | null> => {
        output.appendLine(`$ octavo ${args.join(' ')}`);
        lastLine = '';
        const code = await vscode.window.withProgress(
            { location: notify ? vscode.ProgressLocation.Notification : vscode.ProgressLocation.Window,
              title, cancellable: notify },
            (progress, token) => runStreaming(cwd, args, (text) => {
                output.append(text);
                const last = text.trim().split('\n').pop()?.trim();
                if (last) {
                    lastLine = last;
                    progress.report({ message: last.slice(0, 120) });
                }
            }, token));
        // notify でないもの（checkbib）は、見つけたものがあると 0 以外で終わる。結果は呼んだ側が言う
        if (notify && code !== 0 && code !== null) {
            const show = vscode.l10n.t('Show the output');
            void vscode.window.showErrorMessage(
                vscode.l10n.t('Octavo: octavo {0} failed: {1}', args.join(' '), lastLine), show)
                .then((p) => { if (p === show) { output.show(); } });
        }
        return code;
    };
    const cache = new BibCache();
    const cards = new CardCache();
    const diagnostics = new DiagnosticsManager(cache);
    const valuesCache = new ValuesCache();
    const valueDiagnostics = new ValueDiagnostics(valuesCache);
    const preview = new PreviewManager(context, (line) => output.appendLine(line), output);
    registerQmdCells(context);
    registerQmdOutline(context);
    registerQmdEmbedded(context);
    context.subscriptions.push(new FolderCheck(context));
    context.subscriptions.push(new BothLanguages(preview, (line) => output.appendLine(line)));
    context.subscriptions.push(new Locks(context, (line) => output.appendLine(line)));
    const qmdPreview = new QmdPreview((line) => output.appendLine(line), () => analysisRunning);
    context.subscriptions.push(new AutoSave((d) => preview.shows(d), (d, early) => preview.draft(d, early), (d) => preview.quick(d),
                                               (line) => output.appendLine(line)));
    const handouts = new HandoutManager(preview, (line) => output.appendLine(line));
    const rPackages = new RPackageCheck((line) => output.appendLine(line));
    const tree = new OctavoTree((line) => output.appendLine(line));
    whenRequestSent(() => tree.refresh());
    context.subscriptions.push(valuesCache, valueDiagnostics, preview, qmdPreview, handouts, rPackages, cards, tree,
        vscode.window.registerTreeDataProvider('octavo.project', tree),
        TableEditorProvider.register(context),
        PdfViewProvider.register(context),
        registerViewerControls());
    // 原稿・分析を足したあと: 一覧・値・引用を読み直す（見本なら値と書誌も増える）
    const afterAdding = (): void => {
        tree.refresh();
        void cache.refresh(true);
        void valuesCache.refresh(true);
    };
    const setup = new SetupManager(context, output, () => {
        tree.refresh();
        void cache.refresh(true);
        void valuesCache.refresh(true);
    });
    // 初めての分析を足したとき・新しいプロジェクトに分析を入れたときに、環境も整える
    const envFor = async (cwd: string): Promise<boolean> => {
        const ok = await setup.setupProjectEnvIfReady(cwd);
        tree.refreshAnalysis();
        void quietVenvActivation(context, (line) => output.appendLine(line));
        return ok;
    };

    // 準備が octavo と uv を入れる ~/.local/bin を、VS Code のターミナルにも足す
    // （ログインし直すまでは PATH に入っていないことが多い）。
    const extra = extraPathDirs();
    context.environmentVariableCollection.clear();
    if (extra.length) {
        context.environmentVariableCollection.prepend(
            'PATH', extra.join(path.delimiter) + path.delimiter);
    }

    const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 100);
    statusBar.command = 'octavo.build';
    statusBar.text = '$(book) Octavo';
    statusBar.tooltip = vscode.l10n.t('Runs: {0}', describeMode());
    statusBar.show();

    const updateStatusBar = (): void => {
        const report = cache.current;
        // 押して直せるのは「不足」のときだけ。それ以外の押した動きはビルドのまま
        statusBar.command = 'octavo.build';
        statusBar.tooltip = vscode.l10n.t('Runs: {0}', describeMode());
        if (!report) {
            statusBar.text = '$(book) Octavo';
            statusBar.backgroundColor = undefined;
            return;
        }
        if (report.missing.length > 0) {
            statusBar.command = 'octavo.fixMissingReferences';
            statusBar.tooltip = vscode.l10n.t('Click to see which ones and how to fix them');
            statusBar.text = '$(warning) ' +
                vscode.l10n.t('Octavo: {0} references missing', report.missing.length);
            statusBar.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
        } else {
            statusBar.text = '$(check) ' + vscode.l10n.t('Octavo: references OK');
            statusBar.backgroundColor = undefined;
        }
    };

    context.subscriptions.push(
        output,
        cache,
        diagnostics,
        statusBar,
        cache.onDidUpdate(() => updateStatusBar()),
        cache.onError((msg) => {
            output.appendLine(`[${vscode.l10n.t('error')}] ${msg}`);
        }),
    );

    // -- 新しく開いた Markdown にも、すでにあるキャッシュから即座に反映する ---
    context.subscriptions.push(
        vscode.workspace.onDidOpenTextDocument((doc) => {
            if (doc.languageId === 'markdown') {
                diagnostics.applyToMarkdown(doc, cache.current);
                valueDiagnostics.applyToMarkdown(doc, valuesCache.current);
            }
        }),
        vscode.workspace.onDidSaveTextDocument((doc) => {
            const isRelevant = doc.languageId === 'markdown' || doc.fileName.endsWith('.bib') ||
                isConfigFile(doc.fileName);
            if (isRelevant && vscode.workspace.getConfiguration('octavo')
                .get<boolean>('diagnosticsOnSave', true)) {
                void cache.refresh(true);
                void valuesCache.refresh(true);
            }
        }),
    );

    // -- IntelliSense ---------------------------------------------------
    context.subscriptions.push(
        vscode.languages.registerCompletionItemProvider(
            { language: 'markdown' }, new CitationCompletionProvider(cache), '@'),
        vscode.languages.registerHoverProvider(
            { language: 'markdown' }, new CitationHoverProvider(cache)),
        vscode.languages.registerHoverProvider({ language: 'markdown' }, new CardHoverProvider(cards)),
        // `{` を打った時点で候補を出す（2つ目の `{` まで待つと遅い）
        vscode.languages.registerCompletionItemProvider(
            { language: 'markdown' }, new ValueCompletionProvider(valuesCache), '{'),
        vscode.languages.registerHoverProvider(
            { language: 'markdown' }, new ValueHoverProvider(valuesCache)),
    );

    // -- 補助関数 ---------------------------------------------------------
    let analysisRunning = false;
    async function runAnalysis(cwd: string, names: string[]): Promise<void> {
        if (analysisRunning) {
            void vscode.window.showInformationMessage(
                vscode.l10n.t('Octavo: the analysis is already running.'));
            return;
        }
        analysisRunning = true;
        try {
            await runAnalysisWithProgress(cwd, names, output);
        } finally {
            analysisRunning = false;
        }
        tree.refreshAnalysis();
        void valuesCache.refresh(true);
        await preview.rebuildIfOpen();
    }

    async function requireConfig(): Promise<vscode.Uri | undefined> {
        const configUri = await findConfig();
        if (!configUri) {
            const choice = await vscode.window.showWarningMessage(
                vscode.l10n.t('No octavo.toml in this workspace.'),
                vscode.l10n.t('New project'), vscode.l10n.t('Cancel'));
            if (choice === vscode.l10n.t('New project')) {
                await vscode.commands.executeCommand('octavo.init');
            }
            return undefined;
        }
        return configUri;
    }

    async function pickTargets(): Promise<string[] | undefined> {
        const defaults = vscode.workspace.getConfiguration('octavo')
            .get<string[]>('defaultTargets', []);
        if (defaults && defaults.length > 0) {
            return defaults;
        }
        const picked = await vscode.window.showQuickPick(targetItems(), {
            title: vscode.l10n.t(
                'Pick the formats (several is fine; none means the configured default)'),
            canPickMany: true,
        });
        if (picked === undefined) {
            return undefined; // Esc でキャンセル
        }
        return picked.map((p) => p.id);
    }

    // -- コマンド ----------------------------------------------------------
    context.subscriptions.push(
        vscode.commands.registerCommand('octavo.build', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            const targets = await pickTargets();
            if (targets === undefined) return;

            const docName = await vscode.window.showInputBox({
                title: vscode.l10n.t(
                    'Document name (empty builds every document in octavo.toml)'),
                placeHolder: vscode.l10n.t(
                    'e.g. example-paper / example-talk / example-lecture / example-lecture-03'),
            });
            if (docName === undefined) return; // Esc

            const compilePick = await vscode.window.showQuickPick(
                [{ label: vscode.l10n.t('Convert only (default)'), value: false },
                 { label: vscode.l10n.t(
                     'Typeset as well (--compile; runs latexmk / typst compile)'), value: true }],
                { title: vscode.l10n.t('Typeset as well?') });
            if (compilePick === undefined) return;

            const args = ['build'];
            if (docName.trim()) args.push(docName.trim());
            if (targets.length > 0) args.push('--to', targets.join(','));
            if (compilePick.value) args.push('--compile');
            await runs.build(dirOf(configUri), args, docName.trim() || undefined);
        }),

        vscode.commands.registerCommand('octavo.export', async () => {
            const configUri = await requireConfig();
            if (configUri) await exportDocument(dirOf(configUri), runs, targetItems());
        }),

        vscode.commands.registerCommand('octavo.buildAll', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            await runs.build(dirOf(configUri), ['build', '--to', 'all']);
        }),

        vscode.commands.registerCommand('octavo.watch', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            const targets = await pickTargets();
            if (targets === undefined) return;
            const args = ['watch'];
            if (targets.length > 0) args.push('--to', targets.join(','));
            watches.startOctavo(dirOf(configUri), args);
        }),

        // octavo.watch（原稿の Markdown をmtime監視してpandocで作り直す）とは別物。
        // こちらは開いている .typ ファイル自体を typst の差分コンパイラで直接
        // watch する（octavo build を経由しない）。手で編集する main.typ の
        // プリアンブル調整などで使う想定。
        vscode.commands.registerCommand('octavo.watchTypstFile', async () => {
            const doc = vscode.window.activeTextEditor?.document;
            if (!doc || !doc.fileName.toLowerCase().endsWith('.typ')) {
                void vscode.window.showWarningMessage(
                    vscode.l10n.t(
                        'Octavo: open a .typ file in the active editor first.'));
                return;
            }
            const fileUri = doc.uri;
            const autoOpen = vscode.workspace.getConfiguration('octavo')
                .get<boolean>('typstAutoOpenPdf', true);
            // PDF は Octavo のビューアで横に開き、書き換わるたびに読み直す（pdfView.ts）。
            // 組めなければ、出力パネルと「問題」欄がわけを言う
            watches.startTypst(fileUri.fsPath, (pdf) => {
                if (autoOpen) {
                    void openPdfWhenReady(vscode.Uri.file(pdf));
                }
            });
        }),
        vscode.commands.registerCommand('octavo.stopWatching', () => watches.pickAndStop()),
        // サイドバーの「環境の確認」の行から: 足りない道具を取ってくる / octavo コマンドを入れ替える
        vscode.commands.registerCommand('octavo.fetchTool', async (tool: Tool) => {
            if (await fetchTool(tool, output)) {
                tree.refresh();
            }
        }),
        vscode.commands.registerCommand('octavo.updateCli', () => setup.updateCli()),

        vscode.commands.registerCommand('octavo.preview', () => { void setup.warnIfOutdated(); return preview.open(); }),

        // -- アクティビティバー ------------------------------------------------
        vscode.commands.registerCommand('octavo.sidebarRefresh', () => tree.refresh()),
        vscode.commands.registerCommand('octavo.openConfig', () => tree.openConfig()),
        vscode.commands.registerCommand('octavo.writingShow', () => tree.writingShow()),
        // 決まった頼みごと（校正・要約・文字起こし）を AI に。答えは横に開く（原稿は書き換えない）
        vscode.commands.registerCommand('octavo.aiRun', (uri?: vscode.Uri) =>
            runTask((line) => output.appendLine(line), uri instanceof vscode.Uri ? uri : undefined)),
        // 言語違いの原稿（<名前>.en.md）: 足す・節を開く・合わせたと記録する・AI に渡す材料を写す
        vscode.commands.registerCommand('octavo.addTranslation', async (node?: { doc?: DocInfo; lang?: 'ja' | 'en' }) => {
            if (!node?.doc) return;
            const kind = node.doc.profile === 'paper' ? 'paper' : 'lecture';
            const lang = node.lang ?? (node.doc.lang === 'ja' ? 'en' : 'ja');
            if (await addToProject((line) => output.appendLine(line), { kind, name: node.doc.name, lang })) {
                afterAdding();
            }
        }),
        vscode.commands.registerCommand('octavo.reviseOpen', async (node?: { f?: ReviseFinding }) => {
            const cwd = await tree.workdir();
            if (node?.f && cwd) await openFinding(cwd, node.f);
        }),
        vscode.commands.registerCommand('octavo.reviseFine', async (node?: { doc?: DocInfo; f?: ReviseFinding }) => {
            const cwd = await tree.workdir();
            if (!node?.f || !node.doc || !cwd) return;
            if (await markFine(cwd, node.doc.name, node.f, (line) => output.appendLine(line))) {
                tree.refreshTranslation();
            }
        }),
        vscode.commands.registerCommand('octavo.translationOpen', async (node?: { s?: TranslationSection }) => {
            const cwd = await tree.workdir();
            if (node?.s && cwd) await openSection(cwd, node.s);
        }),
        vscode.commands.registerCommand('octavo.translationMark', async (node?: { other?: string; s?: TranslationSection }) => {
            const cwd = await tree.workdir();
            if (!node?.other || !cwd) return;
            if (await markMatched(cwd, node.other, node.s?.key, (line) => output.appendLine(line))) {
                tree.refreshTranslation();
            }
        }),
        vscode.commands.registerCommand('octavo.translationCopy', async (node?: { other?: string; s?: TranslationSection }) => {
            const cwd = await tree.workdir();
            if (node?.other && node.s && cwd) await copyMaterial(cwd, node.other, node.s.key);
        }),
        vscode.commands.registerCommand('octavo.choosePacks', (node?: { doc?: DocInfo }) => tree.choosePacks(node?.doc)),
        vscode.commands.registerCommand('octavo.writingItemOff', (node: Parameters<OctavoTree['toggleWriting']>[0]) =>
            node && tree.toggleWriting(node)),
        vscode.commands.registerCommand('octavo.writingItemOn', (node: Parameters<OctavoTree['toggleWriting']>[0]) =>
            node && tree.toggleWriting(node)),
        vscode.commands.registerCommand('octavo.editSetting', async (s: Setting, doc?: string) => {
            if (s && await tree.edit(s, doc)) {
                await preview.rebuildIfOpen();      // 変えた結果がすぐ見えるように
            }
        }),
        vscode.commands.registerCommand('octavo.previewDoc', async (node: { doc?: { src: string } }) => {
            const uri = node?.doc ? resolvePathFromTool(node.doc.src) : undefined;
            if (!uri) return;
            await vscode.window.showTextDocument(uri, { viewColumn: vscode.ViewColumn.One });
            void setup.warnIfOutdated();
            await preview.open();
        }),
        vscode.commands.registerCommand('octavo.buildDoc', async (node: { doc?: { name: string } }) => {
            const configUri = await requireConfig();
            if (!configUri || !node?.doc) return;
            await runs.build(dirOf(configUri), ['build', node.doc.name, '--compile'], node.doc.name);
        }),
        vscode.commands.registerCommand('octavo.check', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            await runs.check(dirOf(configUri));
        }),
        // 分析はターミナルではなく、通知の進み具合＋出力パネルで実行する。
        // 終わったことが分かるので、サイドバー・プレビュー・{{…}} の候補を更新できる。
        vscode.commands.registerCommand('octavo.analysisRun', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            await runAnalysis(dirOf(configUri), []);
        }),
        // 1本だけ。サイドバーの行（node.u）、エディタの .qmd（Uri）、パレット（選ばせる）から。
        vscode.commands.registerCommand('octavo.showQmdHtml',
            (uri?: vscode.Uri) => qmdPreview.showNow(uri)),
        vscode.commands.registerCommand('octavo.analysisRunOne',
            async (arg?: { u?: AnalysisUnit } | vscode.Uri) => {
                const configUri = await requireConfig();
                if (!configUri) return;
                const cwd = dirOf(configUri);
                let name: string | undefined;
                if (arg instanceof vscode.Uri) {
                    const editor = vscode.window.visibleTextEditors.find(
                        (e) => e.document.uri.toString() === arg.toString());
                    if (editor?.document.isDirty) {
                        await editor.document.save();
                    }
                    name = path.relative(cwd, arg.fsPath).split(path.sep).join('/');
                } else if (arg && 'u' in arg && arg.u) {
                    name = arg.u.key;
                } else {
                    const report = await fetchAnalysis(cwd);
                    const units = report?.units.filter((u) => u.exists) ?? [];
                    if (!units.length) {
                        void vscode.window.showInformationMessage(
                            vscode.l10n.t('No analysis (.qmd) is registered.'));
                        return;
                    }
                    const picked = await vscode.window.showQuickPick(units.map((u) => ({
                        label: u.key,
                        description: (u.stale ? vscode.l10n.t('stale') : vscode.l10n.t('up to date'))
                            + (u.manual ? ` · ${vscode.l10n.t('manual')}` : ''),
                        key: u.key,
                    })), { title: vscode.l10n.t('Which analysis should run?') });
                    name = picked?.key;
                }
                if (name) {
                    await runAnalysis(cwd, [name]);
                }
            }),
        vscode.commands.registerCommand('octavo.autoSaveOn', () => setAutoSave(true)),
        vscode.commands.registerCommand('octavo.autoSaveOff', () => setAutoSave(false)),
        vscode.commands.registerCommand('octavo.previewColumn', () => preview.chooseSide()),
        vscode.commands.registerCommand('octavo.previewRefresh', () => preview.refresh()),

        vscode.commands.registerCommand('octavo.checkbib', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            // ターミナルは開かない。人の読む一覧は出力パネルに書き、結果は通知で言う
            await runLogged(dirOf(configUri), ['checkbib'],
                            vscode.l10n.t('Checking the citations against the .bib'), false);
            const report = await cache.refresh(true);
            if (report) {
                const n = report.missing.length + report.problems.length;
                if (n === 0) {
                    void vscode.window.showInformationMessage(
                        vscode.l10n.t('Octavo: the bibliography looks fine.'));
                } else {
                    const show = vscode.l10n.t('Show the output');
                    void vscode.window.showWarningMessage(
                        vscode.l10n.t(
                            'Octavo: {0} to look at ({1} citation keys not in the .bib). '
                            + 'Check the squiggles in the Markdown, or the list in the output.',
                            n, report.missing.length), show)
                        .then((p) => { if (p === show) { output.show(); } });
                }
            }
        }),

        vscode.commands.registerCommand('octavo.doctor', async () => {
            const configUri = await findConfig();
            const cwd = configUri ? dirOf(configUri) :
                vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
            if (!cwd) {
                void vscode.window.showWarningMessage(
                    vscode.l10n.t('No workspace is open.'));
                return;
            }
            await runs.text(cwd, ['doctor'], vscode.l10n.t('Octavo: checking the tools'));
        }),

        vscode.commands.registerCommand('octavo.selftest', async () => {
            const configUri = await findConfig();
            const cwd = configUri ? dirOf(configUri) :
                vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
            if (!cwd) {
                void vscode.window.showWarningMessage(
                    vscode.l10n.t('No workspace is open.'));
                return;
            }
            await runs.text(cwd, ['selftest'], vscode.l10n.t('Octavo: self-test'));
        }),

        vscode.commands.registerCommand('octavo.init', () => showProjectForm(context, {
            log: (line) => output.appendLine(line), envSetup: envFor, afterCreate: afterAdding,
        })),

        // 原稿・分析・図を足す。サイドバーからは種類を決めて呼ばれる（'analysis' など）
        vscode.commands.registerCommand('octavo.new', async (kind?: unknown) => {
            // サイドバーの「原稿を足す」は 'manuscript'、「分析を足す」は 'analysis'
            const preset = typeof kind === 'string' ? { kind: kind as AddKind } : {};
            if (await addToProject((line) => output.appendLine(line), preset, envFor)) {
                afterAdding();
            }
        }),
        vscode.commands.registerCommand('octavo.addAppendix', async (node: { doc?: { name: string } }) => {
            if (!node?.doc) return;
            if (await addToProject((line) => output.appendLine(line),
                                   { kind: 'paper', name: node.doc.name, appendix: true })) {
                afterAdding();
            }
        }),
        // 講義ノートの A4 プリントを回ごとの PDF に切り分ける（octavo extract）
        vscode.commands.registerCommand('octavo.extract', async (node?: { doc?: { name: string } }) => {
            if (node?.doc) {
                await handouts.makeNow(node.doc.name);
            }
        }),
        vscode.commands.registerCommand('octavo.addTex', async (node: { doc?: { name: string } }) => {
            if (!node?.doc) return;
            if (await addToProject((line) => output.appendLine(line),
                                   { kind: 'paper', name: node.doc.name, tex: true })) {
                afterAdding();
            }
        }),

        vscode.commands.registerCommand('octavo.bibPull', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            // コレクションは設定（zotero_collection）に持つ。まだ決めていなければ、ここで選ぶ
            const cwd = dirOf(configUri);
            if (!(await currentCollections(cwd)).length) {
                if ((await chooseCollection(() => tree.refresh())) === undefined) return;
            }
            const code = await runLogged(cwd, ['bib', 'pull'],
                                         vscode.l10n.t('Pulling the .bib from Zotero'), true);
            void cache.refresh(true);
            void valuesCache.refresh(true);
            if (code === 0) {
                void vscode.window.showInformationMessage(
                    vscode.l10n.t('Octavo: {0}', lastLine || vscode.l10n.t('pulled the .bib')));
            }
        }),

        vscode.commands.registerCommand('octavo.chooseZoteroCollection', async () => {
            const chosen = await chooseCollection(() => tree.refresh());
            if (chosen === undefined) return;
            const pull = vscode.l10n.t('Pull Now');
            const picked = await vscode.window.showInformationMessage(
                chosen.length ? vscode.l10n.t('octavo bib pull now fetches the .bib from the Zotero collections {0} (and the ones under them).', chosen.map((c) => `"${c}"`).join(', '))
                              : vscode.l10n.t('octavo bib pull now fetches the .bib from the whole Zotero library.'), pull);
            if (picked === pull) {
                await vscode.commands.executeCommand('octavo.bibPull');
            }
        }),
        vscode.commands.registerCommand('octavo.chooseLinkedCollections', async () => {
            const chosen = await chooseCollection(() => tree.refresh(), 'zotero_linked');
            if (chosen === undefined) return;
            void vscode.window.showInformationMessage(chosen.length
                ? vscode.l10n.t('Linked collections: {0}. octavo bib tidy looks there for papers the manuscripts cite.', chosen.map((c) => `"${c}"`).join(', '))
                : vscode.l10n.t('No linked collections.'));
        }),
        vscode.commands.registerCommand('octavo.bibTidy', () => tidyCollection(() => tree.refresh())),
        vscode.commands.registerCommand('octavo.priorworkRequest',
            (s?: { survey?: string; kind?: string; json: string }) => priorworkRequest(s)),
        vscode.commands.registerCommand('octavo.priorworkResolve', () => priorworkResolve(() => {
            tree.refresh();
            void cache.refresh(true);
            void cards.refresh();
        })),
        vscode.commands.registerCommand('octavo.setPriorworkWorkspace', () => choosePriorworkWorkspace()),
        vscode.commands.registerCommand('octavo.priorworkLink',
            (survey?: string) => priorworkLink(typeof survey === 'string' ? survey : undefined, () => tree.refresh())),
        vscode.commands.registerCommand('octavo.zoteroLogin', () => login()),
        vscode.commands.registerCommand('octavo.askPriorwork',
            (node?: { doc?: DocInfo }) => askPriorwork(node?.doc)),

        vscode.commands.registerCommand('octavo.insertCitation', () => insertCitationCommand(cache)),
        vscode.commands.registerCommand('octavo.fixMissingReferences', () => fixMissingReferences(cache)),

        vscode.commands.registerCommand('octavo.refreshBib', async () => {
            const report = await cache.refresh(true);
            if (report) {
                void vscode.window.showInformationMessage(
                    vscode.l10n.t(
                        'Bibliography cache refreshed ({0} entries, {1} missing keys).',
                        report.entry_count, report.missing.length));
            } else {
                void vscode.window.showWarningMessage(
                    vscode.l10n.t(
                        'Could not refresh: no octavo.toml or literature.bib found.'));
            }
        }),

        vscode.commands.registerCommand('octavo.refreshValues', async () => {
            const report = await valuesCache.refresh(true);
            if (report) {
                void vscode.window.showInformationMessage(
                    vscode.l10n.t('Analysis values refreshed ({0} values, {1} unresolved).',
                        Object.keys(report.values).length, report.missing.length));
            } else {
                void vscode.window.showWarningMessage(
                    vscode.l10n.t('Could not refresh: no octavo.toml found.'));
            }
        }),

        vscode.commands.registerCommand('octavo.showOutput', () => output.show()),

        vscode.commands.registerCommand('octavo.setup', () => setup.runSetup()),
        // サイドバーの「環境の確認」の R・LaTeX の行から
        vscode.commands.registerCommand('octavo.addTool', (add: Extra) => setup.addExtra(add)),

        vscode.commands.registerCommand('octavo.migrate', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            if (await migrateProject(dirOf(configUri), output)) {
                tree.refresh();
                await preview.rebuildIfOpen();
            }
        }),
        vscode.commands.registerCommand('octavo.envSetup', async () => {
            const configUri = await requireConfig();
            if (!configUri) return;
            if (await setup.setupProjectEnv(dirOf(configUri))) {
                tree.refreshAnalysis();
            }
        }),
    );

    // .qmd の「この分析を実行する」ボタンは Octavo のプロジェクトの中だけに出す
    // （Quarto だけを使っている .qmd に出ると紛らわしい）。
    const syncHasConfig = (): void => {
        void findConfig().then((u) => vscode.commands.executeCommand(
            'setContext', 'octavo.hasConfig', u !== undefined));
    };
    const cfgWatcher = vscode.workspace.createFileSystemWatcher(CONFIG_GLOB);
    context.subscriptions.push(cfgWatcher, cfgWatcher.onDidCreate(syncHasConfig),
                               cfgWatcher.onDidDelete(syncHasConfig));
    syncHasConfig();

    // ワークスペースにプロジェクトがいくつもあるとき、別のプロジェクトのファイルに
    // 移ったら、サイドバー・引用・値をそのプロジェクトで読み直す
    let current: string | undefined;
    void findConfig().then((u) => { current = u?.fsPath; });
    context.subscriptions.push(vscode.window.onDidChangeActiveTextEditor(async () => {
        const u = await findConfig();
        if (u?.fsPath !== current) {
            current = u?.fsPath;
            tree.refresh();
            void cache.refresh(true);
            void valuesCache.refresh(true);
            syncHasConfig();
            void quietVenvActivation(context, (line) => output.appendLine(line));
        }
    }));

    // 道具がそろっていなければ「セットアップ」を出す（そろっていれば黙っている）。
    // Windows では先に PATH を読み直す（winget で入れた直後でも見つかるように）。
    void refreshWindowsPath().then(() => setup.checkOnStartup()).then(() => setup.checkREditor());

    // 起動時に一度だけ静かに温めておく（補完・ホバーをすぐ使えるように）。
    void findConfig().then((u) => {
        if (u) {
            void cache.refresh();
            void valuesCache.refresh();
            void quietVenvActivation(context, (line) => output.appendLine(line));
        }
    });
}

export function deactivate(): void {
    // 特に片付けるものはない（Disposable は context.subscriptions が処理する）。
}
