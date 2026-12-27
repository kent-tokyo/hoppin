use super::*;
use crate::{pipeline, run::RunState};
fn definition() -> pipeline::Pipeline {
    pipeline::parse_text(
        r#"
name='quality hold'
[[steps]]
name='input'
type='data-grid'
columns=['id']
rows=[['A'],['B']]
[[steps]]
name='gate'
type='quality-gate'
rules=[{name='volume',metric='row-count',max='1',action='hold'}]
[[steps]]
name='end'
type='pass'
"#,
    )
    .pipeline
    .unwrap()
}
async fn pending(s: &Store, base: &std::path::Path) -> u64 {
    let p = definition();
    let id = s.begin(&p, 1, &history::Origin::default()).await.unwrap();
    let mut answer = run::run(&p, &[], base);
    assert!(answer.quality_review.is_some());
    answer.state = Some(RunState::AwaitingReview);
    s.finish(id, &answer).await.unwrap();
    id
}
#[tokio::test]
async fn pending_decisions_survive_restart_and_history_retention() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("history.sqlite");
    let s = Store::open(&path, 1).await.unwrap();
    let id = pending(&s, d.path()).await;
    assert_eq!(s.quality_list().await.unwrap()[0].requests[0].rows, 2);
    s.purge(history::now_millis() + 7 * 86_400_000)
        .await
        .unwrap();
    assert!(s.answer(id).await.unwrap().is_some());
    s.pool.close().await;
    drop(s);
    let s = Store::open(&path, 1).await.unwrap();
    let list = s.quality_list().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].status, "pending");
    assert_eq!(list[0].run_id, id);
}
#[tokio::test]
async fn concurrent_decisions_have_one_winner_and_interrupted_loads_are_not_retried() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("history.sqlite");
    let s = Store::open(&path, 0).await.unwrap();
    let id = pending(&s, d.path()).await;
    let (a, b) = tokio::join!(
        s.claim_quality(id, "resuming", "reviewer A", "accepted volume"),
        s.claim_quality(id, "rejected", "reviewer B", "declined volume")
    );
    assert_ne!(a.unwrap(), b.unwrap());
    let status = s.quality_list().await.unwrap().remove(0).status;
    s.pool.close().await;
    drop(s);
    let s = Store::open(&path, 0).await.unwrap();
    let entry = s.quality_list().await.unwrap().remove(0);
    assert_eq!(
        entry.status,
        if status == "resuming" {
            "interrupted"
        } else {
            "rejected"
        }
    );
    assert!(
        !s.claim_quality(id, "resuming", "reviewer", "retry")
            .await
            .unwrap()
    );
    assert!(entry.reason.is_some());
    assert!(entry.decided_by.is_some());
}
#[tokio::test]
async fn resumed_run_completion_closes_the_original_decision() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("history.sqlite"), 0)
        .await
        .unwrap();
    let id = pending(&s, d.path()).await;
    assert!(
        s.claim_quality(id, "resuming", "reviewer", "checked")
            .await
            .unwrap()
    );
    let child = s
        .begin(
            &definition(),
            2,
            &history::Origin {
                again_of: Some(id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE quality_reviews SET resumed_run=? WHERE run_id=?")
        .bind(child as i64)
        .bind(id as i64)
        .execute(&s.pool)
        .await
        .unwrap();
    s.finish(
        child,
        &run::RunAnswer {
            state: Some(RunState::Ok),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let entry = s.quality_list().await.unwrap().remove(0);
    assert_eq!(entry.status, "finished");
    assert_eq!(entry.resumed_run, Some(child));
}
#[tokio::test]
async fn non_administrators_cannot_list_or_decide_quality_exceptions() {
    let who = Who(Some(crate::users::User {
        name: "reader".into(),
        admin: false,
        roles: vec![],
        must_change: false,
    }));
    assert_eq!(
        list(Extension(who.clone())).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        decide(
            Extension(who),
            Path(1),
            Json(Decision {
                decision: "approve".into(),
                reason: "checked".into(),
                secrets: vec![]
            })
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}

#[test]
fn signed_in_authors_cannot_review_their_own_run() {
    let admin = Who(Some(crate::users::User {
        name: "author".into(),
        admin: true,
        roles: vec![],
        must_change: false,
    }));
    assert!(!may_review(&admin, Some("author")));
    assert!(may_review(&admin, Some("another")));
    assert!(may_review(&admin, None));
    assert!(may_review(&Who(None), None));
}

#[test]
fn literal_credential_defaults_are_rejected_before_a_reviewable_run_starts() {
    let mut p = definition();
    p.parameters
        .push(("DB_PASSWORD".into(), "literal-example-only".into()));
    let d = tempfile::tempdir().unwrap();
    let answer = run::run(&p, &[], d.path());
    assert!(
        answer
            .problem
            .unwrap()
            .message
            .contains("literal credentials")
    );
    assert!(answer.quality_review.is_none());
}

#[tokio::test]
async fn recent_decisions_keep_their_audit_even_when_the_original_run_is_old() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("history.sqlite"), 1)
        .await
        .unwrap();
    let id = pending(&s, d.path()).await;
    assert!(
        s.claim_quality(id, "rejected", "reviewer", "retained decision")
            .await
            .unwrap()
    );
    s.purge(history::now_millis() + 43_200_000).await.unwrap();
    assert!(s.quality_entry(id).await.unwrap().is_some());
    s.purge(history::now_millis() + 2 * 86_400_000)
        .await
        .unwrap();
    assert!(s.quality_entry(id).await.unwrap().is_none());
}
