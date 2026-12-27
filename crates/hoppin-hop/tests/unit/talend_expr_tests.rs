use super::*;

fn run(src: &str) -> Result<String, String> {
    let column = |row: &str, name: &str| (row == "row1").then(|| format!("`{name}`"));
    let is_text = |_: &str, name: &str| name == "name";
    convert(
        src,
        &Refs {
            column: &column,
            is_text: &is_text,
        },
    )
}

#[test]
fn converts_the_safe_subset() {
    assert_eq!(run("row1.qty * 2 + 1").unwrap(), "`qty` * 2 + 1");
    assert_eq!(run("row1.name.toUpperCase()").unwrap(), "upper(`name`)");
    assert_eq!(
        run("row1.name+\"_x\"").unwrap(),
        "coalesce(to_text(`name`), 'null') || coalesce(to_text('_x'), 'null')"
    );
}

#[test]
fn converts_conditions() {
    assert_eq!(
        run("row1.name.equals(\"UK\") && !Relational.ISNULL(row1.qty) ? 1 : 2").unwrap(),
        "case when `name` = 'UK' and not (`qty` is null) then 1 else 2 end"
    );
}

#[test]
fn refuses_what_it_cannot_match() {
    for src in [
        "row1.qty / 2",
        "TalendDate.getCurrentDate()",
        "row2.name",
        "row1.name == \"a\"",
        "Var.total",
    ] {
        assert!(run(src).is_err(), "{src}");
    }
}

#[test]
fn settings_join_text_and_context() {
    assert_eq!(
        setting("\"a/\"+context.dir+\".csv\"").unwrap(),
        "a/${dir}.csv"
    );
    assert!(setting("(String)globalMap.get(\"x\")").is_err());
}
