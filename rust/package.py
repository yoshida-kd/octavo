"""Package the Rust octavo for a release (stdlib only; run by .github/workflows/release.yml).

    python3 rust/package.py build   TARGET [--out DIR]     the binary + its third-party notice
    python3 rust/package.py wheel   TARGET BINDIR --out DIR   the wheel of octavo-kit (PyPI)
    python3 rust/package.py vsix    TARGET BINDIR          the binary into vscode-extension/bin/
    python3 rust/package.py archive TARGET BINDIR VERSION --out DIR   the GitHub Release file

TARGET is one of TARGETS (VS Code's names). BINDIR holds `octavo[.exe]` and
`octavo-THIRD-PARTY.txt`, as `build` writes them. Linux is built for glibc 2.28 with
cargo-zigbuild (`pip install cargo-zigbuild ziglang`), so it runs on older systems too.
"""
from __future__ import annotations

import argparse
import base64
import csv
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

RUST = Path(__file__).resolve().parent
REPO = RUST.parent

# VS Code target -> (Rust target, wheel platform tag)
TARGETS = {
    'linux-x64': ('x86_64-unknown-linux-gnu', 'manylinux_2_28_x86_64'),
    'linux-arm64': ('aarch64-unknown-linux-gnu', 'manylinux_2_28_aarch64'),
    'darwin-arm64': ('aarch64-apple-darwin', 'macosx_11_0_arm64'),
    'darwin-x64': ('x86_64-apple-darwin', 'macosx_10_12_x86_64'),
    'win32-x64': ('x86_64-pc-windows-msvc', 'win_amd64'),
    'win32-arm64': ('aarch64-pc-windows-msvc', 'win_arm64'),
}
GLIBC = '2.28'
NOTICE = 'octavo-THIRD-PARTY.txt'


def exe_name(target: str) -> str:
    return 'octavo.exe' if target.startswith('win32') else 'octavo'


# ------------------------------------------------------------------ build

def build(target: str, out: Path) -> Path:
    rust, _ = TARGETS[target]
    if 'linux' in rust:
        cmd = ['cargo', 'zigbuild', '--profile', 'dist', '--locked', '--target', f'{rust}.{GLIBC}']
    else:
        cmd = ['cargo', 'build', '--profile', 'dist', '--locked', '--target', rust]
    # fewer copies of what is called from many places: 3 MB less, the preview as fast (at 5: 6 MB less, but 5 % slower)
    flags = '-C llvm-args=--inline-threshold=100'
    env = {**os.environ, 'RUSTFLAGS': f"{os.environ.get('RUSTFLAGS', '')} {flags}".strip()}
    if 'apple' in rust:
        env.setdefault('MACOSX_DEPLOYMENT_TARGET', '11.0' if rust.startswith('aarch64') else '10.12')
    subprocess.run(['rustup', 'target', 'add', rust], cwd=RUST, check=True)
    subprocess.run(cmd, cwd=RUST, check=True, env=env)
    out.mkdir(parents=True, exist_ok=True)
    exe = exe_name(target)
    shutil.copy2(RUST / 'target' / rust / 'dist' / exe, out / exe)
    (out / NOTICE).write_text(notice(rust), encoding='utf-8', newline='\n')
    return out / exe


# ------------------------------------------------------------------ third-party notice

LICENSE_FILE = re.compile(r'^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)', re.I)


