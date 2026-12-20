# Missing-period verification

`formal/missing/run.sh` proves the policy model with Lean 4 and compares it
with the actual CLI `prepare` function for all 64 file-presence subsets of a
six-month request and each of the three missing-file policies. The fixture also
includes a recognizable file outside the requested period. The test covers the
all-missing case with `--allow-delete-all` and the no-op skip case.

The theorems describe the decision for a period under a request-wide missing
flag. They prove the abstract policy, not the Rust implementation. The comparison
covers a finite corpus of CLI plans, not SQL execution, file content validation,
or database transaction behavior. An error result cannot modify the target as
part of this plan. The separate checks that precede plan generation may reject
additional inputs.

`python3 formal/missing/mutations.py` checks four deliberate regressions in
the CLI and Snowflake planner. Run it only in a disposable checkout without
concurrent edits. It restores source files after each attempt.
