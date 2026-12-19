# Hoppin 10-million-row profile, 2026-12-19

One profiled run, Apple M4 with 16 GB, Snowflake AWS Tokyo X-Small, using the
same repeated-row CSV as `results-shared-s3-10m-2026-12-19.md`. The binary
was built from `997c854`; the current main at measurement time was `300a185`
and differed only in roadmap documents. The load succeeded with 10,000,000
rows. Profiling adds per-row timing overhead, so compare performance using the
separate unprofiled repeated-run measurements.

| Metric | Elapsed seconds |
| --- | ---: |
| Connection | 0.445 |
| Preflight SQL | 0.884 |
| Plan wall time | 16.025 |
| COPY calls | 5.597 |
| Other SQL calls | 5.431 |
| Query calls | 1.059 |
| Source row retrieval calls | 1.022 |
| Upload worker calls | 4.644 |
| Waiting for upload workers | 0.472 |
| Compression worker calls | 0.387 |

Twenty gzip files totalled 40,986,280 bytes. SQL calls include network and
server wait; upload calls include client setup and file reading; compression
includes file writes and finalization. Worker durations can overlap one
another and other work, so these numbers must not be summed. This single run
suggests investigating Snowflake COPY and SQL round trips alongside local
processing. It does not establish a lower bound or predict performance for
other inputs, hardware, warehouses or networks.
