import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

PATH = Path(__file__).with_name("compare_projection.py")
spec = importlib.util.spec_from_file_location("compare_projection", PATH)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class ProjectionBenchmarkTests(unittest.TestCase):
    def test_s3_path_validation(self):
        self.assertEqual(module.s3_location("s3://bucket/folder/sub"), ("bucket", "folder/sub"))
        for value in ("https://bucket/x", "s3://bucket/../other", "s3://bucket/x?token=a", "s3://Bucket/x"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                module.s3_location(value)

    def test_existing_result_is_not_overwritten(self):
        with tempfile.TemporaryDirectory() as directory:
            result = Path(directory) / "results.json"
            result.write_text("keep me", encoding="utf-8")
            env = os.environ.copy()
            for name in ("ACCOUNT", "USER", "PRIVATE_KEY_PATH", "ROLE", "WAREHOUSE", "DATABASE", "SCHEMA"):
                env["HOPPIN_SNOWFLAKE_" + name] = "test"
            command = [sys.executable, str(PATH), "--binary", sys.executable, "--java", sys.executable,
                       "--jdbc-classpath", "unused", "--stage", "@DB.PUBLIC.S", "--s3-url", "s3://bucket",
                       "--output", str(result)]
            proc = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(result.read_text(encoding="utf-8"), "keep me")


if __name__ == "__main__":
    unittest.main()
