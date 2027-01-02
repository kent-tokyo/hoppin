#!/usr/bin/env python3
"""Check which dependencies build C, C++ or assembly.

  python3 scripts/check_native.py

Hoppin is meant to be pure Rust. Fails when a dependency that is not in
ALLOWED builds native code, when one in ALLOWED no longer does, or when a
library feature in PURE has any. docs/native-code.md explains each.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Optional features included.
# libzstd-rs-sys: one assembly file on x86-64, feature `rust-zstd` only.
ALLOWED = {'aws-lc-sys', 'libsqlite3-sys', 'libzstd-rs-sys', 'zstd-sys'}
# Features of the `hoppin` library that build without a C compiler.
PURE = ['', 'csv', 'excel', 'csv,excel']
# A crate with one of these in its build script compiles or links native code.
BUILDERS = {'bindgen', 'cc', 'cmake', 'cxx-build', 'nasm-rs', 'pkg-config', 'vcpkg'}
TARGETS = ['x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu', 'x86_64-pc-windows-msvc',
           'x86_64-apple-darwin', 'aarch64-apple-darwin']


def native(tree):
    """The crates that use a builder, from `cargo tree --prefix depth`."""
    found, path = set(), []
    for line in tree.splitlines():
        match = re.match(r'(\d+)(\S+) v', line)
        if not match:
            continue
        depth, name = int(match[1]), match[2]
        path[depth:] = [name]
        # A builder's own dependencies (cmake uses cc) are not a use of it.
        if name in BUILDERS and depth and path[depth - 1] not in BUILDERS:
            found.add(path[depth - 1])
    return found


def tree(*packages):
    command = ['cargo', 'tree', '--locked', '--edges', 'normal,build', '--prefix', 'depth', *packages]
    for target in TARGETS:
        command += ['--target', target]
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding='utf-8').stdout


def problems(everything, pure):
    found = [f'{name} builds native code and is not in ALLOWED' for name in sorted(everything - ALLOWED)]
    found += [f'{name} is gone or pure Rust now: take it out of ALLOWED' for name in sorted(ALLOWED - everything)]
    found += [f'library feature "{features or "none"}" builds native code: {", ".join(sorted(names))}'
              for features, names in pure.items() if names]
    return found


def main():
    everything = native(tree('--workspace', '--all-features'))
    pure = {features: native(tree('-p', 'hoppin', '--no-default-features', '--features', features))
            for features in PURE}
    found = problems(everything, pure)
    for problem in found:
        print(problem, file=sys.stderr)
    if found:
        sys.exit(1)
    print(f'native code: {", ".join(sorted(everything))}; none in hoppin-csv and hoppin-excel')


if __name__ == '__main__':
    main()
