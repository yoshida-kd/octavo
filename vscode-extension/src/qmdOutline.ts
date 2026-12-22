// .qmd の目次（アウトライン・パンくず）、折りたたみ、今のセルの背景。
//
// Quarto の拡張機能の同じ働きの代わり。Quarto の拡張機能が入っていれば何もしない（目次が二重に
// ならないように。qmdCells.ts の Run Cell と同じ決まり）。読むのは行の形だけ（qmdStructure.ts）。
import * as vscode from 'vscode';
import { Block, blocksOf, cellName, foldsOf, headingsOf, sectionEnd } from './qmdStructure';
import { QUARTO_EXTENSION } from './qmdCells';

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

function lineRange(doc: vscode.TextDocument, from: number, to: number): vscode.Range {
    return new vscode.Range(from, 0, to, doc.lineAt(to).text.length);
}

/** 見出しを入れ子にし、セル（言語のあるブロック）をその節の下に置く。 */
function symbolsOf(doc: vscode.TextDocument): vscode.DocumentSymbol[] {
    const lines = linesOf(doc);
    const blocks = blocksOf(lines);
    const heads = headingsOf(lines, blocks);
    const root: vscode.DocumentSymbol[] = [];
    const stack: { level: number; sym: vscode.DocumentSymbol }[] = [];
    type Item = { line: number; head?: number; block?: Block };
    const items: Item[] = [
        ...heads.map((h, i) => ({ line: h.line, head: i })),
        ...blocks.filter((b) => b.lang).map((b) => ({ line: b.open, block: b })),
    ].sort((a, b) => a.line - b.line);
    for (const it of items) {
        if (it.head !== undefined) {
            const h = heads[it.head];
            const sym = new vscode.DocumentSymbol(h.text, '', vscode.SymbolKind.String,
                lineRange(doc, h.line, sectionEnd(lines, heads, it.head)), lineRange(doc, h.line, h.line));
            while (stack.length && stack[stack.length - 1].level >= h.level) {
                stack.pop();
            }
            (stack.length ? stack[stack.length - 1].sym.children : root).push(sym);
            stack.push({ level: h.level, sym });
        } else if (it.block) {
            const b = it.block;
            const sym = new vscode.DocumentSymbol(cellName(b), '', vscode.SymbolKind.Function,
                lineRange(doc, b.open, b.close), lineRange(doc, b.open, b.open));
            (stack.length ? stack[stack.length - 1].sym.children : root).push(sym);
        }
    }
    return root;
}

export function registerQmdOutline(context: vscode.ExtensionContext): void {
    const selector: vscode.DocumentSelector = { language: 'quarto' };
    // 今のセルは少し濃く、ほかのセルは薄く。行全体に（セルの境目が見える）
    const current = vscode.window.createTextEditorDecorationType({
        isWholeLine: true, backgroundColor: new vscode.ThemeColor('editor.rangeHighlightBackground'),
    });
    const others = vscode.window.createTextEditorDecorationType({
        isWholeLine: true, backgroundColor: new vscode.ThemeColor('textCodeBlock.background'),
    });

    const decorate = (editor: vscode.TextEditor | undefined): void => {
        if (!editor || editor.document.languageId !== 'quarto') {
            return;
        }
        if (quartoInstalled()) {
            editor.setDecorations(current, []);
            editor.setDecorations(others, []);
            return;
        }
        const doc = editor.document;
        const at = editor.selection.active.line;
        const cells = blocksOf(linesOf(doc)).filter((b) => b.lang);
        const here = cells.find((b) => at >= b.open && at <= b.close);
        editor.setDecorations(current, here ? [lineRange(doc, here.open, here.close)] : []);
        editor.setDecorations(others, cells.filter((b) => b !== here).map((b) => lineRange(doc, b.open, b.close)));
    };

    context.subscriptions.push(
        current, others,
        vscode.languages.registerDocumentSymbolProvider(selector, {
            provideDocumentSymbols: (doc) => quartoInstalled() ? [] : symbolsOf(doc),
        }),
        vscode.languages.registerFoldingRangeProvider(selector, {
            provideFoldingRanges: (doc) => quartoInstalled() ? [] : foldsOf(linesOf(doc))
                .map(([a, b]) => new vscode.FoldingRange(a, b)),
        }),
        vscode.window.onDidChangeTextEditorSelection((e) => decorate(e.textEditor)),
        vscode.window.onDidChangeActiveTextEditor(decorate),
        vscode.workspace.onDidChangeTextDocument((e) => {
            const editor = vscode.window.activeTextEditor;
            if (editor && editor.document === e.document) {
                decorate(editor);
            }
        }),
        vscode.extensions.onDidChange(() => decorate(vscode.window.activeTextEditor)),
    );
    decorate(vscode.window.activeTextEditor);
}
