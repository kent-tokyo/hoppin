//! Temporary files for Snowflake bulk loading, in the Amazon S3, Azure Blob
//! Storage or Google Cloud Storage folder behind an external stage.

use hoppin_snowflake::StageFiles;
use std::path::Path;
use std::time::Instant;

/// Validated SQL stage name and the storage folder it resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageLocation {
    pub location: String,
    pub url: String,
    name: String,
    folder: String,
}

impl StageLocation {
    pub fn parse(stage: &str, url: &str) -> Result<Self, String> {
        let location = stage.trim().trim_end_matches('/');
        let url = url.trim().trim_end_matches('/');
        let rest = location
            .strip_prefix('@')
            .ok_or("stage must start with @")?;
        let (name, folder) = rest.split_once('/').unwrap_or((rest, ""));
        let valid_id = |id: &str| {
            let mut chars = id.chars();
            matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        };
        let parts: Vec<_> = name.split('.').collect();
        if !(1..=3).contains(&parts.len()) || !parts.iter().all(|p| valid_id(p)) {
            return Err("stage must be an unquoted Snowflake stage name, optionally qualified by database and schema".into());
        }
        let valid_path = |path: &str| {
            path.is_empty()
                || path.split('/').all(|part| {
                    !part.is_empty()
                        && part != "."
                        && part != ".."
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                })
        };
        if !valid_path(folder) || folder.contains("--") {
            return Err("stage folder contains an unsupported path component".into());
        }
        let (scheme, rest) = ["s3://", "az://", "gs://"]
            .into_iter()
            .find_map(|scheme| Some((scheme, url.strip_prefix(scheme)?)))
            .ok_or("stage-url must be an s3://, az:// or gs:// folder")?;
        let (bucket, path) = rest.split_once('/').unwrap_or((rest, ""));
        if bucket.is_empty()
            || !bucket.chars().all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, '-' | '.')
                    || (c == '_' && scheme == "gs://")
            })
            || !valid_path(path)
        {
            return Err(format!(
                "stage-url must be an {scheme} bucket or container and folder without special path components"
            ));
        }
        Ok(Self {
            location: location.into(),
            url: url.into(),
            name: name.into(),
            folder: folder.into(),
        })
    }

    /// Verify the stage URL before uploading any files. Fail closed if the
    /// role cannot describe it or Snowflake returns an unexpected value.
    pub async fn check<E: hoppin_snowflake::Executor>(
        &self,
        session: &mut E,
    ) -> Result<(), String> {
        let account = ["AZURE_STORAGE_ACCOUNT_NAME", "AZURE_STORAGE_ACCOUNT"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
        self.check_account(session, account.as_deref()).await
    }

    /// [`check`](Self::check), with the Azure storage account the files are
    /// uploaded to.
    async fn check_account<E: hoppin_snowflake::Executor>(
        &self,
        session: &mut E,
        account: Option<&str>,
    ) -> Result<(), String> {
        let sql = format!(
            "DESCRIBE STAGE {} ->> SELECT GET(PARSE_JSON(\"property_value\"), 0)::STRING FROM $1 WHERE \"property\" = 'URL'",
            self.name
        );
        let values = session
            .query_strings(&sql)
            .await
            .map_err(|e| format!("cannot describe Snowflake stage {}: {e}", self.name))?
            .ok_or("Snowflake did not return the stage URL")?;
        let root = match values.as_slice() {
            [root] => own_form(root, account)?,
            _ => return Err("Snowflake stage does not have exactly one URL".into()),
        };
        let expected = if self.folder.is_empty() {
            root.clone()
        } else {
            format!("{root}/{}", self.folder)
        };
        if expected != self.url {
            return Err(format!(
                "stage-url does not match the Snowflake stage location: expected {expected}"
            ));
        }
        Ok(())
    }
}

