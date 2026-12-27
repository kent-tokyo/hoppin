import csv
import importlib.util
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location('reliability_lookup', SCRIPTS / 'reliability_lookup.py')
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class ReliabilityLookupTest(unittest.TestCase):
    def test_generator_is_reproducible_and_preserves_leading_zero_payloads(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            bench.generate(p, 5, 2)
            before = {s: bench.sha(p / s) for s in ('events.csv', 'master.csv')}
            bench.generate(p, 5, 2)
            self.assertEqual(before, {s: bench.sha(p / s) for s in before})
            with (p / 'master.csv').open(newline='') as f:
                rows = list(csv.DictReader(f))
            self.assertEqual(len(rows), 4)
            self.assertEqual(rows[0]['payload'], '00000000.00')
            self.assertEqual(rows[1]['end'], '')
            self.assertNotEqual(rows[0]['rank'], rows[1]['rank'])

    def test_oracle_distinguishes_fanout_ambiguity_and_count_projection(self):
        self.assertEqual(len(list(bench.expected('all', 5, 2))), 10)
        self.assertNotIn('picked', next(bench.expected('count', 1, 1)))
        ambiguous = next(bench.expected('unique-only', 1, 1))
        self.assertEqual((ambiguous['picked'], ambiguous['matches'], ambiguous['matched_key']), ('', '2', ''))
        temporal = list(bench.expected('temporal', 2, 1))
        self.assertEqual([r['picked'] for r in temporal], ['00000000.00', '00000000.01'])
        self.assertEqual([r['matches'] for r in temporal], ['1', '1'])

    def test_validation_refuses_missing_extra_or_changed_rows(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / 'out.csv'
            rows = list(bench.expected('first', 3, 2))
            def write(values):
                with p.open('w', newline='') as f:
                    w = csv.DictWriter(f, fieldnames=list(rows[0]))
                    w.writeheader()
                    w.writerows(values)
            write(rows)
            self.assertEqual(bench.verify(p, 'first', 3, 2), 3)
            for changed in (rows[:-1], rows + [rows[-1]], [dict(rows[0], picked='wrong')] + rows[1:]):
                write(changed)
                with self.assertRaises(ValueError):
                    bench.verify(p, 'first', 3, 2)


if __name__ == '__main__':
    unittest.main()
