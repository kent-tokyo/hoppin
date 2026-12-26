//! Fixed-width, Avro and DBF files through a pipeline.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-fmt-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs one input step into one output step.
fn convert(d: &Path, input: &str, casts: &str, output: &str) -> Result<(), String> {
    let cast = if casts.is_empty() {
        String::new()
    } else {
        format!("[[steps]]\nname = \"cast\"\ntype = \"cast\"\ncolumns = {{ {casts} }}\n")
    };
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\n{input}\n{cast}[[steps]]\nname = \"out\"\n{output}\n"
    ))?;
    let options = RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &options).map(|_| ()).map_err(|e| e.to_string())
}

const LAYOUT: &str = r#"fields = [
  { name = "code", width = 4, pad = "0", align = "right" },
  { name = "name", width = 6 },
  { width = 1 },
  { name = "amount", width = 6, align = "right" },
]"#;

#[test]
fn fixed_width_counts_bytes_of_the_encoding() {
    let d = dir("fixed");
    // 山田 is 4 bytes in CP932.
    let mut record = b"0007".to_vec();
    record.extend_from_slice(&[0x8e, 0x52, 0x93, 0x63, b' ', b' ']);
    record.extend_from_slice(b"X  1200\r\n");
    std::fs::write(d.join("in.txt"), &record).unwrap();
    let input =
        format!("type = \"fixed-width-input\"\nfile = \"in.txt\"\nencoding = \"cp932\"\n{LAYOUT}");
    convert(&d, &input, "", "type = \"csv-output\"\nfile = \"out.csv\"").unwrap();
    let csv = std::fs::read_to_string(d.join("out.csv")).unwrap();
    assert_eq!(csv.lines().nth(1), Some("7,山田,1200"), "{csv}");

    let back = format!(
        "type = \"fixed-width-output\"\nfile = \"back.txt\"\nencoding = \"cp932\"\n{LAYOUT}"
    );
    convert(&d, &input, "", &back).unwrap();
    let written = std::fs::read(d.join("back.txt")).unwrap();
    // The filler is written as a space.
    record[10] = b' ';
    assert_eq!(written, record);

    // A record of the wrong length stops the run.
    std::fs::write(d.join("in.txt"), "0007short\r\n").unwrap();
    assert!(
        convert(&d, &input, "", &back)
            .unwrap_err()
            .contains("bytes")
    );
}

#[test]
fn fixed_width_never_cuts_a_value() {
    let d = dir("cut");
    std::fs::write(d.join("in.csv"), "name\nabcdefg\n").unwrap();
    let e = convert(
        &d,
        "type = \"csv-input\"\nfile = \"in.csv\"",
        "",
        "type = \"fixed-width-output\"\nfile = \"out.txt\"\nfields = [{ name = \"name\", width = 3 }]",
    )
    .unwrap_err();
    assert!(e.contains("abcdefg"), "{e}");
    assert!(!d.join("out.txt").exists());
}

#[test]
fn avro_keeps_decimals_dates_and_nulls() {
    let d = dir("avro");
    let csv = "id,amount,day,note\n1,-9999999999999999.99,2026-11-04,山田\n2,0.10,1969-12-31,\n";
    std::fs::write(d.join("in.csv"), csv).unwrap();
    for compression in ["null", "deflate", "snappy", "zstd"] {
        convert(
            &d,
            "type = \"csv-input\"\nfile = \"in.csv\"",
            "amount = \"decimal(18,2)\", day = \"date\"",
            &format!("type = \"avro-output\"\nfile = \"a.avro\"\ncompression = \"{compression}\""),
        )
        .unwrap();
        convert(
            &d,
            "type = \"avro-input\"\nfile = \"a.avro\"",
            "",
            "type = \"csv-output\"\nfile = \"out.csv\"",
        )
        .unwrap();
        let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
        assert_eq!(out.replace('\r', ""), csv, "{compression}");
    }
}

#[test]
fn dbf_reads_text_numbers_and_skips_deleted_records() {
    let d = dir("dbf");
    // dBase III: NAME C(4), AMT N(8,2); the second record is deleted.
    let mut file = vec![0x03, 126, 1, 1];
    file.extend_from_slice(&3u32.to_le_bytes());
    file.extend_from_slice(&(32u16 + 32 * 2 + 1).to_le_bytes());
    file.extend_from_slice(&(1u16 + 4 + 8).to_le_bytes());
    file.resize(29, 0);
    file.push(0x13); // cp932
    file.resize(32, 0);
    for (name, ty, len, decimals) in [("NAME", b'C', 4u8, 0u8), ("AMT", b'N', 8, 2)] {
        let mut field = name.as_bytes().to_vec();
        field.resize(11, 0);
        field.push(ty);
        field.resize(16, 0);
        field.push(len);
        field.push(decimals);
        field.resize(32, 0);
        file.extend(field);
    }
    file.push(0x0d);
    file.push(b' ');
    file.extend_from_slice(&[0x8e, 0x52, 0x93, 0x63]);
    file.extend_from_slice(b" 1234.50");
    file.extend_from_slice(b"*gone    1.00");
    file.extend_from_slice(b" x      -0.01");
    file.push(0x1a);
    std::fs::write(d.join("in.dbf"), file).unwrap();
    convert(
        &d,
        "type = \"dbf-input\"\nfile = \"in.dbf\"",
        "",
        "type = \"csv-output\"\nfile = \"out.csv\"",
    )
    .unwrap();
    let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
    assert_eq!(out.replace('\r', ""), "NAME,AMT\n山田,1234.50\nx,-0.01\n");
}
