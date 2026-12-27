use super::*;
use hoppin_core::data::Value;

#[test]
fn composite_keys_are_typed_and_target_only_keys_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = KeyIndex::create(dir.path()).unwrap();
    let key = |id, text: &str| vec![Value::Int(id), Value::Text(text.into())];
    index.source_key(&key(1, "A")).unwrap();
    index.source_key(&key(1, "a")).unwrap();
    index.source_key(&key(1, "A ")).unwrap();
    assert!(
        index
            .source_key(&key(1, "A"))
            .unwrap_err()
            .contains("duplicate source")
    );
    assert!(index.source_key(&[Value::Null]).is_err());
    index.begin_target().unwrap();
    assert!(!index.target_missing(&key(1, "A")).unwrap());
    assert!(!index.target_missing(&key(1, "a")).unwrap());
    assert!(index.target_missing(&key(2, "A")).unwrap());
    assert!(
        index
            .target_missing(&[Value::Text("1".into()), Value::Text("A".into())])
            .unwrap()
    );
    assert!(
        index
            .target_missing(&key(2, "A"))
            .unwrap_err()
            .contains("duplicate target")
    );
    assert!(index.source_key(&key(3, "x")).is_err());
    drop(index);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn indexes_many_keys_and_reports_only_missing_targets() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = KeyIndex::create(dir.path()).unwrap();
    for i in 0..100_000 {
        index
            .source_key(&[Value::Int(i), Value::Text("東京".into())])
            .unwrap();
    }
    index.begin_target().unwrap();
    let mut missing = 0;
    for i in 50_000..150_000 {
        missing += usize::from(
            index
                .target_missing(&[Value::Int(i), Value::Text("東京".into())])
                .unwrap(),
        );
    }
    assert_eq!(missing, 50_000);
}

#[test]
fn phases_and_key_types_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = KeyIndex::create(dir.path()).unwrap();
    assert!(index.target_missing(&[Value::Int(1)]).is_err());
    assert!(index.source_key(&[]).is_err());
    assert!(index.source_key(&[Value::Float(1.0)]).is_err());
    index.begin_target().unwrap();
    assert!(index.begin_target().is_err());
}
