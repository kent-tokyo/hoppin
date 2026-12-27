//! `mongodb-*`, `ldap-*` and `neo4j-cypher` against real servers.
//!
//! Each test runs only when its address is set: `HOPPIN_TEST_MONGODB_URL`
//! (`mongodb://host:27017`, login `HOPPIN_TEST_MONGODB_USER` /
//! `HOPPIN_TEST_MONGODB_PASSWORD`), `HOPPIN_TEST_LDAP_URL`
//! (`ldap://host:389`, `HOPPIN_TEST_LDAP_USER`, `..._PASSWORD`, `..._BASE`,
//! and `HOPPIN_TEST_LDAPS_URL` with a certificate nobody trusts) and
//! `HOPPIN_TEST_NEO4J_URL` (`neo4j+http://user:password@host:7474`).
//! MongoDB and LDAP need `--features ldap,mongodb`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-nosql-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a pipeline and returns whether it succeeded, and its messages.
fn run(dir: &Path, definition: &str) -> (bool, String) {
    std::fs::write(dir.join("p.toml"), definition).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "p.toml"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), text)
}

fn ok(dir: &Path, definition: &str) {
    let (success, text) = run(dir, definition);
    assert!(success, "{text}");
}

/// A pipeline from `input` steps to `o.csv`, and what it wrote.
fn rows(dir: &Path, input: &str) -> String {
    ok(
        dir,
        &format!("{input}\n[[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n"),
    );
    std::fs::read_to_string(dir.join("o.csv")).unwrap()
}

#[cfg(feature = "mongodb")]
#[test]
fn mongodb_round_trip() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MONGODB_URL") else {
        return;
    };
    let user = std::env::var("HOPPIN_TEST_MONGODB_USER").unwrap_or_default();
    let password = std::env::var("HOPPIN_TEST_MONGODB_PASSWORD").unwrap_or_default();
    let dir = temp("mongodb");
    let at = format!(
        "url = \"{url}\"\nuser = \"{user}\"\npassword = \"{password}\"\ndatabase = \"hoppin\"\ncollection = \"t{}\"",
        std::process::id()
    );
    std::fs::write(
        dir.join("in.csv"),
        "id,name,qty\n1,あい,3\n2,bob,\n3,cy,9\n",
    )
    .unwrap();
    let source = "[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                  [[steps]]\nname = \"c\"\ntype = \"cast\"\ncolumns = { id = \"integer\", qty = \"integer\" }";
    let insert = format!(
        "{source}\n[[steps]]\nname = \"w\"\ntype = \"mongodb-output\"\n{at}\ntruncate = true\n\
         fields = [{{ column = \"id\", path = \"_id\" }}, {{ column = \"name\", path = \"name\" }}, {{ column = \"qty\", path = \"stock.qty\" }}]\n"
    );
    ok(&dir, &insert);
    let read = format!(
        "[[steps]]\nname = \"i\"\ntype = \"mongodb-input\"\n{at}\nquery = '{{_id: {{$gte: 1}}}}'\n\
         columns = {{ id = \"_id\", name = \"name\", qty = \"stock.qty\" }}"
    );
    assert_eq!(rows(&dir, &read), "id,name,qty\n1,あい,3\n2,bob,\n3,cy,9\n");

    // The row of a refused document is named.
    let (success, text) = run(&dir, &insert.replace("truncate = true\n", ""));
    assert!(!success && text.contains("row 2: step `w`"), "{text}");
    assert!(text.contains("duplicate key"), "{text}");
    assert!(!text.contains("InsertManyError"), "{text}");

    ok(
        &dir,
        &format!(
            "{source}\n[[steps]]\nname = \"w\"\ntype = \"mongodb-output\"\n{at}\nupdate = true\n\
             fields = [{{ column = \"id\", path = \"_id\", match = true }}, {{ column = \"qty\", path = \"stock.qty\", operator = \"$inc\" }}]\n"
        ),
    );
    assert_eq!(
        rows(&dir, &read),
        "id,name,qty\n1,あい,6\n2,bob,\n3,cy,18\n"
    );
    std::fs::write(dir.join("in.csv"), "id,name,qty\n1,x,0\n3,x,0\n").unwrap();
    ok(
        &dir,
        &format!(
            "{source}\n[[steps]]\nname = \"w\"\ntype = \"mongodb-delete\"\n{at}\n\
             conditions = [{{ path = \"_id\", operator = \"=\", column = \"id\" }}]\n"
        ),
    );
    assert_eq!(rows(&dir, &read), "id,name,qty\n2,bob,\n");

    let wrong = read.replace(&format!("password = \"{password}\""), "password = \"no\"");
    if !user.is_empty() {
        let (success, text) = run(
            &dir,
            &format!("{wrong}\n[[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n"),
        );
        assert!(!success && text.contains("cannot log in"), "{text}");
    }
}

