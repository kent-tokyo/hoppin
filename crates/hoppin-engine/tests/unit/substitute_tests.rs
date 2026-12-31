//! Substitution reaches every kind of step without losing a setting.

use super::*;

/// With nothing to replace, the step is written back as it was read; with a
/// marker on every text, the marker shows up in what is written.
#[test]
fn substitution_keeps_every_setting() {
    let db = "url = \"sqlite:x.db\"";
    let format = "file = \"f\"\ncolumns = [\"a\"]";
    let cases: Vec<(&str, String)> = vec![
        ("fixed-width-input", "file = \"f\"\nfields = [{ name = \"a\", width = 1 }]".into()),
        ("dbf-input", format!("{format}\nencoding = \"utf-8\"")),
        ("avro-input", format.into()),
        ("avro-output", "file = \"f\"".into()),
        ("access-input", format!("{format}\ntable = \"t\"\npassword = \"p\"")),
        ("arrow-input", format.into()),
        ("regex-input", "file = \"f\"\npattern = \"(?<a>.)\"\nencoding = \"utf-8\"".into()),
        ("spss-input", format!("{format}\nencoding = \"utf-8\"")),
        ("stata-input", format!("{format}\nencoding = \"utf-8\"")),
        ("shapefile-input", format!("{format}\nencoding = \"utf-8\"")),
        ("sas-input", format!("{format}\nencoding = \"utf-8\"")),
        ("geojson-input", format.into()),
        ("geopackage-input", format!("{format}\ntable = \"t\"")),
        ("ltsv-input", format!("{format}\nencoding = \"utf-8\"")),
        ("ltsv-output", "file = \"f\"".into()),
        ("dbf-output", "file = \"f\"".into()),
        ("ods-output", "file = \"f\"".into()),
        ("mask", "columns = [{ column = \"a\", pattern = \"x\", prefix = \"p\", suffix = \"s\" }]".into()),
        ("db-sync", format!("{db}\ntable = \"t\"\nkeys = [\"id\"]\nflag = \"f\"\ninsert-when = \"a\"\nupdate-when = \"b\"\ndelete-when = \"c\"")),
        ("group-by", "group = [\"a\"]\naggregates = { n = \"count()\" }\nmemory = \"1GB\"".into()),
        ("lookup", "from = \"a\"\nkeys = [\"id\"]\nvalues = [\"v\"]".into()),
        ("pivot", "group = [\"g\"]\nkey = \"k\"\ncolumns = [{ name = \"n\", key = \"x\", value = \"v\", aggregate = \"sum\" }]\nmemory = \"1GB\"".into()),
        ("db-lookup", format!("{db}\ntable = \"t\"\nkeys = {{ a = \"b\" }}\nvalues = {{ v = \"w\" }}\ndefaults = {{ w = \"0\" }}")),
        ("kafka-input", "servers = \"h:9092\"\ntopic = \"t\"".into()),
        ("kafka-output", "servers = \"h:9092\"\ntopic = \"t\"\nmessage = \"m\"".into()),
        ("ldap-input", "url = \"ldap://h\"\nuser = \"u\"\npassword = \"p\"\nbase = \"dc=x\"\nfilter = \"(a=b)\"\nattributes = { n = \"cn\" }".into()),
        ("ldap-output", "url = \"ldap://h\"\ndn = \"dn\"\nattributes = { n = \"cn\" }".into()),
    ];
    let mut failed = Vec::new();
    for (ty, body) in &cases {
        let text = format!("[[steps]]\nname = \"s\"\ntype = \"{ty}\"\n{body}\n");
        let def = match crate::definition::parse(&text) {
            Ok(def) => def,
            Err(e) => {
                failed.push(format!("{ty}: {e}"));
                continue;
            }
        };
        let kind = &def.steps[0].kind;
        let same = map_text(kind, &mut |t| t.to_string());
        if format!("{same:?}") != format!("{kind:?}") {
            failed.push(format!("{ty}: {kind:?}\n    became {same:?}"));
        }
        let marked = map_text(kind, &mut |t| format!("{t}§"));
        if !format!("{marked:?}").contains('§') {
            failed.push(format!("{ty}: no text was offered for substitution"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
