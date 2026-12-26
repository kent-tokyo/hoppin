//! Requests about runs.

use super::*;
use crate::pipeline::{self, Pipeline};
use hoppin_engine::design::Definition;
use hoppin_engine::runner::RunOptions;

#[derive(Serialize)]
pub(super) struct Started {
    pub(super) id: u64,
}

pub(super) async fn pipeline_run(Json(r): Json<run::RunRequest>) -> Json<Started> {
    Json(Started {
        id: run::start_profiled(r.pipeline, r.secrets, base_dir(), r.profile_steps).await,
    })
}

pub(super) async fn pipeline_runs() -> Json<run::RunList> {
    Json(run::history().await)
}

#[derive(Deserialize)]
pub(super) struct ExportQuery {
    /// `csv` (default) or `json`.
    #[serde(default)]
    pub(super) format: Option<String>,
}

/// Every run kept, to download: CSV for a spreadsheet or JSON.
pub(super) async fn pipeline_runs_export(Query(q): Query<ExportQuery>) -> Response {
    let runs = run::history_upto(1_000_000).await.runs;
    let day = chrono::Local::now().format("%Y%m%d");
    match q.format.as_deref().unwrap_or("csv") {
        "csv" => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"hoppin-runs-{day}.csv\""),
                ),
            ],
            run::runs_csv(&runs),
        )
            .into_response(),
        "json" => (
            [(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"hoppin-runs-{day}.json\""),
            )],
            Json(runs),
        )
            .into_response(),
        other => bad_request(format!("unknown format `{other}`: use csv or json")),
    }
}

pub(super) async fn pipeline_of_run(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::pipeline_of(id).await {
        Some(p) => Json(p).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

/// What running a past run again would add twice, told before it is done.
#[derive(Serialize)]
struct Repeats {
    /// Tables that get the same rows again.
    repeats: Vec<Repeat>,
    /// Some names are only known while running, or the definition could not
    /// be read: there may be more.
    unsure: bool,
}

#[derive(Serialize)]
struct Repeat {
    table: String,
    step: Option<String>,
}

fn repeats_of(p: &Pipeline, base: std::path::PathBuf) -> Repeats {
    let unsure = Repeats {
        repeats: Vec::new(),
        unsure: true,
    };
    let answer = pipeline::compose(p);
    if answer.problem.is_some() {
        return unsure;
    }
    let Ok(d) = Definition::parse(&answer.toml) else {
        return unsure;
    };
    let options = RunOptions {
        base_dir: base,
        use_env: false,
        ..RunOptions::default()
    };
    let usage = d.usage(&options);
    Repeats {
        repeats: usage
            .repeats
            .into_iter()
            .map(|(table, step)| Repeat { table, step })
            .collect(),
        unsure: !usage.unknown.is_empty(),
    }
}

/// `GET /api/pipeline/runs/{id}/repeats`
pub(super) async fn pipeline_run_repeats(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    let Some(p) = run::pipeline_of(id).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response();
    };
    match tokio::task::spawn_blocking(move || repeats_of(&p, base_dir())).await {
        Ok(r) => Json(r).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct Again {
    #[serde(default)]
    pub(super) secrets: Vec<(String, String)>,
}

pub(super) async fn pipeline_run_again(
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(a): Json<Again>,
) -> Response {
    match run::again(id, a.secrets, base_dir()).await {
        Some(id) => Json(Started { id }).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

pub(super) async fn pipeline_run_resume(
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(a): Json<Again>,
) -> Response {
    match run::resume(id, a.secrets, base_dir()).await {
        Ok(id) => Json(Started { id }).into_response(),
        Err(e) => bad_request(e),
    }
}

#[derive(Serialize)]
pub(super) struct Cancelled {
    /// False: no such run is going.
    pub(super) cancelled: bool,
}

pub(super) async fn pipeline_run_cancel(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Json<Cancelled> {
    Json(Cancelled {
        cancelled: run::cancel(id),
    })
}

pub(super) async fn pipeline_run_rejected(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    let file = run::rejected_file(id).filter(|f| f.exists());
    match file.map(std::fs::read) {
        Some(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"rejected-{id}.csv\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        _ => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("run {id} has no rejected rows"))),
        )
            .into_response(),
    }
}

pub(super) async fn pipeline_run_status(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    match run::status(id).await {
        Some(s) => Json(s).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_that_appends_says_what_would_be_added_twice() {
        let of = |mode: &str| {
            let p = pipeline::parse_text(&format!(
                "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"sqlite:x.db\"\n\
                 table = \"SALES\"\n{mode}\n[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
            ))
            .pipeline
            .unwrap();
            repeats_of(&p, std::path::PathBuf::from("."))
        };
        let append = of("");
        assert_eq!(append.repeats.len(), 1);
        assert_eq!(append.repeats[0].table, "SALES");
        assert!(!append.unsure);
        assert!(of("mode = \"replace\"").repeats.is_empty());
    }
}
