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
//! | `HOPPIN_SNOWFLAKE_PRIVATE_KEY` | the key's PEM text instead of a file |
//! | `HOPPIN_SNOWFLAKE_TOKEN` | programmatic access token |
//! | `HOPPIN_SNOWFLAKE_MFA_PASSCODE` | MFA code, with a password |
//! | `HOPPIN_SNOWFLAKE_HOST` | host name, for PrivateLink |
//! | `HOPPIN_SNOWFLAKE_QUERY_TAG` | query tag (default `hoppin`) |
//!
//! A URL `snowflake://NAME` reads `HOPPIN_SNOWFLAKE_NAME_…` instead.

use std::fmt;
use std::time::Duration;

use snowflake_connector_rs::{
    AuthConfig, Client, ClientConfig, EndpointConfig, ErrorKind, KeyPairConfig, PasswordConfig,
    QueryConfig, Session, SessionConfig, Statement,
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
    /// Programmatic access token, sent where the password goes.
    AccessToken(String),
}

impl fmt::Debug for Auth {
    // Never print secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Auth::KeyPair { .. } => "KeyPair(…)",
            Auth::Password(_) => "Password(…)",
            Auth::OAuth(_) => "OAuth(…)",
            Auth::AccessToken(_) => "AccessToken(…)",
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
    /// MFA passcode to send with a password.
    pub mfa_passcode: Option<String>,
    /// Host to connect to instead of `ACCOUNT.snowflakecomputing.com`.
    pub host: Option<String>,
    /// Set as the session's `QUERY_TAG`, to find Hoppin's statements in the
    /// query history.
    pub query_tag: String,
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

/// Whether `url` names a Snowflake connection (`snowflake://` or
/// `snowflake://NAME`).
pub fn is_url(url: &str) -> bool {
    url.starts_with("snowflake://")
}

/// The connection name in a Snowflake URL: `None` for `snowflake://`.
fn connection_name(url: &str) -> Result<Option<String>, ConfigError> {
    let name = url
        .strip_prefix("snowflake://")
        .ok_or_else(|| ConfigError("not a snowflake:// URL".into()))?
        .trim_end_matches('/');
    if name.is_empty() {
        return Ok(None);
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(ConfigError(
            "a Snowflake URL is snowflake:// or snowflake://NAME (letters, digits and _); \
             the account and the credentials come from environment variables"
                .into(),
        ));
    }
    Ok(Some(name.to_ascii_uppercase()))
}

impl SnowflakeConfig {
    /// Read settings from `HOPPIN_SNOWFLAKE_*` environment variables, or
    /// those of the connection named by `HOPPIN_SNOWFLAKE_CONNECTION`.
    pub fn from_env() -> Result<SnowflakeConfig, ConfigError> {
        let name = std::env::var(format!("{PREFIX}CONNECTION")).unwrap_or_default();
        Self::from_url(&format!("snowflake://{}", name.trim()))
    }

    /// The connection `name`, or the default one ([`from_env`](Self::from_env))
    /// when there is no name.
    pub fn from_connection(name: Option<&str>) -> Result<SnowflakeConfig, ConfigError> {
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => Self::from_url(&format!("snowflake://{name}")),
            None => Self::from_env(),
        }
    }

    /// Read the settings of the connection a `snowflake://` URL names.
    pub fn from_url(url: &str) -> Result<SnowflakeConfig, ConfigError> {
        Self::from_named(
            connection_name(url)?.as_deref(),
            |k| std::env::var(k).ok(),
            |p| std::fs::read_to_string(p),
        )
    }

    /// Read settings through `get` (variable lookup) and `read_file` (for the
    /// key file). Separate from [`from_env`](Self::from_env) for testing.
    pub fn from_lookup(
        get: impl Fn(&str) -> Option<String>,
        read_file: impl Fn(&str) -> std::io::Result<String>,
    ) -> Result<SnowflakeConfig, ConfigError> {
        Self::from_named(None, get, read_file)
    }

