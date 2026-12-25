#!/usr/bin/env python3
"""Check real SQLite execution against temporary planner regressions."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
PATH = ROOT / "crates/hoppin-core/src/sql/plan/replace.rs"
CASES = [
    ('format!("DELETE FROM {table} WHERE {in_deleted}")', 'format!("DELETE FROM {table} WHERE 1=1 /* {in_deleted} */")'),
    ('"INSERT INTO {table} ({cols})\\n  SELECT {cols} FROM {stage}"\n        )));\n        // Reconcile', '"INSERT INTO {table} ({cols})\\n  SELECT DISTINCT {cols} FROM {stage}"\n        )));\n        // Reconcile'),
]
for before, after in CASES:
    source = PATH.read_text()
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {before}")
    try:
        PATH.write_text(source.replace(before, after))
        result = subprocess.run(
            ["cargo", "test", "-p", "hoppin-db", "--test", "live", "formal_replace_multiset_and_rerun", "--offline"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        PATH.write_text(source)
    if result.returncode == 0 or "test result: FAILED" not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected by a failing test: {before}")
    print(f"Detected: {before}", flush=True)
