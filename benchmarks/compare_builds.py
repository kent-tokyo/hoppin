#!/usr/bin/env python3
"""Time the main paths of two or more Hoppin builds on the same machine.

Every build runs every task in alternating order, each run in a fresh
process. The outputs of all builds must be byte-identical, otherwise the
script stops. Input files come from the `gen_sales` example. macOS and Linux.

  python3 benchmarks/compare_builds.py \
    --generator target/release/examples/gen_sales \
    --build 0.8.10=/path/to/old/hoppin --build main=target/release/hoppin \
    --rows 1000000 --runs 5 --output /tmp/builds.json
"""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import threading
import time

INPUT = '''format = 1
name = "{name}"
[[steps]]
name = "in"
type = "csv-input"
file = "sales.utf-8.csv"
header = true
[[steps]]
name = "types"
type = "cast"
columns = {{ "数量" = "integer", "単価" = "integer", "金額" = "integer" }}
'''
OUTPUT = '''[[steps]]
name = "out"
type = "csv-output"
file = "{file}"
'''
PIPELINES = {
    'sort by two text columns, few values': '''[[steps]]
name = "sort"
type = "sort"
columns = ["店舗", "商品名"]
''',
    'sort by two text columns, all different': '''[[steps]]
name = "sort"
type = "sort"
columns = ["店舗", "伝票番号 desc"]
''',
    'group by two columns': '''[[steps]]
name = "group"
type = "group-by"
group = ["店舗", "商品名"]
aggregates = { "売上" = "sum(金額)", "件数" = "count()" }
''',
    'filter and calculate': '''[[steps]]
name = "filter"
type = "filter"
condition = "数量 >= 5 and 店舗 <> '仙台店'"
[[steps]]
name = "calc"
type = "calc"
columns = { "税込" = "round(金額 * 1.1)", "年月" = "format_date(to_date(売上日), 'yyyyMM')" }
''',
}


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def write_database(source, target):
    """The CSV as the SQLite table `sales`; quantities and amounts are integers."""
    with source.open(encoding='utf-8', newline='') as stream:
        rows = csv.reader(stream)
        header = next(rows)
        columns = ', '.join(f'{name} {"INTEGER" if name in ("数量", "単価", "金額") else "TEXT"}' for name in header)
        database = sqlite3.connect(target)
        database.execute(f'CREATE TABLE sales ({columns})')
        database.executemany(f'INSERT INTO sales VALUES ({", ".join("?" * len(header))})', rows)
        database.commit()
        database.close()


def sample_peak(pid, stop, peak):
    """Linux: ru_maxrss of a child includes the memory of the Python that
    forked it, so read the program's own high-water mark instead."""
    while not stop.wait(0.01):
        try:
            for line in Path(f'/proc/{pid}/status').read_text().splitlines():
                if line.startswith('VmHWM:'):
                    peak[0] = int(line.split()[1]) * 1024
        except OSError:
            return


def timed_run(command, cwd):
    log = cwd / 'run.log'
    with log.open('wb') as stream:
        started = time.perf_counter()
        process = subprocess.Popen(command, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT)
        stop, peak = threading.Event(), [0]
        sampler = None
        if sys.platform.startswith('linux'):
            sampler = threading.Thread(target=sample_peak, args=(process.pid, stop, peak))
            sampler.start()
        _, status, usage = os.wait4(process.pid, 0)
        elapsed = time.perf_counter() - started
    process.returncode = os.waitstatus_to_exitcode(status)
    stop.set()
    if sampler:
        sampler.join()
    if process.returncode:
        raise RuntimeError(f'{command} exited {process.returncode}: {log.read_text(errors="replace")[-2000:]}')
    if not sampler:
        return elapsed, usage.ru_maxrss
    # Above this Python's own size, ru_maxrss is the program's, and it also
    # covers programs that a launcher script started.
    if usage.ru_maxrss > resource.getrusage(resource.RUSAGE_SELF).ru_maxrss:
        return elapsed, max(peak[0], usage.ru_maxrss * 1024)
    return elapsed, peak[0]


