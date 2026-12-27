use super::*;
#[test]
fn rejects_unconfirmed_ambiguous_or_invalid_policy() {
    let temp = tempfile::tempdir().unwrap();
    let root = canonicalize(temp.path()).unwrap();
    std::fs::write(root.join("input.hpl"), r#"<pipeline><info><name>x</name></info><transform><name>check</name><type>ScriptValueMod</type></transform></pipeline>"#).unwrap();
    let digest = "a".repeat(64);
    let base = serde_json::json!({"pipeline":"input.hpl","step":"check","script_sha256":digest,"field":"date","year":"2024","footer_values":["合計"],"confirm_behavior_change":true});
    let mut cases = Vec::new();
    let mut x = base.clone();
    x["confirm_behavior_change"] = false.into();
    cases.push((x, "confirm_behavior_change"));
    let mut x = base.clone();
    x["script_sha256"] = "secret-bad".into();
    cases.push((x, "64 hexadecimal"));
    let mut x = base.clone();
    x["year"] = "0000".into();
    cases.push((x, "year"));
    let mut x = base.clone();
    x["year"] = "${YEAR}x".into();
    cases.push((x, "year"));
    let mut x = base.clone();
    x["field"] = "${SECRET}".into();
    cases.push((x, "fixed"));
    let mut x = base.clone();
    x["footer_values"] = serde_json::json!(["合計", "合計"]);
    cases.push((x, "distinct"));
    let mut x = base.clone();
    x["step"] = "missing".into();
    cases.push((x, "ScriptValueMod"));
    let mut x = base.clone();
    x["unknown"] = true.into();
    cases.push((x, "invalid year guard policy"));
    for (spec, expected) in cases {
        let path = root.join("policy.json");
        std::fs::write(&path, serde_json::json!({"overrides":[spec]}).to_string()).unwrap();
        let error = Policy::load(&root, &path).err().expect("invalid policy");
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!error.contains("secret-bad") && !error.contains("${SECRET}"));
    }
    let path = root.join("policy.json");
    std::fs::write(
        &path,
        serde_json::json!({"overrides":[base.clone(), base]}).to_string(),
    )
    .unwrap();
    assert!(
        Policy::load(&root, &path)
            .err()
            .unwrap()
            .contains("duplicate")
    );
}
