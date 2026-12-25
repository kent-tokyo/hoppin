//! Writing rows to compressed stage files.

use super::*;

/// One CSV line as [`COPY_FILE_FORMAT`] reads it.
pub(super) fn csv_line(row: &[Option<String>], out: &mut Vec<u8>) {
    for (i, v) in row.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        if let Some(v) = v {
            out.push(b'"');
            let mut start = 0;
            for (index, byte) in v.bytes().enumerate() {
                if byte == b'"' {
                    out.extend_from_slice(&v.as_bytes()[start..=index]);
                    out.push(b'"');
                    start = index + 1;
                }
            }
            out.extend_from_slice(&v.as_bytes()[start..]);
            out.push(b'"');
        }
    }
    out.push(b'\n');
}

/// Bounded parallel gzip writers produce files for staged uploads.
pub(super) const STAGE_CHUNK_BYTES: usize = 256 * 1024;

pub(super) const STAGE_COMPRESSION_WORKERS: usize = 4;

pub(super) struct StageWriter {
    pub(super) dir: std::path::PathBuf,
    pub(super) names: Vec<String>,
    /// The files uploaded so far.
    pub(super) uploaded: Vec<String>,
    /// `COPY INTO` has seen the files.
    pub(super) copied: bool,
    pub(super) current: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    pub(super) buffer: Vec<u8>,
    pub(super) pending:
        std::collections::VecDeque<(String, std::thread::JoinHandle<Result<u128, String>>)>,
}

impl StageWriter {
    pub(super) fn new() -> Result<StageWriter, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // A counter too: two loads in one process can read the same clock
        // value (Windows), and one would delete the other's files.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hoppin-stage-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(StageWriter {
            dir,
            names: Vec::new(),
            uploaded: Vec::new(),
            copied: false,
            current: None,
            buffer: Vec::new(),
            pending: std::collections::VecDeque::new(),
        })
    }

    pub(super) fn write(&mut self, line: &[u8]) -> Result<(), String> {
        if self.current.is_none() {
            let name = format!("part-{:05}.csv.gz", self.names.len() + 1);
            let path = self.dir.join(&name);
            let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<u8>>(2);
            let thread = std::thread::spawn(move || {
                let file =
                    std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut writer = flate2::write::GzEncoder::new(
                    std::io::BufWriter::new(file),
                    flate2::Compression::fast(),
                );
                let mut compression_ns = 0;
                for chunk in receiver {
                    let started = std::time::Instant::now();
                    writer
                        .write_all(&chunk)
                        .map_err(|e| format!("writing a stage file: {e}"))?;
                    compression_ns += started.elapsed().as_nanos();
                }
                let started = std::time::Instant::now();
                writer
                    .finish()
                    .and_then(|b| b.into_inner().map_err(|e| e.into_error()))
                    .and_then(|f| f.sync_all())
                    .map_err(|e| format!("writing a stage file: {e}"))?;
                compression_ns += started.elapsed().as_nanos();
                Ok(compression_ns)
            });
            self.current = Some(sender);
            self.names.push(name.clone());
            self.pending.push_back((name, thread));
        }
        let mut remaining = line;
        while !remaining.is_empty() {
            let take = remaining.len().min(STAGE_CHUNK_BYTES - self.buffer.len());
            self.buffer.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            if self.buffer.len() == STAGE_CHUNK_BYTES {
                self.flush_buffer()?;
            }
        }
        Ok(())
    }

    pub(super) fn flush_buffer(&mut self) -> Result<(), String> {
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            self.current
                .as_ref()
                .expect("file open")
                .send(chunk)
                .map_err(|_| "stage compression failed".to_string())?;
        }
        Ok(())
    }

    pub(super) fn collect_one(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        let (name, thread) = self.pending.pop_front().expect("pending compression");
        let compression_ns = thread
            .join()
            .map_err(|_| "stage compression thread panicked".to_string())??;
        files.record_compression_ns(compression_ns);
        files.upload(&name, &self.dir.join(&name))?;
        self.uploaded.push(name);
        Ok(())
    }

    pub(super) fn finish_file(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        if self.current.is_none() {
            return Ok(());
        }
        self.flush_buffer()?;
        self.current.take();
        if self.pending.len() >= STAGE_COMPRESSION_WORKERS {
            self.collect_one(files)?;
        }
        Ok(())
    }

    pub(super) fn finish_compression(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        while !self.pending.is_empty() {
            self.collect_one(files)?;
        }
        Ok(())
    }
}

impl Drop for StageWriter {
    fn drop(&mut self) {
        self.current.take();
        while let Some((_, thread)) = self.pending.pop_front() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
