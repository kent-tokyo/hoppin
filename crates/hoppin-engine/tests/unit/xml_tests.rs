use super::*;

fn rows(xml: &str, lp: &str, fields: &[(&str, &str)]) -> Vec<Vec<Value>> {
    let dir = std::env::temp_dir().join(format!("hoppin-xml-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join(format!("{}.xml", lp.len() + fields.len() * 100 + xml.len()));
    std::fs::write(&f, xml).unwrap();
    let fields: Vec<(String, String)> = fields
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let mut s = XmlSource::open(&f, lp, &fields).unwrap();
    let mut out = Vec::new();
    while let Some(Item::Row(r)) = s.next_item().unwrap() {
        out.push(r.values);
    }
    out
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn rows_from_elements_and_attributes() {
    let xml = "\u{feff}<?xml version=\"1.0\"?><orders>\
            <order id=\"1\" status=\"new\"><customer>A &amp; B</customer><address><city>東京</city></address></order>\
            <other><order id=\"x\"/></other>\
            <order id=\"2\"/></orders>";
    let r = rows(
        xml,
        "/orders/order",
        &[
            ("id", "@id"),
            ("status", "@status"),
            ("customer", "customer"),
            ("city", "address/city"),
        ],
    );
    assert_eq!(
        r,
        vec![
            vec![t("1"), t("new"), t("A & B"), t("東京")],
            vec![t("2"), Value::Null, Value::Null, Value::Null],
        ]
    );
    // Unanchored: every `order`, at any depth.
    let r = rows(xml, "order", &[("id", "@id")]);
    assert_eq!(r, vec![vec![t("1")], vec![t("x")], vec![t("2")]]);
}

#[test]
fn values_read_twice_are_there_twice() {
    let xml = "<r><a x=\"1\"><x:b>t</x:b></a><a x=\"2\"><x:b>u</x:b></a></r>";
    let r = rows(
        xml,
        "/r/a",
        &[
            ("p", "@x"),
            ("q", "@*"),
            ("all", "."),
            ("b", "b"),
            ("c", "x:b"),
        ],
    );
    assert_eq!(
        r,
        vec![
            vec![t("1"), t("1"), t("t"), t("t"), t("t")],
            vec![t("2"), t("2"), t("u"), t("u"), t("u")],
        ]
    );
}

#[test]
fn a_repeated_attribute_is_rejected_after_like_elements() {
    let dir = std::env::temp_dir().join(format!("hoppin-xml-dup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for bad in [
        "<a x=\"3\" x=\"4\"/>",
        "<a x=\"3\" y=\"4\" x=\"5\"/>",
        "<a x=3/>",
    ] {
        let f = dir.join(format!("{}.xml", bad.len()));
        std::fs::write(&f, format!("<r><a x=\"1\"/><a x=\"2\" y=\"2\"/>{bad}</r>")).unwrap();
        let mut s = XmlSource::open(&f, "/r/a", &[("x".to_string(), "@x".to_string())]).unwrap();
        assert!(s.next_item().unwrap().is_some());
        assert!(s.next_item().unwrap().is_some());
        let e = s.next_item().unwrap_err().to_string();
        assert!(e.contains("not valid XML near byte"), "{e}");
    }
}

#[test]
fn bad_paths_are_explained() {
    assert!(check("/a/b", &[]).unwrap_err().contains("fields"));
    let f = |p: &str| vec![("x".to_string(), p.to_string())];
    assert!(check("/a/@b", &f("c")).is_err());
    assert!(check("/a", &f("../c")).unwrap_err().contains("parent"));
    assert!(check("/a", &f("@b/c")).unwrap_err().contains("last"));
    assert!(check("/a", &f("c[1]")).is_err());
    assert!(check("/a", &f(".")).is_ok());
}
