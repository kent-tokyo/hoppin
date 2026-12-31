//! Database, service and child-pipeline steps refuse wrong settings.

use hoppin_engine::definition::parse;

fn src(ty: &str, body: &str) -> String {
    format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n")
}

fn refused(ty: &str, body: &str, want: &str) {
    match parse(&src(ty, body)) {
        Ok(_) => panic!("{ty} {body}: accepted, wanted `{want}`"),
        Err(e) => assert!(e.contains(want), "{ty} {body}: `{e}` lacks `{want}`"),
    }
}

fn accepted(ty: &str, body: &str) {
    if let Err(e) = parse(&src(ty, body)) {
        panic!("{ty} {body}: {e}");
    }
}

#[test]
fn rest_and_http() {
    accepted(
        "rest-input",
        "url = \"https://x\"\nmax-pages = 1\npage-start = 0\npage-param = \"p\"",
    );
    refused(
        "rest-input",
        "url = \"https://x\"\npage-start = \"a\"",
        "whole number",
    );
    refused(
        "rest-input",
        "url = \"https://x\"\nmax-pages = 0",
        "1 or more",
    );
    refused("rest-input", "url = \"https://x\"\nheaders = 1", "headers");
    refused("rest-input", "url = \"https://x\"\ncolumns = 1", "columns");
    accepted("rest-input", "url = \"${U}\"");
    refused("rest-input", "url = \"ftp://x\"", "");

    let u = "url = \"https://x\"";
    accepted("http", u);
    for k in ["headers", "header-columns", "params", "form-columns"] {
        refused("http", &format!("{u}\n{k} = 1"), k);
    }
    refused(
        "http",
        &format!("{u}\nconnect-timeout-ms = -1"),
        "non-negative",
    );
    refused("http", &format!("{u}\nno-retry = 1"), "true or false");
}

#[test]
fn db_input() {
    refused("db-input", "url = \"u\"", "either `query`");
    refused(
        "db-input",
        "url = \"u\"\nquery = \"q\"\ntable = \"t\"",
        "either `query`",
    );
    refused(
        "db-input",
        "url = \"u\"\ntable = \"t\"\nincremental-nulls = \"x\"",
        "is not known",
    );
    refused(
        "db-input",
        "url = \"u\"\ntable = \"t\"\nlookback = \"1d\"",
        "go with",
    );
    refused(
        "db-input",
        "url = \"u\"\ntable = \"t\"\nincremental = \"c\"\nlookback = \"zz\"",
        "",
    );
    accepted(
        "db-input",
        "url = \"u\"\ntable = \"t\"\nincremental = \"c\"\nincremental-key = [\"k\"]\nincremental-nulls = \"every-run\"\nlookback = \"${L}\"",
    );
}

#[test]
fn db_output_and_sync() {
    let t = "url = \"u\"\ntable = \"t\"";
    refused("db-output", &format!("{t}\ntruncate = 1"), "true or false");
    refused("db-output", &format!("{t}\nmin-rows = -1"), "non-negative");
    refused(
        "db-output",
        &format!("{t}\nmin-rows = 1"),
        "requires `truncate",
    );
    refused(
        "db-output",
        &format!("{t}\nmode = \"upser\""),
        "did you mean `upsert`",
    );
    refused(
        "db-output",
        &format!("{t}\nmode = \"upsert\"\ntruncate = true"),
        "nothing to match",
    );
    refused(
        "db-output",
        &format!("{t}\nmode = \"delete\"\nupdate = [\"a\"]"),
        "does not use `update`",
    );
    refused("db-output", &format!("{t}\nkeys = [\"a\"]"), "are for mode");
    refused("db-output", &format!("{t}\nstage = \"s\""), "together");
    refused("db-output", &format!("{t}\nkeys = 1"), "keys");
    for m in ["insert", "insert-new", "update", "delete"] {
        accepted("db-output", &format!("{t}\nmode = \"{m}\""));
    }
    refused(
        "db-sync",
        &format!("{t}\ninsert-when = \"a\"\nupdate-when = \"a\""),
        "different values",
    );
    refused("db-sync", &format!("{t}\nkeys = 1"), "keys");
    accepted("db-sync", t);
}

