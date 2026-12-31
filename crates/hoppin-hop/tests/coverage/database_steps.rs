//! What each Hop database transform becomes, and why some are refused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_hop::import::{Imported, convert};
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;

fn project() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hoppin-db-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let rdbms = dir.join("metadata/rdbms");
    std::fs::create_dir_all(&rdbms).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    for (name, kind) in [("pg", "POSTGRESQL"), ("sf", "SNOWFLAKE")] {
        std::fs::write(
            rdbms.join(format!("{name}.json")),
            format!(
                r#"{{"name":"{name}","rdbms":{{"{kind}":{{"pluginId":"{kind}","hostname":"h","port":"1","databaseName":"d","username":"u"}}}}}}"#
            ),
        )
        .unwrap();
    }
    std::fs::write(dir.join("q.sql"), "TRUNCATE TABLE t;").unwrap();
    std::fs::write(dir.join("empty.sql"), " ").unwrap();
    dir
}

/// `gen -> act`, with `gen` a one-row source; `fed` false leaves `act` alone.
fn import(type_id: &str, body: &str, fed: bool) -> Result<Imported, String> {
    let dir = project();
    let hop = if fed {
        "<order><hop><from>gen</from><to>act</to><enabled>Y</enabled></hop></order>"
    } else {
        "<order/>"
    };
    let source = if fed {
        "<transform><name>gen</name><type>RowGenerator</type><limit>1</limit>\
         <fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>"
    } else {
        ""
    };
    let xml = format!(
        "<pipeline><info><name>p</name></info>{source}\
         <transform><name>act</name><type>{type_id}</type>{body}</transform>{hop}</pipeline>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn tag(k: &str, v: &str) -> String {
    format!("<{k}>{v}</{k}>")
}

fn tags(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| tag(k, v)).collect()
}

#[track_caller]
fn ok_from(type_id: &str, body: &str, fed: bool, want: &[&str], note: &[&str]) {
    let got = import(type_id, body, fed).unwrap_or_else(|e| panic!("{type_id}: {e}"));
    let def = format!("{:?}", got.definition);
    let notes = got.notes.join("\n");
    for w in want {
        assert!(def.contains(w), "{type_id}: {w:?} not in {def}");
    }
    for n in note {
        assert!(notes.contains(n), "{type_id}: note {n:?} not in {notes}");
    }
}

#[track_caller]
fn ok(type_id: &str, body: &str, want: &[&str], note: &[&str]) {
    ok_from(type_id, body, true, want, note);
}

#[track_caller]
fn refused(type_id: &str, body: &str, why: &str) {
    match import(type_id, body, true) {
        Err(e) => assert!(e.contains(why), "{type_id}: {why:?} not in {e}"),
        Ok(p) => panic!("{type_id}: imported {:?}", p.definition),
    }
}

const PG: &str = "<connection>pg</connection>";

fn pg(body: &str) -> String {
    format!("{PG}{body}")
}

#[test]
fn table_input() {
    let sql = tag("sql", "select ${X}");
    ok_from(
        "TableInput",
        &pg(&format!(
            "{sql}{}",
            tags(&[("limit", "5"), ("variables_active", "N")])
        )),
        false,
        &["DbInput"],
        &["row limit", "did not replace"],
    );
    ok(
        "TableInput",
        &pg(&format!(
            "{sql}{}",
            tags(&[("lookup", "gen"), ("variables_active", "N")])
        )),
        &["DbQuery"],
        &["once per incoming row"],
    );
    refused("TableInput", &pg(""), "the SQL is empty");
    refused("TableInput", &sql, "no database connection");
}

#[test]
fn database_join() {
    let body = format!(
        "{}<parameter><field><name>a</name></field><field><name> </name></field></parameter>",
        tags(&[
            ("sql", "select ${X}"),
            ("rowlimit", "3"),
            ("replace_vars", "N"),
            ("outer_join", "Y")
        ])
    );
    ok(
        "DBJoin",
        &pg(&body),
        &["DbQuery", "outer: true"],
        &["row limit", "did not replace"],
    );
    refused("DBJoin", &pg(&tag("sql_from_file", "q.sql")), "from a file");
    refused("DBJoin", &pg(""), "the SQL is empty");
    refused("DBJoin", "", "no database connection");
}

