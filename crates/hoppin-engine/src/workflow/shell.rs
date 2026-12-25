//! Runs a program for the `shell` action: with a time limit, and with its
//! output read in the encoding the program wrote it in.

use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use hoppin_encoding::{TextEncoding, detect};

/// How long to wait for the rest of the output once the program was stopped.
const DRAIN: Duration = Duration::from_secs(2);

/// Why the program is no longer running.
#[derive(Debug)]
pub(super) enum End {
    Exited(ExitStatus),
    TimedOut,
    Cancelled,
}

pub(super) struct Finished {
    pub end: End,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `cmd` until it ends, `timeout` passes or `cancel` is set. In the last
/// two cases the program and every program it started are stopped.
///
/// A program left running in the background on purpose can keep the output
/// open after `cmd` has ended. It is waited for until the time limit and then
/// left alone; the exit status is that of `cmd`.
pub(super) fn run(
    mut cmd: Command,
    timeout: Option<Duration>,
    cancel: Option<&AtomicBool>,
) -> Result<Finished, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = tree::Child::spawn(cmd).map_err(|e| format!("cannot run the command: {e}"))?;
    let (done, closed) = mpsc::channel();
    let (out, err) = child.pipes();
    let stdout = collect(out, done.clone());
    let stderr = collect(err, done);

