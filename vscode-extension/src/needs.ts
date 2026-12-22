// needs.ts — 組むのに足りない道具（pandoc、Octavo の Python の部分）を、要るときに入れるかを聞く。
//
// セットアップは最初からは入れない（PDF は同梱の Rust の octavo が組む）。Word・LaTeX を組もうとして
// pandoc が無いと分かったとき（build --json の needs）、Rust の octavo に無いコマンドを Python の CLI に
// 渡せなかったとき（終了コード NO_PYTHON_EXIT）に聞く。入れるのは `octavo tool-get`
// （管理者の権限なしで ~/.local/bin に入れる。ターミナルは開かない）。

import * as os from 'os';
import * as vscode from 'vscode';
import { runJsonStreaming } from './runner';
import { lastJsonOf } from './runs';

/** Rust の octavo が、渡す先の Python の octavo を見つけられなかったときの終了コード（handoff.rs）。 */
export const NO_PYTHON_EXIT = 69;

export type Tool = 'pandoc' | 'octavo-kit' | 'quarto' | 'uv';

/** build --json の needs（無いときは出ない）。 */
export function neededTools(report: unknown): Tool[] {
    const needs = (report as { needs?: unknown } | undefined)?.needs;
    return Array.isArray(needs) && needs.includes('pandoc') ? ['pandoc'] : [];
}

let asking = false;

/**
 * 入れるかを聞き、入れたら again を呼ぶ（もう一度組む）。断られたり失敗したりしたら何もしない。
 * 同時に二つは聞かない。
 */
export async function offerTool(tool: Tool, output: vscode.OutputChannel,
                                again?: () => unknown): Promise<boolean> {
    if (asking) {
        return false;
    }
    asking = true;
    try {
        const act = tool === 'pandoc' ? vscode.l10n.t('Fetch pandoc')
            : tool === 'quarto' ? vscode.l10n.t('Fetch Quarto') : vscode.l10n.t('Install it');
        const msg = tool === 'pandoc'
            ? vscode.l10n.t('Octavo: Word and LaTeX need pandoc, which is not installed. Fetch it now? '
                + '(about 40 MB, into your own folder ~/.local/bin; no administrator rights)')
            : tool === 'quarto'
                ? vscode.l10n.t('Octavo: running the analysis needs Quarto, which is not installed. Fetch it now? '
                    + '(about 150 MB, into your own folder ~/.local; no administrator rights)')
                : tool === 'uv'
                    ? vscode.l10n.t('Octavo: the analysis environment needs uv, which is not installed. Fetch it now? '
                        + '(into your own folder ~/.local/bin; no administrator rights)')
                : vscode.l10n.t('Octavo: this needs the Python part of Octavo (octavo-kit), which is not '
                    + 'installed. Install it now? (with uv, into your own folders; no administrator rights)');
        const picked = await vscode.window.showWarningMessage(msg, act, vscode.l10n.t('Not now'));
        if (picked !== act) {
            return false;
        }
        const ok = await fetchTool(tool, output);
        if (ok && again) {
            await again();
        }
        return ok;
    } finally {
        asking = false;
    }
}

/** `octavo tool-get <tool>`。進み具合は通知、出力は出力パネル。update: octavo コマンドを入れ替える
 *  （同じ `tool-get octavo-kit`。言い方だけ違う）。 */
export async function fetchTool(tool: Tool, output: vscode.OutputChannel, update = false): Promise<boolean> {
    const title = update ? vscode.l10n.t('Octavo: updating the octavo command')
        : tool === 'pandoc' ? vscode.l10n.t('Octavo: fetching pandoc')
            : tool === 'quarto' ? vscode.l10n.t('Octavo: fetching Quarto')
                : tool === 'uv' ? vscode.l10n.t('Octavo: fetching uv')
                    : vscode.l10n.t('Octavo: installing the Python part of Octavo');
    output.appendLine(`\n== ${title}`);
    const r = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title, cancellable: true },
        (progress, token) => runJsonStreaming(os.homedir(), ['tool-get', tool], (text) => {
            output.append(text);
            const last = text.trim().split('\n').pop()?.trim();
            if (last) {
                progress.report({ message: last.slice(0, 120) });
            }
        }, token));
    const { value } = lastJsonOf<{ ok: boolean; path: string | null; error: string | null }>(r.stdout);
    if (value?.ok) {
        output.appendLine(value.path ?? '');
        if (!update) {
            void vscode.window.showInformationMessage(tool === 'pandoc'
                ? vscode.l10n.t('Octavo: pandoc is ready.')
                : tool === 'quarto' ? vscode.l10n.t('Octavo: Quarto is ready.')
                    : tool === 'uv' ? vscode.l10n.t('Octavo: uv is ready.')
                        : vscode.l10n.t('Octavo: the Python part of Octavo is ready.'));
        }
        return true;
    }
    if (value?.error) {
        output.appendLine(value.error);
    }
    const show = vscode.l10n.t('Show the output');
    void vscode.window.showErrorMessage(update ? vscode.l10n.t('Octavo: could not update the octavo command.')
        : tool === 'pandoc' ? vscode.l10n.t('Octavo: could not fetch pandoc.')
            : tool === 'quarto' ? vscode.l10n.t('Octavo: could not fetch Quarto.')
                : tool === 'uv' ? vscode.l10n.t('Octavo: could not fetch uv.')
                    : vscode.l10n.t('Octavo: could not install the Python part of Octavo.'), show)
        .then((p) => { if (p === show) { output.show(); } });
    return false;
}
