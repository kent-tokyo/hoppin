# Period verification

Run `formal/period/run.sh` with Rust and elan installed. The toolchain is
pinned by `lean-toolchain` and is only used for development and CI.

`Period.lean` proves facts about integer period ordinals, including adjacency,
gaps, half-open intervals, permutation, duplicates and year expansion. Its
calendar mapping is an assumption: it does not prove Gregorian date arithmetic,
SQL dialect semantics, transaction behavior, or the Rust implementation.

`period_formal_cases` emits the intervals returned by Rust for all 16,384
subsets of 14 selected dates around leap-day and year boundaries. `Check.lean`
independently checks membership at the selected dates and each emitted boundary
and its neighbours against fixed day ordinals. The Rust integration test also
probes every day in 2023–2026, checks year expansion, and checks 10,000 month
selections. These comparisons cover the given corpus, not all dates or every
possible selection. The ordinal constants use days since 1970 plus 100,000.

`python3 formal/period/mutations.py` temporarily injects four regressions in
the Rust source and requires the relevant Rust tests to fail. Run it in a
disposable checkout without concurrent edits. It restores the source after
each attempt and does not treat compilation errors as detected regressions.
