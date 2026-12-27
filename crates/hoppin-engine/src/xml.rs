//! `xml-input`: one row per element found by a path (`/orders/order`), with
//! a column per field path relative to that element (`customer`,
//! `address/city`, `@id`), as Apache Hop's "Get data from XML" does.
//!
//! The file is read as a stream; only the element of the current row is
//! kept in memory, so large files are fine. Paths are the simple subset of
//! XPath that Hop projects use: element names separated by `/`, `.` for
//! the element itself, and `@name` at the end for an attribute. A path that
//! does not start with `/` (or starts with `//`) finds the element at any
//! depth.

use std::io::BufRead;
use std::sync::Arc;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use quick_xml::Reader;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, Event};

/// Deeper rows are refused: walking them recurses.
const MAX_DEPTH: usize = 500;

/// An element of the current row, with its attributes and string value.
#[derive(Debug, Default)]
struct Node {
    name: Arc<str>,
    attrs: Vec<(Arc<str>, String)>,
    /// The text directly inside the element.
    own: String,
    children: Vec<Node>,
}

impl Node {
    /// The XPath string value: every text inside, in document order.
    fn string_value(&self, out: &mut String) {
        out.push_str(&self.own);
        for c in &self.children {
            c.string_value(out);
        }
    }
}

/// Whether an element name matches a path step (`ns:a` also matches `a`).
fn matches(name: &str, step: &str) -> bool {
    // The part after the last `:`, compared without searching for it.
    // The `:` is looked at before comparing: most names that do not match
    // then cost no comparison.
    name == step
        || step == "*"
        || name.len() > step.len()
            && name.as_bytes()[name.len() - step.len() - 1] == b':'
            && name.ends_with(step)
            && !step.contains(':')
}

/// A field path, checked when the definition is read.
#[derive(Debug, Clone, PartialEq)]
struct FieldPath {
    steps: Vec<String>,
    attr: Option<String>,
}

fn field_path(p: &str) -> Result<FieldPath, String> {
    let mut steps: Vec<String> = Vec::new();
    let mut attr = None;
    let parts: Vec<&str> = p.trim().split('/').collect();
    for (i, s) in parts.iter().enumerate() {
        let s = s.trim();
        if let Some(a) = s.strip_prefix('@') {
            if i + 1 != parts.len() || a.is_empty() {
                return Err(format!(
                    "field path `{p}`: an attribute (`@name`) can only be the last part, as in `address/@type`"
                ));
            }
            attr = Some(a.to_string());
        } else if s == "." || (s.is_empty() && parts.len() == 1) {
        } else if s == ".." {
            return Err(format!(
                "field path `{p}`: `..` (the parent element) is not supported; choose the parent in `loop` and use a longer path for the fields"
            ));
        } else if s.is_empty() || s.contains(['[', '(', ']', ')']) {
            return Err(format!(
                "field path `{p}`: only element names separated by `/` and a final `@attribute` are supported"
            ));
        } else {
            steps.push(s.to_string());
        }
    }
    Ok(FieldPath { steps, attr })
}

/// The value of `path` in the row's element; `take` moves it out instead of
/// copying, for a value no other field reads (see [`movable`]).
fn eval(node: &mut Node, path: &FieldPath, take: bool) -> Value {
    let mut at = node;
    for s in &path.steps {
        match at.children.iter_mut().find(|c| matches(&c.name, s)) {
            Some(c) => at = c,
            None => return Value::Null,
        }
    }
    let owned = |v: &mut String| {
        if take { std::mem::take(v) } else { v.clone() }
    };
    match &path.attr {
        Some(a) => at
            .attrs
            .iter_mut()
            .find(|(k, _)| matches(k, a))
            .map_or(Value::Null, |(_, v)| Value::Text(owned(v))),
        None if at.children.is_empty() => Value::Text(owned(&mut at.own)),
        None => {
            let mut s = String::new();
            at.string_value(&mut s);
            Value::Text(s)
        }
    }
}

/// Whether two path steps can match the same name.
fn overlap(a: &str, b: &str) -> bool {
    a == "*" || b == "*" || matches(a, b) || matches(b, a)
}

/// For each field, whether what it reads is read by no other field.
fn movable(paths: &[FieldPath]) -> Vec<bool> {
    let prefix = |a: &[String], b: &[String]| {
        a.len() <= b.len() && a.iter().zip(b).all(|(x, y)| overlap(x, y))
    };
    paths
        .iter()
        .enumerate()
        .map(|(i, p)| {
            !paths.iter().enumerate().any(|(j, q)| {
                i != j
                    && match (&p.attr, &q.attr) {
                        (Some(a), Some(b)) => {
                            overlap(a, b)
                                && p.steps.len() == q.steps.len()
                                && prefix(&p.steps, &q.steps)
                        }
                        // The text of an element holds that of those inside.
                        (None, None) => prefix(&q.steps, &p.steps),
                        _ => false,
                    }
            })
        })
        .collect()
}

