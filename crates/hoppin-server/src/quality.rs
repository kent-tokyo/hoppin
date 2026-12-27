//! Persisted decisions for dataset quality exceptions. Decisions are single-use
//! run intents; a restart never silently repeats a possibly committed load.
use crate::{
    auth::Who,
    bad_request, base_dir,
    history::{self, Store},
    run, server_error,
};
use axum::{
    Json,
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use hoppin_engine::reliability::{QualityReview, ReviewProof, ReviewRequest};
use serde::{Deserialize, Serialize};
use sqlx::Row;

pub(crate) const SCHEMA:&str="CREATE TABLE IF NOT EXISTS quality_reviews (
run_id INTEGER PRIMARY KEY,status TEXT NOT NULL,decided_at INTEGER,decided_by TEXT,reason TEXT,resumed_run INTEGER
);";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiting {
    pub nonce: String,
    pub approved: Vec<ReviewProof>,
    pub requests: Vec<ReviewRequest>,
}
#[derive(Debug, Serialize)]
pub struct Entry {
    pub run_id: u64,
    pub name: String,
    pub started_by: Option<String>,
    pub parameters: Vec<String>,
    pub status: String,
    pub decided_at: Option<u64>,
    pub decided_by: Option<String>,
    pub reason: Option<String>,
    pub resumed_run: Option<u64>,
    pub requests: Vec<ReviewRequest>,
}
impl Store {
    pub(crate) async fn quality_list(&self) -> Result<Vec<Entry>, String> {
        let rows=sqlx::query("SELECT q.*,r.name,r.started_by,r.answer,r.pipeline FROM quality_reviews q JOIN runs r ON r.id=q.run_id ORDER BY CASE WHEN q.status='pending' THEN 0 ELSE 1 END,q.run_id DESC LIMIT 200").fetch_all(&self.pool).await.map_err(|e|e.to_string())?;
        rows.into_iter()
            .map(|r| {
                let answer: run::RunAnswer =
                    serde_json::from_str(r.get::<String, _>("answer").as_str())
                        .map_err(|e| e.to_string())?;
                Ok(Entry {
                    run_id: r.get::<i64, _>("run_id") as u64,
                    name: r.get("name"),
                    started_by: r.get("started_by"),
                    parameters: serde_json::from_str::<crate::pipeline::Pipeline>(
                        &r.get::<String, _>("pipeline"),
                    )
                    .map_err(|e| e.to_string())?
                    .parameters
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect(),
                    status: r.get("status"),
                    decided_at: r.get::<Option<i64>, _>("decided_at").map(|v| v as u64),
                    decided_by: r.get("decided_by"),
                    reason: r.get("reason"),
                    resumed_run: r.get::<Option<i64>, _>("resumed_run").map(|v| v as u64),
                    requests: answer
                        .quality_review
                        .ok_or("quality review data is missing")?
                        .requests,
                })
            })
            .collect()
    }
    pub(crate) async fn quality_entry(&self, id: u64) -> Result<Option<Entry>, String> {
        let row=sqlx::query("SELECT q.*,r.name,r.started_by,r.answer,r.pipeline FROM quality_reviews q JOIN runs r ON r.id=q.run_id WHERE q.run_id=?").bind(id as i64).fetch_optional(&self.pool).await.map_err(|e|e.to_string())?;
        row.map(|r| {
            let answer: run::RunAnswer =
                serde_json::from_str(r.get::<String, _>("answer").as_str())
                    .map_err(|e| e.to_string())?;
            Ok(Entry {
                run_id: id,
                name: r.get("name"),
                started_by: r.get("started_by"),
                parameters: serde_json::from_str::<crate::pipeline::Pipeline>(
                    &r.get::<String, _>("pipeline"),
                )
                .map_err(|e| e.to_string())?
                .parameters
                .into_iter()
                .map(|(name, _)| name)
                .collect(),
                status: r.get("status"),
                decided_at: r.get::<Option<i64>, _>("decided_at").map(|v| v as u64),
                decided_by: r.get("decided_by"),
                reason: r.get("reason"),
                resumed_run: r.get::<Option<i64>, _>("resumed_run").map(|v| v as u64),
                requests: answer
                    .quality_review
                    .ok_or("quality review data is missing")?
                    .requests,
            })
        })
        .transpose()
    }
    pub(crate) async fn claim_quality(
        &self,
        id: u64,
        status: &str,
        who: &str,
        reason: &str,
    ) -> Result<bool, String> {
        let r=sqlx::query("UPDATE quality_reviews SET status=?,decided_at=?,decided_by=?,reason=? WHERE run_id=? AND status='pending'").bind(status).bind(history::now_millis() as i64).bind(who).bind(reason).bind(id as i64).execute(&self.pool).await.map_err(|e|e.to_string())?;
        Ok(r.rows_affected() == 1)
    }
}
pub(crate) async fn list(Extension(who): Extension<Who>) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match history::store() {
        Some(s) => match s.quality_list().await {
            Ok(entries) => Json(entries).into_response(),
            Err(e) => server_error(e),
        },
        None => Json(Vec::<Entry>::new()).into_response(),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub decision: String,
    pub reason: String,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}
