// レイアウトが使うフォント（Inter、BIZ UD ゴシック・明朝）が機械に無ければ、同梱の Rust の octavo に
// 利用者のキャッシュへ取ってこさせる（`octavo font-cache --get`）。管理者の権限もターミナルも要らない。
// 取れなくても組める（代わりのフォントになる）ので、知らせるだけ。
import * as cp from 'child_process';
import * as path from 'path';
import * as vscode from 'vscode';
import { CONFIG_GLOB, bundledRustPath } from './runner';

interface FontCache {
    dir: string;
    missing: string[];
    got: string[];
    error: string | null;
}

function ask(exe: string, cwd: string, args: string[], timeoutMs: number): Promise<FontCache | undefined> {
    return new Promise((resolve) => {
        cp.execFile(exe, ['font-cache', ...args], { cwd, timeout: timeoutMs, encoding: 'utf8' }, (err, stdout) => {
            if (err) {
                resolve(undefined);
                return;
            }
            try {
                resolve(JSON.parse(stdout.trim().split('\n').pop() ?? '') as FontCache);
            } catch {
                resolve(undefined);
            }
        });
    });
}

/** 作業場所に Octavo のプロジェクトがあれば、足りないフォントを取ってくる（一度だけ。次からは揃っている）。 */
export async function fetchFonts(output: vscode.OutputChannel): Promise<void> {
    const exe = bundledRustPath();
    const off = (process.env.OCTAVO_FONTS_FETCH ?? '').trim().toLowerCase();
    if (!exe || ['off', '0', 'no', 'false'].includes(off)) {
        return;
    }
    // 要るフォントはプロジェクトの言語と、そこで名指しされたものによる
    const [config] = await vscode.workspace.findFiles(CONFIG_GLOB, '**/node_modules/**', 1);
    if (!config) {
        return;
    }
    const cwd = path.dirname(config.fsPath);
    const state = await ask(exe, cwd, [], 30_000);
    if (!state || state.missing.length === 0) {
        return;
    }
    const names = state.missing.join(', ');
    const got = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification,
          title: vscode.l10n.t('Octavo: fetching the fonts the layouts use ({0}); only this once', names) },
        () => ask(exe, cwd, ['--get'], 600_000));
    if (got && !got.error && got.missing.length === 0) {
        output.appendLine(vscode.l10n.t('Fonts fetched into {0}: {1}', got.dir, got.got.join(', ')));
        return;
    }
    const why = got?.error ?? vscode.l10n.t('no answer');
    output.appendLine(why);
    void vscode.window.showWarningMessage(vscode.l10n.t(
        'Octavo: the fonts {0} could not be fetched ({1}). A fallback font is used, so the pages may break differently.',
        names, why));
}
