//! Database connections and the names used for them.

use super::*;

/// Field name → Hop type name.
pub(crate) type HopTypes = std::collections::HashMap<String, String>;

pub(crate) struct DbCtx<'a> {
    pub(crate) project: &'a Project,
    /// The folder the definition is written to.
    pub(crate) folder: &'a Path,
    /// (parameter, default URL) in the order met.
    pub(crate) urls: Vec<(String, String)>,
    pub(crate) connection_variables: Vec<(String, String)>,
    /// Transforms with an incoming hop.
    pub(crate) fed: std::collections::HashSet<String>,
    pub(crate) once_triggers: std::collections::HashSet<String>,
    /// The transforms each transform reads from, in hop order.
    pub(crate) incoming: std::collections::HashMap<String, Vec<String>>,
    /// Fields an input of the pipeline declares as Integer (Hop's group
    /// by averages them as integers).
    pub(crate) integer_fields: std::collections::BTreeSet<String>,
    /// The same for BigNumber, whose average Hop rounds.
    /// Each Neo4j Generate CSV step with the Neo4j Output that hands it
    /// its graphs and nothing else.
    pub(crate) graph_feeds: std::collections::HashMap<String, (String, crate::xml::Element)>,
    pub(crate) pipeline_name: String,
    pub(crate) bignumber_fields: std::collections::BTreeSet<String>,
    /// Fields some transform declares as JSON or UUID, by name.
    pub(crate) typed_fields: std::collections::HashMap<String, String>,
    /// The declared Hop type of the fields, by name.
    pub(crate) declared: HopTypes,
    /// Formats of the fields that reach each Text File Output.
    pub(crate) formats: std::collections::HashMap<String, super::formats::Formats>,
    /// String lengths that reach outputs listing no fields.
    pub(crate) lengths: std::collections::HashMap<String, Vec<(String, u64)>>,
    /// Canonical paths of mappings currently being expanded.
    pub(crate) mapping_paths: Vec<std::path::PathBuf>,
}

pub(crate) fn connection_parameter(name: &str) -> String {
    let param: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_string();
    if param.is_empty() {
        "DB_URL".to_string()
    } else {
        format!("{param}_URL")
    }
}

