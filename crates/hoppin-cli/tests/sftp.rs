//! `sftp://` files in pipelines, against an SSH server given by
//! HOPPIN_TEST_SFTP_URL (`sftp://user:password@127.0.0.1:2222`, no path),
//! with its host key in the file HOPPIN_TEST_SFTP_KNOWN_HOSTS and, when set,
//! a private key the user may sign in with in HOPPIN_TEST_SFTP_KEY.
//! Skipped when HOPPIN_TEST_SFTP_URL is not set.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(env: &[(&str, &str)], args: &[&str]) -> (Option<i32>, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hoppin"));
    c.args(args)
        .env_remove("HOPPIN_SFTP_PASSWORD")
        .env_remove("HOPPIN_SFTP_KEY")
        .env("HOME", std::env::temp_dir());
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-sftp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn step(name: &str, ty: &str, file: &str) -> String {
    format!("[[steps]]\nname = \"{name}\"\ntype = \"{ty}\"\nfile = \"{file}\"\n")
}

#[test]
fn round_trip_and_safety() {
    let Ok(url) = std::env::var("HOPPIN_TEST_SFTP_URL") else {
        eprintln!("skipping: HOPPIN_TEST_SFTP_URL is not set");
        return;
    };
    let known = std::env::var("HOPPIN_TEST_SFTP_KNOWN_HOSTS").unwrap();
    let kh = [("HOPPIN_SFTP_KNOWN_HOSTS", known.as_str())];
    let (scheme_auth, hostport) = url.rsplit_once('@').unwrap();
    let user = scheme_auth
        .trim_start_matches("sftp://")
        .split(':')
        .next()
        .unwrap();
    let no_password = format!("sftp://{user}@{hostport}");
    let dir = temp("round");
    let csv = "店舗,金額\n𠮷野家,1234.50\n上海店,-0.05\n";
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    let remote = format!("{url}/~/hoppin-{}/月次/売上.csv", std::process::id());

    // Up (password in the URL, a folder that does not exist yet) and down.
    std::fs::write(
        dir.join("up.hoppin.toml"),
        step("in", "csv-input", "in.csv") + &step("out", "csv-output", &remote),
    )
    .unwrap();
    let (code, out, err) = hoppin(&kh, &["run", dir.join("up.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let password = scheme_auth.rsplit_once(':').map(|(_, p)| p).unwrap_or("");
    assert!(
        !password.is_empty() && !out.contains(&format!(":{password}@")),
        "password shown: {out}"
    );
    std::fs::write(
        dir.join("down.hoppin.toml"),
        step("in", "csv-input", &remote) + &step("out", "csv-output", "back.csv"),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &kh,
        &["run", dir.join("down.hoppin.toml").to_str().unwrap()],
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(std::fs::read_to_string(dir.join("back.csv")).unwrap(), csv);

    // A private key instead of the password.
    if let Ok(key) = std::env::var("HOPPIN_TEST_SFTP_KEY") {
        let by_key = remote.replace(&url, &no_password);
        std::fs::write(
            dir.join("key.hoppin.toml"),
            step("in", "csv-input", &by_key) + &step("out", "csv-output", "key.csv"),
        )
        .unwrap();
        let (code, out, err) = hoppin(
            &[kh[0], ("HOPPIN_SFTP_KEY", key.as_str())],
            &["run", dir.join("key.hoppin.toml").to_str().unwrap()],
        );
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(std::fs::read_to_string(dir.join("key.csv")).unwrap(), csv);
    }

    // An unknown host key stops before signing in, with the fingerprint.
    let empty = dir.join("empty_known_hosts");
    std::fs::write(&empty, "").unwrap();
    let (code, out, err) = hoppin(
        &[("HOPPIN_SFTP_KNOWN_HOSTS", empty.to_str().unwrap())],
        &["run", dir.join("down.hoppin.toml").to_str().unwrap()],
    );
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("host key is not known (SHA256:") && err.contains("ssh-keyscan"),
        "{err}"
    );

    // A wrong password, and a missing file.
    let wrong = remote.replace(&url, &format!("sftp://{user}:wrong@{hostport}"));
    std::fs::write(
        dir.join("wrong.hoppin.toml"),
        step("in", "csv-input", &wrong) + &step("out", "csv-output", "x.csv"),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &kh,
        &["run", dir.join("wrong.hoppin.toml").to_str().unwrap()],
    );
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("sign-in as") && !err.contains("wrong@"),
        "{err}"
    );
    std::fs::write(
        dir.join("missing.hoppin.toml"),
        step("in", "csv-input", &format!("{url}/~/no-such-file.csv"))
            + &step("out", "csv-output", "x.csv"),
    )
    .unwrap();
    let (code, out, err) = hoppin(
        &kh,
        &["run", dir.join("missing.hoppin.toml").to_str().unwrap()],
    );
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(err.contains("no-such-file.csv does not exist"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
