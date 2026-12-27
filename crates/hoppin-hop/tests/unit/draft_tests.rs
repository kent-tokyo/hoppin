use super::*;

#[test]
fn marks_only_unconverted_steps() {
    let text = format!(
        "[[steps]]\nname = \"a\"\ntype = \"pass\"\n\n[[steps]]\nname = \"b\"\ntype = \"pass\"\n{}\n",
        todo("why\nnot")[0]
    );
    let marked = mark(&text);
    assert!(marked.contains("name = \"a\"\ntype = \"pass\""), "{marked}");
    assert!(marked.contains("name = \"b\"\ntype = \"todo\""), "{marked}");
    assert!(marked.contains("UNCONVERTED: why not"), "{marked}");
}
