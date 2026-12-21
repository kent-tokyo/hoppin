//! Snowflake connection, using the `snowflake-connector-rs` driver.
//!
//! Settings come from environment variables so that secrets never live in a
//! job file or the repository:
//!
//! | Variable | Meaning |
//! |---|---|
//! | `HOPPIN_SNOWFLAKE_ACCOUNT` | account identifier, e.g. `myorg-myaccount` |
//! | `HOPPIN_SNOWFLAKE_USER` | user name |
//! | `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH` | key-pair auth: PKCS#8 PEM file (recommended) |
//! | `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PASSPHRASE` | passphrase of an encrypted key |
//! | `HOPPIN_SNOWFLAKE_PASSWORD` | password auth (interactive use; MFA may apply) |
//! | `HOPPIN_SNOWFLAKE_OAUTH_TOKEN` | OAuth access token |
//! | `HOPPIN_SNOWFLAKE_ROLE`, `_WAREHOUSE`, `_DATABASE`, `_SCHEMA` | session defaults |

use std::fmt;
use std::time::Duration;

use snowflake_connector_rs::{
    AuthConfig, Client, ClientConfig, KeyPairConfig, QueryConfig, Session, SessionConfig, Statement,
};

use crate::exec::{ExecError, Executor};

/// How to authenticate.
#[derive(Clone, PartialEq, Eq)]
pub enum Auth {
    /// Key-pair (JWT): PEM text and optional passphrase.
    KeyPair {
        pem: String,
        passphrase: Option<String>,
    },
    Password(String),
    OAuth(String),
}

impl fmt::Debug for Auth {
    // Never print secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Auth::KeyPair { .. } => "KeyPair(…)",
            Auth::Password(_) => "Password(…)",
            Auth::OAuth(_) => "OAuth(…)",
        })
    }
}

/// Connection settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnowflakeConfig {
    pub account: String,
    pub user: String,
    pub auth: Auth,
    pub role: Option<String>,
    pub warehouse: Option<String>,
    pub database: Option<String>,
    pub schema: Option<String>,
    /// Longest wait for one statement.
    pub query_timeout: Duration,
}

/// Error reading the connection settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

const PREFIX: &str = "HOPPIN_SNOWFLAKE_";

impl SnowflakeConfig {
    /// Read settings from `HOPPIN_SNOWFLAKE_*` environment variables.
    pub fn from_env() -> Result<SnowflakeConfig, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok(), |p| std::fs::read_to_string(p))
    }

    /// Read settings through `get` (variable lookup) and `read_file` (for the
    /// key file). Separate from [`from_env`](Self::from_env) for testing.
    pub fn from_lookup(
        get: impl Fn(&str) -> Option<String>,
        read_file: impl Fn(&str) -> std::io::Result<String>,
    ) -> Result<SnowflakeConfig, ConfigError> {
        let var = |name: &str| {
            get(&format!("{PREFIX}{name}"))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let required =
            |name: &str| var(name).ok_or_else(|| ConfigError(format!("{PREFIX}{name} is not set")));
        let auth = if let Some(path) = var("PRIVATE_KEY_PATH") {
            let pem = read_file(&path).map_err(|e| {
                ConfigError(format!(
                    "cannot read {PREFIX}PRIVATE_KEY_PATH ({path}): {e}"
                ))
            })?;
            Auth::KeyPair {
                pem,
                passphrase: get(&format!("{PREFIX}PRIVATE_KEY_PASSPHRASE")),
            }
        } else if let Some(t) = var("OAUTH_TOKEN") {
            Auth::OAuth(t)
        } else if let Some(p) = get(&format!("{PREFIX}PASSWORD")).filter(|p| !p.is_empty()) {
            Auth::Password(p)
        } else {
            return Err(ConfigError(format!(
                "no Snowflake credentials: set {PREFIX}PRIVATE_KEY_PATH (recommended), \
                 {PREFIX}OAUTH_TOKEN or {PREFIX}PASSWORD"
            )));
        };
        Ok(SnowflakeConfig {
            account: required("ACCOUNT")?,
            user: required("USER")?,
            auth,
            role: var("ROLE"),
            warehouse: var("WAREHOUSE"),
            database: var("DATABASE"),
            schema: var("SCHEMA"),
            query_timeout: Duration::from_secs(
                var("QUERY_TIMEOUT_SECS")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(600),
            ),
        })
    }
}

