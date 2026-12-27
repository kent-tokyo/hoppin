use super::*;

#[test]
fn url_parts() {
    let s = server("firebird://me:p%40ss@db:3051/var/lib/a.fdb").unwrap();
    assert_eq!(
        (s.host.as_str(), s.port, s.database.as_str()),
        ("db", 3051, "/var/lib/a.fdb")
    );
    assert_eq!(s.password, "p@ss");
    assert_eq!(
        server("firebird://h/C:/a.fdb").unwrap().database,
        "C:/a.fdb"
    );
    assert_eq!(
        server("firebird://h/employee").unwrap().database,
        "employee"
    );
    let e = server("firebird://me:secret@/x").unwrap_err();
    assert!(!e.contains("secret"), "{e}");
}
