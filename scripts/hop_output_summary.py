#!/usr/bin/env python3
"""Report output comparison coverage without counting unrun tests as passes."""
import argparse
from collections import Counter
import json
from pathlib import Path


def summarize(report, inventory):
    cases = report['results']
    expected = {case['path'] for case in inventory['cases'] if case.get('pipeline_imported')}
    actual = [case['path'] for case in cases]
    if len(actual) != len(set(actual)) or set(actual) != expected:
        raise ValueError('result paths do not match the fixed cohort')
    counts = Counter(case['status'] for case in cases)
    if set(counts) - {'matched', 'failed', 'not_run'}:
        raise ValueError('unknown result status')
    total = len(cases)
    matched = counts['matched']
    executed = matched + counts['failed']
    return {'total': total, 'matched': matched, 'failed': counts['failed'],
            'not_run': counts['not_run'],
            'matched_all_rate': matched / total if total else None,
            'matched_executed_rate': matched / executed if executed else None,
            'executed_all_rate': executed / total if total else None}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--results', type=Path, required=True)
    parser.add_argument('--inventory', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    summary = summarize(json.loads(args.results.read_text()), json.loads(args.inventory.read_text()))
    def pct(value):
        return 'n/a' if value is None else f'{value:.1%}'
    lines = ['# Fixed Hop output comparison', '',
             f"Matched: {summary['matched']} / {summary['total']} ({pct(summary['matched_all_rate'])})",
             f"Matched among executed: {summary['matched']} / {summary['matched'] + summary['failed']} ({pct(summary['matched_executed_rate'])})",
             f"Executed: {summary['matched'] + summary['failed']} / {summary['total']} ({pct(summary['executed_all_rate'])})",
             f"Failed: {summary['failed']}; not run: {summary['not_run']}",
             '', 'Importability does not prove output correctness.']
    args.output.write_text('\n'.join(lines) + '\n')


if __name__ == '__main__':
    main()
