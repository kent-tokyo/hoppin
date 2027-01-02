#!/usr/bin/env python3
"""Score CSV readers on the CSVStorm benchmark (69 files).

  git clone https://github.com/utndatasystems/csvstorm
  git clone https://github.com/utndatasystems/agentic-parsing   # optional
  python3 benchmarks/csvstorm.py --csvstorm csvstorm \
    --hoppin target/release/hoppin --metrics agentic-parsing

A case passes when the output table equals one of the accepted tables, with
row order ignored. Two scores are printed:

  strict    cells compared as exact text (`001` differs from `1`)
  official  cells normalized as the paper does; needs --metrics, and the
            packages multiset, joblib, chardet, numpy, price-parser and
            python-dateutil

`--tool clevercsv` scores CleverCSV (pip install clevercsv) instead.
"""
import argparse
import collections
import csv
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

csv.field_size_limit(1 << 27)


def read_rows(path):
    with open(path, encoding='utf-8-sig', newline='') as f:
        return list(csv.reader(f))


def hoppin_convert(args, source, out):
    r = subprocess.run([args.hoppin, 'convert', *args.hoppin_args, str(source), str(out)],
                       capture_output=True, text=True, timeout=600)
    # 2: some rows were rejected; the output is still written.
    return None if r.returncode in (0, 2) else r.stderr.strip()


def clevercsv_convert(args, source, out):
    import clevercsv
    try:
        with open(source, newline='') as f:
            dialect = clevercsv.Sniffer().sniff(f.read())
            f.seek(0)
            rows = list(clevercsv.reader(f, dialect))
        with open(out, 'w', newline='') as f:
            clevercsv.write.writer(f).writerows(rows)
    except Exception as e:  # a failed file is a result, not a crash
        return str(e)
    return None


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('--csvstorm', required=True, type=Path, help='clone of utndatasystems/csvstorm')
    p.add_argument('--tool', choices=['hoppin', 'clevercsv'], default='hoppin')
    p.add_argument('--hoppin', default='hoppin')
    p.add_argument('--hoppin-args', type=shlex.split, default=[],
                   help='options for hoppin convert, quoted as in a shell: '
                        '\'--structure auto --header-join " "\'')
    p.add_argument('--metrics', type=Path, help='clone of utndatasystems/agentic-parsing')
    p.add_argument('--output', type=Path, help='write per-case results as JSON')
    args = p.parse_args()

    official = None
    if args.metrics:
        sys.path.append(str(args.metrics.resolve()))
        from pollution.metrics import compare_ground_truths as official

    convert = hoppin_convert if args.tool == 'hoppin' else clevercsv_convert
    cases = sorted((args.csvstorm / 'csv').glob('*.csv'))
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        for source in cases:
            name = source.name
            if name == 'source.csv' and not (args.csvstorm / 'ground_truth' / name).exists():
                continue
            gt = args.csvstorm / 'ground_truth' / name
            manifest = json.loads((gt / 'manifest.json').read_text())
            out = Path(tmp) / (name + '.out')
            error = convert(args, source, out)
            result = {'case': name, 'strict': False, 'official': None if official is None else False,
                      'error': error}
            if error is None and out.exists():
                got = collections.Counter(map(tuple, read_rows(out)))
                for alt in manifest['alternatives']:
                    path = gt / manifest['tables'][alt['tables'][0]]['path']
                    if got == collections.Counter(map(tuple, read_rows(path))):
                        result['strict'] = True
                if official:
                    result['official'] = bool(official(str(gt / 'manifest.json'), str(out),
                                                       row_order_invariant=True)[0])
            results.append(result)

    total = len(results)
    for key in ('strict', 'official'):
        if key == 'official' and official is None:
            continue
        passed = sum(bool(r[key]) for r in results)
        print(f'{key:<9} {passed}/{total} = {100 * passed / total:.1f}%')
    for r in results:
        if not (r['official'] if official else r['strict']):
            print('  fail', r['case'], f"({r['error'][:100]})" if r['error'] else '')
    if args.output:
        args.output.write_text(json.dumps(results, ensure_ascii=False, indent=1) + '\n')


if __name__ == '__main__':
    main()
