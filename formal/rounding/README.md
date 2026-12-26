# Rounding verification

`formal/rounding/run.sh` proves a model of the rounding functions of
expressions with Lean 4 and compares it with what Hoppin answers.

Proved, for whole numbers of any size:

- a number that is already a multiple stays as it is
- `round`, `round_half_even` and `hop_round` are off by half a unit at most
- `round_down` never grows a number and `round_up` never shrinks it, both by
  less than one unit
- all but `hop_round` treat a negative number as its positive one
- a larger number never rounds to a smaller one

The comparison evaluates the five functions on about 370,000 decimal inputs,
with places from -22 to 4. It does not cover floating point inputs or other
functions, and it does not prove the Rust code.

`python3 formal/rounding/mutations.py` puts four mistakes into the Rust
source and requires the comparison to find each. Run it in a disposable
checkout.
