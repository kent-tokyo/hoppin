#!/usr/bin/env python3
"""Check missing-period regressions in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
CLI = "crates/hoppin-cli/src/replace_plan.rs"
SNOWFLAKE = "crates/hoppin-snowflake/src/replace.rs"
CASES = [
    (CLI, ".filter(|m| !missing.contains(m)),\n            ),\n            missing.clone(),",
     ".filter(|m| missing.contains(m)),\n            ),\n            missing.clone(),"),
    (CLI, "),\n            missing.clone(),\n        ),\n        OnMissing::Delete", "),\n            Vec::new(),\n        ),\n        OnMissing::Delete"),
    (CLI, "let cleared = if a.on_missing == OnMissing::Delete {\n        missing.clone()", "let cleared = if a.on_missing == OnMissing::Delete {\n        Vec::<Period>::new()"),
    (SNOWFLAKE, ".chain(meta.cleared.iter().copied()),", ".chain(meta.cleared.iter().copied())\n            .chain([Period::month(2027, 1).unwrap()]),"),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text()
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after))
        result = subprocess.run(
            ["cargo", "test", "-p", "hoppin", "--bin", "hoppin", "missing_policy_matrix", "--offline"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source)
    if result.returncode == 0 or "test result: FAILED" not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected by a failing test: {before}")
    print(f"Detected: {relative}: {before.splitlines()[0]}", flush=True)
