//! Avro, DBF and LZH files of the kinds other programs write.

use std::path::Path;

use apache_avro::types::Value;
use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

/// Runs one input step into a CSV file and returns it.
fn read(dir: &Path, input: &str) -> Result<String, String> {
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\n{input}\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
    ))?;
    let options = RunOptions {
        base_dir: dir.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &options).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(dir.join("out.csv"))
        .map_err(|e| e.to_string())?
        .replace('\r', ""))
}

#[test]
fn avro_types_with_no_column_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let schema = apache_avro::Schema::parse_str(
        r#"{"type":"record","name":"r","fields":[
        {"name":"flag","type":"boolean"},
        {"name":"small","type":"int"},
        {"name":"ratio","type":"float"},
        {"name":"kind","type":{"type":"enum","name":"k","symbols":["A","B"]}},
        {"name":"maybe","type":["null","string"]},
        {"name":"list","type":{"type":"array","items":"long"}},
        {"name":"map","type":{"type":"map","values":"double"}},
        {"name":"raw","type":"bytes"},
        {"name":"fix","type":{"type":"fixed","name":"f","size":2}},
        {"name":"id","type":{"type":"string","logicalType":"uuid"}},
        {"name":"tm","type":{"type":"int","logicalType":"time-millis"}},
        {"name":"tu","type":{"type":"long","logicalType":"time-micros"}},
        {"name":"ms","type":{"type":"long","logicalType":"timestamp-millis"}},
        {"name":"us","type":{"type":"long","logicalType":"timestamp-micros"}},
        {"name":"day","type":{"type":"int","logicalType":"date"}},
        {"name":"nested","type":{"type":"record","name":"n","fields":[
            {"name":"at","type":{"type":"long","logicalType":"time-micros"}},
            {"name":"ok","type":["null","boolean"]},
            {"name":"x","type":"float"}]}}
        ]}"#,
    )
    .unwrap();
    let mut writer = apache_avro::Writer::new(&schema, Vec::new()).unwrap();
    let field = |k: &str, v: Value| (k.to_string(), v);
    let record = Value::Record(vec![
        field("flag", Value::Boolean(true)),
        field("small", Value::Int(3)),
        field("ratio", Value::Float(0.5)),
        field("kind", Value::Enum(1, "B".into())),
        field("maybe", Value::Union(0, Box::new(Value::Null))),
        field("list", Value::Array(vec![Value::Long(1), Value::Long(2)])),
        field(
            "map",
            Value::Map([("a".to_string(), Value::Double(1.5))].into()),
        ),
        field("raw", Value::Bytes(vec![1, 2])),
        field("fix", Value::Fixed(2, vec![3, 4])),
        field(
            "id",
            Value::Uuid("67e55044-10b1-426f-9247-bb680e5fe0c8".parse().unwrap()),
        ),
        field("tm", Value::TimeMillis(3_723_000)),
        field("tu", Value::TimeMicros(3_723_000_001)),
        field("ms", Value::TimestampMillis(0)),
        field("us", Value::TimestampMicros(1_000_000)),
        field("day", Value::Date(1)),
        field(
            "nested",
            Value::Record(vec![
                field("at", Value::TimeMicros(5)),
                field("ok", Value::Union(1, Box::new(Value::Boolean(false)))),
                field("x", Value::Float(1.0)),
            ]),
        ),
    ]);
    writer.append_value(record).unwrap();
    let bytes = writer.into_inner().unwrap();
    std::fs::write(dir.path().join("a.avro"), &bytes).unwrap();
    let out = read(dir.path(), "type = \"avro-input\"\nfile = \"a.avro\"").unwrap();
    for part in [
        "true,3,0.5,B,",
        "[1,2]",
        "01:02:03",
        "1970-01-01",
        "67e55044",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    let some = read(
        dir.path(),
        "type = \"avro-input\"\nfile = \"a.avro\"\ncolumns = [\"kind\", \"flag\"]",
    )
    .unwrap();
    assert_eq!(some, "kind,flag\nB,true\n");
    let none = "type = \"avro-input\"\nfile = \"a.avro\"\ncolumns = [\"nope\"]";
    assert!(read(dir.path(), none).is_err());
    std::fs::write(dir.path().join("a.avro"), &bytes[..bytes.len() - 20]).unwrap();
    assert!(read(dir.path(), "type = \"avro-input\"\nfile = \"a.avro\"").is_err());
    std::fs::write(dir.path().join("a.avro"), b"not avro").unwrap();
    assert!(read(dir.path(), "type = \"avro-input\"\nfile = \"a.avro\"").is_err());
}