#[test]
fn execute_sql() {
    ok_from(
        "ExecSql",
        &pg(&tag("sql", "delete from t")),
        false,
        &["DataGrid", "DbQuery"],
        &[],
    );
    ok_from(
        "ExecSQL",
        &pg(&tag("sql_from_file", "q.sql")),
        false,
        &["DbQuery"],
        &["copied from q.sql", "TRUNCATE"],
    );
    ok(
        "ExecSql",
        &pg(&tags(&[
            ("sql", "x"),
            ("execute_each_row", "Y"),
            ("insert_field", "i"),
            ("replace_variables", "N"),
        ])),
        &["literal_sql: true", "\"i\""],
        &[],
    );
    refused(
        "ExecSql",
        &pg(&tag("sql_from_file", "none.sql")),
        "cannot read the SQL file",
    );
    refused(
        "ExecSql",
        &pg(&tag("sql_from_file", "${NOPE}.sql")),
        "without a value",
    );
    refused(
        "ExecSql",
        &pg(&tag("sql_from_file", "empty.sql")),
        "the SQL is empty",
    );
    refused("ExecSql", &pg(""), "the SQL is empty");
    refused("ExecSql", &tag("sql", "x"), "no database connection");
    let args = "<arguments><argument><name>a</name></argument></arguments>";
    refused(
        "ExecSql",
        &pg(&format!("{}{args}", tag("sql", "x"))),
        "written into the SQL",
    );
    refused(
        "ExecSql",
        &pg(&format!(
            "{}{}{args}",
            tag("sql", "x"),
            tag("set_params", "Y")
        )),
        "execute for each row",
    );
    refused(
        "ExecSql",
        &pg(&tags(&[("sql", "select $$a$$"), ("single_statement", "Y")])),
        "Snowflake connection",
    );
    refused(
        "ExecSql",
        &format!(
            "<connection>sf</connection>{}",
            tags(&[("sql", "x"), ("read_field", "r")])
        ),
        "Snowflake ExecSQL",
    );
}

#[test]
fn execute_row_sql() {
    ok(
        "ExecSqlRow",
        &pg(&tags(&[
            ("sql_field", "q"),
            ("commit", "100"),
            ("update_field", "u"),
        ])),
        &["query_column: Some(\"q\")"],
        &["commit size"],
    );
    refused("ExecSqlRow", &pg(""), "no field with the SQL");
    refused(
        "ExecSqlRow",
        &pg(&tags(&[("sql_field", "q"), ("sqlFromfile", "Y")])),
        "file names",
    );
    refused(
        "ExecSqlRow",
        &tag("sql_field", "q"),
        "no database connection",
    );
}

#[test]
fn database_lookup() {
    let lookup = |extra: &str, keys: &str, values: &str| {
        pg(&format!(
            "<lookup>{}{keys}{values}{extra}</lookup>",
            tags(&[("table", "t"), ("schema", "s")])
        ))
    };
    let key = "<key><name>a</name><field>id</field></key>";
    let value = "<value><name>v</name><rename>w</rename><default>0</default></value>";
    ok(
        "DBLookup",
        &lookup(
            &tags(&[("orderby", "id"), ("fail_on_multiple", "Y")]),
            key,
            value,
        ),
        &["DbLookup", "ORDER BY id"],
        &["fail on multiple", "read once"],
    );
    ok(
        "DBLookup",
        &lookup(&tag("eat_row_on_failure", "Y"), key, value),
        &["_hoppin_lookup_found", "Filter", "Remove"],
        &[],
    );
    ok(
        "DBLookup",
        &lookup(
            &tag("eat_row_on_failure", "Y"),
            key,
            "<value><name>id</name></value>",
        ),
        &["Filter"],
        &[],
    );
    refused(
        "DBLookup",
        &lookup(
            "",
            "<key><name>a</name><field>id</field><condition>LIKE</condition></key>",
            value,
        ),
        "only =",
    );
    refused(
        "DBLookup",
        &lookup("", "<key><field>id</field></key>", value),
        "a key without a field",
    );
    refused(
        "DBLookup",
        &lookup("", "<key><name>a</name></key>", value),
        "without a table column",
    );
    refused("DBLookup", &lookup("", key, "<value/>"), "without a column");
    refused("DBLookup", &lookup("", "", value), "at least one key");
    refused(
        "DBLookup",
        &pg(&format!("<lookup>{key}{value}</lookup>")),
        "no table",
    );
    refused("DBLookup", &pg(""), "no lookup settings");
    refused("DBLookup", "", "no database connection");
}

