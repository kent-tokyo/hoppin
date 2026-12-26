//! Stream two uploaded CSV files to a temporary directory for comparison.

use std::io::Write;

use axum::{
    Json,
    extract::{Multipart, Query},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;

use crate::{bad_request, server_error};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CsvState {
    Start,
    Unquoted,
    Quoted,
    AfterQuote,
}

struct CsvSyntax {
    state: CsvState,
    delimiter: u8,
    prefix: Vec<u8>,
    started: bool,
}
impl CsvSyntax {
    fn new(delimiter: u8) -> Self {
        Self {
            state: CsvState::Start,
            delimiter,
            prefix: Vec::new(),
            started: false,
        }
    }
    fn byte(&mut self, byte: u8) -> Result<(), &'static str> {
        if byte == 0 {
            return Err("binary data is not supported");
        }
        self.state = match (self.state, byte) {
            (CsvState::Start, b'"') => CsvState::Quoted,
            (CsvState::Start, b'\r' | b'\n') => CsvState::Start,
            (CsvState::Start, b) if b == self.delimiter => CsvState::Start,
            (CsvState::Start, _) => CsvState::Unquoted,
            (CsvState::Unquoted, b'"') => return Err("invalid CSV quoting"),
            (CsvState::Unquoted, b'\r' | b'\n') => CsvState::Start,
            (CsvState::Unquoted, b) if b == self.delimiter => CsvState::Start,
            (CsvState::Unquoted, _) => CsvState::Unquoted,
            (CsvState::Quoted, b'"') => CsvState::AfterQuote,
            (CsvState::Quoted, _) => CsvState::Quoted,
            (CsvState::AfterQuote, b'"') => CsvState::Quoted,
            (CsvState::AfterQuote, b'\r' | b'\n') => CsvState::Start,
            (CsvState::AfterQuote, b) if b == self.delimiter => CsvState::Start,
            (CsvState::AfterQuote, _) => return Err("invalid CSV quoting"),
        };
        Ok(())
    }
    fn push(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        for &byte in bytes {
            if !self.started {
                self.prefix.push(byte);
                if self.prefix.len() < 3 {
                    continue;
                }
                self.started = true;
                let prefix = std::mem::take(&mut self.prefix);
                if prefix != [0xef, 0xbb, 0xbf] {
                    for byte in prefix {
                        self.byte(byte)?;
                    }
                }
            } else {
                self.byte(byte)?;
            }
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), &'static str> {
        for byte in std::mem::take(&mut self.prefix) {
            self.byte(byte)?;
        }
        if self.state == CsvState::Quoted {
            Err("invalid CSV quoting")
        } else {
            Ok(())
        }
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct Options {
    delimiter: Option<String>,
    key: Option<String>,
}

pub(crate) async fn compare(
    headers: HeaderMap,
    Query(options): Query<Options>,
    mut parts: Multipart,
) -> Response {
    // A custom header prevents a cross-origin HTML form from submitting files.
    if headers
        .get("x-hoppin-compare")
        .and_then(|v| v.to_str().ok())
        != Some("1")
    {
        return (StatusCode::FORBIDDEN, "missing comparison request header").into_response();
    }
    let delimiter = match options.delimiter.as_deref() {
        None | Some("comma") => b',',
        Some("tab") => b'\t',
        _ => return bad_request("invalid delimiter"),
    };
    let key = match options.key {
        Some(key) if key.is_empty() || key.len() > 4096 => {
            return bad_request("invalid key column");
        }
        key => key,
    };
    let dir = match tempfile::Builder::new()
        .prefix("hoppin-compare-upload-")
        .tempdir()
    {
        Ok(dir) => dir,
        Err(e) => return server_error(format!("cannot create temporary directory: {e}")),
    };
    let mut before = false;
    let mut after = false;
    loop {
        let mut field = match parts.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => return bad_request(format!("invalid upload: {e}")),
        };
        let name = match field.name() {
            Some("before") if !before => {
                before = true;
                "before.csv"
            }
            Some("after") if !after => {
                after = true;
                "after.csv"
            }
            _ => return bad_request("expected one before and one after file"),
        };
        let mut output = match std::fs::File::create(dir.path().join(name)) {
            Ok(output) => output,
            Err(e) => return server_error(format!("cannot create upload: {e}")),
        };
        let mut syntax = CsvSyntax::new(delimiter);
        loop {
            match field.chunk().await {
                Ok(Some(bytes)) => {
                    if let Err(error) = syntax.push(&bytes) {
                        return bad_request(error);
                    }
                    if let Err(e) = output.write_all(&bytes) {
                        return server_error(format!("cannot save upload: {e}"));
                    }
                }
                Ok(None) => break,
                Err(e) => return bad_request(format!("invalid upload: {e}")),
            }
        }
        if let Err(error) = syntax.finish() {
            return bad_request(error);
        }
    }
    if !before || !after {
        return bad_request("expected one before and one after file");
    }
    let result = tokio::task::spawn_blocking(move || {
        let left = dir.path().join("before.csv");
        let right = dir.path().join("after.csv");
        let report = match key {
            Some(key) => hoppin_csv::compare::compare_keyed(&left, &right, delimiter, &[key]),
            None => hoppin_csv::compare::compare(&left, &right, delimiter),
        }?;
        Ok::<_, String>(report.json())
    })
    .await;
    match result {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(format!("comparison task failed: {e}")),
    }
}

#[cfg(test)]
#[path = "../tests/unit/compare_csv_tests.rs"]
mod tests;