#[cfg(feature = "mongodb")]
#[test]
fn a_server_step_names_itself_once() {
    let dir = temp("names");
    let (success, text) = run(
        &dir,
        "[[steps]]\nname = \"i\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
         [[steps]]\nname = \"w\"\ntype = \"mongodb-output\"\nurl = \"mongodb://127.0.0.1:1\"\n\
         database = \"d\"\ncollection = \"c\"\nfields = [{ column = \"none\", path = \"x\" }]\n",
    );
    assert!(!success, "{text}");
    assert_eq!(text.matches("step `w`").count(), 1, "{text}");
}

#[cfg(feature = "ldap")]
#[test]
fn ldap_round_trip() {
    let Ok(url) = std::env::var("HOPPIN_TEST_LDAP_URL") else {
        return;
    };
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let (user, password) = (
        var("HOPPIN_TEST_LDAP_USER"),
        var("HOPPIN_TEST_LDAP_PASSWORD"),
    );
    let ou = format!(
        "ou=t{},{}",
        std::process::id(),
        var("HOPPIN_TEST_LDAP_BASE")
    );
    let dir = temp("ldap");
    let at = format!("url = \"{url}\"\nuser = \"{user}\"\npassword = \"{password}\"");
    let write = |operation: &str, csv: &str, attributes: &str| {
        std::fs::write(dir.join("in.csv"), csv).unwrap();
        format!(
            "[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"w\"\ntype = \"ldap-output\"\n{at}\noperation = \"{operation}\"\n\
             dn = \"dn\"\nattributes = {{ {attributes} }}\n"
        )
    };
    let all = "cls = \"objectClass\", cn = \"cn\", sn = \"sn\", mail = \"mail\"";
    ok(
        &dir,
        &write(
            "insert",
            &format!("dn,cls,ou\n\"{ou}\",organizationalUnit,\n"),
            "cls = \"objectClass\"",
        ),
    );
    let people = format!(
        "dn,cls,cn,sn,mail\n\"uid=a,{ou}\",inetOrgPerson,あい,A,a@x.jp;b@x.jp\n\
         \"uid=b,{ou}\",inetOrgPerson,Bob,B,\n"
    );
    ok(&dir, &write("insert", &people, all));
    let read = format!(
        "[[steps]]\nname = \"i\"\ntype = \"ldap-input\"\n{at}\nbase = \"{ou}\"\n\
         filter = \"objectClass=person\"\npage-size = 1\n\
         attributes = {{ dn = \"dn\", cn = \"cn\", mail = \"mail\" }}"
    );
    let text = rows(&dir, &read);
    // The values of an attribute have no order in LDAP.
    assert!(
        text.contains("あい,a@x.jp;b@x.jp\n") || text.contains("あい,b@x.jp;a@x.jp\n"),
        "{text}"
    );
    assert!(text.contains("Bob,\n"), "{text}");

    let (success, text) = run(&dir, &write("insert", &people, all));
    assert!(!success && text.contains("entryAlreadyExists"), "{text}");

    let gone = format!("dn\n\"uid=a,{ou}\"\n\"uid=b,{ou}\"\n\"uid=none,{ou}\"\n");
    ok(&dir, &write("delete", &gone, ""));
    assert_eq!(rows(&dir, &read), "dn,cn,mail\n");
    ok(&dir, &write("delete", &format!("dn\n\"{ou}\"\n"), ""));

    // A certificate that cannot be checked is an error, not a crash.
    if let Ok(ldaps) = std::env::var("HOPPIN_TEST_LDAPS_URL") {
        let (success, text) = run(
            &dir,
            &format!(
                "{}\n[[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n",
                read.replace(&url, &ldaps)
            ),
        );
        assert!(!success && text.contains("cannot connect"), "{text}");
        assert!(!text.contains("panicked"), "{text}");
    }
}

#[test]
fn neo4j_round_trip() {
    let Ok(url) = std::env::var("HOPPIN_TEST_NEO4J_URL") else {
        return;
    };
    let dir = temp("neo4j");
    let label = format!("T{}", std::process::id());
    std::fs::write(dir.join("in.csv"), "id,name\n1,あい\n2,bob\n").unwrap();
    let step = |query: &str, more: &str| {
        format!(
            "[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"q\"\ntype = \"neo4j-cypher\"\nurl = \"{url}\"\n\
             query = \"{query}\"\n{more}\n"
        )
    };
    ok(
        &dir,
        &step(
            &format!("MERGE (n:{label} {{id: $id}}) SET n.name = $name"),
            "params = { id = \"id\", name = \"name\" }",
        ),
    );
    let text = rows(
        &dir,
        &step(
            &format!("MATCH (n:{label} {{id: $id}}) RETURN n.name AS found"),
            "params = { id = \"id\" }\nreturns = { found = \"string\" }",
        ),
    );
    assert_eq!(text, "id,name,found\n1,あい,あい\n2,bob,bob\n");
    let (success, text) = run(&dir, &step("RETRN 1", ""));
    assert!(!success && text.contains("SyntaxError"), "{text}");
    ok(&dir, &step(&format!("MATCH (n:{label}) DELETE n"), ""));
}
