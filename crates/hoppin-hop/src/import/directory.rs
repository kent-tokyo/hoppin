//! Hop's LDAP Input and LDAP Output.

use hoppin_engine::definition::{StepDef, StepKind};
use hoppin_engine::ldap::{LdapInputOptions, LdapOperation, LdapOutputOptions};

use super::context::DbCtx;
use super::finish::hop_type;
use crate::model::Step;
use crate::xml::Element;

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).map(str::trim).filter(|t| !t.is_empty())
}

fn yes(e: &Element, name: &str) -> bool {
    matches!(txt(e, name), Some("Y" | "y" | "true"))
}

/// The address, login and password of a transform. A password written in
/// the pipeline is not copied into the definition.
fn login(e: &Element, note: &mut impl FnMut(String)) -> Result<(String, String, String), String> {
    let host = txt(e, "host").ok_or("no LDAP host is set")?;
    let scheme = match txt(e, "protocol").unwrap_or("LDAP") {
        "LDAP" => "ldap",
        "LDAP SSL" => "ldaps",
        other => return Err(format!("the {other} protocol is not supported yet")),
    };
    if yes(e, "useCertificate") || yes(e, "trustAllCertificates") {
        note("the server's certificate is checked against the system's certificates".into());
    }
    let port = txt(e, "port").map_or_else(String::new, |p| format!(":{p}"));
    let url = format!("{scheme}://{host}{port}");
    if !yes(e, "useauthentication") {
        return Ok((url, String::new(), String::new()));
    }
    let user = txt(e, "username").ok_or("no LDAP user is set")?.to_string();
    let password = match txt(e, "password") {
        Some(p) if p.starts_with("${") && p.ends_with('}') => p.to_string(),
        _ => {
            note("the LDAP password is not written to the file; set LDAP_PASSWORD".into());
            "${LDAP_PASSWORD}".into()
        }
    };
    Ok((url, user, password))
}

fn separator(e: &Element, note: &mut impl FnMut(String)) -> String {
    let separator = e.text_of("multivaluedseparator").unwrap_or(";");
    if separator.chars().any(|c| "\\^$.|?*+()[]{}".contains(c)) {
        note("Hop reads the value separator as a pattern; Hoppin as plain text".into());
    }
    separator.to_string()
}

fn number(e: &Element, name: &str) -> Result<usize, String> {
    match txt(e, name) {
        None => Ok(0),
        Some(n) => n
            .parse::<i64>()
            .map(|n| usize::try_from(n).unwrap_or(0))
            .map_err(|_| format!("`{name}` is `{n}`, not a number")),
    }
}

fn fields(e: &Element) -> Vec<&Element> {
    e.child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default()
}

pub(super) fn input(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "dynamicsearch") || yes(e, "dynamicfilter") {
        return Err("takes the search base or filter from a field; not supported yet".into());
    }
    if yes(e, "rownum") {
        return Err("adds a row number; not supported yet".into());
    }
    let (url, user, password) = login(e, &mut note)?;
    let separator = separator(e, &mut note);
    let (mut attributes, mut hex, mut casts) = (Vec::new(), Vec::new(), Vec::new());
    for f in fields(e) {
        let attribute = txt(f, "attribute").ok_or("a field without an attribute")?;
        let name = txt(f, "name").unwrap_or(attribute);
        if yes(f, "repeat") {
            return Err(format!(
                "field {name} repeats the value above; not supported yet"
            ));
        }
        if yes(f, "sorted_key") {
            note("the server is not asked to sort; add a `sort` step if the order matters".into());
        }
        if !matches!(txt(f, "trim_type"), None | Some("none")) {
            note(format!("{name} is not trimmed"));
        }
        let kind = txt(f, "type").unwrap_or("String");
        if kind == "Binary" || txt(f, "attribute_fetch_as") == Some("binary") {
            hex.push(name.to_string());
            if kind != "String" {
                note(format!("{name} is given as hexadecimal text"));
            }
        } else if kind != "String" {
            let ty = hop_type(kind, txt(f, "length"), txt(f, "precision"))
                .ok_or_else(|| format!("field {name} is a {kind}; not supported yet"))?;
            if txt(f, "format").is_some() {
                note(format!("{name}: the format is not used"));
            }
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(&ty)?,
            ));
        }
        attributes.push((name.to_string(), attribute.to_string()));
    }
    if attributes.is_empty() {
        return Err("no field is listed".into());
    }
    let mut steps = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::LdapInput(Box::new(LdapInputOptions {
            url,
            user,
            password,
            base: txt(e, "searchbase").ok_or("no search base is set")?.into(),
            filter: txt(e, "filterstring").unwrap_or("").into(),
            scope: match txt(e, "searchScope").unwrap_or("subtree") {
                "subtree" => "subtree",
                "onelevel" => "one",
                "object" => "object",
                other => return Err(format!("unknown search scope `{other}`")),
            }
            .into(),
            attributes,
            hex,
            separator,
            page_size: if yes(e, "usepaging") {
                number(e, "pagesize")?
            } else {
                0
            },
            limit: number(e, "limit")?,
            time_limit: number(e, "timelimit")?,
        })),
        note: None,
    }];
    if !casts.is_empty() {
        steps.push(StepDef {
            name: format!("{} (types)", s.name),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(steps)
}

pub(super) fn output(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if !db.fed.contains(&s.name) {
        return Err("has no rows to write".into());
    }
    let operation = match txt(e, "operationType").unwrap_or("insert") {
        "remove_attribute" => LdapOperation::RemoveAttribute,
        other => {
            LdapOperation::parse(other).ok_or_else(|| format!("unknown operation `{other}`"))?
        }
    };
    let (url, user, password) = login(e, &mut note)?;
    let separator = separator(e, &mut note);
    let rename = operation == LdapOperation::Rename;
    let (mut attributes, mut update) = (Vec::new(), Vec::new());
    if !rename && operation != LdapOperation::Delete {
        for f in fields(e) {
            let column = txt(f, "field").ok_or("a field without a column")?;
            let attribute = txt(f, "name").ok_or("a field without an attribute")?;
            if yes(f, "update") && operation == LdapOperation::Upsert {
                update.push(column.to_string());
            }
            if attributes.iter().any(|(c, _)| c == column) {
                return Err(format!(
                    "column {column} fills two attributes; not supported yet"
                ));
            }
            attributes.push((column.to_string(), attribute.to_string()));
        }
        if attributes.is_empty() {
            return Err("no field is listed".into());
        }
    }
    let column = |tag: &str| {
        txt(e, tag)
            .map(str::to_string)
            .ok_or_else(|| format!("`{tag}` is not set"))
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::LdapOutput(Box::new(LdapOutputOptions {
            url,
            user,
            password,
            operation,
            dn: column(if rename {
                "oldDnFieldName"
            } else {
                "dnFieldName"
            })?,
            new_dn: if rename {
                column("newDnFieldName")?
            } else {
                String::new()
            },
            attributes,
            update,
            separator,
            delete_old_rdn: rename && yes(e, "deleteRDN"),
            fail_if_missing: yes(e, "failIfNotExist"),
        })),
        note: None,
    }])
}