#[test]
fn dimension_lookup_and_update() {
    let fields = |keys: &str, more: &str, ret: &str| {
        format!(
            "<fields>{keys}{more}<date><name>d</name><from>f</from><to>t</to></date>{ret}</fields>"
        )
    };
    let key = "<key><name>a</name><lookup>id</lookup></key>";
    let field = |kind: &str| format!("<field><name>n{kind}</name><update>{kind}</update></field>");
    let ret = |method: &str, extra: &str| {
        format!(
            "<return><name>sk</name><creation_method>{method}</creation_method><version>v</version>{extra}</return>"
        )
    };
    let base = |body: &str| {
        pg(&format!(
            "{}{body}",
            tags(&[("update", "Y"), ("table", "d"), ("schema", "s")])
        ))
    };
    let all = format!(
        "{}{}{}",
        field("Insert"),
        field("Update"),
        field("Punch through")
    );
    ok(
        "DimensionLookup",
        &base(&format!(
            "{}{}",
            fields(key, &all, &ret("tablemax", "")),
            tags(&[("commit", "10"), ("min_year", "1900"), ("max_year", "2199")])
        )),
        &["Dimension", "1900-01-01", "2199-12-31"],
        &["one transaction"],
    );
    ok(
        "DimensionLookup",
        &base(&fields(key, "", &ret("uuid", ""))),
        &["Uuid"],
        &[],
    );
    ok(
        "DimensionLookup",
        &base(&format!(
            "{}{}",
            fields(key, "", &ret("field", "")),
            tag("tkSourceField", "x")
        )),
        &["Column(\"x\")"],
        &[],
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, "", &ret("field", ""))),
        "no field for the technical key",
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, "", &ret("sequence", ""))),
        "not supported yet",
    );
    refused(
        "DimensionLookup",
        &base(&fields(
            key,
            "",
            &ret("tablemax", "<use_autoinc>Y</use_autoinc>"),
        )),
        "not supported yet",
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, &field("Weird"), &ret("tablemax", ""))),
        "update type",
    );
    refused(
        "DimensionLookup",
        &base(&fields("", "", &ret("tablemax", ""))),
        "no key fields",
    );
    refused(
        "DimensionLookup",
        &base(&fields("<key/>", "", "")),
        "without a stream field",
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, "<field/>", &ret("tablemax", ""))),
        "without a name",
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, "", "")),
        "no technical key",
    );
    refused(
        "DimensionLookup",
        &base(&fields(key, "", "<return/>")),
        "no technical key field",
    );
    refused(
        "DimensionLookup",
        &pg(&tags(&[("update", "Y")])),
        "no fields",
    );
    refused(
        "DimensionLookup",
        &base(&tag("use_start_date_alternative", "Y")),
        "alternative start date",
    );
    refused("DimensionLookup", "", "no database connection");
}

