//! Every setting of the file and service steps refuses a value of the wrong
//! type or out of range, and what is written back reads the same.

use hoppin_engine::definition::parse;

fn src(ty: &str, body: &str) -> String {
    format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n")
}

/// `body` is accepted, and with `bad` added (or put in place of the same key)
/// it is refused with a message holding `part`.
fn refused(ty: &str, body: &str, bad: &str, part: &str) {
    let key = bad.split('=').next().unwrap().trim();
    let mut lines: Vec<&str> = body
        .lines()
        .filter(|l| l.split('=').next().unwrap().trim() != key)
        .collect();
    lines.push(bad);
    let text = src(ty, &lines.join("\n"));
    match parse(&text) {
        Ok(_) => panic!("accepted: {text}"),
        Err(e) => assert!(e.contains(part), "{ty} {bad}: `{e}` lacks `{part}`"),
    }
}

/// Parses, writes back, and reads the same again.
fn round_trip(ty: &str, body: &str) {
    let first = parse(&src(ty, body)).unwrap_or_else(|e| panic!("{ty}: {e}\n{body}"));
    let written = first.to_toml();
    let again = parse(&written).unwrap_or_else(|e| panic!("{ty}: {e}\n{written}"));
    assert_eq!(again.to_toml(), written, "{ty}");
}

#[test]
fn csv_and_excel() {
    let file = "file = \"a.csv\"";
    for (bad, part) in [
        ("skip-leading = -1", "nonnegative"),
        ("skip-trailing = \"x\"", "nonnegative"),
        ("missing-columns = []", "distinct nonempty"),
        ("blank-row-columns = 0", "positive integer"),
        ("expected-sha256 = 1", "must be a table"),
        ("expected-sha256 = { \"a.csv\" = 1 }", "must be strings"),
        ("expected-bytes = 1", "must be a table"),
        ("expected-bytes = { \"a.csv\" = -1 }", "nonnegative"),
        ("expected-files = 1", "positive row counts"),
        ("expected-files = {}", "must not be empty"),
        ("expected-files = { \"a.csv\" = 0 }", "positive integer"),
        ("min-file-rows = -1", "nonnegative"),
        ("header = 1", "true or false"),
        ("enclosure = \"ab\"", "enclosure"),
        ("null-values = 1", "null-values"),
    ] {
        refused("csv-input", file, bad, part);
    }
    for (bad, part) in [
        ("xlsx-reader = \"x\"", "auto or calamine"),
        ("header-row = -1", "row number"),
        ("columns = 1", "columns"),
    ] {
        refused("excel-input", "file = \"a.xlsx\"", bad, part);
    }
    for (bad, part) in [
        ("header = 1", "true or false"),
        ("footer = 1", "true or false"),
        ("line-ending = \"x\"", "line-ending"),
        ("enclosure = \"ab\"", "enclosure"),
        ("enclosure = \"\\n\"", "newline"),
        ("trim-columns = { a = \"up\" }", "left, right or both"),
        ("trim-columns = 1", "trim-columns"),
        ("null-tokens = { a = \"\" }", "nonempty tokens"),
        ("null-tokens = 1", "null-tokens"),
        ("hop-compat = 1", "true or false"),
        ("hop-enclosure-fix-disabled = 1", "true or false"),
        ("validate-csv = 1", "true or false"),
        ("min-rows = -1", "non-negative"),
        ("quote-all = 1", "true or false"),
        ("null-token = \" x\"", "whitespace"),
    ] {
        refused("csv-output", file, bad, part);
    }
    refused(
        "csv-output",
        "file = \"a.csv\"\nnull-token = \"x\"",
        "null-tokens = { a = \"y\" }",
        "not both",
    );
}

