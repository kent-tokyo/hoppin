//! Every row-step setting that is wrong is refused with a message that says why.

use hoppin_engine::definition::parse;

fn refused(ty: &str, body: &str, want: &str) {
    let src = format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n");
    match parse(&src) {
        Ok(_) => panic!("{ty} {body}: accepted, wanted `{want}`"),
        Err(e) => assert!(e.contains(want), "{ty} {body}: `{e}` lacks `{want}`"),
    }
}

fn accepted(ty: &str, body: &str) {
    let src = format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n");
    if let Err(e) = parse(&src) {
        panic!("{ty} {body}: {e}");
    }
}

#[test]
fn hop_row_status() {
    let t = "hop-row-status";
    let case = "cases = [{ condition = \"a > 1\", status = \"skip\" }]";
    accepted(t, &format!("otherwise = \"continue\"\n{case}"));
    refused(
        t,
        &format!("otherwise = \"no\"\n{case}"),
        "otherwise must be",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = 1",
        "cases must be an array",
    );
    refused(t, "otherwise = \"skip\"\ncases = []", "1 to 64");
    refused(
        t,
        "otherwise = \"skip\"\ncases = [1]",
        "each case must be a table",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = [{ x = 1 }]",
        "unknown case field",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = [{ status = \"skip\" }]",
        "needs condition",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = [{ condition = \"a\" }]",
        "needs status",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = [{ condition = \"a\", status = \"x\" }]",
        "invalid case status",
    );
    refused(
        t,
        "otherwise = \"skip\"\ncases = [{ condition = \"a +\", status = \"skip\" }]",
        "condition",
    );
    refused(
        t,
        &format!("otherwise = \"skip\"\n{case}\nstring-fields = [\"a\", \"a\"]"),
        "distinct",
    );
}

#[test]
fn year_guard() {
    let t = "hop-year-guard";
    accepted(t, "field = \"d\"\nyear = \"2026\"");
    accepted(t, "field = \"d\"\nyear = \"${Y}\"");
    refused(t, "field = \"\"\nyear = \"2026\"", "must not be empty");
    refused(t, "field = \"d\"\nyear = \"abc\"", "");
    refused(
        t,
        "field = \"d\"\nyear = \"2026\"\nfooter-values = [\"a\", \"a\"]",
        "distinct",
    );
}

#[test]
fn group_and_unique() {
    refused("group-by", "", "needs `group`");
    refused(
        "group-by",
        "aggregates = { x = \"nope(a)\" }",
        "aggregates.x",
    );
    refused("group-by", "group = 1", "group");
    accepted("group-by-all", "group = [\"a\"]\nline-number = \"n\"");
    accepted("unique", "");
    refused("unique", "columns = 1", "columns");
    accepted("unique-consecutive", "count = \"n\"");
    refused("unique-consecutive", "columns = 1", "columns");
    refused("unique-consecutive", "ignore-case = 1", "ignore-case");
}

#[test]
fn join_and_lookup() {
    let j = "left = \"a\"\nright = \"b\"";
    refused(
        "join",
        "left = \"a\"\nright = \"a\"\nkeys = [\"k\"]",
        "both `a`",
    );
    refused("join", &format!("{j}\nkeys = []"), "`keys` is empty");
    refused(
        "join",
        &format!("{j}\nhow = \"cross\"\nkeys = [\"k\"]"),
        "takes no `keys`",
    );
    accepted("join", &format!("{j}\nhow = \"cross\""));
    refused(
        "join",
        &format!("{j}\nkeys = [\"k\"]\nright-keys = [\"a\", \"b\"]"),
        "right-keys",
    );
    refused("join", &format!("{j}\nkeys = [\"k\"]\nhow = \"zz\""), "how");
    accepted("join", &format!("{j}\nkeys = [\"k\"]\nhow = \"${{H}}\""));

    let l = "from = \"m\"\nkeys = [\"k\"]\nvalues = [\"v\"]";
    accepted("lookup", &format!("{l}\nkeep = \"first\""));
    refused("lookup", &format!("{l}\nkeep = \"mid\""), "keep = \"mid\"");
    refused(
        "lookup",
        "from = \"m\"\nkeys = []\nvalues = [\"v\"]",
        "needs `keys`",
    );
    refused("lookup", &format!("{l}\ndefaults = 1"), "defaults");
    let d = "url = \"u\"\nkeys = [\"k\"]\nvalues = [\"v\"]";
    refused("db-lookup", d, "either `table`");
    refused(
        "db-lookup",
        &format!("{d}\ntable = \"t\"\nquery = \"q\""),
        "either `table`",
    );
    accepted("db-lookup", &format!("{d}\ntable = \"t\""));
}

#[test]
fn routing_and_counting() {
    refused("switch", "column = \"c\"\ncases = {}", "`cases` is empty");
    refused(
        "switch",
        "column = \"c\"\ncases = { a = \"b\" }\ncontains = 1",
        "true or false",
    );
    refused("append", "head = \"a\"\ntail = \"a\"", "both `a`");
    accepted("detect-last-row", "column = \"l\"");
    refused("clone-rows", "", "integer count");
    refused("clone-rows", "count = 1\ncount-column = \"c\"", "not both");
    accepted("clone-rows", "count-column = \"c\"");
    refused("sequence", "column = \"n\"\nstart = \"a\"", "whole number");
    refused("sequence", "column = \"n\"\nincrement = 0", "cannot be 0");
    refused("sequence", "column = \"n\"\nreset = 1", "reset");
    refused("window", "columns = { x = \"zz()\" }", "columns.x");
    refused("window", "columns = { x = \"lag(a)\" }\ngroup = 1", "group");
}

#[test]
fn repeat() {
    refused("repeat", "", "list of");
    refused("repeat", "columns = [1]", "columns[0] must be");
    refused(
        "repeat",
        "columns = [{ to = 1, from = \"a\" }]",
        "must be text",
    );
    refused("repeat", "columns = [{ zz = \"a\" }]", "unknown key");
    refused("repeat", "columns = [{ to = \"a\" }]", "needs `from`");
    refused(
        "repeat",
        "columns = [{ from = \"a\", hop-value = \"x\" }]",
        "needs both",
    );
    accepted(
        "repeat",
        "columns = [{ from = \"a\", hop-indicator = \"i\", hop-value = \"x\" }]",
    );
    refused("repeat", "columns = []", "`columns` is empty");
    refused("repeat", "columns = [{ from = \"a\" }]\ngroup = 1", "group");
}

#[test]
fn pivot_and_unpivot() {
    refused("pivot", "key = \"k\"", "needs `columns`");
    refused("unpivot", "key = \"k\"", "needs `columns`");
    refused("pivot", "key = \"k\"\ncolumns = []", "`columns` is empty");
    refused("pivot", "key = \"k\"\ncolumns = [\"a\"]", "value column");
    refused("pivot", "key = \"k\"\ncolumns = [{ zz = 1 }]", "an entry");
    refused(
        "pivot",
        "key = \"k\"\ncolumns = [{ value = \"v\" }]",
        "needs `key`",
    );
    refused(
        "unpivot",
        "key = \"k\"\ncolumns = [{ key = \"x\", value = \"v\" }]",
        "needs `column`",
    );
    refused(
        "pivot",
        "key = \"k\"\nvalue = \"v\"\ncolumns = [[1]]",
        "columns[1]",
    );
    refused(
        "pivot",
        "key = \"k\"\nvalue = \"v\"\ncolumns = [\"a\"]\naggregate = \"zz\"",
        "columns[1]",
    );
    refused(
        "unpivot",
        "key = \"k\"\nvalue = \"v\"\ncolumns = [\"a\"]\ngroup = [\"g\"]",
        "unknown setting `group`",
    );
    accepted(
        "hop-pivot",
        "key = \"k\"\nvalue = \"v\"\ncolumns = [\"a\"]\ngroup = [\"g\"]",
    );
    accepted(
        "unpivot",
        "key = \"k\"\ncolumns = [{ column = \"x\", value = \"v\" }]",
    );
}

#[test]
fn validate_and_control() {
    refused("validate", "", "needs `rules`");
    refused("validate", "rules = [1]", "must be a table");
    refused("validate", "rules = [{ zz = 1 }]", "a rule");
    refused("validate", "rules = [{ min = \"0\" }]", "needs a `column`");
    refused(
        "validate",
        "rules = [{ column = \"c\" }]",
        "no rule for `c`",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", required = 1 }]",
        "`required`",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", only-null = 1 }]",
        "`only-null`",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", min-length = \"a\" }]",
        "number of characters",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", type = \"zz\" }]",
        "rules[1]",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", pattern = \"(\" }]",
        "pattern `(`",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", allowed = 1 }]",
        "allowed",
    );
    refused(
        "validate",
        "rules = [{ column = \"c\", required = true }]\nall = 1",
        "`all`",
    );
    accepted(
        "validate",
        "rules = [{ column = \"c\", pattern = \"${P}\", type = \"${T}\" }]\nall = true",
    );

    refused("delay", "millis = -1", "non-negative");
    refused("delay-fields", "amount = -1", "amount");
    refused("delay-fields", "amount = 1\nscale = 7", "scale");
    refused("abort", "threshold = -1", "whole number");
    refused("log", "limit = -1", "`limit`");
    refused("log", "columns = 1", "columns");
    refused("from-result", "columns = 1", "columns");
    refused(
        "set-variables",
        "columns = { a = \"b\" }\ndefaults = 1",
        "defaults",
    );
    accepted("detect-empty", "");
    accepted("to-result", "");
}

#[test]
fn whole_file() {
    let bad = |src: &str, want: &str| match parse(src) {
        Ok(_) => panic!("accepted: {src}"),
        Err(e) => assert!(e.contains(want), "{src}: {e}"),
    };
    bad("金額 = 1", "need quotes");
    bad("x = [", "not a valid definition file");
    bad("zz = 1", "zz");
    bad("format = 2", "newer Hoppin");
    bad("name = \"a\"", "no steps");
    bad("steps = 1", "[[steps]]");
    bad("steps = [1]", "is not a [[steps]] section");
    let step = "[[steps]]\nname = \"a\"\ntype = \"detect-empty\"\n";
    bad(&format!("{step}send = \"zz\""), "unknown `send");
    bad(&format!("{step}{step}"), "same name");
    bad(&format!("hops = 1\n{step}"), "[[hops]]");
    bad(&format!("hops = [1]\n{step}"), "hop 1 is not");
    bad(&format!("{step}[[hops]]\nzz = 1"), "zz");
    bad(&format!("{step}[[hops]]\nto = \"a\""), "needs `from`");
    bad(
        &format!("{step}[[hops]]\nfrom = \"ab\""),
        "did you mean `a`",
    );
    bad(
        &format!("{step}[[hops]]\nfrom = \"a\"\nto = \"a\"\nwhen = \"zz\""),
        "unknown `when",
    );
    bad(&format!("fail-on-rejected = 1\n{step}"), "true or false");
    bad(&format!("layout = 1\n{step}"), "[layout]");
    bad(&format!("layout = {{ a = 1 }}\n{step}"), "must be [x, y]");
    bad(
        &format!("layout = {{ a = [\"x\", 1] }}\n{step}"),
        "must be numbers",
    );
    let ok = format!(
        "layout = {{ a = [1.4, 2] }}\nfail-on-rejected = true\n{step}send = \"distribute\"\n\
         [[hops]]\nfrom = \"a\"\nto = \"a\"\nwhen = \"errors\""
    );
    assert!(parse(&ok).is_ok(), "{:?}", parse(&ok).err());
}
