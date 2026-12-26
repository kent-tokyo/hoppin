//! A small XML tree for Hop files (they are a few hundred kilobytes at most).

use quick_xml::Reader;
use quick_xml::events::Event;

/// One element: its name, its own text and its child elements.
/// Attributes are not kept (Hop files do not use them).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Element {
    pub name: String,
    pub text: String,
    pub children: Vec<Element>,
    /// Attributes, in order (`<OutputField kafkaName="key">`).
    pub attrs: Vec<(String, String)>,
}

impl Element {
    /// The first child with this name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Every child with this name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The trimmed text of the first child with this name, if it is not empty.
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|c| c.text.trim())
            .filter(|t| !t.is_empty())
    }

    /// The text of the child `name` as written, spaces kept (`<x> </x>`).
    pub fn raw_text_of(&self, name: &str) -> Option<&str> {
        self.child(name)
            .filter(|c| c.children.is_empty())
            .map(|c| c.text.as_str())
            .filter(|t| !t.is_empty())
    }

    /// The value of attribute `name`.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Calls `f` with the text of this element and of every descendant.
    pub fn each_text(&self, f: &mut impl FnMut(&str)) {
        if !self.text.is_empty() {
            f(&self.text);
        }
        for c in &self.children {
            c.each_text(f);
        }
    }
}

/// Deeper files are refused: walking the tree recurses.
const MAX_DEPTH: usize = 200;

fn attrs(e: &quick_xml::events::BytesStart) -> Vec<(String, String)> {
    e.attributes()
        .flatten()
        .map(|a| {
            (
                a.key.local_name().into_inner().to_string(),
                quick_xml::escape::unescape(&a.value)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| a.value.to_string()),
            )
        })
        .collect()
}

/// Parses a document and returns its root element.
pub fn parse(bytes: &[u8]) -> Result<Element, String> {
    parse_with_comments(bytes).map(|(root, _)| root)
}

/// Comments retain source order, their parent path, and their position among
/// child elements and parent text. This is not a lossless XML representation.
pub fn parse_with_comments(
    bytes: &[u8],
) -> Result<(Element, Vec<hoppin_engine::definition::SourceComment>), String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut reader = Reader::from_reader(bytes);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut comments = Vec::new();
    let mut buf = Vec::new();
    loop {
        let pos = reader.buffer_position();
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| format!("not valid XML near byte {pos}: {e}"))?;
        if stack.len() >= MAX_DEPTH {
            return Err(format!("elements nested more than {MAX_DEPTH} deep"));
        }
        match event {
            Event::Start(e) => stack.push(Element {
                name: e.local_name().into_inner().to_string(),
                attrs: attrs(&e),
                ..Element::default()
            }),
            Event::Empty(e) => {
                let el = Element {
                    name: e.local_name().into_inner().to_string(),
                    attrs: attrs(&e),
                    ..Element::default()
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("unbalanced closing tag")?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(el) = stack.last_mut() {
                    el.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(el) = stack.last_mut() {
                    el.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(el) = stack.last_mut() {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        el.text.push(c);
                    } else {
                        match r.xml10_content().as_ref() {
                            "amp" => el.text.push('&'),
                            "lt" => el.text.push('<'),
                            "gt" => el.text.push('>'),
                            "quot" => el.text.push('"'),
                            "apos" => el.text.push('\''),
                            other => {
                                el.text.push('&');
                                el.text.push_str(other);
                                el.text.push(';');
                            }
                        }
                    }
                }
            }
            Event::Comment(comment) => {
                let mut parent = String::new();
                for (index, element) in stack.iter().enumerate() {
                    let number = if index == 0 {
                        1
                    } else {
                        stack[index - 1].children.len() + 1
                    };
                    parent.push_str(&format!("/{}[{number}]", element.name));
                }
                if parent.is_empty() {
                    parent.push('/');
                }
                comments.push(hoppin_engine::definition::SourceComment {
                    parent,
                    before_child: stack.last().map_or(usize::from(root.is_some()), |element| {
                        element.children.len()
                    }),
                    text_offset: stack.last().map_or(0, |element| element.text.len()),
                    text: comment.as_ref().to_string(),
                    generated_header: false,
                });
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !stack.is_empty() {
        return Err(format!(
            "the file ends inside <{}>",
            stack[stack.len() - 1].name
        ));
    }
    root.map(|root| (root, comments))
        .ok_or_else(|| "the file has no XML element".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_text_and_entities() {
        let doc = parse("\u{feff}<?xml version=\"1.0\"?><!-- c --><a><b>x &amp; y &#x3042;</b><c/><b><![CDATA[<z>]]></b></a>".as_bytes()).unwrap();
        assert_eq!(doc.name, "a");
        let bs: Vec<_> = doc.children_named("b").map(|b| b.text.as_str()).collect();
        assert_eq!(bs, ["x & y あ", "<z>"]);
        assert_eq!(doc.text_of("c"), None);
    }

    #[test]
    fn preserves_comments_and_their_source_positions() {
        let source = "<!-- 前\r\n後 --><pipeline>abc<!-- inside --><transform><![CDATA[<!-- text, not a comment -->]]><!-- 子 --></transform><!-- end --></pipeline><!-- after -->";
        let (_, comments) = parse_with_comments(source.as_bytes()).unwrap();
        assert_eq!(comments.len(), 5);
        assert_eq!(comments[0].text, " 前\r\n後 ");
        assert_eq!(
            (&comments[0].parent[..], comments[0].before_child),
            ("/", 0)
        );
        assert_eq!(
            (
                &comments[1].parent[..],
                comments[1].before_child,
                comments[1].text_offset
            ),
            ("/pipeline[1]", 0, 3)
        );
        assert_eq!(
            (&comments[2].parent[..], comments[2].before_child),
            ("/pipeline[1]/transform[1]", 0)
        );
        assert_eq!(
            (&comments[3].parent[..], comments[3].before_child),
            ("/pipeline[1]", 1)
        );
        assert_eq!(
            (&comments[4].parent[..], comments[4].before_child),
            ("/", 1)
        );
    }

    #[test]
    fn broken_documents() {
        assert!(parse(b"<a><b></a>").is_err());
        assert!(parse(b"<a>").is_err());
        assert!(parse(b"").is_err());
    }

    #[test]
    fn elements_too_deep_to_walk_are_refused() {
        let deep = |n| format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
        assert!(parse(deep(100_000).as_bytes()).is_err());
        assert!(parse(deep(150).as_bytes()).is_ok());
    }
}
