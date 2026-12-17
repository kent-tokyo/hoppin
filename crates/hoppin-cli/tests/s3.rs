//! `s3://` files in pipelines, against an S3-compatible server given by
//! HOPPIN_TEST_S3_ENDPOINT (for example `moto_server -p 5055` and
//! `http://127.0.0.1:5055`). Skipped when it is not set.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(endpoint: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("AWS_ENDPOINT_URL", endpoint)
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-s3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A local file → S3 (Parquet) → S3 (CSV) → local, and friendly errors.
#[test]
fn round_trip_through_s3() {
    let Ok(endpoint) = std::env::var("HOPPIN_TEST_S3_ENDPOINT") else {
        eprintln!("skipping: HOPPIN_TEST_S3_ENDPOINT is not set");
        return;
    };
    let bucket = format!("hoppin-test-{}", std::process::id());
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
    agent
        .put(&format!("{endpoint}/{bucket}"))
        .send_empty()
        .unwrap();

    let dir = temp("round");
    let csv = "店舗,金額\n𠮷野家,1234.50\n上海店,-0.05\n";
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    let step = |name: &str, ty: &str, file: &str| {
        format!("[[steps]]\nname = \"{name}\"\ntype = \"{ty}\"\nfile = \"{file}\"\n")
    };
    std::fs::write(
        dir.join("up.hoppin.toml"),
        step("in", "csv-input", "in.csv")
            + "[[steps]]\nname = \"t\"\ntype = \"cast\"\ncolumns = { \"金額\" = \"decimal(14,2)\" }\n"
            + &step("out", "parquet-output", &format!("s3://{bucket}/2026/売上.parquet")),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &endpoint,
        &["run", dir.join("up.hoppin.toml").to_str().unwrap()],
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains(&format!("s3://{bucket}/2026/売上.parquet")),
        "{out}"
    );

    std::fs::write(
        dir.join("copy.hoppin.toml"),
        step(
            "in",
            "parquet-input",
            &format!("s3://{bucket}/2026/売上.parquet"),
        ) + &step("out", "csv-output", &format!("s3://{bucket}/2026/売上.csv")),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &endpoint,
        &["run", dir.join("copy.hoppin.toml").to_str().unwrap()],
    );
    assert_eq!(code, Some(0), "{out}{err}");

    std::fs::write(
        dir.join("down.hoppin.toml"),
        step("in", "csv-input", &format!("s3://{bucket}/2026/売上.csv"))
            + &step("out", "csv-output", "back.csv"),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &endpoint,
        &["run", dir.join("down.hoppin.toml").to_str().unwrap()],
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(std::fs::read_to_string(dir.join("back.csv")).unwrap(), csv);

    std::fs::write(
        dir.join("missing.hoppin.toml"),
        step("in", "csv-input", &format!("s3://{bucket}/nothing.csv"))
            + &step("out", "csv-output", "x.csv"),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &endpoint,
        &["run", dir.join("missing.hoppin.toml").to_str().unwrap()],
    );
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains(&format!("s3://{bucket}/nothing.csv does not exist")),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
