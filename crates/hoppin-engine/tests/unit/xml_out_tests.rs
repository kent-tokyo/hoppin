use super::*;
use hoppin_core::data::{DataType, Field};

fn run(template: &str, cols: &[&str], rows: &[&[Value]], compact: bool) -> String {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-xmlout-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("o.xml");
    let t = Template::parse(template).unwrap();
    let mut w = XmlWriter::new(OutputFile::create(&path).unwrap(), t, compact, true);
    let schema = Schema::new(
        cols.iter()
            .map(|c| Field::new(*c, DataType::String))
            .collect(),
    );
    w.begin(&schema).unwrap();
    for (i, r) in rows.iter().enumerate() {
        w.write(&Row {
            row: i as u64 + 1,
            values: r.to_vec(),
        })
        .unwrap();
    }
    w.finish().unwrap();
    w.into_file().unwrap().commit().unwrap();
    let s = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    s
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn groups_and_loops() {
    let out = run(
        r#"<regions><region hoppin:each="region" code="{region}">
                 <order hoppin:each="id" id="{id}"><customer>{customer}</customer>
                   <lines><line hoppin:each="row" sku="{sku}"><qty>{qty}</qty></line></lines>
                   <note>end</note>
                 </order></region></regions>"#,
        &["region", "id", "customer", "sku", "qty"],
        &[
            &[t("EU"), t("1"), t("Ann"), t("A"), t("2")],
            &[t("EU"), t("1"), t("Ann"), t("B"), Value::Null],
            &[t("EU"), t("2"), t("Bo"), t("C"), t("1")],
            &[t("US"), t("3"), t("Cy & Co"), t("D"), t("5")],
        ],
        false,
    );
    assert_eq!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<regions>
  <region code="EU">
    <order id="1">
      <customer>Ann</customer>
      <lines>
        <line sku="A">
          <qty>2</qty>
        </line>
        <line sku="B">
          <qty/>
        </line>
      </lines>
      <note>end</note>
    </order>
    <order id="2">
      <customer>Bo</customer>
      <lines>
        <line sku="C">
          <qty>1</qty>
        </line>
      </lines>
      <note>end</note>
    </order>
  </region>
  <region code="US">
    <order id="3">
      <customer>Cy &amp; Co</customer>
      <lines>
        <line sku="D">
          <qty>5</qty>
        </line>
      </lines>
      <note>end</note>
    </order>
  </region>
</regions>
"#
    );
}

#[test]
fn root_loop_fragment_compact_and_no_rows() {
    let out = run(
        r#"<l><c hoppin:each="row" id="{id}"><hoppin:xml column="x" strip="true"/></c></l>"#,
        &["id", "x"],
        &[&[t("1"), t("<w><a>1</a></w>")], &[t("2"), Value::Null]],
        true,
    );
    assert_eq!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<l><c id=\"1\"><a>1</a></c><c id=\"2\"></c></l>"
    );
    let out = run(
        r#"<list title="{{x}}"><item hoppin:each="row">{v}</item></list>"#,
        &["v"],
        &[],
        false,
    );
    assert_eq!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<list title=\"{x}\">\n</list>\n"
    );
}

#[test]
fn template_errors() {
    let e = Template::parse("<a><b hoppin:each=\"row\"/><c hoppin:each=\"row\"/></a>").unwrap_err();
    assert!(e.contains("one path"), "{e}");
    let e = Template::parse("<a>{x</a>").unwrap_err();
    assert!(e.contains("closing"), "{e}");
    let mut t = Template::parse("<a>{nmae}</a>").unwrap();
    let e = t
        .bind(&Schema::new(vec![Field::new("name", DataType::String)]))
        .unwrap_err();
    assert!(e.contains("did you mean `name`"), "{e}");
}
