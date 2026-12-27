//! `xml-output`: rows written into an XML document shaped by a template,
//! as Apache Hop's "XML Output (Advanced)" does with its element tree.
//!
//! The template is the document itself, with `{column}` where a value goes
//! (in text or in an attribute) and a `hoppin:each` attribute on the
//! elements that repeat:
//!
//! ```xml
//! <orders>
//!   <customer hoppin:each="customer" name="{customer}">
//!     <order hoppin:each="row" id="{id}">
//!       <total>{total}</total>
//!     </order>
//!   </customer>
//! </orders>
//! ```
//!
//! `hoppin:each="row"` makes one element per row; `hoppin:each="customer"`
//! (one or more columns, separated by commas) makes one element per run of
//! rows with the same values, so the rows should be sorted by them. The
//! repeating elements must lie on one path from the root. Elements that do
//! not repeat are written once inside their parent, with the values of the
//! first row of that parent. `<hoppin:xml column="c"/>` copies the XML
//! held in column `c` as it is (`strip = "true"` leaves out its outer
//! element). `{{` and `}}` write `{` and `}`.
//!
//! A text or attribute that is only one `{column}` whose value is NULL
//! leaves out the attribute; the element is written empty (`<total/>`), or
//! left out when `empty-elements = false`.
//!
//! Rows are written as they come; only the first row of each open
//! repeating element is kept.

use std::io::Write;

use hoppin_core::data::{Row, Schema, Value};
use hoppin_core::output::OutputFile;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

const EACH: &str = "hoppin:each";
const FRAGMENT: &str = "hoppin:xml";

/// A piece of a text or attribute value.
#[derive(Debug, Clone)]
enum Part {
    Lit(String),
    /// A column, by name until [`Template::bind`], then by index.
    Col(String, usize),
}

#[derive(Debug, Clone)]
enum Each {
    Row,
    Group(Vec<(String, usize)>),
}

#[derive(Debug, Clone)]
enum Node {
    Elem(Box<Elem>),
    Text(Vec<Part>),
    Fragment {
        column: (String, usize),
        strip: bool,
    },
}

#[derive(Debug, Clone)]
struct Elem {
    name: String,
    attrs: Vec<(String, Vec<Part>)>,
    children: Vec<Node>,
    each: Option<Each>,
    /// The child that holds the next repeating element, if any.
    chain: Option<usize>,
}

/// Resolves a column name to its index.
type Finder<'a> = dyn Fn(&mut (String, usize)) -> Result<(), String> + 'a;

/// A parsed `template`.
#[derive(Debug, Clone)]
pub struct Template {
    roots: Vec<Node>,
}

fn parts(s: &str) -> Result<Vec<Part>, String> {
    let mut out = Vec::new();
    let mut lit = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                lit.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                lit.push('}');
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => {
                            return Err(format!(
                                "`{{{name}` has no closing `}}` (write `{{{{` for a plain `{{`)"
                            ));
                        }
                    }
                }
                let name = name.trim();
                if name.is_empty() {
                    return Err("`{}` names no column".into());
                }
                if !lit.is_empty() {
                    out.push(Part::Lit(std::mem::take(&mut lit)));
                }
                out.push(Part::Col(name.to_string(), 0));
            }
            '}' => return Err("a `}` without `{` (write `}}` for a plain `}`)".into()),
            c => lit.push(c),
        }
    }
    if !lit.is_empty() {
        out.push(Part::Lit(lit));
    }
    Ok(out)
}

