// PDFium as WebAssembly (pdfium-lib by paulocoutinhox, MIT build scripts; PDFium BSD-3-Clause and the parts built
// into it) into media/pdfium/, for the PDF viewer copied from Refolio (media/engine.js loads it). The release and its
// SHA-256 are Refolio's pin, recorded by tools/sync_viewer.py in scripts/viewer-source.json; the 5 MB wasm is not in
// the repository (the .vsix has it). Runs from vscode:prepublish (`npm run assets`). The zip is kept in ~/.cache
// between runs (Refolio's copy there is used too: the SHA-256 decides).
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync, copyFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { inflateRawSync } from 'node:zlib';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const { pdfium } = JSON.parse(readFileSync(join(root, 'scripts', 'viewer-source.json'), 'utf8'));
const RELEASE = pdfium.release, SHA256 = pdfium.sha256;
const URL_ZIP = `https://github.com/paulocoutinhox/pdfium-lib/releases/download/${RELEASE}/wasm.zip`;
const WANT = { 'release/node/pdfium.esm.js': 'pdfium.esm.js', 'release/node/pdfium.esm.wasm': 'pdfium.esm.wasm' };

const to = join(root, 'media', 'pdfium');
const cacheRoot = process.env.XDG_CACHE_HOME || join(homedir(), '.cache');
const zipName = `pdfium-lib-${RELEASE}-wasm.zip`;
const cache = join(cacheRoot, 'octavo-build', zipName);

const sha = (b) => createHash('sha256').update(b).digest('hex');

let zip = null;
for (const p of [cache, join(cacheRoot, 'refolio-build', zipName)]) {
  if (!existsSync(p)) continue;
  const b = readFileSync(p);
  if (sha(b) === SHA256) { zip = b; break; }
}
if (!zip) {
  console.log('downloading', URL_ZIP);
  const r = await fetch(URL_ZIP);
  if (!r.ok) throw new Error(`${URL_ZIP}: ${r.status}`);
  zip = Buffer.from(await r.arrayBuffer());
  if (sha(zip) !== SHA256) throw new Error(`pdfium-lib ${RELEASE}: SHA-256 ${sha(zip)} is not the pinned ${SHA256}`);
  mkdirSync(dirname(cache), { recursive: true });
  writeFileSync(cache, zip);
}

// the zip's central directory: name, method, sizes, where the local header is
const eocd = zip.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
let at = zip.readUInt32LE(eocd + 16);
const count = zip.readUInt16LE(eocd + 10);
mkdirSync(to, { recursive: true });
let found = 0;
for (let i = 0; i < count; i++) {
  const method = zip.readUInt16LE(at + 10), csize = zip.readUInt32LE(at + 20);
  const nlen = zip.readUInt16LE(at + 28), xlen = zip.readUInt16LE(at + 30), clen = zip.readUInt16LE(at + 32);
  const local = zip.readUInt32LE(at + 42);
  const name = zip.toString('utf8', at + 46, at + 46 + nlen);
  at += 46 + nlen + xlen + clen;
  if (!WANT[name]) continue;
  const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
  const raw = zip.subarray(start, start + csize);
  writeFileSync(join(to, WANT[name]), method === 8 ? inflateRawSync(raw) : raw);
  console.log('pdfium:', WANT[name]);
  found++;
}
if (found !== Object.keys(WANT).length) throw new Error('pdfium-lib: files missing in wasm.zip');
// the licence texts of PDFium and the parts built into the wasm go with the copy
copyFileSync(join(root, 'third_party', 'pdfium', 'LICENSES.md'), join(to, 'LICENSES.md'));
