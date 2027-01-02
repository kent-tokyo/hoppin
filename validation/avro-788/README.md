# Empty blocks in Avro object container files

A synthetic file with 100 records, an empty block and 200 more records produced
a successful CSV export containing only IDs 1 through 100. The same file
produced IDs 1 through 300 with the experimental reader change in this folder.

This reproduces [apache/avro-rs issue 788](https://github.com/apache/avro-rs/issues/788)
using a record with one int field, `id`, so the file can also go through
hoppin's `avro-input` and `csv-output` steps. The run used [hoppin 0.8.25](https://github.com/kent-tokyo/hoppin/commit/e486d3db5ccc8798484f1debed0402d5bc0628f2)
and apache-avro 0.23.0. The patch is for a separate copy of that crate.
Nothing in the workspace applies it automatically.

## Observations

[results.csv](results.csv) gives block counts, row counts and input SHA-256
digests. We compared the IDs in order for eight layouts under both the null
and raw Deflate codecs. Each block has its own sync marker. For Deflate, an
empty block contains the compressed representation of zero bytes.

| Reader | All IDs, no error | Early stop, no error | Exception |
| --- | ---: | ---: | ---: |
| hoppin, Reader and into_deser_iter (each) | 8 | 8 | 0 |
| Same three paths with the local patch (each) | 16 | 0 | 0 |
| Apache Avro Java 1.12.2 | 8 | 8 | 0 |
| Apache Avro C++ 1.12.1 | 16 | 0 | 0 |
| Apache Avro Python 1.12.1 | 16 | 0 | 0 |
| Apache Avro Ruby 1.12.1 | 4 | 0 | 12 |

Ruby raised EOFError on encountering an empty block, even at the end.
The Ruby count records rows yielded before the exception. The Java probe
uses DataFileReader directly. These synthetic cases say nothing about how
frequently empty blocks occur in production.

With block counts `1 | 0 | 0 | 1`, the unmodified Rust iterator returned
ID 1, then None twice, then ID 2 when explicitly polled again. A single
retry would still miss ID 2. The experimental change reads blocks in a loop
until a datum is available or the underlying block reader reports EOF.
Both Rust paths still reject bad sync markers in the empty block and the
following block. They also read past 10,000 consecutive empty blocks.

## Reproduce the Rust and hoppin runs

Use Python 3.11+, Git, Cargo and a disposable source tree. Run this from
the repository root with the indicated commit available locally. The second
run needs an unpacked, pristine apache-avro 0.23.0 crate. Set AVRO_SRC to
its absolute path. Only the temporary copy is patched.

```sh
set -eu
v="$PWD/validation/avro-788"
work=$(mktemp -d)
git archive e486d3db5ccc8798484f1debed0402d5bc0628f2 > "$work/src.tar"
cd "$work"
tar xf src.tar
examples=crates/hoppin-engine/examples
mkdir -p "$examples" before after
cp "$v/avro788.rs" "$v/guard.rs" "$examples/"
(cd before && python3 "$v/generate.py")
(cd after && python3 "$v/generate.py")
cargo run --locked -p hoppin-engine --example avro788 -- "$work/before" > before/run.txt
(cd before && python3 "$v/check.py" before)
cp -R "$AVRO_SRC" patched
(cd patched && git apply -p2 "$v/fix.patch")
cfg="patch.crates-io.apache-avro.path='$work/patched'"
cargo run --config "$cfg" -p hoppin-engine --example avro788 -- "$work/after" > after/run.txt
(cd after && python3 "$v/check.py" after)
cargo run --config "$cfg" -p hoppin-engine --example guard -- "$work/after/null_first.avro"
```

The before check expects the observed truncation. The after check requires
all IDs. The generator records local hashes in manifest.json since Deflate
output bytes can vary between zlib versions.

## Other readers

From the generated before directory, use the same files with the language
bindings listed above. Set AVRO_CP to the Java classpath including Avro
and its dependencies. The C++ command assumes an installed avrocpp library.

```sh
python3 "$v/read.py"
ruby "$v/read.rb"
java -cp "$AVRO_CP" "$v/ReadAvro.java" *.avro
c++ -std=c++17 "$v/read.cc" -lavrocpp -o read-avro
./read-avro *.avro
```

The Python and Ruby probes print JSON arrays with the case name, IDs and
error. The Java and C++ probes print each filename followed by its IDs.
