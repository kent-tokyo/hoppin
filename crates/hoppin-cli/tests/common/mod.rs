//! Running the `hoppin` binary from the integration tests.

// Each test binary compiles this module and uses only some of the helpers.
#![allow(dead_code)]

use std::process::{Command, Output};

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hoppin"));
    command.args(args);
    command
}

fn text(out: Output) -> (String, String) {
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// Exit code, stdout and stderr.
pub fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = command(args).output().unwrap();
    let code = out.status.code();
    let (stdout, stderr) = text(out);
    (code, stdout, stderr)
}

/// Success, stdout and stderr.
pub fn hoppin_ok(args: &[&str]) -> (bool, String, String) {
    let out = command(args).output().unwrap();
    let ok = out.status.success();
    let (stdout, stderr) = text(out);
    (ok, stdout, stderr)
}

/// Like [`hoppin`], for tests against a local HTTP server: no proxy, and the
/// `API_TOKEN` their pipelines send.
pub fn hoppin_with_token(args: &[&str]) -> (Option<i32>, String, String) {
    let mut command = command(args);
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        command.env_remove(name);
        command.env_remove(name.to_ascii_lowercase());
    }
    let out = command.env("API_TOKEN", "t0ken").output().unwrap();
    let code = out.status.code();
    let (stdout, stderr) = text(out);
    (code, stdout, stderr)
}