/// Checks a `loop` path and field paths (for the definition parser).
pub fn check(loop_path: &str, fields: &[(String, String)]) -> Result<(), String> {
    loop_steps(loop_path)?;
    if fields.is_empty() {
        return Err(
            "`fields` is empty: name the columns and their paths, for example fields = { id = \"@id\", customer = \"customer\" }"
                .into(),
        );
    }
    for (_, p) in fields {
        field_path(p)?;
    }
    Ok(())
}

/// The element names of `loop` and whether it is anchored at the root.
fn loop_steps(p: &str) -> Result<(Vec<String>, bool), String> {
    let t = p.trim();
    let (anchored, rest) = if let Some(r) = t.strip_prefix("//") {
        (false, r)
    } else if let Some(r) = t.strip_prefix('/') {
        (true, r)
    } else {
        (false, t)
    };
    let steps: Vec<String> = rest.split('/').map(|s| s.trim().to_string()).collect();
    if steps
        .iter()
        .any(|s| s.is_empty() || s.starts_with('@') || s.contains(['[', '(', '.']))
    {
        return Err(format!(
            "loop path `{p}`: write element names separated by `/`, for example \"/orders/order\""
        ));
    }
    Ok((steps, anchored))
}

pub struct XmlSource {
    name: String,
    schema: Schema,
    reader: Reader<Box<dyn BufRead + Send>>,
    buf: Vec<u8>,
    loop_steps: Vec<String>,
    anchored: bool,
    fields: Vec<FieldPath>,
    movable: Vec<bool>,
    /// Names of the open elements outside the current row.
    stack: Vec<Arc<str>>,
    shapes: Shapes,
    count: u64,
}

impl XmlSource {
    pub fn open(
        path: &std::path::Path,
        loop_path: &str,
        fields: &[(String, String)],
    ) -> Result<XmlSource, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let (loop_steps, anchored) = loop_steps(loop_path)?;
        let mut paths = Vec::new();
        for (_, p) in fields {
            paths.push(field_path(p)?);
        }
        let mut inner: Box<dyn BufRead + Send> = Box::new(std::io::BufReader::new(file));
        // Skip a UTF-8 byte order mark.
        if inner
            .fill_buf()
            .map_err(|e| e.to_string())?
            .starts_with(b"\xEF\xBB\xBF")
        {
            inner.consume(3);
        }
        Ok(XmlSource {
            name,
            schema: Schema::new(
                fields
                    .iter()
                    .map(|(n, _)| Field::new(n, DataType::String))
                    .collect(),
            ),
            reader: Reader::from_reader(inner),
            buf: Vec::new(),
            loop_steps,
            anchored,
            movable: movable(&paths),
            fields: paths,
            stack: Vec::new(),
            shapes: Shapes::default(),
            count: 0,
        })
    }

    fn is_loop(&self, name: &str) -> bool {
        let n = self.loop_steps.len();
        let depth = self.stack.len() + 1;
        if (self.anchored && depth != n) || depth < n {
            return false;
        }
        let names = self.stack[depth - n..]
            .iter()
            .map(|s| &**s)
            .chain(std::iter::once(name));
        names.zip(&self.loop_steps).all(|(a, s)| matches(a, s))
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        format!(
            "not valid XML near byte {}: {e}",
            self.reader.buffer_position()
        )
    }

    /// Reads the rest of the element that `start` opened.
    fn read_node(&mut self, start: Node) -> Result<Node, String> {
        let mut open = vec![start];
        // Events borrow the buffer, so it is taken out of `self` meanwhile:
        // copying each event costs more than parsing it.
        let mut buf = std::mem::take(&mut self.buf);
        loop {
            buf.clear();
            let ev = match self.reader.read_event_into(&mut buf) {
                Ok(ev) => ev,
                Err(e) => return Err(self.err(e)),
            };
            if open.len() >= MAX_DEPTH {
                return Err(self.err(format!("elements nested more than {MAX_DEPTH} deep")));
            }
            match ev {
                Event::Start(e) => open.push(self.shapes.node(&e).map_err(|e| self.err(e))?),
                Event::Empty(e) => {
                    let n = self.shapes.node(&e).map_err(|e| self.err(e))?;
                    open.last_mut().expect("open").children.push(n);
                }
                Event::End(_) => {
                    let n = open.pop().expect("open");
                    match open.last_mut() {
                        Some(p) => p.children.push(n),
                        None => {
                            self.buf = buf;
                            return Ok(n);
                        }
                    }
                }
                Event::Text(t) => open
                    .last_mut()
                    .expect("open")
                    .own
                    .push_str(&t.xml10_content()),
                Event::CData(t) => open
                    .last_mut()
                    .expect("open")
                    .own
                    .push_str(&t.xml10_content()),
                Event::GeneralRef(r) => entity(&r, &mut open.last_mut().expect("open").own),
                Event::Eof => {
                    return Err(format!(
                        "the file ends inside <{}>",
                        open.last().expect("open").name
                    ));
                }
                _ => {}
            }
        }
    }

    fn next_node(&mut self) -> Result<Option<Node>, String> {
        let mut buf = std::mem::take(&mut self.buf);
        loop {
            buf.clear();
            let ev = match self.reader.read_event_into(&mut buf) {
                Ok(ev) => ev,
                Err(e) => return Err(self.err(e)),
            };
            match ev {
                Event::Start(e) => {
                    let n = self.shapes.node(&e).map_err(|e| self.err(e))?;
                    if self.is_loop(&n.name) {
                        self.buf = buf;
                        return self.read_node(n).map(Some);
                    }
                    self.stack.push(n.name);
                }
                Event::Empty(e) => {
                    let n = self.shapes.node(&e).map_err(|e| self.err(e))?;
                    if self.is_loop(&n.name) {
                        self.buf = buf;
                        return Ok(Some(n));
                    }
                }
                Event::End(_) => {
                    self.stack.pop();
                }
                Event::Eof => {
                    self.buf = buf;
                    return Ok(None);
                }
                _ => {}
            }
        }
    }
}

