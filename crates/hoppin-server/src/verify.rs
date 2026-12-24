//! `POST /api/verify-migration`: the web screen of `hoppin verify-migration`.

use std::path::{Component, Path};

use axum::Json;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::{Verifier, bad_request, base_dir, server_error};

#[derive(Deserialize)]
pub(crate) struct Request {
    /// The checks file, relative to the folder `hoppin serve` was started in.
    path: String,
}

pub(crate) async fn run(verifier: Option<Verifier>, request: Request) -> Response {
    let Some(verifier) = verifier else {
        return bad_request("verify-migration is not available in this server");
    };
    let rel = request.path.trim().to_string();
    let path = Path::new(&rel);
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    if !inside || path.extension().is_none_or(|e| e != "toml") {
        return bad_request(format!(
            "{rel}: give a .toml checks file in the folder hoppin serve was started in"
        ));
    }
    let file = base_dir().join(path);
    if !file.is_file() {
        return bad_request(format!("{rel}: no such file"));
    }
    match tokio::task::spawn_blocking(move || verifier(&file)).await {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(error)) => bad_request(error),
        Err(e) => server_error(e.to_string()),
    }
}
