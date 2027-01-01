#!/usr/bin/env python3
"""Score `hoppin convert --structure auto` on 100 generated Japanese reports.

  python3 benchmarks/ja_reports.py --hoppin target/release/hoppin

Each file is built from a known table and one combination of the layouts
business reports have: title lines, a grouped or repeated header, notes,
a total row, CP932, other delimiters, columns lined up with spaces, gzip.
The same seed gives the same files. A file passes when the output equals the
table. Total rows are data for Hoppin, so they are part of the table.
"""
import argparse
import csv
import gzip
import io
import random
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path

COLUMNS = ['商品コード', '商品名', '数量', '金額', '担当']
NAMES = ['りんご', '青森 ふじ', 'みかん(特大)', '緑茶 500ml', 'ノート, A4', 'ボールペン 黒', '米 5kg']
PEOPLE = ['佐藤', '鈴木', '高橋', '田中 一郎', '伊藤']
TITLES = ['株式会社サンプル', '2026年12月 売上実績', '出力日: 2027/01/01', '東京支店']
NOTES = ['※金額は税抜です', '以上', '※返品分を含みます']
KINDS = ['plain', 'title', 'group', 'repeat', 'notes', 'total', 'title+notes',
         'title+repeat+total', 'group+notes', 'all']
FORMS = ['utf-8', 'utf-8-sig', 'cp932', 'semicolon', 'tab', 'cp932+tab', 'gzip',
         'crlf', 'aligned', 'cp932+aligned']


def width(s):
    return sum(2 if unicodedata.east_asian_width(c) in 'WF' else 1 for c in s)


def case(seed, kind, form):
    r = random.Random(seed)
    aligned = 'aligned' in form
    rows = [[f'{i:05}', r.choice(NAMES), str(r.randint(1, 99)),
             str(r.randint(100, 99999)), r.choice(PEOPLE)] for i in range(1, r.randint(12, 60))]
    want = [COLUMNS] + rows
    parts = kind.split('+') if kind != 'all' else ['title', 'group', 'repeat', 'notes', 'total']
    lines = []  # lists of cells, or a whole line as str
    if 'title' in parts:
        lines += r.sample(TITLES, r.randint(1, 3))
    header = [COLUMNS]
    if 'group' in parts:
        header = [['商品', '', '実績', '', '担当者'], COLUMNS]
        want[0] = ['商品_商品コード', '商品_商品名', '実績_数量', '実績_金額', '担当者_担当']
    lines += header
    for i, row in enumerate(rows):
        if 'repeat' in parts and i and i % 10 == 0:
            lines += header
        lines.append(row)
    if 'total' in parts:
        total = ['合計', '', str(sum(int(x[2]) for x in rows)),
                 str(sum(int(x[3]) for x in rows)), '']
        lines.append(total)
        want.append(total)
    if 'notes' in parts:
        lines += r.sample(NOTES, r.randint(1, 2))

    if aligned:
        cells = [x for x in lines if isinstance(x, list)]
        widths = [max(width(x[c]) for x in cells) + 2 for c in range(len(COLUMNS))]
        text = '\n'.join(
            x if isinstance(x, str)
            else ''.join(v + ' ' * (widths[c] - width(v)) for c, v in enumerate(x))
            for x in lines) + '\n'
    else:
        delimiter = ';' if form == 'semicolon' else '\t' if 'tab' in form else ','
        buf = io.StringIO()
        w = csv.writer(buf, delimiter=delimiter, lineterminator='\r\n' if form == 'crlf' else '\n')
        for x in lines:
            if isinstance(x, str):
                w.writerow([x] + [''] * (len(COLUMNS) - 1) if r.random() < 0.5 else [x])
            else:
                w.writerow(x)
        text = buf.getvalue()
    encoding = 'cp932' if 'cp932' in form else 'utf-8-sig' if form == 'utf-8-sig' else 'utf-8'
    data = text.encode(encoding)
    return (gzip.compress(data, mtime=0) if form == 'gzip' else data), want


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('--hoppin', default='hoppin')
    p.add_argument('--keep', type=Path, help='write the files here')
    args = p.parse_args()
    failed = []
    with tempfile.TemporaryDirectory() as tmp:
        root = args.keep or Path(tmp)
        root.mkdir(parents=True, exist_ok=True)
        for k, kind in enumerate(KINDS):
            for f, form in enumerate(FORMS):
                data, want = case(k * 100 + f, kind, form)
                name = f'{kind}__{form}'
                source = root / f'{name}.csv'
                source.write_bytes(data)
                out = Path(tmp) / 'out.csv'
                out.unlink(missing_ok=True)
                done = subprocess.run(
                    [args.hoppin, 'convert', '--structure', 'auto', str(source), str(out)],
                    capture_output=True, text=True, timeout=60)
                got = None
                if done.returncode == 0:
                    with open(out, encoding='utf-8', newline='') as h:
                        got = list(csv.reader(h))
                if got != want:
                    failed.append((name, done.stderr.strip()[-100:]))
    total = len(KINDS) * len(FORMS)
    print(f'{total - len(failed)}/{total} = {100 * (total - len(failed)) / total:.1f}%')
    for name, error in failed:
        print('  fail', name, error)
    return 0


if __name__ == '__main__':
    sys.exit(main())
