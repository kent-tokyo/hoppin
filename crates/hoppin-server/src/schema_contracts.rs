//! Immutable metadata baselines. Input values are not persisted here.
use crate::{
    auth::Who,
    bad_request,
    history::{self, Store},
    server_error,
};
use axum::{
    Json,
    extract::{Extension, Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use hoppin_engine::reliability::schema_drift::{
    HeaderCandidate, InputColumn, InputSchema, SavedContract,
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS schema_contracts (name TEXT NOT NULL,revision INTEGER NOT NULL,created_at INTEGER NOT NULL,created_by TEXT NOT NULL,contract TEXT NOT NULL,PRIMARY KEY(name,revision));";
#[derive(Debug, Serialize, Deserialize)]
pub struct Version {
    pub name: String,
    pub revision: u64,
    pub created_at: u64,
    pub created_by: String,
    pub contract: SavedContract,
}
#[derive(Debug, Serialize)]
pub struct Head {
    pub name: String,
    pub revision: u64,
    pub created_at: u64,
    pub created_by: String,
    pub source: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub name: String,
    pub expected_revision: u64,
    pub contract: SavedContract,
}
#[derive(Default, Deserialize)]
pub struct Revision {
    pub revision: Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub revision: Option<u64>,
    pub current: InputSchema,
    #[serde(default)]
    pub grid: Vec<HeaderCandidate>,
}
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}
impl Store {
    pub(crate) async fn schema_list(&self) -> Result<Vec<Head>, String> {
        let rows=sqlx::query("SELECT s.name,s.revision,s.created_at,s.created_by,json_extract(s.contract,'$.schema.source') source FROM schema_contracts s JOIN (SELECT name,MAX(revision) revision FROM schema_contracts GROUP BY name) h ON s.name=h.name AND s.revision=h.revision ORDER BY s.created_at DESC LIMIT 200").fetch_all(&self.pool).await.map_err(|e|e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|r| Head {
                name: r.get("name"),
                revision: r.get::<i64, _>("revision") as u64,
                created_at: r.get::<i64, _>("created_at") as u64,
                created_by: r.get("created_by"),
                source: r.get("source"),
            })
            .collect())
    }
    pub(crate) async fn schema_get(
        &self,
        name: &str,
        revision: Option<u64>,
    ) -> Result<Option<Version>, String> {
        let row=sqlx::query("SELECT * FROM schema_contracts WHERE name=? AND (? IS NULL OR revision=?) ORDER BY revision DESC LIMIT 1").bind(name).bind(revision.map(|n|n as i64)).bind(revision.map(|n|n as i64)).fetch_optional(&self.pool).await.map_err(|e|e.to_string())?;
        row.map(decode).transpose()
    }
    pub(crate) async fn schema_save(
        &self,
        save: Save,
        who: &str,
    ) -> Result<Option<Version>, String> {
        if !valid_name(&save.name) || save.expected_revision >= i64::MAX as u64 {
            return Err("invalid contract name or revision".into());
        }
        save.contract.validate()?;
        let json = serde_json::to_string(&save.contract).map_err(|e| e.to_string())?;
        if json.len() > 1_048_576 {
            return Err("contract metadata exceeds 1 MiB".into());
        }
        let at = history::now_millis();
        // The condition and unique constraint make the head update atomic.
        let r=sqlx::query("INSERT OR IGNORE INTO schema_contracts(name,revision,created_at,created_by,contract) SELECT ?,?,?,?,? WHERE COALESCE((SELECT MAX(revision) FROM schema_contracts WHERE name=?),0)=?")
            .bind(&save.name).bind((save.expected_revision+1) as i64).bind(at as i64).bind(who).bind(json).bind(&save.name).bind(save.expected_revision as i64).execute(&self.pool).await.map_err(|e|e.to_string())?;
        if r.rows_affected() == 0 {
            return Ok(None);
        }
        self.schema_get(&save.name, Some(save.expected_revision + 1))
            .await
    }
}
fn decode(row: sqlx::sqlite::SqliteRow) -> Result<Version, String> {
    Ok(Version {
        name: row.get("name"),
        revision: row.get::<i64, _>("revision") as u64,
        created_at: row.get::<i64, _>("created_at") as u64,
        created_by: row.get("created_by"),
        contract: serde_json::from_str(&row.get::<String, _>("contract"))
            .map_err(|e| e.to_string())?,
    })
}
pub(crate) async fn list(Extension(who): Extension<Who>) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match history::store() {
        Some(s) => match s.schema_list().await {
            Ok(v) => Json(v).into_response(),
            Err(e) => server_error(e),
        },
        None => Json(Vec::<Head>::new()).into_response(),
    }
}
pub(crate) async fn get(
    Extension(who): Extension<Who>,
    Path(name): Path<String>,
    Query(q): Query<Revision>,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(s) = history::store() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match s.schema_get(&name, q.revision).await {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => server_error(e),
    }
}
pub(crate) async fn save(Extension(who): Extension<Who>, Json(save): Json<Save>) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(s) = history::store() else {
        return bad_request("persistent history is required to save schema contracts");
    };
    match s
        .schema_save(save, who.0.as_ref().map_or("local", |u| u.name.as_str()))
        .await
    {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => (
            StatusCode::CONFLICT,
            "contract revision changed; reload before saving",
        )
            .into_response(),
        Err(e) => bad_request(e),
    }
}
pub(crate) async fn check(
    Extension(who): Extension<Who>,
    Path(name): Path<String>,
    Json(q): Json<Check>,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(s) = history::store() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let v = match s.schema_get(&name, q.revision).await {
        Ok(Some(v)) => v,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(e) => return server_error(e),
    };
    match v.contract.compare(&q.current,&q.grid){Ok(drift)=>Json(serde_json::json!({"name":v.name,"revision":v.revision,"drift":drift,"runtime":v.contract.runtime().expect("validated contract")})).into_response(),Err(e)=>bad_request(e)}
}
pub(crate) fn columns(stats: &[hoppin_csv::infer::ColumnStats]) -> Vec<InputColumn> {
    use hoppin_csv::ColumnType;
    stats
        .iter()
        .map(|c| {
            let precision = c.max_precision.saturating_add(c.max_scale).max(1);
            let data_type = match c.ty {
                ColumnType::Empty | ColumnType::String => "string".into(),
                ColumnType::Decimal if precision <= 38 => {
                    format!("decimal({},{})", precision.max(1), c.max_scale)
                }
                ColumnType::Decimal => "string".into(),
                // Inferred integers can exceed i64: exact decimal is safer.
                ColumnType::Integer if precision > 18 && precision <= 38 => {
                    format!("decimal({precision},0)")
                }
                ColumnType::Integer if precision > 38 => "string".into(),
                _ => c.ty.to_string(),
            };
            InputColumn {
                name: c.name.clone(),
                data_type,
                max_chars: c.max_chars,
                precision,
                scale: c.max_scale,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "../tests/unit/schema_contracts_tests.rs"]
mod tests;
