#!/usr/bin/env python3
"""Large-data checks that the benchmarks do not cover. Manual, Linux.

  python3 scripts/qa/scale_tests.py --hoppin target/release/hoppin --rows 10000000 \
    [--sort-rows 100000000] [--files 10000] [--work-dir DIR] [--output scale.json]

Join of two inputs of --rows rows, group-by and unique with --rows distinct
keys, a window function, JSON Lines and Parquet round trips, an input with
many rejected rows, a sort of --sort-rows rows with 256 MB of memory, and
--rows rows read from a tenth of --files files and from all of them at once
(`*` in the file name), to show that memory does not grow with the files.
Every result is checked for its row count and totals, and the peak memory is
recorded. Needs about 60 bytes of free disk space per sort row.
"""
import argparse
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def source(name, file, kind='csv-input'):
    return f'[[steps]]\nname = "{name}"\ntype = "{kind}"\nfile = "{file}"\n'


def sink(file, kind='csv-output'):
    return f'[[steps]]\nname = "out"\ntype = "{kind}"\nfile = "{file}"\n'


def generate(path, rows, stride):
    """id (every number below rows, shuffled), a group of 10 and an amount."""
    program = f'BEGIN{{print "id,g,v"; for(i=0;i<{rows};i++){{k=(i*{stride})%{rows}; print k","(k%10)","(k%7)}}}}'
    with open(path, 'w') as out:
        subprocess.run(['awk', program], stdout=out, check=True)


def read(path, limit=None):
    with open(path) as f:
        header = next(f).rstrip('\n').split(',')
        for line in f:
            yield dict(zip(header, line.rstrip('\n').split(',')))


def totals(path, column):
    count, total = 0, 0
    with open(path) as f:
        at = next(f).rstrip('\n').split(',').index(column)
        for line in f:
            count += 1
            total += int(line.rstrip('\n').split(',')[at])
    return count, total


