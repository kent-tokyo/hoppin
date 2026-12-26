use super::*;

fn r(s: &str) -> CellRange {
    s.parse().unwrap()
}

#[test]
fn parses_a1_ranges() {
    assert_eq!(
        r("B3:F200"),
        CellRange {
            first_row: 3,
            last_row: Some(200),
            first_col: 1,
            last_col: Some(5)
        }
    );
    assert_eq!(r("$b$3:$f$200"), r("B3:F200"));
    assert_eq!(r("B3:F").last_row, None);
    assert_eq!(r("B3:").last_col, None);
    assert_eq!(r("B3"), r("B3:"));
    let cols = r("A:F");
    assert_eq!(
        (cols.first_row, cols.last_row, cols.last_col),
        (1, None, Some(5))
    );
    let rows = r("3:200");
    assert_eq!(
        (rows.first_col, rows.last_col, rows.last_row),
        (0, None, Some(200))
    );
    assert_eq!(r("AA1:XFD9").first_col, 26);
    assert_eq!(r("AA1:XFD9").last_col, Some(16_383));
}

#[test]
fn rejects_bad_ranges() {
    for bad in ["", "F3:B9", "B9:F3", "B0:F3", "B3:XFE9", "B3-F9", "3B:F9"] {
        assert!(bad.parse::<CellRange>().is_err(), "{bad}");
    }
    let e = "F3:B9".parse::<CellRange>().unwrap_err();
    assert!(e.contains("top-left"), "{e}");
}

/// `replace` keeps the options' `Debug` text in its load fingerprint;
/// files read without a range must keep the text they had before.
#[test]
fn options_debug_without_range_is_unchanged() {
    let d = format!("{:?}", crate::ExcelOptions::default());
    assert!(!d.contains("range"), "{d}");
    assert!(
        d.starts_with("ExcelOptions { sheet: None, header: Auto,"),
        "{d}"
    );
    assert!(d.ends_with("max_memory: None }"), "{d}");
    let with = crate::ExcelOptions {
        range: Some("B3:F9".parse().unwrap()),
        ..Default::default()
    };
    assert!(format!("{with:?}").contains("range"));
}

#[test]
fn column_names_round_trip() {
    for (n, s) in [
        (0, "A"),
        (25, "Z"),
        (26, "AA"),
        (51, "AZ"),
        (52, "BA"),
        (701, "ZZ"),
        (702, "AAA"),
        (16_383, "XFD"),
    ] {
        assert_eq!(column_name(n), s);
    }
    for s in ["B3:F200", "B3:F", "B3:", "A1:200"] {
        assert_eq!(r(&r(s).to_string()), r(s), "{s}");
    }
}
