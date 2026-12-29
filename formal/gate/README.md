# Quality gate limits

The limit of a rate rule of `quality-gate`
(`crates/hoppin-engine/src/reliability/gate.rs`). The rate is rounded before
it is compared.

`fails_exactly` proves that the rule fails exactly when the true fraction is
past the limit, for limits of up to 9 decimal places. `Check.lean` compares
6,000 limits at and next to the true rate with Rust.

Not covered: limits with more decimal places, the other metrics and profile
comparisons (unit tests).

```sh
formal/gate/run.sh
python3 formal/gate/mutations.py   # injected bugs must be caught
```
