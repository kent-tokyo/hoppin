#!/usr/bin/env python3
"""Time CSV → JSON Lines and SQLite → JSON Lines in Faucet and in Hoppin.

Both write one JSON object per row with the same columns; the parsed rows are
compared after every run, in order. Runs alternate, each in a fresh process.

  python3 benchmarks/compare_faucet.py --faucet /path/to/faucet \
    --hoppin target/release/hoppin \
    --generator target/release/examples/gen_sales \
    --rows 1000000 --runs 5 --output /tmp/faucet.json
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_builds import sha256, timed_run, write_database  # noqa: E402

TASKS = {
    'csv': ('CSV → JSON Lines',
            'type = "csv-input"\nfile = "sales.csv"\nheader = true\nencoding = "utf-8"',
            'type: csv\n    config:\n      path: sales.csv'),
    'sqlite': ('SQLite → JSON Lines',
               'type = "db-input"\nurl = "sqlite:sales.db"\nquery = "SELECT * FROM sales"',
               'type: sqlite\n    config:\n      database_url: "sqlite:sales.db"\n      query: SELECT * FROM sales'),
}


def fingerprint(path):
    digest, rows = hashlib.sha256(), 0
    with path.open(encoding='utf-8') as stream:
        for rows, line in enumerate(stream, 1):
            digest.update(json.dumps(json.loads(line), sort_keys=True, ensure_ascii=False).encode() + b'\n')
    return digest.hexdigest(), rows


def execute(args, root):
    subprocess.run([str(Path(args.generator).resolve()), str(args.rows), 'utf-8', str(root / 'sales.csv')],
                   check=True, capture_output=True)
    write_database(root / 'sales.csv', root / 'sales.db')
    programs = {'faucet': str(Path(args.faucet).resolve()), 'hoppin': str(Path(args.hoppin).resolve())}
    os.environ['FAUCET_LOG'] = 'error'
    results = []
    for key, (label, hoppin_input, faucet_source) in TASKS.items():
        (root / f'{key}.toml').write_text(
            f'format = 1\nname = "{key}"\n[[steps]]\nname = "in"\n{hoppin_input}\n'
            f'[[steps]]\nname = "out"\ntype = "json-output"\nfile = "{key}.hoppin.jsonl"\n', encoding='utf-8')
        (root / f'{key}.yaml').write_text(
            f'version: 1\nname: {key}\npipeline:\n  source:\n    {faucet_source}\n'
            f'  sink:\n    type: jsonl\n    config:\n      path: {key}.faucet.jsonl\n', encoding='utf-8')
        commands = {'faucet': [programs['faucet'], 'run', f'{key}.yaml'], 'hoppin': [programs['hoppin'], 'run', f'{key}.toml']}
        samples = {name: [] for name in programs}
        expected = None
        for turn in range(args.warmup + args.runs):
            for name in programs if turn % 2 == 0 else reversed(programs):
                output = root / f'{key}.{name}.jsonl'
                output.unlink(missing_ok=True)
                seconds, rss = timed_run(commands[name], root)
                found = fingerprint(output)
                expected = expected or found
                if found != expected or found[1] != args.rows:
                    raise ValueError(f'{label}: the rows of {name} differ ({found[1]} rows)')
                if turn >= args.warmup:
                    samples[name].append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
        results.append({'task': key, 'label': label, 'rows': args.rows, 'rows_sha256': expected[0], 'engines': {
            name: {'median_seconds': statistics.median(s['seconds'] for s in taken),
                   'median_peak_rss_bytes': statistics.median(s['peak_rss_bytes'] for s in taken),
                   'samples': taken} for name, taken in samples.items()}})
    return {'platform': platform.platform(), 'cpus': os.cpu_count(), 'runs': args.runs, 'warmup': args.warmup,
            'programs': {name: {'version': subprocess.run([path, '--version'], capture_output=True, text=True,
                                                          check=True).stdout.strip(),
                                'binary_sha256': sha256(Path(path))} for name, path in programs.items()},
            'results': results}


def markdown(report):
    lines = ['| Task | Rows | Faucet | Hoppin | Faucet / Hoppin | Faucet memory | Hoppin memory |',
             '|---|---:|---:|---:|---:|---:|---:|']
    for r in report['results']:
        faucet, hoppin = r['engines']['faucet'], r['engines']['hoppin']
        lines.append(f'| {r["label"]} | {r["rows"]:,} | {faucet["median_seconds"]:.2f} s | {hoppin["median_seconds"]:.2f} s '
                     f'| {faucet["median_seconds"] / hoppin["median_seconds"]:.1f}× '
                     f'| {faucet["median_peak_rss_bytes"] / 1048576:.0f} MiB | {hoppin["median_peak_rss_bytes"] / 1048576:.0f} MiB |')
    return '\n'.join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ('faucet', 'hoppin', 'generator'):
        parser.add_argument(f'--{name}', required=True)
    parser.add_argument('--rows', type=int, default=1_000_000)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    with tempfile.TemporaryDirectory(prefix='hoppin-faucet-', dir=args.work_dir) as temp:
        report = execute(args, Path(temp))
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')
    print(markdown(report))


if __name__ == '__main__':
    main()
