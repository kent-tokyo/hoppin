# Snowflake comparison runner

`compare.py` runs each configured command in a seeded initial order that rotates between
rounds. It verifies the destination after every invocation, including warmups,
and stops on the first failure. It records the input SHA-256, individual
wall-clock times and their median in JSON. Run with Python 3.

```sh
python3 benchmarks/snowflake/compare.py benchmark-config.json --output result.json
```

The configuration contains an input path and at least two variants. Each
command and verifier is an array of executable arguments, without shell
expansion. Set connection credentials in the environment, not in this file.
The input path is hashed for identification. Include the same path in each
command where needed. The runner measures process startup through process exit.
The verifier runs outside that interval.

```json
{
  "input": "/path/to/input.csv",
  "variants": [
    {"name": "hoppin", "command": ["/path/to/hoppin-run"], "verify": ["/path/to/verify-hoppin"]},
    {"name": "hop", "command": ["/path/to/hop-run"], "verify": ["/path/to/verify-hop"]}
  ]
}
```

The verifier must exit nonzero on any mismatch. It should validate row counts,
values, totals and the preservation of unaffected periods. Commands must have
matching load and transaction semantics before their timings are presented as
an equivalent comparison. Record product versions, warehouse settings and
pipeline configuration alongside results. The runner cannot itself establish
that commands have equivalent semantics or measure peak memory, phase timings,
network isolation or credit usage.

`hoppin replace --execute --profile --profile-output profile.json` emits
client-observed connection time, preflight SQL time, plan wall time, cumulative COPY calls,
query calls, other SQL calls, and the call count. Durations are nanoseconds.
SQL timings include network and server wait, and do not include connection
setup. The plan wall time includes loading, compression, transfer, checks and
other plan steps. The report does not capture peak memory or CPU time. `source_read_calls`
accumulates row retrieval time including decoding, parsing, hashing and source
transformations. `upload_wait` records time blocked joining upload workers,
not total transfer time. `upload_worker_calls` sums the elapsed time inside
upload workers, including client setup, file reads and network transfer.
Workers can overlap. `compression_worker_calls` sums worker time spent in
gzip writes, finalization and file synchronization, excluding waiting for input.
Compressed byte and file counts are also reported.
Work may overlap, so these values cannot be added to obtain wall time. Per-row
timing has overhead and is enabled only with profiling. Profiling output is
best-effort and a write failure does not change the load outcome.
