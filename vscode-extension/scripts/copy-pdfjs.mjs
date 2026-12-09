// pdf.js を media/pdfjs/ に置く。npm の devDependency から**コピーする**ので、
// ビルド済みの 1.5MB をリポジトリに入れずに済む（.vsix には入る）。
// vscode:prepublish から走るので、vsce package すれば必ず揃う。
import { mkdirSync, copyFileSync, existsSync, readdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const from = join(root, 'node_modules', 'pdfjs-dist', 'legacy', 'build');
const to = join(root, 'media', 'pdfjs');

if (!existsSync(from)) {
  console.error('pdfjs-dist がない。npm ci してから。');
  process.exit(1);
}
mkdirSync(to, { recursive: true });
// **.js に置き換えて**置く。webview はファイルを拡張子で配るので、.mjs だと
// JavaScript として配られないことがある。module かどうかは <script type=module>
// と import 側が決めるので、拡張子が .js でも module として読める。
for (const [f, as] of [['pdf.min.mjs', 'pdf.min.js'],
                       ['pdf.worker.min.mjs', 'pdf.worker.min.js']]) {
  copyFileSync(join(from, f), join(to, as));
  console.log('copied', f, '->', as);
}
// pdf.js が要るときだけ取りに行くもの（media/preview.js の getDocument。Refolio の copy-pdfjs.mjs と同じ）:
// CMap（Adobe、BSD-3。日本語の書体を埋め込んでいない PDF）、基本の14書体（Foxit、BSD-3）、JPEG 2000・JBIG2 の
// 復号器と色の情報（OpenJPEG BSD-2、PDFium BSD-3、qcms MIT）。どのフォルダーも LICENSE を持っていく。
// Liberation の書体（GPL-2.0 と書体の例外）は入れない（pdf.js は Foxit かシステムの書体を使う）。
const dist = join(root, 'node_modules', 'pdfjs-dist');
for (const dir of ['cmaps', 'standard_fonts', 'wasm', 'iccs']) {
  rmSync(join(to, dir), { recursive: true, force: true });
  mkdirSync(join(to, dir), { recursive: true });
  for (const f of readdirSync(join(dist, dir))) {
    if (/Liberation/i.test(f)) continue;
    copyFileSync(join(dist, dir, f), join(to, dir, f));
  }
  console.log('copied', dir);
}
// Apache-2.0: 写しにはその使用許諾の文を付ける
copyFileSync(join(dist, 'LICENSE'), join(to, 'LICENSE'));
