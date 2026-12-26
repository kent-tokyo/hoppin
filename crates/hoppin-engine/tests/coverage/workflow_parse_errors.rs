//! Every workflow setting that is wrong is refused with a message that says why.

use hoppin_engine::workflow::parse;

fn action(ty: &str, body: &str) -> String {
    format!("[[actions]]\nname = \"a\"\ntype = \"{ty}\"\n{body}\n")
}

fn bad(src: &str, want: &str) {
    match parse(src) {
        Ok(_) => panic!("accepted, wanted `{want}`:\n{src}"),
        Err(e) => assert!(e.contains(want), "`{e}` lacks `{want}`:\n{src}"),
    }
}

fn refused(ty: &str, body: &str, want: &str) {
    bad(&action(ty, body), want);
}

fn accepted(ty: &str, body: &str) {
    let src = action(ty, body);
    if let Err(e) = parse(&src) {
        panic!("{e}:\n{src}");
    }
}

#[test]
fn action_header() {
    bad("[[actions]]\ntype = \"success\"", "needs a `name`");
    bad("[[actions]]\nname = \"a\"", "needs a `type`");
    refused("sucess", "", "did you mean `success`");
    refused("success", "zz = 1", "zz");
    refused("log", "", "needs `text`");
    refused("success", "retries = -1", "whole number");
    refused("success", "parallel = 1", "true or false");
    accepted(
        "success",
        "retries = 2\nretry-wait = 1\nparallel = true\nnote = \"n\"",
    );
}

#[test]
fn child_runs() {
    let f = "file = \"c.toml\"";
    refused("pipeline", &format!("{f}\nwait = 1"), "`wait`");
    refused(
        "pipeline",
        &format!("{f}\nwait = false\ntimeout-ms = \"5\""),
        "requires `wait",
    );
    accepted("pipeline", &format!("{f}\ntimeout-ms = \"5\""));
    refused(
        "pipeline",
        &format!("{f}\nfallback-check = \"x\""),
        "fallback-check",
    );
    refused(
        "pipeline",
        &format!("{f}\nwait = false\noutput-count-variable = \"N\""),
        "requires waiting",
    );
    refused("pipeline", &format!("{f}\nparams = 1"), "params must be");
    accepted(
        "pipeline-each-row",
        &format!("{f}\nrow-params = {{ YM = \"m\" }}"),
    );
    refused(
        "pipeline-each-row",
        &format!("{f}\nrow-params = 1"),
        "row-params",
    );
    accepted("workflow", &format!("{f}\nparams = {{ A = \"b\" }}"));
    accepted("publish-s3", &format!("{f}\nto = \"s3://b/k\""));
    accepted("repeat", &format!("{f}\nmax = 2\nwait = 1\nuntil = \" \""));
    refused("repeat", &format!("{f}\nmax = 0"), "at least 1");
    refused("repeat", &format!("{f}\nwait = -1"), "whole number");
    accepted("end-repeat", "");
}

#[test]
fn sql_and_snowflake() {
    refused("sql", "url = \"u\"", "needs `sql`");
    refused("sql", "url = \"u\"\nsql = \"s\"\nfile = \"f\"", "not both");
    accepted("sql", "url = \"u\"\nfile = \"f\"\nvariables = [\"A\"]");
    refused(
        "sql",
        "url = \"u\"\nsql = \"s\"\nvariables = 1",
        "variables",
    );
    refused(
        "snowflake-warehouse",
        "warehouse = \"w\"\noperation = \"x\"",
        "operation must be",
    );
    refused(
        "snowflake-warehouse",
        "warehouse = \"w\"\noperation = \"resize\"",
        "only for resize",
    );
    accepted(
        "snowflake-warehouse",
        "warehouse = \"w\"\noperation = \"status\"",
    );
    refused(
        "snowflake-replace-staged",
        "file = \"f\"\nmanifest-sha256 = \"zz\"",
        "SHA-256",
    );
    accepted(
        "snowflake-replace-staged",
        "file = \"f\"\nretain-failure = true",
    );
}

