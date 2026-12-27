import json
import pathlib
import subprocess
import sys

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / 'hop_coverage_report.py'


def test_report_and_transition(tmp_path):
    corpus = tmp_path / 'corpus'
    corpus.mkdir()
    (corpus / 'ok.hpl').write_text('<pipeline/>')
    (corpus / 'bad.hwf').write_text('<broken>')
    report = {'files': [{'path': 'ok.hpl', 'status': 'ready'}],
              'unreadable': [{'path': 'bad.hwf', 'error': 'bad XML'}],
              'coverage': {'parsed': 1, 'total': 2, 'ready': 1, 'ready_without_warnings': 1}}
    fake = tmp_path / 'hoppin'
    fake.write_text('#!/usr/bin/env python3\nimport json,sys\n'
                    + 'print("test version" if sys.argv[1] == "--version" else '
                    + repr(json.dumps(report)) + ')\n')
    fake.chmod(0o755)
    baseline = tmp_path / 'baseline.json'
    baseline.write_text(json.dumps({'ok.hpl': 'partial'}))
    output = tmp_path / 'out'
    subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(fake), '--corpus',
                    str(corpus), '--output', str(output), '--baseline', str(baseline),
                    '--hoppin-revision', 'abc', '--corpus-revision', 'def'], check=True)
    manifest = json.loads((output / 'manifest.json').read_text())
    assert [item['path'] for item in manifest['files']] == ['bad.hwf', 'ok.hpl']
    assert manifest['hoppin_revision'] == 'abc'
    assert manifest['corpus_revision'] == 'def'
    import hashlib
    assert manifest['executable_sha256'] == hashlib.sha256(fake.read_bytes()).hexdigest()
    transitions = json.loads((output / 'transitions.json').read_text())
    assert transitions == [{'path': 'bad.hwf', 'before': 'not_in_corpus', 'after': 'unreadable'},
                           {'path': 'ok.hpl', 'before': 'partial', 'after': 'ready'}]


def test_regressions_fail_only_after_writing_reports_and_keep_missing_separate(tmp_path):
    corpus = tmp_path / 'corpus'
    corpus.mkdir()
    for name in ('bad.hpl', 'warn.hpl', 'unreadable.hwf'):
        (corpus / name).write_text('fixture')
    report = {'files': [
        {'path': 'bad.hpl', 'status': 'partial'},
        {'path': 'warn.hpl', 'status': 'ready_with_warnings'},
    ], 'unreadable': [{'path': 'unreadable.hwf', 'error': 'invalid XML'}],
        'coverage': {'parsed': 2, 'total': 3, 'ready': 1, 'ready_without_warnings': 0}}
    fake = tmp_path / 'hoppin'
    fake.write_text('#!/usr/bin/env python3\nimport sys\n'
                    + 'print("test version" if sys.argv[1] == "--version" else '
                    + repr(json.dumps(report)) + ')\n')
    fake.chmod(0o755)
    baseline = tmp_path / 'baseline.json'
    baseline.write_text(json.dumps({'bad.hpl': 'ready_with_warnings', 'warn.hpl': 'ready',
                                    'unreadable.hwf': 'ready', 'missing.hpl': 'ready'}))
    output = tmp_path / 'out'
    run = subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(fake), '--corpus',
                          str(corpus), '--output', str(output), '--baseline', str(baseline),
                          '--fail-on-regression'], capture_output=True, text=True)
    assert run.returncode != 0
    assert '2 previously importable files regressed' in run.stderr
    regressions = json.loads((output / 'regressions.json').read_text())
    assert [item['path'] for item in regressions] == ['bad.hpl', 'unreadable.hwf']
    summary = (output / 'report.md').read_text()
    assert 'Importable among all files: 1 / 3 (33.33%)' in summary
    assert 'Importable among parsed files: 1 / 2 (50.00%)' in summary
    assert 'Paths missing from current corpus: 1' in summary
    assert (output / 'report.json').exists()
    assert (output / 'manifest.json').exists()


