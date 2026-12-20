# hoppin-encoding

Detect and convert the text encodings found in multilingual business files.

- Handle UTF-8, UTF-16, and legacy encodings such as CP932, GB18030, Big5, and CP949.
- Decode incrementally and report invalid byte offsets or unmappable output characters.
- Flag likely mojibake and optionally normalize full-width and half-width forms.

[Rust API documentation](https://docs.rs/hoppin-encoding) · [CLI text conversion examples](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
