use super::*;

#[test]
fn password_names_are_found_in_urls_and_parameters() {
    let params = vec![
        (
            "SALES_URL".to_string(),
            "postgres://app:${SALES_PASSWORD}@db/sales".to_string(),
        ),
        ("API_TOKEN".to_string(), String::new()),
        ("REGION".to_string(), String::new()),
        ("DWH_PASSWORD".to_string(), "given".to_string()),
    ];
    let texts = ["\"${DWH_PASSWORD}\"", "\"${OTHER_PWD:-x}\""];
    assert_eq!(
        wanted_in(&params, texts.into_iter()),
        ["API_TOKEN", "SALES_PASSWORD", "OTHER_PWD"]
    );
}
