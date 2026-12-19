#!/usr/bin/env python3
"""Create deterministic input and expected states for a Snowflake MERGE comparison.

This only creates local CSV/JSON files. It does not run either product.
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path

FIELDS = ('ID', 'EVENT_TIME', 'AMOUNT', 'REGION')
NULL = r'\N'
INITIAL = [
    ('A', '2026-12-01T09:00:00Z', '10.00', '東京'),
    ('B', '2026-12-01T09:00:00Z', '20.00', '大阪'),
    ('C', '2026-12-01T09:00:00Z', '30.00', '京都'),
]
ON_TIME = [
    ('A', '2026-12-01T12:00:00Z', NULL, '東京'),
    ('B', '2026-12-01T12:00:00Z', '22.00', '大阪'),
    ('D', '2026-12-01T12:00:00Z', '40.00', '名古屋'),
]
LATE = [('C', '2026-12-01T11:59:00Z', '33.00', '京都')]
DUPLICATE = [
    ('E', '2026-12-01T13:00:00Z', '50.00', '福岡'),
    ('A', '2026-12-01T13:00:00Z', '11.00', '東京'),
    ('A', '2026-12-01T13:00:00Z', '12.00', '東京'),
]
NULL_KEY = [
    ('E', '2026-12-01T13:00:00Z', '50.00', '福岡'),
    (NULL, '2026-12-01T13:00:00Z', '60.00', '札幌'),
]
AFTER_ON_TIME = [ON_TIME[0], ON_TIME[1], INITIAL[2], ON_TIME[2]]
FINAL = [ON_TIME[0], ON_TIME[1], LATE[0], ON_TIME[2]]
FILES = {
    'initial.csv': INITIAL,
    'on_time.csv': ON_TIME,
    'late.csv': LATE,
    'duplicate_key.csv': DUPLICATE,
    'null_key.csv': NULL_KEY,
    'expected_after_on_time.csv': AFTER_ON_TIME,
    'expected_final.csv': FINAL,
}


def generate(output):
    output = Path(output)
    # Refuse existing paths, including symlinks, rather than overwrite evidence.
    output.mkdir()
    files = []
    for name, rows in FILES.items():
        path = output / name
        with path.open('x', encoding='utf-8', newline='') as f:
            writer = csv.writer(f, lineterminator='\n')
            writer.writerow(FIELDS)
            writer.writerows(rows)
        files.append({'path': name, 'rows': len(rows),
                      'sha256': hashlib.sha256(path.read_bytes()).hexdigest()})
    manifest = {
        'schema_version': 1,
        'columns': [{'name': 'ID', 'type': 'VARCHAR', 'nullable': False},
                    {'name': 'EVENT_TIME', 'type': 'TIMESTAMP_TZ', 'nullable': False},
                    {'name': 'AMOUNT', 'type': 'NUMBER(12,2)', 'nullable': True},
                    {'name': 'REGION', 'type': 'VARCHAR', 'nullable': True}],
        'csv': {'encoding': 'UTF-8', 'null_marker': NULL, 'header': True},
        'key': ['ID'],
        'checkpoint': 'EVENT_TIME',
        'lookback_seconds': 120,
        'scenarios': [
            {'name': 'on_time', 'input': 'on_time.csv', 'expected': 'expected_after_on_time.csv',
             'expected_checkpoint': '2026-12-01T12:00:00Z', 'outcome': 'commit'},
            {'name': 'late', 'input': 'late.csv', 'expected': 'expected_final.csv',
             'expected_checkpoint': '2026-12-01T12:00:00Z', 'outcome': 'commit'},
            {'name': 'replay', 'input': 'late.csv', 'expected': 'expected_final.csv',
             'expected_checkpoint': '2026-12-01T12:00:00Z', 'outcome': 'commit_no_change'},
            {'name': 'duplicate_key', 'input': 'duplicate_key.csv', 'expected': 'expected_final.csv',
             'expected_checkpoint': '2026-12-01T12:00:00Z', 'outcome': 'reject'},
            {'name': 'null_key', 'input': 'null_key.csv', 'expected': 'expected_final.csv',
             'expected_checkpoint': '2026-12-01T12:00:00Z', 'outcome': 'reject'},
        ],
        'files': files,
        'scope': 'Deterministic reference inputs and expected states; no product has been executed.',
    }
    with (output / 'manifest.json').open('x', encoding='utf-8', newline='\n') as f:
        json.dump(manifest, f, ensure_ascii=False, indent=2)
        f.write('\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path, help='New directory; parent must exist')
    args = parser.parse_args()
    generate(args.output)


if __name__ == '__main__':
    main()
