#!/usr/bin/env python3
"""Evaluate measured Hoppin and Talend workflows without running either job.

Input is JSON containing matching `hoppin` and `talend` arrays of five
workflows. Each has `name`, `metric`, a nonempty `samples` array, `correct`
and `credits`. Correctness must reflect independent result validation.
"""
import argparse
import json
import math
import statistics

WORKFLOWS = {'csv_bulk', 'excel_period_replace', 'incremental_merge', 'join_aggregate', 'schema_recovery'}
METRICS = {'csv_bulk': 'seconds', 'excel_period_replace': 'seconds',
           'incremental_merge': 'seconds', 'join_aggregate': 'credits',
           'schema_recovery': 'seconds'}


def evaluate(data):
    groups = {}
    for product in ('hoppin', 'talend'):
        rows = data[product]
        groups[product] = {r['name']: r for r in rows}
        if len(rows) != len(groups[product]) or set(groups[product]) != WORKFLOWS:
            raise ValueError(f'{product} must contain the five distinct workflows')
    results = []
    for name in sorted(WORKFLOWS):
        h, t = groups['hoppin'][name], groups['talend'][name]
        if h['metric'] != METRICS[name] or t['metric'] != METRICS[name]:
            raise ValueError(f'{name}: both products must use {METRICS[name]}')
        minimum = 3 if name in {'excel_period_replace', 'incremental_merge', 'schema_recovery'} else 10
        for row in (h, t):
            if row.get('correct') is not True:
                raise ValueError(f'{name}: correctness is not confirmed')
            if len(row['samples']) < minimum or any(not isinstance(x, (float, int)) or isinstance(x, bool) or not math.isfinite(x) or x <= 0 for x in row['samples']):
                raise ValueError(f'{name}: provide at least {minimum} positive finite measurements')
            if not isinstance(row['credits'], (float, int)) or isinstance(row['credits'], bool) or not math.isfinite(row['credits']) or row['credits'] < 0:
                raise ValueError(f'{name}: credits must be nonnegative and finite')
        hm, tm = statistics.median(h['samples']), statistics.median(t['samples'])
        results.append({'name': name, 'metric': h['metric'], 'hoppin_median': hm,
                        'talend_median': tm, 'ratio': hm / tm,
                        'win': hm <= tm * 0.85, 'within_limit': hm <= tm * 1.10})
    hcredit = sum(r['credits'] for r in groups['hoppin'].values())
    tcredit = sum(r['credits'] for r in groups['talend'].values())
    return {'workflows': results, 'wins': sum(r['win'] for r in results),
            'hoppin_credits': hcredit, 'talend_credits': tcredit,
            'provisional_pass': sum(r['win'] for r in results) >= 3 and all(r['within_limit'] for r in results) and hcredit <= tcredit,
            'note': 'One measurement set only. Confirm settings, correctness evidence and independent repeat before claiming success.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', help='JSON containing measured results')
    parser.add_argument('--output', required=True)
    args = parser.parse_args()
    with open(args.input, encoding='utf-8') as f:
        result = evaluate(json.load(f))
    with open(args.output, 'w', encoding='utf-8') as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
        f.write('\n')


if __name__ == '__main__':
    main()
