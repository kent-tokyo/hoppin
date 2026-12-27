#[test]
fn custom_methods() {
    assert_eq!(super::method("list").unwrap(), "LIST");
    assert_eq!(super::method("PROPFIND").unwrap(), "PROPFIND");
    assert!(super::method("GET X").is_err());
    assert!(super::method("").is_err());
}

use super::*;

#[test]
fn settings_are_checked() {
    let o = HttpOptions::default();
    assert!(check(&o).unwrap_err().contains("url-column"));
    let o = HttpOptions {
        url: Some("ftp://x".into()),
        ..Default::default()
    };
    assert!(check(&o).unwrap_err().contains("http://"));
    let o = HttpOptions {
        url: Some("https://x".into()),
        method: Some("FE TCH".into()),
        ..Default::default()
    };
    assert!(check(&o).unwrap_err().contains("GET, POST"));
    let o = HttpOptions {
        url: Some("${API}/x".into()),
        method: Some("post".into()),
        ..Default::default()
    };
    assert!(check(&o).is_ok());
}

#[test]
fn required_body_stops_before_any_http_request() {
    let options = HttpOptions {
        url: Some("http://127.0.0.1:1/private".into()),
        method: Some("POST".into()),
        body_column: Some("payload".into()),
        require_body: true,
        hide_endpoint: true,
        ..Default::default()
    };
    let mut http = Http::new("notify", options).unwrap();
    http.output_schema(&Schema::new(vec![Field::new("payload", DataType::String)]))
        .unwrap();
    for value in [Value::Null, Value::Text(String::new())] {
        let error = http
            .apply(Row {
                row: 1,
                values: vec![value],
            })
            .unwrap_err();
        assert!(error.to_string().contains("body is empty"));
        assert!(!error.to_string().contains("private"));
    }
}
