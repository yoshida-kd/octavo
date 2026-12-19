// watches.ts — 動かし続けるもの（octavo watch、.typ ファイルの監視）を、ターミナルではなく裏で動かす。
//
// 出力は出力パネル、Typst のエラーは「問題」欄。ステータスバーに「監視中」を出し、押すと止める。
// .typ ファイルの監視は、同梱の Rust の octavo の typst-server に、保存のたびに組ませる（Typst の
// コマンドが要らない。読んだファイルが変わっていなければ組み直さない）。同梱のものが無ければ
// `typst watch` を裏で動かす。
import * as cp from 'child_process';
import * as crypto from 'crypto';
import * as path from 'path';
import * as vscode from 'vscode';
import { manuscriptPlace } from './linemap';
import { bundledRustPath, spawnTool, spawnTypst } from './runner';
import { typstProblems } from './runs';

interface Watch {
    label: string;
    stop(): void;
}

interface ServerAnswer {
    ok?: boolean;
    changed?: boolean;
    output?: string;
    pages?: number;
    seconds?: number;
}

export class Watches implements vscode.Disposable {
    private readonly watches = new Map<string, Watch>();
    private readonly status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
    private readonly problems = vscode.languages.createDiagnosticCollection('octavo-watch');

    constructor(private readonly output: vscode.OutputChannel) {
        this.status.command = 'octavo.stopWatching';
    }

    dispose(): void {
        for (const w of this.watches.values()) {
            w.stop();
        }
        this.watches.clear();
        this.status.dispose();
        this.problems.dispose();
    }

    private show(): void {
        const n = this.watches.size;
        if (n === 0) {
            this.status.hide();
            return;
        }
        this.status.text = `$(eye) ${vscode.l10n.t('Octavo: watching {0}', n)}`;
        this.status.tooltip = [...this.watches.values()].map((w) => w.label).join('\n')
            + '\n' + vscode.l10n.t('Click to stop');
        this.status.show();
    }

    private add(key: string, w: Watch): void {
        this.watches.get(key)?.stop();
        this.watches.set(key, w);
        this.show();
    }

    private removed(key: string, w: Watch): void {
        if (this.watches.get(key) === w) {
            this.watches.delete(key);
            this.show();
        }
    }

    /** ステータスバーから。一つなら止め、いくつもあれば選ばせる。 */
    async pickAndStop(): Promise<void> {
        const all = [...this.watches.entries()];
        if (all.length === 0) {
            return;
        }
        const everything = vscode.l10n.t('Stop all');
        const picked = all.length === 1 ? all[0][1].label : await vscode.window.showQuickPick(
            [...all.map(([, w]) => w.label), everything], { placeHolder: vscode.l10n.t('Stop watching') });
        if (!picked) {
            return;
        }
        for (const [key, w] of all) {
            if (picked === everything || picked === w.label) {
                w.stop();
                this.removed(key, w);
            }
        }
    }

    /** 動いているプロセスの出力を、出力パネルに行ごとに流す。 */
    private pipe(child: cp.ChildProcess, label: string): void {
        const write = (b: Buffer) => {
            for (const line of b.toString().split(/\r?\n/)) {
                if (line.trim()) {
                    this.output.appendLine(`[${label}] ${line}`);
                }
            }
        };
        child.stdout?.on('data', write);
        child.stderr?.on('data', write);
    }

    /** octavo watch（原稿を見張り、変われば組み直す）。 */
    startOctavo(cwd: string, args: string[]): void {
        const key = `octavo:${cwd}`;
        const label = vscode.l10n.t('octavo watch in {0}', path.basename(cwd));
        const child = spawnTool(cwd, args);
        const w: Watch = { label, stop: () => child.kill() };
        this.pipe(child, 'watch');
        child.on('error', (e) => this.output.appendLine(`[watch] ${e.message}`));
        child.on('close', (code) => {
            this.removed(key, w);
            this.output.appendLine(`[watch] ${vscode.l10n.t('stopped')}${code ? ` (${code})` : ''}`);
        });
        this.add(key, w);
        this.output.appendLine(`\n== ${label}`);
        void vscode.window.showInformationMessage(vscode.l10n.t(
            'Octavo: watching. The output panel shows each rebuild; click "watching" in the status bar to stop.'));
    }

    /** 開いている .typ を見張って PDF に組む。組めたら onFirst（PDF を開く）。 */
    startTypst(file: string, onFirst: (pdf: string) => void): void {
        const key = `typst:${file}`;
        const label = vscode.l10n.t('Typst watch of {0}', path.basename(file));
        this.output.appendLine(`\n== ${label}`);
        const exe = bundledRustPath();
        const w = exe ? this.typstServer(exe, file, label, onFirst) : this.typstWatch(file, label, onFirst);
        this.add(key, w);
    }

