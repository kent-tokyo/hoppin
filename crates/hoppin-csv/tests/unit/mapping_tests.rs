use super::*;

fn file(text: &str) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), text).unwrap();
    file
}

#[test]
fn japanese_names_match_english_ones() {
    let source = file(
        "顧客番号,商品名称,売上金額,登録年月日,区分\n\
         1001,りんご,1200,2026-12-01,A\n1002,みかん,800,2026-12-02,B\n",
    );
    let target = file("CATEGORY,CREATED_DATE,SALES_AMOUNT,PRODUCT_NAME,CUSTOMER_ID\n");
    let got = propose(source.path(), target.path(), &CsvOptions::default()).unwrap();
    let targets: Vec<&str> = got.iter().map(|p| p.target.as_deref().unwrap()).collect();
    assert_eq!(
        targets,
        [
            "CUSTOMER_ID",
            "PRODUCT_NAME",
            "SALES_AMOUNT",
            "CREATED_DATE",
            "CATEGORY"
        ]
    );
}

#[test]
fn values_break_a_tie_and_unknown_columns_are_left_for_review() {
    let source = file("date,memo2,zzz\n2026-12-01,abc,q\n2026-12-02,def,r\n");
    let target = file("date_text,date_value,remarks\nfirst,2026-11-01,x\nsecond,2026-11-02,y\n");
    let got = propose(source.path(), target.path(), &CsvOptions::default()).unwrap();
    assert_eq!(got[0].target.as_deref(), Some("date_value"));
    assert!(got[2].review);
}
