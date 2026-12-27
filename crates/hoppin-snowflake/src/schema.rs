//! Inspect and plan non-destructive changes to a Snowflake table schema.
use crate::exec::Executor;
use crate::replace::{quote_ident, quote_name, quote_str};

/// A quoted Snowflake column name and a validated type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: String,
}

impl Column {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (name, ty) = text.split_once('=').ok_or("column must be NAME=TYPE")?;
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("column name must not be empty or contain control characters".into());
        }
        Ok(Self {
            name: name.into(),
            ty: canonical_type(ty)?,
        })
    }
}

/// Normalize a deliberately limited set of Snowflake types; never interpolate
/// arbitrary SQL from a schema declaration.
pub fn canonical_type(value: &str) -> Result<String, String> {
    let ty: String = value
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .flat_map(char::to_uppercase)
        .collect();
    let type_error = || format!("unsupported or invalid Snowflake type {value:?}");
    let (base, args) = if let Some((base, rest)) = ty.split_once('(') {
        (base, Some(rest.strip_suffix(')').ok_or_else(type_error)?))
    } else {
        (ty.as_str(), None)
    };
    let ints = || -> Result<Vec<u32>, String> {
        args.ok_or_else(type_error)?
            .split(',')
            .map(|s| {
                if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(type_error());
                }
                s.parse().map_err(|_| type_error())
            })
            .collect()
    };
    match (base, args) {
        ("NUMBER" | "DECIMAL" | "NUMERIC", None)
        | ("INT" | "INTEGER" | "BIGINT" | "SMALLINT", None) => Ok("NUMBER(38,0)".into()),
        ("NUMBER" | "DECIMAL" | "NUMERIC", Some(_)) => {
            let p = ints()?;
            let (precision, scale) = match p.as_slice() {
                [p] => (*p, 0),
                [p, s] => (*p, *s),
                _ => return Err(type_error()),
            };
            if !(1..=38).contains(&precision) || scale > precision || scale > 37 {
                return Err(type_error());
            }
            Ok(format!("NUMBER({precision},{scale})"))
        }
        ("VARCHAR" | "TEXT" | "STRING", None) => Ok("VARCHAR(16777216)".into()),
        ("VARCHAR" | "TEXT" | "STRING", Some(_)) => {
            let p = ints()?;
            match p.as_slice() {
                [n] if (1..=134217728).contains(n) => Ok(format!("VARCHAR({n})")),
                _ => Err(type_error()),
            }
        }
        ("BINARY" | "VARBINARY", None) => Ok("BINARY(8388608)".into()),
        ("BINARY" | "VARBINARY", Some(_)) => {
            let p = ints()?;
            match p.as_slice() {
                [n] if (1..=67108864).contains(n) => Ok(format!("BINARY({n})")),
                _ => Err(type_error()),
            }
        }
        ("TIME" | "TIMESTAMP_NTZ" | "TIMESTAMP_LTZ" | "TIMESTAMP_TZ", _) => {
            let precision = match args {
                None => 9,
                Some(_) => match ints()?.as_slice() {
                    [n] if *n <= 9 => *n,
                    _ => return Err(type_error()),
                },
            };
            Ok(format!("{base}({precision})"))
        }
        ("FLOAT" | "DOUBLE" | "REAL", None) => Ok("FLOAT".into()),
        ("BOOLEAN" | "DATE" | "VARIANT" | "OBJECT" | "ARRAY", None) => Ok(base.into()),
        _ => Err(type_error()),
    }
}

fn table_parts(table: &str) -> Result<Vec<&str>, String> {
    let parts: Vec<_> = table.split('.').collect();
    if !(1..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|p| p.is_empty() || p.chars().any(char::is_control))
    {
        return Err("table must be TABLE, SCHEMA.TABLE or DB.SCHEMA.TABLE".into());
    }
    Ok(parts)
}

/// Find the exact table in INFORMATION_SCHEMA. A view or temporary table is
/// not treated as a permanent table to modify.
pub fn table_kind_query(table: &str) -> Result<String, String> {
    let parts = table_parts(table)?;
    let (db, schema, name) = match parts.as_slice() {
        [t] => (None, None, *t),
        [s, t] => (None, Some(*s), *t),
        [d, s, t] => (Some(*d), Some(*s), *t),
        _ => unreachable!(),
    };
    Ok(format!(
        "SELECT TABLE_TYPE FROM {}INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {}",
        db.map_or(String::new(), |d| format!("{}.", quote_ident(d))),
        schema.map_or("CURRENT_SCHEMA()".to_string(), quote_str),
        quote_str(name)
    ))
}