def run(hoppin, work, name, text, results):
    path = work / f'{name}.toml'
    path.write_text(f'name = "{name}"\n' + text)
    start = time.time()
    with open(work / 'stderr', 'w+') as err:
        process = subprocess.Popen([hoppin, 'run', str(path)], cwd=work, stdout=subprocess.DEVNULL, stderr=err)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        err.seek(0)
        record = {'case': name, 'seconds': round(time.time() - start, 1), 'exit': process.returncode,
                  'peak_mib': usage.ru_maxrss // 1024, 'error': err.read()[-300:]}
    results.append(record)
    return record


def clear(work):
    """Removes a case's outputs, so that large runs fit on the disk."""
    for f in work.glob('*.*'):
        if f.name not in ('a.csv', 'b.csv', 'stderr'):
            f.unlink()


def verdict(record, ok):
    record['ok'] = bool(ok and record['exit'] == 0)
    print(f"{'ok  ' if record['ok'] else 'FAIL'} {record['case']}: {record['seconds']} s, "
          f"{record['peak_mib']} MiB{'' if record['ok'] else ' ' + record['error']}", flush=True)


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--hoppin', required=True)
    args.add_argument('--rows', type=int, default=10_000_000)
    args.add_argument('--sort-rows', type=int, default=0)
    args.add_argument('--files', type=int, default=0)
    args.add_argument('--work-dir')
    args.add_argument('--output')
    a = args.parse_args()
    hoppin, n = str(Path(a.hoppin).resolve()), a.rows
    want = sum(i % 7 for i in range(7)) * (n // 7) + sum(range(n % 7))
    results = []
    with tempfile.TemporaryDirectory(dir=a.work_dir) as folder:
        work = Path(folder)
        generate(work / 'a.csv', n, 7919)
        generate(work / 'b.csv', n, 104729)

        clear(work)
        r = run(hoppin, work, 'join', source('a', 'a.csv') + source('b', 'b.csv') +
                '[[steps]]\nname = "j"\ntype = "join"\nleft = "a"\nright = "b"\nkeys = ["id"]\n' + sink('join.csv') +
                ''.join(f'[[hops]]\nfrom = "{x}"\nto = "{y}"\n' for x, y in [('a', 'j'), ('b', 'j'), ('j', 'out')]), results)
        verdict(r, r['exit'] == 0 and totals(work / 'join.csv', 'v') == (n, want))
        clear(work)
        r = run(hoppin, work, 'group-by distinct keys', source('a', 'a.csv') +
                '[[steps]]\nname = "g"\ntype = "group-by"\ngroup = ["id"]\naggregates = { total = "sum(v)" }\n' + sink('group.csv'), results)
        verdict(r, r['exit'] == 0 and totals(work / 'group.csv', 'total') == (n, want))
        clear(work)
        r = run(hoppin, work, 'unique', source('a', 'a.csv') +
                '[[steps]]\nname = "u"\ntype = "unique"\ncolumns = ["id"]\n' + sink('unique.csv'), results)
        verdict(r, r['exit'] == 0 and totals(work / 'unique.csv', 'v') == (n, want))
        clear(work)
        r = run(hoppin, work, 'window', source('a', 'a.csv') +
                '[[steps]]\nname = "w"\ntype = "window"\ngroup = ["g"]\n'
                'columns = { before = "lag(v)" }\n' + sink('window.csv'), results)
        verdict(r, r['exit'] == 0 and totals(work / 'window.csv', 'v') == (n, want))
        for kind, ext in [('json', 'jsonl'), ('parquet', 'parquet')]:
            clear(work)
            r = run(hoppin, work, f'{kind} out', source('a', 'a.csv') + sink(f't.{ext}', f'{kind}-output'), results)
            verdict(r, r['exit'] == 0)
            r = run(hoppin, work, f'{kind} in', source('t', f't.{ext}', f'{kind}-input') + sink(f'{kind}.csv'), results)
            verdict(r, r['exit'] == 0 and totals(work / f'{kind}.csv', 'v') == (n, want))
        clear(work)
        r = run(hoppin, work, 'half rejected', source('a', 'a.csv') +
                '[[steps]]\nname = "check"\ntype = "validate"\nrules = [{ column = "g", max = "4" }]\n' + sink('valid.csv'), results)
        # Rejected rows end a run with status 2; the others are written.
        ok = r['exit'] == 2 and totals(work / 'valid.csv', 'v')[0] == n // 2
        r['exit'] = 0 if ok else r['exit']
        verdict(r, ok)

        for files in (a.files // 10, a.files):
            if not files:
                continue
            clear(work)
            (work / 'many').mkdir(exist_ok=True)
            for f in (work / 'many').iterdir():
                f.unlink()
            each, total = n // files, 0
            for k in range(files):
                (work / 'many' / f'p{k:06}.csv').write_text(
                    'id,v\n' + ''.join(f'{i},{i % 7}\n' for i in range(k * each, (k + 1) * each)))
                total += sum(i % 7 for i in range(k * each, (k + 1) * each))
            r = run(hoppin, work, f'{files} files', source('a', 'many/*.csv') + sink('many.csv'), results)
            verdict(r, r['exit'] == 0 and totals(work / 'many.csv', 'v') == (each * files, total))

        if a.sort_rows:
            for f in work.glob('*.*'):
                if f.name != 'stderr':
                    f.unlink()
            m = a.sort_rows
            generate(work / 'big.csv', m, 7919)
            r = run(hoppin, work, f'sort {m} rows', source('a', 'big.csv') +
                    '[[steps]]\nname = "s"\ntype = "sort"\ncolumns = ["id"]\nmemory = "256MB"\n' + sink('sorted.csv'), results)
            count, ordered = 0, True
            if r['exit'] == 0:
                last = ''
                for row in read(work / 'sorted.csv'):
                    # CSV columns are text, so the order is by code point.
                    ordered &= row['id'] > last
                    last = row['id']
                    count += 1
            verdict(r, ordered and count == m)
    if a.output:
        Path(a.output).write_text(json.dumps({'rows': n, 'cpus': os.cpu_count(), 'results': results}, indent=1))
    sys.exit(0 if all(r['ok'] for r in results) else 1)


if __name__ == '__main__':
    main()
