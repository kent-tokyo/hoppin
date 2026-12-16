# Hoppin Roadmap

English | [日本語](ROADMAP_ja.md)

Goal: open existing Apache Hop files in Hoppin, read Japanese Excel files, and load them quickly into Japanese-named Snowflake tables.
The first milestone is **0.2.0**, which should be usable for real business trials.

## Phases

| Phase | Version | Scope | Estimate |
|---|---|---|---:|
| 0 | Prep | Hop analysis, performance baselines, Snowflake connection check | 2 weeks |
| 1 | 0.1.0 | Rust engine, CSV, basic HPL compatibility, web foundation | 3–4 weeks |
| 2 | 0.2.0 | Excel, i18n, Snowflake, Quick Import | 4–5 weeks |
| 3 | 0.3.0 | Python bindings, data transforms, saved jobs | 3–4 weeks |
| 4 | 0.4.0 | Hop project migration, HWF compatibility | 5–7 weeks |
| 5 | 0.5.0 | Visual editor, preview | 4–5 weeks |
| 6 | 0.9.0 | Performance, footprint, failure recovery, distribution | 4–6 weeks |
| 7 | **1.0.0** | Business migration validation, GA release | 3–5 weeks |

Estimates assume one full-time developer (28–38 weeks), without AI-assisted speedups.

### 0.2.0 Quick Import

- Excel / CSV to Snowflake with minimal setup
- **Period replace** (monthly / yearly / relative periods such as `this-month,last-month`): reload only the selected months in one transaction, with checks before touching the target table. Months without a file are skipped by default (`--on-missing skip|error|delete`). See [docs/period-replace.ja.md](docs/period-replace.ja.md). Period detection and SQL planning (dry run) are implemented; the Snowflake connection is pending.
- **Success / failure webhook notifications** (Slack / Teams incoming webhooks, retries, URL masked in logs), shared by all jobs. In progress.

## Apache Hop compatibility

| Priority | Hop feature | Target |
|---|---|---|
| S | HPL file parsing | Phase 0–1 |
| S | CSV File Input | Phase 1 |
| S | Text File Input | Phase 1 |
| S | Microsoft Excel Input | Phase 2 |
| S | Snowflake Bulk Loader | Phase 1–2 |
| S | Select Values | Phase 1–3 |
| S | Filter Rows | Phase 3 |
| A | String Operations | Phase 3 |
| A | Variables / parameters | Phase 1–4 |
| A | HWF workflows | Phase 4 |
| A | DB connection metadata | Phase 4 |
| A | Error handling / branching | Phase 4 |
| A | Node layout / notes | Phase 5 |
| B | Saving back to Hop format | After 1.0 |

Unsupported steps are detected automatically and listed in a migration report.

## Performance targets

Targets before measurement; they will be adjusted after measuring Apache Hop in Phase 0. Baseline machine: Mac M4 / 16 GB.

| Metric | Target |
|---|---:|
| Server startup | ≤ 1 s |
| Idle memory | ≤ 80 MB |
| CSV throughput | ≥ 3× Hop |
| Excel throughput | ≥ 2× Hop |
| Snowflake bulk load | ≥ 1.3× Hop |
| Memory for a simple 10 GB CSV conversion | ≤ 512 MB |
| Time to start a routine file import | ≤ 30 s |
| Representative Hop jobs running unmodified | ≥ 80% |
| Result match for supported steps | 100% |
| Unintended character loss | 0 |
| Duplicate rows on re-run | 0 |

## First 10 working days

| Day | Task | Status |
|---|---|---|
| 1 | GitHub repository, Rust workspace, CI | Done |
| 2 | ja / en / zh test data, Hop samples | |
| 3 | Apache Hop benchmarks | |
| 4 | HPL parser prototype | |
| 5 | CSV, Excel and encoding prototypes | |
| 6 | Compare Snowflake connection methods | |
| 7 | Real loads into Japanese / Chinese tables | |
| 8 | Network failure and duplicate-load prevention | |
| 9 | Web UI prototype | |
| 10 | Finalize technology choices and the 0.1.0 plan | |
