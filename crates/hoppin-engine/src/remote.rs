//! Files elsewhere: `s3://bucket/key` (see below) and
//! `sftp://user@host/path` ([`crate::sftp`]) in any file step, and
//! `https://...` ([`crate::download`]) in input steps.
//!
//! An input is downloaded to a temporary folder before the run opens it;
//! an output is written there and uploaded once every output of the run
//! has committed. Credentials come from the environment, as for the AWS
//! command line: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//! `AWS_SESSION_TOKEN`, `AWS_REGION`, and `AWS_ENDPOINT_URL` for MinIO and
//! other S3-compatible storage.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use object_store::aws::{AmazonS3, AmazonS3Builder, S3CopyIfNotExists};
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutPayload, WriteMultipart};

/// Uploads up to this size go in one request; larger ones in parts.
const SINGLE_PUT: u64 = 16 * 1024 * 1024;
/// Part size of a multipart upload.
const PART: usize = 8 * 1024 * 1024;

/// A file somewhere other than the local disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remote {
    S3 {
        bucket: String,
        key: String,
    },
    Sftp(crate::sftp::SftpFile),
    /// Read only.
    Web(crate::download::WebFile),
}

impl Remote {
    /// `None` for a local path; an error for a remote URL that is not
    /// complete.
    pub fn parse(s: &str) -> Option<Result<Remote, String>> {
        if let Some(f) = crate::sftp::SftpFile::parse(s) {
            return Some(f.map(Remote::Sftp));
        }
        if let Some(f) = crate::download::WebFile::parse(s) {
            return Some(f.map(Remote::Web));
        }
        let rest = s.strip_prefix("s3://")?;
        Some(match rest.split_once('/') {
            Some((bucket, key)) if !bucket.is_empty() && !key.is_empty() && !key.ends_with('/') => {
                Ok(Remote::S3 {
                    bucket: bucket.to_string(),
                    key: key.to_string(),
                })
            }
            _ => Err(format!(
                "`{s}` is not a file in S3; write s3://bucket/folder/file.csv"
            )),
        })
    }

    /// The file name (last part of the key).
    pub fn file_name(&self) -> &str {
        match self {
            Remote::S3 { key, .. } => key.rsplit('/').next().unwrap_or(key),
            Remote::Sftp(f) => f.file_name(),
            Remote::Web(f) => f.file_name(),
        }
    }

    /// Copies the remote file to `to`.
    pub fn download(&self, to: &Path) -> Result<(), String> {
        match self {
            Remote::S3 { bucket, key } => {
                let store = s3(bucket).map_err(|e| self.err(e))?;
                let path = ObjectPath::from(key.as_str());
                rt()?.block_on(async {
                    let got = store.get(&path).await.map_err(|e| self.store_err(e))?;
                    let bytes = got.bytes().await.map_err(|e| self.store_err(e))?;
                    std::fs::write(to, &bytes).map_err(|e| format!("{}: {e}", to.display()))
                })
            }
            Remote::Sftp(f) => f.download(to),
            Remote::Web(f) => f.download(to),
        }
    }

    /// Copies the local file `from` to the remote place, replacing what is
    /// there.
    pub fn upload(&self, from: &Path) -> Result<(), String> {
        match self {
            Remote::S3 { bucket, key } => {
                let store = s3(bucket).map_err(|e| self.err(e))?;
                let path = ObjectPath::from(key.as_str());
                let size = std::fs::metadata(from)
                    .map_err(|e| format!("{}: {e}", from.display()))?
                    .len();
                rt()?.block_on(async {
                    if size <= SINGLE_PUT {
                        let bytes =
                            std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
                        store
                            .put(&path, PutPayload::from(bytes))
                            .await
                            .map_err(|e| self.store_err(e))?;
                        return Ok(());
                    }
                    let upload = store
                        .put_multipart(&path)
                        .await
                        .map_err(|e| self.store_err(e))?;
                    let mut w = WriteMultipart::new_with_chunk_size(upload, PART);
                    let mut file = std::fs::File::open(from)
                        .map_err(|e| format!("{}: {e}", from.display()))?;
                    let mut buf = vec![0u8; PART];
                    loop {
                        let n = file
                            .read(&mut buf)
                            .map_err(|e| format!("{}: {e}", from.display()))?;
                        if n == 0 {
                            break;
                        }
                        w.wait_for_capacity(4)
                            .await
                            .map_err(|e| self.store_err(e))?;
                        w.write(&buf[..n]);
                    }
                    w.finish().await.map_err(|e| self.store_err(e))?;
                    Ok(())
                })
            }
            Remote::Sftp(f) => f.upload(from),
            Remote::Web(_) => Err(format!(
                "{self}: writing to a web address is not supported; write to a local file, s3:// or sftp://, or send rows with an `http` step"
            )),
        }
    }

