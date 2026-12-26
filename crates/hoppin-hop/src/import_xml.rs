//! Import of Hop's XML Output (Advanced) as an `xml-output` step whose
//! template is built from the transform's element tree.

use hoppin_engine::definition::{StepDef, StepKind};

use crate::import::{column, file_name, named};
use crate::model::Step;
use crate::xml::Element;

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).map(str::trim).filter(|t| !t.is_empty())
}

fn flag(e: &Element, name: &str) -> bool {
    matches!(txt(e, name), Some("Y" | "y" | "true"))
}

fn esc(s: &str, attr: bool) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            c => out.push(c),
        }
    }
    out
}

/// Builds the template; `formats` collects (column, mask) pairs met.
struct Builder<'a> {
    formats: Vec<(String, String)>,
    notes: &'a mut Vec<String>,
    step: &'a str,
}

impl Builder<'_> {
    /// `{column}`, or the formatted copy of it.
    fn value(&mut self, node: &Element) -> Option<String> {
        let Some(field) = txt(node, "mapped_field") else {
            // A constant.
            return txt(node, "default_value").map(|v| esc(v, true));
        };
        if txt(node, "default_value").is_some() {
            self.notes.push(format!(
                "{}: the default of {field} for NULL values is not applied",
                self.step
            ));
        }
        let name = match txt(node, "format") {
            Some(mask) => {
                if !self.formats.iter().any(|(f, m)| f == field && m == mask) {
                    self.formats.push((field.to_string(), mask.to_string()));
                }
                format!("{field} ({mask})")
            }
            None => field.to_string(),
        };
        Some(format!(
            "{{{}}}",
            esc(&name, false).replace("{{", "{").replace("}}", "}")
        ))
    }

    fn element(&mut self, node: &Element, depth: usize, out: &mut String) -> Result<(), String> {
        let name = txt(node, "name").ok_or("an element without a name")?;
        let pad = "  ".repeat(depth);
        out.push_str(&pad);
        out.push('<');
        out.push_str(name);
        let group = flag(node, "group_by");
        if flag(node, "loop") {
            out.push_str(" hoppin:each=\"row\"");
        } else if group {
            let f = txt(node, "mapped_field")
                .ok_or(format!("<{name}> groups rows but names no field"))?;
            out.push_str(&format!(" hoppin:each=\"{}\"", esc(f, true)));
        }
        let children: Vec<&Element> = node
            .child("children")
            .map(|c| c.children_named("node").collect())
            .unwrap_or_default();
        let mut inner: Vec<&Element> = Vec::new();
        for c in &children {
            match txt(c, "kind").unwrap_or("Element") {
                "Attribute" => {
                    let an = txt(c, "name").ok_or("an attribute without a name")?;
                    match self.value(c) {
                        Some(v) => out.push_str(&format!(" {an}=\"{v}\"")),
                        None => self.notes.push(format!(
                            "{}: attribute {an} of <{name}> has no field; left out",
                            self.step
                        )),
                    }
                }
                _ => inner.push(c),
            }
        }
        // The text of the element: its field, unless it is a group key.
        let text = if group { None } else { self.value(node) };
        if inner.is_empty() {
            match text {
                Some(t) => out.push_str(&format!(">{t}</{name}>\n")),
                None => out.push_str("/>\n"),
            }
            return Ok(());
        }
        out.push_str(">\n");
        if let Some(t) = text {
            out.push_str(&format!("{pad}  {t}\n"));
        }
        for c in inner {
            match txt(c, "kind").unwrap_or("Element") {
                "Element" => self.element(c, depth + 1, out)?,
                "DocumentFragment" => {
                    let f = txt(c, "mapped_field").ok_or("a document fragment without a field")?;
                    let strip = if flag(c, "strip_outer_fragment_element") {
                        " strip=\"true\""
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        "{pad}  <hoppin:xml column=\"{}\"{strip}/>\n",
                        esc(f, true)
                    ));
                }
                other => return Err(format!("tree nodes of kind {other} are not supported yet")),
            }
        }
        out.push_str(&format!("{pad}</{name}>\n"));
        Ok(())
    }
}

