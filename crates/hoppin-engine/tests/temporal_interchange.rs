//! Temporal acceptance across typed values, calendar text, offsets and file/DB
//! interfaces. Spreadsheet serial precision is tested separately from nanoseconds.
use hoppin_core::data::{DataType, Field, Item, RecordSource, Row, Schema, Value};
use hoppin_engine::{
    definition::parse,
    join::{Lookup, LookupOptions, MatchMode},
    runner::{self, RunOptions},
    transform::{Outcome, Transform, cast},
};
fn text(s: &str) -> Value {
    Value::Text(s.into())
}
fn typed(s: &str, ty: DataType) -> Value {
    cast(&text(s), ty).unwrap()
}
fn schema(ty: DataType) -> Schema {
    Schema::new(vec![
        Field::new("key", DataType::String),
        Field::new("from", ty),
        Field::new("until", ty),
        Field::new(
            "amount",
            DataType::Decimal {
                precision: 38,
                scale: 2,
            },
        ),
    ])
}
fn options() -> LookupOptions {
    LookupOptions {
        as_of: Some("at".into()),
        valid_from: Some("from".into()),
        valid_to: Some("until".into()),
        mode: Some(MatchMode::Error),
        match_count: Some("n".into()),
        ..Default::default()
    }
}
fn prepare(ty: DataType, o: LookupOptions) -> Lookup {
    let mut l = Lookup::new(
        vec![("key".into(), "key".into())],
        vec![
            ("amount".into(), "price".into()),
            ("from".into(), "original_from".into()),
        ],
        vec![],
        Some(1),
    );
    l.options(o);
    l.second_input(&schema(ty)).unwrap();
    let out = l
        .output_schema(&Schema::new(vec![
            Field::new("key", DataType::String),
            Field::new("at", ty),
        ]))
        .unwrap();
    assert_eq!(
        out.fields[2].ty,
        DataType::Decimal {
            precision: 38,
            scale: 2
        }
    );
    assert_eq!(out.fields[3].ty, ty);
    l
}
fn reference(ty: DataType, from: &str, until: Option<&str>, price: &str) -> Row {
    Row {
        row: 71,
        values: vec![
            text("001"),
            typed(from, ty),
            until.map(|v| typed(v, ty)).unwrap_or(Value::Null),
            Value::Decimal(price.into()),
        ],
    }
}
fn output(l: &mut Lookup, at: Value) -> Vec<Row> {
    match l
        .apply(Row {
            row: 29,
            values: vec![text("001"), at],
        })
        .unwrap()
    {
        Outcome::Keep(r) => vec![r],
        Outcome::Many(v) => v,
        Outcome::Skip => vec![],
        _ => panic!("reference must be complete"),
    }
}
fn complete(l: &mut Lookup) {
    assert_eq!(l.second_done().unwrap().count(), 0);
}
#[test]
fn typed_leap_dates_midnight_and_null_events_keep_projected_types() {
    let ty = DataType::Date;
    let mut l = prepare(ty, options());
    // Unordered reference records, an open upper end and an exact 38-digit type.
    l.apply_second(reference(ty, "2024-03-01", None, "9007199254740993.20"))
        .unwrap();
    l.apply_second(reference(
        ty,
        "2024-02-28",
        Some("2024-03-01"),
        "9007199254740993.10",
    ))
    .unwrap();
    complete(&mut l);
    for (at, want) in [
        ("2024-02-29", "9007199254740993.10"),
        ("2024-03-01", "9007199254740993.20"),
        ("9999-12-31", "9007199254740993.20"),
    ] {
        let rows = output(&mut l, typed(at, ty));
        assert_eq!(rows[0].row, 29);
        assert_eq!(rows[0].values[2], Value::Decimal(want.into()));
        assert!(matches!(rows[0].values[3], Value::Date(_)));
        assert_eq!(rows[0].values[4], Value::Int(1));
    }
    for at in [Value::Null, typed("2024-02-27", ty)] {
        let r = output(&mut l, at);
        assert_eq!(r[0].values[2], Value::Null);
        assert_eq!(r[0].values[4], Value::Int(0));
    }
}
#[test]
fn nanosecond_half_open_bounds_do_not_round_or_change_raw_projections() {
    let ty = DataType::Timestamp;
    let mut l = prepare(ty, options());
    let a = "2026-03-31T23:59:59.999999998";
    let b = "2026-03-31T23:59:59.999999999";
    let c = "2026-04-01T00:00:00.000000001";
    l.apply_second(reference(ty, b, Some(c), "2.00")).unwrap();
    l.apply_second(reference(ty, a, Some(b), "1.00")).unwrap();
    complete(&mut l);
    for (at, price, start) in [
        (a, "1.00", a),
        (b, "2.00", b),
        ("2026-04-01T00:00:00", "2.00", b),
    ] {
        let r = output(&mut l, typed(at, ty));
        assert_eq!(r[0].values[2], Value::Decimal(price.into()));
        assert_eq!(r[0].values[3], typed(start, ty));
    }
    assert_eq!(output(&mut l, typed(c, ty))[0].values[4], Value::Int(0));
}
#[test]
fn calendar_text_variants_are_normalized_only_for_matching() {
    let ty = DataType::String;
    let from = "令和8年4月1日";
    let mut l = prepare(ty, options());
    l.apply_second(reference(ty, from, Some("2026. 10. 1."), "120.00"))
        .unwrap();
    complete(&mut l);
    for at in [
        "2026-04-01",
        "2026/4/1",
        "20260401",
        "令和8年4月1日",
        "2026. 4. 1.",
        "2026-09-30 23:59:59.123456789",
    ] {
        let r = output(&mut l, text(at));
        assert_eq!(r[0].values[2], Value::Decimal("120.00".into()), "{at}");
        assert_eq!(r[0].values[3], text(from));
    }
    for invalid in [
        "2026-02-29",
        "2026-04-31",
        "2026-01-01 24:00:00",
        "2026-01-01 12:60:00",
        "2026-04-01T00:00:00.1234567890",
        "01/04/2026",
        "2026-04-01T00:00:00Z",
        "2026-04-01T09:00:00+09:00",
    ] {
        assert!(
            l.apply(Row {
                row: 4,
                values: vec![text("001"), text(invalid)]
            })
            .is_err(),
            "{invalid}"
        );
    }
}
#[test]
fn invalid_periods_and_nested_overlaps_are_rejected_before_held_rows_escape() {
    for (from, to) in [
        (Value::Null, Value::Null),
        (text("2026-04-01"), text("2026-04-01")),
        (text("2026-04-02"), text("2026-04-01")),
        (text("2026-02-30"), Value::Null),
    ] {
        let mut l = prepare(DataType::String, options());
        assert!(
            l.apply_second(Row {
                row: 1,
                values: vec![text("001"), from, to, Value::Decimal("1.00".into())]
            })
            .is_err()
        );
    }
    let mut l = prepare(DataType::String, options());
    l.apply(Row {
        row: 17,
        values: vec![text("001"), text("2026-06-01")],
    })
    .unwrap();
    for (from, to) in [
        ("2026-05-01", Some("2026-06-01")),
        ("2026-01-01", None),
        ("2026-03-01", Some("2026-04-01")),
    ] {
        l.apply_second(reference(DataType::String, from, to, "1.00"))
            .unwrap();
    }
    assert!(
        l.second_done()
            .err()
            .unwrap()
            .to_string()
            .contains("overlapping")
    );
    let mut o = options();
    o.allow_overlaps = true;
    o.mode = Some(MatchMode::All);
    let mut l = prepare(DataType::String, o);
    for from in ["2026-02-01", "2026-01-01"] {
        l.apply_second(reference(DataType::String, from, None, "1.00"))
            .unwrap();
    }
    complete(&mut l);
    let r = output(&mut l, text("2026-03-01"));
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].values[3], text("2026-02-01"));
    assert_eq!(r[1].values[3], text("2026-01-01"));
}
#[test]
fn asof_uses_latest_start_and_retains_ambiguity_at_that_start() {
    let mut o = options();
    o.valid_to = None;
    let mut l = prepare(DataType::String, o.clone());
    for (from, price) in [
        ("2026-10-01", "3.00"),
        ("2026-01-01", "1.00"),
        ("2026-04-01", "2.00"),
    ] {
        l.apply_second(reference(DataType::String, from, None, price))
            .unwrap();
    }
    complete(&mut l);
    for (at, price) in [
        ("2026-03-31", "1.00"),
        ("2026-04-01", "2.00"),
        ("2026-12-31", "3.00"),
    ] {
        assert_eq!(
            output(&mut l, text(at))[0].values[2],
            Value::Decimal(price.into())
        );
    }
    let mut l = prepare(DataType::String, o);
    for price in ["1.00", "2.00"] {
        l.apply_second(reference(DataType::String, "2026-04-01", None, price))
            .unwrap();
    }
    complete(&mut l);
    assert!(
        l.apply(Row {
            row: 18,
            values: vec![text("001"), text("2026-04-01")]
        })
        .is_err()
    );
}

