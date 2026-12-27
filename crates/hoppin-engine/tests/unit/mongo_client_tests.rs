use super::*;

#[test]
fn paths_build_documents_and_arrays() {
    let mut root = Bson::Document(Document::new());
    for (path, v) in [("ids[1]", "b"), ("ids[0]", "a"), ("x.y", "c")] {
        set(&mut root, &parts(path).unwrap(), Bson::String(v.into())).unwrap();
    }
    let mut out = String::new();
    json_text(&root, &mut out);
    assert_eq!(out, r#"{"ids": ["a", "b"], "x": {"y": "c"}}"#);
    let Bson::Document(d) = root else { panic!() };
    assert_eq!(text(lookup(&d, &parts("$.ids[1]").unwrap()).unwrap()), "b");
    assert!(lookup(&d, &parts("x.z").unwrap()).is_none());
}

#[test]
fn extended_json_is_read() {
    let d = document(r#"{"_id": {"$oid": "0123456789abcdef01234567"}}"#, "q").unwrap();
    assert!(matches!(d.get("_id"), Some(Bson::ObjectId(_))));
    let loose = document(r#"{$or: [{name: 'a "b"'}, {"n": true}]}"#, "q").unwrap();
    assert_eq!(loose.get_array("$or").unwrap().len(), 2);
}
