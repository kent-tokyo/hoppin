//! SAS and Access files read through a pipeline. The samples in
//! `tests/data` were written by ReadStat (`small.sas7bdat`) and Jackcess
//! (`small.accdb`).

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn folder(tag: &str, sample: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-sample-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(sample);
    std::fs::copy(from, d.join(sample)).unwrap();
    d
}

/// The rows of one input step as CSV, or why they could not be read.
fn csv(d: &Path, input: &str) -> Result<String, String> {
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\n{input}\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
    ))?;
    let options = RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &options).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(d.join("out.csv")).unwrap())
}

#[test]
fn sas_dates_times_and_missing_values() {
    let d = folder("sas", "small.sas7bdat");
    let input = "type = \"sas-input\"\nfile = \"small.sas7bdat\"";
    let text = csv(&d, input).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "id,name,born,seen,at", "{text}");
    assert!(lines[1].contains("東京,1960-01-01,1960-01-02"), "{text}");
    assert!(lines[1].ends_with("01:01:01"), "{text}");
    assert_eq!(lines[2], ",,,,", "{text}");
    assert!(lines[3].starts_with("2.5,b,1959-12-31,"), "{text}");

    let picked = csv(&d, &format!("{input}\ncolumns = [\"name\"]")).unwrap();
    assert_eq!(picked, "name\n東京\n\"\"\nb\n");
    let error = csv(&d, &format!("{input}\nencoding = \"nope\"")).unwrap_err();
    assert!(error.contains("encoding"), "{error}");
    let error = csv(&d, &format!("{input}\ncolumns = [\"nope\"]")).unwrap_err();
    assert!(error.contains("nope"), "{error}");

    let whole = std::fs::read(d.join("small.sas7bdat")).unwrap();
    std::fs::write(d.join("small.sas7bdat"), &whole[..whole.len() / 2]).unwrap();
    assert!(csv(&d, input).is_err());
    std::fs::write(d.join("small.sas7bdat"), "not SAS").unwrap();
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("not a readable SAS data set"), "{error}");
}

#[test]
fn access_columns_of_every_type() {
    let d = folder("access", "small.accdb");
    let input = "type = \"access-input\"\nfile = \"small.accdb\"\ntable = \"people\"";
    let text = csv(&d, input).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0], "id,name,ok,tiny,small,price,amount,f,d,seen,raw,guid",
        "{text}"
    );
    assert!(
        lines[1].starts_with("1,東京,true,2,3,1.5000,12.30,0.1,2.25,2026-01-02"),
        "{text}"
    );
    assert!(lines[1].contains("AQIDBA=="), "{text}");
    assert!(lines[2].starts_with("2,,false,,"), "{text}");

    let picked = csv(&d, &format!("{input}\ncolumns = [\"name\", \"id\"]")).unwrap();
    assert_eq!(picked, "name,id\n東京,1\n,2\n");
    let error = csv(
        &d,
        "type = \"access-input\"\nfile = \"small.accdb\"\ntable = \"peopel\"",
    )
    .unwrap_err();
    assert!(error.contains("did you mean `people`"), "{error}");
    std::fs::write(d.join("small.accdb"), "not Access").unwrap();
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("not an Access database"), "{error}");
}

