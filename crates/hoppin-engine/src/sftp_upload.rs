//! `sftp-upload`: sends each row's local file to an SFTP server, as Apache
//! Hop's SFTP Put transform. Rows pass through unchanged.

use std::path::{Path, PathBuf};

use hoppin_core::data::{DataError, Location, Row, Schema, Value};

use crate::sftp::SftpFile;
use crate::transform::{Outcome, Transform};

/// What happens to a local file once it is on the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum After {
    #[default]
    Keep,
    Delete,
    /// Move it into the folder named in this column.
    MoveTo(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpUploadOptions {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: Option<String>,
    /// Column with the local file.
    pub source: String,
    /// Column with the folder on the server.
    pub folder: String,
    /// Column with the name on the server (`None`: the local file's name).
    pub name: Option<String>,
    pub after: After,
}

pub struct SftpUpload {
    step: String,
    spec: SftpUploadOptions,
    source: usize,
    folder: usize,
    name: Option<usize>,
    move_to: Option<usize>,
}

impl SftpUpload {
    pub fn new(step: &str, spec: SftpUploadOptions) -> SftpUpload {
        SftpUpload {
            step: step.to_string(),
            spec,
            source: 0,
            folder: 0,
            name: None,
            move_to: None,
        }
    }

    fn error(&self, reason: String) -> DataError {
        DataError::new(
            Location::default(),
            format!("step `{}`: {reason}", self.step),
        )
    }

    fn text(&self, row: &Row, at: usize, what: &str) -> Result<String, DataError> {
        match &row.values[at] {
            Value::Text(t) if !t.is_empty() => Ok(t.clone()),
            Value::Null | Value::Text(_) => {
                Err(self.error(format!("row {}: the {what} is empty", row.row)))
            }
            other => Ok(other.to_string()),
        }
    }

    /// The file on the server a row's file goes to.
    fn target(&self, folder: &str, name: &str) -> Result<SftpFile, String> {
        let port = self
            .spec
            .port
            .trim()
            .parse()
            .map_err(|_| format!("`{}` is not a port number", self.spec.port))?;
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(format!("`{name}` is not a file name"));
        }
        let folder = folder.trim_end_matches('/');
        Ok(SftpFile {
            user: self.spec.user.clone(),
            password: self.spec.password.clone(),
            host: self.spec.host.clone(),
            port,
            path: match folder {
                "" => format!("/{name}"),
                f => format!("{f}/{name}"),
            },
        })
    }
}

/// Moves a file into `folder`, which is created if missing. An existing file
/// there is not replaced.
fn move_into(file: &Path, folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let to = folder.join(file.file_name().ok_or("the file has no name")?);
    if to.exists() {
        return Err(format!("{} already exists", to.display()));
    }
    if std::fs::rename(file, &to).is_err() {
        std::fs::copy(file, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        std::fs::remove_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

impl Transform for SftpUpload {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let find = |n: &str| {
            input
                .index_of(n)
                .ok_or_else(|| self.error(crate::suggest::unknown_column(n, input)))
        };
        let source = find(&self.spec.source)?;
        let folder = find(&self.spec.folder)?;
        let name = self.spec.name.as_deref().map(find).transpose()?;
        let move_to = match &self.spec.after {
            After::MoveTo(c) => Some(find(c)?),
            _ => None,
        };
        (self.source, self.folder, self.name, self.move_to) = (source, folder, name, move_to);
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let local = PathBuf::from(self.text(&row, self.source, "local file")?);
        let folder = self.text(&row, self.folder, "server folder")?;
        let name = match self.name {
            Some(i) => self.text(&row, i, "server file name")?,
            None => local
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        // Checked before anything is sent.
        let move_to = match self.move_to {
            Some(i) => Some(PathBuf::from(self.text(&row, i, "folder to move to")?)),
            None => None,
        };
        if !local.is_file() {
            return Err(self.error(format!("{} is not a file", local.display())));
        }
        self.target(&folder, &name)
            .and_then(|t| t.upload(&local))
            .map_err(|e| self.error(e))?;
        match (&self.spec.after, move_to) {
            (After::Delete, _) => std::fs::remove_file(&local)
                .map_err(|e| self.error(format!("{}: {e}", local.display())))?,
            (_, Some(to)) => move_into(&local, &to).map_err(|e| self.error(e))?,
            _ => {}
        }
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload() -> SftpUpload {
        SftpUpload::new(
            "put",
            SftpUploadOptions {
                host: "h".into(),
                port: "2222".into(),
                user: "u".into(),
                password: None,
                source: "f".into(),
                folder: "d".into(),
                name: None,
                after: After::Keep,
            },
        )
    }

    #[test]
    fn the_target_joins_folder_and_name() {
        let u = upload();
        assert_eq!(u.target("/in/", "a.csv").unwrap().path, "/in/a.csv");
        assert_eq!(u.target("/", "a.csv").unwrap().path, "/a.csv");
        assert_eq!(u.target("in", "a.csv").unwrap().port, 2222);
        assert!(u.target("in", "../a").is_err());
    }

    #[test]
    fn a_moved_file_does_not_replace_another() {
        let dir = std::env::temp_dir().join(format!("hoppin-sftp-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), "1").unwrap();
        move_into(&dir.join("a"), &dir.join("done")).unwrap();
        std::fs::write(dir.join("a"), "2").unwrap();
        assert!(move_into(&dir.join("a"), &dir.join("done")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("done/a")).unwrap(), "1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