#[test]
fn json_xml_grid_and_lists() {
    let file = "file = \"a\"";
    for (ty, bad, part) in [
        ("json-input", "columns = 1", "columns"),
        ("json-input", "format = \"x\"", "format"),
        ("json-output", "format = \"yaml\"", "writes JSON"),
        ("json-output", "format = \"x\"", "format"),
        ("parquet-input", "columns = 1", "columns"),
        ("parquet-output", "compression = \"x\"", "x"),
        ("properties-input", "required = 1", "true or false"),
    ] {
        refused(ty, file, bad, part);
    }
    let group = "file = \"a\"\nconfig = { keys = [\"a\"] }";
    if parse(&src("json-group-output", group)).is_ok() {
        for (bad, part) in [
            ("config = 1", "invalid JSON group config"),
            ("key-elements = []", "match the group keys"),
            ("key-elements = 1", "key-elements"),
            ("newline = 1", "true or false"),
            ("create-empty = 1", "true or false"),
        ] {
            refused("json-group-output", group, bad, part);
        }
    }
    let xml = "file = \"a\"\ntemplate = '<a><b hoppin:each=\"row\"/></a>'";
    refused("xml-output", xml, "compact = 1", "true or false");
    refused("xml-output", xml, "empty-elements = 1", "true or false");
    refused("xml-output", xml, "template = '<a'", "template");
    refused(
        "xml-output",
        file,
        "compact = true",
        "`template` is missing",
    );
    refused(
        "xml-input",
        "file = \"a\"\nloop = \"/a\"",
        "fields = 1",
        "fields",
    );
    refused("xml-input", file, "columns = 1", "columns");

    let grid = "columns = [\"a\"]\nrows = [[\"1\"]]";
    for (bad, part) in [
        ("rows = [1]", "must be a list of values"),
        ("rows = [[\"1\", \"2\"]]", "has 2 values"),
        ("rows = [[[]]]", "values are text"),
        ("rows = 1", "list of rows"),
        ("repeat = -1", "whole number"),
    ] {
        refused("data-grid", grid, bad, part);
    }
    round_trip(
        "data-grid",
        "columns = [\"a\", \"b\", \"c\", \"d\"]\nrows = [[1, 1.5, true, \"x\"]]\nrepeat = 2",
    );
    let list = "folder = \"d\"";
    for (bad, part) in [
        ("subfolders = 1", "true or false"),
        ("regex = \"(\"", "not a valid regular expression"),
        ("exclude-regex = \"(\"", "not a valid regular expression"),
        ("types = \"x\"", "x"),
    ] {
        refused("file-list", list, bad, part);
    }
    refused(
        "file-list",
        "folder = \"d\"\npattern = \"*\"",
        "regex = \"a\"",
        "not both",
    );
}

const LAYOUT: &str = "fields = [{ name = \"a\", width = 4 }]";