def notice(rust_target: str) -> str:
    """Every crate built into the binary for rust_target: name, version, license, and the
    license files it ships (the fonts' OFL among them, in typst-assets' NOTICE)."""
    meta = json.loads(subprocess.run(
        ['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', rust_target],
        cwd=RUST, check=True, capture_output=True, text=True, encoding='utf-8').stdout)
    pkgs = {p['id']: p for p in meta['packages']}
    nodes = {n['id']: n for n in meta['resolve']['nodes']}
    root = meta['resolve']['root']
    seen, todo = set(), [root]
    while todo:                                        # normal (not dev / build) dependencies
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]['deps']:
            if any(k['kind'] is None for k in dep['dep_kinds']):
                todo.append(dep['pkg'])
    seen.discard(root)
    parts = ['Octavo (the Rust octavo) is MIT-licensed. It contains the following software.\n'
             'A license text shared by several crates is given in full once; the others refer to it.\n']
    first: dict = {}                                   # text -> the crate it was first given under
    kinds: dict = {}                                   # 'MIT' / 'Apache' -> a crate with the full text
    missing = []
    for p in sorted((pkgs[i] for i in seen), key=lambda p: (p['name'], p['version'])):
        label = f"{p['name']} {p['version']}"
        head = f"{label} — {p.get('license') or 'see its license file'}"
        if p.get('repository'):
            head += f"\n{p['repository']}"
        parts.append('=' * 78 + '\n' + head + '\n')
        folder = Path(p['manifest_path']).parent
        files = sorted(f for f in folder.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
        if p.get('license_file'):
            files.append(folder / p['license_file'])
        given = False
        for f in dict.fromkeys(files):
            try:
                text = f.read_text(encoding='utf-8', errors='replace').strip()
            except OSError:
                continue
            given = True
            key = re.sub(r'\s+', ' ', text)
            if key in first:
                parts.append(f'--- {f.name}: the same text as under {first[key]}\n')
                continue
            first[key] = label
            if 'Apache License' in text and 'Version 2.0' in text and 'TERMS AND CONDITIONS' in text:
                kinds.setdefault('Apache-2.0', label)
            if 'Permission is hereby granted, free of charge' in text:
                kinds.setdefault('MIT', label)
            parts.append(f'--- {f.name}\n{text}\n')
        if not given:
            missing.append((p, len(parts)))
            parts.append('')
    for p, at in missing:
        authors = ', '.join(p.get('authors') or []) or 'its authors'
        lic = p.get('license') or ''
        refs = [f'{k}: the full text is under {v}' for k, v in kinds.items() if k in lic]
        parts[at] = (f'Copyright (c) {authors}. Licensed under {lic}.\n'
                     + ''.join(f'{r}.\n' for r in refs))
    # code and data ported into Octavo's own source (citeproc, the collation, the CSL locales)
    parts.append('=' * 78 + '\n' + (RUST / 'THIRD-PARTY-PORTED.txt').read_text(encoding='utf-8'))
    return '\n'.join(parts)


# ------------------------------------------------------------------ the wheel

def _record_hash(data: bytes) -> str:
    return 'sha256=' + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b'=').decode()


