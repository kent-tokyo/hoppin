//! Reads the real-world files listed in `fixtures/excel/real-world.toml`.
//!
//! The files are not committed. With `HOPPIN_REAL_FIXTURES=1` the test
//! downloads each one into `target/real-fixtures/`, checks its SHA-256 and
//! reads every sheet. Without the variable the test does nothing, so the
//! normal test run needs no network.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use hoppin_excel::{Cell, ExcelOptions, ExcelReader, SheetRef};
use sha2::{Digest, Sha256};

const MAX_BYTES: u64 = 64 * 1024 * 1024;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `[[file]]` tables of the manifest: `key = "string"` and `key = number`
/// lines only (arrays are skipped), which is all the manifest uses.
fn entries(manifest: &str) -> Vec<HashMap<String, String>> {
    let mut out: Vec<HashMap<String, String>> = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line == "[[file]]" {
            out.push(HashMap::new());
            continue;
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let (Some(entry), Some((key, value))) = (out.last_mut(), line.split_once('=')) else {
            continue;
        };
        let value = value.trim();
        let value = if let Some(s) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            s.replace("\\\"", "\"")
        } else if value.starts_with('[') {
            continue;
        } else {
            value.to_string()
        };
        entry.insert(key.trim().to_string(), value);
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch(entry: &HashMap<String, String>) -> PathBuf {
    let id = &entry["id"];
    let want = &entry["sha256"];
    let dir = root().join("target/real-fixtures");
    fs::create_dir_all(&dir).unwrap();
    let ext = entry["url"].rsplit('.').next().unwrap_or("bin");
    let path = dir.join(format!("{id}.{ext}"));
    if let Ok(bytes) = fs::read(&path)
        && hex(&Sha256::digest(&bytes)) == *want
    {
        return path;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into();
    let mut bytes = Vec::new();
    agent
        .get(&entry["url"])
        .call()
        .unwrap_or_else(|e| panic!("{id}: download failed: {e}"))
        .into_body()
        .into_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .unwrap_or_else(|e| panic!("{id}: download failed: {e}"));
    let got = hex(&Sha256::digest(&bytes));
    assert_eq!(
        &got, want,
        "{id}: SHA-256 differs (the file changed upstream)"
    );
    if let Some(size) = entry.get("bytes") {
        assert_eq!(bytes.len().to_string(), *size, "{id}: size");
    }
    fs::write(&path, &bytes).unwrap();
    path
}

#[test]
fn real_world_files() {
    if std::env::var("HOPPIN_REAL_FIXTURES").as_deref() != Ok("1") {
        eprintln!("skipped: set HOPPIN_REAL_FIXTURES=1 to download and read the real-world files");
        return;
    }
    let manifest = fs::read_to_string(root().join("fixtures/excel/real-world.toml")).unwrap();
    let entries = entries(&manifest);
    assert!(!entries.is_empty());
    for entry in &entries {
        let id = &entry["id"];
        let path = fetch(entry);
        let options = ExcelOptions {
            xls_codepage: entry.get("codepage").and_then(|c| c.parse().ok()),
            ..ExcelOptions::default()
        };
        let first =
            ExcelReader::open(&path, options.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
        let sheets = first.info().sheets.clone();
        assert!(!sheets.is_empty(), "{id}: no sheets");
        let mut texts = 0usize;
        let mut non_ascii = 0usize;
        for (i, sheet) in sheets.iter().enumerate() {
            let reader = ExcelReader::open(
                &path,
                ExcelOptions {
                    sheet: Some(SheetRef::Index(i + 1)),
                    ..options.clone()
                },
            )
            .unwrap_or_else(|e| panic!("{id} / {sheet}: {e}"));
            for row in reader {
                let row = row.unwrap_or_else(|e| panic!("{id} / {sheet}: {e}"));
                for cell in &row.cells {
                    if let Cell::Text(s) = cell {
                        assert!(
                            !s.contains('\u{FFFD}'),
                            "{id} / {sheet}: undecodable text {s:?}"
                        );
                        texts += 1;
                        if !s.is_ascii() {
                            non_ascii += 1;
                        }
                    }
                }
            }
        }
        assert!(texts > 0, "{id}: no text cells");
        if entry.contains_key("codepage") {
            assert!(
                non_ascii > 0,
                "{id}: no non-ASCII text, the code page was not applied"
            );
        }
        eprintln!(
            "{id}: {} sheets, {texts} text cells ({non_ascii} non-ASCII)",
            sheets.len()
        );
    }
}

#[test]
fn manifest_parses() {
    let manifest = fs::read_to_string(root().join("fixtures/excel/real-world.toml")).unwrap();
    for entry in entries(&manifest) {
        for key in ["id", "url", "sha256", "license", "attribution"] {
            assert!(entry.contains_key(key), "{entry:?}: missing {key}");
        }
        assert_eq!(entry["sha256"].len(), 64, "{}", entry["id"]);
        assert!(entry["url"].starts_with("https://"), "{}", entry["id"]);
    }
}
