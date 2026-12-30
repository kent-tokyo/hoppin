//! Creating a target table like a source table (`hoppin db copy --create`),
//! across databases: types are mapped so that values keep their precision
//! and CJK text its length.

use hoppin_core::data::{DataType, Schema};
use hoppin_core::sql::{ColumnType, Dialect};

/// A source column for [`create_table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColumnType,
    /// The source database's type name (`varchar`, `boolean`, `jsonb`, ...).
    pub declared: String,
    /// Character length of `VARCHAR(n)` / `CHAR(n)` columns.
    pub length: Option<u32>,
    pub nullable: bool,
}

impl ColumnDef {
    /// Columns of a query result (no lengths, all nullable).
    pub fn from_schema(schema: &Schema) -> Vec<ColumnDef> {
        schema
            .fields
            .iter()
            .map(|f| ColumnDef {
                name: f.name.clone(),
                ty: match f.ty {
                    DataType::Integer => ColumnType::Integer,
                    DataType::Decimal { .. } => ColumnType::Decimal {
                        precision: None,
                        scale: None,
                    },
                    DataType::Float => ColumnType::Float,
                    DataType::Date => ColumnType::Date,
                    DataType::Timestamp => ColumnType::Timestamp { fraction: None },
                    DataType::Boolean | DataType::String => ColumnType::Other,
                },
                declared: if f.ty == DataType::Boolean {
                    "boolean".into()
                } else {
                    String::new()
                },
                length: None,
                nullable: true,
            })
            .collect()
    }
}

/// `CREATE TABLE` for `table` in dialect `d` with `columns`; `keys` (if
/// any) become the primary key.
pub fn create_table(d: Dialect, table: &str, columns: &[ColumnDef], keys: &[String]) -> String {
    let defs: Vec<String> = columns
        .iter()
        .map(|c| {
            let is_key = keys.contains(&c.name);
            let not_null = if !c.nullable || is_key {
                " NOT NULL"
            } else {
                ""
            };
            format!(
                "{} {}{not_null}",
                d.quote_ident(&c.name),
                sql_type(d, c, is_key)
            )
        })
        .collect();
    let mut body = defs.join(",\n  ");
    if !keys.is_empty() {
        let k: Vec<String> = keys.iter().map(|k| d.quote_ident(k)).collect();
        body.push_str(&format!(",\n  PRIMARY KEY ({})", k.join(", ")));
    }
    let tail = if d.is_mysql_family() {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
    format!("CREATE TABLE {} (\n  {body}\n){tail}", d.quote_name(table))
}

fn sql_type(d: Dialect, c: &ColumnDef, is_key: bool) -> String {
    if d == Dialect::SqlServer {
        return sqlserver_type(c, is_key);
    }
    if d == Dialect::Oracle {
        return oracle_type(c);
    }
    let my = d.is_mysql_family();
    let lower = c.declared.to_ascii_lowercase();
    match c.ty {
        ColumnType::Integer => if d == Dialect::Sqlite {
            "INTEGER"
        } else {
            "BIGINT"
        }
        .into(),
        ColumnType::Decimal { precision, scale } => match (precision, scale) {
            (Some(p), s) if !my || p <= 65 => format!("NUMERIC({p},{})", s.unwrap_or(0)),
            // Unlimited (PostgreSQL NUMERIC): MySQL's widest.
            _ if my => "DECIMAL(65,30)".into(),
            _ => "NUMERIC".into(),
        },
        ColumnType::Float => match d {
            Dialect::Postgres => "DOUBLE PRECISION",
            Dialect::Sqlite => "REAL",
            _ => "DOUBLE",
        }
        .into(),
        ColumnType::Date => "DATE".into(),
        ColumnType::Timestamp { .. } => if my { "DATETIME(6)" } else { "TIMESTAMP" }.into(),
        ColumnType::Other if lower.starts_with("bool") || lower == "tinyint(1)" => "BOOLEAN".into(),
        ColumnType::Other | ColumnType::TextTime { .. } => match c.length {
            Some(n)
                if !lower.contains("var") && (lower.starts_with("char") || lower == "bpchar") =>
            {
                format!("CHAR({n})")
            }
            Some(n) => format!("VARCHAR({n})"),
            // MySQL cannot index TEXT without a length.
            None if my && is_key => "VARCHAR(255)".into(),
            None if my => "LONGTEXT".into(),
            None => "TEXT".into(),
        },
    }
}

/// SQL Server types: text is always `nvarchar` (Unicode whatever the
/// collation), decimals keep their precision up to 38.
fn sqlserver_type(c: &ColumnDef, is_key: bool) -> String {
    let lower = c.declared.to_ascii_lowercase();
    match c.ty {
        ColumnType::Integer => "BIGINT".into(),
        ColumnType::Decimal { precision, scale } => match (precision, scale) {
            (Some(p), s) if p <= 38 => format!("DECIMAL({p},{})", s.unwrap_or(0)),
            (Some(_), Some(s)) => format!("DECIMAL(38,{})", s.min(38)),
            _ => "DECIMAL(38,10)".into(),
        },
        ColumnType::Float => "FLOAT".into(),
        ColumnType::Date => "DATE".into(),
        ColumnType::Timestamp { .. } => "DATETIME2(6)".into(),
        ColumnType::Other
            if lower.starts_with("bool") || lower == "tinyint(1)" || lower == "bit" =>
        {
            "BIT".into()
        }
        ColumnType::Other | ColumnType::TextTime { .. } => match c.length {
            Some(n)
                if n <= 4000
                    && !lower.contains("var")
                    && (lower.starts_with("char")
                        || lower.starts_with("nchar")
                        || lower == "bpchar") =>
            {
                format!("NCHAR({n})")
            }
            Some(n) if n <= 4000 => format!("NVARCHAR({n})"),
            // An index key is at most 1,700 bytes.
            _ if is_key => "NVARCHAR(450)".into(),
            _ => "NVARCHAR(MAX)".into(),
        },
    }
}

/// Oracle types: lengths in characters (a Japanese character is 3 bytes
/// in AL32UTF8), `NUMBER(p,s)` for decimals and integers.
fn oracle_type(c: &ColumnDef) -> String {
    let lower = c.declared.to_ascii_lowercase();
    match c.ty {
        ColumnType::Integer => "NUMBER(19)".into(),
        ColumnType::Decimal { precision, scale } => match (precision, scale) {
            (Some(p), s) if p <= 38 => format!("NUMBER({p},{})", s.unwrap_or(0)),
            _ => "NUMBER".into(),
        },
        ColumnType::Float => "BINARY_DOUBLE".into(),
        ColumnType::Date => "DATE".into(),
        ColumnType::Timestamp { .. } => "TIMESTAMP(6)".into(),
        ColumnType::Other
            if lower.starts_with("bool") || lower == "tinyint(1)" || lower == "bit" =>
        {
            "NUMBER(1)".into()
        }
        ColumnType::Other | ColumnType::TextTime { .. } => match c.length {
            Some(n)
                if n <= 2000
                    && !lower.contains("var")
                    && (lower.starts_with("char")
                        || lower.starts_with("nchar")
                        || lower == "bpchar") =>
            {
                format!("CHAR({n} CHAR)")
            }
            Some(n) if n <= 4000 => format!("VARCHAR2({n} CHAR)"),
            _ => "CLOB".into(),
        },
    }
}

#[cfg(test)]
#[path = "../tests/unit/create_tests.rs"]
mod tests;
