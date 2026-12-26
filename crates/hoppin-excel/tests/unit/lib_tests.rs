use super::*;

#[test]
fn names() {
    let cells = vec![
        Cell::Text(" 売上\n金額 ".into()),
        Cell::Null,
        Cell::Text("得意先".into()),
        Cell::Text("得意先".into()),
    ];
    assert_eq!(
        make_names(&cells, 5),
        vec!["売上 金額", "column_2", "得意先", "得意先_2", "column_5"]
    );
}

#[test]
fn options() {
    assert_eq!("2".parse::<SheetRef>(), Ok(SheetRef::Index(2)));
    assert_eq!(
        "売上".parse::<SheetRef>(),
        Ok(SheetRef::Name("売上".into()))
    );
    assert!("0".parse::<SheetRef>().is_err());
    assert_eq!("3".parse::<HeaderRow>(), Ok(HeaderRow::Row(3)));
    assert_eq!("none".parse::<HeaderRow>(), Ok(HeaderRow::None));
    assert!("0".parse::<HeaderRow>().is_err());
}