pub(crate) async fn decide(
    Extension(who): Extension<Who>,
    Path(id): Path<u64>,
    Json(decision): Json<Decision>,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !["approve", "reject"].contains(&decision.decision.as_str())
        || decision.reason.trim().is_empty()
        || decision.reason.len() > 4096
    {
        return bad_request(
            "decision must be approve/reject with a nonempty reason (up to 4096 bytes)",
        );
    }
    let Some(store) = history::store() else {
        return bad_request("persistent run history is required for quality decisions");
    };
    let record = match store.quality_entry(id).await {
        Ok(entry) => entry,
        Err(e) => return server_error(e),
    };
    let Some(record) = record else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !may_review(&who, record.started_by.as_deref()) {
        return (
            StatusCode::FORBIDDEN,
            Json(crate::ApiError::new(
                "another administrator must review this run".into(),
            )),
        )
            .into_response();
    }
    if record.status != "pending" {
        if decision.decision == "approve"
            && let Some(id) = record.resumed_run
        {
            return Json(serde_json::json!({"status":record.status,"id":id})).into_response();
        }
        if decision.decision == "reject" && record.status == "rejected" {
            return Json(serde_json::json!({"status":"rejected"})).into_response();
        }
        return (
            StatusCode::CONFLICT,
            Json(crate::ApiError::new(
                "quality decision is already recorded; do not repeat a potentially committed run"
                    .into(),
            )),
        )
            .into_response();
    }
    let approved = decision.decision == "approve";
    let continuation = if approved {
        let answer = match store.answer(id).await {
            Ok(Some(a)) => a,
            _ => return bad_request("original run is unavailable"),
        };
        let original_base =
            match hoppin_core::paths::canonicalize(std::path::Path::new(&answer.base_dir)) {
                Ok(p) => p,
                Err(e) => {
                    return bad_request(format!("original run directory is unavailable: {e}"));
                }
            };
        let root = match hoppin_core::paths::canonicalize(&base_dir()) {
            Ok(p) => p,
            Err(e) => return server_error(e.to_string()),
        };
        if !original_base.starts_with(root) {
            return bad_request("the original run directory is outside the current server root");
        }
        let Some(waiting) = answer.quality_review else {
            return bad_request("original run has no quality hold");
        };
        let pipeline = match run::pipeline_of(id).await {
            Some(p) => p,
            None => return bad_request("original definition is unavailable"),
        };
        let mut proofs = std::collections::BTreeMap::new();
        for p in waiting
            .approved
            .into_iter()
            .chain(waiting.requests.into_iter().map(|r| r.proof))
        {
            proofs.insert(p.step, p.digest);
        }
        let review = match QualityReview::new(
            waiting.nonce,
            proofs
                .into_iter()
                .map(|(step, digest)| ReviewProof { step, digest })
                .collect(),
        ) {
            Ok(r) => r,
            Err(e) => return bad_request(e),
        };
        Some((pipeline, std::sync::Arc::new(review), original_base))
    } else {
        None
    };
    match store
        .claim_quality(
            id,
            if approved { "resuming" } else { "rejected" },
            who.0.as_ref().map_or("local", |u| u.name.as_str()),
            decision.reason.trim(),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => return StatusCode::CONFLICT.into_response(),
        Err(e) => return server_error(e),
    }
    if let Some((pipeline, review, original_base)) = continuation {
        let next = match run::start_quality_review(
            pipeline,
            decision.secrets,
            original_base,
            id,
            review,
        )
        .await
        {
            Ok(id) => id,
            Err(e) => {
                let _=sqlx::query("UPDATE quality_reviews SET status='failed' WHERE run_id=? AND status='resuming'").bind(id as i64).execute(&store.pool).await;
                return server_error(format!(
                    "quality resume could not be recorded; no worker started: {e}"
                ));
            }
        };
        if let Err(e) = sqlx::query(
            "UPDATE quality_reviews SET resumed_run=? WHERE run_id=? AND status='resuming'",
        )
        .bind(next as i64)
        .bind(id as i64)
        .execute(&store.pool)
        .await
        {
            return server_error(format!(
                "review resume started as run {next}, but its link could not be saved: {e}"
            ));
        }
        if let Ok(Some(answer)) = store.answer(next).await
            && let Err(e)=sqlx::query("UPDATE quality_reviews SET status=? WHERE run_id=? AND resumed_run=? AND status='resuming'").bind(completion(&answer)).bind(id as i64).bind(next as i64).execute(&store.pool).await{return server_error(e.to_string());}
        Json(serde_json::json!({"status":"resuming","id":next})).into_response()
    } else {
        Json(serde_json::json!({"status":"rejected"})).into_response()
    }
}

pub(crate) fn completion(answer: &run::RunAnswer) -> &'static str {
    if answer.quality_review.is_some() {
        "needs-review"
    } else if answer.cancelled {
        "cancelled"
    } else if answer.problem.is_none() {
        "finished"
    } else {
        "failed"
    }
}

#[cfg(test)]
#[path = "../tests/unit/quality_tests.rs"]
mod tests;

fn may_review(who: &Who, started_by: Option<&str>) -> bool {
    who.admin()
        && who
            .0
            .as_ref()
            .is_none_or(|u| started_by != Some(u.name.as_str()))
}
