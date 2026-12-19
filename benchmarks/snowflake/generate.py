#!/usr/bin/env python3
"""Generate deterministic UTF-8 CSV data for Snowflake load measurements."""
import argparse
import csv
import random
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--rows', type=int, required=True)
    parser.add_argument('--seed', type=int, default=20261219)
    parser.add_argument('--period', default='202612')
    args = parser.parse_args()
    if (args.rows < 0 or len(args.period) != 6 or not args.period.isascii()
            or not args.period.isdigit() or args.period[:4] == '0000'
            or not 1 <= int(args.period[4:]) <= 12):
        parser.error('rows must be nonnegative and period must be a valid YYYYMM')
    random_source = random.Random(args.seed)
    total_cents = 0
    with args.output.open('x', encoding='utf-8', newline='') as output:
        writer = csv.writer(output, lineterminator='\n')
        writer.writerow(['PERIOD', 'DESCRIPTION', 'AMOUNT'])
        for row in range(args.rows):
            amount = random_source.randrange(-100_000, 100_001)
            total_cents += amount
            sign = '-' if amount < 0 else ''
            value = abs(amount)
            writer.writerow([args.period, f'商品 {row:09d} {random_source.getrandbits(64):016x}',
                             f'{sign}{value // 100}.{value % 100:02d}'])
    print(f'rows={args.rows} total_cents={total_cents} seed={args.seed}')


if __name__ == '__main__':
    main()
