//! Helpers shared by the tests in this folder.

pub(crate) fn sql(url: &str, statements: &[&str]) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            for s in statements {
                db.execute(s).await.unwrap();
            }
        });
}

/// Remove only this test job's ledger records after its destination is verified.
pub(crate) fn cleanup_atomic_job(url: &str, job: &str) {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    sql(
        url,
        &[&format!(
            "DELETE FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{digest}:%'"
        )],
    );
}
