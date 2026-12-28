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

#[test]
fn arrow_round_trip_keeps_every_digit() {
    let d = dir("arrow");
    let csv = "id,amount,day\n1,-9999999999999999.99,2026-11-04\n2,0.10,1969-12-31\n";
    std::fs::write(d.join("in.csv"), csv).unwrap();
    for compression in ["none", "lz4", "zstd"] {
        convert(
            &d,
            "type = \"csv-input\"\nfile = \"in.csv\"",
            "id = \"integer\", amount = \"decimal(18,2)\", day = \"date\"",
            &format!(
                "type = \"arrow-output\"\nfile = \"a.arrow\"\ncompression = \"{compression}\""
            ),
        )
        .unwrap();
        convert(
            &d,
            "type = \"arrow-input\"\nfile = \"a.arrow\"",
            "",
            "type = \"csv-output\"\nfile = \"out.csv\"",
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(d.join("out.csv")).unwrap(), csv);
    }
}

#[test]
fn regex_input_matches_whole_lines() {
    let d = dir("regex");
    std::fs::write(d.join("log.txt"), "GET /a 200\r\n\nPOST /b 500 extra\n").unwrap();
    let input = |unmatched: &str| {
        format!(
            "type = \"regex-input\"\nfile = \"log.txt\"\npattern = '(?<method>\\S+) (?<path>\\S+) (?<status>\\d+)'\n{unmatched}"
        )
    };
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    let e = convert(&d, &input(""), "", out).unwrap_err();
    assert!(e.contains("row 3"), "{e}");
    convert(&d, &input("unmatched = \"skip\""), "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "method,path,status\nGET,/a,200\n"
    );
}

#[test]
fn compressed_inputs_are_unpacked() {
    use std::io::Write;
    let d = dir("zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(d.join("two.zip")).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("dir/a.csv", options).unwrap();
    zip.write_all(b"id\n1\n").unwrap();
    zip.start_file("b.csv", options).unwrap();
    zip.write_all(b"id\n2\n").unwrap();
    zip.finish().unwrap();
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    let read = |file: &str| format!("type = \"csv-input\"\nfile = \"{file}\"");
    let e = convert(&d, &read("two.zip"), "", out).unwrap_err();
    assert!(e.contains("dir/a.csv"), "{e}");
    convert(&d, &read("two.zip!dir/a.csv"), "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "id\n1\n"
    );
}

/// Both files hold `b.csv` and `dir/a.csv`; the second is encrypted (`pw`).
#[test]
fn a_7z_entry_is_unpacked_and_a_missing_password_is_named() {
    let d = dir("7z");
    std::fs::write(d.join("plain.7z"), include_bytes!("data/plain.7z")).unwrap();
    std::fs::write(d.join("password.7z"), include_bytes!("data/password.7z")).unwrap();
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    let read = |file: &str| format!("type = \"csv-input\"\nfile = \"{file}\"");
    convert(&d, &read("plain.7z!dir/a.csv"), "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "id,name\n1,東京\n2,b\n"
    );
    let e = convert(&d, &read("password.7z!dir/a.csv"), "", out).unwrap_err();
    assert!(e.contains("HOPPIN_ARCHIVE_PASSWORD"), "{e}");
}

#[test]
fn tar_entries_are_unpacked_and_a_cut_file_stops() {
    let d = dir("tar");
    let gz = flate2::write::GzEncoder::new(
        std::fs::File::create(d.join("a.tar.gz")).unwrap(),
        flate2::Compression::default(),
    );
    let mut tar = tar::Builder::new(gz);
    for (name, data) in [("a.csv", "id\n1\n"), ("b.csv", "id\n2\n")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, name, data.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    let read = |file: &str| format!("type = \"csv-input\"\nfile = \"{file}\"");
    convert(&d, &read("a.tar.gz!b.csv"), "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "id\n2\n"
    );
    let whole = std::fs::read(d.join("a.tar.gz")).unwrap();
    std::fs::write(d.join("cut.tar.gz"), &whole[..whole.len() / 2]).unwrap();
    assert!(convert(&d, &read("cut.tar.gz!b.csv"), "", out).is_err());
}

#[test]
fn host_records_keep_amounts_and_japanese_text() {
    let d = dir("ebcdic");
    // 日本 between shift codes, -123.45 packed, 7 zoned, 1000 binary.
    let record = [
        0x0E, 0x45, 0x62, 0x45, 0x66, 0x0F, 0x12, 0x34, 0x5D, 0xF0, 0xC7, 0x03, 0xE8,
    ];
    std::fs::write(d.join("in.dat"), record.repeat(2)).unwrap();
    let input = r#"type = "fixed-width-input"
file = "in.dat"
encoding = "ibm939"
fields = [
  { name = "name", width = 6 },
  { name = "amount", width = 3, type = "packed", scale = 2 },
  { name = "count", width = 2, type = "zoned" },
  { name = "total", width = 2, type = "binary" },
]"#;
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    convert(&d, input, "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "name,amount,count,total\n日本,-123.45,7,1000\n日本,-123.45,7,1000\n"
    );
    // A record cut short is never read in part.
    std::fs::write(d.join("in.dat"), &record[..12]).unwrap();
    assert!(convert(&d, input, "", out).is_err());
}

#[test]
fn spss_and_stata_files_are_read() {
    let d = dir("stats");
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    // Both written by Python (pyreadstat, pandas).
    for (kind, name) in [("spss", "small.sav"), ("stata", "small.dta")] {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name);
        std::fs::copy(from, d.join(name)).unwrap();
        let input = format!("type = \"{kind}-input\"\nfile = \"{name}\"");
        convert(&d, &input, "", out).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("out.csv")).unwrap(),
            "id,名前,amount,day\n1,山田,-123.45,2026-12-27\n2,,,\n",
            "{name}"
        );
        let whole = std::fs::read(d.join(name)).unwrap();
        std::fs::write(d.join(name), &whole[..whole.len() / 2]).unwrap();
        assert!(convert(&d, &input, "", out).is_err(), "{name}");
    }
}

