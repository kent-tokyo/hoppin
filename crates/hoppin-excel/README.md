# hoppin-excel

An Excel and OpenDocument spreadsheet reader for Rust, part of the [Hoppin](https://crates.io/crates/hoppin) ETL tool.

- Read XLSX, XLSM, XLSB, XLS, and ODS workbooks. Detect files exported as HTML, SpreadsheetML, or delimited text under an `.xls` extension.
- Stream XLSX and XLSB worksheet cells and infer table headers or use an explicit range.
- Pure Rust, dependencies included: no C compiler or system library is needed.
- Recognize date-formatted cells, including Japanese-era formats.

[Rust API documentation](https://docs.rs/hoppin-excel) · [Spreadsheet compatibility guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/excel-compat.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