#[test]
fn files() {
    accepted("file-exists", "file = \"f\"\nnonempty = true");
    refused("file-fresh", "file = \"f\"\nmax-age = \"zz\"", "");
    accepted("file-fresh", "file = \"f\"\nmax-age = \"${A}\"");
    refused(
        "folder-empty",
        "folder = \"d\"\nregex = \"(\"",
        "invalid `regex`",
    );
    accepted(
        "folder-empty",
        "folder = \"d\"\nregex = \"${R}\"\nsubfolders = true",
    );
    let m = "source = \"s\"\nis = \"equal\"\nvalue = \"1\"";
    refused(
        "file-metrics",
        &format!("{m}\nmetric = \"x\""),
        "count or size",
    );
    refused(
        "file-metrics",
        &format!("{m}\nmetric = \"size\"\nscale = \"x\""),
        "size scale",
    );
    for s in ["bytes", "kbytes", "mbytes", "gbytes"] {
        accepted(
            "file-metrics",
            &format!("{m}\nmetric = \"size\"\nscale = \"{s}\""),
        );
    }
    refused(
        "file-metrics",
        "source = \"s\"\nis = \"contains\"\nvalue = \"1\"\nmetric = \"count\"",
        "unsupported comparison",
    );
    refused(
        "file-metrics",
        &format!("{m}\nmetric = \"count\"\nregex = \"(\""),
        "invalid regex",
    );
    refused(
        "copy-files",
        "files = \"a\"\nto = \"b\"\nif-exists = \"overwrit\"",
        "did you mean",
    );
    refused(
        "copy-files",
        "files = \"a\"\nto = \"b\"\nsubfolders = true\nto-file = true",
        "to-file",
    );
    accepted("copy-files", "files = \"a\"\nto = \"b\"\noverwrite = true");
    accepted("move-files", "files = \"a\"\nto = \"b\"");
    accepted("delete-files", "files = \"a\"");
    accepted("create-folder", "folder = \"d\"");
    accepted("delete-folder", "folder = \"d\"");
    accepted("compare-files", "file = \"a\"\nother = \"b\"");
    accepted("create-file", "file = \"a\"\nfail-if-exists = true");
    accepted("write-file", "file = \"a\"\ntext = \"t\"\nappend = true");
}

#[test]
fn network() {
    let s = "host = \"h\"\nuser = \"u\"\nremote = \"r\"\nlocal = \"l\"";
    accepted("sftp-get", s);
    accepted("sftp-put", &format!("{s}\npassword = \"${{P}}\""));
    refused(
        "sftp-put",
        &format!("{s}\npassword = \"abc\""),
        "variable reference",
    );
    let d = "url = \"u\"\nfile = \"f\"";
    accepted("download", &format!("{d}\nheaders = {{ Accept = \"x\" }}"));
    refused("download", &format!("{d}\nheaders = 1"), "`headers`");
    accepted("notify", "url = \"u\"\ntext = \"t\"");
    refused("check-site", "", "needs `url`");
    refused("check-site", "urls = 1", "`urls` is a list");
    refused(
        "check-site",
        "url = \"u\"\nstatus = \"99\"",
        "HTTP statuses",
    );
    refused("check-site", "url = \"u\"\ncert-days = \"x\"", "cert-days");
    refused("check-site", "url = \"u\"\ntimeout = \"0\"", "timeout");
    accepted(
        "check-site",
        "urls = [\"u\"]\nstatus = \"200, 401\"\ncert-days = \"3\"\ntimeout = \"5\"",
    );
}

