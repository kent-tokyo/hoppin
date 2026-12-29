# Grouping and join keys

Rows are grouped, joined, looked up and deduplicated by one text made from
their values (`key_text`, `crates/hoppin-engine/src/blocking/sort.rs`).

```sh
formal/keys/run.sh                  # proof and comparison with Rust
python3 formal/keys/mutations.py    # injected bugs must be caught
```

`encode_injective` proves that two different lists of values never make the
same text, whatever characters the values hold. `Check.lean` compares the
model with more than 10,000 keys Rust made.

Not covered: how a number is written before it goes into the key (`1`, `1.0`
and `1.00` are one value; unit tests), and hash or spill behaviour.
