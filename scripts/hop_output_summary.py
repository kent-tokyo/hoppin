#!/usr/bin/env python3
"""Report output comparison coverage without counting unrun tests as passes."""
import argparse
from collections import Counter
import json
import os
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


def file_coverage(report, analysis, transforms):
    """Count distinct importable pipelines with at least one executed test.

    The coverage is limited to this test cohort: one matching case does not
    establish that every output of a pipeline is equivalent.
    """
    corpus = Path(analysis['project']['root']).resolve(strict=True)
    transforms = Path(transforms).resolve(strict=True)
    if not transforms.is_relative_to(corpus):
        raise ValueError('transforms project is outside the analyzed corpus')
    ready = {item['path'] for item in analysis['files']
             if item['status'] in ('ready', 'ready_with_warnings')}
    analyzed = {item['path'] for item in analysis['files']}
    mapped = {}
    unmapped = []
    for case in report['results']:
        path = case['path']
        try:
            test = (transforms / path).resolve(strict=True)
            if not test.is_relative_to(transforms):
                raise ValueError('test path is outside the transforms project')
            metadata = json.loads(test.read_text())
            pipeline = metadata['pipeline_filename']
            if not isinstance(pipeline, str) or not pipeline or '${' in pipeline or '://' in pipeline:
                raise ValueError('pipeline path is not a fixed local path')
            target = (transforms / pipeline).resolve(strict=True)
            if not target.is_relative_to(transforms):
                raise ValueError('pipeline path is outside the transforms project')
            relative = target.relative_to(corpus).as_posix()
            if relative not in analyzed:
                raise ValueError('pipeline is absent from the analysis')
        except (OSError, ValueError, KeyError, TypeError) as error:
            unmapped.append({'path': path, 'reason': str(error)})
            continue
        mapped.setdefault(relative, []).append(case['status'])
    executed = {path for path, statuses in mapped.items()
                if path in ready and any(status in ('matched', 'failed') for status in statuses)}
    matched = {path for path, statuses in mapped.items()
               if path in ready and 'matched' in statuses}
    return {'importable': len(ready), 'tested': len(executed), 'matched': len(matched),
            'tested_paths': sorted(executed), 'matched_paths': sorted(matched),
            'unmapped': unmapped}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--results', type=Path, required=True)
    parser.add_argument('--inventory', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--analysis', type=Path, default=os.environ.get('HOPPIN_HOP_ANALYSIS'))
    parser.add_argument('--transforms', type=Path, default=os.environ.get('HOPPIN_HOP_TRANSFORMS'))
    parser.add_argument('--file-coverage-json', type=Path)
    args = parser.parse_args()
    report = json.loads(args.results.read_text())
    summary = summarize(report, json.loads(args.inventory.read_text()))
    if bool(args.analysis) != bool(args.transforms):
        parser.error('--analysis and --transforms must be specified together')
    def pct(value):
        return 'n/a' if value is None else f'{value:.1%}'
    lines = ['# Fixed Hop output comparison', '',
             f"Matched: {summary['matched']} / {summary['total']} ({pct(summary['matched_all_rate'])})",
             f"Matched among executed: {summary['matched']} / {summary['matched'] + summary['failed']} ({pct(summary['matched_executed_rate'])})",
             f"Executed: {summary['matched'] + summary['failed']} / {summary['total']} ({pct(summary['executed_all_rate'])})",
             f"Failed: {summary['failed']}; not run: {summary['not_run']}",
             '', 'Importability does not prove output correctness.']
    if args.analysis:
        analysis = json.loads(args.analysis.read_text())
        files = file_coverage(report, analysis, args.transforms)
        denominator = files['importable']
        lines.extend(['', '## Importable files with output tests', '',
                      f"At least one executed test: {files['tested']} / {denominator} ({pct(files['tested'] / denominator if denominator else None)})",
                      f"At least one matched test: {files['matched']} / {denominator} ({pct(files['matched'] / denominator if denominator else None)})",
                      f"Test cases that could not be mapped to an analyzed pipeline: {len(files['unmapped'])}",
                      '', 'Counts are lower bounds for this fixed cohort, not proof that every output matches.'])
        for case in files['unmapped']:
            lines.append(f"- {case['path']}: {case['reason']}")
        output_json = args.file_coverage_json or args.output.with_name('fixed-output-file-coverage.json')
        output_json.write_text(json.dumps(files, ensure_ascii=False, indent=2) + '\n')
    elif args.file_coverage_json:
        parser.error('--file-coverage-json requires --analysis and --transforms')
    args.output.write_text('\n'.join(lines) + '\n')


if __name__ == '__main__':
    main()
