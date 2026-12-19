# Shared S3 stage comparison with CSV fixes, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main `997c8543d381620f54b9459c6e0acb0179a942b8`. Hop 2.20.0 used
OpenJDK 21 and Snowflake JDBC 4.4.2. Both wrote to the same S3 bucket and
Snowflake external stage, split at 500,000 rows, and replaced the same period
of the same target. Input was one million distinct UTF-8 rows generated with
seed 20261219. The accompanying JSON contains all measurements and the input
SHA-256. Each variant ran one warmup and five measured runs in rotating order.
All three columns and duplicate counts were compared after each run.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop S3 VFS + COPY | 14.233 | 513,982,464 bytes |
| Hoppin | 7.830 | 57,032,704 bytes |

Hop enables quoted embedded newlines, forces CSV enclosure, and configures the
default NULL tokens for Snowflake COPY. Both variants also loaded the eight-row
`edge_202612.csv` fixture and produced identical rows, including commas,
quotes, embedded newline, Japanese text and default NULL markers. This fixture
is not a general proof of CSV or failure equivalence.

Hop uses three processes to output, copy, and validate/replace; Hoppin uses one.
Hop hashes its input separately and records a different history schema, while
Hoppin records its own fingerprint. Validation and failure behavior differ.
The Java driver also attempted cloud metadata probes on this host. Thus the
result compares these workflows with the same stage, not fully identical
implementations. RSS is sampled every 50 ms over process trees, may miss short
peaks, and may count shared pages more than once. Machine load was not
physically isolated and Snowflake credit consumption was not measured.
