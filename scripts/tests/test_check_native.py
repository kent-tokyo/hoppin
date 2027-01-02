import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import check_native


class CheckNative(unittest.TestCase):
    def test_names_the_crates_that_use_a_builder(self):
        tree = '\n'.join([
            '0hoppin v0.1.0 (/src)',
            '1aws-lc-sys v0.48.0',
            '2cmake v0.1.58',
            '3cc v1.14.0',
            '1serde v1.0.0',
            '1zstd-sys v2.2.0+zstd.1.6.0',
            '2cc v1.14.0 (*)',
            '1serde v1.0.0 (*)',
        ])
        self.assertEqual(check_native.native(tree), {'aws-lc-sys', 'zstd-sys'})

    def test_reports_new_gone_and_library_crates(self):
        everything = check_native.ALLOWED - {'zstd-sys'} | {'openssl-sys'}
        found = check_native.problems(everything, {'': set(), 'csv': {'libsqlite3-sys'}})
        self.assertEqual(len(found), 3)
        self.assertIn('openssl-sys', found[0])
        self.assertIn('zstd-sys', found[1])
        self.assertIn('"csv"', found[2])
        self.assertEqual(check_native.problems(set(check_native.ALLOWED), {'csv': set()}), [])


if __name__ == '__main__':
    unittest.main()