/// The calc expression that writes `field` with a Hop format mask, if
/// Hoppin can.
fn formatted(field: &str, mask: &str) -> Option<String> {
    let c = column(field);
    if let Some((int, frac)) = mask.split_once('.')
        && int.chars().all(|ch| "#0".contains(ch))
        && !frac.is_empty()
        && frac.chars().all(|ch| ch == '0')
    {
        return Some(format!("to_text(round_half_even({c}, {}))", frac.len()));
    }
    if mask.chars().all(|ch| ch == '0' || ch == '#') {
        return Some(format!("to_text(round_half_even({c}, 0))"));
    }
    if mask.chars().any(|ch| "yMdHms".contains(ch))
        && mask
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || " -/:.T".contains(ch))
    {
        return Some(format!("format_date({c}, '{}')", mask.replace('\'', "''")));
    }
    None
}

/// Hop's XML Output (Advanced).
pub(crate) fn advanced(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if let Some(f) = txt(e, "output_xml_field") {
        return Err(format!(
            "writes the XML into a field ({f}) instead of a file; not supported yet"
        ));
    }
    let file_el = e.child("file");
    for (k, what) in [
        ("split", "splitting into several files"),
        ("zipped", "zipped output"),
        ("add_date", "a date in the file name"),
        ("add_time", "a time in the file name"),
        ("SpecifyFormat", "a date and time format in the file name"),
    ] {
        if file_el.is_some_and(|f| flag(f, k)) {
            return Err(format!("{what} is not supported yet"));
        }
    }
    let file = file_name(e).ok_or("no file name")?;
    if let Some(enc) = txt(e, "encoding")
        && !enc.eq_ignore_ascii_case("UTF-8")
    {
        return Err(format!("encoding {enc}: Hoppin writes XML in UTF-8 only"));
    }
    let tree = e.child("tree").ok_or("no element tree")?;
    let mut template = String::new();
    let mut b = Builder {
        formats: Vec::new(),
        notes,
        step: &s.name,
    };
    b.element(tree, 0, &mut template)?;
    let formats = std::mem::take(&mut b.formats);
    for (k, what) in [
        ("generate_xsd", "no XSD schema file is written"),
        (
            "create_attr_if_null",
            "attributes with NULL values are left out",
        ),
        ("trim_values", "values are not trimmed"),
    ] {
        if flag(e, k) {
            notes.push(format!("{}: {what}", s.name));
        }
    }
    if txt(e, "doctype_root").is_some() || txt(e, "xsl_stylesheet_href").is_some() {
        notes.push(format!(
            "{}: no DOCTYPE or stylesheet instruction is written",
            s.name
        ));
    }
    if file_el.is_some_and(|f| flag(f, "do_not_create_empty_file")) {
        notes.push(format!(
            "{}: the file is written even when no rows arrive (with only its outer elements)",
            s.name
        ));
    }
    let mut out = Vec::new();
    let mut calc = Vec::new();
    for (field, mask) in &formats {
        match formatted(field, mask) {
            Some(expr) => calc.push((format!("{field} ({mask})"), expr)),
            None => {
                notes.push(format!(
                    "{}: format {mask} of {field} is not applied",
                    s.name
                ));
                calc.push((format!("{field} ({mask})"), column(field)));
            }
        }
    }
    if !calc.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "formats"),
            kind: StepKind::Calc { columns: calc },
            note: None,
        });
    }
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::XmlOutput {
            file,
            template,
            compact: flag(e, "compact_file"),
            empty_elements: txt(e, "create_empty_element").is_none_or(|v| v == "Y"),
        },
        note: None,
    });
    Ok(out)
}

