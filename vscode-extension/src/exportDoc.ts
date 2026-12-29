/**
 * "Make the Files…" on the open manuscript: tick the forms wanted (those of its `outputs:` are ticked) and they are made,
 * typeset. The preview shows the text while writing; this is the way to the files to hand in or to hand out.
 */
import * as vscode from 'vscode';
import { DocInfo, editorPath, samePath } from './preview';
import { runCapture } from './runner';
import { Runs } from './runs';

export async function exportDocument(cwd: string, runs: Runs,
                                     forms: (vscode.QuickPickItem & { id: string })[]): Promise<void> {
    const open = vscode.window.activeTextEditor?.document;
    const r = await runCapture(cwd, ['documents', '--json'], 30000);
    let docs: DocInfo[] = [];
    try {
        docs = JSON.parse(r.stdout.slice(r.stdout.indexOf('{'))).documents ?? [];
    } catch {
        // said below: no manuscript
    }
    const p = open?.uri.fsPath ?? '';
    const doc = docs.find((d) => samePath(editorPath(d.src), p) || samePath(editorPath(d.appendix), p))
        ?? (docs.length === 1 ? docs[0] : await vscode.window.showQuickPick(
            docs.map((d) => ({ label: d.name, description: d.rel, doc: d })),
            { title: vscode.l10n.t('Which manuscript?') }).then((x) => x?.doc));
    if (!doc) {
        if (!docs.length) {
            void vscode.window.showWarningMessage(vscode.l10n.t('Octavo: found no manuscript in this project.'));
        }
        return;
    }
    // what the manuscript asks for first, ticked
    const items = forms.map((f) => ({ ...f, picked: doc.outputs.includes(f.id) }))
        .sort((a, b) => Number(b.picked) - Number(a.picked));
    const picked = await vscode.window.showQuickPick(items, {
        canPickMany: true, matchOnDescription: true,
        title: vscode.l10n.t('Make the files of {0}', doc.name),
        placeHolder: vscode.l10n.t('Tick the forms to make (into build/)'),
    });
    if (!picked?.length) {
        return;
    }
    if (open?.isDirty) {
        await open.save();
    }
    await runs.build(cwd, ['build', doc.name, '--to', picked.map((x) => x.id).join(','), '--compile'], doc.name);
}
