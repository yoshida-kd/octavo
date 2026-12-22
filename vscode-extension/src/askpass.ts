// askpass.ts — 準備（setup.sh）をターミナル無しで動かすとき、sudo のパスワードを VS Code の入力欄で聞く。
//
// VS Code の Git が資格情報を聞くのと同じ形: 自分だけが読める一時フォルダに、Unix ソケットと、
// sudo に渡す SUDO_ASKPASS の小さなスクリプトを作る。sudo がそれを呼ぶと（askpassMain.ts）、
// ソケット越しにこちらへ問いが来て、伏せ字の入力欄を出し、打たれたものをそのまま返す。
// パスワードはどこにも書かず、覚えもしない。終わったらフォルダごと消す。
import * as fs from 'fs';
import * as net from 'net';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';

export class Askpass implements vscode.Disposable {
    private readonly dir: string;
    private readonly server: net.Server;
    /** SUDO_ASKPASS に渡すスクリプト */
    readonly script: string;
    /** 取り消されたか（何度も聞き直さない） */
    cancelled = false;
    /** 前に聞いてきた sudo のプロセス番号。同じ sudo がもう一度聞くのは、前の答えが違ったとき */
    private lastAsker = '';
    /** 開いている入力欄を閉じるため */
    private readonly closing = new vscode.CancellationTokenSource();

    private constructor(extensionPath: string) {
        this.dir = fs.mkdtempSync(path.join(os.tmpdir(), 'octavo-askpass-'));
        fs.chmodSync(this.dir, 0o700);
        const sock = path.join(this.dir, 's');
        // allowHalfOpen: askpassMain は問いを送ったら書く側を閉じる。既定（false）では、こちらも
        // その時点で閉じてしまい、入力欄の答えを返す前に空のまま終わる（sudo は「パスワード無し」）
        this.server = net.createServer({ allowHalfOpen: true }, (conn) => this.answer(conn));
        this.server.listen(sock);
        this.script = path.join(this.dir, 'askpass.sh');
        const main = path.join(extensionPath, 'out', 'askpassMain.js');
        const q = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
        fs.writeFileSync(this.script, `#!/bin/sh\nELECTRON_RUN_AS_NODE=1 exec ${q(process.execPath)} ${q(main)} `
            + `${q(sock)} "$@"\n`, { mode: 0o700 });
    }

    static start(extensionPath: string): Askpass {
        return new Askpass(extensionPath);
    }

    private answer(conn: net.Socket): void {
        const got: Buffer[] = [];
        conn.on('data', (b: Buffer) => got.push(b));
        conn.on('end', async () => {
            if (this.cancelled) {
                conn.end('no\n');
                return;
            }
            const text = Buffer.concat(got).toString('utf8');
            const nl = text.indexOf('\n');
            const asker = text.slice(0, nl);
            const asked = text.slice(nl + 1).trim();
            const again = asker === this.lastAsker;
            this.lastAsker = asker;
            const value = await vscode.window.showInputBox({
                password: true,
                ignoreFocusOut: true,
                title: vscode.l10n.t('Octavo: the setup needs your password (sudo)'),
                prompt: again
                    ? vscode.l10n.t('That password was not accepted. Type it again. ({0})', asked)
                    : vscode.l10n.t('To install the tools. It goes only to sudo; Octavo does not keep it. ({0})',
                                    asked),
            }, this.closing.token);
            if (value === undefined) {
                this.cancelled = true;
                conn.end('no\n');
            } else {
                conn.end(`ok\n${value}`);
            }
        });
        conn.on('error', () => undefined);
    }

    /** セットアップごと取り消す: 開いている入力欄を閉じ、このあとの問いにも答えない。 */
    cancel(): void {
        this.cancelled = true;
        this.closing.cancel();
    }

    dispose(): void {
        this.closing.dispose();
        this.server.close();
        fs.rmSync(this.dir, { recursive: true, force: true });
    }
}
