//! Talend components converted in small jobs: a fixed-flow input, the
//! component under test and a log.

use hoppin_hop::talend;

fn esc(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "&#10;")
}

fn param(name: &str, value: &str) -> String {
    format!(
        r#"<elementParameter field="TEXT" name="{name}" value="{}"/>"#,
        esc(value)
    )
}

/// A Java string literal.
fn s(name: &str, value: &str) -> String {
    param(name, &format!("\"{value}\""))
}

fn on(name: &str) -> String {
    param(name, "true")
}

fn table(name: &str, rows: &[&[(&str, &str)]]) -> String {
    let mut out = format!(r#"<elementParameter field="TABLE" name="{name}">"#);
    for row in rows {
        for (k, v) in *row {
            out.push_str(&format!(
                r#"<elementValue elementRef="{k}" value="{}"/>"#,
                esc(v)
            ));
        }
    }
    out.push_str("</elementParameter>");
    out
}

const COLUMNS: &str = r#"<column name="name" type="id_String" key="true"/><column name="qty" type="id_Integer"/><column name="price" type="id_Double"/><column name="day" type="id_Date" pattern="&quot;yyyy-MM-dd&quot;"/>"#;

fn node(component: &str, name: &str, columns: &str, parameters: &[String]) -> String {
    format!(
        r#"<node componentName="{component}" posX="0" posY="0">{}{}<metadata connector="FLOW" name="{name}">{columns}</metadata></node>"#,
        param("UNIQUE_NAME", name),
        parameters.concat()
    )
}

fn link(kind: &str, label: &str, from: &str, to: &str, lookup: bool) -> String {
    let style = if lookup { r#" lineStyle="8""# } else { "" };
    format!(
        r#"<connection connectorName="{kind}" label="{label}" source="{from}" target="{to}"{style}/>"#
    )
}

fn job(body: &[String]) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<talendfile:ProcessType xmlns:talendfile="platform:/resource/org.talend.model/model/TalendFile.xsd" defaultContext="Default">{}</talendfile:ProcessType>"#,
        body.concat()
    )
    .into_bytes()
}

