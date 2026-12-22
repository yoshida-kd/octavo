// analysis.ts — 分析（.qmd）の状態を読み、GUI から実行する。
//
// 状態は `octavo analysis --json` から取る（どれが古いか・手動かは CLI が決める。
// ここで更新時刻を比べ直したりしない）。実行するのは `octavo analysis run`。
// 進み具合を通知に出し、出力は「Octavo」の出力パネルに流す。ターミナルを
// 使わないのは、ターミナルに慣れていない人でもボタンだけで済むようにするためと、
// 終わったことを拡張が知ってプレビューやサイドバーを更新するため。
import * as vscode from 'vscode';
import { NO_PYTHON_EXIT, offerTool } from './needs';
import { runCapture, runStreaming } from './runner';

export interface AnalysisUnit {
    key: string;
    src: string;
    exists: boolean;
    stale: boolean;
    manual: boolean;
    deps: number;
    rendered_at: number | null;
}

export interface AnalysisReport { quarto: string | null; units: AnalysisUnit[]; stale: number }

export interface ProseResult { status: 'rendered' | 'needs-run' | 'skipped' | 'failed'; message: string }

function lastJson<T>(text: string): T | undefined {
    const s = text.trim();
    const at = s.lastIndexOf('\n{');
    try {
        return JSON.parse(at >= 0 ? s.slice(at + 1) : s) as T;
    } catch {
        return undefined;
    }
}

export async function fetchAnalysis(cwd: string): Promise<AnalysisReport | undefined> {
    const r = await runCapture(cwd, ['analysis', '--json'], 30000);
    return lastJson<AnalysisReport>(r.stdout);
}

/** 地の文だけが変わっていれば、コードを実行せずに HTML を組み直す（判断は CLI がする）。 */
export async function renderProse(cwd: string, qmd: string): Promise<ProseResult | undefined> {
    const r = await runCapture(cwd, ['analysis', 'prose', qmd, '--json'], 300000);
    return lastJson<ProseResult>(r.stdout);
}

/** 古い分析の名前（プレビューの帯・通知に出す）。 */
export function staleNames(report: AnalysisReport | undefined): string[] {
    return (report?.units ?? []).filter((u) => u.exists && u.stale).map((u) => u.key);
}

/**
 * 分析を実行する。names が空なら古いもの全部（手動のものも含む）、
 * 名指しすれば古くなくてもそれを実行する。成功したら true。
 */
export async function runAnalysisWithProgress(cwd: string, names: string[],
                                              output: vscode.OutputChannel): Promise<boolean> {
    // Quarto が無ければ、実行しても何もできない。取ってくるかを聞く（断られたらやめる）
    const before = await fetchAnalysis(cwd);
    if (before && !before.quarto && !await offerTool('quarto', output)) {
        return false;
    }
    const title = names.length
        ? vscode.l10n.t('Octavo: running {0}', names.join(', '))
        : vscode.l10n.t('Octavo: running the analysis');
    output.appendLine(`\n== ${title}`);
    // 保存で組み直す設定のときは、そのための実行結果も残す（argparse の都合で、名前より後ろに置く）
    const keep = vscode.workspace.getConfiguration('octavo').get<boolean>('qmdPreviewOnSave', false)
        ? ['--keep-cache'] : [];
    const code = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title, cancellable: true },
        (progress, token) => runStreaming(cwd, ['analysis', 'run', ...names, ...keep], (text) => {
            output.append(text);
            const last = text.trim().split('\n').pop()?.trim();
            if (last) {
                progress.report({ message: last.slice(0, 120) });
            }
        }, token));
    const show = vscode.l10n.t('Show the output');
    if (code === 0) {
        void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: the analysis finished.'));
        return true;
    }
    if (code === NO_PYTHON_EXIT) {
        // 同梱の octavo が実行できない設定のときだけ、Python の部分に渡る。入れたら、もう一度実行する
        return offerTool('octavo-kit', output, () => runAnalysisWithProgress(cwd, names, output));
    }
    const msg = code === null
        ? vscode.l10n.t('Octavo: the analysis was stopped, or could not be started.')
        : vscode.l10n.t('Octavo: the analysis failed.');
    void vscode.window.showErrorMessage(msg, show).then((picked) => {
        if (picked === show) {
            output.show();
        }
    });
    return false;
}
