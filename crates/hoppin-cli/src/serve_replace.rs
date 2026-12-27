//! The period replace of the web UI: the dry run to review, and the load of
//! what was reviewed.

use std::path::Path;

use hoppin_server::replace::{PlanView, RunError, RunView};
use sha2::{Digest, Sha256};

use crate::replace_exec::{LoadDiagnostics, execute};
use crate::replace_plan::{Prepared, prepare, sha256_file};

/// The replace dry run for the confirmation screen.
pub(crate) fn plan_view(args: &[String]) -> Result<PlanView, String> {
    let p = prepare(args)?;
    let mut view = view_of(&p);
    // A file that cannot be read leaves no digest: the load is not offered.
    view.digest = digest(args, &p, &view).unwrap_or_default();
    view.text = p.text;
    Ok(view)
}

/// Loads the plan, unless it is not the one that was reviewed any more.
pub(crate) fn run(args: &[String], reviewed: &str) -> Result<RunView, RunError> {
    let p = prepare(args).map_err(RunError::Failed)?;
    let view = view_of(&p);
    if digest(args, &p, &view).map_err(RunError::Failed)? != reviewed {
        return Err(RunError::Changed);
    }
    let load_id = p
        .plan
        .as_ref()
        .map(|plan| plan.load_id().to_string())
        .unwrap_or_default();
    let outcome =
        execute(&p, &p.files, &mut LoadDiagnostics::default()).map_err(RunError::Failed)?;
    Ok(RunView {
        rows: outcome.rows,
        unchanged: outcome.unchanged,
        load_id,
    })
}

fn view_of(p: &Prepared) -> PlanView {
    let r = &p.review;
    let mut view = PlanView::new(&r.months, &r.picked, &r.cleared, r.run_month.clone());
    view.unknown_files = r.unknown.clone();
    view.duplicate_files = r.duplicates.clone();
    view.sql = p
        .plan
        .as_ref()
        .map(|plan| plan.to_sql_script())
        .unwrap_or_default();
    view
}

/// What a review stands for: the arguments, what happens to each month and
/// the content of every file that is loaded. Not the SQL, which names a new
/// load each time. Empty when there is nothing to run.
fn digest(args: &[String], p: &Prepared, view: &PlanView) -> Result<String, String> {
    if p.plan.is_none() {
        return Ok(String::new());
    }
    let mut hash = Sha256::new();
    let mut add = |text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    };
    args.iter().for_each(|a| add(a));
    add(&view.run_month);
    for month in &view.months {
        add(&month.month);
        add(month.action);
        month.files.iter().for_each(|f| add(f));
    }
    for file in &p.files {
        add(&sha256_file(Path::new(file)).map_err(|e| format!("{file}: {e}"))?);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_stops_when_a_file_changed_after_the_review() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sales_202611.csv");
        std::fs::write(&file, "YM,AMOUNT\n202611,100\n").unwrap();
        let args: Vec<String> = [
            "--table",
            "DB.S.T",
            "--month-column",
            "YM",
            "--columns",
            "YM,AMOUNT",
            "--period",
            "202611",
            "--connection",
            "hoppintestunset",
            &file.to_string_lossy(),
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let reviewed = plan_view(&args).unwrap().digest;
        assert!(!reviewed.is_empty());
        // The same files make the same digest, although each plan is new.
        assert_eq!(plan_view(&args).unwrap().digest, reviewed);
        // As reviewed: it gets as far as connecting.
        match run(&args, &reviewed) {
            Err(RunError::Failed(e)) => assert!(e.contains("HOPPINTESTUNSET"), "{e}"),
            other => panic!("{other:?}"),
        }
        std::fs::write(&file, "YM,AMOUNT\n202611,999\n").unwrap();
        assert_eq!(run(&args, &reviewed).unwrap_err(), RunError::Changed);
    }
}
