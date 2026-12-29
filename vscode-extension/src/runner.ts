// runner.ts — octavo CLI をどこで・どう実行するかを一箇所にまとめる。
//
// pandoc / LuaLaTeX / Typst は WSL か Linux サーバに入れる想定（README 参照）。
// VS Code 自体は素の Windows で動いていることが多いので、その場合は
// `wsl.exe` 越しに WSL 内の `octavo` を呼ぶ。Remote-WSL 拡張でウィンドウごと
// WSL の中に開いている場合は、拡張ホスト自体が Linux で動くので普通に
// 直接実行すればよい（`vscode.env.remoteName === 'wsl'` で判別できる）。
//
// Windows のパス（C:\Users\...）は wsl.exe に渡す前に /mnt/c/... に変換する。
//
// Windows で WSL を使わずに直接動かすこともできる（Linux・macOS の次の扱い）。
// 'auto' は、WSL にディストリが入っていれば今までどおり wsl.exe 越し、なければ直接。
// 直接のときのターミナルは PowerShell にし、コマンドもその書き方で組む。

import * as cp from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';

export type ExecutionMode = 'auto' | 'local' | 'wsl';

export interface RunResult {
    code: number | null;
    stdout: string;
    stderr: string;
}

function cfg() {
    return vscode.workspace.getConfiguration('octavo');
}

let wslDistroCache: boolean | undefined;

