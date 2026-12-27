use super::*;

/// The signatures botocore gives for the same request.
#[test]
fn signs_as_the_aws_sdk_does() {
    let server = server("dynamodb+http://localhost:8000").unwrap();
    let server = Server {
        region: "ap-northeast-1".into(),
        ..server
    };
    for (token, signature) in [
        (
            None,
            "d6fb9fb197d177d2a2fcc861c2a1ee714dd879de9feb00e5ccd1187594955a00",
        ),
        (
            Some("TOKEN".to_string()),
            "d888768537aa11bc7f4c708131d324d2304cb60ff5fcecb5c5f8a94dcdb07798",
        ),
    ] {
        let keys = Keys {
            id: "AKIDEXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            token,
        };
        let headers = sign(
            &server,
            &keys,
            "DynamoDB_20120810.Scan",
            br#"{"TableName":"t"}"#,
            "20261227T010203Z",
        );
        let authorization = &headers.last().unwrap().1;
        assert!(authorization.ends_with(signature), "{authorization}");
    }
}

#[test]
fn numbers_beyond_38_digits_are_refused() {
    assert!(number(&"9".repeat(38)).is_some());
    assert!(number(&"9".repeat(39)).is_none());
    assert_eq!(number("-0.5").unwrap(), "-0.5");
    assert!(number("1e3").is_none());
}
