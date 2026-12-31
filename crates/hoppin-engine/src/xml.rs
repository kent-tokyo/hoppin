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
    // `*[name()='x']` asks for the name as written.
    if let Some(exact) = step.strip_prefix('=') {
        return name == exact;
    }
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
    /// The attribute is on the element this many levels above the row's.
    up: usize,
    /// An absolute path outside the rows: its value is the first one in
    /// the document, the same for every row (`steps` from the root).
    from_root: bool,
    steps: Vec<String>,
    attr: Option<String>,
}

/// `*[name()='x']` as the step `=x`.
fn plain_names(p: &str) -> String {
    let mut out = String::new();
    let mut rest = p;
    while let Some(at) = rest.find("*[name()=") {
        let after = &rest[at + "*[name()=".len()..];
        let quote = after.chars().next().filter(|c| matches!(c, '\'' | '"'));
        let name = quote.and_then(|q| after[1..].split_once(q));
        match name {
            Some((name, tail))
                if tail.starts_with(']')
                    && !name.is_empty()
                    && !name.contains(['/', '[', '(', '@', '*', '=']) =>
            {
                out.push_str(&rest[..at]);
                out.push('=');
                out.push_str(name);
                rest = &tail[1..];
            }
            _ => break,
        }
    }
    out.push_str(rest);
    out
}

/// A field path of a row whose `loop` is given: `/root/@a` reads the root
/// element's attribute, as XPath does from any row.
fn field_path_at(p: &str, loop_steps: &[String], anchored: bool) -> Result<FieldPath, String> {
    if let Some(rest) = p.trim().strip_prefix('/')
        && let Some((root, attr)) = rest.split_once("/@")
        && anchored
        && loop_steps.len() > 1
        && plain_names(root.trim()).trim_start_matches('=') == loop_steps[0].trim_start_matches('=')
        && !attr.contains('/')
        && !attr.is_empty()
    {
        return Ok(FieldPath {
            up: loop_steps.len() - 1,
            from_root: false,
            steps: Vec::new(),
            attr: Some(attr.trim().to_string()),
        });
    }
    if let Some(rest) = p.trim().strip_prefix('/')
        && !rest.starts_with('/')
        && anchored
    {
        let mut path = field_path(rest)?;
        let inside = path.steps.len() >= loop_steps.len()
            && path
                .steps
                .iter()
                .zip(loop_steps)
                .all(|(a, b)| overlap(a, b));
        if path.attr.is_some() && path.up == 0 && !path.steps.is_empty() && !inside {
            path.from_root = true;
            return Ok(path);
        }
        return Err(format!(
            "field path `{p}`: an absolute path reads only an attribute outside the rows, as in `/order/header/@date`; write paths from the row otherwise"
        ));
    }
    field_path(p)
}