fn start(e: &BytesStart) -> Result<Node, String> {
    let name = e.name().as_ref().to_string();
    let mut attrs = Vec::new();
    let mut each = None;
    let mut column = None;
    let mut strip = false;
    for a in e.attributes() {
        let a = a.map_err(|err| format!("<{name}>: {err}"))?;
        let key = a.key.as_ref().to_string();
        let value = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| format!("<{name}>: {err}"))?
            .into_owned();
        if name == FRAGMENT {
            match key.as_str() {
                "column" => column = Some(value),
                "strip" => strip = value.trim() == "true",
                other => {
                    return Err(format!(
                        "<{FRAGMENT}> takes `column` and `strip`, not `{other}`"
                    ));
                }
            }
            continue;
        }
        if key == EACH {
            let v = value.trim();
            each = Some(if v == "row" {
                Each::Row
            } else {
                let cols: Vec<(String, usize)> = v
                    .split(',')
                    .map(|c| (c.trim().to_string(), 0))
                    .filter(|c| !c.0.is_empty())
                    .collect();
                if cols.is_empty() {
                    return Err(format!(
                        "<{name}>: {EACH} is empty; use \"row\" (one element per row) or column names"
                    ));
                }
                Each::Group(cols)
            });
        } else {
            attrs.push((
                key,
                parts(&value).map_err(|err| format!("<{name}>: {err}"))?,
            ));
        }
    }
    if name == FRAGMENT {
        let column = column.ok_or(format!(
            "<{FRAGMENT}> needs `column`: <{FRAGMENT} column=\"extras\"/>"
        ))?;
        return Ok(Node::Fragment {
            column: (column, 0),
            strip,
        });
    }
    Ok(Node::Elem(Box::new(Elem {
        name,
        attrs,
        children: Vec::new(),
        each,
        chain: None,
    })))
}

/// Whether `n` holds a repeating element; sets `chain` on the way and
/// refuses two repeating branches.
fn mark(n: &mut Node, path: &str) -> Result<bool, String> {
    let Node::Elem(e) = n else {
        return Ok(false);
    };
    let path = format!("{path}/{}", e.name);
    let mut found = None;
    for (i, c) in e.children.iter_mut().enumerate() {
        if mark(c, &path)? {
            if found.is_some() {
                return Err(format!(
                    "{path} has two children with repeating ({EACH}) elements; repeating elements must lie on one path"
                ));
            }
            found = Some(i);
        }
    }
    e.chain = found;
    Ok(found.is_some() || e.each.is_some())
}

impl Template {
    pub fn parse(text: &str) -> Result<Template, String> {
        let mut reader = Reader::from_str(text);
        let mut stack: Vec<Node> = Vec::new();
        let mut roots: Vec<Node> = Vec::new();
        let push = |stack: &mut Vec<Node>, roots: &mut Vec<Node>, n: Node| match stack.last_mut() {
            Some(Node::Elem(p)) => p.children.push(n),
            _ => roots.push(n),
        };
        let mut text = String::new();
        let flush = |text: &mut String, stack: &mut Vec<Node>, roots: &mut Vec<Node>| {
            let t = std::mem::take(text);
            if t.trim().is_empty() {
                return Ok(());
            }
            if stack.is_empty() {
                return Err(format!("text outside the elements: {}", t.trim()));
            }
            push(stack, roots, Node::Text(parts(t.trim())?));
            Ok(())
        };
        loop {
            let ev = reader
                .read_event()
                .map_err(|e| format!("the template is not well-formed XML: {e}"))?;
            match ev {
                Event::Text(t) => text.push_str(&t.xml10_content()),
                Event::CData(t) => text.push_str(&t.xml10_content()),
                Event::GeneralRef(r) => crate::xml::entity(&r, &mut text),
                Event::Start(e) => {
                    flush(&mut text, &mut stack, &mut roots)?;
                    let n = start(&e)?;
                    if matches!(n, Node::Fragment { .. }) {
                        return Err(format!(
                            "<{FRAGMENT}> must be empty: <{FRAGMENT} column=\"c\"/>"
                        ));
                    }
                    stack.push(n);
                }
                Event::Empty(e) => {
                    flush(&mut text, &mut stack, &mut roots)?;
                    let n = start(&e)?;
                    push(&mut stack, &mut roots, n);
                }
                Event::End(_) => {
                    flush(&mut text, &mut stack, &mut roots)?;
                    let n = stack.pop().ok_or("the template has an end tag too many")?;
                    push(&mut stack, &mut roots, n);
                }
                Event::Eof => {
                    flush(&mut text, &mut stack, &mut roots)?;
                    break;
                }
                // Declarations, comments and instructions are not copied.
                _ => {}
            }
        }
        if !stack.is_empty() {
            return Err("the template has an element that is not closed".into());
        }
        if roots.is_empty() {
            return Err("the template has no element".into());
        }
        let mut chained = 0;
        for r in &mut roots {
            if mark(r, "")? {
                chained += 1;
            }
        }
        if chained > 1 || (roots.len() > 1 && chained == roots.len()) {
            return Err(format!(
                "the template has more than one top element with repeating ({EACH}) elements"
            ));
        }
        Ok(Template { roots })
    }

