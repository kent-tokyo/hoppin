use super::*;

const PIPE: &str = r#"
name = "合計"

[[steps]]
name = "売上"
type = "csv-input"
file = "売上.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "売上"
to = "出力"
"#;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-server-tests-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("合計.toml"), PIPE).unwrap();
    std::fs::write(dir.join("売上.csv"), "店舗,金額\n東京,100\n").unwrap();
    std::fs::write(dir.join("tests/in.csv"), "店舗,金額\n大阪,5\n").unwrap();
    std::fs::write(dir.join("tests/want.csv"), "店舗,金額\n大阪,5\n").unwrap();
    std::fs::write(dir.join("tests/bad.csv"), "店舗,金額\n大阪,6\n").unwrap();
    let test = |want: &str| {
        format!(
            "name = \"大阪\"\npipeline = \"../合計.toml\"\n\n[[input]]\nstep = \"売上\"\nfile = \"in.csv\"\n\n[[expect]]\nstep = \"出力\"\nfile = \"{want}\"\n"
        )
    };
    std::fs::write(dir.join("tests/ok.test.toml"), test("want.csv")).unwrap();
    std::fs::write(dir.join("tests/fail.test.toml"), test("bad.csv")).unwrap();
    std::fs::write(dir.join("tests/broken.test.toml"), "pipeline = 3").unwrap();
    dir
}

#[test]
fn lists_and_runs_tests() {
    let dir = folder();
    let l = list(&dir);
    let paths: Vec<&str> = l.tests.iter().map(|t| t.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "tests/broken.test.toml",
            "tests/fail.test.toml",
            "tests/ok.test.toml"
        ]
    );
    assert!(l.tests[0].problem.is_some());
    assert_eq!(l.tests[2].name, "大阪");
    assert_eq!(l.tests[2].pipeline_path.as_deref(), Some("合計.toml"));

    let ok = run(&dir, "tests/ok.test.toml", &[]).unwrap();
    assert!(ok.ok, "{:?}", ok.failures);
    let bad = run(&dir, "tests/fail.test.toml", &[]).unwrap();
    assert!(!bad.ok);
    assert!(!bad.failures.is_empty());
    assert!(run(&dir, "../x.test.toml", &[]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