#[test]
fn a_shapefile_is_read_with_its_table() {
    let d = dir("shapefile");
    // Written by Python (pyshp).
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    for name in ["area.shp", "area.dbf", "area.cpg"] {
        std::fs::copy(from.join(name), d.join(name)).unwrap();
    }
    let out = "type = \"csv-output\"\nfile = \"out.csv\"";
    let input = "type = \"shapefile-input\"\nfile = \"area.shp\"";
    convert(&d, input, "", out).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "name,geometry\n皇居,\"POLYGON ((0 0, 0 4, 4 4, 4 0, 0 0), (1 1, 2 1, 2 2, 1 2, 1 1))\"\n"
    );
}

const CSV_OUT: &str = "type = \"csv-output\"\nfile = \"out.csv\"";

fn out(d: &Path) -> String {
    std::fs::read_to_string(d.join("out.csv"))
        .unwrap()
        .replace("\r\n", "\n")
}

#[test]
fn a_copybook_gives_the_layout() {
    let d = dir("copybook");
    std::fs::write(
        d.join("r.cpy"),
        "01 R.\n 05 CODE PIC 9(3).\n 05 QTY PIC S9(3) COMP-3.\n 05 NAME PIC X(2).\n",
    )
    .unwrap();
    std::fs::write(d.join("in.dat"), b"007\x12\x3dab").unwrap();
    let input = "type = \"fixed-width-input\"\nfile = \"in.dat\"\ncopybook = \"r.cpy\"\nrecords = \"fixed\"";
    convert(&d, input, "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "CODE,QTY,NAME\n007,-123,ab\n");
    let both = format!("{input}\n{LAYOUT}");
    assert!(
        convert(&d, &both, "", CSV_OUT)
            .unwrap_err()
            .contains("not both")
    );
    let lines = "type = \"fixed-width-input\"\nfile = \"in.dat\"\ncopybook = \"r.cpy\"";
    assert!(
        convert(&d, lines, "", CSV_OUT)
            .unwrap_err()
            .contains("records = \"fixed\"")
    );
}

#[test]
fn geojson_and_geopackage_give_shapes_as_wkt() {
    let d = dir("geo");
    std::fs::write(
        d.join("a.geojson"),
        r#"{"type":"FeatureCollection","features":[
          {"type":"Feature","id":1,"properties":{"name":"東京","n":2,"ok":true},
           "geometry":{"type":"Point","coordinates":[139.70,35.6,10]}},
          {"type":"Feature","properties":{"n":1.50,"more":{"a":1}},"geometry":null}]}"#,
    )
    .unwrap();
    convert(
        &d,
        "type = \"geojson-input\"\nfile = \"a.geojson\"",
        "",
        CSV_OUT,
    )
    .unwrap();
    assert_eq!(
        out(&d),
        "id,name,n,ok,more,geometry\n1,東京,2,true,,POINT Z (139.70 35.6 10)\n,,1.50,,\"{\"\"a\"\":1}\",\n"
    );
    std::fs::write(d.join("bad.geojson"), r#"{"type":"Topology"}"#).unwrap();
    let bad = "type = \"geojson-input\"\nfile = \"bad.geojson\"";
    assert!(
        convert(&d, bad, "", CSV_OUT)
            .unwrap_err()
            .contains("GeoJSON")
    );

    let db = rusqlite::Connection::open(d.join("a.gpkg")).unwrap();
    db.execute_batch(
        "CREATE TABLE gpkg_contents (table_name TEXT, data_type TEXT);
         CREATE TABLE gpkg_geometry_columns (table_name TEXT, column_name TEXT);
         CREATE TABLE t (fid INTEGER PRIMARY KEY, name TEXT, geom BLOB);
         INSERT INTO gpkg_contents VALUES ('t', 'features');
         INSERT INTO gpkg_geometry_columns VALUES ('t', 'geom');",
    )
    .unwrap();
    // "GP", version, little-endian without an envelope, SRS, then WKB.
    let mut point = b"GP\0\x01\0\0\0\0\x01\x01\0\0\0".to_vec();
    point.extend_from_slice(&1.5f64.to_le_bytes());
    point.extend_from_slice(&(-2f64).to_le_bytes());
    db.execute("INSERT INTO t VALUES (1, 'a', ?1)", [&point])
        .unwrap();
    db.execute("INSERT INTO t VALUES (2, NULL, NULL)", [])
        .unwrap();
    drop(db);
    let gpkg = "type = \"geopackage-input\"\nfile = \"a.gpkg\"";
    convert(&d, gpkg, "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "fid,name,geometry\n1,a,POINT (1.5 -2)\n2,,\n");
    let none = format!("{gpkg}\ntable = \"x\"");
    assert!(
        convert(&d, &none, "", CSV_OUT)
            .unwrap_err()
            .contains("no table `x`")
    );
}

#[test]
fn ltsv_dbf_and_ods_are_written_and_read_back() {
    let d = dir("ltsv");
    std::fs::write(d.join("in.csv"), "id,name\n1,山田\n2,\n").unwrap();
    let csv = "type = \"csv-input\"\nfile = \"in.csv\"";
    convert(&d, csv, "", "type = \"ltsv-output\"\nfile = \"a.ltsv\"").unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("a.ltsv")).unwrap(),
        "id:1\tname:山田\nid:2\tname:\n"
    );
    convert(&d, "type = \"ltsv-input\"\nfile = \"a.ltsv\"", "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "id,name\n1,山田\n2,\n");

    let dbf = "type = \"dbf-output\"\nfile = \"a.dbf\"";
    let e = convert(&d, csv, "", dbf).unwrap_err();
    assert!(e.contains("set `encoding`"), "{e}");
    let sjis = format!("{dbf}\nencoding = \"shift_jis\"");
    convert(&d, csv, "id = \"integer\"", &sjis).unwrap();
    convert(&d, "type = \"dbf-input\"\nfile = \"a.dbf\"", "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "id,name\n1,山田\n2,\n");

    let ods = "type = \"ods-output\"\nfile = \"a.ods\"\nsheet = \"売上\"";
    convert(&d, csv, "id = \"integer\"", ods).unwrap();
    convert(&d, "type = \"excel-input\"\nfile = \"a.ods\"", "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "id,name\n1,山田\n2,\n");
}

/// The `id` column of what reading a GeoPackage table gives, sorted.
fn geopackage_ids(table: &str) -> Vec<i64> {
    let d = dir("gpkg-rows");
    let file = d.join("a.gpkg");
    let _ = std::fs::remove_file(&file);
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE gpkg_contents (table_name TEXT, data_type TEXT);
         CREATE TABLE gpkg_geometry_columns (table_name TEXT, column_name TEXT);
         INSERT INTO gpkg_contents VALUES ('t', 'attributes');
         {table};
         COMMIT;"
    ))
    .unwrap();
    drop(db);
    let input = "type = \"geopackage-input\"\nfile = \"a.gpkg\"\ncolumns = [\"id\"]";
    convert(&d, input, "", CSV_OUT).unwrap();
    let mut ids: Vec<i64> = out(&d)
        .lines()
        .skip(1)
        .map(|l| l.parse().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

/// `INSERT` for the ids 1 to `n`, with `rest` for the other columns.
fn numbered(n: i64, rest: &str) -> String {
    format!(
        "INSERT INTO t WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < {n})
         SELECT i{rest} FROM s WHERE i <= {n}"
    )
}

#[test]
fn geopackage_reads_every_row() {
    // Around the size of the batches the reader hands over.
    for n in [0, 999, 1000, 1001, 2001] {
        let table = format!(
            "CREATE TABLE t (id INTEGER PRIMARY KEY); {}",
            numbered(n, "")
        );
        assert_eq!(geopackage_ids(&table), (1..=n).collect::<Vec<_>>(), "{n}");
    }
    // Columns named like SQLite's row id, empty or repeating.
    for name in ["rowid", "_rowid_", "OID"] {
        for value in ["NULL", "7"] {
            let table = format!(
                "CREATE TABLE t (id INTEGER, {name} INTEGER); {}",
                numbered(1001, &format!(", {value}"))
            );
            assert_eq!(geopackage_ids(&table).len(), 1001, "{name} {value}");
        }
    }
    // All three names taken, so there is no row id to order by.
    let table = format!(
        "CREATE TABLE t (id INTEGER, rowid, _rowid_, oid); {}",
        numbered(1001, ", NULL, NULL, NULL")
    );
    assert_eq!(geopackage_ids(&table).len(), 1001);
    // The smallest and the largest key there is.
    let table = "CREATE TABLE t (id INTEGER PRIMARY KEY);
        INSERT INTO t VALUES (-9223372036854775808), (0), (9223372036854775807)";
    assert_eq!(geopackage_ids(table), [i64::MIN, 0, i64::MAX]);
    // A table without row ids, and a view.
    let table = format!(
        "CREATE TABLE t (id INTEGER PRIMARY KEY) WITHOUT ROWID; {}",
        numbered(2001, "")
    );
    assert_eq!(geopackage_ids(&table).len(), 2001);
    let table = format!(
        "CREATE TABLE u (id INTEGER); CREATE VIEW t AS SELECT id FROM u; {}",
        numbered(2001, "").replace("INTO t", "INTO u")
    );
    assert_eq!(geopackage_ids(&table).len(), 2001);
}

#[test]
fn records_after_the_count_of_the_header_are_not_left_out() {
    let d = dir("count");
    std::fs::write(d.join("in.csv"), "id\n1\n2\n3\n").unwrap();
    let csv = "type = \"csv-input\"\nfile = \"in.csv\"";
    convert(&d, csv, "", "type = \"dbf-output\"\nfile = \"a.dbf\"").unwrap();
    let dbf = "type = \"dbf-input\"\nfile = \"a.dbf\"";
    convert(&d, dbf, "", CSV_OUT).unwrap();
    assert_eq!(out(&d), "id\n1\n2\n3\n");
    // The header says 2 records; the third must not vanish.
    let mut bytes = std::fs::read(d.join("a.dbf")).unwrap();
    bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
    std::fs::write(d.join("a.dbf"), bytes).unwrap();
    let e = convert(&d, dbf, "", CSV_OUT).unwrap_err();
    assert!(e.contains("more records than the 2"), "{e}");

    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/small.sav");
    let mut bytes = std::fs::read(from).unwrap();
    // The case count of the file header and of the 64-bit record at 534.
    bytes[80..84].copy_from_slice(&1i32.to_le_bytes());
    assert_eq!(bytes[558..566], 2i64.to_le_bytes());
    bytes[558..566].copy_from_slice(&1i64.to_le_bytes());
    std::fs::write(d.join("a.sav"), bytes).unwrap();
    let sav = "type = \"spss-input\"\nfile = \"a.sav\"";
    let e = convert(&d, sav, "", CSV_OUT).unwrap_err();
    assert!(e.contains("more rows than the 1"), "{e}");
}
