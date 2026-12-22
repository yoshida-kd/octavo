// rproject.ts — R を使うプロジェクトか（.qmd に ```{r} のセルがあるか）。
//
// R は使う人にだけ入れる。環境の更新で R を扱うか、R が無いことを「足りない」と言うかを、これで決める。
import * as vscode from 'vscode';
import { cellsOf } from './qmdCells';

/** folder（無ければワークスペース全体）の .qmd に R のセルがあるか。 */
export async function usesR(folder?: string): Promise<boolean> {
    const where = folder ? new vscode.RelativePattern(vscode.Uri.file(folder), '**/*.qmd') : '**/*.qmd';
    const found = await vscode.workspace.findFiles(where, '**/{node_modules,renv,.venv,build,.git}/**', 500);
    for (const uri of found) {
        try {
            const text = Buffer.from(await vscode.workspace.fs.readFile(uri)).toString('utf8');
            if (cellsOf(text.split(/\r?\n/)).some((c) => c.engine === 'r')) {
                return true;
            }
        } catch {
            // 読めないファイルは数えない
        }
    }
    return false;
}
