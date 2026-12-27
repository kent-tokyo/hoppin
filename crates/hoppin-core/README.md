# hoppin-core

The shared data model of the [Hoppin](https://crates.io/crates/hoppin) ETL tool: schemas, typed rows, and SQL load plans used by its readers, transforms, and outputs.

- Describe columns with [schemas and fields](https://docs.rs/hoppin-core/latest/hoppin_core/data/) and represent rows with typed values and source locations.
- Parse [dates and timestamps](https://docs.rs/hoppin-core/latest/hoppin_core/date/) and [formatted numbers](https://docs.rs/hoppin-core/latest/hoppin_core/number/), including Japanese-era dates and full-width digits.
- Select business periods and build SQL load plans for appending or replacing rows.

[Rust API documentation](https://docs.rs/hoppin-core) · [Period-based replacement guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/period-replace.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
