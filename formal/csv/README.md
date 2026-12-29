# CSV round trip

Rows written by `LineEncoder` (`crates/hoppin-csv/src/write.rs`) and read
back by `CsvReader`.

`decode_encode` proves that reading what was written gives the same rows,
for any characters in the fields and any delimiter that is no quote or line
break. `Check.lean` compares Rust's bytes and the model on 10,000 files.

Not covered: an empty value and NULL are written alike (set a NULL text to
tell them apart), other encodings, a byte order mark at the start of the
first value, and Hop's output settings without quoting.

```sh
formal/csv/run.sh
python3 formal/csv/mutations.py   # injected bugs must be caught
```