/// One Snowflake session; runs a plan's statements in order.
pub struct SnowflakeSession {
    // Keeps the client (and its connection pool) alive with the session.
    _client: Client,
    session: Session,
}

/// Open a session.
pub async fn connect(config: &SnowflakeConfig) -> Result<SnowflakeSession, ExecError> {
    let auth = match &config.auth {
        Auth::KeyPair { pem, passphrase } => AuthConfig::key_pair(match passphrase {
            Some(p) => KeyPairConfig::from_encrypted_pem(pem.clone(), p.as_bytes().to_vec()),
            None => KeyPairConfig::from_pem(pem.clone()),
        }),
        Auth::Password(p) => AuthConfig::password(p.clone()),
        Auth::OAuth(t) => AuthConfig::oauth(t.clone()),
    };
    let mut session_config = SessionConfig::new();
    if let Some(v) = &config.role {
        session_config = session_config.with_role(v.clone());
    }
    if let Some(v) = &config.warehouse {
        session_config = session_config.with_warehouse(v.clone());
    }
    if let Some(v) = &config.database {
        session_config = session_config.with_database(v.clone());
    }
    if let Some(v) = &config.schema {
        session_config = session_config.with_schema(v.clone());
    }
    let client = Client::new(
        ClientConfig::new(config.user.clone(), config.account.clone(), auth)
            .with_session(session_config)
            .with_query(QueryConfig::new().with_query_response_timeout(config.query_timeout)),
    )
    .map_err(driver_error)?;
    let session = client.create_session().await.map_err(driver_error)?;
    Ok(SnowflakeSession {
        _client: client,
        session,
    })
}

/// A COPY report could not be produced. The ID is available after Snowflake
/// accepts the statement, including when its result cannot be decoded.
#[derive(Debug)]
pub struct QueryReportError {
    pub query_id: Option<String>,
    pub error: ExecError,
}

impl std::fmt::Display for QueryReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for QueryReportError {}

/// Stream query partitions into a Hoppin sink without collecting the full result.
impl SnowflakeSession {
    pub async fn copy_query(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
    ) -> Result<u64, ExecError> {
        self.copy_query_incremental(sql, sink, &[]).await
    }

    /// Stream a result and return its Snowflake query ID.
    pub async fn copy_query_with_id(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
    ) -> Result<(u64, String), QueryReportError> {
        self.copy_query_impl(sql, sink, &[]).await
    }

    /// Fetch rows while preserving types needed for checkpoint comparison.
    pub async fn copy_query_incremental(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
        checkpoint_columns: &[String],
    ) -> Result<u64, ExecError> {
        self.copy_query_impl(sql, sink, checkpoint_columns)
            .await
            .map(|(count, _)| count)
            .map_err(|report| report.error)
    }

