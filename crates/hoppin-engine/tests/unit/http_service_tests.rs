use super::*;

#[test]
fn a_web_address_ends_its_sign_in_before_the_path() {
    let u = ServiceUrl::parse("http://host:9200/a@b").unwrap();
    assert_eq!(
        (u.user, u.host.as_str(), u.path.as_str()),
        (None, "host:9200", "a@b")
    );
    let u = ServiceUrl::parse("trino://me:p/w@host/hive").unwrap();
    assert_eq!(
        (u.password.as_deref(), u.host.as_str(), u.path.as_str()),
        (Some("p/w"), "host", "hive")
    );
}
