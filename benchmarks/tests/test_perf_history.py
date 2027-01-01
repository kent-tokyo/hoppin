import importlib.util
from pathlib import Path
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'perf_history.py'
spec = importlib.util.spec_from_file_location('perf_history', SCRIPT)
history = importlib.util.module_from_spec(spec)
spec.loader.exec_module(history)


def report(old, new):
    def build(taken):
        return {'median_seconds': sorted(taken)[len(taken) // 2], 'median_peak_rss_bytes': 1048576,
                'samples': [{'seconds': s} for s in taken]}

    return {'cpus': 4, 'results': [{'task': 't', 'rows': 1, 'builds': {'1': build(old), '2': build(new)}}]}


class PerfHistoryTest(unittest.TestCase):
    def page(self, old, new):
        return history.page([history.entry(report(old, new), '2', '1', '2026-12-31', 'abc')])

    def test_shows_the_spread_and_whether_the_runs_overlap(self):
        self.assertIn('| 1.100 (1.000–1.200) | +10%, runs overlap (1) |',
                      self.page([0.9, 1.0, 1.15], [1.0, 1.1, 1.2]))
        self.assertIn('| 2.000 (1.900–2.100) | +100% (1) |', self.page([0.9, 1.0, 1.1], [1.9, 2.0, 2.1]))

    def test_reads_entries_kept_without_a_spread(self):
        old = {'version': '2', 'previous': '1', 'date': 'd', 'commit': 'c', 'cpus': 4,
               'tasks': {'t': {'rows': 1, 'seconds': 1.1, 'previous_seconds': 1.0, 'peak_rss_bytes': 1}}}
        self.assertIn('| 1.100 | +10% (1) |', history.page([old]))


if __name__ == '__main__':
    unittest.main()