/// The URL Snowflake reports for a stage, written the way `stage-url` takes
/// it: `gcs://` is `gs://`, and `azure://ACCOUNT.blob.core.windows.net/…` is
/// `az://…` when `account` is the account the files are uploaded to.
fn own_form(root: &str, account: Option<&str>) -> Result<String, String> {
    let root = root.trim_end_matches('/');
    if root.starts_with("s3://") {
        return Ok(root.into());
    }
    if let Some(rest) = root.strip_prefix("gcs://") {
        return Ok(format!("gs://{rest}"));
    }
    let unsupported = || format!("Snowflake stage has an unsupported URL: {root}");
    let (host, path) = root
        .strip_prefix("azure://")
        .and_then(|rest| rest.split_once('/'))
        .ok_or_else(unsupported)?;
    let stage = host
        .strip_suffix(".blob.core.windows.net")
        .ok_or_else(unsupported)?;
    match account {
        Some(account) if account.eq_ignore_ascii_case(stage) => Ok(format!("az://{path}")),
        Some(account) => Err(format!(
            "the Snowflake stage is in the Azure storage account {stage}, \
             but AZURE_STORAGE_ACCOUNT is {account}"
        )),
        None => Err(format!(
            "set AZURE_STORAGE_ACCOUNT to {stage}, the account of the stage"
        )),
    }
}

/// A unique folder behind a Snowflake external stage. Each load gets its
/// own prefix, so concurrent loads do not see or reuse each other's files.
pub struct S3Stage {
    location: String,
    url: String,
    uploads: std::collections::VecDeque<std::thread::JoinHandle<(Result<(), String>, u128)>>,
    pub wait_ns: u128,
    pub upload_ns: u128,
    pub compression_ns: u128,
    pub bytes: u64,
    pub files: u64,
}

impl S3Stage {
    pub fn new(stage: &str, url: &str) -> S3Stage {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let folder = format!("hoppin-{}-{nanos:x}", std::process::id());
        S3Stage {
            location: format!("{}/{folder}/", stage),
            url: format!("{}/{folder}", url),
            uploads: std::collections::VecDeque::new(),
            wait_ns: 0,
            upload_ns: 0,
            compression_ns: 0,
            bytes: 0,
            files: 0,
        }
    }

    fn wait_for_upload(&mut self) -> Result<(), String> {
        let started = Instant::now();
        let (result, upload_ns) = self
            .uploads
            .pop_front()
            .expect("an upload is pending")
            .join()
            .map_err(|_| "the upload thread panicked".to_string())?;
        self.wait_ns += started.elapsed().as_nanos();
        self.upload_ns += upload_ns;
        result
    }

    fn remote(&self, name: &str) -> Result<crate::remote::Remote, String> {
        crate::remote::Remote::parse(&format!("{}/{name}", self.url))
            .unwrap_or_else(|| Err(format!("{} is not a storage folder", self.url)))
    }
}

/// Runs `f` on its own thread: the storage client starts its own runtime, which
/// cannot start inside the one running the Snowflake session.
fn off_runtime<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| s.spawn(f).join().expect("the S3 thread does not panic"))
}

impl StageFiles for S3Stage {
    fn location(&self) -> &str {
        &self.location
    }

    fn upload(&mut self, name: &str, path: &Path) -> Result<(), String> {
        const MAX_UPLOADS: usize = 4;
        if self.uploads.len() >= MAX_UPLOADS {
            self.wait_for_upload()?;
        }
        let remote = self.remote(name)?;
        self.bytes += std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        self.files += 1;
        let path = path.to_owned();
        self.uploads.push_back(std::thread::spawn(move || {
            let started = Instant::now();
            let result = remote.upload(&path);
            (result, started.elapsed().as_nanos())
        }));
        Ok(())
    }

    fn finish_uploads(&mut self) -> Result<(), String> {
        let mut error = None;
        while !self.uploads.is_empty() {
            if let Err(e) = self.wait_for_upload() {
                error.get_or_insert(e);
            }
        }
        error.map_or(Ok(()), Err)
    }

    fn record_compression_ns(&mut self, ns: u128) {
        self.compression_ns += ns;
    }

