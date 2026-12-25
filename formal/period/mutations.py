#!/usr/bin/env python3
"""Run selected regressions against temporary source mutations in a clean checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
CASES = [
    ("crates/hoppin-core/src/period.rs", "previous(m) == *last", "previous(m) != *last", "--test", "period_ranges"),
    ("crates/hoppin-core/src/period.rs", "(1..=12)\n            .map(|month|", "(1..12)\n            .map(|month|", "--test", "period_ranges"),
    ("crates/hoppin-core/src/period.rs", "date_of_days(days_from_civil(year, month, day) + 1)", "date_of_days(days_from_civil(year, month, day) + 2)", "--test", "period_ranges"),
    ("crates/hoppin-core/src/sql/plan/shared.rs", "AND {col} < '{y1:04}-{m1:02}-{d1:02}'", "AND {col} <= '{y1:04}-{m1:02}-{d1:02}'", "--lib", "sql::plan::tests::single_days_on_a_date_column"),
]

for relative, original, mutated, kind, test in CASES:
    path = ROOT / relative
    source = path.read_text()
    if source.count(original) != 1:
        sys.exit(f"Mutation anchor is missing or ambiguous: {relative}: {original}")
    try:
        path.write_text(source.replace(original, mutated))
        result = subprocess.run(
            ["cargo", "test", "-p", "hoppin-core", kind, test, "--offline"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source)
    if result.returncode == 0 or "test result: FAILED" not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected by a failing test: {original}")
    print(f"Detected: {original}")
