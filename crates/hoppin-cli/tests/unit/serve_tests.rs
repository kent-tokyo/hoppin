use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn a_token_is_asked_for_from_other_computers() {
    let local = parse(&s(&[])).unwrap().unwrap();
    let open = parse(&s(&["--host", "0.0.0.0"])).unwrap().unwrap();
    let off = parse(&s(&["--host", "0.0.0.0", "--no-auth"]))
        .unwrap()
        .unwrap();
    assert_eq!(token(&local, None).unwrap(), None);
    assert_eq!(token(&open, None).unwrap().unwrap().len(), 48);
    assert_eq!(token(&off, None).unwrap(), None);
    let set = Some("abcdefgh12345678".to_string());
    assert_eq!(token(&local, set.clone()).unwrap(), set);
    assert!(token(&local, Some("short".into())).is_err());
}

#[test]
fn plan_view_from_replace_plan() {
    let v = crate::serve_replace::plan_view(&s(&[
        "--table",
        "DB.S.T",
        "--month-column",
        "YM",
        "--columns",
        "YM,店舗,金額",
        "--period",
        "202610,202611",
        "--today",
        "202612",
        "/data/売上_202611.csv",
    ]))
    .unwrap();
    let rows: Vec<_> = v
        .months
        .iter()
        .map(|m| (m.month.as_str(), m.action))
        .collect();
    assert_eq!(rows, [("202610", "skip"), ("202611", "replace")]);
    assert_eq!(v.run_month, "202612");
    assert!(v.sql.contains("DELETE"), "{}", v.sql);
}

#[test]
fn defaults_to_localhost() {
    let a = parse(&[]).unwrap().unwrap();
    assert_eq!(a.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(a.port, DEFAULT_PORT);
    assert!(!a.open);
}

#[test]
fn options() {
    let a = parse(&s(&["--port", "8080", "--host", "0.0.0.0", "--open"]))
        .unwrap()
        .unwrap();
    assert_eq!(a.port, 8080);
    assert!(a.host.is_unspecified());
    assert!(a.open);
    assert!(parse(&s(&["--help"])).unwrap().is_none());
    assert!(parse(&s(&["--port", "x"])).is_err());
    assert!(parse(&s(&["--bogus"])).is_err());
}

#[test]
fn history_options() {
    let a = parse(&[]).unwrap().unwrap();
    assert_eq!((a.history, a.no_history, a.keep_days), (None, false, 90));
    let a = parse(&s(&["--history", "h.sqlite", "--keep-days", "365"]))
        .unwrap()
        .unwrap();
    assert_eq!(a.history.as_deref(), Some(std::path::Path::new("h.sqlite")));
    assert_eq!(a.keep_days, 365);
    assert!(parse(&s(&["--no-history"])).unwrap().unwrap().no_history);
    assert!(parse(&s(&["--no-keychain"])).unwrap().unwrap().no_keychain);
    assert!(parse(&s(&["--keep-days", "-1"])).is_err());
}
