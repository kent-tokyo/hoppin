#!/usr/bin/env python3
"""Build and test the MCPB bundle: `hoppin mcp` for AI clients, without Rust.

    python3 packaging/mcpb/bundle.py build --version V --linux BIN --macos BIN \
        --windows EXE --out hoppin-V.mcpb
    python3 packaging/mcpb/bundle.py test hoppin-V.mcpb
    python3 packaging/mcpb/bundle.py test-binary BIN
    python3 packaging/mcpb/bundle.py server-json hoppin-V.mcpb --version V

One file holds the binaries for macOS (universal), Windows x64 and Linux x64,
as an entry of the MCP Registry cannot say which system a package is for.
`build` runs on Linux: it asks the Linux binary for the tools to list. `test`
unpacks a bundle and starts it as a client would on this system. `server-json`
fills in server.json at the top of the repository for the MCP Registry.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
FILES = {'linux': 'server/linux/hoppin', 'macos': 'server/macos/hoppin', 'windows': 'server/windows/hoppin.exe'}


def session(command, requests, env=None):
    """Answers of an MCP server to the requests, by id."""
    lines = [{'jsonrpc': '2.0', 'id': 0, 'method': 'initialize',
              'params': {'protocolVersion': '2025-11-25', 'capabilities': {},
                         'clientInfo': {'name': 'bundle-test', 'version': '1'}}},
             {'jsonrpc': '2.0', 'method': 'notifications/initialized'}]
    lines += [{'jsonrpc': '2.0', 'id': n, 'method': method, 'params': params}
              for n, (method, params) in enumerate(requests, 1)]
    done = subprocess.run(command, input=''.join(json.dumps(line) + '\n' for line in lines).encode(),
                          stdout=subprocess.PIPE, timeout=120, check=True, env=env)
    answers = [json.loads(line) for line in done.stdout.decode('utf-8').splitlines()]
    return [answer['result'] for answer in sorted(answers, key=lambda a: a['id'])]


def build(args):
    manifest = json.loads((HERE / 'manifest.json').read_text(encoding='utf-8'))
    manifest['version'] = args.version
    hello, listed = session([str(Path(args.linux).resolve()), 'mcp'], [('tools/list', {})])
    if hello['serverInfo']['version'] != args.version:
        sys.exit(f"the Linux binary is {hello['serverInfo']['version']}, not {args.version}")
    manifest['tools'] = [{'name': tool['name'], 'description': tool['description']} for tool in listed['tools']]
    with zipfile.ZipFile(args.out, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as bundle:
        def add(name, data, mode):
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3  # Unix, so that the mode is kept
            info.external_attr = (0o100000 | mode) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            bundle.writestr(info, data)
        add('manifest.json', json.dumps(manifest, indent=2, ensure_ascii=False) + '\n', 0o644)
        add('icon.png', (HERE / 'icon.png').read_bytes(), 0o644)
        add('LICENSE', (ROOT / 'LICENSE').read_bytes(), 0o644)
        for system, name in FILES.items():
            add(name, Path(getattr(args, system)).read_bytes(), 0o755)
    print(f'{args.out}: {Path(args.out).stat().st_size / 1e6:.1f} MB, {len(manifest["tools"])} tools')


def check(command, folder, version=None, env=None):
    """Start the server on `folder` and use it."""
    shutil.copy(ROOT / 'fixtures/cjk/encoded/ja.cp932.csv', folder / 'sales.csv')
    hello, listed, inspected, outside = session(command, [
        ('tools/list', {}),
        ('tools/call', {'name': 'inspect', 'arguments': {'files': ['sales.csv']}}),
        ('tools/call', {'name': 'inspect', 'arguments': {'files': [str(ROOT / 'fixtures/cjk/encoded/ja.cp932.csv')]}}),
    ], env)
    text = inspected['content'][0]['text']
    names = [tool['name'] for tool in listed['tools']]
    assert version in (None, hello['serverInfo']['version']), hello['serverInfo']
    assert 'inspect' in names and not any('execute' in name for name in names), names
    assert not inspected.get('isError') and 'cp932' in text.lower(), text
    assert outside.get('isError'), 'a file outside the folder was read'
    print(f"ok: hoppin {hello['serverInfo']['version']}, {len(names)} tools")


def fill(value, values):
    for key, new in values.items():
        value = value.replace('${' + key + '}', new)
    assert '${' not in value, value
    return value


def test(args):
    with tempfile.TemporaryDirectory(prefix='hoppin テスト ') as tmp:
        # Resolved: on some systems the temporary folder is a link or a short name.
        tmp = Path(tmp).resolve()
        home, data = tmp / 'extension', tmp / 'データ'
        data.mkdir()
        with zipfile.ZipFile(args.bundle) as bundle:
            bundle.extractall(home)
            for info in bundle.infolist():
                (home / info.filename).chmod(info.external_attr >> 16 & 0o777)
        manifest = json.loads((home / 'manifest.json').read_text(encoding='utf-8'))
        config = manifest['server']['mcp_config']
        system = {'Darwin': 'darwin', 'Windows': 'win32', 'Linux': 'linux'}[platform.system()]
        config = {**config, **config['platform_overrides'].get(system, {})}
        values = {f'user_config.{key}': option.get('default', '') for key, option in manifest['user_config'].items()}
        values.update({'__dirname': str(home), 'user_config.folder': str(data)})
        command = [fill(part, values) for part in [config['command'], *config['args']]]
        env = {**os.environ, **{key: fill(value, values) for key, value in config['env'].items()}}
        check(command, data, None if args.any_version else manifest['version'], env)


def test_binary(args):
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp).resolve()
        check([*args.command, 'mcp', '--root', str(tmp)], tmp)


def server_json(args):
    path = ROOT / 'server.json'
    server = json.loads(path.read_text(encoding='utf-8'))
    server['version'] = args.version
    for package in server['packages']:
        package['version'] = args.version
    # Without a version, as the registry wants it: the address has it.
    server['packages'].append({
        'registryType': 'mcpb',
        'identifier': f"{server['repository']['url']}/releases/download/v{args.version}/{Path(args.bundle).name}",
        'fileSha256': hashlib.sha256(Path(args.bundle).read_bytes()).hexdigest(),
        'transport': {'type': 'stdio'},
    })
    path.write_text(json.dumps(server, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    one = commands.add_parser('build')
    for option in ('version', 'linux', 'macos', 'windows', 'out'):
        one.add_argument(f'--{option}', required=True)
    one.set_defaults(run=build)
    two = commands.add_parser('test')
    two.add_argument('bundle')
    two.add_argument('--any-version', action='store_true', help='the binary may have another version')
    two.set_defaults(run=test)
    three = commands.add_parser('test-binary')
    three.add_argument('command', nargs='+', help='the binary, or a program that runs it (arch -x86_64 BIN)')
    three.set_defaults(run=test_binary)
    four = commands.add_parser('server-json')
    four.add_argument('bundle')
    four.add_argument('--version', required=True)
    four.set_defaults(run=server_json)
    args = parser.parse_args()
    args.run(args)


if __name__ == '__main__':
    main()
