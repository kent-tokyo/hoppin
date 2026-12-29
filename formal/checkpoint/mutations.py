#!/usr/bin/env python3
"""Check that checkpoint regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
CHECKPOINT = "crates/hoppin-engine/src/checkpoint.rs"
# (file, text, replacement, what the failing output must say)
CASES = [
    # A saved NULL key: every value comes after it.
    (CHECKPOINT, 'None => (format!("{k} IS NOT NULL"), format!("{k} IS NULL")),',
     'None => (format!("{k} IS NULL"), format!("{k} IS NULL")),', "mismatched"),
    # Ties on the column must still look at the key.
    (CHECKPOINT, 'Some(k) => format!("({c} > {v} OR ({c} = {v} AND {k}))"),',
     'Some(k) => format!("({c} >= {v} OR ({c} = {v} AND {k}))"),', "mismatched"),
    (CHECKPOINT, "(Value::Null, _) => Ordering::Less,", "(Value::Null, _) => Ordering::Greater,",
     "mismatched"),
    # Only the database run sees these two.
    (CHECKPOINT, "exact_decimal_order(a, b).or_else(|| float_order(a, b))",
     "exact_decimal_order(a, b)", "arrived"),
    (CHECKPOINT, "                as_displayed(&ident(c))\n", "                ident(c)\n", "arrived"),
]
for relative, before, after, expected in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/checkpoint/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    if result.returncode == 0 or expected not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
