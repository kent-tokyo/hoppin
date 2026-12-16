//! Golden-file regression tests for `inspect` reports and `convert` output.
//! Regenerate the reports with `UPDATE_GOLDEN=1 cargo test -p hoppin-csv --test golden`.

use std::io::Write;
use std::path::PathBuf;

use hoppin_csv::write::{ConvertOptions, convert};
use hoppin_csv::{CsvOptions, CsvReader, inspect};
use hoppin_encoding::TextEncoding;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn check_golden(name: &str, actual: &str) {
    let path = root().join("golden").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (run with UPDATE_GOLDEN=1)", path.display()));
    assert_eq!(actual, expected, "golden file {name} differs");
}

#[test]
fn inspect_reports() {
    for file in [
        "ja.cp932.csv",
        "zh-hans.gb18030.csv",
        "zh-hant.big5.csv",
        "ko.cp949.csv",
        "broken.cp932.csv",
    ] {
        let mut i = inspect(
            &root().join("cjk/encoded").join(file),
            CsvOptions::default(),
        )
        .unwrap();
        // Stable across machines.
        i.file = file.to_string();
        i.elapsed_ms = 0;
        check_golden(&format!("inspect/{file}.txt"), &i.to_text());
        let json = serde_json::to_string_pretty(&i).unwrap() + "\n";
        check_golden(&format!("inspect/{file}.json"), &json);
    }
}

fn convert_file(path: PathBuf, to: TextEncoding) -> Vec<u8> {
    let mut reader = CsvReader::open(path, CsvOptions::default()).unwrap();
    let mut out = Vec::new();
    let summary = convert(
        &mut reader,
        &mut out,
        None,
        &ConvertOptions {
            encoding: to,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(summary.rejected, 0);
    out
}

#[test]
fn convert_to_utf8_reproduces_the_sources() {
    for (file, source) in [
        ("ja.cp932.csv", "ja.csv"),
        ("ja.utf-16le.csv", "ja.csv"),
        ("ja-eucjp.euc-jp.csv", "ja-eucjp.csv"),
        ("zh-hans.gb18030.csv", "zh-hans.csv"),
        ("zh-hant.big5.csv", "zh-hant.csv"),
        ("ko.cp949.csv", "ko.csv"),
        ("ko.utf-16be.csv", "ko.csv"),
    ] {
        let out = convert_file(root().join("cjk/encoded").join(file), TextEncoding::Utf8);
        let want = std::fs::read(root().join("cjk").join(source)).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            String::from_utf8(want).unwrap(),
            "{file}"
        );
    }
}

#[test]
fn convert_from_utf8_matches_python() {
    for (source, file, enc) in [
        ("ja-eucjp.csv", "ja-eucjp.euc-jp.csv", TextEncoding::EucJp),
        ("zh-hans.csv", "zh-hans.gb18030.csv", TextEncoding::Gb18030),
        ("zh-hant.csv", "zh-hant.big5.csv", TextEncoding::Big5),
        ("ko.csv", "ko.cp949.csv", TextEncoding::EucKr),
        ("ko.csv", "ko.utf-16be.csv", TextEncoding::Utf16Be),
    ] {
        let out = convert_file(root().join("cjk").join(source), enc);
        let want = std::fs::read(root().join("cjk/encoded").join(file)).unwrap();
        assert_eq!(out, want, "{file}");
    }
}

#[test]
fn gzip_input() {
    let src = root().join("cjk/encoded/ja.cp932.csv");
    let dir = std::env::temp_dir().join(format!("hoppin-gz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let gz = dir.join("売上_202611.csv.gz");
    let mut enc = flate2::write::GzEncoder::new(
        std::fs::File::create(&gz).unwrap(),
        flate2::Compression::default(),
    );
    enc.write_all(&std::fs::read(&src).unwrap()).unwrap();
    enc.finish().unwrap();
    let i = inspect(&gz, CsvOptions::default()).unwrap();
    assert_eq!(i.encoding, "cp932");
    assert_eq!(i.rows, 5);
    assert_eq!(i.period.as_deref(), Some("202611"));
    std::fs::remove_dir_all(&dir).unwrap();
}