def tasks(rows, excel_rows):
    """(label, rows, arguments, output file or None)"""
    yield 'inspect utf-8', rows, ['inspect', 'sales.utf-8.csv'], None
    yield 'inspect cp932', rows, ['inspect', 'sales.cp932.csv'], None
    yield 'convert utf-8 → utf-8', rows, ['convert', 'sales.utf-8.csv', 'out.csv'], 'out.csv'
    yield 'convert cp932 → utf-8', rows, ['convert', 'sales.cp932.csv', 'out.csv'], 'out.csv'
    yield 'convert utf-8 → cp932', rows, ['convert', '--to', 'cp932', 'sales.utf-8.csv', 'out.csv'], 'out.csv'
    yield 'convert xlsx → csv', excel_rows, ['convert', 'sales.xlsx', 'out.csv'], 'out.csv'
    yield 'convert csv → xlsx', excel_rows, ['convert', 'excel.csv', 'out.xlsx'], 'out.xlsx'
    yield 'run: SQLite → csv', rows, ['run', 'sqlite.toml'], 'sqlite.csv'
    for index, name in enumerate(PIPELINES):
        yield f'run: {name}', rows, ['run', f'pipeline{index}.toml'], f'pipeline{index}.csv'


def execute(builds, generator, rows, excel_rows, runs, warmup, work_dir, only=None):
    with tempfile.TemporaryDirectory(prefix='hoppin-builds-', dir=work_dir) as temp:
        root = Path(temp)
        for encoding in ('utf-8', 'cp932'):
            subprocess.run([generator, str(rows), encoding, str(root / f'sales.{encoding}.csv')],
                           check=True, capture_output=True)
        subprocess.run([generator, str(excel_rows), 'utf-8', str(root / 'excel.csv')], check=True, capture_output=True)
        # The last build writes the workbook that every build reads.
        subprocess.run([list(builds.values())[-1], 'convert', 'excel.csv', 'sales.xlsx'],
                       cwd=root, check=True, capture_output=True)
        write_database(root / 'sales.utf-8.csv', root / 'sales.db')
        (root / 'sqlite.toml').write_text(
            'format = 1\nname = "sqlite"\n[[steps]]\nname = "in"\ntype = "db-input"\nurl = "sqlite:sales.db"\n'
            'query = "SELECT * FROM sales"\n' + OUTPUT.format(file='sqlite.csv'), encoding='utf-8')
        for index, (name, steps) in enumerate(PIPELINES.items()):
            (root / f'pipeline{index}.toml').write_text(
                INPUT.format(name=name) + steps + OUTPUT.format(file=f'pipeline{index}.csv'), encoding='utf-8')
        results = []
        names = list(builds)
        for label, count, arguments, produced in tasks(rows, excel_rows):
            if only is not None and label not in only:
                continue
            samples = {name: [] for name in names}
            expected = None
            for turn in range(warmup + runs):
                for name in names if turn % 2 == 0 else reversed(names):
                    if produced:
                        (root / produced).unlink(missing_ok=True)
                    seconds, rss = timed_run([builds[name], *arguments], root)
                    if produced:
                        actual = sha256(root / produced)
                        expected = expected or actual
                        if actual != expected:
                            raise ValueError(f'{label}: the output of {name} differs')
                    if turn >= warmup:
                        samples[name].append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
            results.append({'task': label, 'rows': count, 'output_sha256': expected, 'builds': {
                name: {'median_seconds': statistics.median(s['seconds'] for s in taken),
                       'median_peak_rss_bytes': statistics.median(s['peak_rss_bytes'] for s in taken),
                       'samples': taken} for name, taken in samples.items()}})
            print(f'{label}: ' + ', '.join(f'{n} {b["median_seconds"]:.2f} s'
                                          for n, b in results[-1]['builds'].items()), file=sys.stderr)
        return {'platform': platform.platform(), 'cpus': os.cpu_count(), 'runs': runs, 'warmup': warmup,
                'builds': {name: {'version': subprocess.run([path, '--version'], capture_output=True, text=True,
                                                            check=True).stdout.strip(),
                                  'binary_sha256': sha256(Path(path))} for name, path in builds.items()},
                'inputs': {p.name: {'bytes': p.stat().st_size, 'sha256': sha256(p)}
                           for p in sorted(root.glob('sales.*'))},
                'results': results}


