use super::*;

#[test]
fn exact_wide_decimals_compare_by_value() {
    let decimal = |s: &str| Value::decimal(s).unwrap();
    assert_eq!(
        compare(
            &decimal("99999999999999999999999999999"),
            &decimal("100000000000000000000000000000")
        ),
        Ordering::Less
    );
    assert_eq!(
        compare(
            &decimal("-99999999999999999999999999999"),
            &decimal("-100000000000000000000000000000")
        ),
        Ordering::Greater
    );
    assert_eq!(
        compare(
            &decimal("0.0000000000000000000000000000000000001"),
            &decimal("0")
        ),
        Ordering::Greater
    );
    assert_eq!(compare(&decimal("-0.000"), &Value::Int(0)), Ordering::Equal);
    assert_eq!(
        compare(&decimal("001.20"), &decimal("1.2")),
        Ordering::Equal
    );
}

#[test]
fn checkpoint_selects_largest_wide_value_and_key() {
    let point = Point::new("orders", settings("version", &["id"]), None);
    let value = |s: &str| Value::decimal(s).unwrap();
    point.see(&value("99999999999999999999999999999"), vec![value("8")]);
    point.see(&value("100000000000000000000000000000"), vec![value("1")]);
    point.see(
        &value("100000000000000000000000000000"),
        vec![value("99999999999999999999999999999")],
    );
    point.see(
        &value("100000000000000000000000000000"),
        vec![value("100000000000000000000000000000")],
    );
    let mark = point.next().unwrap();
    assert_eq!(mark.value, "100000000000000000000000000000");
    assert_eq!(
        mark.key[0].value.as_deref(),
        Some("100000000000000000000000000000")
    );
}

fn settings(column: &str, key: &[&str]) -> Settings {
    Settings {
        column: column.into(),
        key: key.iter().map(|k| k.to_string()).collect(),
        ..Settings::default()
    }
}

fn q(s: &str) -> String {
    format!("\"{s}\"")
}

fn same(e: &str) -> String {
    e.to_string()
}

fn lit(s: &str, k: Kind) -> String {
    match k {
        Kind::Timestamp => format!("TIMESTAMP '{s}'"),
        _ => format!("'{s}'"),
    }
}

/// Text keys and text columns compare in binary order on both sides.
#[test]
fn text_in_binary_order() {
    let bin = |e: &str| format!("BIN({e})");
    let ts = |s: &str| Value::Timestamp(parse_timestamp(s).unwrap());
    let p = Point::new("s", settings("updated", &["shop", "no"]), None);
    // Code points: `b` after `C`, `é` after `z`.
    p.see(
        &ts("2026-12-17 12:00:00"),
        vec![Value::Text("C".into()), Value::Int(1)],
    );
    p.see(
        &ts("2026-12-17 12:00:00"),
        vec![Value::Text("b".into()), Value::Int(1)],
    );
    assert_eq!(p.next().unwrap().key[0].value.as_deref(), Some("b"));
    let p = Point::new("s", settings("updated", &["shop", "no"]), p.next());
    assert_eq!(
        p.condition(q, lit, bin).unwrap().unwrap(),
        "(\"updated\" > TIMESTAMP '2026-12-17 12:00:00' OR (\"updated\" = TIMESTAMP '2026-12-17 12:00:00' AND (BIN(\"shop\") > BIN('b') OR (BIN(\"shop\") = BIN('b') AND \"no\" > 1))))"
    );
    // A text column itself.
    let p = Point::new("s", settings("code", &[]), None);
    for v in ["z", "é", "Z"] {
        p.see(&Value::Text(v.into()), vec![]);
    }
    let m = p.next().unwrap();
    assert_eq!(m.value, "é");
    let p = Point::new("s", settings("code", &[]), Some(m));
    assert_eq!(
        p.condition(q, lit, bin).unwrap().unwrap(),
        "BIN(\"code\") > BIN('é')"
    );
    // UTF-16 code units (SQL Server): U+FF71 after U+20BB7.
    for (utf16, want) in [(false, "𠮷"), (true, "ｱ")] {
        let p = Point::new("s", settings("code", &[]), None);
        if utf16 {
            p.utf16_text();
        }
        for v in ["ｱ", "𠮷"] {
            p.see(&Value::Text(v.into()), vec![]);
        }
        assert_eq!(p.next().unwrap().value, want);
    }
}

