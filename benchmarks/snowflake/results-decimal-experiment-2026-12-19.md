# Canonical decimal fast-path experiment, 2026-12-19

A local experiment skipped the replacement-string allocation when a summed
value was already a canonical decimal. Noncanonical values still used the
existing parser. An exhaustive short-string test checked that accepted fast
path values were unchanged by that parser, and the Snowflake crate tests passed.

Apple M4, 16 GB, Snowflake AWS Tokyo X-Small. Both variants used the same
10-million-row repeated CSV and the same external S3 stage. The baseline was
built from `997c854`; the experiment used `300a185`, which differed only in
roadmap documents before the experiment. Each had one warmup and five measured
runs in rotating order. Every output was checked against the same reference
stage as a multiset. The accompanying JSON records the input hash, order,
individual times and 50 ms sampled process-tree RSS.

| Variant | Median seconds | Median sampled RSS |
| --- | ---: | ---: |
| Baseline | 16.535 | 67,239,936 bytes |
| Decimal fast path | 16.554 | 66,977,792 bytes |

The observed difference is smaller than the run-to-run variation. This
experiment does not show an end-to-end speedup and was not submitted as a
product change. The input is highly compressible, the machine was not
physically isolated, and RSS sampling can miss short peaks or double-count
shared pages. Results do not establish performance for other inputs.