    let mut open = 2;
    let mut status = None;
    let mut pause = Duration::from_millis(1);
    let end = loop {
        if status.is_none() {
            status = child
                .try_wait()
                .map_err(|e| format!("cannot wait for the command: {e}"))?;
        }
        if let (Some(status), 0) = (status, open) {
            break End::Exited(status);
        }
        let cancelled = cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        let left = timeout.map(|t| t.saturating_sub(started.elapsed()));
        if cancelled || left.is_some_and(|l| l.is_zero()) {
            if let Some(status) = status {
                break End::Exited(status);
            }
            child
                .kill_all()
                .map_err(|e| format!("cannot stop the command: {e}"))?;
            let deadline = Instant::now() + DRAIN;
            while open > 0
                && closed
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .is_ok()
            {
                open -= 1;
            }
            break if cancelled {
                End::Cancelled
            } else {
                End::TimedOut
            };
        }
        let step = left.map_or(pause, |l| l.min(pause));
        if open == 0 {
            std::thread::sleep(step);
        } else if closed.recv_timeout(step).is_ok() {
            open -= 1;
        }
        pause = (pause * 2).min(Duration::from_millis(50));
    };
    let take = |b: Arc<Mutex<Vec<u8>>>| {
        std::mem::take(&mut *b.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    };
    Ok(Finished {
        end,
        stdout: take(stdout),
        stderr: take(stderr),
    })
}

/// Reads `from` to its end on a thread. The buffer can be taken earlier, when
/// something keeps the pipe open.
fn collect(from: impl Read + Send + 'static, done: mpsc::Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let into = buffer.clone();
    std::thread::spawn(move || {
        let mut from = from;
        let mut chunk = [0; 8192];
        loop {
            match from.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut b) = into.lock() {
                        b.extend_from_slice(&chunk[..n]);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = done.send(());
    });
    buffer
}

/// The text of a program's output. Without `encoding`, UTF-8 lines are read as
/// UTF-8 and the others in the console's code page (Windows) or the encoding
/// they look like: a batch file's `echo` and the tools it calls often differ.
pub(super) fn text(bytes: &[u8], encoding: Option<TextEncoding>) -> String {
    text_with(bytes, encoding, console_code_page)
}

fn text_with(
    bytes: &[u8],
    encoding: Option<TextEncoding>,
    code_page: impl FnOnce() -> Option<u32>,
) -> String {
    if let Some(e) = encoding {
        return e.codec().decode(bytes).0.trim().to_string();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_start_matches('\u{feff}').trim().to_string();
    }
    let lines = || bytes.split_inclusive(|b| *b == b'\n');
    let other: Vec<u8> = lines()
        .filter(|l| std::str::from_utf8(l).is_err())
        .flatten()
        .copied()
        .collect();
    let legacy = match code_page() {
        // Not a code page of its own, so the lines say what they are.
        None | Some(65001) => {
            let sample = &other[..other.len().min(detect::SAMPLE_SIZE)];
            Some(detect(sample, sample.len() == other.len(), None).encoding)
        }
        Some(n) => format!("cp{n}").parse().ok(),
    };
    let codec = legacy.unwrap_or(TextEncoding::Utf8).codec();
    let mut text = String::with_capacity(bytes.len());
    for line in lines() {
        match std::str::from_utf8(line) {
            Ok(s) => text.push_str(s),
            Err(_) => text.push_str(&codec.decode_without_bom_handling(line).0),
        }
    }
    text.trim().to_string()
}

/// The code page batch files write in, as `chcp` reports it.
#[cfg(windows)]
fn console_code_page() -> Option<u32> {
    let out = Command::new("cmd")
        .args(["/C", "chcp"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    last_number(&out.stdout)
}

#[cfg(not(windows))]
fn console_code_page() -> Option<u32> {
    None
}

/// The number in `現在のコード ページ: 932` or `Aktive Codepage: 850.`
#[cfg(any(windows, test))]
fn last_number(text: &[u8]) -> Option<u32> {
    let digits = text
        .split(|b| !b.is_ascii_digit())
        .rfind(|part| !part.is_empty())?;
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// A program that can be stopped together with everything it started.
#[cfg(windows)]
mod tree {
    use process_wrap::std::{ChildWrapper, CommandWrap, JobObject};
    use std::io;
    use std::process::{ChildStderr, ChildStdout, Command, ExitStatus};

    /// In a job object, which programs it starts belong to as well.
    pub(super) struct Child(Box<dyn ChildWrapper>);

    impl Child {
        pub(super) fn spawn(cmd: Command) -> io::Result<Self> {
            let mut cmd = CommandWrap::from(cmd);
            cmd.wrap(JobObject);
            cmd.spawn().map(Self)
        }

        pub(super) fn pipes(&mut self) -> (ChildStdout, ChildStderr) {
            (
                self.0.stdout().take().expect("stdout is piped"),
                self.0.stderr().take().expect("stderr is piped"),
            )
        }

        /// Of the program alone, not of the whole job.
        pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.0.inner_mut().try_wait()
        }

        pub(super) fn kill_all(&mut self) -> io::Result<()> {
            self.0.start_kill()?;
            self.0.inner_mut().wait().map(drop)
        }
    }
}

/// A program that can be stopped together with everything it started.
#[cfg(unix)]
mod tree {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use std::collections::BTreeSet;
    use std::io;
    use std::process::{ChildStderr, ChildStdout, Command, ExitStatus};

    /// Not in a process group of its own: Ctrl+C on `hoppin run` has to reach
    /// it. Its descendants are looked up when it must be stopped.
    pub(super) struct Child(std::process::Child);

    impl Child {
        pub(super) fn spawn(mut cmd: Command) -> io::Result<Self> {
            cmd.spawn().map(Self)
        }

        pub(super) fn pipes(&mut self) -> (ChildStdout, ChildStderr) {
            (
                self.0.stdout.take().expect("stdout is piped"),
                self.0.stderr.take().expect("stderr is piped"),
            )
        }

        pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.0.try_wait()
        }

        pub(super) fn kill_all(&mut self) -> io::Result<()> {
            let root = self.0.id() as i32;
            // Pause first, so that nothing new is started while looking.
            let mut paused = BTreeSet::from([root]);
            let _ = kill(Pid::from_raw(root), Signal::SIGSTOP);
            loop {
                let all = processes();
                let new: Vec<i32> = all
                    .iter()
                    .filter(|(pid, parent)| paused.contains(parent) && !paused.contains(pid))
                    .map(|(pid, _)| *pid)
                    .collect();
                if new.is_empty() {
                    break;
                }
                for pid in new {
                    let _ = kill(Pid::from_raw(pid), Signal::SIGSTOP);
                    paused.insert(pid);
                }
            }
            for pid in paused.into_iter().filter(|pid| *pid != root) {
                let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
            }
            self.0.kill()?;
            self.0.wait().map(drop)
        }
    }

    /// `(process, parent)` of every process.
    #[cfg(target_os = "linux")]
    fn processes() -> Vec<(i32, i32)> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read(entry.path().join("stat")).ok()?;
                // `pid (name) state parent ...`; the name may hold anything.
                let after = stat.iter().rposition(|b| *b == b')')? + 1;
                let parent = std::str::from_utf8(&stat[after..])
                    .ok()?
                    .split_whitespace()
                    .nth(1)?
                    .parse()
                    .ok()?;
                Some((pid, parent))
            })
            .collect()
    }

