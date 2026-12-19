# Shared S3 stage comparison, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main at `997c8543d381620f54b9459c6e0acb0179a942b8`. Hop 2.20.0 used
OpenJDK 21 and Snowflake JDBC 4.4.2. Both used the same S3 bucket and named
Snowflake external stage and replaced the same target period. Input was one
million distinct UTF-8 rows generated with seed 20261219. The accompanying
JSON records the input SHA-256, every time, order and RSS sample.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop S3 VFS + COPY | 13.668 | 512,819,200 bytes |
| Hoppin | 8.026 | 56,983,552 bytes |

One warmup and five measured runs per variant were interleaved. After every
run, the stage and destination rows were compared as multisets across all
three columns, including duplicates and NULLs. Both used 500,000 rows per
output file and the same target table and warehouse. These checks establish
matching data for this input, not matching behavior for all inputs or failures.

The Hop path writes gzip CSV using S3 VFS, starts a Java process for COPY,
and another for validation, hash and transactional replacement. Hoppin uses a
single process and computes a Hoppin load fingerprint; Hop stores a source
hash in a separate, different history schema. SQL validation, CSV NULL and
escaping semantics, audit/failure behavior, and startup behavior are not
identical. The Java driver also attempted cloud metadata probes on this host.
The result compares these specific workflows using the same stage, not fully
identical implementations. RSS is sampled every 50 ms over the process tree,
can miss peaks, and may count shared pages more than once. Machine load was
not physically isolated and Snowflake credit consumption was not measured.

The Hop measurements above were taken before enabling embedded-newline input
and forced quoting in the S3 pipeline. Re-measure the current configuration
before using these numbers to describe it.