/// A DBF file with one record; a column is its name, type and width.
fn dbf(version: u8, language: u8, columns: &[(&str, u8, u8)], values: &[&[u8]]) -> Vec<u8> {
    let width: usize = columns.iter().map(|c| c.2 as usize).sum();
    let mut file = vec![version, 126, 1, 1];
    file.extend_from_slice(&1u32.to_le_bytes());
    file.extend_from_slice(&(32 + 32 * columns.len() as u16 + 1).to_le_bytes());
    file.extend_from_slice(&(1 + width as u16).to_le_bytes());
    file.resize(29, 0);
    file.push(language);
    file.resize(32, 0);
    for (name, ty, len) in columns {
        let mut field = name.as_bytes().to_vec();
        field.resize(11, 0);
        field.push(*ty);
        field.resize(16, 0);
        field.push(*len);
        field.resize(32, 0);
        file.extend(field);
    }
    file.push(0x0d);
    file.push(b' ');
    for v in values {
        file.extend_from_slice(v);
    }
    file.push(0x1a);
    file
}

const DBF: &str = "type = \"dbf-input\"\nfile = \"a.dbf\"";

#[test]
fn dbf_types_of_visual_foxpro() {
    let dir = tempfile::tempdir().unwrap();
    let columns: &[(&str, u8, u8)] = &[
        ("I", b'I', 4),
        ("B", b'B', 8),
        ("Y", b'Y', 8),
        ("T", b'T', 8),
        ("L", b'L', 1),
        ("D", b'D', 8),
        ("N", b'N', 3),
        ("M", b'M', 4),
    ];
    let mut time = 2_440_589u32.to_le_bytes().to_vec();
    time.extend_from_slice(&3_723_000u32.to_le_bytes());
    let values: &[&[u8]] = &[
        &(-5i32).to_le_bytes(),
        &1.5f64.to_le_bytes(),
        &(-12_345i64).to_le_bytes(),
        &time,
        b"T",
        b"20261228",
        b" 42",
        &1u32.to_le_bytes(),
    ];
    std::fs::write(dir.path().join("a.dbf"), dbf(0x30, 0x13, columns, values)).unwrap();
    // No memo file beside it.
    assert!(read(dir.path(), DBF).unwrap_err().contains("memo"));
    let mut fpt = vec![0u8; 64];
    fpt[6..8].copy_from_slice(&64u16.to_be_bytes());
    fpt.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 4, b'm', b'e', b'm', b'o']);
    std::fs::write(dir.path().join("a.fpt"), fpt).unwrap();
    let out = read(dir.path(), DBF).unwrap();
    assert!(
        out.contains("-5,1.5,-1.2345,1970-01-02 01:02:03,true,2026-12-28,42,memo"),
        "{out}"
    );
    let picked = format!("{DBF}\ncolumns = [\"N\", \"I\"]");
    assert_eq!(read(dir.path(), &picked).unwrap(), "N,I\n42,-5\n");
    let twice = format!("{DBF}\ncolumns = [\"N\", \"N\"]");
    assert!(read(dir.path(), &twice).is_err());
}

#[test]
fn dbf_memos_of_dbase_and_what_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let columns: &[(&str, u8, u8)] = &[("M", b'M', 10)];
    let memo: &[&[u8]] = &[b"         1"];
    // dBase III ends text with 0x1A.
    std::fs::write(dir.path().join("a.dbf"), dbf(0x83, 0, columns, memo)).unwrap();
    let mut dbt = vec![0u8; 512];
    dbt.extend_from_slice(b"three\x1a\x1a");
    std::fs::write(dir.path().join("a.dbt"), dbt).unwrap();
    assert_eq!(read(dir.path(), DBF).unwrap(), "M\nthree\n");
    // dBase IV names its block size and each memo's length.
    std::fs::write(dir.path().join("a.dbf"), dbf(0x8b, 0, columns, memo)).unwrap();
    let mut dbt = vec![0u8; 512];
    dbt[20..22].copy_from_slice(&512u16.to_le_bytes());
    dbt.extend_from_slice(&[0xff, 0xff, 8, 0, 12, 0, 0, 0]);
    dbt.extend_from_slice(b"four");
    std::fs::write(dir.path().join("a.dbt"), &dbt).unwrap();
    assert_eq!(read(dir.path(), DBF).unwrap(), "M\nfour\n");
    dbt[516..520].copy_from_slice(&9999u32.to_le_bytes());
    std::fs::write(dir.path().join("a.dbt"), &dbt).unwrap();
    assert!(read(dir.path(), DBF).unwrap_err().contains("longer"));
    let bad: &[&[u8]] = &[b"       x  "];
    std::fs::write(dir.path().join("a.dbf"), dbf(0x83, 0, columns, bad)).unwrap();
    assert!(read(dir.path(), DBF).is_err());

    for (ty, width, value, part) in [
        (b'D', 8u8, &b"2026xx01"[..], "not a date"),
        (b'L', 1, b"x", "not true or false"),
        (b'Z', 1, b"x", "cannot read"),
        (b'0', 1, b"x", "cannot read"),
    ] {
        let file = dbf(0x03, 0, &[("C", ty, width)], &[value]);
        std::fs::write(dir.path().join("a.dbf"), file).unwrap();
        let e = read(dir.path(), DBF).unwrap_err();
        assert!(e.contains(part), "{e}");
    }
    std::fs::write(dir.path().join("a.dbf"), dbf(0x02, 0, columns, memo)).unwrap();
    assert!(read(dir.path(), DBF).unwrap_err().contains("version byte"));
    std::fs::write(dir.path().join("a.dbf"), dbf(0x03, 0, &[], &[])).unwrap();
    assert!(read(dir.path(), DBF).is_err());
    std::fs::write(dir.path().join("a.dbf"), b"short").unwrap();
    assert!(read(dir.path(), DBF).is_err());
    let text: &[(&str, u8, u8)] = &[("C", b'C', 2)];
    std::fs::write(dir.path().join("a.dbf"), dbf(0x03, 0, text, &[b"ab"])).unwrap();
    for cpg in ["932", "936", "949", "950", "65001", "cp932"] {
        std::fs::write(dir.path().join("a.cpg"), cpg).unwrap();
        assert_eq!(read(dir.path(), DBF).unwrap(), "C\nab\n", "{cpg}");
    }
    std::fs::write(dir.path().join("a.cpg"), "nope").unwrap();
    assert!(read(dir.path(), DBF).unwrap_err().contains("encoding"));
}

fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, b| {
        crc ^= u16::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xA001 * (crc & 1));
        }
        crc
    })
}

/// A level 0 LZH entry, stored as it is.
fn lzh(name: &str, data: &[u8]) -> Vec<u8> {
    let mut head = b"-lh0-".to_vec();
    head.extend_from_slice(&(data.len() as u32).to_le_bytes());
    head.extend_from_slice(&(data.len() as u32).to_le_bytes());
    head.extend_from_slice(&[0, 0, 0x21, 0x50, 0x20, 0]);
    head.push(name.len() as u8);
    head.extend_from_slice(name.as_bytes());
    head.extend_from_slice(&crc16(data).to_le_bytes());
    let sum = head.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    let mut out = vec![head.len() as u8, sum];
    out.extend(head);
    out.extend_from_slice(data);
    out
}

#[test]
fn an_lzh_entry_is_unpacked() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = lzh("a.csv", b"id\n1\n");
    file.extend(lzh("b.csv", b"id\n2\n"));
    file.push(0);
    std::fs::write(dir.path().join("two.lzh"), &file).unwrap();
    let input = |name: &str| format!("type = \"csv-input\"\nfile = \"{name}\"");
    assert_eq!(
        read(dir.path(), &input("two.lzh!b.csv")).unwrap(),
        "id\n2\n"
    );
    assert!(read(dir.path(), &input("two.lzh")).is_err());
    assert!(read(dir.path(), &input("two.lzh!c.csv")).is_err());
    let at = file.len() / 2 - 3;
    file[at] ^= 1;
    std::fs::write(dir.path().join("two.lzh"), &file).unwrap();
    assert!(read(dir.path(), &input("two.lzh!a.csv")).is_err());
    std::fs::write(dir.path().join("two.lzh"), b"nothing").unwrap();
    assert!(read(dir.path(), &input("two.lzh!a.csv")).is_err());
}

#[test]
fn avro_decimals_timestamps_and_what_has_no_columns() {
    let dir = tempfile::tempdir().unwrap();
    let write = |schema: &str, record: Option<Value>| {
        let schema = apache_avro::Schema::parse_str(schema).unwrap();
        let mut writer = apache_avro::Writer::new(&schema, Vec::new()).unwrap();
        if let Some(record) = record {
            writer.append_value(record).unwrap();
        }
        std::fs::write(dir.path().join("a.avro"), writer.into_inner().unwrap()).unwrap();
        read(dir.path(), "type = \"avro-input\"\nfile = \"a.avro\"")
    };
    let out = write(
        r#"{"type":"record","name":"r","fields":[
        {"name":"d","type":{"type":"bytes","logicalType":"decimal","precision":10,"scale":2}},
        {"name":"ns","type":{"type":"long","logicalType":"timestamp-nanos"}},
        {"name":"lms","type":{"type":"long","logicalType":"local-timestamp-millis"}},
        {"name":"maybe","type":["null","long","string"]}
        ]}"#,
        Some(Value::Record(vec![
            (
                "d".into(),
                Value::Decimal(apache_avro::Decimal::new([0x30u8, 0x39]).unwrap()),
            ),
            ("ns".into(), Value::TimestampNanos(1_000_000_000)),
            ("lms".into(), Value::LocalTimestampMillis(2_000)),
            (
                "maybe".into(),
                Value::Union(2, Box::new(Value::String("s".into()))),
            ),
        ])),
    )
    .unwrap();
    assert_eq!(
        out,
        "d,ns,lms,maybe\n123.45,1970-01-01 00:00:01,1970-01-01 00:00:02,s\n"
    );
    let e = write(r#""long""#, Some(Value::Long(1))).unwrap_err();
    assert!(e.contains("does not hold records"), "{e}");
    let e = write(
        r#"{"type":"record","name":"r","fields":[
        {"name":"d","type":{"type":"fixed","name":"t","size":12,"logicalType":"duration"}}]}"#,
        Some(Value::Record(vec![(
            "d".into(),
            Value::Duration(apache_avro::Duration::from([0u8; 12])),
        )])),
    )
    .unwrap_err();
    assert!(e.contains("durations"), "{e}");
}

