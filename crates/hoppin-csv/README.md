# hoppin-csv

A streaming CSV and TSV reader and writer for business files, part of the [Hoppin](https://crates.io/crates/hoppin) ETL tool. Files are read without loading them whole into memory.

- Detect the text encoding (UTF-8, Shift_JIS, GB18030, Big5, and more), delimiter, and header, or supply them explicitly.
- Inspect samples and infer column types. Malformed rows carry a line number and a reason.
- Pure Rust, dependencies included: no C compiler or system library is needed.
- Write delimited output with the required text encoding.

[Rust API documentation](https://docs.rs/hoppin-csv) · [CLI inspection and conversion examples](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
