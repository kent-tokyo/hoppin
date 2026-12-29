# Decimals

Numbers are keyed and compared by their text, digit by digit
(`canonical` in `crates/hoppin-core/src/sql/coerce.rs`, `decimal_cmp` in
`crates/hoppin-engine/src/expr.rs`).

`canon_eq_iff` proves that two numbers of any length get the same normal form
exactly when they are the same number. `Check.lean` compares Rust's normal
form and order with the model on 20,000 pairs.

Not covered: arithmetic, parsing business formats (tests), binary floats.

```sh
formal/decimal/run.sh
python3 formal/decimal/mutations.py   # injected bugs must be caught
```
