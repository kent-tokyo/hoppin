"""compare_hop.py, compare_faucet.py and footprint.py with fake programs."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock


def load(name):
    path = Path(__file__).resolve().parents[1] / f'{name}.py'
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


hop, faucet, footprint = load('compare_hop'), load('compare_faucet'), load('footprint')

GENERATOR = '''
import sys
head = "伝票番号,売上日,店舗,商品名,数量,単価,金額,備考\\n"
row = "A-1,2026-01-01,東京店,緑茶,5,100,500,\\n"
open(sys.argv[3], "w", encoding=sys.argv[2]).write(head + row * int(sys.argv[1]))
'''
# Writes the rows it was told to; quoting may differ between the engines.
FAKE_HOP = '''
import sys
out = sys.argv[-1].split("OUT=")[1]
open(out, "w", encoding="utf-8").write('a,b\\n"1",{value}\\n')
'''
FAKE_HOPPIN = '''
import re, sys
args = sys.argv[1:]
if args[0] == "--version":
    print("hoppin fake")
elif args[0] == "hop":
    open(args[-1], "w").write("imported")
elif args[0] == "run" and "--param" in args:
    out = next(a for a in args if a.startswith("OUT="))[4:]
    open(out, "w", encoding="utf-8").write("a,b\\n1,2\\n")
elif args[0] == "run":
    out = re.findall('"json-output"\\nfile = "(.*)"', open(args[1], encoding="utf-8").read())[0]
    open(out, "w").write('{"a": 1, "b": 2}\\n')
elif args[0] == "convert":
    text = open(args[-2], encoding="cp932").read()
    open(args[-1], "w", encoding="utf-8").write(text)
elif args[0] == "serve":
    import http.server
    port = int(args[args.index("--port") + 1])
    http.server.HTTPServer(("127.0.0.1", port), http.server.SimpleHTTPRequestHandler).serve_forever()
'''
FAKE_FAUCET = '''
import re, sys
if sys.argv[1] == "--version":
    print("faucet fake")
else:
    out = re.findall("path: (.*jsonl)", open(sys.argv[2], encoding="utf-8").read())[0]
    open(out, "w").write('{"b":2,"a":{value}}\\n')
'''


@unittest.skipUnless(sys.platform.startswith('linux'), 'requires /proc')
class CompareEnginesTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.work = self.root / 'work'
        self.work.mkdir()
        environment = mock.patch.dict(os.environ)
        environment.start()
        self.addCleanup(environment.stop)
        self.generator = self.script('gen', GENERATOR)
        self.hoppin = self.script('hoppin', FAKE_HOPPIN)

    def script(self, name, text):
        path = self.root / name
        path.write_text(f'#!{sys.executable}\n{text}', encoding='utf-8')
        path.chmod(0o755)
        return str(path)

    def run_hop(self, value):
        self.script('hop-run.sh', FAKE_HOP.replace('{value}', value))
        args = argparse.Namespace(hop=str(self.root), hoppin=self.hoppin, generator=self.generator, rows=3,
                                  excel_rows=3, runs=2, warmup=1, hop_options='-Xmx64m', only=None)
        with mock.patch.object(hop, 'write_workbook'):  # xlsxwriter may be missing
            return hop.execute(args, self.work)

    def test_hop_runs_every_task_in_both_engines(self):
        report = self.run_hop('2')
        self.assertEqual([r['task'] for r in report['results']],
                         ['startup', 'convert', 'excel_read', 'sort', 'group', 'lookup', 'filter'])
        for result in report['results']:
            self.assertEqual(result['output_rows'], 1)
            self.assertTrue(all(len(e['samples']) == 2 for e in result['engines'].values()))
        json.dumps(report)
        self.assertIn('| Hop / Hoppin |', hop.markdown(report))

    def test_hop_stops_when_the_rows_differ(self):
        with self.assertRaisesRegex(ValueError, 'the rows of hoppin differ'):
            self.run_hop('3')

    def run_faucet(self, value):
        program = self.script('faucet', FAKE_FAUCET.replace('{value}', value))
        args = argparse.Namespace(faucet=program, hoppin=self.hoppin, generator=self.generator, rows=1, runs=2, warmup=1)
        return faucet.execute(args, self.work)

    def test_faucet_compares_parsed_rows(self):
        report = self.run_faucet('1')
        self.assertEqual([r['task'] for r in report['results']], ['csv', 'sqlite'])
        self.assertIn('| Faucet / Hoppin |', faucet.markdown(report))

    def test_faucet_stops_when_the_rows_differ(self):
        with self.assertRaisesRegex(ValueError, 'the rows of hoppin differ'):
            self.run_faucet('9')

    def test_footprint(self):
        args = argparse.Namespace(hoppin=self.hoppin, generator=self.generator, rows=4, runs=2, startup_runs=2,
                                  server_runs=1, idle_seconds=0)
        report = footprint.execute(args, self.work)
        self.assertEqual(report['large_file']['rows'], 4)
        self.assertGreater(report['server']['median_idle_rss_bytes'], 0)
        self.assertEqual(len(report['startup']['samples']), 2)


if __name__ == '__main__':
    unittest.main()
