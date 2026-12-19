import importlib.util
import json
import subprocess
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'csv_roundtrip_10m.py'
spec = importlib.util.spec_from_file_location('csv_roundtrip_10m', SCRIPT)
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)


@unittest.skipUnless(sys.platform == 'darwin' or sys.platform.startswith('linux'), 'requires wait4 RSS')
class CsvBenchmarkTest(unittest.TestCase):
    def make_binary(self, root, corrupt=False):
        binary = root / 'hoppin'
        binary.write_text('#!' + sys.executable + '\nimport pathlib, shutil, sys\n'
                          'if sys.argv[1] == "--version":\n print("hoppin fake")\n'
                          'else:\n p = pathlib.Path(sys.argv[2]).parent\n'
                          ' shutil.copyfile(p / "input.csv", p / "output.csv")\n'
                          + (' q = p / "output.csv"\n data = q.read_bytes()\n q.write_bytes(data[:-2] + b"X" + data[-1:])\n' if corrupt else ''))
        binary.chmod(0o755)
        return binary

    def test_roundtrip_checks_each_process_and_cleans_scratch(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            report = benchmark.execute(self.make_binary(root), 7, 2, 1, 'fake', root)
            self.assertEqual(report['rows'], 7)
            self.assertEqual(report['runs'], 2)
            self.assertEqual([s['warmup'] for s in report['samples']], [True, False, False])
            self.assertTrue(all(s['output_sha256'] == report['input_sha256'] for s in report['samples']))
            self.assertTrue(all(s['peak_rss_bytes'] > 0 for s in report['samples']))
            self.assertEqual(list(root.glob('hoppin-csv-10m-*')), [])
            json.dumps(report)

    def test_rejects_wrong_output_and_cleans_scratch(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with self.assertRaisesRegex(ValueError, 'output bytes differ'):
                benchmark.execute(self.make_binary(root, corrupt=True), 3, 1, 0, None, root)
            self.assertEqual(list(root.glob('hoppin-csv-10m-*')), [])

    def test_cli_refuses_existing_output_and_removes_failed_report(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = self.make_binary(root, corrupt=True)
            report = root / 'report.json'
            report.write_text('keep')
            cmd = [sys.executable, str(SCRIPT), '--binary', str(binary), '--output', str(report),
                   '--work-dir', str(root), '--rows', '3', '--runs', '1', '--warmup', '0']
            self.assertNotEqual(subprocess.run(cmd, capture_output=True).returncode, 0)
            self.assertEqual(report.read_text(), 'keep')
            report.unlink()
            self.assertNotEqual(subprocess.run(cmd, capture_output=True).returncode, 0)
            self.assertFalse(report.exists())
            self.assertEqual(list(root.glob('hoppin-csv-10m-*')), [])

    def test_generated_rows_are_deterministic_and_exact(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            first, second = root / 'a', root / 'b'
            self.assertEqual(benchmark.generate(first, 5), benchmark.generate(second, 5))
            self.assertEqual(first.read_bytes(), second.read_bytes())
            lines = first.read_text(encoding='utf-8').splitlines()
            self.assertEqual(lines[1], '9007199254740993,東京,-1000')
            self.assertEqual(lines[2], '9007199254740994,大阪,-999')
            with self.assertRaises(ValueError):
                benchmark.generate(root / 'bad', 0)
            with self.assertRaises(FileExistsError):
                benchmark.generate(first, 5)


if __name__ == '__main__':
    unittest.main()