    /// Publish a file using a conditional write at the destination.
    pub fn upload_new(&self, from: &Path) -> Result<(), String> {
        let Remote::S3 { bucket, key } = self else {
            return Err("publish-s3 needs an s3:// object URL".into());
        };
        let size = std::fs::metadata(from)
            .map_err(|e| format!("{}: {e}", from.display()))?
            .len();
        if size == 0 {
            return Err(format!("{} is empty", from.display()));
        }
        let path = ObjectPath::from(key.as_str());
        let store = s3_with_conditional_copy(bucket, true).map_err(|e| self.err(e))?;
        if size <= SINGLE_PUT {
            let mut bytes = Vec::new();
            std::fs::File::open(from)
                .and_then(|file| file.take(SINGLE_PUT + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("{}: {e}", from.display()))?;
            if bytes.len() as u64 != size {
                return Err(format!(
                    "{} changed while preparing the upload",
                    from.display()
                ));
            }
            return rt()?.block_on(async {
                store
                    .put_opts(&path, PutPayload::from(bytes), PutMode::Create.into())
                    .await
                    .map_err(|e| self.store_err(e))?;
                Ok(())
            });
        }
        let temporary = Remote::S3 {
            bucket: bucket.clone(),
            key: format!(
                "__hoppin_publish/{:016x}{:016x}",
                fastrand::u64(..),
                fastrand::u64(..)
            ),
        };
        let Remote::S3 { key, .. } = &temporary else {
            unreachable!()
        };
        let temporary_path = ObjectPath::from(key.as_str());
        temporary.upload(from)?;
        let copied = rt()?.block_on(async {
            store
                .copy_if_not_exists(&temporary_path, &path)
                .await
                .map_err(|e| self.store_err(e))
        });
        let _ = temporary.delete();
        copied
    }

    /// Deletes the remote file (S3 only; nothing to do if it is gone).
    pub fn delete(&self) -> Result<(), String> {
        match self {
            Remote::S3 { bucket, key } => {
                let store = s3(bucket).map_err(|e| self.err(e))?;
                let path = ObjectPath::from(key.as_str());
                rt()?.block_on(async {
                    match store.delete(&path).await {
                        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                        Err(e) => Err(self.store_err(e)),
                    }
                })
            }
            Remote::Sftp(_) => Err(format!("{self}: deleting SFTP files is not supported")),
            Remote::Web(_) => Err(format!("{self}: deleting web files is not supported")),
        }
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        format!("{self}: {e}")
    }

    fn store_err(&self, e: object_store::Error) -> String {
        match e {
            object_store::Error::NotFound { .. } => format!("{self} does not exist"),
            object_store::Error::Unauthenticated { .. }
            | object_store::Error::PermissionDenied { .. } => format!(
                "{self}: access denied ({e}); check AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY \
                 and AWS_REGION, and that the key may read or write this bucket"
            ),
            e => format!("{self}: {e}"),
        }
    }
}

impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Remote::S3 { bucket, key } => write!(f, "s3://{bucket}/{key}"),
            Remote::Sftp(s) => s.fmt(f),
            Remote::Web(w) => w.fmt(f),
        }
    }
}

fn rt() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

/// An S3 client for `bucket`, configured from the environment.
fn s3(bucket: &str) -> Result<AmazonS3, String> {
    s3_with_conditional_copy(bucket, false)
}

fn s3_with_conditional_copy(bucket: &str, conditional_copy: bool) -> Result<AmazonS3, String> {
    let mut b = AmazonS3Builder::from_env().with_bucket_name(bucket);
    let endpoint = std::env::var("AWS_ENDPOINT_URL_S3")
        .or_else(|_| std::env::var("AWS_ENDPOINT_URL"))
        .ok()
        .filter(|e| !e.is_empty());
    if let Some(e) = endpoint {
        // S3-compatible storage (MinIO, Ceph, ...) usually wants
        // path-style URLs, and may be plain HTTP inside a network.
        b = b
            .with_allow_http(e.starts_with("http://"))
            .with_virtual_hosted_style_request(false)
            .with_endpoint(e);
    }
    if std::env::var("AWS_REGION").is_err()
        && let Ok(r) = std::env::var("AWS_DEFAULT_REGION")
    {
        b = b.with_region(r);
    }
    if conditional_copy {
        b = b.with_copy_if_not_exists(S3CopyIfNotExists::Multipart);
    }
    b.build()
        .map_err(|e| format!("{e}; set AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY and AWS_REGION"))
}

/// A temporary folder for the remote files of one run, removed when the
/// last endpoint that uses it is dropped.
#[derive(Debug)]
pub struct Staging {
    dir: PathBuf,
}

impl Staging {
    pub fn new() -> Result<Arc<Staging>, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hoppin-remote-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Arc::new(Staging { dir }))
    }

    /// A local path for the `n`-th remote file, keeping its name (the
    /// extension decides nothing, but messages read better).
    pub fn path(&self, n: usize, remote: &Remote) -> PathBuf {
        self.dir.join(n.to_string()).join(remote.file_name())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Creates the parent folder of a staged file.
pub fn prepare_parent(path: &Path) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(Remote::parse("data/売上.csv"), None);
        let r = Remote::parse("s3://bucket/2026/売上.csv").unwrap().unwrap();
        assert_eq!(
            r,
            Remote::S3 {
                bucket: "bucket".into(),
                key: "2026/売上.csv".into()
            }
        );
        assert_eq!(r.file_name(), "売上.csv");
        assert_eq!(r.to_string(), "s3://bucket/2026/売上.csv");
        for bad in ["s3://bucket", "s3://bucket/", "s3:///x.csv", "s3://b/dir/"] {
            assert!(
                Remote::parse(bad)
                    .unwrap()
                    .unwrap_err()
                    .contains("s3://bucket/"),
                "{bad}"
            );
        }
    }
}
