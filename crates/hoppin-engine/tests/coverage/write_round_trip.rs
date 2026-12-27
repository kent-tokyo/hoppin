//! A definition written back to TOML reads as the same definition.

use hoppin_engine::definition::parse;

fn source(ty: &str, body: &str) -> String {
    format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n")
}

fn round_trip(ty: &str, body: &str) {
    let text = source(ty, body);
    let first = parse(&text).unwrap_or_else(|e| panic!("{ty}: {e}\n{body}"));
    let written = first.to_toml();
    let again = parse(&written).unwrap_or_else(|e| panic!("{ty}: {e}\n{written}"));
    assert_eq!(again.to_toml(), written, "{ty}");
}

#[test]
fn databases_and_services() {
    let db = "url = \"sqlite:x.db\"";
    for (ty, body) in [
        (
            "rest-input",
            "url = \"https://x\"\nmethod = \"POST\"\nbody = \"{}\"\npath = \"a.b\"\nheaders = { A = \"b\" }\ncolumns = [\"a\"]\nnext = \"n\"\ncursor-param = \"c\"\nmax-pages = 3",
        ),
        (
            "rest-input",
            "url = \"https://x\"\npage-param = \"p\"\npage-start = 2",
        ),
        (
            "db-input",
            &format!(
                "{db}\ntable = \"t\"\nincremental = \"updated\"\nincremental-key = [\"id\"]\nlookback = \"1d\""
            ),
        ),
        ("db-input", &format!("{db}\nquery = \"select 1\"")),
        (
            "db-output",
            &format!("{db}\ntable = \"t\"\ntruncate = true\nmin-rows = 1"),
        ),
        (
            "db-output",
            &format!("{db}\ntable = \"t\"\nmode = \"upsert\"\nkeys = [\"id\"]"),
        ),
        (
            "db-sync",
            &format!(
                "{db}\ntable = \"t\"\nkeys = [\"id\"]\nflag = \"f\"\ninsert-when = \"a\"\nupdate-when = \"b\"\ndelete-when = \"c\""
            ),
        ),
        (
            "dimension",
            &format!(
                "{db}\ntable = \"d\"\nkey = \"k\"\nkeys = {{ id = \"id\" }}\nfields = {{ name = \"name\" }}\nupdate = [\"x\"]\nupdate-all = [\"y\"]\ntechnical-key = \"max\"\noutput = \"sk\"\nversion = \"v\"\ndate = \"day\""
            ),
        ),
        (
            "dimension",
            &format!(
                "{db}\ntable = \"d\"\nkey = \"k\"\nkeys = [\"id\"]\ntechnical-key = \"uuid\"\noutput = \"sk\""
            ),
        ),
        (
            "diff",
            "keys = [\"id\"]\nreference = \"a\"\ncompare = \"b\"\nvalues = [\"a\"]\nflag = \"f\"\nchanges = \"c\"\nalign = true\nmemory = \"1GB\"",
        ),
        (
            "db-query",
            &format!("{db}\nquery = \"select ?\"\nparams = [\"id\"]\nkeep-input = true"),
        ),
        (
            "db-query",
            &format!("{db}\nquery-column = \"sql\"\nexecute = true"),
        ),
        (
            "kafka-input",
            "servers = \"h:9092\"\ntopic = \"t\"\nfrom = \"latest\"\nidle-ms = 10\nmax-ms = 20\nmax-rows = 30",
        ),
        (
            "kafka-output",
            "servers = \"h:9092\"\ntopic = \"t\"\nkey = \"k\"\nmessage = \"m\"",
        ),
        (
            "kafka-output",
            "servers = \"h:9092\"\ntopic-column = \"t\"\nmessage = \"m\"",
        ),
        (
            "clickhouse-input",
            "url = \"clickhouse://u:p@h:8123/d\"\ntable = \"t\"",
        ),
        (
            "clickhouse-input",
            "url = \"clickhouse://u:p@h:8123/d\"\nquery = \"select 1\"",
        ),
        (
            "clickhouse-output",
            "url = \"clickhouse://u:p@h:8123/d\"\ntable = \"t\"",
        ),
        (
            "firebird-input",
            "url = \"firebird://u:p@h/d\"\ntable = \"t\"",
        ),
        (
            "firebird-output",
            "url = \"firebird://u:p@h/d\"\ntable = \"t\"",
        ),
        (
            "cassandra-input",
            "url = \"cassandra://h/ks\"\nquery = \"select 1\"",
        ),
        (
            "cassandra-output",
            "url = \"cassandra://h/ks\"\ntable = \"t\"",
        ),
        (
            "dynamodb-input",
            "url = \"dynamodb+http://localhost:8000\"\ntable = \"t\"",
        ),
        (
            "dynamodb-output",
            "url = \"dynamodb+http://localhost:8000\"\ntable = \"t\"",
        ),
        (
            "elasticsearch-input",
            "url = \"http://h:9200\"\nindex = \"i\"\nquery = '{\"match_all\": {}}'\ncolumns = [\"a\"]",
        ),
        (
            "elasticsearch-output",
            "url = \"http://h:9200\"\nindex = \"i\"\nid-column = \"id\"",
        ),
        (
            "trino-input",
            "url = \"trino://u@h:8080/c/s\"\ntable = \"t\"",
        ),
        (
            "trino-input",
            "url = \"trino://u@h:8080/c/s\"\nquery = \"select 1\"",
        ),
        (
            "ldap-input",
            "url = \"ldap://h\"\nuser = \"u\"\npassword = \"${P}\"\nbase = \"dc=x\"\nfilter = \"(a=b)\"\nscope = \"one\"\nattributes = { n = \"cn\" }\nhex = [\"n\"]\nseparator = \"|\"\npage-size = 5\nlimit = 6\ntime-limit = 7",
        ),
        (
            "ldap-output",
            "url = \"ldap://h\"\ndn = \"dn\"\nattributes = { n = \"cn\" }\noperation = \"update\"\nupdate = [\"n\"]\nfail-if-missing = true",
        ),
        (
            "ldap-output",
            "url = \"ldap://h\"\ndn = \"dn\"\noperation = \"rename\"\nnew-dn = \"n\"\ndelete-old-rdn = true",
        ),
        (
            "mongodb-input",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\nuser = \"u\"\npassword = \"p\"\nauth-database = \"a\"\nquery = \"{}\"\nprojection = \"{}\"\ncolumns = { n = \"a.b\" }\ndocument = \"doc\"",
        ),
        (
            "mongodb-output",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\ntruncate = true\nupdate = true\nupsert = true\nmulti = true\nbatch-size = 2\nfields = [{ column = \"id\", path = \"p\", match = true, operator = \"$set\", when = \"insert\", json = true, null = true }]",
        ),
        (
            "mongodb-delete",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\nconditions = [{ path = \"a\", operator = \"=\", column = \"x\" }]",
        ),
        (
            "mongodb-delete",
            "url = \"mongodb://h\"\ndatabase = \"d\"\ncollection = \"c\"\nquery = \"{}\"",
        ),
        (
            "http",
            "url = \"https://x\"\nmethod = \"POST\"\nheaders = { A = \"b\" }\nheader-columns = { X = \"c\" }\nparams = { q = \"c\" }\nresult = \"r\"\nstatus = \"s\"\ntime = \"t\"\nresponse-headers = \"h\"\nconnect-timeout-ms = 1\nread-timeout-ms = 2\nno-retry = true\nfail-on-error = true\nhide-endpoint = true",
        ),
        (
            "http",
            "url-column = \"u\"\nmethod-column = \"m\"\nbody-column = \"b\"",
        ),
        (
            "sftp-upload",
            "host = \"h\"\nuser = \"u\"\npassword = \"p\"\nsource = \"s\"\nfolder = \"f\"\nname-column = \"n\"\nmove-to = \"m\"",
        ),
        (
            "sftp-upload",
            "host = \"h\"\nport = \"2222\"\nuser = \"u\"\nsource = \"s\"\nfolder = \"f\"\ndelete-source = true",
        ),
        (
            "run-each",
            "file = \"c.toml\"\nparams = { A = \"x\" }\nvalues = { B = \"y\" }\nresult = \"r\"\nerrors = \"e\"\nmessage = \"m\"\ngroup = [\"g\"]\nresults = { total = \"integer\" }",
        ),
        ("run-each", "file-column = \"f\"\ngroup-size = 10"),
    ] {
        round_trip(ty, body);
    }
}