#[test]
fn table_output() {
    let fields = "<fields><field><column_name>c</column_name><stream_name>a</stream_name></field><field/></fields>";
    ok(
        "TableOutput",
        &pg(&format!(
            "{}{fields}",
            tags(&[
                ("table", "t"),
                ("schema", "s"),
                ("specify_fields", "Y"),
                ("truncate", "Y"),
                ("ignore_errors", "Y"),
                ("return_keys", "Y")
            ])
        )),
        &["DbOutput", "truncate: true", "Select", "Rename"],
        &["ignored insert errors", "generated keys"],
    );
    ok("TableOutput", &pg(&tag("table", "t")), &["DbOutput"], &[]);
    refused("TableOutput", &pg(""), "no target table");
    refused(
        "TableOutput",
        &pg(&tag("tablename_in_field", "Y")),
        "from a field",
    );
    refused(
        "TableOutput",
        &pg(&tag("partitioning_enabled", "Y")),
        "partitioning",
    );
    refused("TableOutput", &tag("table", "t"), "no database connection");
}

#[test]
fn bulk_loaders() {
    let mapping =
        "<mapping><field_name>c</field_name><stream_name>a</stream_name></mapping><mapping/>";
    let t = tags(&[("table", "t"), ("schema", "s")]);
    ok(
        "PGBulkLoader",
        &pg(&format!("{t}{mapping}{}", tag("load_action", "TRUNCATE"))),
        &["truncate: true", "Rename"],
        &["bulk loads"],
    );
    ok(
        "PGBulkLoader",
        &pg(&format!("{t}{}", tag("load_action", "INSERT"))),
        &["truncate: false"],
        &[],
    );
    refused(
        "PGBulkLoader",
        &pg(&format!("{t}{}", tag("load_action", "X"))),
        "load action",
    );
    ok(
        "MySqlBulkLoader",
        &pg(&format!("{t}{}", tag("replace", "Y"))),
        &["Upsert"],
        &["REPLACE became"],
    );
    ok(
        "MySqlBulkLoader",
        &pg(&format!("{t}{}", tag("ignore", "Y"))),
        &["InsertNew"],
        &["IGNORE became"],
    );
    ok("MySqlBulkLoader", &pg(&t), &["mode: None"], &[]);
    let ms = "<fields><field><table_field>c</table_field><stream_field>a</stream_field></field></fields>";
    ok(
        "MsSqlServerBulkLoader",
        &pg(&format!(
            "{t}{ms}{}",
            tags(&[("specify_fields", "Y"), ("truncate", "Y")])
        )),
        &["truncate: true", "Rename"],
        &[],
    );
    ok("MsSqlServerBulkLoader", &pg(&t), &["DbOutput"], &[]);
    refused("PGBulkLoader", &pg(""), "no target table");
    refused("PGBulkLoader", &t, "no database connection");
}

#[test]
fn insert_update_delete_and_sync() {
    let lookup = |keys: &str, values: &str| {
        format!("<lookup><table>t</table><schema>s</schema>{keys}{values}</lookup>")
    };
    let key = "<key><name>a</name><field>id</field></key>";
    let value = |up: &str| {
        format!("<value><name>v</name><rename>b</rename><update>{up}</update></value><value/>")
    };
    ok(
        "InsertUpdate",
        &pg(&lookup(key, &value("Y"))),
        &["Upsert", "Rename"],
        &["by key"],
    );
    ok(
        "InsertUpdate",
        &pg(&format!(
            "{}{}",
            tag("update_bypassed", "Y"),
            lookup(key, &value("Y"))
        )),
        &["InsertNew"],
        &[],
    );
    ok(
        "InsertUpdate",
        &pg(&lookup(key, &value("N"))),
        &["InsertNew"],
        &[],
    );
    ok(
        "Update",
        &pg(&format!(
            "{}{}",
            tag("error_ignored", "Y"),
            lookup(key, &value("N"))
        )),
        &["mode: Some(Update)"],
        &["no matching key"],
    );
    refused("Update", &pg(&lookup(key, "")), "no fields to update");
    ok(
        "Delete",
        &pg(&lookup(key, "")),
        &["mode: Some(Delete)"],
        &[],
    );
    ok(
        "SynchronizeAfterMerge",
        &pg(&format!(
            "{}{}",
            tag("operation_order_field", "op"),
            lookup(key, &value("Y"))
        )),
        &["DbSync", "insert_when: \"new\""],
        &["own transaction"],
    );
    refused(
        "SynchronizeAfterMerge",
        &pg(&lookup(key, "")),
        "no operation field",
    );
    refused(
        "SynchronizeAfterMerge",
        &pg(&tag("tablename_in_field", "Y")),
        "from a field",
    );
    refused("InsertUpdate", &pg(""), "no target table");
    refused("InsertUpdate", &pg("<lookup/>"), "no target table");
    refused(
        "InsertUpdate",
        &pg(&lookup("", &value("Y"))),
        "no key fields",
    );
    refused(
        "InsertUpdate",
        &pg(&lookup("<key/>", &value("Y"))),
        "no key fields",
    );
    refused(
        "InsertUpdate",
        &pg(&lookup(
            "<key><name>a</name><field>i</field><condition>&gt;</condition></key>",
            "",
        )),
        "only = keys",
    );
    refused(
        "InsertUpdate",
        &pg(&lookup(
            key,
            "<value><name>x</name><rename>a</rename></value>",
        )),
        "two columns",
    );
    refused("Delete", &lookup(key, ""), "no database connection");
}

