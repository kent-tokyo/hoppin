#!/usr/bin/env python3
"""Measure a typed CSV round trip and verify every output byte.

The generated integers include values above 2**53; Japanese text and negative
amounts are retained. Each timed run is a fresh Hoppin process. Scratch data
is removed automatically. macOS and Linux provide per-process peak RSS.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

PIPELINE = '''format = 1
name = "typed CSV round trip"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
[[steps]]
name = "cast"
type = "cast"
columns = { id = "integer", amount = "integer" }
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
'''
BASE_ID = 9007199254740993
REGIONS = ('東京', '大阪', '京都', '名古屋')


def digest_file(path):
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def generate(path, rows):
    if rows < 1 or BASE_ID + rows - 1 > 2**63 - 1:
        raise ValueError('row count must fit positive signed 64-bit IDs')
    digest = hashlib.sha256()
    with path.open('xb') as output:
        header = b'id,region,amount\n'
        output.write(header)
        digest.update(header)
        for start in range(0, rows, 10000):
            block = ''.join(f'{BASE_ID + i},{REGIONS[i % len(REGIONS)]},{i % 2001 - 1000}\n'
                            for i in range(start, min(start + 10000, rows))).encode('utf-8')
            output.write(block)
            digest.update(block)
    return digest.hexdigest()


def timed_run(binary, pipeline, log):
    started = time.perf_counter()
    with log.open('wb') as stream:
        process = subprocess.Popen([str(binary), 'run', str(pipeline)], stdout=stream, stderr=subprocess.STDOUT)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
    elapsed = time.perf_counter() - started
    if process.returncode:
        raise RuntimeError(f'Hoppin exited {process.returncode}: {log.read_text(errors="replace")[-3000:]}')
    rss_bytes = usage.ru_maxrss if sys.platform == 'darwin' else usage.ru_maxrss * 1024
    return elapsed, rss_bytes


def execute(binary, rows, runs, warmup, revision, work_dir):
    if sys.platform != 'darwin' and not sys.platform.startswith('linux'):
        raise ValueError('per-process RSS requires macOS or Linux')
    if runs < 1 or warmup < 0 or rows < 1 or BASE_ID + rows - 1 > 2**63 - 1:
        raise ValueError('invalid rows, runs, or warmup')
    binary = Path(binary).resolve(strict=True)
    work_dir = Path(work_dir).resolve(strict=True)
    # Two CSVs plus headroom; the input format uses less than 40 bytes per row.
    if shutil.disk_usage(work_dir).free < rows * 100 + 16 * 1024 * 1024:
        raise ValueError('not enough free space for temporary input and output')
    version = subprocess.run([str(binary), '--version'], capture_output=True, text=True, check=True).stdout.strip()
    with tempfile.TemporaryDirectory(prefix='hoppin-csv-10m-', dir=work_dir) as temp:
        root = Path(temp)
        source = root / 'input.csv'
        expected = generate(source, rows)
        pipeline = root / 'pipeline.toml'
        pipeline.write_text(PIPELINE, encoding='utf-8')
        target = root / 'output.csv'
        samples = []
        for i in range(warmup + runs):
            target.unlink(missing_ok=True)
            seconds, rss = timed_run(binary, pipeline, root / 'run.log')
            actual = digest_file(target)
            if target.stat().st_size != source.stat().st_size or actual != expected:
                raise ValueError(f'output bytes differ from input on run {i + 1}')
            samples.append({'warmup': i < warmup, 'seconds': seconds,
                            'peak_rss_bytes': rss, 'output_sha256': actual})
        measured = [sample for sample in samples if not sample['warmup']]
        return {'version': version, 'revision': revision, 'binary_sha256': digest_file(binary),
                'platform': platform.platform(), 'machine': platform.machine(),
                'rows': rows, 'input_bytes': source.stat().st_size, 'input_sha256': expected,
                'warmup': warmup, 'runs': runs, 'samples': samples,
                'median_seconds': statistics.median(s['seconds'] for s in measured),
                'median_peak_rss_bytes': statistics.median(s['peak_rss_bytes'] for s in measured),
                'scope': 'End-to-end CSV read, two integer casts and CSV write; bytewise hash verified on every run.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--work-dir', type=Path, default=Path(tempfile.gettempdir()))
    parser.add_argument('--rows', type=int, default=10_000_000)
    parser.add_argument('--runs', type=int, default=3)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--revision', help='Source revision used to build binary; supplied by operator')
    args = parser.parse_args()
    # Refuse before doing expensive work if output already exists.
    with args.output.open('x', encoding='utf-8') as output:
        try:
            result = execute(args.binary, args.rows, args.runs, args.warmup, args.revision, args.work_dir)
            json.dump(result, output, indent=2, ensure_ascii=False)
            output.write('\n')
        except Exception:
            output.close()
            args.output.unlink(missing_ok=True)
            raise


if __name__ == '__main__':
    main()
