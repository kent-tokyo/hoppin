import importlib.util
from pathlib import Path
import pytest

path = Path(__file__).resolve().parents[1] / 'hop_output_summary.py'
spec = importlib.util.spec_from_file_location('hop_output_summary', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def test_unrun_files_are_in_denominator_and_duplicates_rejected():
    inventory = {'cases': [{'path': p, 'pipeline_imported': True} for p in ['a', 'b', 'c']]}
    report = {'results': [{'path': 'a', 'status': 'matched'}, {'path': 'b', 'status': 'failed'},
                          {'path': 'c', 'status': 'not_run'}]}
    result = module.summarize(report, inventory)
    assert result['matched_all_rate'] == 1 / 3
    assert result['matched_executed_rate'] == 1 / 2
    assert result['executed_all_rate'] == 2 / 3
    report['results'][2]['path'] = 'a'
    with pytest.raises(ValueError):
        module.summarize(report, inventory)


def test_file_coverage_deduplicates_and_retains_unmapped_cases(tmp_path):
    import json
    root = tmp_path / 'corpus'
    project = root / 'transforms'
    (project / 'metadata/unit-test').mkdir(parents=True)
    for path in ['a.hpl', 'b.hpl', 'not-ready.hpl']:
        (project / path).write_text('<pipeline/>')
    for name, pipeline in [('a1', './a.hpl'), ('a2', './a.hpl'), ('b', './b.hpl'),
                           ('other', './not-ready.hpl'), ('outside', '../outside.hpl')]:
        (project / f'metadata/unit-test/{name}.json').write_text(json.dumps({'pipeline_filename': pipeline}))
    (root / 'outside.hpl').write_text('<pipeline/>')
    analysis = {'project': {'root': str(root)}, 'files': [
        {'path': 'transforms/a.hpl', 'status': 'ready'},
        {'path': 'transforms/b.hpl', 'status': 'ready_with_warnings'},
        {'path': 'transforms/not-ready.hpl', 'status': 'partial'},
        {'path': 'other.hwf', 'status': 'ready'},
    ]}
    cases = [('a1', 'matched'), ('a2', 'failed'), ('b', 'not_run'),
             ('other', 'matched'), ('outside', 'matched'), ('missing', 'failed')]
    report = {'results': [{'path': f'metadata/unit-test/{name}.json', 'status': status}
                          for name, status in cases]}
    out = module.file_coverage(report, analysis, project)
    assert (out['importable'], out['tested'], out['matched']) == (3, 1, 1)
    assert out['tested_paths'] == ['transforms/a.hpl']
    assert {case['path'] for case in out['unmapped']} == {
        'metadata/unit-test/outside.json', 'metadata/unit-test/missing.json'}
    assert 'outside the transforms project' in out['unmapped'][0]['reason']


def test_file_coverage_rejects_project_outside_corpus(tmp_path):
    root = tmp_path / 'corpus'
    root.mkdir()
    project = tmp_path / 'elsewhere'
    project.mkdir()
    with pytest.raises(ValueError, match='outside the analyzed corpus'):
        module.file_coverage({'results': []}, {'project': {'root': str(root)}, 'files': []}, project)


def test_cli_writes_distinct_file_coverage_and_json(tmp_path):
    import json
    import os
    import subprocess
    import sys

    root = tmp_path / 'corpus'
    project = root / 'transforms'
    tests = project / 'metadata/unit-test'
    tests.mkdir(parents=True)
    (project / 'a.hpl').write_text('<pipeline/>')
    (tests / 'a.json').write_text(json.dumps({'pipeline_filename': './a.hpl'}))
    case_path = 'metadata/unit-test/a.json'
    files = {
        'results.json': {'results': [{'path': case_path, 'status': 'matched'}]},
        'inventory.json': {'cases': [{'path': case_path, 'pipeline_imported': True}]},
        'analysis.json': {'project': {'root': str(root)},
                          'files': [{'path': 'transforms/a.hpl', 'status': 'ready'},
                                    {'path': 'b.hwf', 'status': 'ready'}]},
    }
    for name, data in files.items():
        (tmp_path / name).write_text(json.dumps(data))
    output = tmp_path / 'summary.md'
    env = dict(os.environ)
    env.pop('HOPPIN_HOP_ANALYSIS', None)
    env.pop('HOPPIN_HOP_TRANSFORMS', None)
    subprocess.run([sys.executable, str(path), '--results', str(tmp_path / 'results.json'),
                    '--inventory', str(tmp_path / 'inventory.json'), '--analysis', str(tmp_path / 'analysis.json'),
                    '--transforms', str(project), '--output', str(output)], check=True, env=env)
    assert 'At least one executed test: 1 / 2 (50.0%)' in output.read_text()
    result = json.loads((tmp_path / 'fixed-output-file-coverage.json').read_text())
    assert result['tested_paths'] == ['transforms/a.hpl']