#[test]
fn snowflake_bulk_loader() {
    let base = |extra: &str| {
        tags(&[
            ("connection", "sf"),
            ("target_schema", "PUBLIC"),
            ("target_table", "SALES"),
            ("data_type", "csv"),
            ("on_error", "abort"),
        ]) + extra
    };
    ok(
        "SnowflakeBulkLoader",
        &base(""),
        &[
            "(\"SF_URL\", \"snowflake://\")",
            "table: \"PUBLIC.SALES\"",
            "truncate: false",
        ],
        &["matches them by name"],
    );
    ok(
        "SnowflakeBulkLoader",
        &base(
            "<truncate>Y</truncate><only_when_have_rows>Y</only_when_have_rows>\
               <specify_fields>Y</specify_fields><fields><field><stream_field>a</stream_field>\
               <table_field>A</table_field></field></fields>",
        ),
        &["truncate: true", "min_rows: 1", "Rename"],
        &["keeps the table"],
    );
    for (extra, want) in [
        ("<on_error>continue</on_error>", "on_error"),
        ("<data_type>json</data_type>", "json"),
        ("<trim_whitespace>Y</trim_whitespace>", "trim_whitespace"),
        ("<null_if>NA</null_if>", "null_if"),
    ] {
        // The first tag of a name counts, so put the change first.
        let body = extra.to_string() + &base("");
        let error = import("SnowflakeBulkLoader", &body, true).unwrap_err();
        assert!(error.contains(want), "{extra}: {error}");
    }
    let error = import(
        "SnowflakeBulkLoader",
        &tags(&[("connection", "pg"), ("target_table", "t")]),
        true,
    )
    .unwrap_err();
    assert!(error.contains("not a Snowflake"), "{error}");
}

#[test]
fn combination_lookup() {
    let key = "<key><name>a</name></key>";
    let body = |keys: &str, ret: &str, extra: &str| {
        pg(&format!(
            "<fields>{keys}<return>{ret}</return></fields><table>d</table>{extra}"
        ))
    };
    ok(
        "CombinationLookup",
        &body(
            key,
            "<name>id</name>",
            "<schema>s</schema><replace>Y</replace>",
        ),
        &["Dimension", "s.d", "TableMax", "Remove"],
        &[],
    );
    ok(
        "CombinationLookup",
        &body(
            key,
            "<name>id</name><creation_method>uuid</creation_method>",
            "",
        ),
        &["Uuid"],
        &[],
    );
    refused(
        "CombinationLookup",
        &body(key, "<name>id</name><use_autoinc>Y</use_autoinc>", ""),
        "is not supported yet",
    );
    for (keys, ret, extra, why) in [
        ("", "<name>id</name>", "", "no key fields"),
        (key, "<name>id</name>", "<crc>Y</crc>", "hash code"),
        (
            key,
            "<name>id</name>",
            "<last_update_field>u</last_update_field>",
            "last-update",
        ),
        (key, "", "", "no technical key field"),
        (
            key,
            "<name>id</name><creation_method>sequence</creation_method>",
            "",
            "is not supported yet",
        ),
    ] {
        refused("CombinationLookup", &body(keys, ret, extra), why);
    }
}

