# hoppin-encoding

Detect and convert the text encodings found in multilingual business files. Part of the [Hoppin](https://crates.io/crates/hoppin) ETL tool.

- Handle UTF-8, UTF-16, and legacy encodings: Shift_JIS (CP932), EUC-JP, GBK, GB18030, Big5, EUC-KR (CP949), and the Windows and ISO code pages used in Europe.
- Decode incrementally and report invalid byte offsets or unmappable output characters.
- Flag likely mojibake and optionally normalize full-width and half-width forms.

[Rust API documentation](https://docs.rs/hoppin-encoding) · [CLI text conversion examples](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
