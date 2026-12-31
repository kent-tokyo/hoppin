import contextlib
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / 'compare_builds.py'
spec = importlib.util.spec_from_file_location('compare_builds', SCRIPT)
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)

FAKE = '''#!{python}
import re, sys
if sys.argv[1] == "--version":
    print("hoppin fake")
elif sys.argv[1] == "convert":
    open(sys.argv[-1], "w").write("{content}")
elif sys.argv[1] == "run":
    out = re.findall('file = "(.*)"', open(sys.argv[2], encoding="utf-8").read())[-1]
    open(out, "w").write("{content}")
'''


@unittest.skipUnless(sys.platform == 'darwin' or sys.platform.startswith('linux'), 'requires wait4 RSS')
class CompareBuildsTest(unittest.TestCase):
    def script(self, path, text):
        path.write_text(text, encoding='utf-8')
        path.chmod(0o755)
        return str(path)

    def run_benchmark(self, root, contents, only=None):
        generator = self.script(root / 'gen', f'#!{sys.executable}\nimport sys\nopen(sys.argv[3], "w").write("x")\n')
        builds = {name: self.script(root / name, FAKE.format(python=sys.executable, content=content))
                  for name, content in contents.items()}
        return benchmark.execute(builds, generator, 5, 3, 2, 1, root, only)

    def test_names_only_tasks_that_are_clearly_slower(self):
        def task(name, before, after):
            return {'task': name, 'builds': {'base': {'median_seconds': before}, 'head': {'median_seconds': after}}}

        report = {'builds': {'base': {}, 'head': {}},
                  'results': [task('slow', 1.0, 1.3), task('tiny', 0.01, 0.02), task('same', 1.0, 1.1)]}
        found = benchmark.slowdowns(report, 15)
        self.assertEqual(list(found), ['slow'])
        self.assertTrue(found['slow'].startswith('slow:'))

    def test_writes_confirmed_slowdowns_to_a_file(self):
        def report(after):
            names = {'base': {'median_seconds': 1.0, 'median_peak_rss_bytes': 1},
                     'head': {'median_seconds': after, 'median_peak_rss_bytes': 1}}
            return {'builds': {'base': {}, 'head': {}},
                    'results': [{'task': 'a', 'rows': 1, 'builds': names}]}

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            build = self.script(root / 'hoppin', f'#!{sys.executable}\n')
            for again, lines in ((1.2, 1), (1.0, 0)):
                answers = iter([report(1.2), report(again)])
                argv = ['x', '--build', f'base={build}', '--build', f'head={build}', '--generator', build,
                        '--max-slowdown', '5', '--slower', str(root / f'{lines}.txt'),
                        '--output', str(root / f'{lines}.json')]
                with mock.patch.object(benchmark, 'execute', lambda *a, **k: next(answers)), \
                        mock.patch.object(sys, 'argv', argv), \
                        contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    benchmark.main()
                self.assertEqual(len((root / f'{lines}.txt').read_text().splitlines()), lines)

    def test_reports_every_build_and_cleans_scratch(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            report = self.run_benchmark(root, {'old': 'same', 'new': 'same'})
            self.assertEqual(len(report['results']), 12)
            for result in report['results']:
                self.assertEqual(list(result['builds']), ['old', 'new'])
                self.assertTrue(all(len(b['samples']) == 2 for b in result['builds'].values()))
            self.assertEqual(list(root.glob('hoppin-builds-*')), [])
            json.dumps(report)
            self.assertIn('| old / new |', benchmark.markdown(report))

    def test_measures_only_the_named_tasks(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            report = self.run_benchmark(root, {'old': 'same', 'new': 'same'}, only={'inspect utf-8'})
            self.assertEqual([r['task'] for r in report['results']], ['inspect utf-8'])

    def test_stops_when_outputs_differ(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with self.assertRaisesRegex(ValueError, 'the output of new differs'):
                self.run_benchmark(root, {'old': 'one', 'new': 'two'})
            self.assertEqual(list(root.glob('hoppin-builds-*')), [])


if __name__ == '__main__':
    unittest.main()
