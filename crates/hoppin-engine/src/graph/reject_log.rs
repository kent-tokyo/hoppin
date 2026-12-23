//! The CSV file of rejected rows.

use super::*;

/// Rejected rows as CSV (UTF-8 with BOM, for spreadsheets): `step`, `file`,
/// `row`, `column`, `reason`, then the row's values. Created at the first
/// rejected row.
pub(super) struct RejectLog {
    pub(super) path: std::path::PathBuf,
    pub(super) out: Option<std::io::BufWriter<std::fs::File>>,
    pub(super) journal_path: Option<std::path::PathBuf>,
    pub(super) journal: Option<std::io::BufWriter<std::fs::File>>,
    pub(super) next_id: u64,
    pub(super) failed: bool,
}

impl RejectLog {
    pub(super) fn write(&mut self, step: &str, r: &Rejected, typed: Option<(&Schema, &Row)>) {
        use std::io::Write;
        if self.failed {
            return;
        }
        if self.out.is_none() {
            let opened = std::fs::File::create(&self.path).map(std::io::BufWriter::new);
            match opened {
                Ok(mut w) => {
                    if w.write_all(b"\xEF\xBB\xBFstep,file,row,column,reason,values\r\n")
                        .is_err()
                    {
                        self.failed = true;
                        return;
                    }
                    self.out = Some(w);
                }
                Err(_) => {
                    self.failed = true;
                    return;
                }
            }
        }
        let mut fields: Vec<String> = vec![
            step.to_string(),
            r.location.file.clone().unwrap_or_default(),
            r.location.row.map(|x| x.to_string()).unwrap_or_default(),
            r.location.column.clone().unwrap_or_default(),
            r.reason.clone(),
        ];
        fields.extend(r.raw.iter().cloned());
        let line = fields
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",");
        let w = self.out.as_mut().expect("opened above");
        if write!(w, "{line}\r\n").is_err() {
            self.failed = true;
        }
        if let Some(path) = &self.journal_path {
            if self.journal.is_none() {
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                {
                    Ok(file) => self.journal = Some(std::io::BufWriter::new(file)),
                    Err(_) => {
                        self.failed = true;
                        return;
                    }
                }
            }
            self.next_id += 1;
            let (schema, row) = match typed {
                Some((schema, row)) => {
                    let mut bytes = Vec::new();
                    crate::spill::encode(row, &mut bytes);
                    (
                        Some(schema),
                        Some(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                    )
                }
                None => (None, None),
            };
            let record = serde_json::json!({"id": self.next_id, "step": step, "rejected": r, "schema": schema, "row": row});
            if serde_json::to_writer(self.journal.as_mut().expect("open"), &record).is_err()
                || writeln!(self.journal.as_mut().expect("open")).is_err()
            {
                self.failed = true;
            }
        }
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        use std::io::Write;
        if let Some(w) = self.out.as_mut()
            && w.flush().and_then(|()| w.get_ref().sync_all()).is_err()
        {
            self.failed = true;
        }
        if let Some(w) = self.journal.as_mut()
            && w.flush().and_then(|()| w.get_ref().sync_all()).is_err()
        {
            self.failed = true;
        }
        if self.failed {
            return Err(format!(
                "cannot write rejected rows to {}",
                self.path.display()
            ));
        }
        Ok(())
    }
}

pub(super) fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}