impl DbCtx<'_> {
    /// The `${..._URL}` parameter for Hop connection `name`; its default is
    /// built from `metadata/rdbms/<name>.json`, without a password unless the
    /// password is itself a variable.
    pub(crate) fn url(&mut self, name: &str, notes: &mut Vec<String>) -> Result<String, String> {
        let param = connection_parameter(name);
        if self.urls.iter().any(|(p, _)| *p == param) {
            return Ok(format!("${{{param}}}"));
        }
        if self
            .connection_variables
            .iter()
            .find(|(key, _)| key == &param)
            .is_some_and(|(_, value)| value == "snowflake://")
        {
            self.urls.push((param.clone(), "snowflake://".into()));
            return Ok(format!("${{{param}}}"));
        }
        let resolved = hoppin_engine::definition::substitute(name, &|key| {
            self.connection_variables
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.clone())
        })
        .unwrap_or_else(|_| name.to_string());
        let conn = self.project.connections.iter().find(|c| c.name == resolved);
        let Some(conn) = conn else {
            notes.push(format!(
                "connection `{name}` was not found under metadata/rdbms; set {param} (for example postgres://user:password@host:5432/db)"
            ));
            self.urls.push((param.clone(), String::new()));
            return Ok(format!("${{{param}}}"));
        };
        if conn.database.eq_ignore_ascii_case("snowflake") {
            self.urls.push((param.clone(), "snowflake://".into()));
            return Ok(format!("${{{param}}}"));
        }
        let json: serde_json::Value = std::fs::read_to_string(&conn.file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let settings = json
            .get("rdbms")
            .and_then(|r| r.as_object())
            .and_then(|o| o.values().next())
            .cloned()
            .unwrap_or_default();
        let get = |k: &str| {
            settings
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let scheme = match conn.database.as_str() {
            "POSTGRESQL" | "REDSHIFT" | "GREENPLUM" => "postgres",
            "CRATEDB" => {
                notes.push(format!(
                    "connection `{name}` (CrateDB): Hoppin connects with the PostgreSQL protocol, which CrateDB speaks; CrateDB has no transactions, so a failed load can leave rows behind"
                ));
                "postgres"
            }
            "MYSQL" => "mysql",
            "MARIADB" => "mariadb",
            "MSSQL" | "MSSQLNATIVE" => "sqlserver",
            "ORACLE" => "oracle",
            "SQLITE" => "sqlite",
            other => {
                return Err(format!(
                    "connection `{name}` is {other}; Hoppin connects to PostgreSQL, MySQL, MariaDB, SQL Server, Oracle and SQLite; export the data to CSV or Parquet, or tell us which database you need"
                ));
            }
        };
        if scheme == "sqlserver" {
            notes.push(format!(
                "connection `{name}` (SQL Server): if the server uses a self-signed certificate, add ?trust_server_certificate=true to {param}"
            ));
        }
        if scheme == "oracle" {
            notes.push(format!(
                "connection `{name}` (Oracle): Hoppin connects by service name; if `{}` is a SID, put the service name in {param}",
                get("databaseName").trim_start_matches('/')
            ));
        }
        let manual = crate::project::manual_url(&json).map(|(_, rest)| rest);
        if !get("manualUrl").is_empty() && manual.is_none() {
            notes.push(format!(
                "connection `{name}` uses a manual JDBC URL; check the default of {param}"
            ));
        }
        // Hop writes Oracle service names as `/SERVICE`.
        let db = get("databaseName").trim_start_matches('/').to_string();
        let url = if scheme == "sqlite" {
            // The leading slash of an absolute path stays.
            format!("sqlite://{}", get("databaseName"))
        } else if manual.as_ref().is_some_and(|m| m.contains('@')) {
            // Credentials written in the URL are not copied into the file.
            notes.push(format!(
                "connection `{name}`: the JDBC URL holds credentials; set {param}"
            ));
            String::new()
        } else {
            let user = get("username");
            let password = get("password");
            let password = if password.starts_with("${") && password.ends_with('}') {
                format!(":{password}")
            } else {
                if !password.is_empty() {
                    notes.push(format!(
                        "connection `{name}`: the password is not written to the file; set {param} with the password, for example {scheme}://{user}:PASSWORD@host/{db}"
                    ));
                }
                String::new()
            };
            let port = get("port");
            let port = if port.is_empty() {
                String::new()
            } else {
                format!(":{port}")
            };
            let at = if user.is_empty() {
                String::new()
            } else {
                format!("{user}{password}@")
            };
            match &manual {
                Some(rest) => format!("{scheme}://{at}{rest}"),
                None => format!("{scheme}://{at}{}{port}/{db}", get("hostname")),
            }
        };
        self.urls.push((param.clone(), url));
        Ok(format!("${{{param}}}"))
    }
}

pub(super) fn replace_text(k: &mut StepKind, f: &dyn Fn(&str) -> String) {
    match k {
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file }
        | StepKind::JsonInput { file, .. }
        | StepKind::JsonOutput { file, .. }
        | StepKind::JsonGroupFile { file, .. }
        | StepKind::JsonBlockFile { file, .. }
        | StepKind::XmlOutput { file, .. }
        | StepKind::PropertiesInput { file, .. }
        | StepKind::ParquetInput { file, .. }
        | StepKind::ParquetOutput { file, .. } => *file = f(file),
        StepKind::RunEach(r) => {
            r.file = f(&r.file);
            for (_, v) in &mut r.values {
                *v = f(v);
            }
        }
        StepKind::XmlInput { file, r#loop, .. } => {
            *file = f(file);
            *r#loop = f(r#loop);
        }
        StepKind::FileList { folder, .. } => *folder = f(folder),
        StepKind::DataGrid { rows, .. } => {
            for v in rows.iter_mut().flatten() {
                *v = f(v);
            }
        }
        StepKind::Constant { columns } => {
            for (_, v) in columns {
                *v = f(v);
            }
        }
        _ => {}
    }
}