/// A plan never changes or drops existing columns. Type mismatches block all
/// execution, including otherwise safe column additions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaPlan {
    pub statements: Vec<String>,
    pub mismatches: Vec<String>,
}

pub fn plan(
    table: &str,
    desired: &[Column],
    actual: Option<&[Column]>,
) -> Result<SchemaPlan, String> {
    table_parts(table)?;
    if desired.is_empty() {
        return Err("at least one --column is required".into());
    }
    let mut seen = std::collections::HashSet::new();
    for col in desired {
        if col.name.is_empty() || col.name.chars().any(char::is_control) || !seen.insert(&col.name)
        {
            return Err(format!("empty, invalid or duplicate column {:?}", col.name));
        }
        if canonical_type(&col.ty)? != col.ty {
            return Err(format!("column {:?} has a noncanonical type", col.name));
        }
    }
    let target = quote_name(table);
    let mut result = SchemaPlan {
        statements: Vec::new(),
        mismatches: Vec::new(),
    };
    let Some(actual) = actual else {
        let definitions = desired
            .iter()
            .map(|c| format!("{} {}", quote_ident(&c.name), c.ty))
            .collect::<Vec<_>>()
            .join(", ");
        result
            .statements
            .push(format!("CREATE TABLE {target} ({definitions})"));
        return Ok(result);
    };
    for col in desired {
        match actual.iter().find(|a| a.name == col.name) {
            None => result.statements.push(format!(
                "ALTER TABLE {target} ADD COLUMN {} {}",
                quote_ident(&col.name),
                col.ty
            )),
            Some(found) if canonical_type(&found.ty).ok().as_deref() != Some(&col.ty) => {
                result.mismatches.push(format!(
                    "column {:?}: target type {}, requested {}",
                    col.name, found.ty, col.ty
                ))
            }
            _ => {}
        }
    }
    Ok(result)
}

/// Inspect the live table and compute the schema plan. Failure to read
/// metadata is an error, never interpreted as an absent table.
pub async fn inspect<E: Executor>(
    session: &mut E,
    table: &str,
    desired: &[Column],
) -> Result<SchemaPlan, String> {
    // Validate declarations before issuing any SQL.
    plan(table, desired, None)?;
    let actual = actual_columns(session, table).await?;
    plan(table, desired, actual.as_deref())
}

/// The columns of the live table, `None` when it does not exist.
pub async fn actual_columns<E: Executor>(
    session: &mut E,
    table: &str,
) -> Result<Option<Vec<Column>>, String> {
    let kinds = session
        .query_strings(&table_kind_query(table)?)
        .await
        .map_err(|e| format!("cannot inspect table {table}: {e}"))?
        .ok_or("executor cannot read table metadata")?;
    let exists = match kinds.as_slice() {
        [] => false,
        [kind] if kind == "BASE TABLE" => true,
        [kind] => return Err(format!("{table} is {kind}, not a permanent base table")),
        _ => return Err(format!("{table}: ambiguous table metadata")),
    };
    if !exists {
        return Ok(None);
    }
    let sql = format!(
        "DESCRIBE TABLE {} ->> SELECT TO_JSON(ARRAY_CONSTRUCT(\"name\", \"type\")) FROM $1",
        quote_name(table)
    );
    let rows = session
        .query_strings(&sql)
        .await
        .map_err(|e| format!("cannot describe table {table}: {e}"))?
        .ok_or("executor cannot describe table")?;
    if rows.is_empty() {
        return Err(format!("table {table} returned no columns"));
    }
    let actual = rows
        .iter()
        .map(|row| {
            let [name, ty]: [String; 2] =
                serde_json::from_str(row).map_err(|e| format!("invalid column metadata: {e}"))?;
            Ok(Column { name, ty })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Some(actual))
}

/// Execute only a mismatch-free plan. Snowflake DDL commits individually, so
/// an error reports how many preceding statements were already applied.
pub async fn apply<E: Executor>(session: &mut E, plan: &SchemaPlan) -> Result<usize, String> {
    if !plan.mismatches.is_empty() {
        return Err("type mismatches must be resolved before applying schema changes".into());
    }
    for (i, sql) in plan.statements.iter().enumerate() {
        session.execute(sql).await.map_err(|e| {
            format!(
                "schema change {} failed after {i} change(s) applied: {e}",
                i + 1
            )
        })?;
    }
    Ok(plan.statements.len())
}

#[cfg(test)]
#[path = "../tests/unit/schema_tests.rs"]
mod tests;
