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

## v0.8.9 Hop corpus results

The corpus is pinned at Apache Hop revision `f7b464dbf123de6832f79dc0e53a0673066c9d51`. The v0.8.9 source imported 1,008 of 2,522 definitions. Against each of the v0.8.3 and v0.8.4 baselines, 82 previously importable definitions moved to Partial. Reasons include unsupported Text File Input types and formatting, unsupported Text File Output masks, and workflows that call those pipelines. The report keeps the old statuses and records the transitions.

In the fixed output cohort, 80 of 89 cases matched, and nine could not be run. Four cases that previously matched now stop at Text File Input validation. They are `0040-text-file-input-utf-bom` and the three `0074-select-values` cases for metadata, removal, and select/alter. Use a trial import and compare the results before migrating definitions that use these settings. These figures apply to the pinned public corpus.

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
