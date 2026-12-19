#!/usr/bin/env python3
"""Generate reproducible Hop analysis artifacts from a pinned corpus checkout."""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--hoppin', required=True, help='Path to the Hoppin executable')
    parser.add_argument('--corpus', required=True, type=pathlib.Path)
    parser.add_argument('--output', required=True, type=pathlib.Path)
    parser.add_argument('--baseline', type=pathlib.Path, help='Previous report.json or path-to-status JSON')
    parser.add_argument('--hoppin-revision', help='Source revision used to build the executable')
    parser.add_argument('--corpus-revision', help='Revision from which the corpus was obtained')
    args = parser.parse_args()
    root = args.corpus.resolve(strict=True)
    if not root.is_dir():
        parser.error('corpus must be a directory')
    paths = sorted(p for p in root.rglob('*') if p.is_file() and p.suffix.lower() in ('.hpl', '.hwf'))
    manifest = []
    for p in paths:
        manifest.append({'path': p.relative_to(root).as_posix(), 'sha256': hashlib.sha256(p.read_bytes()).hexdigest()})
    version = subprocess.run([args.hoppin, '--version'], check=True, capture_output=True, text=True).stdout.strip()
    result = subprocess.run([args.hoppin, 'hop', 'analyze', '--json', str(root)], check=True, capture_output=True, text=True)
    report = json.loads(result.stdout)
    count = len(report['files']) + len(report['unreadable'])
    if count != len(manifest):
        raise SystemExit(f'corpus file count {len(manifest)} differs from analyzed count {count}; inspect exclusions')
    expected = {entry['path'] for entry in manifest}
    actual = {entry['path'] for entry in report['files'] + report['unreadable']}
    if expected != actual or len(actual) != count:
        raise SystemExit('analyzed paths do not match the corpus manifest; inspect exclusions and duplicates')
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n')
    executable = pathlib.Path(shutil.which(args.hoppin) or args.hoppin).resolve(strict=True)
    binary_hash = hashlib.sha256()
    with executable.open('rb') as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            binary_hash.update(chunk)
    provenance = {'version': version, 'executable_sha256': binary_hash.hexdigest(),
                  'hoppin_revision': args.hoppin_revision, 'corpus_revision': args.corpus_revision,
                  'files': manifest}
    (args.output / 'manifest.json').write_text(json.dumps(provenance, ensure_ascii=False, indent=2) + '\n')
    coverage = report['coverage']
    summary = [f'# Hop migration coverage — {version}', '', f"Parsed: {coverage['parsed']} / {coverage['total']}", f"Importable: {coverage['ready']} / {coverage['total']}", f"Warning-free: {coverage['ready_without_warnings']} / {coverage['total']}", '', 'Importability does not establish matching execution results.']
    if args.baseline:
        baseline = json.loads(args.baseline.read_text())
        def statuses(data):
            if 'files' in data:
                result = {str(f['path']): f['status'] for f in data['files']}
                result.update({str(f['path']): 'unreadable' for f in data.get('unreadable', [])})
                return result
            return data
        old = statuses(baseline)
        new = statuses(report)
        transitions = [{'path': path, 'before': old.get(path, 'not_in_corpus'),
                        'after': new.get(path, 'not_in_corpus')}
                       for path in sorted(old.keys() | new.keys()) if old.get(path) != new.get(path)]
        (args.output / 'transitions.json').write_text(json.dumps(transitions, ensure_ascii=False, indent=2) + '\n')
        summary.extend(['', f'Status changes: {len(transitions)}',
                        'See transitions.json for changes and paths missing from either corpus.'])
    (args.output / 'report.md').write_text('\n'.join(summary) + '\n')


if __name__ == '__main__':
    main()
