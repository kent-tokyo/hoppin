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
