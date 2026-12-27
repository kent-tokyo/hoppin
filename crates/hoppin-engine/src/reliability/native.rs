//! Persistent trusted plugin worker. Only framing/JSON/files are used here;
//! native pointers remain inside a dedicated CLI process.
use super::*;
use crate::workflow::shell::tree::Child;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
struct Packet {
    bytes: Vec<u8>,
    close: bool,
}
struct Worker {
    child: Child,
    reaped: bool,
    send: Option<mpsc::SyncSender<Packet>>,
    recv: Option<mpsc::Receiver<Result<Vec<u8>, ()>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
pub(super) struct Native {
    config: UdfOptions,
    _dir: tempfile::TempDir,
    module: std::path::PathBuf,
    worker: Option<Worker>,
}
impl Native {
    pub(super) fn open(c: &UdfOptions) -> Result<Self, DataError> {
        let dir =
            tempfile::tempdir().map_err(|_| err("cannot create private native UDF directory"))?;
        let original = std::path::Path::new(
            c.module
                .as_deref()
                .ok_or_else(|| err("native module is required"))?,
        );
        let mut bytes = vec![];
        std::fs::File::open(original)
            .map_err(|_| err("cannot open native module"))?
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| err("cannot read native module"))?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(err("native module exceeds 64 MiB"));
        }
        let expected = crate::reference::digest_bytes(
            c.module_sha256
                .as_deref()
                .ok_or_else(|| err("native module-sha256 is required"))?,
        )
        .map_err(err)?;
        if <[u8; 32]>::from(Sha256::digest(&bytes)) != expected {
            return Err(err("native module checksum differs from its pin"));
        }
        let module = dir.path().join(format!(
            "plugin.{}",
            original
                .extension()
                .and_then(|s| s.to_str())
                .filter(|s| s.len() < 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                .unwrap_or("bin")
        ));
        std::fs::write(&module, bytes).map_err(|_| err("cannot freeze native module"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&module, std::fs::Permissions::from_mode(0o400))
                .map_err(|_| err("cannot protect native module"))?;
        }
        Ok(Self {
            config: c.clone(),
            _dir: dir,
            module,
            worker: None,
        })
    }
    pub(super) fn call(
        &mut self,
        request: Vec<u8>,
        stop: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<u8>, DataError> {
        let deadline = Instant::now() + Duration::from_millis(self.config.timeout_ms);
        if self.worker.is_none() {
            let mut worker = Worker::spawn(&self.config, self._dir.path())?;
            let config: serde_json::Value = serde_json::from_str(&self.config.plugin_config)
                .map_err(|_| err("invalid native plugin-config"))?;
            let init=serde_json::to_vec(&serde_json::json!({"module":self.module,"sha256":self.config.module_sha256,"plugin-id":self.config.plugin_id,"plugin-version":self.config.plugin_version,"config":config,"columns":self.config.columns,"outputs":self.config.outputs,"max-bytes":self.config.max_bytes})).map_err(|_|err("cannot serialize native init"))?;
            if init.len() > 1024 * 1024 {
                return Err(err("native initialization exceeds 1 MiB"));
            }
            if worker.exchange(
                Packet {
                    bytes: init,
                    close: false,
                },
                deadline,
                stop,
                cancel,
            )? != b"{\"ready\":1}"
            {
                return Err(err("native UDF initialization failed"));
            }
            self.worker = Some(worker);
        }
        let result = self.worker.as_mut().unwrap().exchange(
            Packet {
                bytes: request,
                close: false,
            },
            deadline,
            stop,
            cancel,
        );
        if result.is_err() {
            self.worker.take();
        }
        result
    }
    pub(super) fn close(
        &mut self,
        stop: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), DataError> {
        self.close_with(Duration::from_millis(self.config.timeout_ms), stop, cancel)
    }
    fn close_with(
        &mut self,
        timeout: Duration,
        stop: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), DataError> {
        let Some(mut worker) = self.worker.take() else {
            return Ok(());
        };
        let deadline = Instant::now() + timeout;
        if worker.exchange(
            Packet {
                bytes: b"{\"close\":1}".to_vec(),
                close: true,
            },
            deadline,
            stop,
            cancel,
        )? != b"{\"closed\":1}"
        {
            return Err(err("native shutdown failed"));
        }
        loop {
            if let Some(status) = worker
                .child
                .try_wait()
                .map_err(|_| err("cannot wait for native host"))?
            {
                worker.reaped = true;
                return if status.success() {
                    Ok(())
                } else {
                    Err(err("native host exited unsuccessfully"))
                };
            }
            check(deadline, stop, cancel)?;
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
fn check(
    deadline: Instant,
    stop: Option<&AtomicBool>,
    cancel: Option<&AtomicBool>,
) -> Result<(), DataError> {
    if stop.is_some_and(|c| c.load(Ordering::Relaxed))
        || cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    {
        return Err(err("native UDF cancelled"));
    }
    if Instant::now() >= deadline {
        return Err(err("native UDF timed out"));
    }
    Ok(())
}
impl Worker {
    fn spawn(c: &UdfOptions, dir: &std::path::Path) -> Result<Self, DataError> {
        let program = match &c.program {
            Some(p) => std::path::PathBuf::from(p),
            None => std::env::current_exe()
                .map_err(|_| err("native UDF needs an absolute Hoppin CLI program"))?,
        };
        let mut cmd = Command::new(program);
        cmd.arg("__udf-native-host")
            .env_clear()
            .envs(&c.environment)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = Child::spawn(cmd).map_err(|_| err("cannot launch native Hoppin host"))?;
        let mut input = child.stdin();
        let mut output = child.stdout();
        let (send, requests) = mpsc::sync_channel::<Packet>(1);
        let (responses, recv) = mpsc::sync_channel(1);
        let max = c.max_bytes.max(64);
        let thread = std::thread::spawn(move || {
            while let Ok(packet) = requests.recv() {
                let result = (|| {
                    let n = u32::try_from(packet.bytes.len()).map_err(|_| ())?;
                    input
                        .write_all(&n.to_be_bytes())
                        .and_then(|_| input.write_all(&packet.bytes))
                        .and_then(|_| input.flush())
                        .map_err(|_| ())?;
                    let mut header = [0; 4];
                    output.read_exact(&mut header).map_err(|_| ())?;
                    let n = u32::from_be_bytes(header) as usize;
                    if n == 0 || n > max {
                        return Err(());
                    }
                    let mut b = vec![0; n];
                    output.read_exact(&mut b).map_err(|_| ())?;
                    Ok(b)
                })();
                let failed = result.is_err();
                if responses.send(result).is_err() || failed || packet.close {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            reaped: false,
            send: Some(send),
            recv: Some(recv),
            thread: Some(thread),
        })
    }
    fn exchange(
        &mut self,
        packet: Packet,
        deadline: Instant,
        stop: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<u8>, DataError> {
        check(deadline, stop, cancel)?;
        self.send
            .as_ref()
            .unwrap()
            .try_send(packet)
            .map_err(|_| err("native UDF worker is unavailable"))?;
        loop {
            check(deadline, stop, cancel)?;
            match self
                .recv
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_millis(5))
            {
                Ok(Ok(v)) => return Ok(v),
                Ok(Err(())) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(err(
                        "native UDF host failed or returned an invalid frame; no retry",
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Stop the whole job/group before joining I/O, even when descendants
        // inherited stdout after the host exited. Native code is trusted and
        // may escape OS process groups; this is not a security sandbox.
        #[cfg(unix)]
        self.child.stop_udf_group();
        if !self.reaped {
            let _ = self.child.kill_all();
        }
        self.send.take();
        self.recv.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.close_with(
            Duration::from_millis(self.config.timeout_ms.min(250)),
            None,
            None,
        );
    }
}
