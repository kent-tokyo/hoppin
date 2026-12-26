#!/usr/bin/env python3
"""Fail when a Linux wheel holds a library that needs static TLS.

    python3 scripts/check_wheel_tls.py WHEEL_OR_FOLDER...

Python loads the module at run time, when there may be no static TLS left:
"cannot allocate memory in static TLS block" (0.8.18). The linker marks such a
library with DF_STATIC_TLS. This reads that flag; the import itself is tested
on the built wheel.
"""
from pathlib import Path
import struct
import sys
import zipfile

PT_DYNAMIC, DT_FLAGS, DF_STATIC_TLS = 2, 30, 0x10


def needs_static_tls(data):
    """Whether this 64-bit little-endian ELF library is marked DF_STATIC_TLS."""
    if data[:6] != b'\x7fELF\x02\x01':
        raise ValueError('not a 64-bit little-endian ELF file')
    table, = struct.unpack_from('<Q', data, 32)
    size, count = struct.unpack_from('<HH', data, 54)
    for index in range(count):
        entry = table + index * size
        kind, = struct.unpack_from('<I', data, entry)
        if kind != PT_DYNAMIC:
            continue
        offset, = struct.unpack_from('<Q', data, entry + 8)
        length, = struct.unpack_from('<Q', data, entry + 32)
        for at in range(offset, offset + length, 16):
            tag, value = struct.unpack_from('<qQ', data, at)
            if tag == 0:
                break
            if tag == DT_FLAGS:
                return bool(value & DF_STATIC_TLS)
    return False


def check(wheel):
    """Returns the libraries in the wheel that need static TLS."""
    with zipfile.ZipFile(wheel) as archive:
        libraries = [name for name in archive.namelist() if name.endswith('.so') or '.so.' in name]
        if not libraries:
            raise ValueError(f'{wheel}: no shared library')
        return [name for name in libraries if needs_static_tls(archive.read(name))]


def main():
    wheels = []
    for path in map(Path, sys.argv[1:]):
        wheels += sorted(path.glob('*.whl')) if path.is_dir() else [path]
    if not wheels:
        sys.exit('no wheel to check')
    bad = [f'{wheel.name}: {name}' for wheel in wheels for name in check(wheel)]
    if bad:
        sys.exit('these need static TLS:\n' + '\n'.join(bad))
    print(f'no static TLS in {len(wheels)} wheel(s)')


if __name__ == '__main__':
    main()
