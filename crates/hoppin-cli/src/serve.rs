//! `hoppin serve`: the web UI on this computer.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 4580;

const HELP: &str = "\
hoppin serve: open the Hoppin web UI in a browser

Usage:
  hoppin serve [--port N] [--host ADDR] [--open] [--folder DIR]
               [--history FILE] [--keep-days N] [--no-history] [--no-keychain] [--no-ai]
               [--no-auth]

Options:
  --port N          port to listen on (default 4580)
  --host ADDR       address to listen on (default 127.0.0.1, this computer
                    only; 0.0.0.0 makes the UI reachable from other computers,
                    and then a token is asked for: open the printed address)
  --no-auth         ask for no token, whoever can reach the port can run
                    pipelines and shell commands as you
  --open            open the UI in the default browser
  --folder DIR      work in DIR instead of the current folder (relative
                    paths, pipeline files, the run history)
  --history FILE    where past runs are kept (default
                    .hoppin/history.sqlite in this folder); passwords are
                    never stored
  --keep-days N     delete runs older than N days (default 90; 0 keeps all)
  --no-history      keep runs only until hoppin serve stops (and keep no
                    schedules or saved connections)
  --no-ai           turn off the AI chat of the editor
  --no-keychain     never read or keep database passwords in this
                    computer's credential store (Keychain, Credential
                    Manager, Secret Service)

Set HOPPIN_SERVE_TOKEN (16 or more letters, digits, - or _) to choose the
token, which is then asked for on 127.0.0.1 too.

To have each person sign in with a name and a password, and to limit what
they may view, run and edit, see `hoppin users --help`. The token is then not
used.

Set HOPPIN_HTTP_LOG=json for best-effort JSON request logs on stderr.
The logs contain route templates and status, not URLs or request data.

To start it with the computer, see `hoppin service --help`.

Exit status 3: the port is already in use.";

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub host: IpAddr,
    pub port: u16,
    pub open: bool,
    /// None: the default file; `--no-history` empties it.
    pub history: Option<PathBuf>,
    pub no_history: bool,
    pub keep_days: u32,
    pub no_keychain: bool,
    pub no_ai: bool,
    pub no_auth: bool,
    pub folder: Option<PathBuf>,
}

pub fn parse(args: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        host: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: DEFAULT_PORT,
        open: false,
        history: None,
        no_history: false,
        keep_days: hoppin_server::history::DEFAULT_KEEP_DAYS,
        no_keychain: false,
        no_ai: false,
        no_auth: false,
        folder: None,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--port" => {
                let v = value(arg)?;
                a.port = v.parse().map_err(|_| format!("invalid port `{v}`"))?;
            }
            "--host" => {
                let v = value(arg)?;
                a.host = v.parse().map_err(|_| format!("invalid address `{v}`"))?;
            }
            "--open" => a.open = true,
            "--history" => a.history = Some(PathBuf::from(value(arg)?)),
            "--no-history" => a.no_history = true,
            "--no-keychain" => a.no_keychain = true,
            "--no-ai" => a.no_ai = true,
            "--no-auth" => a.no_auth = true,
            "--folder" => a.folder = Some(PathBuf::from(value(arg)?)),
            "--keep-days" => {
                let v = value(arg)?;
                a.keep_days = v
                    .parse()
                    .map_err(|_| format!("invalid number of days `{v}`"))?;
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    Ok(Some(a))
}

/// Returns the exit status.
pub fn run(args: &[String]) -> Result<u8, String> {
    let Some(a) = parse(args)? else {
        println!("{HELP}");
        return Ok(0);
    };
    if let Some(dir) = &a.folder {
        std::env::set_current_dir(dir).map_err(|e| format!("--folder {}: {e}", dir.display()))?;
    }
    let set_token = std::env::var("HOPPIN_SERVE_TOKEN").ok();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let folder = std::env::current_dir().map_err(|e| e.to_string())?;
        let users = hoppin_server::users::Users::of_folder(&folder).await?;
        if users.is_some() && a.no_auth {
            return Err(
                "--no-auth: this folder has users who sign in; `hoppin users off` removes them"
                    .into(),
            );
        }
        let token = match users {
            Some(_) => None,
            None => token(&a, set_token)?,
        };
        let addr = SocketAddr::new(a.host, a.port);
        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                eprintln!(
                    "error: port {} is already in use. Hoppin may already be running: \
                     open http://localhost:{}/ or use --port with another number.",
                    a.port, a.port
                );
                return Ok(3);
            }
            Err(e) => return Err(format!("cannot listen on {addr}: {e}")),
        };
        let shown = if a.host.is_unspecified() || a.host.is_loopback() {
            format!("http://localhost:{}/", a.port)
        } else {
            format!("http://{addr}/")
        };
        let shown = match &token {
            Some(t) => format!("{shown}?token={t}"),
            None => shown,
        };
        println!("Hoppin {} web UI: {shown}", hoppin_core::VERSION);
        if users.is_some() {
            println!("People sign in with a name and a password (see `hoppin users --help`).");
            if !a.host.is_loopback() {
                println!("Passwords travel unencrypted over http://: on a network you do not trust, put a proxy with HTTPS in front.");
            }
        } else if token.is_some() && !a.host.is_loopback() {
            println!("From another computer, put this computer's name or address in that URL.");
        } else if !a.host.is_loopback() {
            eprintln!("warning: --no-auth: anyone who can reach this port can run commands as you");
        }
        if !hoppin_server::has_ui() {
            println!("(this build has no web UI, only the API; see web/README.md)");
        }
        if a.no_keychain {
            hoppin_server::secret::turn_off();
        }
        if !a.no_history {
            let path = a.history.clone().unwrap_or_else(|| {
                hoppin_server::history::default_path(
                    &std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                )
            });
            match hoppin_server::history::Store::open(&path, a.keep_days).await {
                Ok(store) => {
                    println!("Run history: {}", path.display());
                    let _ = hoppin_server::history::install(store);
                }
                Err(e) => eprintln!("warning: no run history ({e})"),
            }
        }
        hoppin_server::start_audit_forwarding();
        println!("Press Ctrl+C to stop.");
        if a.open {
            open_browser(&shown);
        }
        let options = hoppin_server::Options {
            verifier: Some(std::sync::Arc::new(|file: &std::path::Path| {
                crate::verify_migration::verify(file).map(|(_, report)| report)
            })),
            planner: Some(std::sync::Arc::new(plan_view)),
            any_host: !a.host.is_loopback(),
            token,
            users: users.map(std::sync::Arc::new),
            no_ai: a.no_ai,
            ai_urls: hoppin_server::ai::Urls {
                anthropic: std::env::var("ANTHROPIC_BASE_URL").unwrap_or_default(),
                openai: std::env::var("OPENAI_BASE_URL").unwrap_or_default(),
            },
        };
        hoppin_server::serve_with_history(listener, options, !a.no_history)
            .await
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// The token to ask for: the one set in `HOPPIN_SERVE_TOKEN`, else a new
/// one when other computers can connect.
fn token(a: &Args, set: Option<String>) -> Result<Option<String>, String> {
    if a.no_auth {
        return Ok(None);
    }
    match set.filter(|t| !t.is_empty()) {
        Some(t) => {
            hoppin_server::auth::check_token(&t).map_err(|e| format!("HOPPIN_SERVE_TOKEN: {e}"))?;
            Ok(Some(t))
        }
        None if a.host.is_loopback() => Ok(None),
        None => hoppin_server::auth::new_token().map(Some),
    }
}

