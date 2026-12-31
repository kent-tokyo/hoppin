# Kani

[Kani](https://github.com/model-checking/kani) checks the Rust code itself,
not a model of it: a proof runs a function with every value its inputs can
have, and fails on a panic, an overflow, a read out of bounds or a broken
assertion. The proofs are next to the unit tests, in `crates/*/tests/kani/`,
and are compiled only by Kani.

| Proofs | Code | What holds | For |
|---|---|---|---|
| [date](../../crates/hoppin-core/tests/kani/date.rs) | `hoppin-core/src/date.rs` | `YYYY-MM-DD` reads back as the same date; anything else in that shape is refused | every date up to year 9999, any 10 bytes |
| [period](../../crates/hoppin-core/tests/kani/period.rs) | `hoppin-core/src/period.rs` | Day numbers follow the calendar and turn back into their dates; going back some months is exact; dates and periods agree on which days exist | every day of the years 1 to 9999, up to 1,200 months |
| [number](../../crates/hoppin-core/tests/kani/number.rs) | `hoppin-core/src/number.rs` | Adding to a total never overflows, and a refused number changes nothing; with two decimals the total is the exact sum | any 128-bit total, scales 0 to 30 |
| [change](../../crates/hoppin-core/tests/kani/change.rs) | `hoppin-core/src/sql/change.rs` | The change `--max-change` compares keeps its direction and never overflows | any two 64-bit values |
| [lines](../../crates/hoppin-csv/tests/kani/lines.rs) | `hoppin-csv/src/lines.rs` | The rewriter for `quoted-empty` and `blank-row-columns` sees the same quoted values as a model of the CSV parser | any line of up to 6 bytes |
| [wide](../../crates/hoppin-engine/tests/kani/wide.rs) | `hoppin-engine/src/wide.rs` | Cutting and rounding 38-digit values never overflows; midpoint rules, floor and ceiling pick the right neighbour; the short cut for adding gives the exact sum | any 128-bit value and any number of places |
| [sql_sum](../../crates/hoppin-engine/tests/kani/sql_sum.rs) | `hoppin-engine/src/sql_step/values.rs` | A `SUM` that outgrows 128 bits carries over without losing anything | any two 128-bit values |
| [cell](../../crates/hoppin-excel/tests/kani/cell.rs) | `hoppin-excel/src/cell.rs` | An Excel serial number is a real date and time up to 9999, or refused | any 64-bit float, both date systems |
| [xlsbfix](../../crates/hoppin-excel/tests/kani/xlsbfix.rs) | `hoppin-excel/src/xlsbfix.rs` | A record size reads back as written | sizes below 2^28 |

The first run found three bugs: quotes after a lone `\r` were missed, a
workbook in the 1904 date system could give dates past the year 9999, and the
smallest 64-bit total overflowed in `--max-change`.

## Limits

- Lines longer than 6 bytes and the CSV parser itself are left to the
  ordinary tests.
- Functions that build or search strings (`parse_number`, the other date
  forms, whole workbook records) took too long. A proof works best on a small
  function over numbers or fixed bytes, so arithmetic is split out where it
  matters (`DecimalTotal::add_units`, `parse_iso`).
- Proving that a rounded value times its step, plus what was cut, gives the
  value back took over 150 seconds, so that is left to the tests.
- Kani uses its own Rust toolchain, not the one releases are built with.

## Run

```sh
cargo install --locked kani-verifier --version 0.69.0 && cargo kani setup
formal/kani/run.sh                                  # all, about 5 minutes
cargo kani -p hoppin-core --harness a_total_is      # one
```

CI runs them weekly and when a proof changes (`formal-kani.yml`).
