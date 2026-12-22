// .qmd のコードのセル（```{r} / ```{python}）を、R / Python の拡張機能の端末で実行する。
//
// Quarto の拡張機能の「Run Cell」の代わり。Quarto の拡張機能が入っていれば何もしない（同じボタンが
// 2つ並ばないように。そのときは Quarto のものが働く）。実行は R の拡張機能（r.runSelection）と
// Python の拡張機能（python.execSelectionInTerminal）に任せ、Octavo はセルの範囲を選ぶだけ。
// 分析の結果（ov_value など）は、`octavo analysis run` で .qmd を組んだときだけ記録される
// （セルを実行しただけでは記録されない）。
import * as vscode from 'vscode';
import { cellInsertion, cellLanguage } from './qmdStructure';

export const QUARTO_EXTENSION = 'quarto.quarto';

const OPEN = /^(\s*)(`{3,})\s*\{\s*([A-Za-z]+)(?=[\s,}])[^}]*\}\s*$/;

export interface Cell {
    engine: 'r' | 'python';
    header: number;        // ```{r} の行
    first: number;         // コードの最初の行
    last: number;          // コードの最後の行（空のセルなら first - 1）
}

/** 文書の中の R / Python のセル。 */
export function cellsOf(lines: string[]): Cell[] {
    const out: Cell[] = [];
    for (let i = 0; i < lines.length; i++) {
        const m = OPEN.exec(lines[i]);
        if (!m) {
            continue;
        }
        const close = new RegExp(`^${m[1]}${m[2]}\\s*$`);
        let j = i + 1;
        while (j < lines.length && !close.test(lines[j])) {
            j++;
        }
        const lang = m[3].toLowerCase();
        if (lang === 'r' || lang === 'python') {
            out.push({ engine: lang, header: i, first: i + 1, last: j - 1 });
        }
        i = j;
    }
    return out;
}

function quartoInstalled(): boolean {
    return vscode.extensions.getExtension(QUARTO_EXTENSION) !== undefined;
}

function linesOf(doc: vscode.TextDocument): string[] {
    const out: string[] = [];
    for (let i = 0; i < doc.lineCount; i++) {
        out.push(doc.lineAt(i).text);
    }
    return out;
}

const RUN: Record<Cell['engine'], string> = {
    r: 'r.runSelection',
    python: 'python.execSelectionInTerminal',
};

async function runRange(editor: vscode.TextEditor, cell: Cell): Promise<boolean> {
    if (cell.last < cell.first) {
        return true;
    }
    const range = new vscode.Range(cell.first, 0, cell.last, editor.document.lineAt(cell.last).text.length);
    const keep = editor.selections;
    editor.selection = new vscode.Selection(range.start, range.end);
    try {
        await vscode.commands.executeCommand(RUN[cell.engine]);
        return true;
    } catch (e) {
        void vscode.window.showWarningMessage(vscode.l10n.t(
            'Could not run the cell: {0} (the R / Python extension runs it)', String(e)));
        return false;
    } finally {
        editor.selections = keep;
    }
}

async function editorFor(uri?: vscode.Uri): Promise<vscode.TextEditor | undefined> {
    const active = vscode.window.activeTextEditor;
    if (!uri || (active && active.document.uri.toString() === uri.toString())) {
        return active;
    }
    return vscode.window.showTextDocument(uri);
}

/** pick が選んだセルを上から順に実行する。cur はカーソル（ボタンなら、そのボタン）のあるセル。 */
async function runCells(uri: vscode.Uri | undefined, line: number | undefined,
                        pick: (cells: Cell[], cur: Cell | undefined, at: number) => Cell[],
                        needCell: boolean): Promise<void> {
    const editor = await editorFor(uri);
    if (!editor) {
        return;
    }
    const at = line ?? editor.selection.active.line;
    const cells = cellsOf(linesOf(editor.document));
    const cur = cells.find((c) => at >= c.header && at <= c.last + 1);
    if (needCell && !cur) {
        void vscode.window.showInformationMessage(vscode.l10n.t('The cursor is not in an R or Python cell.'));
        return;
    }
    for (const cell of pick(cells, cur, at)) {
        if (!(await runRange(editor, cell))) {
            return;
        }
    }
}

