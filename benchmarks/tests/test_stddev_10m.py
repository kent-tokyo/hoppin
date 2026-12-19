import importlib.util
import math
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location("stddev_10m", Path(__file__).parents[1] / "stddev_10m.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class StandardDeviationReferenceTest(unittest.TestCase):
    def test_small_closed_form(self):
        population, sample = module.reference(2)
        self.assertEqual(population, 0.5)
        self.assertAlmostEqual(sample, math.sqrt(0.5))

    def test_degenerate_sample_rejected(self):
        with self.assertRaises(ValueError):
            module.reference(1)


if __name__ == "__main__":
    unittest.main()