    /// [`from_lookup`](Self::from_lookup) for the connection `name`, whose
    /// variables are `HOPPIN_SNOWFLAKE_<name>_*`. A named connection takes
    /// nothing from the unnamed one.
    pub fn from_named(
        name: Option<&str>,
        get: impl Fn(&str) -> Option<String>,
        read_file: impl Fn(&str) -> std::io::Result<String>,
    ) -> Result<SnowflakeConfig, ConfigError> {
        let prefix = match name {
            Some(name) => format!("{PREFIX}{}_", name.to_ascii_uppercase()),
            None => PREFIX.to_string(),
        };
        let raw = |key: &str| get(&format!("{prefix}{key}"));
        let var = |name: &str| {
            raw(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let required =
            |name: &str| var(name).ok_or_else(|| ConfigError(format!("{prefix}{name} is not set")));
        let auth = if let Some(path) = var("PRIVATE_KEY_PATH") {
            let pem = read_file(&path).map_err(|e| {
                ConfigError(format!(
                    "cannot read {prefix}PRIVATE_KEY_PATH ({path}): {e}"
                ))
            })?;
            Auth::KeyPair {
                pem,
                passphrase: raw("PRIVATE_KEY_PASSPHRASE"),
            }
        } else if let Some(pem) = var("PRIVATE_KEY") {
            Auth::KeyPair {
                // Some secret stores keep the line breaks as `\n`.
                pem: pem.replace("\\n", "\n"),
                passphrase: raw("PRIVATE_KEY_PASSPHRASE"),
            }
        } else if let Some(t) = var("TOKEN") {
            Auth::AccessToken(t)
        } else if let Some(t) = var("OAUTH_TOKEN") {
            Auth::OAuth(t)
        } else if let Some(p) = raw("PASSWORD").filter(|p| !p.is_empty()) {
            Auth::Password(p)
        } else {
            return Err(ConfigError(format!(
                "no Snowflake credentials: set {prefix}PRIVATE_KEY_PATH (recommended), \
                 {prefix}PRIVATE_KEY, {prefix}TOKEN, {prefix}OAUTH_TOKEN or {prefix}PASSWORD"
            )));
        };
        let host = var("HOST");
        if let Some(h) = &host
            && !h
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
        {
            return Err(ConfigError(format!(
                "{prefix}HOST is a host name such as org-account.privatelink.snowflakecomputing.com"
            )));
        }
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
            mfa_passcode: var("MFA_PASSCODE"),
            host,
            query_tag: var("QUERY_TAG").unwrap_or_else(|| "hoppin".into()),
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
        Auth::Password(p) => {
            let password = PasswordConfig::new(p.clone());
            AuthConfig::password(match &config.mfa_passcode {
                Some(code) => password.with_passcode(code.clone()),
                None => password,
            })
        }
        Auth::AccessToken(t) => AuthConfig::password(t.clone()),
        Auth::OAuth(t) => AuthConfig::oauth(t.clone()),
    };
    let mut session_config = SessionConfig::new().with_session_parameter(
        "QUERY_TAG",
        serde_json::Value::String(config.query_tag.clone()),
    );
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
    let mut client_config = ClientConfig::new(config.user.clone(), config.account.clone(), auth)
        .with_session(session_config)
        .with_query(QueryConfig::new().with_query_response_timeout(config.query_timeout));
    if let Some(host) = &config.host {
        let url = url::Url::parse(&format!("https://{host}"))
            .map_err(|e| ExecError(format!("invalid Snowflake host {host:?}: {e}")))?;
        client_config = client_config.with_endpoint(EndpointConfig::custom_base_url(url));
    }
    let client = Client::new(client_config).map_err(driver_error)?;
    let mut attempt = 0;
    let session = loop {
        match client.create_session().await {
            Ok(session) => break session,
            // Only failures to reach Snowflake: retrying a refused sign-in
            // can lock the user out.
            Err(e)
                if attempt < 2 && matches!(e.kind(), ErrorKind::Network | ErrorKind::Timeout) =>
            {
                attempt += 1;
                std::thread::sleep(Duration::from_secs(attempt * 2));
            }
            Err(e) => return Err(driver_error(e)),
        }
    };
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
        self.copy_query_impl(sql, sink, &[], Vec::new()).await
    }

    /// Run `sql` with `?` placeholders bound to text values (`None` = NULL)
    /// and stream what it returns: a query's rows, or a change's counts.
    pub async fn query_bound(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
        sink: &mut dyn hoppin_core::data::RecordSink,
    ) -> Result<u64, ExecError> {
        self.copy_query_impl(sql, sink, &[], binds)
            .await
            .map(|(count, _)| count)
            .map_err(|report| report.error)
    }

    /// Fetch rows while preserving types needed for checkpoint comparison.
    pub async fn copy_query_incremental(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
        checkpoint_columns: &[String],
    ) -> Result<u64, ExecError> {
        self.copy_query_impl(sql, sink, checkpoint_columns, Vec::new())
            .await
            .map(|(count, _)| count)
            .map_err(|report| report.error)
    }

    async fn copy_query_impl(
        &mut self,
        sql: &str,
        sink: &mut dyn hoppin_core::data::RecordSink,
        checkpoint_columns: &[String],
        binds: Vec<Option<String>>,
    ) -> Result<(u64, String), QueryReportError> {
        use hoppin_core::data::{DataType, Field, Row, Schema};
        use snowflake_connector_rs::ColumnType;

        let submitted = if binds.is_empty() {
            self.session.query(sql.to_string()).await
        } else {
            let mut statement = Statement::new_positional(sql.to_string());
            for bind in binds {
                statement = statement.bind(bind);
            }
            self.session.query(statement).await
        };
        let mut cursor = submitted.map_err(|error| QueryReportError {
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
    fn tokens_key_text_and_named_connections() {
        let c = SnowflakeConfig::from_named(
            Some("prod"),
            lookup(&[
                ("PROD_ACCOUNT", "a"),
                ("PROD_USER", "u"),
                ("PROD_TOKEN", "pat"),
                ("PROD_HOST", "a.privatelink.snowflakecomputing.com"),
                ("PASSWORD", "other"),
            ]),
            no_file,
        )
        .unwrap();
        assert_eq!(c.auth, Auth::AccessToken("pat".into()));
        assert_eq!(
            c.host.as_deref(),
            Some("a.privatelink.snowflakecomputing.com")
        );
        assert_eq!(c.query_tag, "hoppin");
        // A named connection takes nothing from the unnamed one.
        let e = SnowflakeConfig::from_named(
            Some("dev"),
            lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PASSWORD", "p")]),
            no_file,
        )
        .unwrap_err();
        assert!(e.0.contains("HOPPIN_SNOWFLAKE_DEV_"), "{e}");
        let c = SnowflakeConfig::from_lookup(
            lookup(&[("ACCOUNT", "a"), ("USER", "u"), ("PRIVATE_KEY", "A\\nB")]),
            no_file,
        )
        .unwrap();
        assert!(matches!(c.auth, Auth::KeyPair { ref pem, .. } if pem == "A\nB"));
        assert_eq!(connection_name("snowflake://").unwrap(), None);
        assert_eq!(
            connection_name("snowflake://prod").unwrap().as_deref(),
            Some("PROD")
        );
        assert!(connection_name("snowflake://user:pw@acct/db").is_err());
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
