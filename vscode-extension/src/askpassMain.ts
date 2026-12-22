// askpassMain.ts — sudo の SUDO_ASKPASS が呼ぶ小さなプログラム（VS Code の拡張機能の外で動く）。
//
// 引数: <ソケット> <sudo の問い>。拡張機能（askpass.ts）に「呼んだ sudo の番号」と問いを送り、利用者が VS Code の入力欄に
// 打ったパスワードを受け取って標準出力に書く（sudo はそれを読む）。何も保存しない。取り消されたら
// 終了コード 1（sudo はやめる）。
import * as net from 'net';

const [sock, ...prompt] = process.argv.slice(2);
const conn = net.connect(sock ?? '', () => conn.end(`${process.ppid}\n${prompt.join(' ') || 'Password:'}`));
const got: Buffer[] = [];
conn.on('data', (b: Buffer) => got.push(b));
conn.on('end', () => {
    const answer = Buffer.concat(got).toString('utf8');
    if (!answer.startsWith('ok\n')) {
        process.exit(1);
    }
    process.stdout.write(answer.slice(3) + '\n');
    process.exit(0);
});
conn.on('error', () => process.exit(1));
