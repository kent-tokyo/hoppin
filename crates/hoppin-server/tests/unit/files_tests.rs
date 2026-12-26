use super::*;

const DEF: &str = r#"
name = "東京の売上"
description = "店舗別の月次集計"

[[steps]]
name = "売上"
type = "csv-input"
file = "売上.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

#[test]
fn hop_workflows_are_found_and_opened() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert/月次処理.hwf");
    std::fs::copy(fixture, dir.path().join("月次.HWF")).unwrap();
    std::fs::write(dir.path().join("broken.hwf"), "<broken/>").unwrap();
    let listing = find(dir.path(), "");
    let workflow = listing.files.iter().find(|f| f.path == "月次.HWF").unwrap();
    assert_eq!(workflow.kind, "workflow");
    assert_eq!(workflow.format, "hop");
    assert!(workflow.problem.is_none(), "{:?}", workflow.problem);
    assert!(workflow.steps.iter().any(|name| name == "売上変換"));
    let broken = listing
        .files
        .iter()
        .find(|f| f.path == "broken.hwf")
        .unwrap();
    assert_eq!(broken.kind, "workflow");
    assert!(broken.problem.is_some());
    let opened = open(dir.path(), "月次.HWF").unwrap();
    assert!(
        opened
            .notes
            .iter()
            .any(|note| note.contains("child pipelines"))
    );
    let pipeline = opened.pipeline.unwrap();
    assert!(pipeline.is_workflow());
    assert_eq!(pipeline.layout.get("売上変換"), Some(&[500, 75]));
    assert!(
        pipeline
            .steps
            .iter()
            .find(|s| s.name == "売上変換")
            .unwrap()
            .fields
            .iter()
            .any(|f| f.value.contains("売上変換.hoppin.toml"))
    );
}

#[test]
fn pipelines_are_found_and_searched() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("月次");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(dir.path().join(".hoppin")).unwrap();
    std::fs::create_dir_all(dir.path().join("node_modules")).unwrap();
    std::fs::write(sub.join("tokyo.hoppin.toml"), DEF).unwrap();
    std::fs::write(dir.path().join(".hoppin/hidden.toml"), DEF).unwrap();
    std::fs::write(dir.path().join("node_modules/x.toml"), DEF).unwrap();
    std::fs::write(dir.path().join("settings.toml"), "a = 1\n").unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), DEF).unwrap();

    let all = find(dir.path(), "");
    let paths: Vec<_> = all.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["月次/tokyo.hoppin.toml"]);
    let f = &all.files[0];
    assert_eq!(f.name, "東京の売上");
    assert_eq!(f.steps, ["売上", "出力"]);
    assert_eq!(f.types, ["csv-input", "csv-output"]);
    assert_eq!(f.problem, None);

    assert_eq!(find(dir.path(), "月次 集計").files.len(), 1);
    assert_eq!(find(dir.path(), "CSV-OUTPUT").files.len(), 1);
    assert_eq!(find(dir.path(), "大阪").files.len(), 0);
    // Width, case and kana do not matter.
    assert_eq!(find(dir.path(), "ＣＳＶ－ＩＮＰＵＴ　集計").files.len(), 1);
    assert_eq!(fold("ＣＳＶ　ｳﾘｱｹﾞ うりあげ"), "csv ウリアゲ ウリアゲ");

    let a = open(dir.path(), "月次/tokyo.hoppin.toml").unwrap();
    assert_eq!(a.pipeline.unwrap().name, "東京の売上");
    assert!(open(dir.path(), "../x.toml").is_err());
    assert!(open(dir.path(), "/etc/passwd").is_err());
    assert!(open(dir.path(), "無い.toml").is_err());
}
