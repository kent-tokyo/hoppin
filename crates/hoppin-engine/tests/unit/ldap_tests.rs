use super::*;

#[test]
fn values_are_split_and_trimmed() {
    assert_eq!(values(" a;b ", ";"), ["a", "b"]);
    assert!(values("  ", ";").is_empty());
    assert_eq!(values("a;b", ""), ["a;b"]);
    assert_eq!(
        LdapOperation::parse("remove-attribute").map(LdapOperation::name),
        Some("remove-attribute")
    );
}

#[test]
fn definitions_read_back_as_written() {
    let text = r#"format = 1
name = "d"

[[steps]]
name = "in"
type = "ldap-input"
url = "ldap://h:389"
user = "cn=a"
password = "${LDAP_PASSWORD}"
base = "o=x"
attributes = { "id" = "dn", "sid" = "objectSid" }
hex = ["sid"]
page-size = 10

[[steps]]
name = "out"
type = "ldap-output"
url = "ldap://h:389"
operation = "upsert"
dn = "id"
attributes = { "sid" = "description" }
update = ["sid"]
"#;
    let def = crate::definition::parse(text).unwrap();
    assert!(def.steps[1].kind.writes());
    let again = crate::definition::parse(&def.to_toml()).unwrap();
    assert_eq!(def.steps, again.steps);
}
