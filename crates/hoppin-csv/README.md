# hoppin-csv

Stream CSV and TSV business files through Hoppin without loading the whole file into memory.

- Detect the text encoding, delimiter, and header or supply them explicitly.
- Inspect samples and infer column types. Malformed rows carry a line number and a reason.
- Write delimited output with the required text encoding.

[Rust API documentation](https://docs.rs/hoppin-csv) · [CLI inspection and conversion examples](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
