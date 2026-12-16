# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `docs/hop-pain-points.md` / `docs/hop-pain-points.ja.md`: recurring problems in Apache Hop's issue tracker (4,019 issues, 13 categories, with links) and how Hoppin addresses each ([#11])
- Roadmap items marked “(Hop pain point)” across 0.1.0–1.0.0: locale-independent data and exact decimals, one null rule, encoding honoured by every reader, quoted identifiers and stage handling for Snowflake, secrets handling, variable precedence and `hoppin vars`, exit codes, Docker and logging for production ([#11])

## [0.0.3] - 2026-12-16

Safety fixes for the period replace plan, ahead of real Snowflake execution.

### Added

- `--allow-delete-all`: a run that would only delete data (every selected month has no file, with `--on-missing delete`) now requires this flag ([#9])
- `--skip-unrecognized`: ignore input files whose name has no `YYYYMM` month ([#9])
- `0.6.0` on the roadmap: load strategies (Append, Replace, Period Replace, Upsert, Merge), incremental sync and schema evolution ([#9])

### Changed

- Releases no longer need a manual tag: merging a version bump to `main` makes the release workflow test on 3 OS, create the `v<version>` tag, publish to crates.io and create the GitHub Release ([#9])
- The default run id (`--load-id`) is now unique per run (`hoppin-<periods>-<UTC time>-<random>`), so the stage table and load history never collide between runs ([#9])
- `ROADMAP.md` / `ROADMAP_ja.md` updated to the released state ([#9])

### Fixed

- A file whose month can't be read from its name is no longer treated like a missing month, which could have deleted that month's rows; the run stops instead, and always stops when no input file has a readable month ([#9])
- The same file given twice (including different spellings of the same path) is loaded once instead of being counted twice ([#9])
- Plan generation fails when the period column is not among the loaded columns ([#9])

## [0.0.2] - 2026-12-16

First published release (`hoppin` (CLI, `cargo install hoppin`), `hoppin-core`, `hoppin-snowflake` on crates.io). Early development: the period replace plan is a dry run only; CSV / Excel reading and Snowflake execution are not implemented yet.

### Added

- Release workflow: pushing a `v*` tag runs the tests on Linux / macOS / Windows, then publishes the crates to crates.io and creates a GitHub Release ([#7])
- Rust workspace with stub crates: `hoppin-core`, `-engine`, `-hop`, `-excel`, `-csv`, `-encoding`, `-snowflake`, `-server`, `-cli` (`hoppin` binary), `-python` ([#1])
- Repository layout: `web/`, `benchmarks/`, `fixtures/`, `docs/`, `context.md`; Apache-2.0 license ([#1])
- GitHub Actions CI: fmt + clippy on Linux, tests on Linux / macOS / Windows ([#1])
- Period replace plan for Snowflake loads (Quick Import): `hoppin replace-plan` dry run with `--period` (month, year, `this-month`, `last-month`, `last-N-months`, `this-year`, `last-year`), `--tz-offset`, `--month-column` / `--date-column`, and `--on-missing skip|error|delete` for months without files ([#2])
- English `README.md` and Japanese `README_ja.md` ([#3])
- `ROADMAP.md` (English) and `ROADMAP_ja.md` ([#5])
- Success / failure webhook notifications: `--notify`, `--notify-success`, `--notify-failure`; JSON payload with a Slack / Teams compatible `text` field; up to 3 retries, URL redacted in logs, never affects the job result; `hoppin notify-test` ([#4])
- `--same-month all|error`: several files for one month (e.g. one per store) are loaded together by default, or stop the run ([#7])
- SQL generation regression tests (golden files) with Japanese, Simplified and Traditional Chinese identifiers; time-zone month-boundary tests ([#7])

### Changed

- Roadmap reordered: 0.0.2 fixes → 0.1.0 CSV and encodings → 0.2.0 Excel and Snowflake execution (first usable release) → 0.3.0 Python → 0.4.0 Web UI → 0.5.0+ Hop compatibility; benchmark targets added ([#6])
- README and roadmap now position Hoppin as a CJK-first ETL tool; Korean encodings (EUC-KR / CP949) added to the 0.1.0 plan; Korean added as a UI language (`Locale::Ko`) ([#6])
- Relative periods (`this-month`, …) now use this computer's time zone by default instead of UTC; `--tz-offset` / `HOPPIN_TZ_OFFSET` still override it ([#7])
- Removed unused dependencies between stub crates ([#7])

### Fixed

- `--on-missing delete`: months with no file are now deleted without being required in the stage checks, so the run no longer aborts; a run where every month is cleared skips the stage entirely. Cleared months are recorded in the new `cleared_periods` history column ([#7])

[Unreleased]: https://github.com/kent-tokyo/hoppin/compare/v0.0.3...HEAD
[0.0.3]: https://github.com/kent-tokyo/hoppin/releases/tag/v0.0.3
[0.0.2]: https://github.com/kent-tokyo/hoppin/releases/tag/v0.0.2
[#1]: https://github.com/kent-tokyo/hoppin/pull/1
[#2]: https://github.com/kent-tokyo/hoppin/pull/2
[#3]: https://github.com/kent-tokyo/hoppin/pull/3
[#4]: https://github.com/kent-tokyo/hoppin/pull/4
[#5]: https://github.com/kent-tokyo/hoppin/pull/5
[#6]: https://github.com/kent-tokyo/hoppin/pull/6
[#7]: https://github.com/kent-tokyo/hoppin/pull/7
[#9]: https://github.com/kent-tokyo/hoppin/pull/9
[#11]: https://github.com/kent-tokyo/hoppin/pull/11