/// The names of elements and attributes seen so far, so that a file of like
/// rows does not copy and check them again for every row.
#[derive(Default)]
struct Shapes(Vec<(Arc<str>, Vec<Arc<str>>)>);

/// Shapes remembered; other elements are read the ordinary way.
const SHAPES: usize = 16;

impl Shapes {
    fn node(&mut self, e: &BytesStart) -> Result<Node, String> {
        let element = e.name();
        let element: &str = element.as_ref();
        if let Some(node) = self.0.iter().find_map(|s| like(e, element, s)) {
            return Ok(node);
        }
        let mut attrs = Vec::new();
        for a in e.attributes() {
            let a = a.map_err(|e| e.to_string())?;
            attrs.push((Arc::from(a.key.as_ref()), value_of(&a)?));
        }
        let name: Arc<str> = Arc::from(element);
        if self.0.len() < SHAPES {
            let keys = attrs
                .iter()
                .map(|(k, _): &(Arc<str>, _)| k.clone())
                .collect();
            self.0.push((name.clone(), keys));
        }
        Ok(Node {
            name,
            attrs,
            ..Node::default()
        })
    }
}

/// The node, if it has this name and exactly these attributes: they are then
/// known to be distinct. `None` also for anything wrong, which the ordinary
/// reading reports.
fn like(e: &BytesStart, element: &str, (name, keys): &(Arc<str>, Vec<Arc<str>>)) -> Option<Node> {
    if **name != *element {
        return None;
    }
    let mut found = e.attributes();
    found.with_checks(false);
    let mut attrs = Vec::with_capacity(keys.len());
    for key in keys {
        let a = found.next()?.ok()?;
        if a.key.as_ref() != &**key {
            return None;
        }
        attrs.push((key.clone(), value_of(&a).ok()?));
    }
    found.next().is_none().then(|| Node {
        name: name.clone(),
        attrs,
        ..Node::default()
    })
}

fn value_of(a: &Attribute) -> Result<String, String> {
    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .map(std::borrow::Cow::into_owned)
        .map_err(|e| e.to_string())
}

pub(crate) fn entity(r: &quick_xml::events::BytesRef, out: &mut String) {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        out.push(c);
        return;
    }
    match r.xml10_content().as_ref() {
        "amp" => out.push('&'),
        "lt" => out.push('<'),
        "gt" => out.push('>'),
        "quot" => out.push('"'),
        "apos" => out.push('\''),
        other => {
            out.push('&');
            out.push_str(other);
            out.push(';');
        }
    }
}

impl RecordSource for XmlSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let node = self
            .next_node()
            .map_err(|e| DataError::new(Location::file(&self.name), e))?;
        Ok(node.map(|mut n| {
            self.count += 1;
            let fields = self.fields.iter().zip(&self.movable);
            Item::Row(Row {
                row: self.count,
                values: fields.map(|(p, &take)| eval(&mut n, p, take)).collect(),
            })
        }))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

#[cfg(test)]
mod tests {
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
            let mut s =
                XmlSource::open(&f, "/r/a", &[("x".to_string(), "@x".to_string())]).unwrap();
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
}