#[test]
fn warns_without_a_key() {
    let p = Point::new("在庫", settings("updated", &[]), None);
    let w = p.no_key_warning(Some("stock")).unwrap();
    assert!(w.contains("table `stock` has no primary key"), "{w}");
    assert!(
        w.contains("incremental-key") && w.contains("lookback"),
        "{w}"
    );
    assert!(
        p.no_key_warning(None)
            .unwrap()
            .contains("a query has no primary key")
    );
    p.default_key(vec!["id".into()]);
    assert_eq!(p.no_key_warning(Some("stock")), None);
    let s = Settings {
        lookback: Some(Lookback::parse("10m").unwrap()),
        ..settings("updated", &[])
    };
    assert_eq!(Point::new("x", s, None).no_key_warning(None), None);
}

#[test]
fn names_and_order() {
    assert_eq!(
        state_file(Path::new("jobs/売上.hoppin.toml")),
        Path::new("jobs/売上.hoppin.state.json")
    );
    assert_eq!(
        compare(&Value::Int(9), &Value::Decimal("10.5".into())),
        Ordering::Less
    );
    assert_eq!(
        compare(
            &Value::Date(Date::new(2026, 12, 1).unwrap()),
            &Value::Date(Date::new(2026, 11, 30).unwrap())
        ),
        Ordering::Greater
    );
    let p = Point::new("s", settings("id", &[]), None);
    assert_eq!(p.next(), None);
    for v in [Value::Int(3), Value::Null, Value::Int(12), Value::Int(7)] {
        p.see(&v, vec![]);
    }
    let m = p.next().unwrap();
    assert_eq!((m.value.as_str(), m.kind), ("12", Kind::Number));
    let p = Point::new("s", settings("id", &[]), Some(m));
    assert_eq!(p.condition(q, lit, same).unwrap().unwrap(), "\"id\" > 12");
}

/// Rows with the same timestamp as the last row are told apart by the
/// key, so a row added later with that timestamp is still read.
#[test]
fn same_timestamp_uses_the_key() {
    let p = Point::new("s", settings("updated", &["id"]), None);
    let ts = |s: &str| Value::Timestamp(parse_timestamp(s).unwrap());
    p.see(&ts("2026-12-17 12:00:00"), vec![Value::Int(1)]);
    p.see(&ts("2026-12-17 11:00:00"), vec![Value::Int(9)]);
    let m = p.next().unwrap();
    assert_eq!(m.value, "2026-12-17 12:00:00");
    assert_eq!(m.key[0].value.as_deref(), Some("1"));
    let p = Point::new("s", settings("updated", &["id"]), Some(m.clone()));
    assert_eq!(
        p.condition(q, lit, same).unwrap().unwrap(),
        "(\"updated\" > TIMESTAMP '2026-12-17 12:00:00' OR (\"updated\" = TIMESTAMP '2026-12-17 12:00:00' AND \"id\" > 1))"
    );
    // Same value: the higher key wins.
    p.see(&ts("2026-12-17 12:00:00"), vec![Value::Int(2)]);
    p.see(&ts("2026-12-17 12:00:00"), vec![Value::Int(5)]);
    p.see(&ts("2026-12-17 12:00:00"), vec![Value::Int(3)]);
    assert_eq!(p.next().unwrap().key[0].value.as_deref(), Some("5"));

    // Two key columns.
    let mut m2 = m.clone();
    m2.key = vec![
        Saved::of("shop", &Value::Text("東京".into())),
        Saved::of("no", &Value::Int(7)),
    ];
    let p = Point::new("s", settings("updated", &["shop", "no"]), Some(m2));
    assert!(
        p.condition(q, lit, same)
            .unwrap()
            .unwrap()
            .ends_with("AND (\"shop\" > '東京' OR (\"shop\" = '東京' AND \"no\" > 7))))")
    );

    // A mark saved without a key (older Hoppin) reads `>` once.
    let mut old = m.clone();
    old.key.clear();
    let p = Point::new("s", settings("updated", &["id"]), Some(old));
    assert_eq!(
        p.condition(q, lit, same).unwrap().unwrap(),
        "\"updated\" > TIMESTAMP '2026-12-17 12:00:00'"
    );
    // The primary key comes in when no key was given.
    let p = Point::new("s", settings("updated", &[]), Some(m));
    p.default_key(vec!["id".into()]);
    assert!(
        p.condition(q, lit, same)
            .unwrap()
            .unwrap()
            .contains("\"id\" > 1")
    );
}

