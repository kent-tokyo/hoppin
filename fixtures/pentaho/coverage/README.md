# Pentaho coverage snapshot

Measured on 2026-12-26 with Hoppin commit `82f2c66` and the Pentaho
`pentaho-kettle` repository at `a28dd01706f950f1bf446b5f6a204f90456a3122`.
The corpus contains all 406 tracked `.ktr` and `.kjb` paths from that commit,
including deliberately malformed and partial test fixtures, not a curated set
of production jobs. Only those files were checked out. Other assets, shared
objects and external connections were not supplied, so some dependencies may
be unavailable and the results do not represent a full Pentaho installation.

The trial-conversion assessment counted 150 importable with notes, 254 not
importable, and 2 unreadable. The two unreadable fixtures include a deliberately
broken XML job and an XML fragment whose root is `<step>`. The all-files rate
is 150/406 (36.95%); among the 404 parsed files it is 150/404 (37.13%). The
2026-12-19 snapshot (commit `603e8a7`, corpus `d3007b0a`) converted 32. These
numbers are for this particular snapshot and checkout scope. Importability is
not execution, and no result comparison with Pentaho was performed.

`manifest.json` records the exact paths, hashes, and file statuses;
`summary.json` records the counts and both denominators. To reproduce, obtain
that commit, check out the tracked KTR/KJB files only with their relative
paths intact, build Hoppin at the stated commit, and run
`scripts/kettle_coverage_report.py` as described in
[the report guide](../../../docs/compatibility-reports.md). Compare manifests
before comparing rates. Do not use these numbers as a proxy for customer assets.
