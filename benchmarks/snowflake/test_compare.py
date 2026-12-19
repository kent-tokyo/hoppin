import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

RUNNER = Path(__file__).with_name('compare.py')


class CompareTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name)
        source = self.path / 'input.csv'
        source.write_bytes(b'input')
        self.config = {'input': str(source), 'variants': [
            {'name': name, 'command': [sys.executable, '-c', 'pass'],
             'verify': [sys.executable, '-c', 'pass']} for name in ('hop', 'hoppin')]}

    def run_compare(self):
        config = self.path / 'config.json'
        config.write_text(json.dumps(self.config))
        return subprocess.run([sys.executable, str(RUNNER), str(config), '--output',
                               str(self.path / 'result.json'), '--runs', '2', '--warmup', '1'],
                              capture_output=True, text=True)

    def test_records_runs_and_input_digest(self):
        result = self.run_compare()
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.path / 'result.json').read_text())
        self.assertEqual(report['input_sha256'], hashlib.sha256(b'input').hexdigest())
        self.assertEqual(len(report['execution_order']), 6)
        order = [item['variant'] for item in report['execution_order']]
        self.assertEqual(order[:2], list(reversed(order[2:4])))
        self.assertEqual(sum(item['warmup'] for item in report['execution_order']), 2)
        self.assertEqual(len(report['variants']['hop']['seconds']), 2)

    def test_does_not_overwrite_a_previous_report(self):
        output = self.path / 'result.json'
        output.write_text('old report')
        result = self.run_compare()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(output.read_text(), 'old report')

    def test_failed_verification_aborts(self):
        self.config['variants'][0]['verify'] = [sys.executable, '-c', 'raise SystemExit(1)']
        result = self.run_compare()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.path / 'result.json').exists())


if __name__ == '__main__':
    unittest.main()
