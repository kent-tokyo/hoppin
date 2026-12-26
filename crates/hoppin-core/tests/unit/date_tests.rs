use super::*;

fn d(y: u16, m: u8, day: u8) -> Option<Date> {
    Date::new(y, m, day)
}

#[test]
fn western() {
    assert_eq!(parse_date("2026-11-04"), d(2026, 11, 4));
    assert_eq!(parse_date("2026/11/4"), d(2026, 11, 4));
    assert_eq!(parse_date("2026.11.04"), d(2026, 11, 4));
    assert_eq!(parse_date("20261104"), d(2026, 11, 4));
    assert_eq!(parse_date("2026年11月4日"), d(2026, 11, 4));
    assert_eq!(parse_date(" 2024/2/29 "), d(2024, 2, 29));
    for bad in [
        "2026/2/29",
        "2026-13-01",
        "2026-11",
        "11/04/2026",
        "abc",
        "2026/11/04/1",
        "",
    ] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
}

#[test]
fn japanese_eras() {
    assert_eq!(parse_date("令和8年11月4日"), d(2026, 11, 4));
    assert_eq!(parse_date("令和元年5月1日"), d(2019, 5, 1));
    assert_eq!(parse_date("平成31年4月30日"), d(2019, 4, 30));
    assert_eq!(parse_date("昭和64年1月7日"), d(1989, 1, 7));
    assert_eq!(parse_date("R8.11.4"), d(2026, 11, 4));
    assert_eq!(parse_date("R08/11/04"), d(2026, 11, 4));
    assert_eq!(parse_date("H31-04-30"), d(2019, 4, 30));
    // Before the era began.
    assert_eq!(parse_date("令和元年4月30日"), None);
    assert_eq!(parse_date("令和0年5月1日"), None);
    assert_eq!(parse_date("R8年11月4日"), None);
}

#[test]
fn timestamps() {
    let t = parse_timestamp("2026-11-04 09:30:15").unwrap();
    assert_eq!(t.to_string(), "2026-11-04 09:30:15");
    let t = parse_timestamp("2026/11/04T9:30").unwrap();
    assert_eq!(t.to_string(), "2026-11-04 09:30:00");
    let t = parse_timestamp("2026-11-04 09:30:15.120").unwrap();
    assert_eq!(t.to_string(), "2026-11-04 09:30:15.12");
    let t = parse_timestamp("令和8年11月4日 23:59:59").unwrap();
    assert_eq!(t.date, Date::new(2026, 11, 4).unwrap());
    for bad in [
        "2026-11-04",
        "2026-11-04 24:00",
        "2026-11-04 9:5",
        "2026-11-04 09:30Z",
    ] {
        assert_eq!(parse_timestamp(bad), None, "{bad}");
    }
}

#[test]
fn hungarian_and_european() {
    assert_eq!(parse_date("2026.12.16."), d(2026, 12, 16));
    assert_eq!(parse_date("2026. 12. 16."), d(2026, 12, 16));
    assert_eq!(parse_date("2026. 12. 16"), d(2026, 12, 16));
    assert_eq!(parse_date("2026.1.5."), d(2026, 1, 5));
    let t = parse_timestamp("2026. 12. 16. 14:30:00").unwrap();
    assert_eq!(t.to_string(), "2026-12-16 14:30:00");
    let t = parse_timestamp("2026.12.16. 9:05").unwrap();
    assert_eq!(t.to_string(), "2026-12-16 09:05:00");
    // Year last: only with an order.
    for s in ["16.12.2026", "16/12/2026", "12/16/2026", "16-12-2026"] {
        assert_eq!(parse_date(s), None, "{s}");
    }
    let dmy = |s: &str| parse_date_with(s, DateOrder::Dmy);
    assert_eq!(dmy("16.12.2026"), d(2026, 12, 16));
    assert_eq!(dmy("16.12.2026."), d(2026, 12, 16));
    assert_eq!(dmy("16/12/2026"), d(2026, 12, 16));
    assert_eq!(dmy("1-2-2026"), d(2026, 2, 1));
    assert_eq!(dmy("2026-12-16"), d(2026, 12, 16));
    assert_eq!(dmy("12/16/2026"), None);
    assert_eq!(dmy("16.12.26"), None);
    assert_eq!(dmy("31.02.2026"), None);
    let mdy = |s: &str| parse_date_with(s, DateOrder::Mdy);
    assert_eq!(mdy("12/16/2026"), d(2026, 12, 16));
    assert_eq!(mdy("16/12/2026"), None);
    assert_eq!(mdy("2026/12/16"), d(2026, 12, 16));
    let t = parse_timestamp_with("16.12.2026 14:30", DateOrder::Dmy).unwrap();
    assert_eq!(t.to_string(), "2026-12-16 14:30:00");
    assert_eq!("DMY".parse::<DateOrder>(), Ok(DateOrder::Dmy));
    assert!("dym".parse::<DateOrder>().is_err());
    // Not dates.
    for s in ["2026..12.16", "2026. 12.", "1.234.567", "12.50"] {
        assert_eq!(parse_date(s), None, "{s}");
    }
}
