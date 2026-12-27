//! Files elsewhere: `s3://bucket/key`, `az://container/path` (Azure Blob
//! Storage), `gs://bucket/path` (Google Cloud Storage),
//! `sftp://user@host/path` ([`crate::sftp`]) and `ftp://` or `ftps://`
//! (`crate::ftp`) in any file step, and
//! `https://...` ([`crate::download`]) in input steps.
//!
//! An input is downloaded to a temporary folder before the run opens it;
//! an output is written there and uploaded once every output of the run
//! has committed. Credentials come from the environment, as for the AWS
//! command line: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//! `AWS_SESSION_TOKEN`, `AWS_REGION`, and `AWS_ENDPOINT_URL` for MinIO and
//! other S3-compatible storage. Azure reads `AZURE_STORAGE_ACCOUNT` (or
//! `AZURE_STORAGE_ACCOUNT_NAME`) with `AZURE_STORAGE_KEY`, a SAS token or a
//! service principal; Google Cloud reads `GOOGLE_APPLICATION_CREDENTIALS`
//! or `GOOGLE_SERVICE_ACCOUNT`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use object_store::aws::{AmazonS3, AmazonS3Builder, S3CopyIfNotExists};
use object_store::azure::{AzureConfigKey, MicrosoftAzureBuilder};
use object_store::gcp::GoogleCloudStorageBuilder;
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
    /// Azure Blob Storage.
    Azure {
        container: String,
        key: String,
    },
    /// Google Cloud Storage.
    Gcs {
        bucket: String,
        key: String,
    },
    Sftp(crate::sftp::SftpFile),
    /// FTP or FTPS.
    Ftp(crate::ftp::FtpFile),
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
        if let Some(f) = crate::ftp::FtpFile::parse(s) {
            return Some(f.map(Remote::Ftp));
        }
        if let Some(f) = crate::download::WebFile::parse(s) {
            return Some(f.map(Remote::Web));
        }
        let (scheme, rest) = ["s3://", "az://", "gs://"]
            .into_iter()
            .find_map(|p| Some((p, s.strip_prefix(p)?)))?;
        Some(match rest.split_once('/') {
            Some((bucket, key)) if !bucket.is_empty() && !key.is_empty() && !key.ends_with('/') => {
                let (bucket, key) = (bucket.to_string(), key.to_string());
                Ok(match scheme {
                    "az://" => Remote::Azure {
                        container: bucket,
                        key,
                    },
                    "gs://" => Remote::Gcs { bucket, key },
                    _ => Remote::S3 { bucket, key },
                })
            }
            _ => Err(match scheme {
                "az://" => format!(
                    "`{s}` is not a file in Azure Blob Storage; write az://container/folder/file.csv"
                ),
                "gs://" => format!(
                    "`{s}` is not a file in Google Cloud Storage; write gs://bucket/folder/file.csv"
                ),
                _ => format!("`{s}` is not a file in S3; write s3://bucket/folder/file.csv"),
            }),
        })
    }

    /// The key as written. `ObjectPath::from` would percent-encode it, so
    /// `売上.csv` would be stored under another name.
    fn object_path(&self, key: &str) -> Result<ObjectPath, String> {
        ObjectPath::parse(key).map_err(|e| self.err(e))
    }

    /// The object store that holds this file, and its path there.
    fn store(&self) -> Result<(Box<dyn ObjectStore>, ObjectPath), String> {
        let (store, key): (Box<dyn ObjectStore>, &str) = match self {
            Remote::S3 { bucket, key } => (Box::new(s3(bucket).map_err(|e| self.err(e))?), key),
            Remote::Azure { container, key } => {
                (Box::new(azure(container).map_err(|e| self.err(e))?), key)
            }
            Remote::Gcs { bucket, key } => (Box::new(gcs(bucket).map_err(|e| self.err(e))?), key),
            Remote::Sftp(_) | Remote::Ftp(_) | Remote::Web(_) => {
                return Err(self.err("not an object store"));
            }
        };
        Ok((store, self.object_path(key)?))
    }

    /// The file name (last part of the key).
    pub fn file_name(&self) -> &str {
        match self {
            Remote::S3 { key, .. } | Remote::Azure { key, .. } | Remote::Gcs { key, .. } => {
                key.rsplit('/').next().unwrap_or(key)
            }
            Remote::Sftp(f) => f.file_name(),
            Remote::Ftp(f) => f.file_name(),
            Remote::Web(f) => f.file_name(),
        }
    }

    /// Copies the remote file to `to`.
    pub fn download(&self, to: &Path) -> Result<(), String> {
        match self {
            Remote::S3 { .. } | Remote::Azure { .. } | Remote::Gcs { .. } => {
                let (store, path) = self.store()?;
                rt()?.block_on(async {
                    let got = store.get(&path).await.map_err(|e| self.store_err(e))?;
                    let bytes = got.bytes().await.map_err(|e| self.store_err(e))?;
                    std::fs::write(to, &bytes).map_err(|e| format!("{}: {e}", to.display()))
                })
            }
            Remote::Sftp(f) => f.download(to),
            Remote::Ftp(f) => f.download(to),
            Remote::Web(f) => f.download(to),
        }
    }

    /// Copies the local file `from` to the remote place, replacing what is
    /// there.
    pub fn upload(&self, from: &Path) -> Result<(), String> {
        match self {
            Remote::S3 { .. } | Remote::Azure { .. } | Remote::Gcs { .. } => {
                let (store, path) = self.store()?;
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
            Remote::Ftp(f) => f.upload(from),
            Remote::Web(_) => Err(format!(
                "{self}: writing to a web address is not supported; write to a local file, s3://, az://, gs://, sftp:// or ftp://, or send rows with an `http` step"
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
        let path = self.object_path(key)?;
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
        let temporary_path = self.object_path(key)?;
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

    /// Deletes the remote file (object storage only; nothing to do if it is
    /// gone).
    pub fn delete(&self) -> Result<(), String> {
        match self {
            Remote::S3 { .. } | Remote::Azure { .. } | Remote::Gcs { .. } => {
                let (store, path) = self.store()?;
                rt()?.block_on(async {
                    match store.delete(&path).await {
                        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                        Err(e) => Err(self.store_err(e)),
                    }
                })
            }
            Remote::Sftp(_) => Err(format!("{self}: deleting SFTP files is not supported")),
            Remote::Ftp(_) => Err(format!("{self}: deleting FTP files is not supported")),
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
                "{self}: access denied ({e}); check {}",
                match self {
                    Remote::Azure { .. } =>
                        "AZURE_STORAGE_ACCOUNT and AZURE_STORAGE_KEY (or the SAS token), and \
                         that they may read or write this container",
                    Remote::Gcs { .. } =>
                        "GOOGLE_APPLICATION_CREDENTIALS, and that the account may read or \
                         write this bucket",
                    _ =>
                        "AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY and AWS_REGION, and that the \
                         key may read or write this bucket",
                }
            ),
            e => format!("{self}: {e}"),
        }
    }
}

impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Remote::S3 { bucket, key } => write!(f, "s3://{bucket}/{key}"),
            Remote::Azure { container, key } => write!(f, "az://{container}/{key}"),
            Remote::Gcs { bucket, key } => write!(f, "gs://{bucket}/{key}"),
            Remote::Sftp(s) => s.fmt(f),
            Remote::Ftp(s) => s.fmt(f),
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

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// An Azure Blob Storage client for `container`, configured from the
/// environment (the Azure CLI's variable names work too).
fn azure(container: &str) -> Result<impl ObjectStore, String> {
    let mut b = MicrosoftAzureBuilder::from_env().with_container_name(container);
    if env("AZURE_STORAGE_ACCOUNT_NAME").is_none()
        && let Some(a) = env("AZURE_STORAGE_ACCOUNT")
    {
        b = b.with_account(a);
    }
    if env("AZURE_STORAGE_ACCOUNT_KEY").is_none()
        && let Some(k) = env("AZURE_STORAGE_KEY")
    {
        b = b.with_access_key(k);
    }
    // Azurite and other local stand-ins.
    if let Some(e) = env("AZURE_STORAGE_ENDPOINT") {
        b = b
            .with_allow_http(e.starts_with("http://"))
            .with_config(AzureConfigKey::Endpoint, e);
    }
    b.build().map_err(|e| {
        format!("{e}; set AZURE_STORAGE_ACCOUNT and AZURE_STORAGE_KEY (or a SAS token)")
    })
}

/// A Google Cloud Storage client for `bucket`, configured from the
/// environment.
fn gcs(bucket: &str) -> Result<impl ObjectStore, String> {
    GoogleCloudStorageBuilder::from_env()
        .with_bucket_name(bucket)
        .build()
        .map_err(|e| {
            format!("{e}; set GOOGLE_APPLICATION_CREDENTIALS to a service account key file")
        })
}

/// A temporary folder for the remote files of one run, removed when the
/// last endpoint that uses it is dropped.
#[derive(Debug)]
pub struct Staging {
    dir: PathBuf,
}

impl Staging {
    pub fn new() -> Result<Arc<Staging>, String> {
        let dir = crate::private::dir("hoppin-remote-")
            .map_err(|e| format!("cannot create a temporary folder: {e}"))?;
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
    fn azure_and_google_urls() {
        for url in ["az://container/2026/a.csv", "gs://bucket/2026/a.csv"] {
            let r = Remote::parse(url).unwrap().unwrap();
            assert_eq!((r.file_name(), r.to_string().as_str()), ("a.csv", url));
        }
        for bad in ["az://container", "gs://bucket/dir/"] {
            assert!(Remote::parse(bad).unwrap().is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_keep_their_characters() {
        let r = Remote::parse("s3://b/2026/売上 (1).csv").unwrap().unwrap();
        assert_eq!(
            r.object_path("2026/売上 (1).csv").unwrap().as_ref(),
            "2026/売上 (1).csv"
        );
    }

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
