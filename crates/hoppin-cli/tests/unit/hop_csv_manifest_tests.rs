use super::*;

#[test]
fn rejects_partial_hashes_malformed_values_and_duplicate_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("input.hpl"), r#"<pipeline><info><name>x</name></info><transform><name>source</name><type>TextFileInput2</type></transform></pipeline>"#).unwrap();
    let good = "a".repeat(64);
    for (json, want) in [
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":1,"b.csv":{{"rows":1,"sha256":"{good}"}}}}}}]}}"#), "every file"),
            (r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":{"rows":1,"sha256":"secret-invalid"}}}]}"#.to_string(), "64 hexadecimal"),
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":{{"rows":1,"sha256":"{good}","bytes":-1}}}}}}]}}"#), "invalid CSV manifest"),
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":{{"rows":1,"sha256":"{good}","other":1}}}}}}]}}"#), "invalid CSV manifest"),
            (r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"a.csv":2}}]}"#.to_string(), "duplicate expected"),
        ] {
            let path = root.join("manifest.json");
            std::fs::write(&path, json).unwrap();
            let error = Policy::load(&root, &path).err().expect("invalid manifest");
            assert!(error.contains(want), "{want}: {error}");
            assert!(!error.contains("secret-invalid"));
        }
}
