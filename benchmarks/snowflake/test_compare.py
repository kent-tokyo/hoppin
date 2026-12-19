import csv
import decimal
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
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

    def test_samples_process_memory(self):
        try:
            import psutil
        except ImportError:
            self.skipTest('psutil is not installed')
        for variant in self.config['variants']:
            variant['command'] = [sys.executable, '-c', 'import time; x=bytearray(8000000); time.sleep(.15)']
        config = self.path / 'config.json'
        config.write_text(json.dumps(self.config))
        result = subprocess.run([sys.executable, str(RUNNER), str(config), '--output',
                                 str(self.path / 'result.json'), '--runs', '1', '--warmup', '0',
                                 '--sample-memory'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.path / 'result.json').read_text())
        self.assertGreater(report['peak_rss_bytes']['hop'][0], 8_000_000)
        self.assertGreaterEqual(report['sampled_cpu_seconds']['hop'][0], 0)

    def test_samples_cpu_for_active_process(self):
        try:
            import psutil
        except ImportError:
            self.skipTest('psutil is not installed')
        for variant in self.config['variants']:
            variant['command'] = [sys.executable, '-c',
                                  'import time; end=time.monotonic()+.3\nwhile time.monotonic()<end: pass']
        config = self.path / 'config.json'
        config.write_text(json.dumps(self.config))
        result = subprocess.run([sys.executable, str(RUNNER), str(config), '--output',
                                 str(self.path / 'result.json'), '--runs', '1', '--warmup', '0',
                                 '--sample-memory'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.path / 'result.json').read_text())
        self.assertGreater(report['sampled_cpu_seconds']['hop'][0], 0)

    def test_failed_verification_aborts(self):
        self.config['variants'][0]['verify'] = [sys.executable, '-c', 'raise SystemExit(1)']
        result = self.run_compare()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.path / 'result.json').exists())


class GenerateTest(unittest.TestCase):
    def test_reproducible_rows_and_total(self):
        generator = Path(__file__).with_name('generate.py')
        with tempfile.TemporaryDirectory() as temp:
            first, second = Path(temp) / 'a.csv', Path(temp) / 'b.csv'
            def generate(path):
                return subprocess.run([sys.executable, str(generator), str(path), '--rows', '100'],
                                      capture_output=True, text=True, check=True)
            result = generate(first)
            self.assertEqual(result.stdout, generate(second).stdout)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with first.open(encoding='utf-8', newline='') as source:
                rows = list(csv.DictReader(source))
            self.assertEqual(len(rows), 100)
            self.assertEqual(len({row['DESCRIPTION'] for row in rows}), 100)
            total_cents = sum(int(decimal.Decimal(row['AMOUNT']) * 100) for row in rows)
            self.assertIn(f'total_cents={total_cents} ', result.stdout)
            failed = subprocess.run([sys.executable, str(generator), str(first), '--rows', '1'], capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            invalid = subprocess.run([sys.executable, str(generator), str(Path(temp) / 'bad'),
                                      '--rows', '1', '--period', '202613'], capture_output=True)
            self.assertNotEqual(invalid.returncode, 0)


class S3FixtureTest(unittest.TestCase):
    def test_edge_fixture_and_csv_settings(self):
        directory = Path(__file__).parent
        with (directory / 'edge_202612.csv').open(encoding='utf-8', newline='') as source:
            rows = list(csv.DictReader(source))
        self.assertEqual(len(rows), 8)
        self.assertEqual(sum(decimal.Decimal(row['AMOUNT']) for row in rows), decimal.Decimal(36))
        self.assertIn('\n', rows[2]['DESCRIPTION'])
        self.assertEqual([row['DESCRIPTION'] for row in rows[4:]], ['', 'NULL', 'null', r'\N'])
        root = ET.parse(directory / 'hop-s3-prototype.hpl').getroot()
        transforms = {t.findtext('type'): t for t in root.findall('transform')}
        self.assertEqual(transforms['CSVInput'].findtext('newline_possible'), 'Y')
        self.assertEqual(transforms['TextFileOutput'].findtext('enclosure_forced'), 'Y')
        excel = ET.parse(directory / 'hop-s3-excel.hpl').getroot()
        inputs = [t for t in excel.findall('transform') if t.findtext('type') == 'ExcelInput']
        self.assertEqual(len(inputs), 1)
        self.assertEqual(inputs[0].findtext('file/name'), '${BENCH_INPUT}')


class HopSafetyTest(unittest.TestCase):
    def test_rejects_overlapping_tables_before_running_hop(self):
        script = Path(__file__).with_name('run-hop.sh')
        env = os.environ.copy()
        env.update({
            'HOP_HOME': '/nonexistent', 'HOP_JAVA_HOME': '/nonexistent',
            'HOP_PROJECT': '/nonexistent', 'HOP_JDBC_DIR': '/nonexistent',
            'HOPPIN_SNOWFLAKE_DATABASE': 'testdb', 'HOPPIN_SNOWFLAKE_SCHEMA': 'public',
            'BENCH_INPUT': '/nonexistent', 'BENCH_SCHEMA': 'public',
            'BENCH_STAGE_TABLE': 'stage', 'BENCH_TARGET_TABLE': 'testdb.public.stage',
            'BENCH_HISTORY_TABLE': 'testdb.public.history', 'BENCH_ROWS': '1', 'BENCH_SUM': '1',
            'BENCH_JAVA_CLASSES': '/nonexistent', 'BENCH_JDBC_JAR': '/nonexistent',
            'BENCH_S3_BUCKET': 'dedicated-test-bucket', 'BENCH_S3_STAGE': '@testdb.public.stage',
        })
        for mode in ('run', 'run-s3', 'run-s3-excel'):
            for target in ('stage', 'PUBLIC.stage', 'TESTDB.PUBLIC.STAGE'):
                with self.subTest(mode=mode, target=target):
                    env['BENCH_TARGET_TABLE'] = target
                    result = subprocess.run(['bash', str(script), mode], env=env,
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn('tables must be distinct', result.stderr)
                    self.assertNotIn('No such file', result.stderr)
        env['BENCH_TARGET_TABLE'] = 'another'
        env['BENCH_HISTORY_TABLE'] = 'PUBLIC.STAGE'
        result = subprocess.run(['bash', str(script), 'run-s3'], env=env,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 2)
        self.assertIn('tables must be distinct', result.stderr)


if __name__ == '__main__':
    unittest.main()