#[test]
fn dimension_and_diff() {
    let d = "url = \"u\"\ntable = \"t\"\nkey = \"id\"\nkeys = [\"k\"]";
    accepted("dimension", d);
    for k in [
        "technical-key = \"max\"",
        "technical-key = \"uuid\"",
        "key-from = \"c\"",
    ] {
        accepted("dimension", &format!("{d}\n{k}"));
    }
    refused(
        "dimension",
        &format!("{d}\ntechnical-key = \"x\""),
        "technical-key",
    );
    refused(
        "dimension",
        "url = \"u\"\ntable = \"t\"\nkey = \"i\"",
        "needs `keys`",
    );
    refused("dimension", &format!("{d}\nfields = 1"), "fields");

    let f = "reference = \"a\"\ncompare = \"b\"\nkeys = [\"k\"]";
    accepted(
        "diff",
        &format!("{f}\nkeep = {{ n = \"reference.n\" }}\nalign = true"),
    );
    refused(
        "diff",
        "reference = \"a\"\ncompare = \"b\"\nkeys = []",
        "`keys` is empty",
    );
    refused(
        "diff",
        &format!("{f}\nkeep = {{ n = \"x.n\" }}"),
        "reference.<column>",
    );
    refused("diff", &format!("{f}\nalign = 1"), "`align`");
    refused("diff", &format!("{f}\nvalues = 1"), "values");
}

#[test]
fn kafka() {
    let k = "servers = \"h:9092\"\ntopic = \"t\"";
    accepted(
        "kafka-input",
        &format!("{k}\nfrom = \"latest\"\nmax-rows = 1"),
    );
    refused("kafka-input", &format!("{k}\nfrom = \"x\""), "earliest");
    refused("kafka-input", &format!("{k}\nidle-ms = -1"), "whole number");
    let o = "servers = \"h\"\nmessage = \"m\"";
    accepted("kafka-output", &format!("{o}\ntopic-column = \"c\""));
    refused(
        "kafka-output",
        &format!("{o}\ntopic = \"t\"\ntopic-column = \"c\""),
        "not both",
    );
    refused("kafka-output", o, "needs `topic`");
}

#[test]
fn db_query() {
    let u = "url = \"u\"";
    accepted(
        "db-query",
        &format!("{u}\nquery = \"select 1\"\nkeep-input = false"),
    );
    accepted(
        "db-query",
        &format!("{u}\nexecute = true\nquery-column = \"c\""),
    );
    refused(
        "db-query",
        &format!("{u}\nexecute = 1\nquery = \"q\""),
        "true or false",
    );
    refused(
        "db-query",
        &format!("{u}\nexecute = true\nquery = \"q\"\nquery-column = \"c\""),
        "not both",
    );
    refused(
        "db-query",
        &format!("{u}\nquery-column = \"c\""),
        "only goes with",
    );
    refused("db-query", &format!("{u}\nquery = \" \""), "is empty");
    refused(
        "db-query",
        &format!("{u}\nquery = \"q\"\nread = \"n\""),
        "row count",
    );
    refused(
        "db-query",
        &format!("{u}\nquery = \"q\"\nparams = 1"),
        "params",
    );
    refused(
        "db-query",
        &format!("{u}\nquery = \"q\"\nkeep-input = 1"),
        "keep-input",
    );
}

#[test]
fn sftp_and_run_each() {
    let s = "host = \"h\"\nuser = \"u\"\nsource = \"s\"\nfolder = \"f\"";
    accepted("sftp-upload", &format!("{s}\nmove-to = \"m\""));
    accepted("sftp-upload", &format!("{s}\ndelete-source = true"));
    refused(
        "sftp-upload",
        &format!("{s}\ndelete-source = 1"),
        "true or false",
    );
    refused(
        "sftp-upload",
        &format!("{s}\ndelete-source = true\nmove-to = \"m\""),
        "not both",
    );
    accepted(
        "run-each",
        "file = \"c.toml\"\nparams = { A = \"b\" }\ngroup-size = 2",
    );
    accepted(
        "run-each",
        "file-column = \"f\"\nresults = { total = \"integer\" }",
    );
    refused("run-each", "file = \"c\"\nfile-column = \"f\"", "not both");
    refused("run-each", "file = \"c\"\nparams = 1", "params");
    refused("run-each", "file = \"c\"\ngroup-size = 0", "at least 1");
    refused("run-each", "file = \"c\"\ngroup = 1", "group");
    refused(
        "run-each",
        "file = \"c\"\nresults = { t = \"zz\" }",
        "results.t",
    );
}

