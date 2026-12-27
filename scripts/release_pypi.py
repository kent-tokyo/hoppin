#!/usr/bin/env python3
"""Choose the files to upload to PyPI.

    python3 scripts/release_pypi.py VERSION DIST

Deletes from DIST what PyPI already has, and the source distribution while a
wheel is still missing: with it, `pip install` on that OS would start a Rust
build instead of installing the version before. Writes `publish` (true/false)
and `os` (the runners that test the wheels uploaded now, as JSON) to
$GITHUB_OUTPUT.
"""
import json
import os
from pathlib import Path
import re
import sys
import urllib.error
import urllib.request

# Platform tag in the wheel's name -> the runner that installs it from PyPI.
# Apple silicon has none: GitHub often has no runner for it. That wheel is
# tested before the tag, and release-python.yml compares what PyPI serves.
PLATFORMS = {
    'manylinux_2_28_x86_64': 'ubuntu-latest',
    'manylinux_2_28_aarch64': 'ubuntu-24.04-arm',
    'macosx_11_0_arm64': None,
    'macosx_10_12_x86_64': 'macos-15-intel',
    'win_amd64': 'windows-latest',
}


def platform(name):
    """The platform of a wheel's file name; None for anything else."""
    if not name.endswith('.whl'):
        return None
    # A wheel can name several platform tags, joined by dots. The macOS
    # minimum version may change with the toolchain, so only the CPU counts.
    for tag in name[:-4].rsplit('-', 1)[1].split('.'):
        if tag in PLATFORMS:
            return tag
        if tag.startswith('macosx_'):
            return 'macosx_11_0_arm64' if tag.endswith('arm64') else 'macosx_10_12_x86_64'
    raise ValueError(f'unknown platform: {name}')


def plan(built, published):
    """Returns (files to upload, runners that test the wheels uploaded now)."""
    wheels = {platform(name) for name in [*built, *published]} - {None}
    complete = wheels == set(PLATFORMS)
    upload = sorted(name for name in built
                    if name not in published and (name.endswith('.whl') or complete))
    new = {platform(name) for name in upload} - {None}
    return upload, [runner for tag, runner in PLATFORMS.items() if runner and tag in new]


def unexpected(names, version):
    """The names that are not a wheel or the source distribution of `version`."""
    v = re.escape(version)
    ours = re.compile(rf'hoppin-{v}(\.tar\.gz|-cp39-abi3-[A-Za-z0-9_.]+\.whl)')
    return [name for name in names if not ours.fullmatch(name)]


def pypi_files(version):
    try:
        request = urllib.request.Request(f'https://pypi.org/pypi/hoppin/{version}/json',
                                         headers={'User-Agent': 'hoppin-release'})
        with urllib.request.urlopen(request, timeout=60) as response:
            return {file['filename'] for file in json.load(response)['urls']}
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return set()
        raise


def main():
    version, dist = sys.argv[1], Path(sys.argv[2])
    built = sorted(path.name for path in dist.iterdir())
    wrong = unexpected(built, version)
    if wrong:
        sys.exit(f'not version {version}: {wrong}')
    upload, runners = plan(built, pypi_files(version))
    for name in built:
        if name not in upload:
            (dist / name).unlink()
    print('upload:', upload or 'nothing')
    with open(os.environ.get('GITHUB_OUTPUT', os.devnull), 'a', encoding='utf-8') as output:
        output.write(f'publish={"true" if upload else "false"}\n')
        output.write(f'os={json.dumps(runners)}\n')


if __name__ == '__main__':
    main()
