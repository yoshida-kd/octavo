// runs.ts — ビルド・チェック・診断を、ターミナルではなく出力パネルと「問題」欄に出す。
//
// 中身は CLI の --json をそのまま使う（build --json の report、check --json の items と text）。
// ここで決めるのは「どこに見せるか」だけ。

import * as path from 'path';
import * as vscode from 'vscode';
import { manuscriptPlace } from './linemap';
import { NO_PYTHON_EXIT, neededTools, offerTool } from './needs';
import { resolvePathFromTool, runJsonStreaming, runStreaming, showInExplorer } from './runner';

export interface RunBuildOne { doc: string; target: string; ok: boolean; outputs: string[];
                               compiled: string | null; report: string[] }
export interface RunBuildReport { ok: boolean; results: RunBuildOne[] }
export interface CheckPlace { path: string; line: number | null; text: string }
export interface CheckItem { ok: boolean; fatal: boolean; label: string; detail: string; lines: string[];
                             hint: string; places: CheckPlace[] }
export interface CheckReport { ok: boolean; fatal: number; warnings: number; summary: string; text: string;
                               items: CheckItem[] }

/** stdout に別の出力が混じることがあるので、最後の JSON だけを読む。 */
export function lastJsonOf<T>(text: string): { value?: T; before: string } {
    const t = text.trim();
    if (!t) {
        return { before: '' };
    }
    const at = t.startsWith('{') ? 0 : t.lastIndexOf('\n{') + 1;
    try {
        return { value: JSON.parse(t.slice(at)) as T, before: t.slice(0, at) };
    } catch {
        return { before: t };
    }
}

/** Typst のエラー・警告（`error: …` の次の行の `┌─ file:line:col`）。file は組んだフォルダから見た位置。 */
export function typstProblems(report: string[]): { severity: 'error' | 'warning'; message: string;
                                                   file: string; line: number; column: number }[] {
    const text = report.join('\n');
    const out = [];
    const re = /^(error|warning): (.*)\n\s*┌─ (.+?):(\d+):(\d+)/gm;
    let m: RegExpExecArray | null;
    while ((m = re.exec(text))) {
        out.push({ severity: m[1] as 'error' | 'warning', message: m[2], file: m[3],
                   line: Number(m[4]), column: Number(m[5]) });
    }
    return out;
}

/** 組んだフォルダ（main.typ のあるところ）。compiled が無い（失敗した）ときは .typ の出力から。 */
function typesetDir(one: RunBuildOne): string | undefined {
    const at = one.compiled ?? one.outputs.find((o) => o.endsWith('.typ'));
    return at ? path.dirname(at) : undefined;
}

export class Runs implements vscode.Disposable {
    private readonly buildProblems = vscode.languages.createDiagnosticCollection('octavo-build');
    private readonly checkProblems = vscode.languages.createDiagnosticCollection('octavo-check');
    private busy = new Set<string>();

    constructor(private readonly output: vscode.OutputChannel,
                private readonly afterBuild: () => void = () => undefined) {}

    dispose(): void {
        this.buildProblems.dispose();
        this.checkProblems.dispose();
    }

    /** octavo build … --json。報告は出力パネルへ、Typst のエラーは「問題」欄へ。name は文書の名前（全部なら無し）。 */
    async build(cwd: string, args: string[], name?: string): Promise<boolean> {
        if (this.busy.has('build')) {
            void vscode.window.showInformationMessage(vscode.l10n.t('Octavo: a build is already running.'));
            return false;
        }
        this.busy.add('build');
        try {
            return await this.buildNow(cwd, args, name);
        } finally {
            this.busy.delete('build');
        }
    }