export function registerQmdCells(context: vscode.ExtensionContext): void {
    void vscode.commands.executeCommand('setContext', 'octavo.quartoExtension', quartoInstalled());
    context.subscriptions.push(
        vscode.extensions.onDidChange(() => {
            void vscode.commands.executeCommand('setContext', 'octavo.quartoExtension', quartoInstalled());
        }),
        // ボタンの文言・並びは Quarto の拡張機能と同じ（Quarto は英語だけなので、ここも訳さない）
        vscode.languages.registerCodeLensProvider({ language: 'quarto' }, {
            provideCodeLenses(doc) {
                if (quartoInstalled()) {
                    return [];
                }
                const cells = cellsOf(linesOf(doc));
                return cells.flatMap((c, i) => {
                    const at = new vscode.Range(c.header, 0, c.header, 0);
                    const lens = (title: string, tooltip: string, command: string): vscode.CodeLens =>
                        new vscode.CodeLens(at, { title, tooltip, command, arguments: [doc.uri, c.header] });
                    const out = [lens('$(run) Run Cell', 'Execute the code in this cell', 'octavo.qmdRunCell')];
                    if (i < cells.length - 1) {
                        out.push(lens('Run Next Cell', 'Execute the next code cell', 'octavo.qmdRunNext'));
                    }
                    if (i > 0) {
                        out.push(lens('Run Above', 'Execute the cells above this one', 'octavo.qmdRunAbove'));
                    }
                    return out;
                });
            },
        }),
        // カーソルのある（ボタンなら、その）セル
        vscode.commands.registerCommand('octavo.qmdRunCell', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (_cells, cur) => cur ? [cur] : [], true)),
        // 次のセル
        vscode.commands.registerCommand('octavo.qmdRunNext', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (cells, cur, at) => cells.filter((c) => c.header > (cur?.header ?? at)).slice(0, 1), false)),
        // 前のセル
        vscode.commands.registerCommand('octavo.qmdRunPrevious', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (cells, cur, at) => cells.filter((c) => c.header < (cur?.header ?? at)).slice(-1), false)),
        // 上のセルすべて（上から順に）
        vscode.commands.registerCommand('octavo.qmdRunAbove', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (cells, cur, at) => cells.filter((c) => c.header < (cur?.header ?? at)), false)),
        // このセルと下のセルすべて
        vscode.commands.registerCommand('octavo.qmdRunBelow', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (cells, cur, at) => cells.filter((c) => c.header >= (cur?.header ?? at)), false)),
        // すべてのセル
        vscode.commands.registerCommand('octavo.qmdRunAll', (uri?: vscode.Uri, line?: number) =>
            runCells(uri, line, (cells) => cells, false)),
        // セルを足す（Quarto の Insert Code Cell と同じキー）。言語はその文書でいちばん多いもの
        vscode.commands.registerCommand('octavo.qmdInsertCell', async () => {
            const editor = vscode.window.activeTextEditor;
            if (!editor) {
                return;
            }
            const doc = editor.document;
            const lines = linesOf(doc);
            const ins = cellInsertion(lines, editor.selection.active.line, cellLanguage(lines));
            const pos = ins.atEnd ? doc.lineAt(ins.line).range.end : new vscode.Position(ins.line, 0);
            if (await editor.edit((e) => e.insert(pos, ins.text))) {
                const inside = new vscode.Position(ins.cursor, 0);
                editor.selection = new vscode.Selection(inside, inside);
            }
        }),
        // 選んだところ、なければカーソルの行（そのセルの言語の拡張機能が実行して次の行へ進む）
        vscode.commands.registerCommand('octavo.qmdRunLine', async () => {
            const editor = vscode.window.activeTextEditor;
            if (!editor) {
                return;
            }
            const at = editor.selection.active.line;
            const cell = cellsOf(linesOf(editor.document)).find((c) => at >= c.first && at <= c.last);
            if (!cell) {
                return;
            }
            await vscode.commands.executeCommand(RUN[cell.engine]);
        }),
    );
}