fn convert(body: &[String]) -> Result<String, String> {
    talend::convert(&job(body), "Test").map(|j| {
        j.files
            .iter()
            .map(|f| f.1.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// A log after `from`, so that its rows go somewhere.
fn sink(from: &str, label: &str) -> [String; 2] {
    let name = format!("{from}_log");
    [
        node("tLogRow", &name, COLUMNS, &[]),
        link("FLOW", label, from, &name, false),
    ]
}

/// Converts a lone source component followed by a log.
fn lone(component: &str, columns: &str, parameters: &[String]) -> Result<String, String> {
    let mut body = vec![node(component, "in", columns, parameters)];
    body.extend(sink("in", "rowx"));
    convert(&body)
}

fn source() -> String {
    node(
        "tFixedFlowInput",
        "src",
        COLUMNS,
        &[
            on("USE_SINGLEMODE"),
            param("NB_ROWS", "3"),
            table(
                "VALUES",
                &[
                    &[("SCHEMA_COLUMN", "name"), ("VALUE", "\"a\"")],
                    &[("SCHEMA_COLUMN", "qty"), ("VALUE", "1")],
                ],
            ),
        ],
    )
}

/// `src -> component`, returning the converted text or the problem.
fn one(component: &str, parameters: &[String]) -> Result<String, String> {
    let mut body = vec![
        source(),
        node(component, "step", COLUMNS, parameters),
        link("FLOW", "row1", "src", "step", false),
    ];
    if !component.contains("Output") {
        body.extend(sink("step", "rowx"));
    }
    convert(&body)
}

fn ok(component: &str, parameters: &[String]) -> String {
    one(component, parameters).unwrap_or_else(|e| panic!("{component}: {e}"))
}

fn refused(component: &str, parameters: &[String], part: &str) {
    let error = one(component, parameters).expect_err(component);
    assert!(error.contains(part), "{component}: {error}");
}

#[test]
fn simple_rows_components() {
    ok("tLogRow", &[]);
    ok("tMsgBox", &[s("MESSAGE", "m")]);
    ok("tFilterColumns", &[]);
    ok("tReplicate", &[]);
    ok("tUnite", &[]);
    refused("tSomethingElse", &[], "not supported");
}

#[test]
fn filters() {
    let f = "tFilterRow";
    let cond = |column: &str, op: &str, value: &str| {
        table(
            "CONDITIONS",
            &[&[
                ("INPUT_COLUMN", column),
                ("FUNCTION", ""),
                ("OPERATOR", op),
                ("RVALUE", value),
            ]],
        )
    };
    for op in ["==", "!=", ">", "<", ">=", "<="] {
        ok(f, &[cond("qty", op, "1")]);
    }
    ok(
        f,
        &[cond("name", "CONTAINS", "\"a\""), param("LOGICAL_OP", "||")],
    );
    ok(f, &[cond("name", "==", "null")]);
    ok(f, &[cond("name", "!=", "null")]);
    ok(f, &[cond("qty", "==", "context.limit")]);
    refused(f, &[cond("qty", ">", "null")], "null");
    refused(f, &[cond("qty", "==", "abc")], "");
    refused(f, &[cond("qty", "~", "1")], "not supported");
    refused(f, &[on("USE_ADVANCED")], "advanced");
    refused(f, &[], "no conditions");
    refused(
        f,
        &[cond("qty", "==", "1"), param("LOGICAL_OP", "^")],
        "operator",
    );
    refused(
        f,
        &[table(
            "CONDITIONS",
            &[&[
                ("INPUT_COLUMN", "qty"),
                ("FUNCTION", "ABS"),
                ("OPERATOR", "=="),
                ("RVALUE", "1"),
            ]],
        )],
        "function",
    );
}

#[test]
fn sorting_grouping_and_unique_rows() {
    let sort = |column: &str, kind: &str, order: &str| {
        table(
            "CRITERIA",
            &[&[("COLNAME", column), ("SORT", kind), ("ORDER", order)]],
        )
    };
    ok("tSortRow", &[sort("qty", "num", "desc")]);
    ok("tSortRow", &[sort("name", "alpha", "asc")]);
    refused("tSortRow", &[sort("name", "num", "asc")], "number sort");
    refused("tSortRow", &[sort("qty", "alpha", "asc")], "alphabetical");
    refused("tSortRow", &[], "no sort columns");

    let groups = table(
        "GROUPBYS",
        &[&[("OUTPUT_COLUMN", "n"), ("INPUT_COLUMN", "name")]],
    );
    for function in [
        "sum", "min", "max", "avg", "first", "last", "count", "distinct",
    ] {
        for ignore in ["true", "false"] {
            let op = table(
                "OPERATIONS",
                &[&[
                    ("OUTPUT_COLUMN", "r"),
                    ("INPUT_COLUMN", "qty"),
                    ("FUNCTION", function),
                    ("IGNORE_NULL", ignore),
                ]],
            );
            ok("tAggregateRow", &[groups.clone(), op]);
        }
    }
    let op = table(
        "OPERATIONS",
        &[&[
            ("OUTPUT_COLUMN", "r"),
            ("INPUT_COLUMN", "qty"),
            ("FUNCTION", "median"),
        ]],
    );
    refused("tAggregateRow", &[op], "median");

    let key = |on_case: &str, key: &str| {
        table(
            "UNIQUE_KEY",
            &[&[
                ("SCHEMA_COLUMN", "name"),
                ("KEY_ATTRIBUTE", key),
                ("CASE_SENSITIVE", on_case),
            ]],
        )
    };
    ok("tUniqRow", &[key("true", "true")]);
    refused("tUniqRow", &[key("false", "true")], "letter case");
    refused("tUniqRow", &[key("true", "false")], "no key");
}

#[test]
fn splitting_and_joining_text() {
    ok(
        "tNormalize",
        &[
            param("NORMALIZE_COLUMN", "name"),
            s("ITEMSEPARATOR", ","),
            on("TRIM"),
        ],
    );
    refused(
        "tNormalize",
        &[param("NORMALIZE_COLUMN", "name"), s("ITEMSEPARATOR", "|")],
        "regular expression",
    );
    refused("tNormalize", &[s("ITEMSEPARATOR", ",")], "no column");
    refused("tNormalize", &[on("DEDUPLICATE")], "DEDUPLICATE");

    let join = |merge: &str| {
        table(
            "DENORMALIZE_COLUMNS",
            &[&[
                ("INPUT_COLUMN", "qty"),
                ("DELIMITER", "\",\""),
                ("MERGE", merge),
            ]],
        )
    };
    ok("tDenormalize", &[join("false")]);
    ok("tDenormalize", &[join("true")]);
    refused("tDenormalize", &[], "no column");

    let extract = |component_columns: &str, parameters: &[String]| {
        let mut body = vec![
            source(),
            node(
                "tExtractDelimitedFields",
                "step",
                component_columns,
                parameters,
            ),
            link("FLOW", "row1", "src", "step", false),
        ];
        body.extend(sink("step", "rowx"));
        convert(&body)
    };
    let added = format!(
        r#"{COLUMNS}<column name="a" type="id_String"/><column name="b" type="id_Integer"/>"#
    );
    let base = [param("FIELD", "name"), s("FIELDSEPARATOR", ",")];
    extract(&added, &base).unwrap();
    let mut trimmed = base.to_vec();
    trimmed.push(on("TRIM"));
    extract(&added, &trimmed).unwrap();
    let mut advanced = base.to_vec();
    advanced.push(on("ADVANCED_SEPARATOR"));
    assert!(
        extract(&added, &advanced)
            .unwrap_err()
            .contains("separators")
    );
    assert!(extract(COLUMNS, &base).unwrap_err().contains("no column"));
    assert!(
        extract(&added, &[s("FIELDSEPARATOR", ",")])
            .unwrap_err()
            .contains("no column")
    );
}

#[test]
fn file_outputs() {
    let out = [s("FILENAME", "o.csv"), s("FIELDSEPARATOR", ";")];
    let text = ok("tFileOutputDelimited", &out);
    assert!(text.contains("format_date"), "{text}");
    let mut more = out.to_vec();
    more.extend([
        on("INCLUDEHEADER"),
        on("CSV_OPTION"),
        param("ENCODING", "\"UTF-8\""),
        param("ROWSEPARATOR", "\"\\r\\n\""),
    ]);
    let text = ok("tFileOutputDelimited", &more);
    assert!(text.contains("crlf"), "{text}");
    refused("tFileOutputDelimited", &[on("APPEND")], "APPEND");
    refused(
        "tFileOutputDelimited",
        &[s("FILENAME", "o.csv"), s("FIELDSEPARATOR", ";;")],
        "one character",
    );

    let excel = [on("INCLUDEHEADER"), s("FILENAME", "C:/o.xlsx")];
    ok("tFileOutputExcel", &excel);
    refused("tFileOutputExcel", &[s("FILENAME", "o.xlsx")], "header");
    refused(
        "tFileOutputExcel",
        &[on("INCLUDEHEADER"), s("FILENAME", "o.xls")],
        ".xlsx",
    );
}

#[test]
fn database_components() {
    for kind in [
        "Mysql",
        "Postgresql",
        "Oracle",
        "MSSql",
        "MariaDB",
        "SQLite",
        "Snowflake",
    ] {
        let text = lone(
            &format!("t{kind}Input"),
            COLUMNS,
            &[s("QUERY", "select 1"), s("DBNAME", "my db")],
        )
        .unwrap();
        assert!(text.contains("MY_DB_URL"), "{text}");
    }
    let output = |extra: &[String]| {
        let mut p = vec![s("TABLE", "t"), s("DBNAME", "d")];
        p.extend_from_slice(extra);
        one("tPostgresqlOutput", &p)
    };
    for action in [
        "NONE",
        "CLEAR",
        "TRUNCATE",
        "CREATE_IF_NOT_EXISTS",
        "DROP_IF_EXISTS_AND_CREATE",
    ] {
        output(&[param("TABLE_ACTION", action)]).unwrap();
    }
    for action in ["INSERT", "UPDATE", "DELETE", "INSERT_OR_UPDATE"] {
        output(&[param("DATA_ACTION", action)]).unwrap();
    }
    assert!(
        output(&[param("TABLE_ACTION", "X")])
            .unwrap_err()
            .contains("table action")
    );
    assert!(
        output(&[param("DATA_ACTION", "X")])
            .unwrap_err()
            .contains("data action")
    );
}

#[test]
fn inputs_from_files() {
    let delimited =
        |columns: &str, parameters: &[String]| lone("tFileInputDelimited", columns, parameters);
    let base = vec![
        s("FILENAME", "i.csv"),
        s("FIELDSEPARATOR", ";"),
        param("HEADER", "1"),
        on("CSV_OPTION"),
        s("TEXT_ENCLOSURE", "'"),
    ];
    delimited(COLUMNS, &base).unwrap();
    for (extra, part) in [
        (on("UNCOMPRESS"), "UNCOMPRESS"),
        (param("FOOTER", "2"), "footer"),
        (param("LIMIT", "5"), "footer or row limit"),
    ] {
        let mut p = base.clone();
        p.push(extra);
        assert!(delimited(COLUMNS, &p).unwrap_err().contains(part));
    }
    assert!(delimited("", &base).unwrap_err().contains("schema"));
    assert!(delimited(COLUMNS, &[param("HEADER", "x")]).is_err());

    let excel = |parameters: &[String]| lone("tFileInputExcel", COLUMNS, parameters);
    excel(&[
        s("FILENAME", "i.xlsx"),
        param("HEADER", "1"),
        table("SHEETLIST", &[&[("SHEETNAME", "\"S\"")]]),
    ])
    .unwrap();
    assert!(excel(&[param("HEADER", "2")]).is_err());
    assert!(excel(&[param("LIMIT", "1")]).is_err());
    assert!(excel(&[s("FILENAME", "i.xlsx"), on("ALL_SHEETS")]).is_err());

    let full = |parameters: &[String]| {
        lone(
            "tFileInputFullRow",
            r#"<column name="line" type="id_String"/>"#,
            parameters,
        )
    };
    full(&[
        s("FILENAME", "i.txt"),
        param("HEADER", "1"),
        param("ENCODING", "\"UTF-8\""),
    ])
    .unwrap();
    assert!(full(&[on("RANDOM")]).is_err());
    assert!(full(&[param("FOOTER", "1")]).is_err());
}

#[test]
fn fixed_input_forms() {
    let fixed = |parameters: &[String]| lone("tFixedFlowInput", COLUMNS, parameters);
    fixed(&[
        on("USE_INTABLE"),
        table(
            "INTABLE",
            &[
                &[("name", "\"a\""), ("qty", "1")],
                &[("name", "null"), ("qty", "")],
            ],
        ),
    ])
    .unwrap();
    fixed(&[
        on("USE_INLINECONTENT"),
        param("INLINECONTENT", "a;1\nb;2\n"),
        s("ROWSEPARATOR", "\\n"),
        s("FIELDSEPARATOR", ";"),
    ])
    .unwrap();
    assert!(fixed(&[]).is_err());
    assert!(fixed(&[on("USE_INTABLE")]).is_err());
}

#[test]
fn hash_components_and_joins() {
    let hash_in = |list: &str| {
        let mut body = vec![
            source(),
            node("tHashOutput", "h", COLUMNS, &[]),
            link("FLOW", "row1", "src", "h", false),
            node("tHashInput", "i", COLUMNS, &[param("LIST", list)]),
        ];
        body.extend(sink("i", "rowx"));
        convert(&body)
    };
    hash_in("h").unwrap();
    assert!(hash_in("src").is_err());
    refused("tHashOutput", &[on("LINK_WITH")], "several");

    let join = |parameters: &[String]| {
        let mut body = vec![
            source(),
            node(
                "tFixedFlowInput",
                "other",
                COLUMNS,
                &[on("USE_INTABLE"), table("INTABLE", &[&[("name", "\"a\"")]])],
            ),
            node("tJoin", "j", COLUMNS, parameters),
            link("FLOW", "row1", "src", "j", false),
            link("FLOW", "row2", "other", "j", true),
        ];
        body.extend(sink("j", "rowx"));
        convert(&body)
    };
    let keys = table(
        "JOIN_KEY",
        &[&[("LEFT_COLUMN", "name"), ("RIGHT_COLUMN", "name")]],
    );
    join(&[keys.clone(), on("USE_INNER_JOIN")]).unwrap();
    let cols = table(
        "LOOKUP_COLS",
        &[&[("OUTPUT_COLUMN", "q2"), ("LOOKUP_COLUMN", "qty")]],
    );
    join(&[
        keys.clone(),
        on("USE_LOOKUP_COLS"),
        cols,
        on("USE_INNER_JOIN"),
    ])
    .unwrap();
    assert!(join(&[]).unwrap_err().contains("join keys"));
    refused("tJoin", std::slice::from_ref(&keys), "lookup input");
}

fn action(component: &str, parameters: &[String]) -> Result<String, String> {
    convert(&[node(component, "a", "", parameters)])
}

#[test]
fn actions() {
    action(
        "tRunJob",
        &[
            param("PROCESS", "P.Child"),
            table(
                "CONTEXTPARAMS",
                &[&[("PARAM_NAME_COLUMN", "x"), ("PARAM_VALUE_COLUMN", "\"1\"")]],
            ),
        ],
    )
    .unwrap();
    assert!(action("tRunJob", &[]).is_err());
    assert!(
        action(
            "tRunJob",
            &[
                param("PROCESS", "c"),
                table(
                    "CONTEXTPARAMS",
                    &[&[
                        ("PARAM_NAME_COLUMN", "password"),
                        ("PARAM_VALUE_COLUMN", "\"1\"")
                    ]]
                )
            ]
        )
        .is_err()
    );
    action("tDie", &[s("MESSAGE", "x")]).unwrap();
    action("tWarn", &[s("MESSAGE", "x")]).unwrap();
    action("tMsgBox", &[s("MESSAGE", "x")]).unwrap();
    assert!(action("tDie", &[]).is_err());
    action(
        "tJava",
        &[param("CODE", "// c\nSystem.out.println(\"hi\");\n")],
    )
    .unwrap();
    assert!(action("tJava", &[param("CODE", "int x = 1;")]).is_err());
    action("tFileDelete", &[s("FILENAME", "a.txt")]).unwrap();
    assert!(action("tFileDelete", &[on("FOLDER")]).is_err());
    let copy = [s("FILENAME", "a.txt"), s("DESTINATION", "d/")];
    action("tFileCopy", &copy).unwrap();
    let mut more = copy.to_vec();
    more.extend([
        on("REMOVE_FILE"),
        on("RENAME"),
        s("DESTINATION_RENAME", "b.txt"),
        on("REPLACE_FILE"),
    ]);
    let text = action("tFileCopy", &more).unwrap();
    assert!(
        text.contains("move-files") && text.contains("overwrite"),
        "{text}"
    );
    assert!(action("tFileCopy", &[on("ENABLE_COPY_DIRECTORY")]).is_err());
    action("tMysqlRow", &[s("QUERY", "delete from t"), s("DBNAME", "")]).unwrap();
}
