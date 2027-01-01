//! `hoppin inspect --structure` and `convert --structure` on a report-style
//! CSV saved as CP932.

mod common;

const REPORT: &str = "株式会社サンプル\r\n2026年12月売上実績\r\n出力日,2027/01/01\r\n\
商品コード,商品名,売上\r\n001,商品A,12000\r\n商品コード,商品名,売上\r\n\
003,商品C,18000\r\n合計,,30000\r\n※消費税を含む\r\n";

#[test]
fn inspect_saves_rules_and_convert_follows_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let (input, rules, out, rejects) = (
        path("in.csv"),
        path("rules.json"),
        path("out.csv"),
        path("rejects.csv"),
    );
    let cp932 = hoppin_encoding::encode_strict(REPORT, "cp932".parse().unwrap()).unwrap();
    std::fs::write(&input, cp932).unwrap();

    let (status, stdout, stderr) = common::hoppin(&[
        "inspect",
        "--structure",
        "--structure-out",
        &rules,
        "--encoding",
        "cp932",
        &input,
    ]);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(stdout.contains("Header             line 4"), "{stdout}");
    assert!(stdout.contains("Possible total     line 8"), "{stdout}");

    let (status, _, stderr) = common::hoppin(&[
        "convert",
        "--structure",
        &rules,
        "--encoding",
        "cp932",
        "--reject",
        &rejects,
        &input,
        &out,
    ]);
    assert_eq!(status, Some(0), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "商品コード,商品名,売上\n001,商品A,12000\n003,商品C,18000\n合計,,30000\n"
    );
    assert_eq!(
        std::fs::read_to_string(&rejects).unwrap().lines().count(),
        6
    );
}
