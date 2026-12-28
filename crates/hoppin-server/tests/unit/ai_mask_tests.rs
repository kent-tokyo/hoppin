use super::*;
use crate::pipeline::{Field, Step};

#[test]
fn secrets_in_settings_urls_and_headers_are_masked_and_put_back() {
    let field = |key: &str, value: &str| Field {
        key: key.into(),
        value: value.into(),
    };
    let p = Pipeline {
        parameters: vec![("API_TOKEN".into(), "tok-123456".into())],
        steps: vec![Step {
            name: "api".into(),
            ty: "http".into(),
            fields: vec![
                field("url", "\"https://a.example/x?api_key=abc999&page=2\""),
                field("headers", "{ Authorization = \"Bearer zzz-bearer-1\" }"),
                field("password", "\"pa\\\"ss\""),
                field("user", "\"${API_USER}\""),
            ],
        }],
        ..Pipeline::default()
    };
    let text: String = p
        .parameters
        .iter()
        .map(|(k, v)| format!("{k} = \"{v}\"\n"))
        .chain(
            p.steps[0]
                .fields
                .iter()
                .map(|f| format!("{} = {}\n", f.key, f.value)),
        )
        .collect();
    let (mask, masked) = Mask::new(&p, &text);
    for secret in ["tok-123456", "abc999", "zzz-bearer-1", "pa\\\"ss"] {
        assert!(!masked.contains(secret), "{secret} in {masked}");
    }
    assert!(masked.contains("page=2") && masked.contains("${API_USER}"));
    assert_eq!(mask.restore(&masked), text);
}

#[test]
fn webhook_addresses_are_secrets() {
    let field = |key: &str, value: &str| Field {
        key: key.into(),
        value: value.into(),
    };
    let step = |ty: &str, url: &str| Step {
        name: ty.into(),
        ty: ty.into(),
        fields: vec![field("url", url)],
    };
    let p = Pipeline {
        parameters: vec![(
            "HOOK".into(),
            "https://hooks.slack.com/services/T0/B0/par4meter".into(),
        )],
        steps: vec![
            step("notify", "\"https://chat.example/hook/n0tify\""),
            step("http", "\"https://discord.com/api/webhooks/1/d1scord\""),
            step("http", "\"https://example.com/api/orders\""),
        ],
        ..Pipeline::default()
    };
    let text = "a = \"https://hooks.slack.com/services/T0/B0/par4meter\"\n\
                    b = \"https://chat.example/hook/n0tify\"\n\
                    c = \"https://discord.com/api/webhooks/1/d1scord\"\n\
                    d = \"https://example.com/api/orders\"\n";
    let (mask, masked) = Mask::new(&p, text);
    for secret in ["par4meter", "n0tify", "d1scord"] {
        assert!(!masked.contains(secret), "{secret} in {masked}");
    }
    assert!(masked.contains("example.com/api/orders"));
    assert_eq!(mask.restore(&masked), text);
}

#[test]
fn a_secret_line_cannot_be_copied() {
    let before = "a\npassword = \"__HOPPIN_SECRET_1__\"\n";
    assert!(secrets_unmoved(before, before));
    assert!(!secrets_unmoved(
        before,
        &format!("{before}password = \"__HOPPIN_SECRET_1__\"\n")
    ));
}

#[test]
fn opaque_native_initialization_is_masked_and_restored() {
    let p = Pipeline {
        steps: vec![Step {
            name: "native".into(),
            ty: "external-udf".into(),
            fields: vec![Field {
                key: "plugin-config".into(),
                value: r#"'{"business-option":"opaque-private-value"}'"#.into(),
            }],
        }],
        ..Pipeline::default()
    };
    let text = r#"plugin-config = '{"business-option":"opaque-private-value"}'"#;
    let (mask, masked) = Mask::new(&p, text);
    assert!(!masked.contains("opaque-private-value"));
    assert_eq!(mask.restore(&masked), text);
}
