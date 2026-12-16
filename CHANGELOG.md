# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Rust workspace with stub crates: `hoppin-core`, `-engine`, `-hop`, `-excel`, `-csv`, `-encoding`, `-snowflake`, `-server`, `-cli` (`hoppin` binary), `-python` ([#1])
- Repository layout: `web/`, `benchmarks/`, `fixtures/`, `docs/`, `context.md`; Apache-2.0 license ([#1])
- GitHub Actions CI: fmt + clippy on Linux, tests on Linux / macOS / Windows ([#1])
- Period replace plan for Snowflake loads (Quick Import): `hoppin replace-plan` dry run with `--period` (month, year, `this-month`, `last-month`, `last-N-months`, `this-year`, `last-year`), `--tz-offset`, `--month-column` / `--date-column`, and `--on-missing skip|error|delete` for months without files ([#2])
- English `README.md` and Japanese `README_ja.md` ([#3])
- `ROADMAP.md` (English) and `ROADMAP_ja.md` ([#5])
- Success / failure webhook notifications: `--notify`, `--notify-success`, `--notify-failure`; JSON payload with a Slack / Teams compatible `text` field; up to 3 retries, URL redacted in logs, never affects the job result; `hoppin notify-test` ([#4])

### Changed

- Roadmap reordered: 0.0.2 fixes → 0.1.0 CSV and encodings → 0.2.0 Excel and Snowflake execution (first usable release) → 0.3.0 Python → 0.4.0 Web UI → 0.5.0+ Hop compatibility; benchmark targets added
- README and roadmap now position Hoppin as a CJK-first ETL tool; Korean encodings (EUC-KR / CP949) added to the 0.1.0 plan; Korean added as a UI language (`Locale::Ko`)

[Unreleased]: https://github.com/kent-tokyo/hoppin/commits/main
[#1]: https://github.com/kent-tokyo/hoppin/pull/1
[#2]: https://github.com/kent-tokyo/hoppin/pull/2
[#3]: https://github.com/kent-tokyo/hoppin/pull/3
[#4]: https://github.com/kent-tokyo/hoppin/pull/4
[#5]: https://github.com/kent-tokyo/hoppin/pull/5
