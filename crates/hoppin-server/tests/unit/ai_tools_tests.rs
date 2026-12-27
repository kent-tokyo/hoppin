use super::*;

#[test]
fn changes_that_reach_outside_ask_for_care() {
    for line in [
        "type = 'shell'",
        "type = \"delete-files\"",
        "program = \"x.exe\"",
    ] {
        assert!(needs_care("a = 1", line), "{line}");
    }
    assert!(!needs_care("a = 1", "type = \"sort\""));
}

#[test]
fn sections_stop_at_the_next_heading_of_the_same_level() {
    let doc = "# A\n## B\nb\n```\n# not a heading\n```\n### C\nc\n## D\nd\n";
    assert_eq!(section_of(doc, None).unwrap(), "A\nB\nC\nD\n");
    assert_eq!(
        section_of(doc, Some("b")).unwrap(),
        "## B\nb\n```\n# not a heading\n```\n### C\nc\n"
    );
    assert!(section_of(doc, Some("Z")).is_none());
}