#[test]
fn checks() {
    refused("wait", "seconds = -1", "`seconds`");
    refused("set-variables", "values = {}", "needs `values`");
    refused("check", "value = \"1\"", "needs `is`");
    refused("check", "value = \"1\"\nis = \"equl\"", "did you mean");
    refused("check", "value = \"1\"\nis = \"equal\"", "needs `to`");
    refused(
        "check",
        "value = \"1\"\nis = \"equal\"\nto = \"1\"\nas = \"x\"",
        "not known",
    );
    accepted(
        "check",
        "value = \"1\"\nis = \"equal\"\nto = \"1\"\nas = \"number\"",
    );
    refused(
        "row-count",
        "url = \"u\"\ntable = \"t\"\nis = \"contains\"",
        "row count compares",
    );
    refused("row-count", "url = \"u\"", "set `table` or `query`");
    refused(
        "row-count",
        "url = \"u\"\ntable = \"t\"\nto = \"x\"",
        "whole number",
    );
    accepted("row-count", "url = \"u\"\nquery = \"select 1\"");
    refused("check-db", "", "needs `url`");
    refused("check-db", "urls = 1", "`urls` is a list");
    accepted("check-db", "url = \"u\"\nurls = [\"v\"]");
    refused("check-system", "max-cpu = \"zz\"", "");
    accepted("check-system", "max-cpu = \"90\"");
    refused("run-tests", "", "needs `file`");
    refused("run-tests", "files = 1", "`files` is a list");
    accepted("run-tests", "file = \"a\"\nfiles = [\"b\"]");
}

#[test]
fn shell_and_fail() {
    refused("shell", "", "command or program");
    refused(
        "shell",
        "command = \"a\"\nprogram = \"b\"",
        "command or program",
    );
    refused(
        "shell",
        "command = \"a\"\narguments = [\"b\"]",
        "command or program",
    );
    refused("shell", "command = \"a\"\ntimeout = \"zz\"", "");
    refused("shell", "command = \"a\"\nencoding = \"zz\"", "");
    accepted(
        "shell",
        "program = \"p\"\narguments = [\"a\"]\ntimeout = \"${T}\"\nfolder = \"d\"",
    );
    accepted("fail", "message = \"m\"");
    accepted("join", "");
}

#[test]
fn whole_file() {
    let a = action("success", "");
    bad("zz = 1", "zz");
    bad("x = [", "not a valid workflow file");
    bad("format = 2", "needs a newer Hoppin");
    bad("name = \"w\"", "needs [[actions]]");
    bad("actions = [1]", "actions[1] must be a table");
    bad(&format!("keep-failures = 1\n{a}"), "true or false");
    bad(&format!("parameters = 1\n{a}"), "[parameters]");
    bad(&format!("hops = 1\n{a}"), "[[hops]]");
    bad(&format!("hops = [1]\n{a}"), "must be a table");
    bad(&format!("{a}[[hops]]\nzz = 1"), "zz");
    bad(&format!("{a}[[hops]]\nto = \"a\""), "needs `from`");
    bad(
        &format!("{a}[[hops]]\nfrom = \"a\"\nto = \"a\"\nwhen = \"zz\""),
        "zz",
    );
}

#[test]
fn check_table_settings() {
    let base = "url = \"sqlite://x.db\"\ntable = \"t\"";
    refused("check-table", "table = \"t\"", "needs `url`");
    refused("check-table", "url = \"u\"", "`table` or `query`");
    refused(
        "check-table",
        "url = \"u\"\ntable = \"t\"\nquery = \"q\"",
        "`table` or `query`",
    );
    for (rest, want) in [
        ("column = \"at\"", "go together"),
        ("max-age = \"1d\"", "go together"),
        ("column = \"at\"\nmax-age = \"soon\"", "such as"),
        ("min-rows = -1", "number of rows"),
        ("max-rows = \"many\"", "number of rows"),
        ("max-decrease = -5", "percentage"),
        ("max-increase = \"inf\"", "percentage"),
        ("time-zone = \"Tokyo\"", "Asia/Tokyo"),
    ] {
        refused("check-table", &format!("{base}\n{rest}"), want);
    }
    accepted(
        "check-table",
        &format!("{base}\nmin-rows = \"${{MIN}}\"\nmax-decrease = \"30%\""),
    );
}