/// The replace dry run for the web UI's confirmation screen.
fn plan_view(args: &[String]) -> Result<hoppin_server::replace::PlanView, String> {
    let p = crate::replace_plan::prepare(args)?;
    let r = &p.review;
    let mut view = hoppin_server::replace::PlanView::new(
        &r.months,
        &r.picked,
        &r.cleared,
        r.run_month.clone(),
    );
    view.unknown_files = r.unknown.clone();
    view.duplicate_files = r.duplicates.clone();
    view.sql = p
        .plan
        .as_ref()
        .map(|plan| plan.to_sql_script())
        .unwrap_or_default();
    view.text = p.text;
    Ok(view)
}

fn open_browser(url: &str) {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        // The empty "" is the window title `start` expects first.
        c.args(["/C", "start", "", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let spawned = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if spawned.is_err() {
        println!("Open {url} in a browser.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_token_is_asked_for_from_other_computers() {
        let local = parse(&s(&[])).unwrap().unwrap();
        let open = parse(&s(&["--host", "0.0.0.0"])).unwrap().unwrap();
        let off = parse(&s(&["--host", "0.0.0.0", "--no-auth"]))
            .unwrap()
            .unwrap();
        assert_eq!(token(&local, None).unwrap(), None);
        assert_eq!(token(&open, None).unwrap().unwrap().len(), 48);
        assert_eq!(token(&off, None).unwrap(), None);
        let set = Some("abcdefgh12345678".to_string());
        assert_eq!(token(&local, set.clone()).unwrap(), set);
        assert!(token(&local, Some("short".into())).is_err());
    }

    #[test]
    fn plan_view_from_replace_plan() {
        let v = plan_view(&s(&[
            "--table",
            "DB.S.T",
            "--month-column",
            "YM",
            "--columns",
            "YM,店舗,金額",
            "--period",
            "202610,202611",
            "--today",
            "202612",
            "/data/売上_202611.csv",
        ]))
        .unwrap();
        let rows: Vec<_> = v
            .months
            .iter()
            .map(|m| (m.month.as_str(), m.action))
            .collect();
        assert_eq!(rows, [("202610", "skip"), ("202611", "replace")]);
        assert_eq!(v.run_month, "202612");
        assert!(v.sql.contains("DELETE"), "{}", v.sql);
    }

    #[test]
    fn defaults_to_localhost() {
        let a = parse(&[]).unwrap().unwrap();
        assert_eq!(a.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(a.port, DEFAULT_PORT);
        assert!(!a.open);
    }

    #[test]
    fn options() {
        let a = parse(&s(&["--port", "8080", "--host", "0.0.0.0", "--open"]))
            .unwrap()
            .unwrap();
        assert_eq!(a.port, 8080);
        assert!(a.host.is_unspecified());
        assert!(a.open);
        assert!(parse(&s(&["--help"])).unwrap().is_none());
        assert!(parse(&s(&["--port", "x"])).is_err());
        assert!(parse(&s(&["--bogus"])).is_err());
    }

    #[test]
    fn history_options() {
        let a = parse(&[]).unwrap().unwrap();
        assert_eq!((a.history, a.no_history, a.keep_days), (None, false, 90));
        let a = parse(&s(&["--history", "h.sqlite", "--keep-days", "365"]))
            .unwrap()
            .unwrap();
        assert_eq!(a.history.as_deref(), Some(std::path::Path::new("h.sqlite")));
        assert_eq!(a.keep_days, 365);
        assert!(parse(&s(&["--no-history"])).unwrap().unwrap().no_history);
        assert!(parse(&s(&["--no-keychain"])).unwrap().unwrap().no_keychain);
        assert!(parse(&s(&["--keep-days", "-1"])).is_err());
    }
}
