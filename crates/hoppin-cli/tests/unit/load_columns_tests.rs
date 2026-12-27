use super::*;
use chrono::TimeZone;

fn at() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 16, 23, 30, 5).unwrap()
}

fn one(spec: &str, default: Option<Zone>) -> Value {
    let a = parse(spec).unwrap();
    resolve(&[a], at(), default, "hoppin-1").remove(0).value
}

#[test]
fn now_in_a_time_zone() {
    assert_eq!(
        one("LOADED_AT=now(Asia/Shanghai)", None),
        Value::Fixed("2026-12-17 07:30:05".into())
    );
    assert_eq!(
        one("LOADED_AT=now(北京时间)", None),
        Value::Fixed("2026-12-17 07:30:05".into())
    );
    assert_eq!(
        one("LOADED_AT=now（JST）", None),
        Value::Fixed("2026-12-17 08:30:05".into())
    );
    assert_eq!(
        one("LOADED_AT=now(UTC)", None),
        Value::Fixed("2026-12-16 23:30:05".into())
    );
    assert_eq!(
        one("LOADED_AT=now-tz(+08:00)", None),
        Value::Fixed("2026-12-17 07:30:05 +08:00".into())
    );
    assert_eq!(
        one("D=today(America/New_York)", None),
        Value::Fixed("2026-12-16".into())
    );
}

#[test]
fn default_zone_is_used_without_one() {
    let jst = parse_zone("JST").ok();
    assert_eq!(
        one("LOADED_AT=now", jst),
        Value::Fixed("2026-12-17 08:30:05".into())
    );
    // The column's own zone wins.
    assert_eq!(
        one("LOADED_AT=now(UTC)", jst),
        Value::Fixed("2026-12-16 23:30:05".into())
    );
}

#[test]
fn other_values() {
    assert_eq!(one("ID=load-id", None), Value::Fixed("hoppin-1".into()));
    assert_eq!(
        one("店舗=text:東京支店", None),
        Value::Fixed("東京支店".into())
    );
    // Everything after `text:` is kept, `=` and spaces too.
    assert_eq!(one("N=text: a=b ", None), Value::Fixed(" a=b ".into()));
    let f = one("SRC=file", None);
    assert_eq!(
        f.for_file("data/売上_202611.xlsx", Some("明細")).as_deref(),
        Some("売上_202611.xlsx")
    );
    assert_eq!(
        one("P=path", None).for_file("data/a.csv", None).as_deref(),
        Some("data/a.csv")
    );
    let s = one("S=sheet", None);
    assert_eq!(s.for_file("a.xlsx", Some("明細")).as_deref(), Some("明細"));
    assert_eq!(s.for_file("a.csv", None), None);
}

#[test]
fn bad_specs() {
    for (spec, want) in [
        ("LOADED_AT", "NAME=VALUE"),
        ("=now", "empty"),
        ("X=yesterday", "unknown value"),
        ("X=now(CST)", "ambiguous"),
        ("X=now(Mars/Base)", "unknown time zone"),
        ("X=file(JST)", "only now"),
        ("X=now(JST", "missing ')'"),
    ] {
        let e = parse(spec).unwrap_err();
        assert!(e.contains(want), "{spec}: {e}");
    }
}

#[test]
fn names_are_checked() {
    let a = |s: &str| parse(s).unwrap();
    let cols = vec!["年月".to_string(), "金額".to_string()];
    let sums = vec!["金額".to_string()];
    assert!(check(&[a("X=now"), a("Y=file")], &cols, &sums, Some("年月")).is_ok());
    for (added, want) in [
        (vec![a("X=now"), a("X=file")], "more than once"),
        (vec![a("金額=text:0")], "also in --columns"),
        (vec![a("S=text:0")], "--sum-columns"),
        (vec![a("P=text:202611")], "period column"),
    ] {
        let sums = vec!["S".to_string()];
        let e = check(&added, &cols, &sums, Some("P")).unwrap_err();
        assert!(e.contains(want), "{e}");
    }
}

#[test]
fn column_maps() {
    let m = ColumnMap::parse("年月, sales_no = 売上番号 ,amount=金額,").unwrap();
    assert_eq!(m.targets, ["年月", "sales_no", "amount"]);
    assert_eq!(m.sources, ["年月", "売上番号", "金額"]);
    assert!(m.renames());
    assert_eq!(
        m.report(),
        "-- column: sales_no <- 売上番号 (file column)\n\
             -- column: amount <- 金額 (file column)\n"
    );
    assert_eq!(m.label(), "; columns sales_no=売上番号, amount=金額");
    let plain = ColumnMap::parse("a,b").unwrap();
    assert!(!plain.renames());
    assert_eq!(plain.label(), "");
    for bad in ["=売上番号", "sales_no=", "a,="] {
        assert!(
            ColumnMap::parse(bad)
                .unwrap_err()
                .contains("TARGET=FILE_COLUMN")
        );
    }
    for bad in ["a=#0", "a=#x", "a=#"] {
        assert!(
            ColumnMap::parse(bad).unwrap_err().contains("position"),
            "{bad}"
        );
    }
    let p = ColumnMap::parse("年月,amount=金額,x")
        .unwrap()
        .by_position();
    assert_eq!(p.sources, ["#1", "金額", "#3"]);
    assert_eq!(p.label(), "; columns 年月=#1, amount=金額, x=#3");
    assert!(parse_match("position").unwrap());
    assert!(!parse_match("name").unwrap());
    assert!(parse_match("order").is_err());
}

#[test]
fn columns_by_name_or_position() {
    let h: Vec<String> = ["金額", " 年月 ", "メモ"].map(String::from).to_vec();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        column_index("f", &h, &s(&["年月", "金額"])).unwrap(),
        [1, 0]
    );
    assert_eq!(column_index("f", &h, &s(&["#3", "#1"])).unwrap(), [2, 0]);
    let e = column_index("f", &h, &s(&["#4"])).unwrap_err();
    assert!(e.contains("has 3 columns"), "{e}");
    let e = column_index("f", &h, &s(&["売上"])).unwrap_err();
    assert!(e.contains("not found in the header"), "{e}");
}

#[test]
fn label_has_definitions_not_values() {
    let added = vec![parse("LOADED_AT=now(Asia/Shanghai)").unwrap()];
    assert_eq!(label(&added), "; add LOADED_AT=now(Asia/Shanghai)");
    assert_eq!(label(&[]), "");
    let r = resolve(&added, at(), None, "x");
    assert_eq!(
        report(&r),
        "-- added column: LOADED_AT = 2026-12-17 07:30:05 (now(Asia/Shanghai))\n"
    );
}
