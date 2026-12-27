use super::*;

#[test]
fn a_dn_splits_at_the_first_plain_comma() {
    assert_eq!(split_dn("uid=a,ou=b"), Some(("uid=a", Some("ou=b"))));
    assert_eq!(split_dn(r"cn=a\,b,o=c"), Some((r"cn=a\,b", Some("o=c"))));
    assert_eq!(split_dn("o=c"), Some(("o=c", None)));
    assert_eq!(split_dn(""), None);
}
