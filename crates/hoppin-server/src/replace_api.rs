//! Requests of the period replace screen.

use super::*;

#[derive(Deserialize)]
pub(super) struct FilesQuery {
    #[serde(default)]
    pub(super) folder: String,
    #[serde(default)]
    pub(super) pattern: String,
}

#[derive(Serialize)]
pub(super) struct FilesAnswer {
    pub(super) files: Vec<replace::FoundFile>,
    /// Column names of the first CSV / TSV file, to pick columns from.
    pub(super) headers: Vec<String>,
}

pub(super) async fn replace_files(Json(q): Json<FilesQuery>) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let files = replace::find_files(&q.folder, &q.pattern)?;
        let headers = files
            .iter()
            .find(|f| {
                let n = f.name.to_ascii_lowercase();
                [".csv", ".tsv", ".txt", ".csv.gz", ".tsv.gz"]
                    .iter()
                    .any(|e| n.ends_with(e))
            })
            .and_then(|f| CsvReader::open(&f.path, CsvOptions::default()).ok())
            .map(|r| r.headers().to_vec())
            .unwrap_or_default();
        Ok::<_, String>(FilesAnswer { files, headers })
    })
    .await;
    match result {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Serialize)]
pub(super) struct PlanAnswer {
    pub(super) plan: replace::PlanView,
    /// Runs the same dry run from a terminal.
    pub(super) command: String,
    /// Runs the load.
    pub(super) command_execute: String,
}

pub(super) async fn replace_plan(
    State(o): State<Options>,
    Json(form): Json<replace::ReplaceForm>,
) -> Response {
    let Some(planner) = o.planner.clone() else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(ApiError::new(
                "this server cannot plan period replaces".into(),
            )),
        )
            .into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let files = replace::find_files(&form.folder, &form.pattern)?;
        let args = replace::args(&form, &files)?;
        let plan = planner(&args)?;
        Ok::<_, String>(PlanAnswer {
            plan,
            command: replace::command_line(&args, false),
            command_execute: replace::command_line(&args, true),
        })
    })
    .await;
    match result {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct RunRequest {
    pub(super) form: replace::ReplaceForm,
    /// [`replace::PlanView::digest`] of the reviewed plan.
    pub(super) digest: String,
}

/// Loads into Snowflake what was reviewed. Only one load runs at a time.
pub(super) async fn replace_run(
    State(o): State<Options>,
    Json(request): Json<RunRequest>,
) -> Response {
    static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Some(runner) = o.runner.clone() else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(ApiError::new(
                "this server cannot run period replaces".into(),
            )),
        )
            .into_response();
    };
    if request.digest.is_empty() {
        return bad_request("review the plan first");
    }
    let Ok(running) = RUNNING.try_lock() else {
        return conflict("busy", "a period replace is already running");
    };
    // The load finishes even if the page is closed; the lock goes with it.
    let result = tokio::task::spawn_blocking(move || {
        let _running = running;
        let form = request.form;
        let files = replace::find_files(&form.folder, &form.pattern).map_err(failed)?;
        let args = replace::args(&form, &files).map_err(failed)?;
        runner(&args, &request.digest)
    })
    .await;
    match result {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(replace::RunError::Changed)) => conflict(
            "changed",
            "the files or the plan changed since the review; review again",
        ),
        Ok(Err(replace::RunError::Failed(e))) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

fn failed(e: String) -> replace::RunError {
    replace::RunError::Failed(e)
}

fn conflict(code: &'static str, message: &str) -> Response {
    let mut error = ApiError::new(message.into());
    error.code = Some(code);
    (StatusCode::CONFLICT, Json(error)).into_response()
}
