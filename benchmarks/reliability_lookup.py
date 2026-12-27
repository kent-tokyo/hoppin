#!/usr/bin/env python3
"""Reproducible current-build baselines for advanced and temporal lookup.

Generate fixed CSVs, time fresh release CLI processes, and verify EVERY output
row against an independent formula outside the timed interval. No competitor
claim. Each run records binary/input/definition/output hashes and peak RSS.
Example: python3 benchmarks/reliability_lookup.py --binary target/release/hoppin
         --rows 1000000 --keys 100000 --runs 3 --output /tmp/lookup.json
"""
import argparse
import csv
import datetime
import os
import hashlib
import itertools
import json
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile

from compare_builds import timed_run

MODES = ('first', 'last', 'all', 'error', 'count', 'collect', 'priority', 'unique-only', 'temporal')


def sha(path):
    h = hashlib.sha256()
    with Path(path).open('rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def key(i):
    return f'K{i:08d}'


def payload(i, variant):
    return f'{i:08d}.{variant:02d}'


def generate(folder, rows, keys):
    with (folder / 'events.csv').open('w', encoding='utf-8', newline='') as f:
        w = csv.writer(f)
        w.writerow(['event', 'key', 'at'])
        for i in range(rows):
            w.writerow([i, key(i % keys), '2026-03-31 23:59:59.999999999' if i % 2 == 0 else '2026-04-01 00:00:00'])
    with (folder / 'master.csv').open('w', encoding='utf-8', newline='') as f:
        w = csv.writer(f)
        w.writerow(['key', 'payload', 'rank', 'start', 'end'])
        for i in range(keys):
            for j in (0, 1):
                w.writerow([key(i), payload(i, j), 2-j, '2025-01-01' if j == 0 else '2026-04-01', '2026-04-01' if j == 0 else ''])


def definition(mode):
    policy = 'mode="error"\nas-of="at"\nvalid-from="start"\nvalid-to="end"' if mode == 'temporal' else f'mode="{mode}"'
    if mode == 'priority':
        policy += '\npriority="rank"'
    return f'''format=1
name="lookup baseline: {mode}"
[[steps]]
name="events"
type="csv-input"
file="events.csv"
[[steps]]
name="master"
type="csv-input"
file="master.csv"
[[steps]]
name="lookup"
type="lookup"
from="master"
keys=["key"]
values={{payload="picked"}}
{policy}
match-status="status"
match-count="matches"
matched-key="matched_key"
memory="8 MiB"
reference-memory="512 MiB"
[[steps]]
name="out"
type="csv-output"
file="out.csv"
[[hops]]
from="events"
to="lookup"
[[hops]]
from="master"
to="lookup"
[[hops]]
from="lookup"
to="out"
'''


def expected(mode, rows, keys):
    for i in range(rows):
        n = i % keys
        variants = (0, 1) if mode == 'all' else (None,) if mode == 'unique-only' else (i % 2,) if mode == 'temporal' else (1,) if mode in ('last', 'priority') else (0,)
        for j in variants:
            row = {'event': str(i), 'key': key(n), 'at': '2026-03-31 23:59:59.999999999' if i % 2 == 0 else '2026-04-01 00:00:00', 'status': 'matched' if mode == 'temporal' else 'multiple', 'matches': '1' if mode == 'temporal' else '2', 'matched_key': '' if j is None else json.dumps([key(n)], separators=(',', ':'))}
            if mode != 'count':
                row['picked'] = json.dumps([payload(n, 0), payload(n, 1)], separators=(',', ':')) if mode == 'collect' else '' if j is None else payload(n, j)
            yield row


def verify(path, mode, rows, keys):
    count = 0
    with path.open(encoding='utf-8', newline='') as f:
        for observed, want in itertools.zip_longest(csv.DictReader(f), expected(mode, rows, keys)):
            if observed != want:
                raise ValueError(f'{mode}: output row {count+1}: {observed!r} != {want!r}')
            count += 1
    return count


def run(binary, folder, rows, keys, runs):
    started_at = datetime.datetime.now(datetime.timezone.utc).isoformat()
    binary_hash = sha(binary)
    generate(folder, rows, keys)
    results = {}
    # Warm only executable startup. Each measured ETL run is a fresh process;
    # filesystem caches are not flushed, and the first run is retained.
    subprocess.run([str(binary), '--version'], check=True, capture_output=True)
    for mode in MODES:
        file = folder / f'{mode}.toml'
        file.write_text(definition(mode), encoding='utf-8')
        records = []
        for repetition in range(runs):
            output = folder / 'out.csv'
            output.write_text('existing output\n', encoding='utf-8')
            command = [str(binary), 'run', '--json', str(file)]
            if mode == 'error':
                # Fail-fast detection is reported separately; do not label it as
                # throughput for a million successfully processed main rows.
                import time
                start = time.perf_counter()
                p = subprocess.run(command, cwd=folder, capture_output=True, text=True)
                seconds = time.perf_counter()-start
                if p.returncode != 1 or '2 matches' not in p.stdout or output.read_text() != 'existing output\n':
                    raise ValueError(f'error mode did not reject duplicates atomically: {p.stdout} {p.stderr}')
                records.append({'seconds': seconds, 'written': 0, 'rows_per_second': None, 'peak_rss_bytes': None, 'output_sha256': sha(output)})
            else:
                seconds, rss = timed_run(command, folder)
                report = json.loads((folder / 'run.log').read_text())
                written = verify(output, mode, rows, keys)
                if report['rows_written'] != written or report['rows_rejected'] != 0 or report['rows_read'] != rows + keys*2:
                    raise ValueError(f'run report disagrees with verified CSV: {report}')
                records.append({'seconds': seconds, 'written': written, 'rows_per_second': rows/seconds, 'peak_rss_bytes': rss or None, 'output_sha256': sha(output)})
        if len({r['output_sha256'] for r in records}) != 1:
            raise ValueError(f'{mode}: repeated output differs')
        results[mode] = {'definition_sha256': sha(file), 'runs': records, 'median_seconds': statistics.median(r['seconds'] for r in records), 'median_rows_per_second': None if mode == 'error' else rows/statistics.median(r['seconds'] for r in records), 'max_peak_rss_bytes': max((r['peak_rss_bytes'] for r in records if r['peak_rss_bytes'] is not None), default=None)}
        print(f'{mode}: {results[mode]["median_seconds"]:.3f}s, every output row verified', flush=True)
    if sha(binary) != binary_hash:
        raise ValueError('measured binary changed during the run')
    cpu = platform.processor()
    if sys.platform == 'darwin':
        cpu = subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip()
    return {'started_at_utc': started_at, 'completed_at_utc': datetime.datetime.now(datetime.timezone.utc).isoformat(), 'cpu': cpu, 'logical_cpus': os.cpu_count(), 'physical_memory_bytes': os.sysconf('SC_PHYS_PAGES')*os.sysconf('SC_PAGE_SIZE'), 'method': 'release CLI, fresh processes, warm filesystem caches, generation and full output verification excluded from timing; throughput uses main rows with reference indexing included; RSS is process high-water mark, not reference-memory budget', 'platform': platform.platform(), 'machine': platform.machine(), 'python': platform.python_version(), 'binary_sha256': sha(binary), 'binary_version': subprocess.check_output([str(binary), '--version'], text=True).strip(), 'main_rows': rows, 'distinct_reference_keys': keys, 'reference_rows': keys*2, 'input_sha256': {p: sha(folder/p) for p in ('events.csv', 'master.csv')}, 'results': results}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, required=True)
    p.add_argument('--rows', type=int, default=1000000)
    p.add_argument('--keys', type=int, default=100000)
    p.add_argument('--runs', type=int, default=3)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--source-revision', help='caller-supplied source revision for the measured binary')
    a = p.parse_args()
    if min(a.rows, a.keys, a.runs) < 1 or a.keys > a.rows:
        p.error('rows, keys and runs must be positive; keys must not exceed rows')
    if sys.platform not in ('darwin', 'linux'):
        p.error('peak RSS collection currently supports macOS and Linux')
    binary = a.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='hoppin-lookup-baseline-') as directory:
        report = run(binary, Path(directory), a.rows, a.keys, a.runs)
    report['source_revision'] = a.source_revision
    a.output.parent.mkdir(parents=True, exist_ok=True)
    a.output.write_text(json.dumps(report, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')


if __name__ == '__main__':
    main()