fn pipeline(master: &str, normalize: &str, extra: &str) -> String {
    format!(
        r#"[[steps]]
name="events"
type="csv-input"
file="events.csv"
[[steps]]
name="master"
{master}
[[steps]]
name="typed"
type="cast"
columns={{from="date",until="date",amount="decimal(38,2)"}}
{normalize}
[[steps]]
name="lookup"
type="lookup"
from="typed"
keys=["key"]
values={{amount="price",from="original_from"}}
mode="error"
as-of="at"
valid-from="from"
valid-to="until"
match-count="n"
unmatched="error"
{extra}
[[steps]]
name="out"
type="csv-output"
file="out.csv"
[[hops]]
from="events"
to="lookup"
[[hops]]
from="master"
to="typed"
[[hops]]
from="typed"
to="lookup"
[[hops]]
from="lookup"
to="out"
"#
    )
}
fn run(dir: &std::path::Path, definition: &str) -> Result<runner::RunResult, String> {
    runner::run(
        &parse(definition).unwrap(),
        &RunOptions {
            base_dir: dir.into(),
            ..Default::default()
        },
    )
}
/// Small standards-based synthetic workbook, with the same physical dates in
/// each date system (serials differ by 1462). No desktop Excel dependency.
fn workbook(path: &std::path::Path, date1904: bool) {
    use std::io::Write;
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
    let serial = |s: &str| {
        let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        (d - base).num_days() - if date1904 { 1462 } else { 0 }
    };
    let from = serial("2026-01-01");
    let boundary = serial("2026-04-01");
    let sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>key</t></is></c><c r="B1" t="inlineStr"><is><t>from</t></is></c><c r="C1" t="inlineStr"><is><t>until</t></is></c><c r="D1" t="inlineStr"><is><t>amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>001</t></is></c><c r="B2" s="1"><v>{boundary}</v></c><c r="D2" t="inlineStr"><is><t>9007199254740993.20</t></is></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>001</t></is></c><c r="B3" s="1"><v>{from}</v></c><c r="C3" s="1"><v>{boundary}</v></c><c r="D3" t="inlineStr"><is><t>9007199254740993.10</t></is></c></row></sheetData></worksheet>"#
    );
    let book = format!(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookPr date1904="{}"/><sheets><sheet name="prices" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        u8::from(date1904)
    );
    let files = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        ("xl/workbook.xml", &book),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        (
            "xl/styles.xml",
            r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font/></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>"#,
        ),
        ("xl/worksheets/sheet1.xml", &sheet),
    ];
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}
#[test]
fn csv_sqlite_both_excel_epochs_and_pinned_snapshot_give_identical_prices() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(
        d.join("events.csv"),
        "key,at\n001,2026-03-31 23:59:59.999999999\n001,2026-04-01\n001,2026-12-31\n",
    )
    .unwrap();
    std::fs::write(d.join("master.csv"),"key,from,until,amount\n001,2026-04-01,,9007199254740993.20\n001,2026-01-01,2026-04-01,9007199254740993.10\n").unwrap();
    let db = rusqlite::Connection::open(d.join("master.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE prices (key TEXT, [from] TEXT, until TEXT, amount TEXT); INSERT INTO prices VALUES ('001','2026-04-01',NULL,'9007199254740993.20'),('001','2026-01-01','2026-04-01','9007199254740993.10');").unwrap();
    drop(db);
    for epoch in [false, true] {
        workbook(&d.join(format!("prices-{epoch}.xlsx")), epoch);
        let mut src = hoppin_excel::ExcelSource::open(
            d.join(format!("prices-{epoch}.xlsx")),
            Default::default(),
        )
        .unwrap();
        assert_eq!(src.schema().fields[1].ty, DataType::Date);
        let Some(Item::Row(row)) = src.next_item().unwrap() else {
            panic!()
        };
        assert_eq!(row.values[0], text("001"));
        assert_eq!(row.values[1], typed("2026-04-01", DataType::Date));
    }
    let expected = "key,at,price,original_from,n\n001,2026-03-31 23:59:59.999999999,9007199254740993.10,2026-01-01,1\n001,2026-04-01,9007199254740993.20,2026-04-01,1\n001,2026-12-31,9007199254740993.20,2026-04-01,1\n";
    let sources = [
        "type='csv-input'\nfile='master.csv'".to_string(),
        format!(
            "type='db-input'\nurl={}\nquery='SELECT key, [from], until, amount FROM prices'",
            toml::Value::String(format!("sqlite:{}", d.join("master.sqlite").display()))
        ),
        "type='excel-input'\nfile='prices-false.xlsx'\nsheet='prices'".into(),
        "type='excel-input'\nfile='prices-true.xlsx'\nsheet='prices'".into(),
    ];
    for source in sources {
        let answer = run(d, &pipeline(&source, "", "")).unwrap();
        assert_eq!(answer.report.written, 3, "{source}");
        assert_eq!(
            std::fs::read_to_string(d.join("out.csv")).unwrap(),
            expected,
            "{source}"
        );
    }
    let save = "[[steps]]\nname='master'\ntype='csv-input'\nfile='master.csv'\n[[steps]]\nname='types'\ntype='cast'\ncolumns={from='date',until='date',amount='decimal(38,2)'}\n[[steps]]\nname='snapshot'\ntype='reference-output'\nfile='prices.hoppin-ref'\nreference='prices'\nversion='v1'";
    run(d, save).unwrap();
    let hash = hoppin_engine::reference::sha256_file(&d.join("prices.hoppin-ref"))
        .unwrap()
        .0;
    let source = format!(
        "type='reference-input'\nfile='prices.hoppin-ref'\nreference='prices'\nversion='v1'\nsha256='{hash}'"
    );
    let r = run(d, &pipeline(&source, "", "")).unwrap();
    assert_eq!(r.references.len(), 1);
    assert!(r.references[0].data.verified);
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        expected
    );
}
#[test]
fn offset_normalization_to_utc_keeps_dst_fold_instants_distinct() {
    let d = tempfile::tempdir().unwrap();
    let file = "[[steps]]\nname='events'\ntype='data-grid'\ncolumns=['key','at']\nrows=[['A','2026-11-01T01:30:00-04:00'],['A','2026-11-01T01:30:00-05:00'],['A','2026-11-01T15:30:00+09:00']]\n[[steps]]\nname='utc'\ntype='calc'\ncolumns={at=\"zoned_time('UTC', at)\"}\n[[steps]]\nname='master'\ntype='data-grid'\ncolumns=['key','from','until','name']\nrows=[['A','2026-11-01T05:00:00Z','2026-11-01T06:00:00Z','before'],['A','2026-11-01T06:00:00Z','','after']]\n[[steps]]\nname='empty'\ntype='if-null'\ncolumns={until=''}\n[[steps]]\nname='master_utc'\ntype='calc'\ncolumns={from=\"zoned_time('UTC', from)\",until=\"if(until = '', null, zoned_time('UTC', until))\"}\n[[steps]]\nname='lookup'\ntype='lookup'\nfrom='master_utc'\nkeys=['key']\nvalues=['name']\nas-of='at'\nvalid-from='from'\nvalid-to='until'\nmode='error'\nunmatched='error'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n[[hops]]\nfrom='events'\nto='utc'\n[[hops]]\nfrom='utc'\nto='lookup'\n[[hops]]\nfrom='master'\nto='empty'\n[[hops]]\nfrom='empty'\nto='master_utc'\n[[hops]]\nfrom='master_utc'\nto='lookup'\n[[hops]]\nfrom='lookup'\nto='out'";
    let r = run(d.path(), file).unwrap();
    assert_eq!(r.report.written, 3);
    assert_eq!(
        std::fs::read_to_string(d.path().join("out.csv")).unwrap(),
        "key,at,name\nA,2026-11-01 05:30:00,before\nA,2026-11-01 06:30:00,after\nA,2026-11-01 06:30:00,after\n"
    );
}
#[test]
fn invalid_master_rolls_back_parallel_file_outputs() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("events.csv"), "key,at\n001,2026-06-01\n").unwrap();
    std::fs::write(
        d.path().join("master.csv"),
        "key,from,until,amount\n001,2026-01-01,,1.00\n001,2026-04-01,,2.00\n",
    )
    .unwrap();
    std::fs::write(d.path().join("out.csv"), "existing").unwrap();
    let def = pipeline("type='csv-input'\nfile='master.csv'", "", "")
        + "\n[[steps]]\nname='parallel'\ntype='csv-output'\nfile='parallel.csv'\n[[hops]]\nfrom='events'\nto='parallel'";
    assert!(run(d.path(), &def).unwrap_err().contains("overlapping"));
    assert_eq!(
        std::fs::read_to_string(d.path().join("out.csv")).unwrap(),
        "existing"
    );
    assert!(!d.path().join("parallel.csv").exists());
}
