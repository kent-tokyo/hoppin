#!/usr/bin/env python3
"""Check that access regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
USERS = "crates/hoppin-server/src/users.rs"
APPROVAL = "crates/hoppin-server/src/approval.rs"
CASES = [
    (USERS, "require_literal_separator: true,", "require_literal_separator: false,"),
    (USERS, "require_literal_leading_dot: true,", "require_literal_leading_dot: false,"),
    (USERS, "if can.run {", "if can.view {"),
    (USERS, "sum.trusted |= can.edit && r.trusted;", "sum.trusted |= r.trusted;"),
    (APPROVAL, ".is_some_and(|rest| rest.starts_with('/'))", ".is_some()"),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/access/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    if result.returncode == 0 or "mismatched" not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
