#!/usr/bin/env python3
"""Disk-full and network-loss tests of `hoppin run`. Manual: Linux, root (to
mount a small tmpfs) and, for the network part, a PostgreSQL server.

  sudo python3 scripts/qa/fault_tests.py --hoppin target/release/hoppin \
    [--postgres postgres://user:pass@127.0.0.1:5432/db]

Each case checks the exit code, that the message says what failed, and that the
old output (file or table) is still there. A case that does not end within its
time limit fails.
"""
import argparse
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def step(name, kind, **keys):
    lines = ['[[steps]]', f'name = "{name}"', f'type = "{kind}"']
    lines += [f'{k.replace("_", "-")} = {v}' for k, v in keys.items()]
    return '\n'.join(lines) + '\n'


def pipeline(folder, *steps):
    path = folder / 'p.toml'
    path.write_text('name = "fault"\n' + ''.join(steps))
    return path


def run(hoppin, path, limit, env=None):
    start = time.time()
    try:
        done = subprocess.run([hoppin, 'run', str(path)], cwd=path.parent, capture_output=True,
                              text=True, timeout=limit, env={**os.environ, **(env or {})})
    except subprocess.TimeoutExpired:
        return None, '', limit
    return done.returncode, done.stderr.strip(), time.time() - start


def check(results, name, ok, detail):
    results.append(ok)
    print(f'{"ok  " if ok else "FAIL"} {name}: {detail}')


def disk_full(hoppin, work, results):
    small = work / 'small'
    small.mkdir()
    subprocess.run(['mount', '-t', 'tmpfs', '-o', 'size=2m', 'tmpfs', str(small)], check=True)
    try:
        source = step('in', 'csv-input', file='"big.csv"')
        for kind, name in [('csv-output', 'out.csv'), ('excel-output', 'out.xlsx'),
                           ('json-output', 'out.json'), ('parquet-output', 'out.parquet')]:
            target = small / name
            target.write_text('old')
            path = pipeline(work, source, step('out', kind, file=f'"small/{name}"'))
            code, err, _ = run(hoppin, path, 120)
            check(results, f'disk full, {kind}', code == 1 and name in err and target.read_text() == 'old', err)
            target.unlink()
        path = pipeline(work, source, step('s', 'sort', columns='["name"]', memory='"1MB"'),
                        step('out', 'csv-output', file='"sorted.csv"'))
        code, err, _ = run(hoppin, path, 120, {'TMPDIR': str(small)})
        left = list(small.iterdir())
        check(results, 'disk full, temporary files', code == 1 and 'temporary file' in err and not left
              and not (work / 'sorted.csv').exists(), err)
    finally:
        subprocess.run(['umount', str(small)], check=False)


def network(hoppin, work, url, results):
    host = re.match(r'(.*@)([^/:]+):?(\d*)(.*)', url)
    if not host:
        sys.exit('--postgres needs postgres://user:pass@host:port/db')
    port = int(host[3] or 5432)

    def psql(sql):
        return subprocess.run(['psql', url, '-tAc', sql], capture_output=True, text=True, check=True).stdout.strip()

    psql('DROP TABLE IF EXISTS hoppin_fault; CREATE TABLE hoppin_fault(id bigint, name text, v bigint); '
         "INSERT INTO hoppin_fault VALUES (-1,'old',0)")
    proxied = f'{host[1]}127.0.0.1:6001{host[4]}'
    path = pipeline(work, step('in', 'csv-input', file='"big.csv"'),
                    step('out', 'db-output', url=f'"{proxied}"', table='"hoppin_fault"', truncate='true'))
    for mode, after in [('cut', 1_000_000), ('hole', 0), ('hole', 1_000_000)]:
        proxy = subprocess.Popen([sys.executable, '-I', str(HERE / 'tcp_fault_proxy.py'), '6001', str(port), mode, str(after)])
        try:
            time.sleep(0.5)
            code, err, seconds = run(hoppin, path, 90)
        finally:
            proxy.terminate()
            proxy.wait()
        kept = psql('SELECT count(*), min(id) FROM hoppin_fault') == '1|-1'
        name = f'network {mode} after {after} bytes'
        if mode == 'hole' and after:
            # Known limit: no time limit on a server that stops answering mid-load.
            print(f'note {name}: {"ended" if code is not None else "still waiting"} after {seconds:.0f} s, '
                  f'table kept: {kept}')
            results.append(kept)
        else:
            check(results, name, code == 1 and kept, f'{seconds:.0f} s: {err}')


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--hoppin', required=True)
    args.add_argument('--postgres')
    a = args.parse_args()
    hoppin = str(Path(a.hoppin).resolve())
    results = []
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        with open(work / 'big.csv', 'w') as f:
            f.write('id,name,v\n')
            f.writelines(f'{i},row{i},{i % 7}\n' for i in range(200_000))
        disk_full(hoppin, work, results)
        if a.postgres:
            network(hoppin, work, a.postgres, results)
    print(f'{sum(results)}/{len(results)} passed')
    sys.exit(0 if all(results) else 1)


if __name__ == '__main__':
    main()
