import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('hop_differential', Path(__file__).resolve().parents[1] / 'hop_differential.py')
diff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(diff)


class DifferentialTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / 'fixture').mkdir()
        (self.root / 'fixture' / 'input').write_text('original', encoding='utf-8')
        self.case = {'id': 'case', 'fixture': 'fixture', 'expected_exit': 0,
                     'hop': ['{runner}', '-c', 'pass'], 'hoppin': ['{runner}', '-c', 'pass'],
                     'outputs': [{'path': 'out', 'format': 'csv', 'ordered': True}]}

    def run_case(self):
        return diff.run_manifest({'cases': [self.case]}, self.root, Path(sys.executable), Path(sys.executable))['results'][0]

    def outputs(self, left, right, kind='csv', ordered=True):
        self.case['outputs'][0].update(format=kind, ordered=ordered)
        for side, data in [('hop', left), ('hoppin', right)]:
            self.case[side] = ['{runner}', '-c', f'from pathlib import Path; Path("out").write_text({data!r}, encoding="utf-8")']
        return self.run_case()

    def test_matching_csv(self):
        self.assertEqual(self.outputs('a,b\n1,2\n', 'a,b\n1,2\n')['status'], 'matched')

    def test_ordered_reordering_fails(self):
        self.assertEqual(self.outputs('a\nb\n', 'b\na\n')['status'], 'failed')

    def test_unordered_reordering_matches(self):
        self.assertEqual(self.outputs('a\nb\n', 'b\na\n', ordered=False)['status'], 'matched')

    def test_duplicate_count(self):
        self.assertEqual(self.outputs('a\na\nb\n', 'a\nb\nb\n', ordered=False)['status'], 'failed')

    def test_changed_field(self):
        self.assertEqual(self.outputs('a,b\n', 'a,c\n')['status'], 'failed')

    def test_extra_record(self):
        self.assertEqual(self.outputs('a\n', 'a\nb\n')['status'], 'failed')

    def test_header_change(self):
        self.assertEqual(self.outputs('a\n1\n', 'b\n1\n')['status'], 'failed')

    def test_csv_quoting_and_unicode(self):
        self.assertEqual(self.outputs('"東京","a\nb"\n', '東京,"a\nb"\n')['status'], 'matched')

    def test_identical_empty_outputs_do_not_satisfy_expected_count(self):
        self.case['outputs'][0]['expected_records'] = 2
        self.assertEqual(self.outputs('', '')['status'], 'failed')

    def test_expected_count_includes_csv_header(self):
        self.case['outputs'][0]['expected_records'] = 2
        self.assertEqual(self.outputs('header\nrow\n', 'header\nrow\n')['status'], 'matched')

    def test_failed_case_preserves_input_and_outputs(self):
        self.case['hop'] = ['{runner}', '-c', 'open("out", "w").write("one\\n")']
        self.case['hoppin'] = ['{runner}', '-c', 'open("out", "w").write("two\\n")']
        artifacts = self.root / 'artifacts'
        artifacts.mkdir()
        result = diff.run_manifest({'cases': [self.case]}, self.root, Path(sys.executable), Path(sys.executable), artifact_root=artifacts)['results'][0]
        self.assertEqual(result['status'], 'failed')
        self.assertEqual((artifacts / '0' / 'hop' / 'out').read_text(), 'one\n')
        self.assertEqual((artifacts / '0' / 'hoppin' / 'out').read_text(), 'two\n')
        self.assertEqual((artifacts / '0' / 'input' / 'input').read_text(), 'original')

    def test_missing_output(self):
        self.assertEqual(self.run_case()['status'], 'failed')

    def test_output_expected_absent(self):
        self.case['outputs'] = [{'path': 'out', 'presence': 'absent'}]
        self.case['hop'] = ['{runner}', '-c', 'open("out", "w").close()']
        self.assertEqual(self.run_case()['status'], 'failed')

    def test_common_failure_is_not_success(self):
        self.case['hop'] = self.case['hoppin'] = ['{runner}', '-c', 'raise SystemExit(2)']
        self.case['outputs'] = [{'path': 'out', 'presence': 'absent'}]
        self.assertEqual(self.run_case()['status'], 'failed')

    def test_explicit_expected_failure(self):
        self.case['hop'] = self.case['hoppin'] = ['{runner}', '-c', 'raise SystemExit(2)']
        self.case['expected_exit'] = 2
        self.case['outputs'] = [{'path': 'out', 'presence': 'absent'}]
        self.assertEqual(self.run_case()['status'], 'matched')

    def test_timeout_is_not_run(self):
        self.case['hop'] = ['{runner}', '-c', 'import time; time.sleep(3)']
        self.case['timeout_seconds'] = 1
        self.assertEqual(self.run_case()['status'], 'not_run')

    def test_bad_csv_is_failure(self):
        self.assertEqual(self.outputs('"unclosed\n', '"unclosed\n')['status'], 'failed')

    def test_bad_json_is_failure(self):
        self.assertEqual(self.outputs('{\n', '{\n', 'jsonl')['status'], 'failed')

    def test_json_null_vs_empty(self):
        self.assertEqual(self.outputs('{"a":null}\n', '{"a":""}\n', 'jsonl')['status'], 'failed')

    def test_json_boolean_vs_integer(self):
        self.assertEqual(self.outputs('true\n', '1\n', 'jsonl')['status'], 'failed')

    def test_json_integer_vs_decimal(self):
        self.assertEqual(self.outputs('1\n', '1.0\n', 'jsonl')['status'], 'failed')

    def test_json_large_integer(self):
        self.assertEqual(self.outputs('9007199254740993\n', '9007199254740992\n', 'jsonl')['status'], 'failed')

    def test_json_decimal_precision_beyond_context(self):
        self.assertEqual(self.outputs('1.12345678901234567890123456781\n', '1.12345678901234567890123456782\n', 'jsonl')['status'], 'failed')

    def test_json_decimal_equivalent_spellings(self):
        self.assertEqual(self.outputs('1.000\n', '1e0\n', 'jsonl')['status'], 'matched')

    def test_json_duplicate_keys_rejected(self):
        self.assertEqual(self.outputs('{"x":1,"x":2}\n', '{"x":1,"x":2}\n', 'jsonl')['status'], 'failed')

    def test_fixture_isolation(self):
        self.case['hop'] = ['{runner}', '-c', 'from pathlib import Path; p=Path("input"); s=p.read_text(); p.write_text("changed"); Path("out").write_text(s)']
        self.case['hoppin'] = ['{runner}', '-c', 'from pathlib import Path; Path("out").write_text(Path("input").read_text())']
        self.assertEqual(self.run_case()['status'], 'matched')

    def test_preexisting_output_rejected(self):
        (self.root / 'fixture' / 'out').write_text('stale')
        self.assertEqual(self.run_case()['status'], 'not_run')

    def test_traversal_rejected_before_process(self):
        self.case['outputs'][0]['path'] = '../out'
        self.case['hop'] = ['{runner}', '-c', f'open({str(self.root / "sentinel")!r}, "w").close()']
        self.assertEqual(self.run_case()['status'], 'not_run')
        self.assertFalse((self.root / 'sentinel').exists())

    def test_reserved_environment_rejected(self):
        self.case['environment'] = {'TZ': 'Asia/Tokyo'}
        self.assertEqual(self.run_case()['status'], 'not_run')

    def test_invalid_command_rejected(self):
        self.case['hop'] = [3]
        self.assertEqual(self.run_case()['status'], 'not_run')

    def test_missing_executable_is_not_run(self):
        self.case['hop'] = ['/definitely/not/a/runner']
        self.assertEqual(self.run_case()['status'], 'not_run')


if __name__ == '__main__':
    unittest.main()