#[test]
fn csv_arrival_checks_say_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "x\n1\n").unwrap();
    let run = |settings: &str| read(dir.path(), &format!("type = \"csv-input\"\n{settings}"));
    let ok = "file = \"a.csv\"\nexpected-files = { \"a.csv\" = 1 }\nmin-modified-unix = \"1\"";
    assert_eq!(run(ok).unwrap(), "x\n1\n");
    for (settings, why) in [
        ("file = \"a.csv\"\nencoding = \"klingon\"", "encoding"),
        (
            "file = \"a.csv\"\nmin-modified-unix = \"1\"",
            "requires expected-files",
        ),
        (
            "file = \"a.csv\"\nexpected-files = { \"a.csv\" = 1 }\nmin-modified-unix = \"0\"",
            "positive Unix seconds",
        ),
        (
            "file = \"a.csv\"\nexpected-files = { \"a.csv\" = 1 }\nmin-modified-unix = \"99999999999\"",
            "older than",
        ),
        (
            "file = \"a.csv\"\nexpected-files = { \"a.csv\" = 1 }\nmin-file-rows = 2",
            "below min-file-rows",
        ),
        ("file = \"a.csv\"\nexpected-files = {}", "must not be empty"),
        (
            "file = \"a.csv\"\nexpected-files = { \"b.csv\" = 1 }",
            "does not match",
        ),
        ("file = \"none*.csv\"\nmin-file-rows = 1", "no file in"),
    ] {
        let e = run(settings).expect_err(settings);
        assert!(e.contains(why), "{settings}: {e}");
    }
}

#[test]
fn fixed_width_refusals_and_marks() {
    let dir = tempfile::tempdir().unwrap();
    let fields = "fields = [{ name = \"a\", width = 3 }]";
    let read_as = |bytes: &[u8], extra: &str| {
        std::fs::write(dir.path().join("a.txt"), bytes).unwrap();
        read(
            dir.path(),
            &format!("type = \"fixed-width-input\"\nfile = \"a.txt\"\n{fields}\n{extra}"),
        )
    };
    assert_eq!(
        read_as(b"\xEF\xBB\xBFabc\ndef\n", "").unwrap(),
        "a\nabc\ndef\n"
    );
    assert_eq!(
        read_as(b"HDR\nabc\nTRL\n", "skip-header = 1\nskip-footer = 1").unwrap(),
        "a\nabc\n"
    );
    assert_eq!(
        read_as(b"abc\nxyz\n", "starts-with = \"a\"").unwrap(),
        "a\nabc\n"
    );
    let long = vec![b'x'; 100_000];
    let e = read_as(&long, "").unwrap_err();
    assert!(e.contains("much longer than a record"), "{e}");
    let e = read_as(b"ab\n", "").unwrap_err();
    assert!(!e.is_empty());
    let e = read_as(b"\xff\xfe\xfd\n", "").unwrap_err();
    assert!(e.contains("text"), "{e}");

    let write = |encoding: &str, value: &str| {
        let def = parse(&format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[{value}]]\n\
             [[steps]]\nname = \"out\"\ntype = \"fixed-width-output\"\nfile = \"o.txt\"\n{fields}\n{encoding}\n"
        ))?;
        let options = RunOptions {
            base_dir: dir.path().to_path_buf(),
            ..RunOptions::default()
        };
        run(&def, &options).map_err(|e| e.to_string())
    };
    for (encoding, value, why) in [
        ("encoding = \"ibm930\"", "\"a\"", "unknown encoding"),
        ("encoding = \"utf-16le\"", "\"a\"", "cannot be"),
        ("encoding = \"klingon\"", "\"a\"", "encoding"),
        ("", "\"a\\nb\"", "line break"),
    ] {
        let e = write(encoding, value).map(|_| ()).expect_err(why);
        assert!(e.contains(why), "{why}: {e}");
    }
}
