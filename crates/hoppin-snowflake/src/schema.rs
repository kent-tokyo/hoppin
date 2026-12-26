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
mod tests {
    use super::*;
    use crate::exec::ExecError;
    use std::collections::VecDeque;

    fn c(s: &str) -> Column {
        Column::parse(s).unwrap()
    }
    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn types_are_normalized_and_sql_injection_is_rejected() {
        for (input, want) in [
            ("int", "NUMBER(38,0)"),
            ("number(12, 3)", "NUMBER(12,3)"),
            ("text", "VARCHAR(16777216)"),
            ("timestamp_tz", "TIMESTAMP_TZ(9)"),
            ("binary", "BINARY(8388608)"),
        ] {
            assert_eq!(canonical_type(input).unwrap(), want);
        }
        for ty in [
            "NUMBER(39,0)",
            "NUMBER(4,5)",
            "VARCHAR(0)",
            "TIME(10)",
            "ARRAY;DROP TABLE X",
            "NUMBER(1) DEFAULT 0",
            "VARCHAR(1)--",
        ] {
            assert!(canonical_type(ty).is_err(), "{ty}");
        }
    }

    #[test]
    fn plans_create_add_and_blocks_mismatched_types() {
        let desired = vec![c("ID=NUMBER(38,0)"), c("氏名=VARCHAR(100)")];
        let create = plan("DB.PUBLIC.SALES", &desired, None).unwrap();
        assert_eq!(
            create.statements,
            [
                "CREATE TABLE \"DB\".\"PUBLIC\".\"SALES\" (\"ID\" NUMBER(38,0), \"氏名\" VARCHAR(100))"
            ]
        );
        let actual = vec![c("ID=NUMBER(38,0)")];
        let add = plan("DB.PUBLIC.SALES", &desired, Some(&actual)).unwrap();
        assert_eq!(
            add.statements,
            ["ALTER TABLE \"DB\".\"PUBLIC\".\"SALES\" ADD COLUMN \"氏名\" VARCHAR(100)"]
        );
        assert!(add.mismatches.is_empty());
        let mismatch = plan("DB.PUBLIC.SALES", &desired, Some(&[c("ID=VARCHAR(20)")])).unwrap();
        assert_eq!(mismatch.mismatches.len(), 1);
        assert!(plan("T", &[c("X=INT"), c("X=INT")], None).is_err());
        assert!(plan("DB..T", &desired, None).is_err());
        let escaped = plan("D.S.T", &[c("名\"前=INT")], None).unwrap();
        assert!(escaped.statements[0].contains("\"名\"\"前\""));
    }

    #[derive(Default)]
    struct Mock {
        rows: VecDeque<Option<Vec<String>>>,
        queries: Vec<String>,
        calls: Vec<String>,
        fail_at: Option<usize>,
    }
    impl Executor for Mock {
        async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
            if self.fail_at == Some(self.calls.len()) {
                return Err(ExecError("denied".into()));
            }
            self.calls.push(sql.into());
            Ok(())
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), ExecError> {
            unreachable!()
        }
        async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
            unreachable!()
        }
        async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
            self.queries.push(sql.into());
            Ok(self.rows.pop_front().unwrap_or(None))
        }
    }

    #[test]
    fn inspection_fails_closed_and_apply_reports_partial_ddl() {
        let desired = vec![c("ID=NUMBER(10,0)"), c("NAME=VARCHAR(40)"), c("X=DATE")];
        let mut session = Mock {
            rows: VecDeque::from([
                Some(vec!["BASE TABLE".into()]),
                Some(vec![r#"["ID","NUMBER(9,0)"]"#.into()]),
            ]),
            ..Mock::default()
        };
        let p = rt()
            .block_on(inspect(&mut session, "DB.PUBLIC.T", &desired))
            .unwrap();
        assert_eq!(p.mismatches.len(), 1);
        assert_eq!(p.statements.len(), 2);
        assert!(rt().block_on(apply(&mut session, &p)).is_err());
        assert!(session.calls.is_empty());
        assert!(
            rt().block_on(inspect(&mut Mock::default(), "T", &desired))
                .is_err()
        );
        let mut view = Mock {
            rows: VecDeque::from([Some(vec!["VIEW".into()])]),
            ..Mock::default()
        };
        assert!(rt().block_on(inspect(&mut view, "T", &desired)).is_err());
        let mut m = Mock {
            fail_at: Some(1),
            ..Mock::default()
        };
        let p = SchemaPlan {
            statements: vec!["first".into(), "second".into()],
            mismatches: vec![],
        };
        assert!(
            rt().block_on(apply(&mut m, &p))
                .unwrap_err()
                .contains("after 1 change(s) applied")
        );
        assert_eq!(m.calls, ["first"]);
    }

    #[test]
    fn live_snowflake_schema_create_add_and_detect_mismatch() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = crate::SnowflakeConfig::from_env().unwrap();
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let table = format!("HOPPIN_SCHEMA_TEST_{}_{suffix:X}", std::process::id());
        struct Cleanup {
            config: crate::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                rt().block_on(async {
                    if let Ok(mut s) = crate::connect(&self.config).await {
                        let _ = s
                            .execute(&format!("DROP TABLE IF EXISTS {}", quote_name(&self.table)))
                            .await;
                    }
                });
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        rt().block_on(async {
            let mut session = crate::connect(&config).await.unwrap();
            let initial = vec![
                c("ID=NUMBER(38,0)"),
                c("名=VARCHAR(200)"),
                c("AT=TIMESTAMP_TZ(9)"),
            ];
            let create = inspect(&mut session, &table, &initial).await.unwrap();
            assert_eq!(create.statements.len(), 1);
            assert_eq!(apply(&mut session, &create).await.unwrap(), 1);
            assert!(
                inspect(&mut session, &table, &initial)
                    .await
                    .unwrap()
                    .statements
                    .is_empty()
            );
            let mut expanded = initial.clone();
            expanded.push(c("DETAILS=VARIANT"));
            let add = inspect(&mut session, &table, &expanded).await.unwrap();
            assert_eq!(add.statements.len(), 1);
            assert_eq!(apply(&mut session, &add).await.unwrap(), 1);
            assert!(
                inspect(&mut session, &table, &expanded)
                    .await
                    .unwrap()
                    .statements
                    .is_empty()
            );
            let mismatch = vec![c("ID=VARCHAR(20)"), c("SHOULD_NOT_EXIST=DATE")];
            let p = inspect(&mut session, &table, &mismatch).await.unwrap();
            assert_eq!(p.mismatches.len(), 1);
            assert!(apply(&mut session, &p).await.is_err());
            let after = inspect(&mut session, &table, &[c("SHOULD_NOT_EXIST=DATE")])
                .await
                .unwrap();
            assert_eq!(after.statements.len(), 1);
        });
    }
}