#[test]
fn geojson_geometry_of_every_kind() {
    let d = std::env::temp_dir().join(format!("hoppin-sample-geojson-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let line = "[[0,0],[1,1]]";
    let ring = "[[[0,0],[1,0],[1,1],[0,0]]]";
    let kinds = [
        ("LineString", line.to_string(), "LINESTRING (0 0, 1 1)"),
        (
            "Polygon",
            ring.to_string(),
            "POLYGON ((0 0, 1 0, 1 1, 0 0))",
        ),
        ("MultiPoint", line.to_string(), "MULTIPOINT ((0 0), (1 1))"),
        (
            "MultiLineString",
            format!("[{line}]"),
            "MULTILINESTRING ((0 0, 1 1))",
        ),
        (
            "MultiPolygon",
            format!("[{ring}]"),
            "MULTIPOLYGON (((0 0, 1 0, 1 1, 0 0)))",
        ),
        ("LineString", "[]".to_string(), "LINESTRING EMPTY"),
        ("Point", "[1,2,3,4]".to_string(), "POINT ZM (1 2 3 4)"),
    ];
    let input = "type = \"geojson-input\"\nfile = \"a.geojson\"";
    let read = |geometry: String| {
        std::fs::write(
            d.join("a.geojson"),
            format!("\u{feff}{{\"type\":\"Feature\",\"geometry\":{geometry},\"properties\":null}}"),
        )
        .unwrap();
        csv(&d, input)
    };
    for (kind, coordinates, want) in &kinds {
        let text = read(format!(
            "{{\"type\":\"{kind}\",\"coordinates\":{coordinates}}}"
        ))
        .unwrap();
        assert!(text.contains(want), "{kind}: {text}");
    }
    let collection = "{\"type\":\"GeometryCollection\",\"geometries\":[{\"type\":\"Point\",\"coordinates\":[1,2]}]}";
    let text = read(collection.into()).unwrap();
    assert!(text.contains("GEOMETRYCOLLECTION (POINT (1 2))"), "{text}");
    for (geometry, want) in [
        (
            "{\"type\":\"Circle\",\"coordinates\":[]}",
            "unknown geometry",
        ),
        ("{\"type\":\"Point\",\"coordinates\":[1]}", "2 to 4 numbers"),
        (
            "{\"type\":\"Point\",\"coordinates\":[1,\"x\"]}",
            "not a number",
        ),
        ("{\"type\":\"LineString\",\"coordinates\":5}", "are lists"),
        ("{\"type\":\"GeometryCollection\"}", "without `geometries`"),
    ] {
        let error = read(geometry.into()).unwrap_err();
        assert!(error.contains(want), "{geometry}: {error}");
    }
    for (file, want) in [
        ("{\"type\":\"Feature\",\"properties\":5}", "not an object"),
        (
            "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Thing\"}]}",
            "not a Feature",
        ),
        (
            "{\"type\":\"FeatureCollection\",\"features\":5}",
            "a list of features",
        ),
        ("5", "FeatureCollection or a Feature"),
    ] {
        std::fs::write(d.join("a.geojson"), file).unwrap();
        let error = csv(&d, input).unwrap_err();
        assert!(error.contains(want), "{file}: {error}");
    }
}

/// A shape in well-known binary, little-endian.
fn wkb(ty: u32, counts: &[u32], numbers: &[f64], parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(ty.to_le_bytes());
    for c in counts {
        out.extend(c.to_le_bytes());
    }
    for n in numbers {
        out.extend(n.to_le_bytes());
    }
    for p in parts {
        out.extend(p);
    }
    out
}

fn geopackage_blob(shape: Vec<u8>) -> Vec<u8> {
    let mut out = b"GP\0\x01\0\0\0\0".to_vec();
    out.extend(shape);
    out
}

#[test]
fn geopackage_shapes_of_every_kind() {
    let d = std::env::temp_dir().join(format!("hoppin-sample-gpkg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let xy = [0.0, 0.0, 1.0, 1.0];
    let line = wkb(2, &[2], &xy, &[]);
    let point = wkb(1, &[], &[1.0, 2.0], &[]);
    // A polygon of one ring of two points.
    let polygon = wkb(3, &[1, 2], &xy, &[]);
    let shapes = [
        (line.clone(), "LINESTRING (0 0, 1 1)"),
        (polygon.clone(), "POLYGON ((0 0, 1 1))"),
        (
            wkb(4, &[1], &[], std::slice::from_ref(&point)),
            "MULTIPOINT ((1 2))",
        ),
        (
            wkb(5, &[1], &[], std::slice::from_ref(&line)),
            "MULTILINESTRING ((0 0, 1 1))",
        ),
        (wkb(6, &[1], &[], &[polygon]), "MULTIPOLYGON (((0 0, 1 1)))"),
        (
            wkb(7, &[1], &[], std::slice::from_ref(&point)),
            "GEOMETRYCOLLECTION (POINT (1 2))",
        ),
        (wkb(1001, &[], &[1.0, 2.0, 3.0], &[]), "POINT Z (1 2 3)"),
        (wkb(2001, &[], &[1.0, 2.0, 3.0], &[]), "POINT M (1 2 3)"),
        (
            wkb(3001, &[], &[1.0, 2.0, 3.0, 4.0], &[]),
            "POINT ZM (1 2 3 4)",
        ),
    ];
    let make = |blob: Vec<u8>, tables: &[&str]| {
        let path = d.join("a.gpkg");
        let _ = std::fs::remove_file(&path);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE gpkg_contents (table_name TEXT, data_type TEXT);
             CREATE TABLE gpkg_geometry_columns (table_name TEXT, column_name TEXT);",
        )
        .unwrap();
        for t in tables {
            db.execute_batch(&format!(
                "CREATE TABLE {t} (fid INTEGER PRIMARY KEY, ok BOOLEAN, n REAL, s TEXT, raw BLOB, geom BLOB);
                 INSERT INTO gpkg_contents VALUES ('{t}', 'features');
                 INSERT INTO gpkg_geometry_columns VALUES ('{t}', 'geom');"
            ))
            .unwrap();
            db.execute(
                &format!("INSERT INTO {t} VALUES (1, 1, 1.5, 'a', x'0aff', ?1)"),
                [&blob],
            )
            .unwrap();
        }
    };
    let input = "type = \"geopackage-input\"\nfile = \"a.gpkg\"";
    for (shape, want) in shapes {
        make(geopackage_blob(shape), &["t"]);
        let text = csv(&d, input).unwrap();
        assert!(text.contains(want), "{want}: {text}");
        assert!(text.contains("1,true,1.5,a,0aff,"), "{text}");
    }
    for (blob, want) in [
        (b"no".to_vec(), "not a GeoPackage geometry"),
        (b"GP\0\x0f\0\0\0\0".to_vec(), "wrong header"),
        (geopackage_blob(wkb(8, &[], &[], &[])), "curves"),
        (
            geopackage_blob(wkb(4001, &[], &[], &[])),
            "unknown shape type",
        ),
        (
            geopackage_blob(wkb(2, &[9], &[], &[])),
            "shorter than its points",
        ),
        (
            geopackage_blob(wkb(4, &[1], &[], std::slice::from_ref(&line))),
            "wrong type",
        ),
        (
            geopackage_blob(wkb(5, &[1], &[], std::slice::from_ref(&point))),
            "wrong type",
        ),
        (geopackage_blob(wkb(6, &[1], &[], &[point])), "wrong type"),
    ] {
        make(blob, &["t"]);
        let error = csv(&d, input).unwrap_err();
        assert!(error.contains(want), "{want}: {error}");
    }
    let good = geopackage_blob(line);
    make(good.clone(), &["t", "u"]);
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("several tables"), "{error}");
    let error = csv(&d, &format!("{input}\ntable = \"t\"\ncolumns = [\"nope\"]")).unwrap_err();
    assert!(error.contains("no column `nope`"), "{error}");
    make(good, &[]);
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("no tables of features"), "{error}");
    std::fs::write(d.join("a.gpkg"), "short").unwrap();
    assert!(csv(&d, input).unwrap_err().contains("too short"));
    std::fs::write(d.join("a.gpkg"), "x".repeat(200)).unwrap();
    assert!(csv(&d, input).unwrap_err().contains("not an SQLite file"));
}

/// `plain.sav`, `wide.sav` and `wide.zsav` were written by pyreadstat:
/// long names, a 700-byte string, labels, and each way of compressing.
#[test]
fn spss_long_strings_and_compression() {
    let long = format!("{}{}", "あ".repeat(100), "x".repeat(400));
    for (file, rows) in [("plain.sav", 3), ("wide.sav", 3), ("wide.zsav", 6000)] {
        let d = folder(file, file);
        let input = format!("type = \"spss-input\"\nfile = \"{file}\"");
        let text = csv(&d, &input).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), rows + 1, "{file}");
        assert_eq!(lines[0], "a_rather_long_variable_name,note,day,seen,at");
        assert!(
            lines[1].starts_with("1,short,2026-01-02,2026-01-02"),
            "{}",
            lines[1]
        );
        assert!(lines[3].contains(&long), "{file}: {}", lines[3]);
        assert!(lines[3].contains("1969-07-20"), "{file}");

        let picked = csv(&d, &format!("{input}\ncolumns = [\"at\"]")).unwrap();
        assert!(picked.starts_with("at\n01:02:03\n"), "{picked}");
        let error = csv(&d, &format!("{input}\nencoding = \"nope\"")).unwrap_err();
        assert!(error.contains("unknown encoding"), "{error}");

        let whole = std::fs::read(d.join(file)).unwrap();
        for keep in [2, 100, whole.len() / 2] {
            std::fs::write(d.join(file), &whole[..keep]).unwrap();
            assert!(csv(&d, &input).is_err(), "{file} cut to {keep}");
        }
        std::fs::write(d.join(file), "not an SPSS file at all").unwrap();
        let error = csv(&d, &input).unwrap_err();
        assert!(error.contains("does not start"), "{error}");
    }
}

#[test]
fn stata_periods_and_long_strings() {
    let d = folder("stata", "periods.dta");
    let got = csv(&d, "type = \"stata-input\"\nfile = \"periods.dta\"").unwrap();
    let lines: Vec<_> = got.lines().collect();
    assert_eq!(lines[0], "tc,td,tw,tm,tq,th,ty,_long,b,i,f", "{got}");
    // Each period starts on its first day. pandas writes the last day of
    // 1959 as the first week of 1960.
    assert!(
        lines[1].starts_with("2026-04-15 12:30:00,2026-04-15,2026-04-09,2026-04-01,2026-04-01,2026-01-01,2026-01-01,xxx"),
        "{}",
        &lines[1][..120]
    );
    assert!(
        lines[2].starts_with(
            "1959-12-31 00:00:00,1959-12-31,1960-01-01,1959-12-01,1959-10-01,1959-07-01,1959-01-01,"
        ),
        "{}",
        lines[2]
    );
    assert!(lines[2].ends_with(",-5,-300,"), "{}", lines[2]);
    let e = csv(
        &d,
        "type = \"stata-input\"\nfile = \"periods.dta\"\nencoding = \"klingon\"",
    )
    .unwrap_err();
    assert!(e.contains("unknown `encoding`"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}
