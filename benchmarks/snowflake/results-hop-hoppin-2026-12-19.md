# Snowflake comparison, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main at c5e3a48 with #198 and #202 applied. Hop 2.20.0 used OpenJDK 21
and Snowflake JDBC 4.4.2. The input was generated with `generate.py`, seed
20261219, one million distinct UTF-8 rows. Its SHA-256 is in the accompanying
JSON. Both variants used the same source and target, ran in alternating order
with one warmup and five measured runs each, and were checked after each run
by comparing all period, description and amount values with their duplicate
counts against the Hop staging table.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop | 16.236 | 518,733,824 bytes |
| Hoppin | 7.378 | 58,245,120 bytes |

Hop ran the staging pipeline, a separate Java process that hashes the input,
validates rows and sum, performs transactional replacement, and records a
benchmark history row. Hoppin loaded via an S3 external stage, validated and
recorded its own history and fingerprint. Hop used the Snowflake user stage,
a different history schema and checks, and incurred startup and JDBC cloud
metadata probe time in two Java processes. Hoppin used one process. Thus this
is an end-to-end comparison of these specific configurations, not a
same-semantics or same-storage speed ratio. Both produce the same rows, which
is narrower than proving equal failure and audit behavior. RSS was sampled at
50 ms over the process tree, can miss short peaks, and may double-count shared
pages. Physical machine isolation and warehouse credits were not measured.
