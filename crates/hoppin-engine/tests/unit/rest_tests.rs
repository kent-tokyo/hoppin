use super::*;

#[test]
fn params_and_links() {
    assert_eq!(
        with_param("https://a.test/x?page=1&q=a b", "page", "2"),
        "https://a.test/x?q=a b&page=2"
    );
    assert_eq!(
        with_param("https://a.test/x", "cursor", "ab/c="),
        "https://a.test/x?cursor=ab%2Fc%3D"
    );
    assert_eq!(
        resolve("https://a.test/v1/items?p=1", "/v1/items?p=2"),
        "https://a.test/v1/items?p=2"
    );
    assert_eq!(
        resolve("https://a.test/v1/items?p=1", "?p=2"),
        "https://a.test/v1/items?p=2"
    );
    assert_eq!(
        resolve("https://a.test/v1/items", "more"),
        "https://a.test/v1/more"
    );
    assert_eq!(
        link_next(
            r#"<https://a.test/x?page=2>; rel="next", <https://a.test/x?page=9>; rel="last""#
        ),
        Some("https://a.test/x?page=2".into())
    );
    assert_eq!(link_next(r#"<https://a.test/x?page=9>; rel="last""#), None);
    assert_eq!(
        redact("https://user:pw@a.test/x?key=secret"),
        "https://a.test/x"
    );
}

#[test]
fn link_headers_retries_and_charsets() {
    for header in [
        r#"<https://a.test/x?f=a,b>; rel="next""#,
        "<https://a.test/x?f=a,b>; rel=next",
        r#"<https://a.test/p>; rel="prev, last", <https://a.test/x?f=a,b>; rel="last next""#,
    ] {
        assert_eq!(
            link_next(header),
            Some("https://a.test/x?f=a,b".into()),
            "{header}"
        );
    }
    assert_eq!(retry_wait(1, Some(0)), Duration::from_secs(1));
    assert_eq!(retry_wait(3, None), Duration::from_secs(4));
    assert_eq!(retry_wait(1, Some(7)), Duration::from_secs(7));
    let text = |t: Option<&str>, b: &[u8]| body_text(t, b.to_vec());
    assert_eq!(
        text(Some("application/json; charset=Shift_JIS"), b"\x93\xfa").unwrap(),
        "日"
    );
    assert_eq!(text(None, "é".as_bytes()).unwrap(), "é");
    assert!(text(None, b"\xe9").unwrap_err().contains("UTF-8"));
    assert!(text(Some("text/plain; charset=nope"), b"x").is_err());
}

#[test]
fn checks() {
    let base = RestOptions {
        url: "https://a.test/x".into(),
        ..RestOptions::default()
    };
    assert!(check(&base).is_ok());
    let bad = RestOptions {
        url: "a.test/x".into(),
        ..base.clone()
    };
    assert!(check(&bad).unwrap_err().contains("https://"));
    let bad = RestOptions {
        cursor_param: Some("cursor".into()),
        ..base.clone()
    };
    assert!(check(&bad).unwrap_err().contains("needs `next`"));
    let bad = RestOptions {
        method: Some("PUT".into()),
        ..base.clone()
    };
    assert!(check(&bad).unwrap_err().contains("not supported"));
    let bad = RestOptions {
        body: Some("{}".into()),
        ..base
    };
    assert!(check(&bad).unwrap_err().contains("POST"));
}
