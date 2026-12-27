use super::*;

#[test]
fn one_name_more_than_listed_is_asked_for() {
    assert!(tables_sql(500).ends_with("LIMIT 501"));
}