#[test]
fn lookup_conditions_on_the_table() {
    let key = |c: &str, field: &str| {
        format!("<key><name>a</name><field>{field}</field><condition>{c}</condition></key>")
    };
    let value = "<value><name>v</name><default>0</default></value>";
    let body = |keys: String, extra: &str| {
        pg(&format!(
            "<lookup><table>t</table>{keys}{value}{extra}</lookup>"
        ))
    };
    let both = format!("{}{}", key("=", "k"), key("IS NULL", "gone"));
    ok(
        "DBLookup",
        &body(
            both,
            "<orderby>k</orderby><fail_on_multiple>Y</fail_on_multiple>",
        ),
        &["WHERE gone IS NULL ORDER BY k"],
        &["fail on multiple"],
    );
    refused(
        "DBLookup",
        &body(key("IS NULL", "a b"), ""),
        "on column `a b`",
    );
    refused(
        "DBLookup",
        &body(key("IN LIST", "k"), ""),
        "is not supported yet",
    );
}

#[test]
fn pgvector_upsert() {
    let columns = tags(&[
        ("tableName", "t\"x"),
        ("contentField", "c"),
        ("embeddingField", "e"),
        ("documentIdField", "d"),
    ]);
    for (metric, ops) in [
        ("L2", "vector_l2_ops"),
        ("INNER_PRODUCT", "vector_ip_ops"),
        ("COSINE", "vector_cosine_ops"),
    ] {
        let extra = tags(&[
            ("schemaName", "s"),
            ("chunkIndexField", "i"),
            ("createTableIfMissing", "Y"),
            ("createHnswIndex", "Y"),
            ("indexMetric", metric),
        ]);
        ok(
            "PgVectorUpsert",
            &pg(&format!("{columns}{extra}")),
            &["CREATE TABLE IF NOT EXISTS", ops, "DbQuery"],
            &["committed together"],
        );
    }
    ok("PgVectorUpsert", &pg(&columns), &["DbQuery", "Remove"], &[]);
    refused(
        "PgVectorUpsert",
        &pg("<deleteDocumentBeforeUpsert>Y</deleteDocumentBeforeUpsert>"),
        "deleting a document's chunks",
    );
    refused(
        "PgVectorUpsert",
        &pg("<idField>i</idField>"),
        "extra columns",
    );
    refused("PgVectorUpsert", &pg(""), "no table name");
    refused("PgVectorUpsert", "", "no database connection");
}

#[test]
fn cratedb_bulk_loader() {
    let field = "<fields><field><stream_name>a</stream_name><column_name>Col 1</column_name></field></fields>";
    let body = |extra: &str| {
        pg(&format!(
            "<table>t</table><schema>s</schema><use_http_endpoint>Y</use_http_endpoint>{extra}"
        ))
    };
    ok(
        "CrateDBBulkLoader",
        &body(&format!("<specify_fields>Y</specify_fields>{field}")),
        &["INSERT INTO s.t"],
        &["one by one"],
    );
    for tag_name in ["truncate", "trim_whitespace", "strip_null"] {
        refused("CrateDBBulkLoader", &body(&tag(tag_name, "Y")), tag_name);
    }
    refused(
        "CrateDBBulkLoader",
        &body("<null_if>x</null_if>"),
        "null_if",
    );
    refused("CrateDBBulkLoader", &body(""), "specify the fields");
    refused(
        "CrateDBBulkLoader",
        &body("<specify_fields>Y</specify_fields>"),
        "no fields to load",
    );
    refused("CrateDBBulkLoader", &pg(""), "already there");
    refused("CrateDBBulkLoader", "", "no database connection");
}
