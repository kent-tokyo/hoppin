use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn form(before: &str, after: &str) -> Vec<u8> {
    format!("--hoppin-test\r\nContent-Disposition: form-data; name=\"before\"; filename=\"a.csv\"\r\n\r\n{before}\r\n--hoppin-test\r\nContent-Disposition: form-data; name=\"after\"; filename=\"b.csv\"\r\n\r\n{after}\r\n--hoppin-test--\r\n").into_bytes()
}

#[test]
fn syntax_validator_handles_split_bom_quotes_and_invalid_input() {
    let mut parser = super::CsvSyntax::new(b',');
    for chunk in [
        &b"\xef"[..],
        &b"\xbb\xbf\"id\",v\r"[..],
        &b"\n1,\"a,"[..],
        &b"b\nline\"\r\n"[..],
    ] {
        parser.push(chunk).unwrap();
    }
    parser.finish().unwrap();
    for bad in [
        &b"a\"b"[..],
        &b"\"unterminated"[..],
        &b"\"quoted\"x"[..],
        &b"a\0b"[..],
    ] {
        let mut parser = super::CsvSyntax::new(b',');
        assert!(parser.push(bad).and_then(|_| parser.finish()).is_err());
    }
}

#[tokio::test]
async fn streams_large_keyed_files_and_reports_differences() {
    let padding = "x".repeat(2_100_000);
    let before = format!("id,value\n1,{padding}\n2,b\n");
    let after = format!("id,value\n2,c\n1,{padding}\n");
    let request = Request::builder()
        .method("POST")
        .uri("/api/compare-csv?key=id")
        .header("host", "localhost")
        .header("x-hoppin-compare", "1")
        .header("content-type", "multipart/form-data; boundary=hoppin-test")
        .body(Body::from(form(&before, &after)))
        .unwrap();
    let response = crate::router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let report: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["compared_rows"], 2);
    assert_eq!(report["differences"], 1);
    assert_eq!(report["details"][0]["key"], serde_json::json!(["2"]));
}

#[tokio::test]
async fn requires_custom_header_and_rejects_duplicate_keys() {
    let body = form("id,v\n1,a\n1,b\n", "id,v\n1,a\n");
    let request = Request::builder()
        .method("POST")
        .uri("/api/compare-csv?key=id")
        .header("host", "localhost")
        .header("content-type", "multipart/form-data; boundary=hoppin-test")
        .body(Body::from(body.clone()))
        .unwrap();
    assert_eq!(
        crate::router().oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let request = Request::builder()
        .method("POST")
        .uri("/api/compare-csv?key=id")
        .header("host", "localhost")
        .header("x-hoppin-compare", "1")
        .header("content-type", "multipart/form-data; boundary=hoppin-test")
        .body(Body::from(body))
        .unwrap();
    let response = crate::router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("duplicate key"));
}
