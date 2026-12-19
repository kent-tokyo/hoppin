# Migration coverage and dependency reports

These reports measure trial conversion, not successful execution or equivalent
output. Run them only on files whose contents you are permitted to analyze.
Keep the source corpus, revision and environment fixed when comparing results.

## Hop dependency impact

```sh
hoppin hop analyze --json /path/to/hop-project > /tmp/hop-analysis.json
python3 scripts/hop_dependency_impact.py /tmp/hop-analysis.json \
  --output /tmp/hop-impact.json --markdown /tmp/hop-impact.md
```

Each candidate is a blocked file with resolved incoming dependencies. Its
count is the number of distinct blocked ancestor files reachable through
resolved workflow references. Cycles terminate, are marked, and never count
the candidate as its own ancestor. The JSON includes direct parents, each
ancestor's other directly blocked children, local reasons and warnings, and
references whose target is not in the analysis. Rank is an upper bound on
potential impact, not the number of files that will become importable: local
failures, multiple blockers, missing or variable-dependent references, cycles,
unanalyzed pipeline-executor edges and later failures may prevent recovery.
Review the reasons and rerun the full analysis after implementing a change.

## Pentaho trial-conversion coverage

```sh
python3 scripts/kettle_coverage_report.py --hoppin target/debug/hoppin \
  --corpus /path/to/pentaho-corpus --corpus-revision COMMIT_OR_SNAPSHOT \
  --hoppin-revision "$(git rev-parse HEAD)" --output /tmp/pentaho-coverage
```

The output directory must not exist. `report.json` contains the CLI's per-file
assessment, `manifest.json` records each analyzed path, status and SHA-256 of
the input file (or null when an unreadable file cannot be hashed), and `summary.json` / `summary.md` separate all files from
successfully parsed files. Unreadable files remain in the all-files denominator;
empty denominators are null. The script verifies that the analyzer returned
exactly the KTR/KJB files in the tree and rejects duplicate or escaping paths.
Revision labels are supplied by the caller; record how the corpus was obtained
and verify the revisions before comparing. Additional configuration files,
shared connections and missing referenced files can affect the result. There is
no output equivalence or execution measurement in this report.
Reports can contain file paths, names and unresolved variable references;
review them before sharing.