    async fn copy_query_impl(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
        checkpoint_columns: &[String],
    ) -> Result<(u64, String), QueryReportError> {
        use hoppin_core::data::{DataType, Field, Row, Schema};
        use snowflake_connector_rs::ColumnType;

        let mut cursor =
            self.session
                .query(sql.to_string())
                .await
                .map_err(|error| QueryReportError {
                    query_id: error.query_id().map(str::to_owned),
                    error: driver_error(error),
                })?;
        let query_id = cursor.query_id().to_string();
        let result = async {
        let metadata = cursor.schema().columns();
        for name in checkpoint_columns {
            let column = metadata.iter().find(|c| c.name() == name)
                .ok_or_else(|| ExecError(format!("checkpoint column {name:?} not in result; Snowflake column names are case-sensitive")))?;
            if !matches!(
                column.ty(),
                ColumnType::Fixed { .. }
                    | ColumnType::Text { .. }
                    | ColumnType::Date
                    | ColumnType::TimestampNtz { .. }
            ) {
                return Err(ExecError(format!(
                    "checkpoint column {name:?} has unsupported Snowflake type {}; use NUMBER, VARCHAR, DATE or TIMESTAMP_NTZ",
                    column.ty()
                )));
            }
        }
        let selected: Vec<bool> = metadata
            .iter()
            .map(|c| checkpoint_columns.iter().any(|name| name == c.name()))
            .collect();
        let fields = cursor
            .schema()
            .columns()
            .iter()
            .map(|column| {
                let ty = match column.ty() {
                    ColumnType::Boolean => DataType::Boolean,
                    ColumnType::Real => DataType::Float,
                    ColumnType::Date if checkpoint_columns.iter().any(|n| n == column.name()) => {
                        DataType::Date
                    }
                    ColumnType::TimestampNtz { .. }
                        if checkpoint_columns.iter().any(|n| n == column.name()) =>
                    {
                        DataType::Timestamp
                    }
                    ColumnType::Fixed {
                        precision, scale, ..
                    } => DataType::Decimal {
                        precision: precision.unwrap_or(38),
                        scale: scale.unwrap_or(0),
                    },
                    _ => DataType::String,
                };
                Field {
                    name: column.name().to_string(),
                    ty,
                    nullable: column.is_nullable(),
                }
            })
            .collect();
        sink.begin(&Schema::new(fields))
            .map_err(|e| ExecError(e.to_string()))?;
        let mut count = 0u64;
        while let Some(table) = cursor.next_table().await.map_err(driver_error)? {
            for row in table.dynamic_rows().map_err(driver_error)? {
                let row = row.map_err(driver_error)?;
                let values = row
                    .into_parts()
                    .1
                    .into_vec()
                    .into_iter()
                    .zip(&selected)
                    .map(|(value, selected)| {
                        if *selected {
                            checkpoint_value(value)
                        } else {
                            query_value(value)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                count += 1;
                if let Some(reason) = sink
                    .write(&Row { row: count, values })
                    .map_err(|e| ExecError(e.to_string()))?
                {
                    return Err(ExecError(format!("query row {count} rejected: {reason}")));
                }
            }
        }
        sink.finish().map_err(|e| ExecError(e.to_string()))?;
        Ok(count)
        }.await;
        match result {
            Ok(count) => Ok((count, query_id)),
            Err(error) => Err(QueryReportError {
                query_id: Some(query_id),
                error,
            }),
        }
    }
}

fn checkpoint_value(
    value: snowflake_connector_rs::CellValue,
) -> Result<hoppin_core::data::Value, ExecError> {
    use hoppin_core::data::Value;
    use snowflake_connector_rs::CellValue;
    match value {
        CellValue::Date(date) => {
            let text = date.format("%Y-%m-%d").to_string();
            hoppin_core::date::parse_date(&text)
                .map(Value::Date)
                .ok_or_else(|| ExecError(format!("checkpoint date {text:?} is out of range")))
        }
        CellValue::TimestampNtz(timestamp) => {
            let text = timestamp.format("%Y-%m-%d %H:%M:%S%.f").to_string();
            hoppin_core::date::parse_timestamp(&text)
                .map(Value::Timestamp)
                .ok_or_else(|| ExecError(format!("checkpoint timestamp {text:?} is out of range")))
        }
        value => query_value(value),
    }
}

fn query_value(
    value: snowflake_connector_rs::CellValue,
) -> Result<hoppin_core::data::Value, ExecError> {
    use hoppin_core::data::Value;
    use snowflake_connector_rs::CellValue;
    Ok(match value {
        CellValue::Null => Value::Null,
        CellValue::Boolean(v) => Value::Bool(v),
        CellValue::Integer(v) => Value::Decimal(v.to_string()),
        CellValue::Decimal(v) => Value::Decimal(v.raw().to_string()),
        CellValue::Float(v) => Value::Float(v),
        CellValue::String(v) => Value::Text(v),
        CellValue::Date(v) => Value::Text(v.format("%Y-%m-%d").to_string()),
        CellValue::Time(v) => Value::Text(v.format("%H:%M:%S%.f").to_string()),
        CellValue::TimestampNtz(v) => Value::Text(v.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
        CellValue::TimestampLtz(v) => Value::Text(v.to_rfc3339()),
        CellValue::TimestampTz(v) => Value::Text(v.to_rfc3339()),
        CellValue::Json(v) => Value::Text(v.to_string()),
        CellValue::Binary(v) => {
            Value::Text(v.as_bytes().iter().map(|b| format!("{b:02X}")).collect())
        }
        CellValue::Vector(_) => return Err(ExecError("Snowflake VECTOR is not supported".into())),
        _ => return Err(ExecError("unsupported Snowflake value".into())),
    })
}

fn driver_error(e: snowflake_connector_rs::Error) -> ExecError {
    ExecError(e.to_string())
}

impl Executor for SnowflakeSession {
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
        self.session
            .query(sql.to_string())
            .await
            .map(|_| ())
            .map_err(driver_error)
    }

    async fn execute_bound(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
    ) -> Result<(), ExecError> {
        let mut stmt = Statement::new_positional(sql.to_string());
        for b in binds {
            stmt = stmt.bind(b);
        }
        self.session
            .query(stmt)
            .await
            .map(|_| ())
            .map_err(driver_error)
    }

    async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
        let rows: Vec<(i64,)> = self
            .session
            .query_as::<(i64,), _>(sql.to_string())
            .await
            .map_err(driver_error)?
            .collect()
            .await
            .map_err(driver_error)?;
        rows.first()
            .map(|r| r.0)
            .ok_or_else(|| ExecError(format!("no row returned by: {sql}")))
    }

    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        let rows: Vec<(String,)> = self
            .session
            .query_as::<(String,), _>(sql.to_string())
            .await
            .map_err(driver_error)?
            .collect()
            .await
            .map_err(driver_error)?;
        Ok(Some(rows.into_iter().map(|r| r.0).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (format!("{PREFIX}{k}"), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn no_file(_: &str) -> std::io::Result<String> {
        Err(std::io::Error::other("missing"))
    }

    #[test]
    fn key_pair_is_preferred() {
        let c = SnowflakeConfig::from_lookup(
            lookup(&[
                ("ACCOUNT", "org-acct"),
                ("USER", "LOADER"),
                ("PRIVATE_KEY_PATH", "/keys/rsa.p8"),
                ("PASSWORD", "pw"),
                ("WAREHOUSE", "WH"),
            ]),
            |p| Ok(format!("PEM from {p}")),
        )
        .unwrap();
        assert_eq!(
            c.auth,
            Auth::KeyPair {
                pem: "PEM from /keys/rsa.p8".into(),
                passphrase: None
            }
        );
        assert_eq!(c.warehouse.as_deref(), Some("WH"));
        assert_eq!(c.role, None);
        assert_eq!(c.query_timeout, Duration::from_secs(600));
    }

    #[test]
    fn password_and_errors() {
        let c = SnowflakeConfig::from_lookup(
            lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PASSWORD", " p w ")]),
            no_file,
        )
        .unwrap();
        // Passwords are taken as-is (no trimming).
        assert_eq!(c.auth, Auth::Password(" p w ".into()));

        let e = SnowflakeConfig::from_lookup(lookup(&[("ACCOUNT", "a"), ("USER", "u")]), no_file)
            .unwrap_err();
        assert!(e.0.contains("PRIVATE_KEY_PATH"));

        let e =
            SnowflakeConfig::from_lookup(lookup(&[("USER", "u"), ("OAUTH_TOKEN", "t")]), no_file)
                .unwrap_err();
        assert!(e.0.contains("ACCOUNT"));

        let e = SnowflakeConfig::from_lookup(
            lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PRIVATE_KEY_PATH", "/x")]),
            no_file,
        )
        .unwrap_err();
        assert!(e.0.contains("/x"));
    }

    #[test]
    fn debug_hides_secrets() {
        let a = Auth::Password("hunter2".into());
        assert!(!format!("{a:?}").contains("hunter2"));
        let c = SnowflakeConfig::from_lookup(
            lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("OAUTH_TOKEN", "tok123")]),
            no_file,
        )
        .unwrap();
        assert!(!format!("{c:?}").contains("tok123"));
    }
}
