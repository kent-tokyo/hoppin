import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("kettle_coverage_report", Path(__file__).parents[1] / "kettle_coverage_report.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class KettleCoverageTest(unittest.TestCase):
    def test_rates_include_unreadable_and_manifest_hashes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            corpus = root / "corpus"
            corpus.mkdir()
            (corpus / "a.ktr").write_bytes(b"good")
            (corpus / "b.kjb").write_bytes(b"bad")
            binary = root / "hoppin"
            binary.touch()
            payload = {"files": [{"path": "a.ktr", "status": "importable_with_notes"}, {"path": "b.kjb", "status": "unreadable"}]}
            with patch.object(module.subprocess, "run") as run:
                run.return_value.stdout = json.dumps(payload)
                report, manifest, summary = module.generate(binary, corpus, "source-rev", "build-rev")
            self.assertEqual(report, payload)
            self.assertEqual(summary["importable_all_rate"], 0.5)
            self.assertEqual(summary["importable_parsed_rate"], 1.0)
            self.assertEqual(summary["warning_free_all_rate"], 0.0)
            self.assertEqual(manifest[0]["sha256"], hashlib.sha256(b"good").hexdigest())
            self.assertEqual(summary["assessment"], "trial_conversion_not_execution")
            self.assertEqual(run.call_args.args[0][1:4], ["kettle", "analyze", "--json"])

    def test_rejects_missing_and_escaping_paths(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            corpus = root / "corpus"
            corpus.mkdir()
            (corpus / "a.ktr").write_text("data")
            binary = root / "hoppin"
            binary.touch()
            with patch.object(module.subprocess, "run") as run:
                run.return_value.stdout = json.dumps({"files": []})
                with self.assertRaisesRegex(ValueError, "differs from corpus"):
                    module.generate(binary, corpus, "r", "h")
                run.return_value.stdout = json.dumps({"files": [{"path": "../escape.ktr", "status": "importable"}]})
                with self.assertRaisesRegex(ValueError, "unsafe path"):
                    module.generate(binary, corpus, "r", "h")


if __name__ == "__main__":
    unittest.main()