    /** 同梱の octavo の typst-server に、保存のたびに組ませる。 */
    private typstServer(exe: string, file: string, label: string, onFirst: (pdf: string) => void): Watch {
        const dir = path.dirname(file);
        const pdf = file.replace(/\.typ$/i, '.pdf');
        const child = cp.spawn(exe, ['typst-server'], { cwd: dir });
        let buffer = '';
        let busy = false;
        let again = false;
        let first = true;
        const ask = (force: boolean) => {
            if (busy) {
                again = true;
                return;
            }
            busy = true;
            const req = { id: crypto.randomUUID(), root: dir, main: file, pdf, inputs: {}, cwd: dir, force };
            child.stdin?.write(JSON.stringify(req) + '\n');
        };
        child.stdout?.on('data', (b: Buffer) => {
            buffer += b.toString();
            let nl: number;
            while ((nl = buffer.indexOf('\n')) >= 0) {
                const line = buffer.slice(0, nl).trim();
                buffer = buffer.slice(nl + 1);
                if (!line.startsWith('{')) {
                    continue;
                }
                let got: ServerAnswer;
                try {
                    got = JSON.parse(line) as ServerAnswer;
                } catch {
                    continue;
                }
                busy = false;
                this.answered(got, dir, label);
                if (got.ok && first) {
                    first = false;
                    onFirst(pdf);
                }
                if (again) {
                    again = false;
                    ask(false);
                }
            }
        });
        child.stderr?.on('data', (b: Buffer) => this.output.append(b.toString()));
        // 見張る範囲は .typ のあるフォルダ（Typst が読めるのも、その下だけ）
        const saved = vscode.workspace.onDidSaveTextDocument((d) => {
            const rel = path.relative(dir, d.uri.fsPath);
            if (!rel.startsWith('..') && !path.isAbsolute(rel)) {
                ask(false);
            }
        });
        const watcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(dir, '**/*'));
        const changed = (u: vscode.Uri) => {
            if (!u.fsPath.toLowerCase().endsWith('.pdf')) {
                ask(false);
            }
        };
        watcher.onDidChange(changed);
        watcher.onDidCreate(changed);
        const stop = () => {
            saved.dispose();
            watcher.dispose();
            child.stdin?.end();
            child.kill();
        };
        const w: Watch = { label, stop };
        child.on('error', (e) => this.output.appendLine(`[typst] ${e.message}`));
        child.on('close', () => {
            saved.dispose();
            watcher.dispose();
            this.removed(`typst:${file}`, w);
            this.output.appendLine(`[typst] ${vscode.l10n.t('stopped')}`);
        });
        ask(true);
        return w;
    }

    private answered(got: ServerAnswer, dir: string, label: string): void {
        const text = (got.output ?? '').trimEnd();
        if (got.changed === false && got.ok) {
            return;
        }
        const when = new Date().toLocaleTimeString();
        this.output.appendLine(`[typst] ${when} ${got.ok
            ? vscode.l10n.t('written ({0} pages, {1} s)', got.pages ?? 0, (got.seconds ?? 0).toFixed(2))
            : vscode.l10n.t('failed')}`);
        if (text) {
            this.output.appendLine(text);
        }
        this.setProblems(text.split('\n'), dir, label);
    }

    private setProblems(report: string[], dir: string, label: string): void {
        // 前の回の分は消す（見張りは一つずつ別の結果になるが、見分けずに入れ替える）
        const old: vscode.Uri[] = [];
        this.problems.forEach((uri) => {
            old.push(uri);
        });
        for (const uri of old) {
            this.problems.delete(uri);
        }
        const byFile = new Map<string, vscode.Diagnostic[]>();
        for (const p of typstProblems(report)) {
            const at = manuscriptPlace(path.isAbsolute(p.file) ? p.file : path.join(dir, p.file), p.line);
            const d = new vscode.Diagnostic(
                new vscode.Range(at.line - 1, Math.max(0, p.column - 1), at.line - 1, 10000), p.message,
                p.severity === 'error' ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
            d.source = label;
            const list = byFile.get(at.file) ?? [];
            list.push(d);
            byFile.set(at.file, list);
        }
        for (const [f, list] of byFile) {
            this.problems.set(vscode.Uri.file(f), list);
        }
    }

    /** 同梱の octavo が無いとき: Typst のコマンドの `typst watch` を裏で。 */
    private typstWatch(file: string, label: string, onFirst: (pdf: string) => void): Watch {
        const dir = path.dirname(file);
        const child = spawnTypst(dir, ['watch', path.basename(file)]);
        let first = true;
        let text = '';
        const onText = (b: Buffer) => {
            const s = b.toString();
            this.output.append(s);
            text += s;
            if (/compiled (successfully|with warnings)/i.test(s) && first) {
                first = false;
                onFirst(file.replace(/\.typ$/i, '.pdf'));
            }
            if (/watching|compiled|error/i.test(s)) {
                this.setProblems(text.split('\n'), dir, label);
                text = '';
            }
        };
        child.stdout?.on('data', onText);
        child.stderr?.on('data', onText);
        const w: Watch = { label, stop: () => child.kill() };
        child.on('error', (e) => this.output.appendLine(`[typst] ${e.message}`));
        child.on('close', () => {
            this.removed(`typst:${file}`, w);
            this.output.appendLine(`[typst] ${vscode.l10n.t('stopped')}`);
        });
        return w;
    }
}