def metadata() -> tuple[str, str, str]:
    """(name, version, the METADATA file) of octavo-kit: pyproject.toml's [project], the version of Cargo.toml,
    README.md as the description."""
    project = tomllib.loads((REPO / 'pyproject.toml').read_text(encoding='utf-8'))['project']
    version = tomllib.loads((RUST / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    rows = [('Metadata-Version', '2.4'), ('Name', project['name']), ('Version', version),
            ('Summary', project['description']),
            *(('Project-URL', f'{k}, {v}') for k, v in project['urls'].items()),
            *(('Author', a['name']) for a in project['authors']),
            ('License-Expression', 'MIT'), ('License-File', 'LICENSE'), ('License-File', NOTICE),
            ('Keywords', ','.join(project['keywords'])),
            *(('Classifier', c) for c in project['classifiers']),
            ('Requires-Python', project['requires-python']),
            ('Description-Content-Type', 'text/markdown')]
    text = ''.join(f'{k}: {v}\n' for k, v in rows) + '\n' + (REPO / 'README.md').read_text(encoding='utf-8')
    return project['name'], version, text


def wheel(target: str, bindir: Path, out: Path) -> Path:
    """The wheel of octavo-kit for one platform: the binary as the `octavo` command, and nothing in Python."""
    _, plat = TARGETS[target]
    name, ver, meta = metadata()
    stem = f"{name.replace('-', '_')}-{ver}"
    info, tag = f'{stem}.dist-info', f'py3-none-{plat}'
    exe = exe_name(target)
    third = (bindir / NOTICE).read_bytes() if (bindir / NOTICE).is_file() else notice(TARGETS[target][0]).encode('utf-8')
    files = [(f'{stem}.data/scripts/{exe}', (bindir / exe).read_bytes(), 0o755),
             (f'{info}/METADATA', meta.encode('utf-8'), 0o644),
             (f'{info}/WHEEL', ('Wheel-Version: 1.0\nGenerator: octavo rust/package.py\n'
                               f'Root-Is-Purelib: false\nTag: {tag}\n').encode(), 0o644),
             (f'{info}/licenses/LICENSE', (REPO / 'LICENSE').read_bytes(), 0o644),
             (f'{info}/licenses/{NOTICE}', third, 0o644)]
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator='\n')
    w.writerows((arc, _record_hash(data), str(len(data))) for arc, data, _ in files)
    w.writerow((f'{info}/RECORD', '', ''))
    files.append((f'{info}/RECORD', buf.getvalue().encode('utf-8'), 0o644))
    out.mkdir(parents=True, exist_ok=True)
    dest = out / f'{stem}-{tag}.whl'
    with zipfile.ZipFile(dest, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as zw:
        for arc, data, mode in files:
            entry = zipfile.ZipInfo(arc, date_time=(2020, 1, 1, 0, 0, 0))
            entry.external_attr = (0o100000 | mode) << 16
            entry.compress_type = zipfile.ZIP_DEFLATED
            zw.writestr(entry, data)
    return dest


# ------------------------------------------------------------------ VS Code and GitHub

def into_vsix(target: str, bindir: Path) -> Path:
    """The binary and its notice into vscode-extension/bin/ (packaged with `vsce --target`)."""
    dest = REPO / 'vscode-extension' / 'bin'
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    exe = exe_name(target)
    shutil.copy2(bindir / exe, dest / exe)
    os.chmod(dest / exe, 0o755)
    shutil.copy2(bindir / NOTICE, dest / NOTICE)
    return dest / exe


def archive(target: str, bindir: Path, version: str, out: Path) -> Path:
    """octavo-<version>-<target>.tar.gz (.zip for Windows): the binary, its notice, the license."""
    exe = exe_name(target)
    out.mkdir(parents=True, exist_ok=True)
    top = f'octavo-{version}-{target}'
    files = {exe: bindir / exe, NOTICE: bindir / NOTICE, 'LICENSE': REPO / 'LICENSE'}
    if target.startswith('win32'):
        dest = out / f'{top}.zip'
        with zipfile.ZipFile(dest, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for arc, p in files.items():
                z.write(p, f'{top}/{arc}')
    else:
        dest = out / f'{top}.tar.gz'
        with tarfile.open(dest, 'w:gz') as t:
            for arc, p in files.items():
                info = t.gettarinfo(str(p), f'{top}/{arc}')
                info.mode = 0o755 if arc == exe else 0o644
                info.uid = info.gid = 0
                info.uname = info.gname = ''
                with open(p, 'rb') as f:
                    t.addfile(info, f)
    return dest


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    p = sub.add_parser('build')
    p.add_argument('target', choices=TARGETS)
    p.add_argument('--out', type=Path, default=RUST / 'dist')
    p = sub.add_parser('wheel')
    p.add_argument('target', choices=TARGETS)
    p.add_argument('bindir', type=Path)
    p.add_argument('--out', type=Path, required=True)
    p = sub.add_parser('vsix')
    p.add_argument('target', choices=TARGETS)
    p.add_argument('bindir', type=Path)
    p = sub.add_parser('archive')
    p.add_argument('target', choices=TARGETS)
    p.add_argument('bindir', type=Path)
    p.add_argument('version')
    p.add_argument('--out', type=Path, required=True)
    a = ap.parse_args(argv)
    if a.cmd == 'build':
        print(build(a.target, a.out))
    elif a.cmd == 'wheel':
        print(wheel(a.target, a.bindir, a.out))
    elif a.cmd == 'vsix':
        print(into_vsix(a.target, a.bindir))
    else:
        print(archive(a.target, a.bindir, a.version, a.out))
    return 0


if __name__ == '__main__':
    sys.exit(main())
