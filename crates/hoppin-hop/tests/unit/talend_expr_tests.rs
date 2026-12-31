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

#[test]
fn comparisons_methods_and_calls() {
    for (src, part) in [
        ("row1.qty != null", "is not null"),
        ("row1.qty == null", "is null"),
        ("row1.qty != 2", "is null"),
        ("row1.qty <= 2 || row1.qty >= 3", " or "),
        ("row1.qty < 2", "<"),
        ("row1.qty > 2", ">"),
        ("row1.name.equalsIgnoreCase(\"a\")", "lower("),
        ("row1.name.toLowerCase()", "lower("),
        ("row1.name.trim()", "trim("),
        ("(row1.qty + 1) * 2", "("),
        ("-row1.qty", "0 - ("),
        ("context.day", "${day}"),
        ("StringHandling.DOWNCASE(row1.name)", "lower("),
        ("StringHandling.TRIM(row1.name)", "trim("),
        ("TalendDate.getPartOfDate(\"YEAR\", row1.d)", "year("),
        ("TalendDate.getPartOfDate(\"DAY_OF_MONTH\", row1.d)", "day("),
        ("\"a\\tb\\\"c\"", "a"),
    ] {
        let got = run(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert!(got.contains(part), "{src}: {got}");
    }
    for src in [
        "\"\\q\"",
        "\"${x}\"",
        "row1.qty ? 1",
        "-row1.name",
        "row1.name - 1",
        "row1.name * 2",
        "row1.name.",
        "row1.name.split(\",\")",
        "row1.name.equals(\"a\"",
        "row1.qty.trim()",
        "row1.qty.toUpperCase()",
        "(row1.qty",
        "new Object()",
        "row1.",
        "context.",
        "@",
        "TalendDate.getPartOfDate(\"ERA\", row1.d)",
        "TalendDate.getPartOfDate(row1.d)",
        "StringHandling.LEFT(row1.name, 1)",
        "row1.qty / 2",
        "row1.qty 2",
        "row1.name != \"a\"",
    ] {
        assert!(run(src).is_err(), "{src}: {:?}", run(src));
    }
    assert_eq!(
        setting("\"in/\" + context.name + 2").unwrap(),
        "in/${name}2"
    );
    for src in ["context", "\"${a}\"", "row1.a", "\"a\" \"b\""] {
        assert!(setting(src).is_err(), "{src}");
    }
}
