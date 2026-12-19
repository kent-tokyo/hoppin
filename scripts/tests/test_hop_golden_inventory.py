import json
from pathlib import Path
import subprocess
import sys

SCRIPT = Path(__file__).resolve().parents[1] / 'hop_golden_inventory.py'


def test_inventory_isolated_and_compares_fixed_baseline(tmp_path):
    corpus = tmp_path / 'source'
    unit = corpus / 'metadata' / 'unit-test'
    unit.mkdir(parents=True)
    for name in ['pass', 'missing']:
        (unit / f'{name}.json').write_text('{}')
    executable = tmp_path / 'fake-hoppin'
    executable.write_text('''#!/usr/bin/env python3
import pathlib,sys
if sys.argv[1] == '--version':
    print('hoppin fake')
else:
    test = pathlib.Path(sys.argv[-1])
    test.with_suffix('.test.toml').write_text('pipeline = "../../p.hoppin.toml"')
    if test.stem == 'pass':
        pathlib.Path('p.hoppin.toml').write_text('')
''')
    executable.chmod(0o755)
    baseline = tmp_path / 'baseline.json'
    baseline.write_text(json.dumps({'version': 'old', 'cases': [
        {'path': 'metadata/unit-test/pass.json', 'pipeline_imported': True},
        {'path': 'metadata/unit-test/missing.json', 'pipeline_imported': True}]}))
    output = tmp_path / 'out.json'
    subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(executable),
                    '--transforms', str(corpus), '--baseline', str(baseline),
                    '--output', str(output)], check=True)
    report = json.loads(output.read_text())
    assert report['baseline'] == {'version': 'old', 'total': 2, 'importable': 1,
                                  'missing_or_unimportable': ['metadata/unit-test/missing.json']}
    assert list(unit.glob('*.test.toml')) == []
