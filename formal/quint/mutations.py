"""Break the resume code in ways the replay must notice, one at a time."""

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RECOVERY = "crates/hoppin-engine/src/recovery.rs"
WRITER = "crates/hoppin-engine/src/db_step/writer.rs"
# What the replay prints when a state differs, and when a step is impossible.
DIVERGED = "Specification and implementation states diverge"

CASES = [
    # The marker is saved in a transaction of its own, before the rows.
    (WRITER, "            begin + 1,\n", "            begin,\n"),
    # A second marker replaces the first instead of being refused.
    (WRITER, '"INSERT INTO hoppin_recovery_commits', '"INSERT OR REPLACE INTO hoppin_recovery_commits'),
    # ready.json is there before it is complete.
    (RECOVERY, 'dir.join("ready.json.tmp")', 'dir.join("ready.json")'),
    # A resume takes a run that was not finished saving.
    (RECOVERY, 'let bytes = std::fs::read(dir.join("ready.json"))',
     'let bytes = std::fs::read(dir.join("ready.json")).or_else(|_| std::fs::read(dir.join("ready.json.tmp")))'),
    # Every output shares one marker.
    (RECOVERY, 'let marker = format!("{}:{index}", run.run_id);',
     'let marker = format!("{}:{}", run.run_id, index * 0);'),
    # Losing the race for an output is reported as a failure.
    (RECOVERY, "            Err(error) => match committed_identity(url, marker) {",
     "            Err(error) => match Ok::<Option<String>, String>(None) {"),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/quint/run.sh", "replay"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    if result.returncode == 0 or DIVERGED not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before.strip()}", flush=True)