    /// The columns the template names, each once.
    pub fn columns(&self) -> Vec<String> {
        fn walk(n: &Node, out: &mut Vec<String>) {
            let mut add = |p: &[Part]| {
                for x in p {
                    if let Part::Col(c, _) = x
                        && !out.contains(c)
                    {
                        out.push(c.clone());
                    }
                }
            };
            match n {
                Node::Text(p) => add(p),
                Node::Fragment { column, .. } => add(&[Part::Col(column.0.clone(), 0)]),
                Node::Elem(e) => {
                    for (_, p) in &e.attrs {
                        add(p);
                    }
                    if let Some(Each::Group(cols)) = &e.each {
                        let g: Vec<Part> = cols.iter().map(|c| Part::Col(c.0.clone(), 0)).collect();
                        add(&g);
                    }
                    for c in &e.children {
                        walk(c, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for r in &self.roots {
            walk(r, &mut out);
        }
        out
    }

    /// Column names to indexes in `schema`.
    fn bind(&mut self, schema: &Schema) -> Result<(), String> {
        let names: Vec<&str> = schema.fields.iter().map(|f| f.name.as_str()).collect();
        let find = |c: &mut (String, usize)| -> Result<(), String> {
            match names.iter().position(|n| *n == c.0) {
                Some(i) => {
                    c.1 = i;
                    Ok(())
                }
                None => {
                    let hint = crate::suggest::closest(&c.0, names.iter().copied())
                        .map(|h| format!("did you mean `{h}`? "))
                        .unwrap_or_default();
                    Err(format!(
                        "the template names column `{}`, which the rows do not have ({hint}columns: {})",
                        c.0,
                        names.join(", ")
                    ))
                }
            }
        };
        fn walk(n: &mut Node, find: &Finder) -> Result<(), String> {
            let parts = |p: &mut Vec<Part>| -> Result<(), String> {
                for x in p {
                    if let Part::Col(name, i) = x {
                        let mut c = (std::mem::take(name), 0);
                        find(&mut c)?;
                        *name = c.0;
                        *i = c.1;
                    }
                }
                Ok(())
            };
            match n {
                Node::Text(p) => parts(p),
                Node::Fragment { column, .. } => find(column),
                Node::Elem(e) => {
                    for (_, p) in &mut e.attrs {
                        parts(p)?;
                    }
                    if let Some(Each::Group(cols)) = &mut e.each {
                        for c in cols {
                            find(c)?;
                        }
                    }
                    for c in &mut e.children {
                        walk(c, find)?;
                    }
                    Ok(())
                }
            }
        }
        for r in &mut self.roots {
            walk(r, &find)?;
        }
        Ok(())
    }
}

/// Appends `s` as XML text or an attribute value. Returns a character that
/// XML 1.0 cannot carry, if `s` has one.
fn escape(s: &str, attr: bool, out: &mut String) -> Option<char> {
    let mut bad = None;
    for c in s.chars() {
        match c {
            '\t' | '\n' if !attr => out.push(c),
            // A reader turns these into a space in an attribute, and a CR
            // into a line feed anywhere.
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => bad = bad.or(Some(c)),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    bad
}

/// The value of `parts` for `row`; `None` when it is one column that is
/// NULL.
fn eval(parts: &[Part], row: &[Value]) -> Option<String> {
    if let [Part::Col(_, i)] = parts {
        return match &row[*i] {
            Value::Null => None,
            v => Some(v.to_string()),
        };
    }
    let mut s = String::new();
    for p in parts {
        match p {
            Part::Lit(l) => s.push_str(l),
            Part::Col(_, i) => {
                if !matches!(row[*i], Value::Null) {
                    s.push_str(&row[*i].to_string());
                }
            }
        }
    }
    Some(s)
}

/// Writes rows into the template.
pub struct XmlWriter {
    file: Option<OutputFile>,
    template: std::sync::Arc<Template>,
    compact: bool,
    empty_elements: bool,
    /// The repeating elements from the top, as child-index paths.
    repeats: Vec<Vec<usize>>,
    /// Open elements: their path and the row they were opened with.
    open: Vec<(Vec<usize>, Vec<Value>)>,
    prev: Option<Vec<Value>>,
    buf: String,
    /// A character of a value that XML cannot carry.
    invalid: Option<char>,
}

impl XmlWriter {
    pub fn new(
        file: OutputFile,
        template: Template,
        compact: bool,
        empty_elements: bool,
    ) -> XmlWriter {
        // Paths of the repeating elements, following `chain`.
        let mut repeats = Vec::new();
        let top = template
            .roots
            .iter()
            .position(|r| matches!(r, Node::Elem(e) if e.chain.is_some() || e.each.is_some()));
        if let Some(t) = top {
            let mut path = vec![t];
            let mut node = &template.roots[t];
            while let Node::Elem(e) = node {
                if e.each.is_some() {
                    repeats.push(path.clone());
                }
                match e.chain {
                    Some(c) => {
                        path.push(c);
                        node = &e.children[c];
                    }
                    None => break,
                }
            }
        }
        XmlWriter {
            file: Some(file),
            template: std::sync::Arc::new(template),
            compact,
            empty_elements,
            repeats,
            open: Vec::new(),
            prev: None,
            buf: String::new(),
            invalid: None,
        }
    }

    fn node(&self, path: &[usize]) -> &Node {
        let mut n = &self.template.roots[path[0]];
        for &i in &path[1..] {
            let Node::Elem(e) = n else {
                unreachable!("paths go through elements")
            };
            n = &e.children[i];
        }
        n
    }

    fn indent(&mut self, depth: usize) {
        if !self.compact {
            for _ in 0..depth {
                self.buf.push_str("  ");
            }
        }
    }

    fn newline(&mut self) {
        if !self.compact {
            self.buf.push('\n');
        }
    }

    fn start_tag(&mut self, e: &Elem, row: &[Value]) {
        self.buf.push('<');
        self.buf.push_str(&e.name);
        for (k, p) in &e.attrs {
            if let Some(v) = eval(p, row) {
                self.buf.push(' ');
                self.buf.push_str(k);
                self.buf.push_str("=\"");
                self.invalid = self.invalid.or(escape(&v, true, &mut self.buf));
                self.buf.push('"');
            }
        }
    }

    /// Writes an element that does not repeat inside, whole.
    fn full(&mut self, n: &Node, row: &[Value], depth: usize) {
        match n {
            Node::Text(p) => {
                if let Some(v) = eval(p, row) {
                    self.indent(depth);
                    self.invalid = self.invalid.or(escape(&v, false, &mut self.buf));
                    self.newline();
                }
            }
            Node::Fragment { column, strip } => {
                if let v @ (Value::Text(_)
                | Value::Int(_)
                | Value::Decimal(_)
                | Value::Float(_)
                | Value::Bool(_)) = &row[column.1]
                {
                    let s = v.to_string();
                    let s = s.trim();
                    let s = if *strip { strip_outer(s) } else { s };
                    if !s.is_empty() {
                        self.indent(depth);
                        self.buf.push_str(s);
                        self.newline();
                    }
                }
            }
            Node::Elem(e) => {
                // Text only: one line, or empty / left out when NULL.
                if let [Node::Text(p)] = &e.children[..] {
                    let v = eval(p, row);
                    if v.is_none() && !self.empty_elements {
                        return;
                    }
                    self.indent(depth);
                    self.start_tag(e, row);
                    match v {
                        None => self.buf.push_str("/>"),
                        Some(v) => {
                            self.buf.push('>');
                            self.invalid = self.invalid.or(escape(&v, false, &mut self.buf));
                            self.buf.push_str("</");
                            self.buf.push_str(&e.name);
                            self.buf.push('>');
                        }
                    }
                    self.newline();
                    return;
                }
                self.indent(depth);
                self.start_tag(e, row);
                if e.children.is_empty() {
                    self.buf.push_str("/>");
                    self.newline();
                    return;
                }
                self.buf.push('>');
                self.newline();
                for c in &e.children {
                    self.full(c, row, depth + 1);
                }
                self.end_tag(e, depth);
            }
        }
    }

    fn end_tag(&mut self, e: &Elem, depth: usize) {
        self.indent(depth);
        self.buf.push_str("</");
        self.buf.push_str(&e.name);
        self.buf.push('>');
        self.newline();
    }

    /// Opens the element at `path` and the elements under it down to the
    /// parent of the next repeating element.
    fn open_from(&mut self, mut path: Vec<usize>, row: &[Value]) {
        let template = std::sync::Arc::clone(&self.template);
        loop {
            let node = {
                let mut n = &template.roots[path[0]];
                for &i in &path[1..] {
                    let Node::Elem(e) = n else { unreachable!() };
                    n = &e.children[i];
                }
                n
            };
            let Node::Elem(e) = node else {
                unreachable!("chains hold elements")
            };
            let depth = path.len() - 1;
            let Some(chain) = e.chain else {
                // The last repeating element: written whole.
                self.full(node, row, depth);
                return;
            };
            self.indent(depth);
            self.start_tag(e, row);
            self.buf.push('>');
            self.newline();
            for c in &e.children[..chain] {
                self.full(c, row, depth + 1);
            }
            self.open.push((path.clone(), row.to_vec()));
            path.push(chain);
            if let Node::Elem(next) = &e.children[chain]
                && next.each.is_some()
            {
                return;
            }
        }
    }

    /// Closes the innermost open element: what follows its repeating child,
    /// then its end tag.
    fn close_one(&mut self) {
        let (path, row) = self.open.pop().expect("open");
        let template = std::sync::Arc::clone(&self.template);
        let node = {
            let mut n = &template.roots[path[0]];
            for &i in &path[1..] {
                let Node::Elem(e) = n else { unreachable!() };
                n = &e.children[i];
            }
            n
        };
        let Node::Elem(e) = node else { unreachable!() };
        let depth = path.len() - 1;
        let chain = e.chain.expect("open elements have a chain");
        for c in &e.children[chain + 1..] {
            self.full(c, &row, depth + 1);
        }
        self.end_tag(e, depth);
    }

    /// Writes the elements before (`before`) or after the repeating top
    /// element.
    fn others(&mut self, before: bool, row: &[Value]) {
        let top = self.repeats.first().map(|p| p[0]);
        let template = std::sync::Arc::clone(&self.template);
        for (i, r) in template.roots.iter().enumerate() {
            let keep = match top {
                Some(t) => (before && i < t) || (!before && i > t),
                None => before,
            };
            if keep {
                self.full(r, row, 0);
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.buf.len() >= 64 * 1024 {
            let b = std::mem::take(&mut self.buf);
            self.file.as_mut().expect("open").write_all(b.as_bytes())?;
        }
        Ok(())
    }

    pub fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        std::sync::Arc::get_mut(&mut self.template)
            .expect("not shared before the rows")
            .bind(schema)?;
        self.buf
            .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        self.buf.push('\n');
        Ok(())
    }

    pub fn write(&mut self, row: &Row) -> std::io::Result<()> {
        let values = &row.values;
        let first = self.prev.is_none();
        if !first && self.repeats.first().is_some_and(|p| p.len() == 1) {
            return Err(std::io::Error::other(
                "the top element repeats, but an XML document has only one top element: put the repeating element inside another one (the second row has nowhere to go)",
            ));
        }
        // The first repeating element whose instance changes.
        let level = match &self.prev {
            None => 0,
            Some(prev) => {
                let mut level = self.repeats.len();
                for (k, path) in self.repeats.iter().enumerate() {
                    let Node::Elem(e) = self.node(path) else {
                        unreachable!()
                    };
                    let changed = match e.each.as_ref().expect("repeats") {
                        Each::Row => true,
                        Each::Group(cols) => cols.iter().any(|c| prev[c.1] != values[c.1]),
                    };
                    if changed {
                        level = k;
                        break;
                    }
                }
                level
            }
        };
        if first {
            self.others(true, values);
            if let Some(top) = self.repeats.first().map(|p| p[0]) {
                // From the top element down to the first repeating one.
                if self.repeats[0].len() > 1 {
                    self.open_from(vec![top], values);
                }
            }
        }
        if level < self.repeats.len() {
            let parent = self.repeats[level][..self.repeats[level].len() - 1].to_vec();
            while self
                .open
                .last()
                .is_some_and(|(p, _)| p.len() > parent.len())
            {
                self.close_one();
            }
            // This repeating element and every one under it start anew.
            for k in level..self.repeats.len() {
                let path = self.repeats[k].clone();
                self.open_from(path, values);
            }
        }
        if let Some(c) = self.invalid {
            return Err(std::io::Error::other(format!(
                "a value holds the control character U+{:04X}, which XML cannot carry; remove it \
                 first, for example with a calc step and regex_replace",
                u32::from(c)
            )));
        }
        self.prev = Some(values.clone());
        self.flush()
    }

    pub fn finish(&mut self) -> std::io::Result<()> {
        match &self.prev {
            None => {
                // No rows: the elements around the repeating ones, empty.
                let nulls = vec![Value::Null; self.width()];
                self.others(true, &nulls);
                if let Some(top) = self.repeats.first().cloned()
                    && top.len() > 1
                {
                    self.open_from(vec![top[0]], &nulls);
                }
                while !self.open.is_empty() {
                    self.close_one();
                }
                self.others(false, &nulls);
            }
            Some(last) => {
                let last = last.clone();
                while !self.open.is_empty() {
                    self.close_one();
                }
                self.others(false, &last);
            }
        }
        let b = std::mem::take(&mut self.buf);
        let f = self.file.as_mut().expect("open");
        f.write_all(b.as_bytes())?;
        f.flush()
    }

    fn width(&self) -> usize {
        fn max(n: &Node) -> usize {
            let p = |p: &[Part]| {
                p.iter()
                    .map(|x| match x {
                        Part::Col(_, i) => i + 1,
                        Part::Lit(_) => 0,
                    })
                    .max()
                    .unwrap_or(0)
            };
            match n {
                Node::Text(t) => p(t),
                Node::Fragment { column, .. } => column.1 + 1,
                Node::Elem(e) => {
                    let mut m = e.attrs.iter().map(|(_, a)| p(a)).max().unwrap_or(0);
                    if let Some(Each::Group(cols)) = &e.each {
                        m = m.max(cols.iter().map(|c| c.1 + 1).max().unwrap_or(0));
                    }
                    e.children.iter().map(max).max().unwrap_or(0).max(m)
                }
            }
        }
        self.template.roots.iter().map(max).max().unwrap_or(0)
    }

    pub fn into_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}

/// `<a x="1"><b/>text</a>` without its outer element: `<b/>text`.
fn strip_outer(s: &str) -> &str {
    if !s.starts_with('<') || s.starts_with("<?") {
        return s;
    }
    let Some(open_end) = s.find('>') else {
        return s;
    };
    if s[..open_end].ends_with('/') {
        return "";
    }
    match s.rfind("</") {
        Some(close) if close > open_end => s[open_end + 1..close].trim(),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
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
        let e =
            Template::parse("<a><b hoppin:each=\"row\"/><c hoppin:each=\"row\"/></a>").unwrap_err();
        assert!(e.contains("one path"), "{e}");
        let e = Template::parse("<a>{x</a>").unwrap_err();
        assert!(e.contains("closing"), "{e}");
        let mut t = Template::parse("<a>{nmae}</a>").unwrap();
        let e = t
            .bind(&Schema::new(vec![Field::new("name", DataType::String)]))
            .unwrap_err();
        assert!(e.contains("did you mean `name`"), "{e}");
    }
}