    private async buildNow(cwd: string, args: string[], name?: string): Promise<boolean> {
        const title = name ? vscode.l10n.t('Octavo: building {0}', name) : vscode.l10n.t('Octavo: building');
        this.output.appendLine(`\n== ${title}`);
        const r = await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Notification, title, cancellable: true },
            (progress, token) => runJsonStreaming(cwd, [...args, '--json'], (text) => {
                this.output.append(text);
                const last = text.trim().split('\n').pop()?.trim();
                if (last) {
                    progress.report({ message: last.slice(0, 120) });
                }
            }, token));
        const { value: report, before } = lastJsonOf<RunBuildReport>(r.stdout);
        if (before.trim()) {
            this.output.appendLine(before.trimEnd());
        }
        const show = vscode.l10n.t('Show the output');
        if (!report && r.code === NO_PYTHON_EXIT) {
            // Rust の octavo に無いもの（Word、分析など）を渡す先の Python の octavo が無い
            void offerTool('octavo-kit', this.output, () => this.build(cwd, args, name));
            return false;
        }
        if (!report) {
            void vscode.window.showErrorMessage(
                r.code === null ? vscode.l10n.t('Octavo: the build was stopped, or could not be started.')
                                : vscode.l10n.t('Octavo: the build failed.'), show)
                .then((p) => p === show && this.output.show());
            return false;
        }
        this.buildProblems.clear();
        const byFile = new Map<string, vscode.Diagnostic[]>();
        const pdfs: string[] = [];
        for (const one of report.results) {
            this.output.appendLine(`-- ${one.doc} (${one.target}): ${one.ok ? 'OK' : vscode.l10n.t('failed')}`);
            for (const line of one.report) {
                this.output.appendLine(`   ${line.replace(/\n/g, '\n   ')}`);
            }
            if (one.compiled && one.ok) {
                pdfs.push(one.compiled);
            }
            const dir = typesetDir(one);
            for (const p of dir ? typstProblems(one.report) : []) {
                const typ = path.isAbsolute(p.file) ? p.file : path.join(dir as string, p.file);
                const uri0 = resolvePathFromTool(typ);
                if (!uri0) {
                    continue;
                }
                // 組んだ .typ の行を、横の対応表で原稿の行に戻す（無ければ .typ のまま）
                const at = manuscriptPlace(uri0.fsPath, p.line);
                const uri = vscode.Uri.file(at.file);
                const d = new vscode.Diagnostic(
                    new vscode.Range(at.line - 1, Math.max(0, p.column - 1), at.line - 1, 10000), p.message,
                    p.severity === 'error' ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
                d.source = 'Typst';
                const list = byFile.get(uri.toString()) ?? [];
                list.push(d);
                byFile.set(uri.toString(), list);
            }
        }
        for (const [u, list] of byFile) {
            this.buildProblems.set(vscode.Uri.parse(u), list);
        }
        this.afterBuild();
        const problems = vscode.l10n.t('Show problems');
        if (!report.ok && neededTools(report).includes('pandoc')) {
            void offerTool('pandoc', this.output, () => this.build(cwd, args, name));
            return false;
        }
        if (!report.ok) {
            const buttons = byFile.size ? [problems, show] : [show];
            void vscode.window.showErrorMessage(vscode.l10n.t('Octavo: the build failed.'), ...buttons)
                .then((p) => this.pick(p, show, problems));
            return false;
        }
        const open = vscode.l10n.t('Open the PDF');
        const folder = vscode.l10n.t('Open the folder');
        const made = report.results.filter((x) => x.ok).map((x) => x.compiled ?? x.outputs[0]).find((x) => x);
        const buttons = [...(pdfs.length ? [open] : []), ...(made ? [folder] : []), show];
        void vscode.window.showInformationMessage(
            name ? vscode.l10n.t('Octavo: built {0}.', name) : vscode.l10n.t('Octavo: the build finished.'), ...buttons)
            .then(async (p) => {
                if (p === open) {
                    await this.openPdf(pdfs);
                } else if (p === folder && made) {
                    await showInExplorer(made);
                } else {
                    this.pick(p, show, problems);
                }
            });
        return true;
    }

    private async openPdf(pdfs: string[]): Promise<void> {
        let pdf: string | undefined = pdfs[0];
        if (pdfs.length > 1) {
            pdf = await vscode.window.showQuickPick(pdfs,
                                                    { title: vscode.l10n.t('Which PDF?') });
        }
        const uri = pdf ? resolvePathFromTool(pdf) : undefined;
        if (uri) {
            await vscode.commands.executeCommand('vscode.openWith', uri, 'octavo.pdf');
        }
    }

    private pick(picked: string | undefined, show: string, problems: string): void {
        if (picked === show) {
            this.output.show();
        } else if (picked === problems) {
            void vscode.commands.executeCommand('workbench.actions.view.problems');
        }
    }

    /** octavo check --json。全体は出力パネルへ、ファイルの行を指すものは「問題」欄へ。 */
    async check(cwd: string): Promise<CheckReport | undefined> {
        const title = vscode.l10n.t('Octavo: checking');
        this.output.appendLine(`\n== ${title}`);
        const r = await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Notification, title, cancellable: true },
            (_progress, token) => runJsonStreaming(cwd, ['check', '--json'], (text) => this.output.append(text),
                                                   token));
        const { value: report, before } = lastJsonOf<CheckReport>(r.stdout);
        if (before.trim()) {
            this.output.appendLine(before.trimEnd());
        }
        const show = vscode.l10n.t('Show the output');
        if (!report && r.code === NO_PYTHON_EXIT) {
            void offerTool('octavo-kit', this.output, () => this.check(cwd));
            return undefined;
        }
        if (!report) {
            void vscode.window.showErrorMessage(vscode.l10n.t('Octavo: the check could not run.'), show)
                .then((p) => p === show && this.output.show());
            return undefined;
        }
        this.output.append(report.text);
        this.checkProblems.clear();
        const byFile = new Map<string, vscode.Diagnostic[]>();
        for (const item of report.items) {
            if (item.ok) {
                continue;
            }
            for (const place of item.places) {
                const uri = vscode.Uri.file(path.join(cwd, place.path));
                const line = Math.max(0, (place.line ?? 1) - 1);
                const message = `${item.label}: ${place.text || item.detail}`
                    + (item.hint ? `\n→ ${item.hint}` : '');
                const d = new vscode.Diagnostic(new vscode.Range(line, 0, line, 10000), message,
                    item.fatal ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
                d.source = 'Octavo check';
                const list = byFile.get(uri.toString()) ?? [];
                list.push(d);
                byFile.set(uri.toString(), list);
            }
        }
        for (const [u, list] of byFile) {
            this.checkProblems.set(vscode.Uri.parse(u), list);
        }
        const problems = vscode.l10n.t('Show problems');
        const buttons = byFile.size ? [problems, show] : [show];
        const say = report.fatal ? vscode.window.showErrorMessage
            : report.warnings ? vscode.window.showWarningMessage : vscode.window.showInformationMessage;
        void say(`Octavo: ${report.summary}`, ...buttons).then((p) => this.pick(p, show, problems));
        return report;
    }

    /** doctor・selftest のような文を出すだけのもの。出力パネルに流す。 */
    async text(cwd: string, args: string[], title: string): Promise<number | null> {
        this.output.appendLine(`\n== ${title}`);
        this.output.show(true);
        const code = await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Notification, title, cancellable: true },
            (_progress, token) => runStreaming(cwd, args, (text) => this.output.append(text), token));
        if (code === NO_PYTHON_EXIT) {
            void offerTool('octavo-kit', this.output, () => this.text(cwd, args, title));
        }
        return code;
    }
}
