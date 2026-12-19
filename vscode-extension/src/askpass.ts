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

    private constructor(extensionPath: string) {
        this.dir = fs.mkdtempSync(path.join(os.tmpdir(), 'octavo-askpass-'));
        fs.chmodSync(this.dir, 0o700);
        const sock = path.join(this.dir, 's');
        this.server = net.createServer((conn) => this.answer(conn));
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
            const asked = Buffer.concat(got).toString('utf8').trim();
            const value = await vscode.window.showInputBox({
                password: true,
                ignoreFocusOut: true,
                title: vscode.l10n.t('Octavo: the setup needs your password (sudo)'),
                prompt: vscode.l10n.t('To install the tools. It goes only to sudo; Octavo does not keep it. ({0})',
                                      asked),
            });
            if (value === undefined) {
                this.cancelled = true;
                conn.end('no\n');
            } else {
                conn.end(`ok\n${value}`);
            }
        });
        conn.on('error', () => undefined);
    }

    dispose(): void {
        this.server.close();
        fs.rmSync(this.dir, { recursive: true, force: true });
    }
}
