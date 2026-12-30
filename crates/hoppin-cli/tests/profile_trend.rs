//! `hoppin profile-trend` over reports written by a real pipeline.
use std::process::Command;

fn hoppin(dir: &std::path::Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.code().unwrap(), text)
}

#[test]
fn trend_of_two_runs() {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in [("a", "id,name\n1,x\n2,y\n"), ("b", "id,name\n1,x\n2,\n")] {
        std::fs::write(dir.path().join("in.csv"), data).unwrap();
        std::fs::write(
            dir.path().join("p.toml"),
            format!(
                "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n[[steps]]\nname='p'\ntype='profile'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='{name}.csv'\n"
            ),
        )
        .unwrap();
        let (code, text) = hoppin(dir.path(), &["run", "p.toml"]);
        assert_eq!(code, 0, "{text}");
    }
    let (code, text) = hoppin(dir.path(), &["profile-trend", "a.csv", "b.csv"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("column `name`"), "{text}");
    let (code, text) = hoppin(
        dir.path(),
        &[
            "profile-trend",
            "--max-null-increase",
            "0.1",
            "a.csv",
            "b.csv",
        ],
    );
    assert_eq!(code, 2, "{text}");
    assert!(
        text.contains("NULL rate rose from 0.00% to 50.00%"),
        "{text}"
    );
    let (code, text) = hoppin(
        dir.path(),
        &["profile-trend", "--require-dataset", "a.csv", "b.csv"],
    );
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("a.csv: no dataset name"), "{text}");
}
