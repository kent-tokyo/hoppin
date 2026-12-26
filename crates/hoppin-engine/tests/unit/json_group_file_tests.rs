use super::*;
fn config(
    keys: Vec<String>,
    block: &str,
    array_single: bool,
    single_item: bool,
) -> JsonGroupConfig {
    JsonGroupConfig {
        output: "rows".into(),
        keys,
        fields: vec![JsonField {
            column: "value".into(),
            element: "value".into(),
            fragment: false,
            without_enclosing: false,
            remove_if_blank: false,
        }],
        block: block.into(),
        array_single,
        single_item,
        size: None,
    }
}
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("key", DataType::String),
        Field::new("value", DataType::Integer),
    ])
}
fn row(n: u64, key: &str, value: i64) -> Row {
    Row {
        row: n,
        values: vec![Value::Text(key.into()), Value::Int(value)],
    }
}
fn target(suffix: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "hoppin-json-file-{}-{suffix}.json",
        std::process::id()
    ))
}
#[test]
fn empty_input_does_not_create_a_file() {
    let path = target("empty");
    let _ = std::fs::remove_file(&path);
    let mut writer = JsonFile::new(
        path.clone(),
        config(vec![], "data", false, false),
        vec![],
        false,
        false,
    )
    .unwrap();
    writer.begin(&schema()).unwrap();
    writer.finish().unwrap();
    assert!(writer.into_file().is_none());
    assert!(!path.exists());
}
#[test]
fn empty_input_can_create_an_empty_file() {
    let path = target("create-empty");
    let _ = std::fs::remove_file(&path);
    let mut writer = JsonFile::new(
        path.clone(),
        config(vec![], "data", false, false),
        vec![],
        false,
        true,
    )
    .unwrap();
    writer.begin(&schema()).unwrap();
    writer.finish().unwrap();
    assert!(!path.exists());
    writer.into_file().unwrap().commit().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    std::fs::remove_file(path).unwrap();
}
#[test]
fn dropping_uncommitted_file_preserves_target() {
    let path = target("rollback");
    std::fs::write(&path, "original").unwrap();
    let mut writer = JsonFile::new(
        path.clone(),
        config(vec![], "", false, false),
        vec![],
        false,
        false,
    )
    .unwrap();
    writer.begin(&schema()).unwrap();
    writer.write(&row(1, "a", 1)).unwrap();
    writer.finish().unwrap();
    drop(writer);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn wraps_single_multiple_and_newline_items() {
    for (suffix, rows, force, newline, expected) in [
        ("single", 1, false, false, "{\"data\":{\"value\":1}}"),
        ("array", 1, true, false, "{\"data\":[{\"value\":1}]}"),
        (
            "multiple",
            2,
            false,
            false,
            "{\"data\":[{\"value\":1},{\"value\":2}]}",
        ),
        (
            "lines",
            2,
            false,
            true,
            "{\"data\":{\"value\":1}}\n{\"data\":{\"value\":2}}\n",
        ),
    ] {
        let path = target(suffix);
        let _ = std::fs::remove_file(&path);
        let mut writer = JsonFile::new(
            path.clone(),
            config(vec![], "data", force, false),
            vec![],
            newline,
            false,
        )
        .unwrap();
        writer.begin(&schema()).unwrap();
        for i in 1..=rows {
            writer.write(&row(i, "a", i as i64)).unwrap();
        }
        writer.finish().unwrap();
        assert!(!path.exists());
        writer.into_file().unwrap().commit().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        std::fs::remove_file(path).unwrap();
    }
}
#[test]
fn groups_use_key_alias_and_wrap_the_whole_document() {
    let path = target("grouped");
    let _ = std::fs::remove_file(&path);
    let mut writer = JsonFile::new(
        path.clone(),
        config(vec!["key".into()], "data", false, false),
        vec!["category".into()],
        false,
        false,
    )
    .unwrap();
    writer.begin(&schema()).unwrap();
    writer.write(&row(1, "a", 1)).unwrap();
    writer.write(&row(2, "a", 2)).unwrap();
    writer.write(&row(3, "b", 3)).unwrap();
    writer.finish().unwrap();
    writer.into_file().unwrap().commit().unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"data\":[{\"category\":\"a\",\"rows\":[{\"value\":1},{\"value\":2}]},{\"category\":\"b\",\"rows\":{\"value\":3}}]}"
    );
    std::fs::remove_file(path).unwrap();
}
