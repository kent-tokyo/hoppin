//! Helpers shared by the tests in this folder.

/// An empty folder of this name under the system's temporary folder.
pub(crate) fn fresh_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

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
