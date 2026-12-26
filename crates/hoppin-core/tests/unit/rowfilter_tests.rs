use super::*;

fn header(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn parses_rules() {
    assert_eq!(
        Rule::parse("店舗=合計|小計").unwrap(),
        Rule::Equals {
            column: "店舗".into(),
            values: vec!["合計".into(), "小計".into()]
        }
    );
    assert_eq!(
        Rule::parse("売上番号=").unwrap(),
        Rule::Equals {
            column: "売上番号".into(),
            values: vec!["".into()]
        }
    );
    assert_eq!(
        Rule::parse("区分~計").unwrap(),
        Rule::Contains {
            column: "区分".into(),
            text: "計".into()
        }
    );
    // `=` inside a contains value and `~` inside an equals value.
    assert_eq!(
        Rule::parse("備考~a=b").unwrap(),
        Rule::Contains {
            column: "備考".into(),
            text: "a=b".into()
        }
    );
    let e = Rule::parse("合計").unwrap_err();
    assert!(e.contains("--skip-rows 店舗=合計"), "{e}");
    let e = Rule::parse("=合計").unwrap_err();
    assert!(e.contains("column name"), "{e}");
    let e = Rule::parse("店舗~").unwrap_err();
    assert!(e.contains("店舗="), "{e}");
}

#[test]
fn total_labels_in_four_languages() {
    for t in [
        "合計",
        "【小計】",
        "東京都 小計",
        "11月合計",
        "総計：",
        "計",
        "合计",
        "總計",
        "소계",
        "서울 합계",
        "Total",
        "Grand Total",
        "SUBTOTAL",
        "(合計)",
    ] {
        assert!(is_total_label(t), "{t}");
    }
    for t in [
        "",
        "合計金額",
        "Totally Fresh Foods",
        "計画部",
        "本店",
        "1,234",
        "total amount",
        "Tokyo Total Store",
    ] {
        assert!(!is_total_label(t), "{t}");
    }
}

#[test]
fn skips_and_reports() {
    let mut f = RowFilter::new(vec![
        Rule::parse("売上番号=").unwrap(),
        Rule::parse("区分=返品|テスト").unwrap(),
        Rule::Totals,
    ]);
    let h = header(&["売上番号", "区分", "店舗", "金額"]);
    let pos = f.bind("a.csv", &h).unwrap();
    let rows: [[Option<&str>; 4]; 5] = [
        [Some("1"), Some("通常"), Some("本店"), Some("100")],
        [None, Some("通常"), Some("合計"), Some("100")],
        [Some("2"), Some(" 返品 "), Some("本店"), Some("-5")],
        [Some("3"), Some("通常"), Some("【小計】"), Some("95")],
        [Some("4"), Some("通常"), Some("新宿店"), Some("7")],
    ];
    let kept: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(i, r)| !f.check(&pos, &r[..], "a.csv", *i as u64 + 2))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(kept, [0, 4]);
    assert_eq!(f.skipped, 3);
    assert_eq!(
        f.summary().unwrap(),
        "skipped 3 rows: a.csv row 3 (売上番号 is empty), a.csv row 4 (区分=返品), \
             a.csv row 5 (total row (【小計】))"
    );
}

#[test]
fn unknown_column_lists_the_columns() {
    let f = RowFilter::new(vec![Rule::parse("店=合計").unwrap()]);
    let e = f
        .bind("売上_202611.xlsx", &header(&["売上番号", "店舗名"]))
        .unwrap_err();
    assert!(e.contains("売上_202611.xlsx"), "{e}");
    assert!(e.contains("Did you mean \"店舗名\"?"), "{e}");
    assert!(e.contains("売上番号, 店舗名"), "{e}");
}