#[test]
fn lookback_and_nulls() {
    let mark = |v: &str, numeric: bool| Mark {
        column: "c".into(),
        value: v.into(),
        kind: if numeric { Kind::Number } else { Kind::Text },
        key: vec![],
    };
    let with = |lb: &str, m: Mark, nulls| {
        let s = Settings {
            column: "c".into(),
            lookback: Some(Lookback::parse(lb).unwrap()),
            nulls_every_run: nulls,
            ..Settings::default()
        };
        Point::new("s", s, Some(m)).condition(q, lit, same)
    };
    assert_eq!(
        with("30m", mark("2026-12-17 00:10:00.5", false), false)
            .unwrap()
            .unwrap(),
        "\"c\" >= TIMESTAMP '2026-12-16 23:40:00.5'"
    );
    assert_eq!(
        with("36h", mark("2026-03-01", false), true)
            .unwrap()
            .unwrap(),
        "(\"c\" >= '2026-02-27' OR \"c\" IS NULL)"
    );
    assert_eq!(
        with("1000", mark("5000.5", true), false).unwrap().unwrap(),
        "\"c\" >= 4000.5"
    );
    assert!(
        with("2d", mark("5000", true), false)
            .unwrap_err()
            .contains("number")
    );
    assert!(
        with("10", mark("2026-12-01", false), false)
            .unwrap_err()
            .contains("30m")
    );
    assert!(Lookback::parse("2 weeks").unwrap_err().contains("\"3d\""));
    assert!(Lookback::parse("-5").is_err());
    assert!(Lookback::parse("9223372036854775807d").is_err());
    assert!(with("1d", mark("0001-01-01", false), false).is_err());
    assert!(with("1s", mark("0001-01-01 00:00:00", false), false).is_err());
    assert!(with("9223372036854775807s", mark("2026-12-17", false), false).is_err());

    // With lookback the mark never moves back.
    let s = Settings {
        column: "c".into(),
        lookback: Some(Lookback::Number(10.into())),
        ..Settings::default()
    };
    let p = Point::new("s", s, Some(mark("100", true)));
    p.see(&Value::Int(95), vec![]);
    assert_eq!(p.next().unwrap().value, "100");

    // Nothing saved yet: read everything (NULLs too).
    let p = Point::new("s", settings("c", &[]), None);
    assert_eq!(p.condition(q, lit, same).unwrap(), None);
}