fn field_path(p: &str) -> Result<FieldPath, String> {
    let mut steps: Vec<String> = Vec::new();
    let mut attr = None;
    let mut up = 0;
    let written = plain_names(p.trim());
    let parts: Vec<&str> = written.split('/').collect();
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
        } else if s == ".." && i == up && parts.last().is_some_and(|l| l.starts_with('@')) {
            up += 1;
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
    if up > 0 && !steps.is_empty() {
        return Err(format!(
            "field path `{p}`: after `..` only an attribute can follow, as in `../@id`"
        ));
    }
    Ok(FieldPath {
        up,
        from_root: false,
        steps,
        attr,
    })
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

/// The attribute of the element `up` levels above the row's.
fn ancestor(parents: &[Vec<(Arc<str>, String)>], up: usize, path: &FieldPath) -> Value {
    parents
        .len()
        .checked_sub(up)
        .and_then(|at| {
            let name = path.attr.as_deref()?;
            parents[at].iter().find(|(k, _)| matches(k, name))
        })
        .map_or(Value::Null, |(_, v)| Value::Text(v.clone()))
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
                    && p.up == q.up
                    && p.from_root == q.from_root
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

/// The first value each absolute field path finds in the document.
fn first_values(
    inner: Box<dyn BufRead + Send>,
    paths: &[FieldPath],
) -> Result<Vec<Option<String>>, String> {
    let mut found: Vec<Option<String>> = vec![None; paths.len()];
    let mut missing = paths.iter().filter(|p| p.from_root).count();
    let mut reader = Reader::from_reader(inner);
    let mut buf = Vec::new();
    let mut stack: Vec<Arc<str>> = Vec::new();
    let mut shapes = Shapes::default();
    while missing > 0 {
        buf.clear();
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| format!("not valid XML near byte {}: {e}", reader.buffer_position()))?;
        let (node, open) = match ev {
            Event::Start(e) => (shapes.node(&e)?, true),
            Event::Empty(e) => (shapes.node(&e)?, false),
            Event::End(_) => {
                stack.pop();
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        stack.push(node.name.clone());
        for (path, slot) in paths.iter().zip(&mut found) {
            if path.from_root
                && slot.is_none()
                && path.steps.len() == stack.len()
                && stack.iter().zip(&path.steps).all(|(a, b)| matches(a, b))
                && let Some(name) = path.attr.as_deref()
                && let Some((_, v)) = node.attrs.iter().find(|(k, _)| matches(k, name))
            {
                *slot = Some(v.clone());
                missing -= 1;
            }
        }
        if !open {
            stack.pop();
        }
    }
    Ok(found)
}

/// Checks a `loop` path and field paths (for the definition parser).
pub fn check(loop_path: &str, fields: &[(String, String)]) -> Result<(), String> {
    let (steps, anchored) = loop_steps(loop_path)?;
    if fields.is_empty() {
        return Err(
            "`fields` is empty: name the columns and their paths, for example fields = { id = \"@id\", customer = \"customer\" }"
                .into(),
        );
    }
    for (_, p) in fields {
        field_path_at(p, &steps, anchored)?;
    }
    Ok(())
}

/// The element names of `loop` and whether it is anchored at the root.
fn loop_steps(p: &str) -> Result<(Vec<String>, bool), String> {
    let written = plain_names(p.trim());
    let t = written.as_str();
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
    constants: Vec<Option<String>>,
    movable: Vec<bool>,
    /// Names of the open elements outside the current row.
    stack: Vec<Arc<str>>,
    /// Their attributes, when a field reads one.
    keep_parents: bool,
    parents: Vec<Vec<(Arc<str>, String)>>,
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
        let reader = || -> Result<Box<dyn BufRead + Send>, String> {
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            Ok(Box::new(std::io::BufReader::new(file)))
        };
        Self::read(name, &reader, loop_path, fields)
    }

    fn read(
        name: String,
        open: &dyn Fn() -> Result<Box<dyn BufRead + Send>, String>,
        loop_path: &str,
        fields: &[(String, String)],
    ) -> Result<XmlSource, String> {
        let (loop_steps, anchored) = loop_steps(loop_path)?;
        let mut paths = Vec::new();
        for (_, p) in fields {
            paths.push(field_path_at(p, &loop_steps, anchored)?);
        }
        let constants = if paths.iter().any(|p| p.from_root) {
            first_values(open()?, &paths)?
        } else {
            Vec::new()
        };
        let mut inner = open()?;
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
            keep_parents: paths.iter().any(|p| p.up > 0),
            parents: Vec::new(),
            fields: paths,
            constants,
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
                    if self.keep_parents {
                        self.parents.push(n.attrs);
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
                    self.parents.truncate(self.stack.len());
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
            let parents = &self.parents;
            let constants = &self.constants;
            Item::Row(Row {
                row: self.count,
                values: fields
                    .enumerate()
                    .map(|(i, (p, &take))| match p.up {
                        _ if p.from_root => constants[i].clone().map_or(Value::Null, Value::Text),
                        0 => eval(&mut n, p, take),
                        up => ancestor(parents, up, p),
                    })
                    .collect(),
            })
        }))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `xml-explode`: one row for every element the loop path finds in the XML
/// a column holds (or in the file it names), with the columns the field paths
/// read added, as Hop's "Get data from XML" does with a field as its source.
/// A row whose XML holds no such element makes none.
pub struct XmlExplode {
    column: String,
    loop_path: String,
    fields: Vec<(String, String)>,
    from_file: bool,
    index: usize,
}

impl XmlExplode {
    pub fn new(
        column: String,
        loop_path: String,
        fields: Vec<(String, String)>,
        from_file: bool,
    ) -> Result<XmlExplode, String> {
        check(&loop_path, &fields)?;
        Ok(XmlExplode {
            column,
            loop_path,
            fields,
            from_file,
            index: 0,
        })
    }

    fn rows(&self, value: &str, row: &Row) -> Result<Vec<Row>, String> {
        let mut source = if self.from_file {
            let path = value.strip_prefix("file://").unwrap_or(value);
            XmlSource::open(std::path::Path::new(path), &self.loop_path, &self.fields)
                .map_err(|e| format!("{path}: {e}"))?
        } else {
            let text = value.as_bytes().to_vec();
            let open = move || -> Result<Box<dyn BufRead + Send>, String> {
                Ok(Box::new(std::io::Cursor::new(text.clone())))
            };
            XmlSource::read(self.column.clone(), &open, &self.loop_path, &self.fields)?
        };
        let mut rows = Vec::new();
        while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
            if let Item::Row(found) = item {
                let mut values = row.values.clone();
                values.extend(found.values);
                rows.push(Row {
                    row: row.row,
                    values,
                });
            }
        }
        Ok(rows)
    }
}

impl crate::transform::Transform for XmlExplode {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut fields = input.fields.clone();
        for (name, _) in &self.fields {
            if fields.iter().any(|f| &f.name == name) {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{name}`; use another name"),
                ));
            }
            fields.push(Field::new(name, DataType::String));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<crate::transform::Outcome, DataError> {
        let value = match &row.values[self.index] {
            Value::Null => String::new(),
            v => v.to_string(),
        };
        // Hop stops on an empty field.
        let rows = if value.trim().is_empty() {
            Err("the XML column is empty".to_string())
        } else {
            self.rows(&value, &row)
        };
        rows.map(crate::transform::Outcome::Many)
            .map_err(|e| DataError::new(Location::default(), format!("`{}`: {e}", self.column)))
    }
}

#[cfg(test)]
#[path = "../tests/unit/xml_tests.rs"]
mod tests;