#[test]
fn fixed_width_and_the_other_formats() {
    let fixed = format!("file = \"a\"\n{LAYOUT}");
    for (bad, part) in [
        ("fields = 1", "missing or not a list"),
        ("fields = [1]", "must be a table"),
        ("fields = [{ name = \"a\", width = 1, x = 1 }]", "x"),
        ("fields = [{ name = [1], width = 1 }]", "name"),
        ("fields = [{ name = \"a\" }]", "`width`"),
        (
            "fields = [{ name = \"a\", width = 1, align = \"x\" }]",
            "`align`",
        ),
        (
            "fields = [{ name = \"a\", width = 1, pad = \"xx\" }]",
            "`pad`",
        ),
        ("fields = [{ name = \"a\", width = 1, trim = 1 }]", "`trim`"),
        (
            "fields = [{ name = \"a\", width = 1 }, { name = \"a\", width = 1 }]",
            "same name",
        ),
        ("fields = [{ width = 1 }]", "at least one field"),
        (
            "fields = [{ name = \"a\", width = 1, type = 1 }]",
            "`type` must be a string",
        ),
        (
            "fields = [{ name = \"a\", width = 1, type = \"zoned\", scale = 99 }]",
            "0 to 38",
        ),
        (
            "fields = [{ name = \"a\", width = 1, scale = 1 }]",
            "zoned, packed and binary",
        ),
        (
            "fields = [{ name = \"a\", width = 1, signed = true }]",
            "binary fields",
        ),
        (
            "fields = [{ name = \"a\", width = 1, type = \"packed\", pad = \"0\" }]",
            "for text fields",
        ),
        (
            "fields = [{ name = \"a\", width = 17, type = \"binary\" }]",
            "at most 16 bytes",
        ),
        (
            "fields = [{ name = \"a\", width = 1, type = \"x\" }]",
            "`type` is one of",
        ),
        (
            "fields = [{ name = \"a\", width = 2, type = \"dbcs\" }]",
            "ibm930",
        ),
        ("copybook = \"c\"", "not both"),
        ("record = \"r\"", "goes with `copybook`"),
        ("records = \"x\"", "\"lines\" or \"fixed\""),
        ("encoding = \"nope\"", "encoding"),
        ("skip-header = -1", "0 or more"),
        ("allow-short = 1", "true or false"),
    ] {
        refused("fixed-width-input", &fixed, bad, part);
    }
    refused(
        "fixed-width-output",
        &fixed,
        "line-ending = \"x\"",
        "line-ending",
    );
    for (ty, body, bad, part) in [
        (
            "access-input",
            "file = \"a\"",
            "columns = []",
            "`table` is missing",
        ),
        (
            "regex-input",
            "file = \"a\"",
            "skip-header = 1",
            "`pattern` is missing",
        ),
        (
            "regex-input",
            "file = \"a\"\npattern = \"(?<a>.)\"",
            "pattern = \"(\"",
            "",
        ),
        (
            "regex-input",
            "file = \"a\"\npattern = \"(?<a>.)\"",
            "unmatched = \"x\"",
            "unmatched",
        ),
        ("avro-output", "file = \"a\"", "compression = \"x\"", "x"),
        ("arrow-output", "file = \"a\"", "compression = \"x\"", "x"),
        ("ltsv-input", "file = \"a\"", "encoding = \"nope\"", "nope"),
        ("ltsv-output", "file = \"a\"", "encoding = \"nope\"", "nope"),
        ("dbf-output", "file = \"a\"", "encoding = \"nope\"", "nope"),
        ("ods-output", "file = \"a\"", "sheet = \"a/b\"", ""),
        ("dbf-input", "file = \"a\"", "columns = 1", "columns"),
        (
            "dbf-input",
            "file = \"a\"",
            "include-deleted = 1",
            "true or false",
        ),
    ] {
        refused(ty, body, bad, part);
    }
    let fields = "fields = [{ name = \"a\", width = 4, align = \"right\", pad = \"0\", trim = false }, { width = 1 }]";
    round_trip(
        "fixed-width-input",
        &format!(
            "file = \"a\"\nencoding = \"cp932\"\nrecords = \"fixed\"\nstarts-with = \"D\"\nskip-header = 1\nskip-footer = 1\nallow-short = true\n{fields}"
        ),
    );
    round_trip(
        "fixed-width-input",
        "file = \"a\"\nencoding = \"ibm930\"\nfields = [{ name = \"a\", width = 2, type = \"dbcs\" }, { name = \"b\", width = 3, type = \"zoned\", scale = 1 }, { name = \"c\", width = 3, type = \"packed\" }, { name = \"d\", width = 4, type = \"binary\", scale = 2, signed = false }]",
    );
    round_trip(
        "fixed-width-input",
        "file = \"a\"\ncopybook = \"c.cpy\"\nrecord = \"R\"",
    );
    for ending in ["lf", "none", "crlf"] {
        round_trip(
            "fixed-width-output",
            &format!("file = \"a\"\nencoding = \"cp932\"\nline-ending = \"{ending}\"\n{LAYOUT}"),
        );
    }
    for (ty, body) in [
        ("geojson-input", "columns = [\"a\"]"),
        ("geopackage-input", "table = \"t\"\ncolumns = [\"a\"]"),
        ("ltsv-input", "encoding = \"cp932\"\ncolumns = [\"a\"]"),
        ("ltsv-output", "encoding = \"cp932\""),
        (
            "dbf-input",
            "encoding = \"cp932\"\ncolumns = [\"a\"]\ninclude-deleted = true",
        ),
        ("dbf-output", "encoding = \"cp932\""),
        ("ods-output", "sheet = \"s\""),
        ("avro-input", "columns = [\"a\"]"),
        ("avro-output", "compression = \"deflate\""),
        ("arrow-input", "columns = [\"a\"]"),
        ("arrow-output", "compression = \"zstd\""),
        (
            "access-input",
            "table = \"t\"\ncolumns = [\"a\"]\npassword = \"p\"",
        ),
        (
            "regex-input",
            "pattern = \"(?<a>.)\"\nencoding = \"cp932\"\nskip-header = 1\nunmatched = \"reject\"",
        ),
        ("regex-input", "pattern = \"(?<a>.)\"\nunmatched = \"skip\""),
        ("spss-input", "columns = [\"a\"]\nencoding = \"cp932\""),
        ("stata-input", "columns = [\"a\"]\nencoding = \"cp932\""),
        ("shapefile-input", "columns = [\"a\"]\nencoding = \"cp932\""),
        ("sas-input", "columns = [\"a\"]\nencoding = \"cp932\""),
    ] {
        round_trip(ty, &format!("file = \"a\"\n{body}"));
    }
}

