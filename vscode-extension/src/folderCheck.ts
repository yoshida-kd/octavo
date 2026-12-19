// folderCheck.ts — 開いているフォルダが、原稿・分析のプロジェクトのフォルダと違うときに知らせる。
//
// プロジェクトの上のフォルダを開いていても Octavo のコマンドは動く（開いたファイルから一番近い
// octavo.toml を探す）。困るのは R / Python の拡張機能に任せている所で、R のターミナルは開いた
// フォルダで始まるので renv が働かず、.qmd の source("analysis/octavo.R") のような相対パスも
// 見つからない。プロジェクトの中のフォルダ（docs/ など）を開いていると、Octavo のコマンドが
// octavo.toml を見つけられない。どちらも、開き直す案内を一度だけ出す。
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';

const KEY = 'octavo.folderCheckDismissed';

/** ディスクを上にたどって、このファイルが属するプロジェクトのフォルダ（octavo.toml のある所）。 */
export function projectRootOf(file: string): string | undefined {
    let dir = path.dirname(file);
    for (;;) {
        for (const name of ['octavo.toml', 'octavo.config.py']) {
            if (fs.existsSync(path.join(dir, name))) {
                return dir;
            }
        }
        const up = path.dirname(dir);
        if (up === dir) {
            return undefined;
        }
        dir = up;
    }
}

function same(a: string, b: string): boolean {
    const norm = (p: string) => {
        const r = path.resolve(p);
        return process.platform === 'win32' ? r.toLowerCase() : r;
    };
    return norm(a) === norm(b);
}

function inside(child: string, parent: string): boolean {
    const rel = path.relative(parent, child);
    return rel !== '' && !rel.startsWith('..') && !path.isAbsolute(rel);
}

/** どう違うか。above: プロジェクトの上のフォルダを開いている。below: プロジェクトの中のフォルダ。
 *  none: プロジェクトのフォルダを開いていない（ファイルだけ開いた）。undefined: 問題なし。 */
export type FolderProblem = 'above' | 'below' | 'none' | undefined;

export function folderProblem(root: string, folders: string[], isQmd: boolean): FolderProblem {
    if (folders.some((f) => same(f, root))) {
        return undefined;
    }
    if (folders.some((f) => inside(f, root))) {
        return 'below';
    }
    if (folders.some((f) => inside(root, f))) {
        // 上のフォルダに複数のプロジェクトを置く使い方もある。Octavo は動くので、
        // R / Python のセルを実行する .qmd のときだけ知らせる。
        return isQmd ? 'above' : undefined;
    }
    return 'none';
}

export class FolderCheck implements vscode.Disposable {
    private readonly subs: vscode.Disposable[] = [];
    /** この窓で、もう知らせたプロジェクト */
    private readonly told = new Set<string>();

    constructor(private readonly context: vscode.ExtensionContext) {
        this.subs.push(vscode.window.onDidChangeActiveTextEditor((e) => void this.check(e?.document)));
        void this.check(vscode.window.activeTextEditor?.document);
    }

    dispose(): void {
        this.subs.forEach((s) => s.dispose());
    }

    private async check(doc: vscode.TextDocument | undefined): Promise<void> {
        if (!doc || doc.uri.scheme !== 'file') {
            return;
        }
        const file = doc.uri.fsPath;
        const isQmd = file.endsWith('.qmd');
        if (!isQmd && !file.endsWith('.md')) {
            return;
        }
        const root = projectRootOf(file);
        if (!root || this.told.has(root)) {
            return;
        }
        const dismissed = this.context.globalState.get<string[]>(KEY, []);
        if (dismissed.includes(root)) {
            return;
        }
        const folders = (vscode.workspace.workspaceFolders ?? []).map((f) => f.uri.fsPath);
        const problem = folderProblem(root, folders, isQmd);
        if (!problem) {
            return;
        }
        this.told.add(root);
        const name = path.basename(root);
        const message = problem === 'above'
            ? vscode.l10n.t('This file belongs to the Octavo project "{0}", but VS Code has a folder above it open. '
                + 'Run Cell\'s R and Python start in the open folder, so renv, the .venv and paths such as '
                + 'analysis/octavo.R are not found. Open "{0}" itself?', name)
            : problem === 'below'
                ? vscode.l10n.t('This file belongs to the Octavo project "{0}", but VS Code has a folder inside it '
                    + 'open, so Octavo cannot find octavo.toml. Open "{0}" itself?', name)
                : vscode.l10n.t('This file belongs to the Octavo project "{0}", but its folder is not open. '
                    + 'Open "{0}" to build, preview and run the analysis?', name);
        const open = vscode.l10n.t('Open the project folder');
        const never = vscode.l10n.t('Don\'t ask for this project');
        const pick = await vscode.window.showWarningMessage(message, open, never);
        if (pick === open) {
            await vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(root), false);
        } else if (pick === never) {
            await this.context.globalState.update(KEY, [...dismissed, root]);
        }
    }
}
