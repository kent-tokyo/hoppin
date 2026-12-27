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