/** WSL にディストリが1つでも入っているか（登録簿の Lxss の下を見る。一度だけ）。 */
function hasWslDistro(): boolean {
    if (wslDistroCache === undefined) {
        try {
            const out = cp.execFileSync('reg', ['query',
                'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss'],
                { encoding: 'utf8', timeout: 3000, windowsHide: true });
            wslDistroCache = /\\Lxss\\\{/i.test(out);
        } catch {
            wslDistroCache = false;
        }
    }
    return wslDistroCache;
}

/** 'auto' を実際のモードに解決する。Remote-WSL の中では常に local 扱い。 */
export function resolveMode(): 'local' | 'wsl' {
    const mode = cfg().get<ExecutionMode>('executionMode', 'auto');
    if (mode !== 'auto') {
        return mode;
    }
    if (vscode.env.remoteName === 'wsl' || process.platform !== 'win32') {
        return 'local';
    }
    return hasWslDistro() ? 'wsl' : 'local';
}

/** Windows で WSL を通さず直接動かしているか（ターミナルは PowerShell）。 */
export function isWindowsNative(): boolean {
    return process.platform === 'win32' && resolveMode() === 'local';
}

/** PowerShell の単一引用符。中の ' は '' にする。 */
export function psq(s: string): string {
    return `'${s.replace(/'/g, "''")}'`;
}

/** `C:\Users\me\proj` -> `/mnt/c/Users/me/proj`（wsl.exe に渡すときだけ使う）。 */
export function toWslPath(winPath: string): string {
    const m = /^([A-Za-z]):[\\/](.*)$/.exec(winPath);
    if (!m) {
        // すでに /mnt/... や UNC でない相対パスなど。そのまま POSIX 区切りにするだけ。
        return winPath.replace(/\\/g, '/');
    }
    const drive = m[1].toLowerCase();
    const rest = m[2].replace(/\\/g, '/');
    return `/mnt/${drive}/${rest}`;
}

/** シェルに渡すための POSIX シングルクォート引用。 */
export function shq(s: string): string {
    return `'${s.replace(/'/g, `'\\''`)}'`;
}

/**
 * 準備（setup.sh）が octavo と uv を入れる場所。ログインし直す前の VS Code や
 * Remote-SSH のサーバはこれを PATH に持っていないことが多いので、こちらで足す。
 * macOS では Homebrew の場所も（Dock から開いた VS Code にはないことがある）。
 */
export function extraPathDirs(): string[] {
    const dirs = [path.join(os.homedir(), '.local', 'bin')];
    if (process.platform === 'darwin') {
        dirs.push('/opt/homebrew/bin', '/usr/local/bin', '/Library/TeX/texbin');
    }
    if (process.platform === 'win32' && process.env.LOCALAPPDATA) {
        // winget が入れる単体のプログラム（Typst など）の置き場
        dirs.push(path.join(process.env.LOCALAPPDATA, 'Microsoft', 'WinGet', 'Links'));
    }
    const have = currentPath().split(path.delimiter);
    return dirs.filter((d) => !have.includes(d) && fs.existsSync(d));
}

/** Windows では環境変数の名前は Path のことが多い（大文字小文字を区別しない）。 */
function pathKey(env: NodeJS.ProcessEnv): string {
    return Object.keys(env).find((k) => k.toUpperCase() === 'PATH') ?? 'PATH';
}

// Windows の準備（winget）が書き換えた PATH は、VS Code を開き直すまで
// このプロセスに届かない。登録簿から読み直したものを持っておく。
let windowsPath: string | undefined;

function currentPath(): string {
    return windowsPath ?? process.env[pathKey(process.env)] ?? '';
}

/** Windows で、登録簿の（いまの）PATH を読み直す。ほかの OS では何もしない。 */
export function refreshWindowsPath(): Promise<void> {
    if (process.platform !== 'win32') {
        return Promise.resolve();
    }
    const script = "[Environment]::GetEnvironmentVariable('Path','Machine') + ';' + "
        + "[Environment]::GetEnvironmentVariable('Path','User')";
    return new Promise((resolve) => {
        cp.execFile('powershell.exe', ['-NoProfile', '-Command', script],
            { timeout: 15000, windowsHide: true }, (err, stdout) => {
                if (!err && stdout.trim()) {
                    windowsPath = stdout.trim();
                }
                resolve();
            });
    });
}

// この環境向けの .vsix に入っている Rust の octavo（`bin/octavo[.exe]`、rust/package.py が入れる）。
// CLI はこれで組版の文字の処理とプレビューの Typst を速くする（OCTAVO_RUST で渡す）
let bundledRust: string | undefined;

/** 拡張の置き場から、同梱の Rust の octavo を探しておく（activate で一度）。 */
export function findBundledRust(extensionPath: string): void {
    const exe = path.join(extensionPath, 'bin', process.platform === 'win32' ? 'octavo.exe' : 'octavo');
    if (!fs.existsSync(exe)) {
        bundledRust = undefined;
        return;
    }
    if (process.platform !== 'win32') {
        // .vsix を展開すると実行の許可が落ちることがある
        try {
            fs.chmodSync(exe, 0o755);
        } catch {
            // 書けない場所: そのまま（動かなければ CLI が Python だけで続ける）
        }
    }
    bundledRust = exe;
}

/** 同梱の Rust の octavo（無ければ undefined）。 */
export function bundledRustPath(): string | undefined {
    return bundledRust;
}

/** 子プロセスに渡す環境（表示の言語と、足りない PATH、同梱の Rust の octavo）。 */
function childEnv(): NodeJS.ProcessEnv {
    const env: NodeJS.ProcessEnv = { ...process.env, OCTAVO_LANG: octavoLang() };
    env[pathKey(env)] = [...extraPathDirs(), currentPath()].join(path.delimiter);
    // 利用者が OCTAVO_RUST を決めていればそちら（off も含めて）。WSL の中の CLI には渡さない
    // （この .vsix は Windows 用。WSL の CLI は wheel の中のものを使う）
    if (bundledRust && !env.OCTAVO_RUST) {
        env.OCTAVO_RUST = bundledRust;
    }
    return env;
}

// 同梱の Rust の octavo が自分で答えるコマンド（できないものは Python の CLI に渡す）。
// ほかのコマンド（--version・doctor など、CLI の版を見るもの）は octavo.command を呼ぶ。それが無ければ、
// どれも同梱の octavo に渡す（答えられないものは NO_PYTHON_EXIT で返り、Python の部分を入れるかを聞ける）
const RUST_FIRST = new Set(['documents', 'config', 'values', 'analysis', 'checkbib', 'migrate', 'new', 'build',
                            'check', 'preview-server', 'tool-get', 'env', 'setup', 'lock']);

/** その名前のプログラムが、octavo に渡す PATH にあるか（この機械で動かすときだけ分かる。ほかは undefined）。 */
export function onPath(name: string): boolean | undefined {
    if (resolveTarget(os.homedir()).mode !== 'local') {
        return undefined;
    }
    const names = process.platform === 'win32' ? [`${name}.exe`, `${name}.cmd`, `${name}.bat`] : [name];
    const env = childEnv();
    return (env.PATH ?? env.Path ?? '').split(path.delimiter)
        .some((d) => d !== '' && names.some((n) => fs.existsSync(path.join(d, n))));
}

/** 呼ぶもの: 同梱の Rust の octavo（Python の CLI は OCTAVO_PYTHON_CLI で渡す）か、octavo.command。 */
function localCommand(command: string, args: string[], env: NodeJS.ProcessEnv): string {
    const there = path.isAbsolute(command) ? fs.existsSync(command) : onPath(command);
    if (!bundledRust || (there && !RUST_FIRST.has(args[0] ?? ''))
        || (env.OCTAVO_RUST ?? '').trim().toLowerCase() === 'off') {
        return command;
    }
    if (!env.OCTAVO_PYTHON_CLI) {
        env.OCTAVO_PYTHON_CLI = command;
    }
    return bundledRust;
}

/** wsl.exe の bash -lc に渡す1行。~/.local/bin はログインシェルでも入っていないことがある。 */
function wslInner(cwd: string, command: string, args: string[]): string {
    return `export PATH="$HOME/.local/bin:$PATH"; cd ${shq(cwd)} && OCTAVO_LANG=${octavoLang()} `
        + `${shq(command)} ${args.map(shq).join(' ')}`;
}

function wslArgs(inner: string): string[] {
    const distro = cfg().get<string>('wslDistro', '') || '';
    return distro ? ['-d', distro, '-e', 'bash', '-lc', inner] : ['-e', 'bash', '-lc', inner];
}

export interface Target {
    /** 作業ディレクトリ。ローカルなら Windows/POSIX パスそのまま、wsl なら変換前の Windows パス。 */
    cwd: string;
    /** その環境向けに変換済みの cwd（wsl モードなら /mnt/c/... 形式）。 */
    resolvedCwd: string;
    mode: 'local' | 'wsl';
}

export function resolveTarget(cwd: string): Target {
    const mode = resolveMode();
    return {
        cwd,
        resolvedCwd: mode === 'wsl' ? toWslPath(cwd) : cwd,
        mode,
    };
}

/**
 * CLI に渡す表示の言語。**VS Code の表示言語に合わせる。**
 * Remote-SSH / wsl.exe 越しの子プロセスは ~/.bashrc を読まないので、
 * そこに書いた OCTAVO_LANG は効かず、サイドバーやプレビューのエラーが
 * VS Code と違う言語で出てしまう。ここで決めて渡す。
 */
export function octavoLang(): string {
    return vscode.env.language.toLowerCase().startsWith('ja') ? 'ja' : 'en';
}

/** child_process で叩き、stdout を丸ごと回収する（JSON を読みたいときに使う）。 */
export function runCapture(cwd: string, args: string[], timeoutMs = 20000): Promise<RunResult> {
    const command = cfg().get<string>('command', 'octavo') || 'octavo';
    const target = resolveTarget(cwd);
    const execOpts = { timeout: timeoutMs, maxBuffer: 32 * 1024 * 1024, env: childEnv() };

    return new Promise((resolve) => {
        // execFile のエラー型（ExecFileException）は code が number|string の
        // どちらもありうるので、ここでは緩く受けて RunResult.code に丸める。
        const done = (err: unknown, stdout: string, stderr: string): void => {
            const raw = (err as { code?: unknown } | null)?.code;
            const code = typeof raw === 'number' ? raw : (err ? 1 : 0);
            resolve({ code, stdout, stderr });
        };
        if (target.mode === 'local') {
            cp.execFile(localCommand(command, args, execOpts.env), args,
                        { ...execOpts, cwd: target.resolvedCwd }, done);
        } else {
            cp.execFile('wsl.exe', wslArgs(wslInner(target.resolvedCwd, command, args)),
                        execOpts, done);
        }
    });
}

/** 取り消したら、子の子（Quarto や R）まで止めるため、別のまとまり（プロセスグループ）で起こす。 */
const OWN_GROUP = process.platform !== 'win32';

/** 子プロセスを、それが起こしたものごと止める。子だけを止めると、分析が裏で最後まで動いて結果を書き換える。 */
function stopTree(child: cp.ChildProcess): void {
    if (child.pid === undefined) {
        return;
    }
    if (process.platform === 'win32') {
        cp.execFile('taskkill', ['/pid', String(child.pid), '/T', '/F'], () => undefined);
        return;
    }
    try {
        process.kill(-child.pid, 'SIGTERM');
    } catch {
        child.kill();
    }
}

/**
 * 出力を流しながら実行する（分析のように長いもの向け）。終わったら終了コードを返す。
 * token で取り消すと子プロセスを止める（wsl.exe 越しのときは wsl.exe を止める）。
 */
export function runStreaming(cwd: string, args: string[], onText: (s: string) => void,
                             token?: vscode.CancellationToken): Promise<number | null> {
    const command = cfg().get<string>('command', 'octavo') || 'octavo';
    const target = resolveTarget(cwd);
    const env = childEnv();
    let child: cp.ChildProcess;
    if (target.mode === 'local') {
        // 同梱の octavo が答えるもの（答えられなければ Python の CLI に渡す。それも無ければ終了コード 69）
        child = cp.spawn(localCommand(command, args, env), args,
                         { cwd: target.resolvedCwd, env, detached: OWN_GROUP });
    } else {
        child = cp.spawn('wsl.exe', wslArgs(wslInner(target.resolvedCwd, command, args)), { env });
    }
    child.stdout?.on('data', (b: Buffer) => onText(b.toString()));
    child.stderr?.on('data', (b: Buffer) => onText(b.toString()));
    const cancel = token?.onCancellationRequested(() => stopTree(child));
    return new Promise((resolve) => {
        child.on('error', (e) => { onText(`${e.message}\n`); cancel?.dispose(); resolve(null); });
        child.on('close', (code) => { cancel?.dispose(); resolve(code); });
    });
}

/**
 * --json のコマンドを、標準エラーを流しながら実行する（ビルドのように長いもの向け）。
 * 標準出力は最後にまとめて返す（JSON を読むため）。同梱の Rust の octavo が答えるものはそちらから。
 */
export function runJsonStreaming(cwd: string, args: string[], onText: (s: string) => void,
                                 token?: vscode.CancellationToken): Promise<{ code: number | null; stdout: string }> {
    const command = cfg().get<string>('command', 'octavo') || 'octavo';
    const target = resolveTarget(cwd);
    const env = childEnv();
    const child = target.mode === 'local'
        ? cp.spawn(localCommand(command, args, env), args, { cwd: target.resolvedCwd, env, detached: OWN_GROUP })
        : cp.spawn('wsl.exe', wslArgs(wslInner(target.resolvedCwd, command, args)), { env });
    const out: Buffer[] = [];
    child.stdout?.on('data', (b: Buffer) => out.push(b));
    child.stderr?.on('data', (b: Buffer) => onText(b.toString()));
    const cancel = token?.onCancellationRequested(() => stopTree(child));
    return new Promise((resolve) => {
        child.on('error', (e) => { onText(`${e.message}\n`); cancel?.dispose(); resolve({ code: null, stdout: '' }); });
        child.on('close', (code) => {
            cancel?.dispose();
            resolve({ code, stdout: Buffer.concat(out).toString() });
        });
    });
}

/** octavo を動かしたままにする（プレビューの常駐 `octavo preview-server` など）。標準入出力でやりとりする。 */
export function spawnTool(cwd: string, args: string[]): cp.ChildProcess {
    const command = cfg().get<string>('command', 'octavo') || 'octavo';
    const target = resolveTarget(cwd);
    const env = childEnv();
    if (target.mode === 'local') {
        return cp.spawn(localCommand(command, args, env), args, { cwd: target.resolvedCwd, env });
    }
    return cp.spawn('wsl.exe', wslArgs(wslInner(target.resolvedCwd, command, args)), { env });
}

/** Typst のコマンド（設定 octavo.typstCommand）を裏で動かす（.typ の監視で、同梱の octavo が無いとき）。 */
export function spawnTypst(cwd: string, args: string[]): cp.ChildProcess {
    const command = cfg().get<string>('typstCommand', 'typst') || 'typst';
    const target = resolveTarget(cwd);
    const env = childEnv();
    if (target.mode === 'local') {
        return cp.spawn(command, args, { cwd: target.resolvedCwd, env });
    }
    return cp.spawn('wsl.exe', wslArgs(`export PATH="$HOME/.local/bin:$PATH"; cd ${shq(target.resolvedCwd)} && `
        + [command, ...args].map(shq).join(' ')), { env });
}

/** 設定ファイル（octavo.toml、前の形の octavo.config.py）をワークスペース内から探す（設定で明示されていればそれを優先）。 */
/** near: 開いているファイルの代わりに、このファイルのプロジェクトを選ぶ（画面の「いまのプロジェクト」は変えない）。 */
export async function findConfig(near?: vscode.Uri): Promise<vscode.Uri | undefined> {
    const explicit = cfg().get<string>('configPath', '');
    const folders = vscode.workspace.workspaceFolders;
    if (!folders || folders.length === 0) {
        return undefined;
    }
    if (explicit) {
        return vscode.Uri.joinPath(folders[0].uri, explicit);
    }
    const hits = preferToml(await vscode.workspace.findFiles(CONFIG_GLOB,
        '**/{node_modules,build,.git,renv,.venv}/**', 50));
    if (hits.length === 0) {
        lastConfig = undefined;
        return undefined;
    }
    if (near) {
        return vscode.Uri.file(pickConfig(hits.map((u) => u.fsPath), near, lastConfig));
    }
    lastConfig = pickConfig(hits.map((u) => u.fsPath),
                            vscode.window.activeTextEditor?.document.uri, lastConfig);
    return vscode.Uri.file(lastConfig);
}

/** 設定ファイルの名前。octavo.toml が今の形、octavo.config.py は書き換える前の形（まだ読める）。 */
export const CONFIG_GLOB = '**/{octavo.toml,octavo.config.py}';

export function isConfigFile(fileName: string): boolean {
    const base = path.basename(fileName);
    return base === 'octavo.toml' || base === 'octavo.config.py';
}

/** 同じフォルダに両方あれば octavo.toml（CLI も先に読む）。 */
export function preferToml(hits: vscode.Uri[]): vscode.Uri[] {
    const tomlDirs = new Set(hits.filter((u) => u.fsPath.endsWith('octavo.toml'))
        .map((u) => path.dirname(u.fsPath)));
    return hits.filter((u) => u.fsPath.endsWith('octavo.toml') || !tomlDirs.has(path.dirname(u.fsPath)));
}

/** 直前に選んだ設定（別のプロジェクトのファイルに移るまでは、それを使い続ける）。 */
let lastConfig: string | undefined;

/** 1つのワークスペースに Octavo のプロジェクトがいくつもあるとき、どれを使うか。
 *  いま開いているファイルが入っているもの（入れ子なら一番近いもの）、なければ
 *  直前に使っていたもの、それもなければルートに近いもの。 */
export function pickConfig(configs: string[], active?: vscode.Uri, last?: string): string {
    const byDepth = [...configs].sort(
        (a, b) => a.split(path.sep).length - b.split(path.sep).length);
    if (active && active.scheme === 'file') {
        const inside = byDepth.filter((c) => {
            const dir = path.dirname(c) + path.sep;
            return active.fsPath.startsWith(dir);
        });
        if (inside.length) {
            return inside[inside.length - 1];
        }
    }
    if (last && configs.includes(last)) {
        return last;
    }
    return byDepth[0];
}

export function dirOf(uri: vscode.Uri): string {
    return path.dirname(uri.fsPath);
}

/** `/mnt/c/Users/...` -> `C:\Users\...`。/mnt/<drive>/ 形式でなければ undefined。 */
export function fromWslPath(p: string): string | undefined {
    const m = /^\/mnt\/([a-z])\/(.*)$/i.exec(p);
    if (!m) {
        return undefined;
    }
    return `${m[1].toUpperCase()}:\\${m[2].replace(/\//g, '\\')}`;
}

/** Show a file in VS Code's own Explorer: over Remote-SSH the system's file manager cannot reach it (and from there it can
 *  be downloaded). */
export async function showInExplorer(toolPath: string): Promise<void> {
    const uri = resolvePathFromTool(toolPath);
    if (uri) {
        await vscode.commands.executeCommand('revealInExplorer', uri);
    }
}

/**
 * `octavo` の出力に出てくるパス（実行環境側の絶対パス）を、VS Code が
 * `vscode.Uri.file()` で開ける形に変換する。
 *
 * - local モード（Remote-WSL の中、または素の Linux/Mac）: そのまま使える
 * - wsl モード（Windows の VS Code から wsl.exe 越し）: `/mnt/c/...` は
 *   `C:\...` に戻せる。WSL のホーム以下など `/mnt/` の外は Windows 側から
 *   直接は触れないので undefined を返す（呼び出し側はそのパスに対する
 *   診断表示を諦めてよい — エディタで開いているドキュメント自体への
 *   診断には影響しない）。
 */
export function resolvePathFromTool(toolPath: string): vscode.Uri | undefined {
    if (resolveMode() === 'local') {
        return vscode.Uri.file(toolPath);
    }
    const win = fromWslPath(toolPath);
    return win ? vscode.Uri.file(win) : undefined;
}

/** wsl.exe の中で1行のコマンドを実行して標準出力を取る（octavo 以外を呼ぶとき）。 */
function runInWsl(inner: string, timeoutMs: number): Promise<RunResult> {
    return new Promise((resolve) => {
        cp.execFile('wsl.exe', wslArgs(inner), { timeout: timeoutMs, maxBuffer: 64 * 1024 * 1024 },
            (err, stdout, stderr) => resolve({ code: err ? 1 : 0, stdout, stderr }));
    });
}

/**
 * `octavo` が作ったファイルの中身を読む（プレビューが PDF を読むのに使う）。
 *
 * Windows の VS Code から wsl.exe 越しに動かしていて、しかも出力が `/mnt/`
 * の外（WSL のホーム以下など）にあると、Windows 側から直接は開けない。
 * その場合だけ `base64` で取得する。ふだんは普通にファイルを読む。
 */
export async function readToolFile(p: string): Promise<Uint8Array | undefined> {
    const uri = resolvePathFromTool(p);
    if (uri) {
        try {
            return await vscode.workspace.fs.readFile(uri);
        } catch {
            return undefined;
        }
    }
    const r = await runInWsl(`base64 -w0 ${shq(p)}`, 60000);
    if (r.code !== 0 || !r.stdout.trim()) {
        return undefined;
    }
    return new Uint8Array(Buffer.from(r.stdout.trim(), 'base64'));
}

export function describeMode(): string {
    const mode = resolveMode();
    if (mode === 'local') {
        return vscode.env.remoteName === 'wsl'
            ? vscode.l10n.t('directly inside WSL')
            : vscode.l10n.t('directly on this machine');
    }
    const distro = cfg().get<string>('wslDistro', '');
    return distro
        ? vscode.l10n.t('through wsl.exe ({0})', distro)
        : vscode.l10n.t('through wsl.exe');
}

/**
 * octavo コマンドだけを拡張機能と同じ版にする（uv tool install。sudo は要らない）。
 * セットアップ全体（pandoc・R …）を流し直すまでもないときに使う。閉じたら onClose。
 */
export function runCliUpdate(version: string, pressEnter: string, onClose: () => void): vscode.Terminal {
    const target = resolveTarget(os.homedir());
    const spec = `octavo-kit==${version}`;
    let term: vscode.Terminal;
    if (isWindowsNative()) {
        // uv は ~\.local\bin にあり、まだ PATH に載っていないこともある
        const line = `$u = (Get-Command uv -ErrorAction SilentlyContinue).Source; `
            + `if (-not $u) { $u = Join-Path $HOME '.local\\bin\\uv.exe' }; `
            + `& $u tool install --force ${psq(spec)}; Write-Host ''; Read-Host ${psq(pressEnter)}`;
        term = vscode.window.createTerminal({
            name: 'Octavo: update', shellPath: 'powershell.exe',
            shellArgs: ['-NoProfile', '-Command', line] });
    } else {
        const line = `U="$(command -v uv || echo "$HOME/.local/bin/uv")"; `
            + `"$U" tool install --force ${shq(spec)}; echo; read -r -p ${shq(pressEnter)} _`;
        term = target.mode === 'local'
            ? vscode.window.createTerminal({ name: 'Octavo: update', shellPath: '/bin/bash', shellArgs: ['-c', line] })
            : vscode.window.createTerminal({ name: 'Octavo: update', shellPath: 'wsl.exe', shellArgs: wslArgs(line) });
    }
    const sub = vscode.window.onDidCloseTerminal((t) => {
        if (t === term) {
            sub.dispose();
            onClose();
        }
    });
    term.show();
    return term;
}

/**
 * setup.sh をターミナルで実行する（sudo のパスワードを打ってもらうのでターミナル）。
 * 終わったら Enter で閉じる。閉じたら onClose が呼ばれる。
 */
/** setup.sh を、ターミナルではなく裏で動かせるか（この機械で直接動く Linux / macOS）。 */
export function canSetupInBackground(): boolean {
    return (process.platform === 'linux' || process.platform === 'darwin')
        && resolveTarget(os.homedir()).mode === 'local';
}

/** セットアップに渡す、環境に合わせた指定。r: R も扱う。tex: TeX Live / MacTeX も入れる。 */
export interface SetupParts { r: boolean; tex: boolean }

function setupFlags(parts: SetupParts): string[] {
    return [...(parts.r ? [] : ['--no-r']), ...(parts.tex ? ['--with-tex'] : [])];
}

/** setup.sh を裏で動かす。sudo のパスワードは askpass（SUDO_ASKPASS）が聞く。 */
export function spawnSetupScript(dir: string, version: string, askpass: string,
                                 parts: SetupParts): cp.ChildProcess {
    const env = { ...childEnv(), SUDO_ASKPASS: askpass, NO_COLOR: '1' };
    return cp.spawn('bash', [path.join(dir, 'setup.sh'), '--octavo-version', version, ...setupFlags(parts)],
                    { cwd: os.homedir(), env });
}

export function runSetupScript(dir: string, version: string, parts: SetupParts, pressEnter: string,
                               onClose: () => void): vscode.Terminal {
    const target = resolveTarget(os.homedir());
    let term: vscode.Terminal;
    if (isWindowsNative()) {
        // Windows で直接: setup.ps1（winget）
        const script = path.join(dir, 'setup.ps1');
        const line = `& ${psq(script)} -OctavoVersion ${psq(version)}${parts.r ? '' : ' -NoR'}; `
            + `Write-Host ''; Read-Host ${psq(pressEnter)}`;
        term = vscode.window.createTerminal({
            name: 'Octavo: setup', shellPath: 'powershell.exe',
            shellArgs: ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', line],
            env: { OCTAVO_LANG: octavoLang() } });
    } else {
        const script = path.join(dir, 'setup.sh');
        const scriptPath = target.mode === 'wsl' ? toWslPath(script) : script;
        const line = `bash ${shq(scriptPath)} --octavo-version ${shq(version)} ${setupFlags(parts).join(' ')}; `
            + `echo; read -r -p ${shq(pressEnter)} _`;
        term = target.mode === 'local'
            ? vscode.window.createTerminal({
                name: 'Octavo: setup', shellPath: '/bin/bash', shellArgs: ['-c', line],
                env: { OCTAVO_LANG: octavoLang() } })
            : vscode.window.createTerminal({
                name: 'Octavo: setup', shellPath: 'wsl.exe',
                shellArgs: wslArgs(`OCTAVO_LANG=${octavoLang()} ${line}`) });
    }
    const sub = vscode.window.onDidCloseTerminal((t) => {
        if (t === term) {
            sub.dispose();
            onClose();
        }
    });
    term.show();
    return term;
}
