//! Readiness of the local server and its optional run-history store.

use std::time::Duration;

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::history::{self, Store};

const STORE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Ready {
    ready: bool,
    /// `disabled`, `ok`, `unavailable`, or `timeout`.
    history: &'static str,
}

async fn evaluate(required: bool, store: Option<&Store>, timeout: Duration) -> Ready {
    let Some(store) = store else {
        return if required {
            Ready {
                ready: false,
                history: "unavailable",
            }
        } else {
            Ready {
                ready: true,
                history: "disabled",
            }
        };
    };
    // Verify the actual tables used by history, schedules and connections.
    // This is a bounded read check, not a claim that writes will succeed.
    let query = sqlx::query("SELECT (SELECT 1 FROM runs LIMIT 1), (SELECT 1 FROM schedules LIMIT 1), (SELECT 1 FROM connections LIMIT 1)")
        .fetch_one(&store.pool);
    match tokio::time::timeout(timeout, query).await {
        Ok(Ok(_)) => Ready {
            ready: true,
            history: "ok",
        },
        Ok(Err(_)) => Ready {
            ready: false,
            history: "unavailable",
        },
        Err(_) => Ready {
            ready: false,
            history: "timeout",
        },
    }
}

pub(crate) async fn response(required: bool) -> Response {
    let answer = evaluate(required, history::store(), STORE_TIMEOUT).await;
    let status = if answer.ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(answer),
    )
        .into_response()
}

#[cfg(test)]
#[path = "../tests/unit/readiness_tests.rs"]
mod tests;
