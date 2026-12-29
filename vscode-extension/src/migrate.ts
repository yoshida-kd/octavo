// migrate.ts — 前に作ったプロジェクトを今の形にする（octavo migrate）を GUI から。
//
// 何を今の形にできるかは `octavo migrate --json` が決める（原稿の場所・書き方・約束事の
// ファイル・分析のヘルパー）。ここでは選ばせて、まず --dry-run で何が変わるかを読み取り専用の
// 画面で見せ、確かめてから実行するだけ（下のパネルは開かない）。コミットしていない変更があって CLI が止まったときは、
// CLI の言うことをそのまま見せる（--allow-dirty はターミナルから）。
import * as vscode from 'vscode';
import { runCapture, runStreaming } from './runner';

/** `octavo migrate --json` の1つ。args は `octavo migrate` に足す引数。 */
export interface Update { key: string; args: string[]; label: string; detail: string }
export interface MigrateReport { updates: Update[]; notes: string[] }

/** 何が変わるかを見せる、保存のいらない読み取り専用の文書。 */
const SCHEME = 'octavo-changes';
class Changes implements vscode.TextDocumentContentProvider {
    text = '';
    private readonly emitter = new vscode.EventEmitter<vscode.Uri>();
    readonly onDidChange = this.emitter.event;
    provideTextDocumentContent(): string { return this.text; }

    async show(title: string, text: string): Promise<vscode.Uri> {
        this.text = text;
        const uri = vscode.Uri.from({ scheme: SCHEME, path: `/${title.replace(/[\\/:]/g, ' ')}` });
        this.emitter.fire(uri);
        await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri),
                                             { viewColumn: vscode.ViewColumn.Active, preview: true });
        if (vscode.workspace.getConfiguration('editor').get('wordWrap') === 'off') {
            await vscode.commands.executeCommand('editor.action.toggleWordWrap');         // this editor only
        }
        return uri;
    }

    async close(uri: vscode.Uri): Promise<void> {
        const tabs = vscode.window.tabGroups.all.flatMap((g) => g.tabs)
            .filter((t) => t.input instanceof vscode.TabInputText && t.input.uri.toString() === uri.toString());
        await vscode.window.tabGroups.close(tabs, true);
    }
}
let changes: Changes | undefined;
function changesView(): Changes {
    if (!changes) {
        changes = new Changes();
        vscode.workspace.registerTextDocumentContentProvider(SCHEME, changes);     // VS Code が閉じるまで使う
    }
    return changes;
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

/** 今の形にできるもの。古い CLI（--json がない）なら undefined。 */
export async function fetchUpdates(cwd: string): Promise<MigrateReport | undefined> {
    const r = await runCapture(cwd, ['migrate', '--json'], 30000);
    const got = lastJson<MigrateReport>(r.stdout);
    return got && Array.isArray(got.updates) ? got : undefined;
}

/** 選ぶ → 何が変わるかを見せる → 確かめる → 実行。何か変えたら true。 */
export async function migrateProject(cwd: string, output: vscode.OutputChannel): Promise<boolean> {
    const report = await fetchUpdates(cwd);
    if (!report) {
        void vscode.window.showWarningMessage(
            vscode.l10n.t('Octavo: could not read what can be updated. The octavo command may be older than this extension (Environment → Update the Environment).'));
        return false;
    }
    if (!report.updates.length) {
        const notes = report.notes.length ? '\n' + report.notes.join('\n') : '';
        void vscode.window.showInformationMessage(
            vscode.l10n.t('Octavo: this project is already in the current form.') + notes);
        return false;
    }
    const picked = await vscode.window.showQuickPick(
        report.updates.map((u) => ({ label: u.label, description: u.detail, u })),
        { title: vscode.l10n.t('What to bring up to date (one at a time; you see what changes before anything is changed)'),
          ignoreFocusOut: true });
    if (!picked) {
        return false;
    }
    const u = picked.u;
    let said = '';
    const show = vscode.l10n.t('Show the output');
    const run = (extra: string[], title: string): Thenable<number | null> => vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title, cancellable: true },
        (_progress, token) => runStreaming(cwd, ['migrate', ...u.args, ...extra],
                                           (text) => { said += text; output.append(text); }, token));

    output.appendLine(`\n== ${u.label} (${vscode.l10n.t('what would change')})`);
    const dry = await run(['--dry-run'], vscode.l10n.t('Octavo: looking at what would change'));
    if (dry !== 0) {
        void vscode.window.showErrorMessage(dry === null
            ? vscode.l10n.t('Octavo: the update was stopped, or could not be started.')
            : vscode.l10n.t('Octavo: could not work out what would change (see the output).'), show)
            .then((p) => { if (p === show) { output.show(); } });
        return false;
    }
    const view = changesView();
    const page = await view.show(`${u.label} (${vscode.l10n.t('what would change')})`, 
        said.trim().split('\n').filter((l) => !l.includes('--dry-run')).join('\n') + '\n');       // that line is for the terminal
    const go = vscode.l10n.t('Update');
    // a notice, not a list at the top: that would lie over the very text to be read. Dismissed = no
    const answer = await vscode.window.showInformationMessage(
        vscode.l10n.t('{0}: what would change is in the editor. Go ahead?', u.label), go, vscode.l10n.t('Cancel'));
    await view.close(page);
    if (answer !== go) {
        return false;
    }
    output.appendLine(`\n== ${u.label}`);
    const code = await run([], vscode.l10n.t('Octavo: updating the project'));
    if (code === 0) {
        void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: updated ({0}).', u.label));
        return true;
    }
    const msg = code === null
        ? vscode.l10n.t('Octavo: the update was stopped, or could not be started.')
        : vscode.l10n.t('Octavo: the update did not go through. The output says why (for example, changes that are not committed yet).');
    void vscode.window.showErrorMessage(msg, show).then((p) => {
        if (p === show) {
            output.show();
        }
    });
    return true;        // 途中まで変わっているかもしれないので、読み直させる
}
