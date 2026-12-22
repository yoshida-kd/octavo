// .qmd のセルの中で、R / Python の拡張機能の補完・説明（ホバー）・引数の表示を使えるようにする。
//
// Quarto の拡張機能の同じ働きの代わり。Quarto の拡張機能が入っていれば何もしない（qmdCells.ts と同じ決まり）。
// R と Python の言語サーバーはディスクのファイルにしか答えないので、問われるたびに .qmd の横に、
// そのセルの言語の行だけを残した一時ファイル（ほかの行は空、行の位置は .qmd と同じ）を書き、
// それに問い合わせ、答えをそのまま返し、ファイルを消す。答えの位置は行がそろっているので直さなくてよい。
import * as crypto from 'crypto';
import * as path from 'path';
import * as vscode from 'vscode';
import { Block, blocksOf, embeddedText } from './qmdStructure';
import { QUARTO_EXTENSION } from './qmdCells';

const EXT: Record<string, string> = { r: '.R', python: '.py' };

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

/** 位置のあるセル（その言語を扱えるときだけ）。``` の行そのものは含めない。 */
function cellAt(lines: string[], line: number): Block | undefined {
    return blocksOf(lines).find((b) => b.lang !== null && b.lang in EXT && line > b.open && line < b.close);
}

/**
 * R の言語サーバーがファイルを読み終えるのを待つ（0.1〜0.4 秒）。読み終える前に聞くと、同じ文書で
 * 決めた変数・関数が答えに入らない。記号の一覧だけは読み終えてから答えるので、それを合図にする。
 */
async function rHasRead(uri: vscode.Uri): Promise<void> {
    await Promise.race([
        vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', uri),
        new Promise((resolve) => setTimeout(resolve, 1500)),
    ]);
}

/** 一時ファイルを書いて開き、fn で問い合わせ、消す。もう要らないと言われた（token）ら、そこでやめる。 */
async function withEmbedded<T>(doc: vscode.TextDocument, pos: vscode.Position, token: vscode.CancellationToken,
                               fn: (uri: vscode.Uri) => Thenable<T>): Promise<T | undefined> {
    if (token.isCancellationRequested || quartoInstalled() || doc.uri.scheme !== 'file') {
        return undefined;
    }
    const lines = linesOf(doc);
    const cell = cellAt(lines, pos.line);
    if (!cell || !cell.lang) {
        return undefined;
    }
    // 同じフォルダに（そのプロジェクトの renv・.venv・手元のモジュールが効くように）。名前は毎回別
    // （同じ名前だと、開いたままの前の中身が使われることがある）
    const name = `.octavo-vdoc.${crypto.randomBytes(6).toString('hex')}${EXT[cell.lang]}`;
    const uri = vscode.Uri.file(path.join(path.dirname(doc.uri.fsPath), name));
    try {
        await vscode.workspace.fs.writeFile(uri, Buffer.from(embeddedText(lines, cell.lang), 'utf8'));
        await vscode.workspace.openTextDocument(uri);
        if (cell.lang === 'r') {
            await rHasRead(uri);
        }
        return token.isCancellationRequested ? undefined : await fn(uri);
    } catch {
        return undefined;
    } finally {
        void vscode.workspace.fs.delete(uri, { useTrash: false }).then(undefined, () => undefined);
    }
}

export function registerQmdEmbedded(context: vscode.ExtensionContext): void {
    // 前の窓が途中で落ちて残った一時ファイルを消す
    void vscode.workspace.findFiles('**/.octavo-vdoc.*', '**/node_modules/**', 200).then((found) => {
        for (const uri of found) {
            void vscode.workspace.fs.delete(uri, { useTrash: false }).then(undefined, () => undefined);
        }
    });
    const selector: vscode.DocumentSelector = { language: 'quarto', scheme: 'file' };
    context.subscriptions.push(
        vscode.languages.registerCompletionItemProvider(selector, {
            async provideCompletionItems(doc, pos, token, ctx) {
                return withEmbedded(doc, pos, token, (uri) => vscode.commands.executeCommand<vscode.CompletionList>(
                    'vscode.executeCompletionItemProvider', uri, pos, ctx.triggerCharacter));
            },
        }, '.', '$', '@', ':', '(', ',', '['),
        vscode.languages.registerHoverProvider(selector, {
            async provideHover(doc, pos, token) {
                const hovers = await withEmbedded(doc, pos, token, (uri) => vscode.commands.executeCommand<vscode.Hover[]>(
                    'vscode.executeHoverProvider', uri, pos));
                if (!hovers || hovers.length === 0) {
                    return undefined;
                }
                return new vscode.Hover(hovers.flatMap((h) => h.contents), hovers[0].range);
            },
        }),
        // 定義へ移動（F12）。一時ファイルの中を指す答えは、行がそろっているので .qmd の同じ行に置き換える
        vscode.languages.registerDefinitionProvider(selector, {
            async provideDefinition(doc, pos, token) {
                let vdoc: vscode.Uri | undefined;
                const found = await withEmbedded(doc, pos, token, (uri) => {
                    vdoc = uri;
                    return vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>(
                        'vscode.executeDefinitionProvider', uri, pos);
                });
                if (!found || !vdoc) {
                    return undefined;
                }
                const here = (u: vscode.Uri) => u.toString() === vdoc!.toString() ? doc.uri : u;
                return found.map((d) => 'targetUri' in d
                    ? new vscode.Location(here(d.targetUri), d.targetSelectionRange ?? d.targetRange)
                    : new vscode.Location(here(d.uri), d.range));
            },
        }),
        vscode.languages.registerSignatureHelpProvider(selector, {
            async provideSignatureHelp(doc, pos, token, ctx) {
                return withEmbedded(doc, pos, token, (uri) => vscode.commands.executeCommand<vscode.SignatureHelp>(
                    'vscode.executeSignatureHelpProvider', uri, pos, ctx.triggerCharacter));
            },
        }, '(', ','),
    );
}
