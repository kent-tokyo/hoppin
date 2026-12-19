# Shared S3 stage comparison, 10 million rows, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main `997c8543d381620f54b9459c6e0acb0179a942b8`. Hop 2.20.0 used
OpenJDK 21 and Snowflake JDBC 4.4.2. Both used the same S3 bucket and named
external stage, split files at 500,000 rows, and replaced the same period of
the same target. The input repeats the same 100,000 Japanese CSV rows 100
times, making it highly compressible. The JSON contains input SHA-256, all
individual timings, order, and sampled memory values.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop S3 VFS + COPY | 34.560 | 523,419,648 bytes |
| Hoppin | 16.938 | 68,272,128 bytes |

One warmup and five measured runs per variant were interleaved. All three
columns and duplicate counts were compared after every run. This validates
the outputs for this input but does not establish equivalence for all inputs
or failures. Both paths also passed the separate eight-row CSV edge fixture.

Hop starts separate processes to output, copy, and validate/replace, computes
a file hash separately, and uses a different history schema. Hoppin uses one
process and records its own fingerprint. SQL checks, failure behavior and
startup are not identical, and the Java driver attempted cloud metadata probes
on this host. The timings therefore compare these specific workflows, not
fully equivalent implementations. RSS was sampled every 50 ms over the process
tree, may miss short peaks, and may count shared pages more than once. Machine
load was not physically isolated and warehouse credit use was not measured.
