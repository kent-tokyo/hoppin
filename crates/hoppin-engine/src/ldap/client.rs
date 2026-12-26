//! The LDAP connection behind the two steps.

use std::collections::HashSet;
use std::time::Duration;

use hoppin_core::data::{DataError, Location, Row, Schema, Value};
use ldap3::adapters::{Adapter, EntriesOnly, PagedResults};
use ldap3::{LdapConn, LdapConnSettings, LdapError, Mod, Scope, SearchEntry, SearchOptions};

use super::{LdapInputOptions, LdapOperation, LdapOutputOptions, values};
use crate::transform::{Outcome, Transform};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest a server may take to answer one request (each entry of a
/// search counts as an answer), so that a dead connection ends the run.
const OPERATION_TIMEOUT: Duration = Duration::from_secs(60);
const NO_SUCH_OBJECT: u32 = 32;

fn connect(url: &str, user: &str, password: &str) -> Result<LdapConn, String> {
    if !(url.starts_with("ldap://") || url.starts_with("ldaps://")) {
        return Err("an LDAP url is written ldap://host:389 or ldaps://host:636".into());
    }
    crate::tls::install_default_provider();
    let settings = LdapConnSettings::new().set_conn_timeout(CONNECT_TIMEOUT);
    let mut conn = LdapConn::with_settings(settings, url)
        .map_err(|e| format!("cannot connect to {}: {e}", hoppin_db::redact_url(url)))?;
    if !user.is_empty() {
        // A login with an empty password would be an anonymous one.
        if password.is_empty() {
            return Err(format!("no password is set for `{user}`"));
        }
        conn.with_timeout(OPERATION_TIMEOUT)
            .simple_bind(user, password)
            .and_then(|r| r.success())
            .map_err(|e| format!("cannot log in as `{user}`: {e}"))?;
    }
    Ok(conn)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The entries of an `ldap-input` search, one row of text per entry; an
/// attribute the entry does not have is empty.
pub fn read(o: &LdapInputOptions) -> Result<Vec<Vec<String>>, String> {
    let scope = match o.scope.as_str() {
        "" | "subtree" => Scope::Subtree,
        "one" => Scope::OneLevel,
        "object" => Scope::Base,
        other => return Err(format!("`scope` is subtree, one or object, not `{other}`")),
    };
    let mut conn = connect(&o.url, &o.user, &o.password)?;
    let names: Vec<&str> = o
        .attributes
        .iter()
        .map(|(_, a)| a.as_str())
        .filter(|a| !a.eq_ignore_ascii_case("dn"))
        .collect();
    // No attribute asked for is written `1.1`; an empty list asks for all.
    let names = if names.is_empty() { vec!["1.1"] } else { names };
    let mut adapters: Vec<Box<dyn Adapter<'_, &str, Vec<&str>>>> =
        vec![Box::new(EntriesOnly::new())];
    if o.page_size > 0 {
        let size = i32::try_from(o.page_size).map_err(|_| "`page-size` is too large")?;
        adapters.push(Box::new(PagedResults::new(size)));
    }
    let clamp = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    conn.with_search_options(
        SearchOptions::new()
            .sizelimit(clamp(o.limit))
            .timelimit(clamp(o.time_limit)),
    );
    let filter = if o.filter.is_empty() {
        "(objectClass=*)".to_string()
    } else if o.filter.starts_with('(') {
        o.filter.clone()
    } else {
        format!("({})", o.filter)
    };
    let fail = |e: LdapError| format!("search of `{}` failed: {e}", o.base);
    let mut stream = conn
        .with_timeout(OPERATION_TIMEOUT)
        .streaming_search_with(adapters, &o.base, scope, &filter, names)
        .map_err(fail)?;
    let mut rows = Vec::new();
    while o.limit == 0 || rows.len() < o.limit {
        let Some(entry) = stream.next().map_err(fail)? else {
            break;
        };
        let entry = SearchEntry::construct(entry);
        let row = o
            .attributes
            .iter()
            .map(|(column, attribute)| {
                if attribute.eq_ignore_ascii_case("dn") {
                    return entry.dn.clone();
                }
                let as_hex = o.hex.contains(column);
                let same = |k: &String| k.eq_ignore_ascii_case(attribute);
                let mut found: Vec<String> = Vec::new();
                // The library puts an attribute under `bin_attrs` when any
                // of its values is not text.
                if let Some((_, v)) = entry.attrs.iter().find(|(k, _)| same(k)) {
                    found.extend(
                        v.iter()
                            .map(|s| if as_hex { hex(s.as_bytes()) } else { s.clone() }),
                    );
                } else if let Some((_, v)) = entry.bin_attrs.iter().find(|(k, _)| same(k)) {
                    found.extend(v.iter().map(|b| {
                        if as_hex {
                            hex(b)
                        } else {
                            String::from_utf8_lossy(b).into_owned()
                        }
                    }));
                }
                found.join(&o.separator)
            })
            .collect();
        rows.push(row);
    }
    let result = stream.result();
    // 4 is "size limit exceeded", which is what `limit` asks for.
    if result.rc != 0 && !(o.limit > 0 && rows.len() >= o.limit) {
        return Err(format!("search of `{}` failed: {result}", o.base));
    }
    Ok(rows)
}

pub struct LdapOutput {
    step: String,
    o: LdapOutputOptions,
    conn: Option<LdapConn>,
    dn: usize,
    new_dn: usize,
    /// Column, attribute, and whether an upsert updates it.
    fields: Vec<(usize, String, bool)>,
}

impl LdapOutput {
    pub fn new(step: &str, o: LdapOutputOptions) -> LdapOutput {
        LdapOutput {
            step: step.to_string(),
            o,
            conn: None,
            dn: 0,
            new_dn: 0,
            fields: Vec::new(),
        }
    }

    fn err(&self, row: Option<u64>, m: String) -> DataError {
        let loc = match row {
            Some(r) => Location::default().with_row(r),
            None => Location::default(),
        };
        DataError::new(loc, format!("step `{}` (ldap-output): {m}", self.step))
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        let text = |i: usize| match &row.values[i] {
            Value::Null => String::new(),
            v => v.to_string(),
        };
        let conn = self.conn.as_mut().ok_or("not connected")?;
        let dn = text(self.dn);
        if dn.is_empty() {
            return Err("the DN is empty".into());
        }
        let separator = &self.o.separator;
        // Attribute names with their values; two columns of one attribute
        // add up.
        let collect = |only_update: bool| {
            let mut out: Vec<(String, HashSet<String>)> = Vec::new();
            for (i, attribute, update) in &self.fields {
                if only_update && !update {
                    continue;
                }
                let found: HashSet<String> = values(&text(*i), separator).into_iter().collect();
                // As in Hop, the later of two columns of one attribute wins
                // (an empty one only when updating); values to remove add up.
                match out.iter_mut().find(|(a, _)| a == attribute) {
                    Some((_, v)) => match self.o.operation {
                        LdapOperation::RemoveAttribute => v.extend(found),
                        LdapOperation::Update => *v = found,
                        _ if found.is_empty() => {}
                        _ => *v = found,
                    },
                    None => out.push((attribute.clone(), found)),
                }
            }
            out
        };
        let present = |list: Vec<(String, HashSet<String>)>| {
            list.into_iter()
                .filter(|(_, v)| !v.is_empty())
                .collect::<Vec<_>>()
        };
        let result = match self.o.operation {
            LdapOperation::Insert => conn
                .with_timeout(OPERATION_TIMEOUT)
                .add(&dn, present(collect(false))),
            LdapOperation::Upsert => {
                let found = conn
                    .with_timeout(OPERATION_TIMEOUT)
                    .search(&dn, Scope::Base, "(objectClass=*)", vec!["1.1"])
                    .map_err(|e| format!("`{dn}`: {e}"))?;
                match found.1.rc {
                    NO_SUCH_OBJECT => conn
                        .with_timeout(OPERATION_TIMEOUT)
                        .add(&dn, present(collect(false))),
                    0 => {
                        let mods: Vec<Mod<String>> = present(collect(true))
                            .into_iter()
                            .map(|(a, v)| Mod::Replace(a, v))
                            .collect();
                        if mods.is_empty() {
                            return Ok(());
                        }
                        conn.with_timeout(OPERATION_TIMEOUT).modify(&dn, mods)
                    }
                    _ => return Err(format!("`{dn}`: {}", found.1)),
                }
            }
            // An empty value replaces the attribute with nothing.
            LdapOperation::Update => conn.with_timeout(OPERATION_TIMEOUT).modify(
                &dn,
                collect(false)
                    .into_iter()
                    .map(|(a, v)| Mod::Replace(a, v))
                    .collect(),
            ),
            LdapOperation::Add => {
                let mods: Vec<Mod<String>> = present(collect(false))
                    .into_iter()
                    .map(|(a, v)| Mod::Add(a, v))
                    .collect();
                if mods.is_empty() {
                    return Ok(());
                }
                conn.with_timeout(OPERATION_TIMEOUT).modify(&dn, mods)
            }
            LdapOperation::RemoveAttribute => conn.with_timeout(OPERATION_TIMEOUT).modify(
                &dn,
                collect(false)
                    .into_iter()
                    .map(|(a, v)| Mod::Delete(a, v))
                    .collect(),
            ),
            LdapOperation::Delete => conn.with_timeout(OPERATION_TIMEOUT).delete(&dn),
            LdapOperation::Rename => {
                let new = text(self.new_dn);
                let (rdn, parent) =
                    split_dn(&new).ok_or_else(|| format!("`{new}` is not a new DN"))?;
                conn.with_timeout(OPERATION_TIMEOUT).modifydn(
                    &dn,
                    rdn,
                    self.o.delete_old_rdn,
                    parent,
                )
            }
        }
        .map_err(|e| format!("`{dn}`: {e}"))?;
        let passed_over = result.rc == NO_SUCH_OBJECT
            && !self.o.fail_if_missing
            && matches!(
                self.o.operation,
                LdapOperation::Update
                    | LdapOperation::Add
                    | LdapOperation::Delete
                    | LdapOperation::RemoveAttribute
            );
        if passed_over {
            return Ok(());
        }
        result
            .success()
            .map(drop)
            .map_err(|e| format!("`{dn}`: {e}"))
    }
}

/// `uid=a,ou=b` as `uid=a` and `ou=b`, at the first comma that is not
/// escaped.
fn split_dn(dn: &str) -> Option<(&str, Option<&str>)> {
    if dn.is_empty() {
        return None;
    }
    let mut escaped = false;
    for (i, c) in dn.char_indices() {
        match c {
            '\\' => escaped = !escaped,
            ',' if !escaped => return Some((&dn[..i], Some(&dn[i + 1..]))),
            _ => escaped = false,
        }
    }
    Some((dn, None))
}

impl Transform for LdapOutput {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let column = |name: &str| {
            input
                .index_of(name)
                .ok_or_else(|| crate::suggest::unknown_column(name, input))
        };
        self.dn = column(&self.o.dn).map_err(|e| self.err(None, format!("dn: {e}")))?;
        if self.o.operation == LdapOperation::Rename {
            self.new_dn =
                column(&self.o.new_dn).map_err(|e| self.err(None, format!("new-dn: {e}")))?;
        }
        self.fields.clear();
        for (name, attribute) in &self.o.attributes {
            let i = column(name).map_err(|e| self.err(None, format!("attributes: {e}")))?;
            self.fields
                .push((i, attribute.clone(), self.o.update.contains(name)));
        }
        self.conn = Some(
            connect(&self.o.url, &self.o.user, &self.o.password).map_err(|e| self.err(None, e))?,
        );
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.write(&row).map_err(|e| self.err(Some(row.row), e))?;
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dn_splits_at_the_first_plain_comma() {
        assert_eq!(split_dn("uid=a,ou=b"), Some(("uid=a", Some("ou=b"))));
        assert_eq!(split_dn(r"cn=a\,b,o=c"), Some((r"cn=a\,b", Some("o=c"))));
        assert_eq!(split_dn("o=c"), Some(("o=c", None)));
        assert_eq!(split_dn(""), None);
    }
}