/// Hop's plain XML Output: one element per row inside one root element.
pub(crate) fn plain(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let file_el = e.child("file");
    for (k, what) in [
        ("zipped", "zipped output"),
        ("add_date", "a date in the file name"),
        ("add_time", "a time in the file name"),
        ("SpecifyFormat", "a date and time format in the file name"),
    ] {
        if file_el.is_some_and(|f| flag(f, k)) {
            return Err(format!("{what} is not supported yet"));
        }
    }
    if file_el
        .and_then(|f| txt(f, "splitevery"))
        .is_some_and(|n| n != "0")
    {
        return Err("splitting into several files is not supported yet".into());
    }
    // "Include transform number": a single copy is number 0.
    let split = file_el.is_some_and(|f| flag(f, "split"));
    if split && txt(e, "copies").is_some_and(|n| n != "1") {
        return Err("one file per transform copy is not supported yet".into());
    }
    let mut file = file_name(e).ok_or("no file name")?;
    if split {
        file = match file.rsplit_once('.') {
            Some((stem, ext)) if !ext.contains(['/', '}']) => format!("{stem}_0.{ext}"),
            _ => format!("{file}_0"),
        };
    }
    if let Some(enc) = txt(e, "encoding")
        && !enc.eq_ignore_ascii_case("UTF-8")
    {
        return Err(format!("encoding {enc}: Hoppin writes XML in UTF-8 only"));
    }
    let fields: Vec<&Element> = e
        .child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default();
    if fields.is_empty() {
        return Err("no fields are listed; list the fields to write".into());
    }
    let mut attributes = String::new();
    let mut elements = String::new();
    let mut calc = Vec::new();
    for f in fields {
        let field = txt(f, "name").ok_or("a field without a name")?;
        let tag = txt(f, "element").unwrap_or(field);
        if !tag
            .chars()
            .all(|c| c.is_alphanumeric() || "_-.".contains(c))
            || !tag.starts_with(|c: char| c.is_alphabetic() || c == '_')
        {
            return Err(format!("`{tag}` is not an XML element name"));
        }
        let mut name = field.to_string();
        let mask = txt(f, "format");
        // As Text File Output writes the value.
        let expr = match (mask, txt(f, "type")) {
            (Some(mask), _) => match crate::import::text_output_format(f, field) {
                Ok(expr) => expr,
                Err(_) => {
                    notes.push(format!(
                        "{}: format {mask} of {field} is not applied",
                        s.name
                    ));
                    None
                }
            },
            (None, Some("Boolean")) => {
                let c = column(field);
                Some(format!("if({c} is null, null, if({c}, 'Y', 'N'))"))
            }
            (None, Some("Number" | "Date" | "Timestamp")) => {
                notes.push(format!(
                    "{}: {field} has no format mask, so its text can differ from Hop's",
                    s.name
                ));
                None
            }
            _ => None,
        };
        if let Some(expr) = expr {
            name = match mask {
                Some(mask) => format!("{field} ({mask})"),
                None => format!("{field} (Y/N)"),
            };
            calc.push((name.clone(), expr));
        }
        let value = format!(
            "{{{}}}",
            esc(&name, true).replace("{{", "{").replace("}}", "}")
        );
        match txt(f, "content_type") {
            Some("Attribute") => attributes.push_str(&format!(" {tag}=\"{value}\"")),
            _ => elements.push_str(&format!("    <{tag}>{value}</{tag}>\n")),
        }
    }
    let root = txt(e, "xml_main_element").unwrap_or("Rows");
    let row = txt(e, "xml_repeat_element").unwrap_or("Row");
    let space = txt(e, "name_space")
        .map(|n| format!(" xmlns=\"{}\"", esc(n, true)))
        .unwrap_or_default();
    let body = if elements.is_empty() {
        "/>\n".to_string()
    } else {
        format!(">\n{elements}  </{row}>\n")
    };
    let template =
        format!("<{root}{space}>\n  <{row} hoppin:each=\"row\"{attributes}{body}</{root}>\n");
    let mut out = Vec::new();
    if !calc.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "formats"),
            kind: StepKind::Calc { columns: calc },
            note: None,
        });
    }
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::XmlOutput {
            file,
            template,
            compact: false,
            empty_elements: !file_el.is_some_and(|f| flag(f, "omit_null_values")),
        },
        note: None,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_becomes_template() {
        let xml = r#"<transform><name>x</name><type>AdvancedXMLOutput</type>
<encoding>UTF-8</encoding><compact_file>N</compact_file><create_empty_element>Y</create_empty_element>
<file><name>out/o</name><extension>xml</extension><split>N</split><zipped>N</zipped></file>
<tree><name>regions</name><kind>Element</kind><children>
  <node><name>region</name><kind>Element</kind><group_by>Y</group_by><mapped_field>region</mapped_field><children>
    <node><name>code</name><kind>Attribute</kind><mapped_field>region</mapped_field></node>
    <node><name>line</name><kind>Element</kind><loop>Y</loop><children>
      <node><name>price</name><kind>Element</kind><mapped_field>price</mapped_field><format>0.00</format></node>
      <node><name>x</name><kind>DocumentFragment</kind><mapped_field>extra</mapped_field><strip_outer_fragment_element>Y</strip_outer_fragment_element></node>
    </children></node>
  </children></node>
</children></tree></transform>"#;
        let el = crate::xml::parse(xml.as_bytes()).unwrap();
        let s = Step {
            name: "x".into(),
            type_id: "AdvancedXMLOutput".into(),
            connection: None,
            runs: Vec::new(),
            variables: Default::default(),
            sets_variables: Default::default(),
            element: el,
        };
        let mut notes = Vec::new();
        let steps = advanced(&s, &mut notes).unwrap();
        let StepKind::Calc { columns } = &steps[0].kind else {
            panic!()
        };
        assert_eq!(
            columns[0],
            (
                "price (0.00)".to_string(),
                "to_text(round_half_even(price, 2))".to_string()
            )
        );
        let StepKind::XmlOutput { file, template, .. } = &steps[1].kind else {
            panic!()
        };
        assert_eq!(file, "out/o.xml");
        assert_eq!(
            template,
            r#"<regions>
  <region hoppin:each="region" code="{region}">
    <line hoppin:each="row">
      <price>{price (0.00)}</price>
      <hoppin:xml column="extra" strip="true"/>
    </line>
  </region>
</regions>
"#
        );
        hoppin_engine::xml_out::Template::parse(template).unwrap();
    }

    #[test]
    fn plain_output_writes_one_element_per_row() {
        let xml = r#"<transform><name>x</name><type>XMLOutput</type><copies>1</copies>
<fields><field><name>f1</name><element>one</element><content_type>Element</content_type></field>
<field><name>id</name><content_type>Attribute</content_type></field></fields>
<file><name>out/o</name><extension>xml</extension><split>N</split><omit_null_values>Y</omit_null_values></file>
<xml_main_element>Rows</xml_main_element><xml_repeat_element>Row</xml_repeat_element></transform>"#;
        let s = Step {
            name: "x".into(),
            type_id: "XMLOutput".into(),
            connection: None,
            runs: Vec::new(),
            variables: Default::default(),
            sets_variables: Default::default(),
            element: crate::xml::parse(xml.as_bytes()).unwrap(),
        };
        let steps = plain(&s, &mut Vec::new()).unwrap();
        let StepKind::XmlOutput {
            template,
            empty_elements,
            ..
        } = &steps[0].kind
        else {
            panic!()
        };
        assert!(!empty_elements);
        assert_eq!(
            template,
            "<Rows>\n  <Row hoppin:each=\"row\" id=\"{id}\">\n    <one>{f1}</one>\n  </Row>\n</Rows>\n"
        );
        hoppin_engine::xml_out::Template::parse(template).unwrap();
    }
}