/// For each setting of a step: the step as it is accepted, then settings
/// that are refused (with whatever message).
#[test]
fn services_refuse_wrong_types() {
    for (ty, body, keys) in [
        (
            "clickhouse-input",
            "url = \"clickhouse://h\"\ntable = \"t\"",
            &["url", "table", "query"][..],
        ),
        (
            "clickhouse-output",
            "url = \"clickhouse://h\"\ntable = \"t\"",
            &["url", "table"],
        ),
        (
            "elasticsearch-input",
            "url = \"http://h\"\nindex = \"i\"",
            &["url", "index", "query", "columns"],
        ),
        (
            "elasticsearch-output",
            "url = \"http://h\"\nindex = \"i\"",
            &["url", "index", "id-column"],
        ),
        (
            "trino-input",
            "url = \"trino://h\"\ntable = \"t\"",
            &["url", "table", "query"],
        ),
        (
            "cassandra-input",
            "url = \"cassandra://h\"\ntable = \"t\"",
            &["url", "table", "query"],
        ),
        (
            "cassandra-output",
            "url = \"cassandra://h\"\ntable = \"t\"",
            &["url", "table"],
        ),
        (
            "firebird-input",
            "url = \"firebird://h/d\"\ntable = \"t\"",
            &["url", "table", "query"],
        ),
        (
            "firebird-output",
            "url = \"firebird://h/d\"\ntable = \"t\"",
            &["url", "table"],
        ),
        (
            "dynamodb-input",
            "url = \"dynamodb://us-east-1\"\ntable = \"t\"",
            &["url", "table"],
        ),
        (
            "kafka-input",
            "servers = \"h:1\"\ntopic = \"t\"",
            &["servers", "topic", "from", "idle-ms", "max-ms", "max-rows"],
        ),
        (
            "kafka-output",
            "servers = \"h:1\"\ntopic = \"t\"\nmessage = \"m\"",
            &["servers", "topic", "key", "message", "topic-column"],
        ),
        (
            "ldap-input",
            "url = \"ldap://h\"\nbase = \"b\"\nattributes = { a = \"b\" }",
            &[
                "url",
                "base",
                "attributes",
                "user",
                "password",
                "filter",
                "scope",
                "page-size",
                "limit",
                "time-limit",
                "hex",
                "separator",
            ],
        ),
        (
            "mongodb-input",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\ncolumns = { a = \"a\" }",
            &[
                "url",
                "database",
                "collection",
                "columns",
                "query",
                "projection",
                "pipeline",
                "document",
                "user",
                "password",
            ],
        ),
        (
            "mongodb-output",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\nfields = [{ column = \"a\", path = \"a\" }]",
            &[
                "fields",
                "truncate",
                "update",
                "upsert",
                "multi",
                "batch-size",
            ],
        ),
        (
            "neo4j-cypher",
            "url = \"neo4j+http://h\"\nquery = \"RETURN 1\"",
            &[
                "url",
                "query",
                "params",
                "param-types",
                "returns",
                "unwind",
                "batch-size",
                "keep-input",
                "name-columns",
                "query-column",
            ],
        ),
        (
            "sftp-upload",
            "host = \"h\"\nuser = \"u\"\nsource = \"s\"\nfolder = \"f\"",
            &["host", "port", "user", "source", "folder", "delete-source"],
        ),
        (
            "run-each",
            "file = \"c.toml\"",
            &[
                "file",
                "params",
                "values",
                "result",
                "errors",
                "message",
                "group",
                "results",
                "group-size",
                "file-column",
            ],
        ),
    ] {
        parse(&src(ty, body)).unwrap_or_else(|e| panic!("{ty}: {e}"));
        for key in keys {
            // A list of a number is the wrong type for every setting.
            refused(ty, body, &format!("{key} = [[1]]"), "");
        }
    }
}
