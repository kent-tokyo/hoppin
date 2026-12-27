use super::*;

const OLD: &str = "# Imported from a.hpl. Not carried over:\n#   x\nname = \"a\"\n\n\
        [[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\n\
        [[steps]]\nname = \"js\"\ntype = \"calc\"\ncolumns = { x = \"a + 1 * 2\" }\n";

#[test]
fn brackets_that_were_lost_are_named_and_layout_is_ignored() {
    let same = format!("{OLD}\n[layout]\nin = [1, 2]\n");
    let c = changes(OLD, &same).unwrap();
    assert_eq!(c.diff, "");
    let new = OLD.replace("a + 1 * 2", "(a + 1) * 2");
    let c = changes(OLD, &new).unwrap();
    assert_eq!(c.lost_brackets.len(), 1, "{}", c.diff);
    assert!(c.diff.contains("a + 1 * 2"), "{}", c.diff);
    let other = OLD.replace("a + 1 * 2", "a + 3");
    assert!(changes(OLD, &other).unwrap().lost_brackets.is_empty());
}