def test_empty_corpus_reports_unavailable_rates(tmp_path):
    corpus = tmp_path / 'corpus'
    corpus.mkdir()
    report = {'files': [], 'unreadable': [],
              'coverage': {'parsed': 0, 'total': 0, 'ready': 0, 'ready_without_warnings': 0}}
    fake = tmp_path / 'hoppin'
    fake.write_text('#!/usr/bin/env python3\nimport sys\n'
                    + 'print("test version" if sys.argv[1] == "--version" else '
                    + repr(json.dumps(report)) + ')\n')
    fake.chmod(0o755)
    output = tmp_path / 'out'
    subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(fake), '--corpus',
                    str(corpus), '--output', str(output)], check=True)
    assert 'Importable among parsed files: 0 / 0 (n/a)' in (output / 'report.md').read_text()


def test_missing_baseline_paths_fail_comparison_without_claiming_regression(tmp_path):
    corpus = tmp_path / 'corpus'
    corpus.mkdir()
    report = {'files': [], 'unreadable': [],
              'coverage': {'parsed': 0, 'total': 0, 'ready': 0, 'ready_without_warnings': 0}}
    fake = tmp_path / 'hoppin'
    fake.write_text('#!/usr/bin/env python3\nimport sys\n'
                    + 'print("test version" if sys.argv[1] == "--version" else '
                    + repr(json.dumps(report)) + ')\n')
    fake.chmod(0o755)
    baseline = tmp_path / 'baseline.json'
    baseline.write_text(json.dumps({'missing.hpl': 'ready'}))
    output = tmp_path / 'out'
    run = subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(fake), '--corpus',
                          str(corpus), '--output', str(output), '--baseline', str(baseline),
                          '--fail-on-regression'], capture_output=True, text=True)
    assert run.returncode != 0
    assert 'comparison is incomplete' in run.stderr
    assert json.loads((output / 'regressions.json').read_text()) == []
    assert 'Paths missing from current corpus: 1' in (output / 'report.md').read_text()


def test_a_file_that_never_ran_is_a_correction_only_while_it_is_partial(tmp_path):
    corpus = tmp_path / 'corpus'
    corpus.mkdir()
    for name in ('empty.hpl', 'worse.hpl', 'real.hpl'):
        (corpus / name).write_text('fixture')
    report = {'files': [{'path': 'empty.hpl', 'status': 'partial'},
                        {'path': 'worse.hpl', 'status': 'unsupported'},
                        {'path': 'real.hpl', 'status': 'partial'}], 'unreadable': [],
              'coverage': {'parsed': 3, 'total': 3, 'ready': 0, 'ready_without_warnings': 0}}
    fake = tmp_path / 'hoppin'
    fake.write_text('#!/usr/bin/env python3\nimport sys\n'
                    + 'print("test version" if sys.argv[1] == "--version" else '
                    + repr(json.dumps(report)) + ')\n')
    fake.chmod(0o755)
    baseline = tmp_path / 'baseline.json'
    baseline.write_text(json.dumps({'empty.hpl': 'ready', 'worse.hpl': 'ready', 'real.hpl': 'ready'}))
    never_ran = tmp_path / 'never-ran.json'
    never_ran.write_text(json.dumps({'empty.hpl': 'no steps', 'worse.hpl': 'no steps'}))
    output = tmp_path / 'out'
    run = subprocess.run([sys.executable, str(SCRIPT), '--hoppin', str(fake), '--corpus',
                          str(corpus), '--output', str(output), '--baseline', str(baseline),
                          '--never-ran', str(never_ran), '--fail-on-regression'],
                         capture_output=True, text=True)
    assert '2 previously importable files regressed' in run.stderr
    assert [r['path'] for r in json.loads((output / 'regressions.json').read_text())] == ['real.hpl', 'worse.hpl']
    assert json.loads((output / 'corrected.json').read_text()) == [
        {'path': 'empty.hpl', 'before': 'ready', 'after': 'partial', 'reason': 'no steps'}]
