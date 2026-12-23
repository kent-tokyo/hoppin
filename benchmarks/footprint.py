#!/usr/bin/env python3
"""Measure what Hoppin needs: start-up, the idle server, and one large CSV file.

  python3 benchmarks/footprint.py --hoppin target/release/hoppin \
    --generator target/release/examples/gen_sales \
    --rows 152000000 --runs 3 --output /tmp/footprint.json

The large file is CP932 and is converted to UTF-8; the result must be
byte-identical to the same rows written as UTF-8. 152,000,000 rows are 10 GB
and need about 35 GB of free disk space in --work-dir. Linux only.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_builds import sha256, timed_run  # noqa: E402


def median(samples, key):
    return statistics.median(s[key] for s in samples)


def server(hoppin, root, idle_seconds):
    """Seconds until the server answers, and its memory after idling."""
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        port = probe.getsockname()[1]
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    start = time.perf_counter()
    process = subprocess.Popen([hoppin, 'serve', '--port', str(port), '--folder', str(root), '--no-keychain'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        while True:
            try:
                with opener.open(f'http://127.0.0.1:{port}/', timeout=5) as page:
                    page.read()
                break
            except OSError:
                if process.poll() is not None or time.perf_counter() - start > 30:
                    raise RuntimeError('hoppin serve did not answer') from None
                time.sleep(0.002)
        seconds = time.perf_counter() - start
        time.sleep(idle_seconds)
        status = Path(f'/proc/{process.pid}/status').read_text()
        rss = next(int(line.split()[1]) * 1024 for line in status.splitlines() if line.startswith('VmRSS'))
        return {'seconds': round(seconds, 4), 'idle_rss_bytes': rss}
    finally:
        process.terminate()
        process.wait()


def execute(args, root):
    hoppin, generator = (str(Path(p).resolve()) for p in (args.hoppin, args.generator))
    startup = []
    for _ in range(args.startup_runs + 1):
        start = time.perf_counter()
        subprocess.run([hoppin, '--version'], check=True, capture_output=True)
        startup.append({'seconds': round(time.perf_counter() - start, 5)})
    servers = [server(hoppin, root, args.idle_seconds) for _ in range(args.server_runs + 1)]
    report = {'platform': platform.platform(), 'cpus': os.cpu_count(),
              'hoppin': subprocess.run([hoppin, '--version'], capture_output=True, text=True, check=True).stdout.strip(),
              'hoppin_binary_sha256': sha256(Path(hoppin)),
              'startup': {'median_seconds': median(startup[1:], 'seconds'), 'samples': startup[1:]},
              'server': {'median_seconds': median(servers[1:], 'seconds'), 'idle_seconds': args.idle_seconds,
                         'median_idle_rss_bytes': median(servers[1:], 'idle_rss_bytes'), 'samples': servers[1:]}}
    source, expected, output = root / 'large.cp932.csv', root / 'expected.csv', root / 'output.csv'
    subprocess.run([generator, str(args.rows), 'utf-8', str(expected)], check=True, capture_output=True)
    digest = sha256(expected)
    expected.unlink()
    subprocess.run([generator, str(args.rows), 'cp932', str(source)], check=True, capture_output=True)
    samples = []
    for _ in range(args.runs):
        output.unlink(missing_ok=True)
        seconds, rss = timed_run([hoppin, 'convert', str(source), str(output)], root)
        if sha256(output) != digest:
            raise ValueError('the converted file differs from the expected one')
        samples.append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
        print(samples[-1], file=sys.stderr)
    report['large_file'] = {'rows': args.rows, 'input_bytes': source.stat().st_size, 'output_bytes': output.stat().st_size,
                            'output_sha256': digest, 'median_seconds': median(samples, 'seconds'),
                            'max_peak_rss_bytes': max(s['peak_rss_bytes'] for s in samples), 'samples': samples}
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--hoppin', required=True)
    parser.add_argument('--generator', required=True, help='the built gen_sales example')
    parser.add_argument('--rows', type=int, default=152_000_000)
    parser.add_argument('--runs', type=int, default=3, help='conversions of the large file')
    parser.add_argument('--startup-runs', type=int, default=20)
    parser.add_argument('--server-runs', type=int, default=5)
    parser.add_argument('--idle-seconds', type=float, default=5)
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    with tempfile.TemporaryDirectory(prefix='hoppin-footprint-', dir=args.work_dir) as temp:
        report = execute(args, Path(temp))
    args.output.write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    large = report['large_file']
    print(f'start-up {report["startup"]["median_seconds"] * 1000:.1f} ms; '
          f'server ready in {report["server"]["median_seconds"] * 1000:.0f} ms, '
          f'idle at {report["server"]["median_idle_rss_bytes"] / 1048576:.0f} MiB; '
          f'{large["input_bytes"] / 1e9:.1f} GB in {large["median_seconds"]:.1f} s, '
          f'peak {large["max_peak_rss_bytes"] / 1048576:.0f} MiB')


if __name__ == '__main__':
    main()