#[test]
fn settings_that_only_go_together_or_are_missing() {
    let mongo = "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"";
    let sql = "url = \"sqlite:x.db\"";
    refused("trino-input", "url = \"trino://u@h/c/s\"", "either `query`");
    refused(
        "clickhouse-input",
        "url = \"clickhouse://h/d\"",
        "either `query`",
    );
    refused(
        "clickhouse-output",
        "url = \"clickhouse://h/d\"",
        "`table` is missing",
    );
    refused(
        "firebird-input",
        "url = \"firebird://h/d\"",
        "either `query`",
    );
    refused(
        "firebird-output",
        "url = \"firebird://h/d\"",
        "`table` is missing",
    );
    refused("firebird-output", "table = \"t\"", "`url` is missing");
    refused(
        "cassandra-input",
        "url = \"cassandra://h/k\"",
        "either `query`",
    );
    refused(
        "cassandra-output",
        "url = \"cassandra://h/k\"",
        "`table` is missing",
    );
    refused("cassandra-output", "table = \"t\"", "`url` is missing");
    refused(
        "dynamodb-output",
        "url = \"dynamodb+http://h\"",
        "`table` is missing",
    );
    refused("dynamodb-output", "table = \"t\"", "`url` is missing");
    refused(
        "elasticsearch-input",
        "url = \"http://h\"\nindex = \"i\"\nquery = \"{\"",
        "search API's query",
    );
    refused(
        "db-output",
        &format!("{sql}\ntable = \"t\"\nreplace-by = \"d\"\ntruncate = true"),
        "cannot be used with",
    );
    refused(
        "db-output",
        &format!("{sql}\ntable = \"t\"\nreplace-by = \"d\""),
        "for Snowflake outputs",
    );
    refused(
        "ldap-input",
        "url = \"ldap://h\"\nbase = \"dc=x\"",
        "`attributes` to read",
    );
    refused(
        "ldap-output",
        "url = \"ldap://h\"\ndn = \"dn\"\noperation = \"zap\"",
        "`operation` is one of",
    );
    refused(
        "ldap-output",
        "url = \"ldap://h\"\ndn = \"dn\"\noperation = \"insert\"",
        "`attributes` to write",
    );
    refused("mongodb-input", mongo, "name a `document` column");
    refused(
        "mongodb-input",
        &format!("{mongo}\ncolumns = {{ a = 1 }}"),
        "paths must be text",
    );
    refused("mongodb-output", mongo, "`fields` to write");
    refused(
        "mongodb-output",
        &format!("{mongo}\nfields = [{{ path = \"p\" }}]"),
        "needs a `column`",
    );
    refused(
        "mongodb-output",
        &format!("{mongo}\nfields = [{{ column = \"a\", when = \"never\" }}]"),
        "always, insert or update",
    );
    refused(
        "mongodb-output",
        &format!("{mongo}\nfields = [{{ column = \"a\", nope = 1 }}]"),
        "it takes",
    );
    refused("mongodb-delete", mongo, "`conditions` or `query`");
    refused(
        "mongodb-delete",
        &format!("{mongo}\nconditions = [{{ path = \"a\" }}]"),
        "needs a `path` and an `operator`",
    );
    let cypher = "url = \"neo4j://h\"\nquery = \"RETURN 1\"";
    refused(
        "neo4j-cypher",
        &format!("{cypher}\nparams = [\"a\"]\nparam-types = {{ a = \"blob\" }}"),
        "is not a type",
    );
    refused(
        "neo4j-cypher",
        &format!("{cypher}\nreturns = {{ a = \"blob\" }}"),
        "is not a type",
    );
    refused(
        "neo4j-cypher",
        "url = \"neo4j://h\"\nquery-column = \"q\"\nunwind = \"rows\"",
        "use `query`",
    );
    refused(
        "neo4j-cypher",
        &format!("{cypher}\nkeep-input = true"),
        "goes with `unwind`",
    );
    refused(
        "neo4j-cypher",
        &format!("{cypher}\nkeep-unmatched = 1"),
        "true or false",
    );
    refused(
        "neo4j-cypher",
        &format!("{cypher}\nkeep-unmatched = true"),
        "goes with `returns`",
    );
}