def markdown(report):
    names = list(report['builds'])
    lines = ['| Task | Rows | ' + ' | '.join(names) + f' | {names[0]} / {names[-1]} | Peak memory ({names[-1]}) |',
             '|---|---:|' + '---:|' * (len(names) + 2)]
    for result in report['results']:
        builds = result['builds']
        times = [builds[name]['median_seconds'] for name in names]
        lines.append(f'| {result["task"]} | {result["rows"]:,} | ' + ' | '.join(f'{t:.2f} s' for t in times)
                     + f' | {times[0] / times[-1]:.2f}× | {builds[names[-1]]["median_peak_rss_bytes"] / 1048576:.0f} MiB |')
    return '\n'.join(lines)


def slowdowns(report, percent):
    """Tasks where the last build is more than `percent` slower than the
    first, as {task: description}. Differences under 20 ms are timer noise and
    are left out."""
    names = list(report['builds'])
    found = {}
    for result in report['results']:
        before, after = (result['builds'][n]['median_seconds'] for n in (names[0], names[-1]))
        if after - before > 0.02 and after > before * (1 + percent / 100):
            found[result['task']] = f'{result["task"]}: {before:.2f} s -> {after:.2f} s (+{(after / before - 1) * 100:.0f}%)'
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--build', action='append', required=True, metavar='NAME=PATH',
                        help='a hoppin executable; give at least two, oldest first')
    parser.add_argument('--generator', required=True, help='the built gen_sales example')
    parser.add_argument('--rows', type=int, default=1_000_000)
    parser.add_argument('--excel-rows', type=int, default=300_000)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--max-slowdown', type=float, metavar='PERCENT',
                        help='exit with an error when a task is this much slower in the last build than in the first')
    parser.add_argument('--slower', type=Path, metavar='FILE',
                        help='with --max-slowdown, write the slowdowns to FILE (empty if none) and succeed')
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    builds = {}
    for build in args.build:
        name, separator, path = build.partition('=')
        if not separator or not shutil.which(path):
            parser.error(f'--build {build}: expected NAME=PATH of an executable')
        builds[name] = str(Path(path).resolve())
    if len(builds) < 2 or args.runs < 1 or args.rows < 1 or args.excel_rows < 1 or args.warmup < 0:
        parser.error('give two differently named builds and positive counts')
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    report = execute(builds, str(Path(args.generator).resolve()), args.rows, args.excel_rows,
                     args.runs, args.warmup, args.work_dir)
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')
    print(markdown(report))
    if args.max_slowdown is not None:
        confirmed = {}
        slower = slowdowns(report, args.max_slowdown)
        if slower:
            # A shared runner can slow one task for a while, so a task fails
            # only when it is slow again, measured twice as long.
            print('measuring again:\n' + '\n'.join(slower.values()), file=sys.stderr)
            again = execute(builds, str(Path(args.generator).resolve()), args.rows, args.excel_rows,
                            args.runs * 2, args.warmup, args.work_dir, only=set(slower))
            report['remeasured'] = again['results']
            args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')
            confirmed = slowdowns(again, args.max_slowdown)
        if args.slower:
            args.slower.write_text(''.join(f'{line}\n' for line in confirmed.values()), encoding='utf-8')
        elif confirmed:
            sys.exit('slower than allowed:\n' + '\n'.join(confirmed.values()))


if __name__ == '__main__':
    main()
