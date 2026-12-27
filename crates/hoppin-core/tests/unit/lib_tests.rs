use super::*;

#[test]
fn locale_tags_round_trip() {
    for l in Locale::ALL {
        assert_eq!(Locale::from_tag(l.tag()), Some(l));
    }
    assert_eq!(Locale::from_tag("ZH-hant"), Some(Locale::ZhHant));
    assert_eq!(Locale::from_tag("KO"), Some(Locale::Ko));
    assert_eq!(Locale::from_tag("fr"), None);
}

#[test]
fn version_is_set() {
    assert!(!VERSION.is_empty());
}
