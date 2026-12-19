#!/usr/bin/env python3
"""Freeze importable Hop unit-test identities using a specified Hoppin build.

Imports in a private copy only. It does not execute imported pipelines.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--hoppin', required=True, type=Path)
    p.add_argument('--transforms', required=True, type=Path)
    p.add_argument('--output', required=True, type=Path)
    p.add_argument('--baseline', type=Path, help='Previous inventory with fixed test identities')
    args = p.parse_args()
    executable = args.hoppin.resolve(strict=True)
    source = args.transforms.resolve(strict=True)
    version = subprocess.run([str(executable), '--version'], capture_output=True, text=True, check=True).stdout.strip()
    with tempfile.TemporaryDirectory(prefix='hoppin-golden-inventory-') as scratch:
        root = Path(scratch).resolve() / 'transforms'
        shutil.copytree(source, root, symlinks=False)
        for pattern in ('*.hoppin.toml', '*.test.toml'):
            if next(root.rglob(pattern), None):
                raise ValueError(f'corpus already contains generated {pattern} files')
        results = []
        for test in sorted((root / 'metadata/unit-test').glob('*.json')):
            for pattern in ('*.hoppin.toml', '*.test.toml'):
                for generated in root.rglob(pattern):
                    generated.unlink()
            try:
                run = subprocess.run([str(executable), 'hop', 'import', '--force', str(test)], cwd=root,
                                     capture_output=True, text=True, timeout=30)
                generated = test.with_suffix('.test.toml')
                imported_pipeline = False
                if run.returncode == 0 and generated.is_file():
                    with generated.open('rb') as f:
                        test_data = tomllib.load(f)
                    target = (generated.parent / test_data['pipeline']).resolve()
                    imported_pipeline = target.is_relative_to(root) and target.is_file()
                results.append({'path': test.relative_to(root).as_posix(),
                                'test_imported': run.returncode == 0 and generated.is_file(),
                                'pipeline_imported': imported_pipeline})
            except subprocess.TimeoutExpired:
                results.append({'path': test.relative_to(root).as_posix(), 'error': 'import timeout'})
        output = {'version': version, 'cases': results}
        if args.baseline:
            baseline = json.loads(args.baseline.read_text())
            previous = {case['path'] for case in baseline['cases'] if case.get('pipeline_imported')}
            current = {case['path']: case for case in results}
            output['baseline'] = {
                'version': baseline['version'],
                'total': len(previous),
                'importable': sum(bool(current.get(path, {}).get('pipeline_imported')) for path in previous),
                'missing_or_unimportable': sorted(path for path in previous if not current.get(path, {}).get('pipeline_imported')),
            }
        args.output.write_text(json.dumps(output, ensure_ascii=False, indent=2) + '\n')


if __name__ == '__main__':
    main()
