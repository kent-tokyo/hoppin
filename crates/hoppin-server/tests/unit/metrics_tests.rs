use super::*;

#[test]
fn records_outcomes_and_unwinding() {
    let metrics = Metrics::default();
    let active = metrics.start();
    assert!(metrics.render().contains("hoppin_runs_active 1\n"));
    active.finish(&RunAnswer::default());
    metrics.start().finish(&RunAnswer {
        state: Some(RunState::RolledBack),
        ..Default::default()
    });
    metrics.start().finish(&RunAnswer {
        state: Some(RunState::Partial),
        ..Default::default()
    });
    metrics.start().finish(&RunAnswer {
        cancelled: true,
        ..Default::default()
    });
    drop(metrics.start());
    let text = metrics.render();
    assert!(text.contains("hoppin_runs_started_total 5\n"));
    assert!(text.contains("hoppin_runs_active 0\n"));
    for outcome in ["ok", "failed", "partial", "cancelled", "interrupted"] {
        assert!(text.contains(&format!(
            "hoppin_runs_finished_total{{outcome=\"{outcome}\"}} 1\n"
        )));
    }
}
