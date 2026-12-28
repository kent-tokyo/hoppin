//! The native plugin host, spoken to frame by frame as the engine does.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

fn build(dir: &Path) -> (PathBuf, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let source = std::fs::read_to_string(root.join("fixtures/reliability/native-echo.rs"))
        .unwrap()
        .replace(
            "#[path=\"../../crates/hoppin-cli/src/native_udf/abi.rs\"]",
            &format!(
                "#[path={:?}]",
                root.join("crates/hoppin-cli/src/native_udf/abi.rs")
            ),
        );
    let file = dir.join("plugin.rs");
    std::fs::write(&file, source).unwrap();
    let module = dir.join("plugin.so");
    let out = Command::new("rustc")
        .args(["--edition=2024", "--crate-type=cdylib", "-C", "panic=abort"])
        .arg(file)
        .arg("-o")
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sha = Sha256::digest(std::fs::read(&module).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (module, sha)
}

fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

/// Sends `input`; whether the host succeeded, and what it wrote.
fn host(input: &[u8]) -> (bool, Vec<u8>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .arg("__udf-native-host")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The host may stop reading early.
    let _ = child.stdin.take().unwrap().write_all(input);
    let mut out = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    (child.wait().unwrap().success(), out)
}

#[test]
fn the_host_answers_frames_and_refuses_bad_ones() {
    let dir = tempfile::tempdir().unwrap();
    let (module, sha) = build(dir.path());
    let meta: serde_json::Value = serde_json::json!({
        "module": module, "sha256": sha, "plugin-id": "hoppin.echo", "plugin-version": "1.0.0",
        "config": {}, "columns": ["id"], "outputs": {"out": "string"}, "max-bytes": 65536,
    });
    let init = |change: &[(&str, serde_json::Value)]| {
        let mut m = meta.clone();
        for (k, v) in change {
            m[*k] = v.clone();
        }
        frame(m.to_string().as_bytes())
    };
    // Nothing, part of a header, an empty frame and a body that is not JSON.
    assert!(!host(b"").0);
    assert!(!host(b"\0\0").0);
    assert!(!host(&[0, 0, 0, 0]).0);
    assert!(!host(&frame(b"nope")).0);
    for change in [
        ("max-bytes", serde_json::json!(0)),
        ("config", serde_json::json!(1)),
        ("module", serde_json::json!("relative.so")),
        ("module", serde_json::json!("/nonexistent/plugin.so")),
        ("sha256", serde_json::json!("00")),
        ("plugin-id", serde_json::json!("other")),
    ] {
        assert!(!host(&init(std::slice::from_ref(&change))).0, "{change:?}");
    }

    // Whatever the plugin makes of a row, it stops cleanly or fails.
    let mut input = init(&[]);
    input.extend(frame(b"{\"rows\":[[\"a\"]]}"));
    input.extend(frame(b"{\"close\":1}"));
    let (_, out) = host(&input);
    let mut closing = init(&[]);
    closing.extend(frame(b"{\"close\":1}"));
    let (ok, closed) = host(&closing);
    assert!(ok);
    assert!(closed.ends_with(b"{\"closed\":1}"), "{closed:?}");
    assert!(out.starts_with(&frame(b"{\"ready\":1}")));
    // The end of the input closes the plugin too.
    assert!(host(&init(&[])).0);
    let mut long = init(&[("max-bytes", serde_json::json!(8))]);
    long.extend(frame(&[b'x'; 40]));
    assert!(!host(&long).0);
}