    fn remove(&mut self, names: &[String]) -> Result<(), String> {
        let remotes = names
            .iter()
            .map(|n| self.remote(n))
            .collect::<Result<Vec<_>, _>>()?;
        off_runtime(|| remotes.iter().try_for_each(|r| r.delete()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stage_locations_reject_unsafe_paths() {
        assert!(
            StageLocation::parse("@DB.PUBLIC.STAGE/folder/a-1", "s3://bucket/root/folder/a-1")
                .is_ok()
        );
        for stage in [
            "@S;DROP",
            "@S/folder/../other",
            "@S//a",
            "@S/a'",
            "@S/--comment",
            "@S
FROM @OTHER",
            "@~",
        ] {
            assert!(
                StageLocation::parse(stage, "s3://bucket/a").is_err(),
                "{stage}"
            );
        }
        for url in [
            "https://bucket/a",
            "s3://",
            "s3://bucket/a/../b",
            "s3://bucket/a?x=1",
            "s3://Bucket/path",
        ] {
            assert!(StageLocation::parse("@S", url).is_err(), "{url}");
        }
    }

    #[test]
    fn stage_location_must_match_snowflake_url() {
        struct Describe(Option<Vec<String>>);
        impl hoppin_snowflake::Executor for Describe {
            async fn execute(&mut self, _: &str) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn execute_bound(
                &mut self,
                _: &str,
                _: Vec<Option<String>>,
            ) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_i64(
                &mut self,
                _: &str,
            ) -> Result<i64, hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_strings(
                &mut self,
                sql: &str,
            ) -> Result<Option<Vec<String>>, hoppin_snowflake::exec::ExecError> {
                assert!(sql.starts_with("DESCRIBE STAGE DB.PUBLIC.S ->>"));
                Ok(self.0.clone())
            }
        }
        let rt = crate::db_step::runtime().unwrap();
        let stage = StageLocation::parse("@DB.PUBLIC.S/sub", "s3://bucket/root/sub").unwrap();
        assert!(
            rt.block_on(stage.check(&mut Describe(Some(vec!["s3://bucket/root/".into()]))))
                .is_ok()
        );
        assert!(
            rt.block_on(stage.check(&mut Describe(Some(vec!["s3://bucket/else/".into()]))))
                .unwrap_err()
                .contains("does not match")
        );
        assert!(rt.block_on(stage.check(&mut Describe(None))).is_err());
    }

    #[test]
    fn azure_and_google_stage_urls_are_compared_in_one_form() {
        assert_eq!(
            own_form("gcs://bucket/root/", None).unwrap(),
            "gs://bucket/root"
        );
        let azure = "azure://acct.blob.core.windows.net/box/root/";
        assert_eq!(own_form(azure, Some("ACCT")).unwrap(), "az://box/root");
        assert!(
            own_form(azure, Some("other"))
                .unwrap_err()
                .contains("is other")
        );
        assert!(
            own_form(azure, None)
                .unwrap_err()
                .contains("AZURE_STORAGE_ACCOUNT to acct")
        );
        for root in ["azure://acct.example.com/box/", "https://x/y"] {
            assert!(own_form(root, Some("acct")).is_err(), "{root}");
        }
        assert!(StageLocation::parse("@S", "az://box/root").is_ok());
        assert!(StageLocation::parse("@S", "gs://my_bucket/root").is_ok());
        assert!(StageLocation::parse("@S", "az://my_box/root").is_err());
    }

    #[test]
    fn upload_errors_wait_for_all_workers() {
        let completed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let signal = completed.clone();
        let mut stage = S3Stage {
            location: "@stage/".into(),
            url: "s3://bucket/path".into(),
            wait_ns: 0,
            upload_ns: 0,
            compression_ns: 0,
            bytes: 0,
            files: 0,
            uploads: std::collections::VecDeque::from([
                std::thread::spawn(|| (Err("upload failed".into()), 17)),
                std::thread::spawn(move || {
                    signal.store(true, std::sync::atomic::Ordering::SeqCst);
                    (Ok(()), 23)
                }),
            ]),
        };

        assert_eq!(stage.finish_uploads().unwrap_err(), "upload failed");
        assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(stage.uploads.is_empty());
        assert_eq!(stage.upload_ns, 40);
    }
}
