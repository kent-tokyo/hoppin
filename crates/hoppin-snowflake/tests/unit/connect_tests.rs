use super::*;
use std::collections::HashMap;

fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (format!("{PREFIX}{k}"), v.to_string()))
        .collect();
    move |k| m.get(k).cloned()
}

fn no_file(_: &str) -> std::io::Result<String> {
    Err(std::io::Error::other("missing"))
}

#[test]
fn key_pair_is_preferred() {
    let c = SnowflakeConfig::from_lookup(
        lookup(&[
            ("ACCOUNT", "org-acct"),
            ("USER", "LOADER"),
            ("PRIVATE_KEY_PATH", "/keys/rsa.p8"),
            ("PASSWORD", "pw"),
            ("WAREHOUSE", "WH"),
        ]),
        |p| Ok(format!("PEM from {p}")),
    )
    .unwrap();
    assert_eq!(
        c.auth,
        Auth::KeyPair {
            pem: "PEM from /keys/rsa.p8".into(),
            passphrase: None
        }
    );
    assert_eq!(c.warehouse.as_deref(), Some("WH"));
    assert_eq!(c.role, None);
    assert_eq!(c.query_timeout, Duration::from_secs(600));
}

#[test]
fn password_and_errors() {
    let c = SnowflakeConfig::from_lookup(
        lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PASSWORD", " p w ")]),
        no_file,
    )
    .unwrap();
    // Passwords are taken as-is (no trimming).
    assert_eq!(c.auth, Auth::Password(" p w ".into()));

    let e = SnowflakeConfig::from_lookup(lookup(&[("ACCOUNT", "a"), ("USER", "u")]), no_file)
        .unwrap_err();
    assert!(e.0.contains("PRIVATE_KEY_PATH"));

    let e = SnowflakeConfig::from_lookup(lookup(&[("USER", "u"), ("OAUTH_TOKEN", "t")]), no_file)
        .unwrap_err();
    assert!(e.0.contains("ACCOUNT"));

    let e = SnowflakeConfig::from_lookup(
        lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PRIVATE_KEY_PATH", "/x")]),
        no_file,
    )
    .unwrap_err();
    assert!(e.0.contains("/x"));
}

#[test]
fn tokens_key_text_and_named_connections() {
    let c = SnowflakeConfig::from_named(
        Some("prod"),
        lookup(&[
            ("PROD_ACCOUNT", "a"),
            ("PROD_USER", "u"),
            ("PROD_TOKEN", "pat"),
            ("PROD_HOST", "a.privatelink.snowflakecomputing.com"),
            ("PASSWORD", "other"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(c.auth, Auth::AccessToken("pat".into()));
    assert_eq!(
        c.host.as_deref(),
        Some("a.privatelink.snowflakecomputing.com")
    );
    assert_eq!(c.query_tag, "hoppin");
    // A named connection takes nothing from the unnamed one.
    let e = SnowflakeConfig::from_named(
        Some("dev"),
        lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PASSWORD", "p")]),
        no_file,
    )
    .unwrap_err();
    assert!(e.0.contains("HOPPIN_SNOWFLAKE_DEV_"), "{e}");
    let c = SnowflakeConfig::from_lookup(
        lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PRIVATE_KEY", "A\\nB")]),
        no_file,
    )
    .unwrap();
    assert!(matches!(c.auth, Auth::KeyPair { ref pem, .. } if pem == "A\nB"));
    assert_eq!(connection_name("snowflake://").unwrap(), None);
    assert_eq!(
        connection_name("snowflake://prod").unwrap().as_deref(),
        Some("PROD")
    );
    assert!(connection_name("snowflake://user:pw@acct/db").is_err());
}

#[test]
fn debug_hides_secrets() {
    let a = Auth::Password("hunter2".into());
    assert!(!format!("{a:?}").contains("hunter2"));
    let c = SnowflakeConfig::from_lookup(
        lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("OAUTH_TOKEN", "tok123")]),
        no_file,
    )
    .unwrap();
    assert!(!format!("{c:?}").contains("tok123"));
}