    #[cfg(not(target_os = "linux"))]
    fn processes() -> Vec<(i32, i32)> {
        let Ok(out) = Command::new("ps")
            .args(["-A", "-o", "pid=,ppid="])
            .stdin(std::process::Stdio::null())
            .output()
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut numbers = line.split_whitespace().map(str::parse);
                Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(s: &str, e: TextEncoding) -> Vec<u8> {
        e.codec().encode(s).0.into_owned()
    }

    #[test]
    fn output_in_the_console_code_page() {
        let sjis = bytes("処理を開始します\r\nエラー: ①", TextEncoding::ShiftJis);
        let want = "処理を開始します\r\nエラー: ①";
        assert_eq!(text_with(&sjis, None, || Some(932)), want);
        // Nothing to go by but the text.
        assert_eq!(text_with(&sjis, None, || None), want);
        assert_eq!(text_with(&sjis, None, || Some(65001)), want);
        // Half-width katakana.
        let kana = bytes("ﾌｧｲﾙ ｦ ﾖﾐﾏｽ", TextEncoding::ShiftJis);
        assert_eq!(text_with(&kana, None, || Some(932)), "ﾌｧｲﾙ ｦ ﾖﾐﾏｽ");
        let korean = bytes("처리 시작", TextEncoding::EucKr);
        assert_eq!(text_with(&korean, None, || Some(949)), "처리 시작");
    }

    #[test]
    fn utf8_output_does_not_ask_for_the_code_page() {
        let ask = || panic!("asked");
        assert_eq!(text_with("完了\n".as_bytes(), None, ask), "完了");
        assert_eq!(text_with(b"\xEF\xBB\xBFok", None, || panic!()), "ok");
        assert_eq!(text_with(b"", None, || panic!()), "");
    }

    #[test]
    fn output_in_two_encodings() {
        let mut mixed = bytes("開始\r\n", TextEncoding::ShiftJis);
        mixed.extend_from_slice("正常に終了\r\n".as_bytes());
        mixed.extend(bytes("終了", TextEncoding::ShiftJis));
        assert_eq!(
            text_with(&mixed, None, || Some(932)),
            "開始\r\n正常に終了\r\n終了"
        );
    }

    #[test]
    fn a_given_encoding_is_used_as_is() {
        let utf16: Vec<u8> = "一覧\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(text(&utf16, Some(TextEncoding::Utf16Le)), "一覧");
        // `ﾃｽ` in CP932 happens to be valid UTF-8.
        let kana = bytes("ﾃｽ", TextEncoding::ShiftJis);
        assert_eq!(text(&kana, Some(TextEncoding::ShiftJis)), "ﾃｽ");
    }

    #[test]
    fn an_unknown_code_page_is_not_guessed() {
        assert_eq!(text_with(b"caf\x82", None, || Some(437)), "caf\u{fffd}");
    }

    #[test]
    fn reads_the_answer_of_chcp() {
        let ja = bytes("現在のコード ページ: 932\r\n", TextEncoding::ShiftJis);
        assert_eq!(last_number(&ja), Some(932));
        assert_eq!(last_number(b"Aktive Codepage: 850.\r\n"), Some(850));
        assert_eq!(last_number(b""), None);
    }
}
