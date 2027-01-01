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
    let got = propose(
        source.path(),
        target.path(),
        &CsvOptions::default(),
        &History::default(),
    )
    .unwrap();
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
    let got = propose(
        source.path(),
        target.path(),
        &CsvOptions::default(),
        &History::default(),
    )
    .unwrap();
    assert_eq!(got[0].target.as_deref(), Some("date_value"));
    assert!(got[2].review);
}

#[test]
fn accepted_pairs_are_proposed_first_and_survive_a_round_trip() {
    let source = file("ＡＢＣ,amount\nx,1\n");
    let target = file("amount,zzz\n");
    let path = tempfile::tempdir().unwrap();
    let path = path.path().join("history.json");
    let mut history = History::load(&path).unwrap();
    history.remember("abc", "zzz");
    history.remember("amount", "gone");
    let mut bytes = Vec::new();
    history.write(&mut bytes).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let history = History::load(&path).unwrap();

    let got = propose(
        source.path(),
        target.path(),
        &CsvOptions::default(),
        &history,
    )
    .unwrap();
    assert_eq!(got[0].target.as_deref(), Some("zzz"));
    assert!(got[0].remembered && !got[0].review);
    // The remembered target is not in this file: names decide as usual.
    assert_eq!(got[1].target.as_deref(), Some("amount"));
    assert!(!got[1].remembered);
}