#[test]
fn save_and_load() {
    let dir = std::env::temp_dir().join(format!("hoppin-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.hoppin.state.json");
    let _ = std::fs::remove_file(&path);
    assert_eq!(load(&path).unwrap(), []);
    let m = |c: &str, v: &str, n: bool| Mark {
        column: c.into(),
        value: v.into(),
        kind: if n { Kind::Number } else { Kind::Timestamp },
        key: vec![],
    };
    let mut with_key = m("更新日時", "2026-12-01 10:00:00", false);
    with_key.key = vec![Saved::of("伝票番号", &Value::Text("A-1".into()))];
    save(&path, &[("注文".into(), with_key.clone())]).unwrap();
    save(&path, &[("顧客".into(), m("id", "42", true))]).unwrap();
    let all = load(&path).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all.iter().find(|(s, _)| s == "注文").unwrap().1, with_key);
    assert!(!dir.join("a.hoppin.state.json.tmp").exists());

    // Broken files say how to recover.
    for broken in [
        "{}",
        "{\"checkpoints\": {\"x\": {\"value\": \"1\"}}}",
        "{\"chec",
    ] {
        std::fs::write(&path, broken).unwrap();
        let e = load(&path).unwrap_err();
        assert!(e.contains("--full") && e.contains("backup"), "{e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zoned_values_compare_by_the_moment() {
    let settings = Settings {
        column: "AT".into(),
        ..Settings::default()
    };
    let p = Point::new("in", settings.clone(), None);
    p.zoned_columns(vec!["at".into()]);
    // 17:00 in Tokyo is before 09:00 UTC.
    p.see(&Value::Text("2026-12-26 09:00:00+00:00".into()), Vec::new());
    p.see(&Value::Text("2026-12-26 17:00:00+09:00".into()), Vec::new());
    let mark = p.next().unwrap();
    assert_eq!(mark.value, "2026-12-26 09:00:00+00:00");
    assert_eq!(mark.kind, Kind::Zoned);

    let condition = |p: &Point| {
        p.condition(
            str::to_string,
            |v, k| format!("{k:?}({v})"),
            |e| format!("BIN({e})"),
        )
        .unwrap()
        .unwrap()
    };
    // Saved by a version that read the column as UTC without an offset.
    let old = Mark {
        column: "AT".into(),
        value: "2026-12-26 08:00:00".into(),
        kind: Kind::Text,
        key: Vec::new(),
    };
    let p = Point::new("in", settings.clone(), Some(old));
    p.zoned_columns(vec!["AT".into()]);
    assert_eq!(condition(&p), "AT > Zoned(2026-12-26 08:00:00+00:00)");

    // `lookback` keeps the offset.
    let lookback = Settings {
        lookback: Some(Lookback::parse("30m").unwrap()),
        ..settings
    };
    let p = Point::new("in", lookback, Some(mark));
    p.zoned_columns(vec!["AT".into()]);
    assert_eq!(condition(&p), "AT >= Zoned(2026-12-26 08:30:00+00:00)");
}

/// What the Lean model of `formal/checkpoint/` is compared with: the SQL
/// condition after a mark, and the mark saved after some rows.
#[test]
fn checkpoint_cases() {
    use std::fmt::Write as _;
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let text = |v: &Value| match v {
        Value::Null => "N".to_string(),
        v => v.to_string(),
    };
    let names = ["k1", "k2", "k3"];
    let mut cases = String::new();
    for _ in 0..6000 {
        let keys = below(4) as usize;
        let mut value = |nullable: bool| match below(if nullable { 5 } else { 4 }) {
            4 => Value::Null,
            n => Value::Int(n as i64 - 1),
        };
        let mut row = || {
            let at = value(true);
            (at, (0..keys).map(|_| value(true)).collect::<Vec<_>>())
        };
        let written =
            |at: &str, key: &[Value]| key.iter().fold(at.to_string(), |s, k| s + ":" + &text(k));

        let (old_at, old_key) = row();
        let old = (!matches!(old_at, Value::Null)).then(|| Mark {
            column: "at".into(),
            value: old_at.to_string(),
            kind: Kind::Number,
            key: names
                .iter()
                .zip(&old_key)
                .map(|(c, v)| Saved {
                    column: (*c).into(),
                    value: (!matches!(v, Value::Null)).then(|| v.to_string()),
                    kind: Kind::Number,
                })
                .collect(),
        });
        let rows: Vec<_> = (0..(keys + 1) % 7)
            .chain(0..old_key.len())
            .map(|_| row())
            .collect();
        let written_mark = |m: &Option<Mark>| match m {
            None => "-".to_string(),
            Some(m) => m.key.iter().fold(m.value.clone(), |s, k| {
                s + ":" + k.value.as_deref().unwrap_or("N")
            }),
        };

        let settings = Settings {
            column: "at".into(),
            key: names[..keys].iter().map(|s| s.to_string()).collect(),
            nulls_every_run: old_at == Value::Int(0),
            ..Settings::default()
        };
        let point = Point::new("s", settings.clone(), old.clone());
        if let Some(sql) = point
            .condition(str::to_string, |v, _| v.to_string(), str::to_string)
            .unwrap()
        {
            let nulls = u8::from(settings.nulls_every_run);
            writeln!(cases, "where\t{nulls}\t{}\t{sql}", written_mark(&old)).unwrap();
        }
        for (at, key) in &rows {
            point.see(at, key.clone());
        }
        let read: Vec<String> = rows.iter().map(|(a, k)| written(&text(a), k)).collect();
        writeln!(
            cases,
            "next\t{}\t{}\t{}",
            written_mark(&old),
            read.join(";"),
            written_mark(&point.next())
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_CHECKPOINT_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}

#[test]
fn a_key_shared_by_the_last_rows_is_pointed_out() {
    let point = Point::new("orders", settings("version", &["id"]), None);
    let v = |n: i64| Value::Int(n);
    point.see(&v(1), vec![v(1)]);
    point.see(&v(1), vec![v(1)]);
    assert!(point.shared_key_warning().is_some());
    // A later row: only the last one decides where the next run starts.
    point.see(&v(2), vec![v(1)]);
    assert!(point.shared_key_warning().is_none());
    point.see(&v(2), vec![v(2)]);
    assert!(point.shared_key_warning().is_none());
    point.see(&v(2), vec![v(2)]);
    let why = point.shared_key_warning().unwrap();
    assert!(why.contains("`id`"), "{why}");
}
