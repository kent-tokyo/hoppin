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
