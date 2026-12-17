//! `hoppin service`: start `hoppin serve` with the computer, so schedules
//! run without anyone starting it.
//!
//! Each system's own mechanism, for the current user:
//! - Linux: a systemd user unit (`~/.config/systemd/user/<name>.service`).
//! - macOS: a launchd agent (`~/Library/LaunchAgents/<label>.plist`).
//! - Windows: a Task Scheduler task that starts at boot under this user
//!   (Task Scheduler asks for the account's password; it is never seen by
//!   Hoppin).
//!
//! Running as the user (not as root, LocalSystem or a daemon user) keeps
//! the user's credential store, environment and files within reach.

use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "\
hoppin service: start hoppin serve with this computer, so schedules run
without anyone starting it

Usage:
  hoppin service install [--folder DIR] [--port N] [--name NAME] [--dry-run]
                         [-- SERVE OPTIONS...]
  hoppin service uninstall [--name NAME] [--dry-run]
  hoppin service status [--name NAME]

Options:
  --folder DIR   the folder hoppin serve works in: pipelines, relative
                 paths, .hoppin/history.sqlite (default: this folder)
  --port N       port of the web UI (default 4580)
  --name NAME    name of the service, to run more than one (default hoppin)
  --dry-run      show the file and the commands instead of running them
  -- ...         more options for hoppin serve, such as --keep-days 30

What it sets up, for the current user:
  Linux    systemd user unit ~/.config/systemd/user/NAME.service, started
           now and at login; for it to run without a login too, run
           `loginctl enable-linger` once
  macOS    launchd agent ~/Library/LaunchAgents/io.github.kent-tokyo.NAME.plist,
           started now and at login
  Windows  Task Scheduler task NAME, started now and at boot under this
           user; Task Scheduler asks for the password of the account (run
           it from a command prompt opened as administrator)

hoppin serve runs as you, so passwords kept in your credential store and
your environment variables are used as when you start it yourself. Its
output goes to .hoppin/serve.log in the folder (macOS) or the system log
(Linux: journalctl --user -u NAME).";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

impl Os {
    fn this() -> Result<Os, String> {
        match std::env::consts::OS {
            "linux" => Ok(Os::Linux),
            "macos" => Ok(Os::Mac),
            "windows" => Ok(Os::Windows),
            other => Err(format!(
                "hoppin service does not know how to start a program with {other}; \
                 start `hoppin serve --folder DIR` with the system's own tools"
            )),
        }
    }
}

/// What to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub exe: PathBuf,
    pub folder: PathBuf,
    pub port: u16,
    /// More `hoppin serve` options.
    pub extra: Vec<String>,
}

impl Spec {
    /// The `hoppin serve` command line, program first.
    pub fn command(&self) -> Vec<String> {
        let mut c = vec![
            self.exe.display().to_string(),
            "serve".into(),
            "--port".into(),
            self.port.to_string(),
            "--folder".into(),
            self.folder.display().to_string(),
        ];
        c.extend(self.extra.iter().cloned());
        c
    }
}

/// A file to write and the commands that start it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub file: Option<(PathBuf, String)>,
    pub commands: Vec<Vec<String>>,
    /// Said after it is done.
    pub note: Option<String>,
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "cannot find your home folder (HOME is not set)".to_string())
}

/// `name` as a launchd label.
pub fn mac_label(name: &str) -> String {
    format!("io.github.kent-tokyo.{name}")
}

/// One argument of a systemd `ExecStart=` line.
fn systemd_arg(a: &str) -> String {
    let escaped = a
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    if escaped.is_empty() || escaped.contains(char::is_whitespace) || escaped != a {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// The systemd user unit.
pub fn systemd_unit(s: &Spec) -> String {
    let exec: Vec<String> = s.command().iter().map(|a| systemd_arg(a)).collect();
    format!(
        "[Unit]\n\
         Description=Hoppin web UI and schedules (hoppin serve, {name})\n\
         \n\
         [Service]\n\
         ExecStart={exec}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        name = s.name,
        exec = exec.join(" "),
    )
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The launchd agent.
pub fn launchd_plist(s: &Spec) -> String {
    let args: String = s
        .command()
        .iter()
        .map(|a| format!("\t\t<string>{}</string>\n", xml(a)))
        .collect();
    let log = s.folder.join(".hoppin").join("serve.log");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         {args}\
         \t</array>\n\
         \t<key>WorkingDirectory</key>\n\
         \t<string>{folder}</string>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<dict>\n\
         \t\t<key>SuccessfulExit</key>\n\
         \t\t<false/>\n\
         \t</dict>\n\
         \t<key>ThrottleInterval</key>\n\
         \t<integer>10</integer>\n\
         \t<key>StandardOutPath</key>\n\
         \t<string>{log}</string>\n\
         \t<key>StandardErrorPath</key>\n\
         \t<string>{log}</string>\n\
         </dict>\n\
         </plist>\n",
        label = xml(&mac_label(&s.name)),
        folder = xml(&s.folder.display().to_string()),
        log = xml(&log.display().to_string()),
    )
}

/// One argument on a Windows command line (the rules of
/// CommandLineToArgvW).
fn windows_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The command line Task Scheduler starts.
pub fn windows_command(s: &Spec) -> String {
    s.command()
        .iter()
        .map(|a| windows_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// How to install `s` on `os`, with `home` as the user's home folder.
pub fn install_plan(os: Os, s: &Spec, home: &Path, user: &str) -> Plan {
    let svc = format!("{}.service", s.name);
    match os {
        Os::Linux => Plan {
            file: Some((
                home.join(".config/systemd/user").join(&svc),
                systemd_unit(s),
            )),
            commands: vec![
                vec!["systemctl".into(), "--user".into(), "daemon-reload".into()],
                vec![
                    "systemctl".into(),
                    "--user".into(),
                    "enable".into(),
                    "--now".into(),
                    svc.clone(),
                ],
            ],
            note: Some(format!(
                "To keep it running after you log out and start it at boot without a login, run once: loginctl enable-linger {user}\n\
                 Its output: journalctl --user -u {}",
                s.name
            )),
        },
        Os::Mac => {
            let label = mac_label(&s.name);
            let plist = home
                .join("Library/LaunchAgents")
                .join(format!("{label}.plist"));
            Plan {
                commands: vec![vec![
                    "launchctl".into(),
                    "load".into(),
                    "-w".into(),
                    plist.display().to_string(),
                ]],
                file: Some((plist, launchd_plist(s))),
                note: Some(format!(
                    "Its output: {}",
                    s.folder.join(".hoppin").join("serve.log").display()
                )),
            }
        }
        Os::Windows => Plan {
            file: None,
            commands: vec![
                vec![
                    "schtasks".into(),
                    "/Create".into(),
                    "/F".into(),
                    "/TN".into(),
                    s.name.clone(),
                    "/SC".into(),
                    "ONSTART".into(),
                    "/RU".into(),
                    user.into(),
                    "/RP".into(),
                    "/TR".into(),
                    windows_command(s),
                ],
                vec![
                    "schtasks".into(),
                    "/Run".into(),
                    "/TN".into(),
                    s.name.clone(),
                ],
            ],
            note: Some(
                "The task runs at boot under your account, whether or not you are logged on."
                    .into(),
            ),
        },
    }
}

/// How to remove service `name` on `os`.
pub fn uninstall_plan(os: Os, name: &str, home: &Path) -> Plan {
    match os {
        Os::Linux => {
            let svc = format!("{name}.service");
            Plan {
                commands: vec![
                    vec![
                        "systemctl".into(),
                        "--user".into(),
                        "disable".into(),
                        "--now".into(),
                        svc.clone(),
                    ],
                    vec!["systemctl".into(), "--user".into(), "daemon-reload".into()],
                ],
                file: Some((home.join(".config/systemd/user").join(svc), String::new())),
                note: None,
            }
        }
        Os::Mac => {
            let plist = home
                .join("Library/LaunchAgents")
                .join(format!("{}.plist", mac_label(name)));
            Plan {
                commands: vec![vec![
                    "launchctl".into(),
                    "unload".into(),
                    "-w".into(),
                    plist.display().to_string(),
                ]],
                file: Some((plist, String::new())),
                note: None,
            }
        }
        Os::Windows => Plan {
            file: None,
            commands: vec![
                vec!["schtasks".into(), "/End".into(), "/TN".into(), name.into()],
                vec![
                    "schtasks".into(),
                    "/Delete".into(),
                    "/F".into(),
                    "/TN".into(),
                    name.into(),
                ],
            ],
            note: None,
        },
    }
}

fn status_command(os: Os, name: &str) -> Vec<String> {
    match os {
        Os::Linux => vec![
            "systemctl".into(),
            "--user".into(),
            "status".into(),
            "--no-pager".into(),
            format!("{name}.service"),
        ],
        Os::Mac => vec!["launchctl".into(), "list".into(), mac_label(name)],
        Os::Windows => vec![
            "schtasks".into(),
            "/Query".into(),
            "/V".into(),
            "/FO".into(),
            "LIST".into(),
            "/TN".into(),
            name.into(),
        ],
    }
}

fn shown(cmd: &[String]) -> String {
    cmd.iter()
        .map(|a| {
            if a.contains([' ', '"', '\'']) {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn execute(cmd: &[String], may_fail: bool) -> Result<(), String> {
    let status = Command::new(&cmd[0])
        .args(&cmd[1..])
        .status()
        .map_err(|e| format!("cannot run {}: {e}", cmd[0]))?;
    if status.success() || may_fail {
        Ok(())
    } else {
        Err(format!("`{}` failed ({status})", shown(cmd)))
    }
}

fn valid_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "invalid service name `{name}`: use letters, digits, - and _"
        ));
    }
    Ok(())
}

fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .map(|u| match std::env::var("USERDOMAIN") {
            Ok(d) if cfg!(windows) && !d.is_empty() => format!("{d}\\{u}"),
            _ => u,
        })
        .unwrap_or_else(|_| "$USER".into())
}

/// Returns the exit status.
pub fn run(args: &[String]) -> Result<u8, String> {
    let Some(action) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(0);
    };
    if matches!(action, "-h" | "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let mut name = "hoppin".to_string();
    let mut folder: Option<PathBuf> = None;
    let mut port = crate::serve::DEFAULT_PORT;
    let mut dry = false;
    let mut extra = Vec::new();
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        let mut value = |n: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{n} needs a value"))
        };
        match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--name" => name = value(a)?,
            "--folder" => folder = Some(PathBuf::from(value(a)?)),
            "--port" => {
                let v = value(a)?;
                port = v.parse().map_err(|_| format!("invalid port `{v}`"))?;
            }
            "--dry-run" => dry = true,
            "--" => {
                extra = it.by_ref().cloned().collect();
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    valid_name(&name)?;
    let os = Os::this()?;
    let home = home()?;
    let plan = match action {
        "install" => {
            // Check the serve options now rather than in a log at boot.
            crate::serve::parse(&extra).map_err(|e| format!("after --: {e}"))?;
            let folder = folder
                .map_or_else(std::env::current_dir, Ok)
                .and_then(std::path::absolute)
                .map_err(|e| format!("--folder: {e}"))?;
            if !folder.is_dir() {
                return Err(format!("--folder {}: no such folder", folder.display()));
            }
            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot find this program's path: {e}"))?;
            let spec = Spec {
                name: name.clone(),
                exe,
                folder,
                port,
                extra,
            };
            install_plan(os, &spec, &home, &user_name())
        }
        "uninstall" => uninstall_plan(os, &name, &home),
        "status" => {
            let cmd = status_command(os, &name);
            if dry {
                println!("{}", shown(&cmd));
                return Ok(0);
            }
            execute(&cmd, true)?;
            return Ok(0);
        }
        other => {
            return Err(format!(
                "unknown action `{other}`: use install, uninstall or status"
            ));
        }
    };
    let removing = action == "uninstall";
    if dry {
        if let Some((path, text)) = &plan.file {
            if removing {
                println!("# delete {}", path.display());
            } else {
                println!("# {}\n{text}", path.display());
            }
        }
        for c in &plan.commands {
            println!("{}", shown(c));
        }
        return Ok(0);
    }
    if removing {
        for c in &plan.commands {
            execute(c, true)?;
        }
        if let Some((path, _)) = &plan.file
            && path.exists()
        {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
            println!("Removed {}", path.display());
        }
        println!("Service {name} removed.");
        return Ok(0);
    }
    if let Some((path, text)) = &plan.file {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("Wrote {}", path.display());
    }
    if os == Os::Mac {
        // Loading twice fails; unload any earlier copy first.
        let earlier = uninstall_plan(os, &name, &home);
        for c in &earlier.commands {
            let _ = Command::new(&c[0])
                .args(&c[1..])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    for c in &plan.commands {
        execute(c, false)?;
    }
    println!("Service {name} installed: http://localhost:{port}/ starts with this computer.");
    if let Some(n) = &plan.note {
        println!("{n}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            name: "hoppin".into(),
            exe: PathBuf::from("/opt/hoppin/bin/hoppin"),
            folder: PathBuf::from("/home/kei/業務 データ"),
            port: 4580,
            extra: vec!["--keep-days".into(), "30".into()],
        }
    }

    #[test]
    fn systemd_unit_quotes_paths() {
        let u = systemd_unit(&spec());
        assert!(
            u.contains(
                "ExecStart=/opt/hoppin/bin/hoppin serve --port 4580 --folder \"/home/kei/業務 データ\" --keep-days 30\n"
            ),
            "{u}"
        );
        assert!(u.contains("WantedBy=default.target"));
        assert_eq!(systemd_arg("50%"), "\"50%%\"");
        assert_eq!(systemd_arg("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn launchd_plist_lists_arguments() {
        let mut s = spec();
        s.folder = PathBuf::from("/Users/kei/R&D");
        let p = launchd_plist(&s);
        assert!(p.contains("<string>io.github.kent-tokyo.hoppin</string>"));
        assert!(p.contains(
            "\t\t<string>serve</string>\n\t\t<string>--port</string>\n\t\t<string>4580</string>"
        ));
        assert!(p.contains("<string>/Users/kei/R&amp;D</string>"));
        let log = s.folder.join(".hoppin").join("serve.log");
        let log = log.display().to_string().replace('&', "&amp;");
        assert!(p.contains(&format!("<string>{log}</string>")), "{p}");
    }

    #[test]
    fn windows_command_line_quotes_like_argv() {
        let s = Spec {
            exe: PathBuf::from(r"C:\Program Files\Hoppin\hoppin.exe"),
            folder: PathBuf::from(r"D:\売上 データ\"),
            extra: vec![],
            ..spec()
        };
        assert_eq!(
            windows_command(&s),
            r#""C:\Program Files\Hoppin\hoppin.exe" serve --port 4580 --folder "D:\売上 データ\\""#
        );
        assert_eq!(windows_arg(r#"a"b"#), r#""a\"b""#);
    }

    #[test]
    fn plans_for_each_system() {
        let home = Path::new("/home/kei");
        let l = install_plan(Os::Linux, &spec(), home, "kei");
        assert_eq!(
            l.file.as_ref().unwrap().0,
            Path::new("/home/kei/.config/systemd/user/hoppin.service")
        );
        assert_eq!(
            shown(&l.commands[1]),
            "systemctl --user enable --now hoppin.service"
        );
        let m = install_plan(Os::Mac, &spec(), home, "kei");
        assert!(
            m.file
                .unwrap()
                .0
                .ends_with("Library/LaunchAgents/io.github.kent-tokyo.hoppin.plist")
        );
        let w = install_plan(Os::Windows, &spec(), home, r"PC\kei");
        assert!(w.file.is_none());
        assert_eq!(
            &w.commands[0][..10],
            [
                "schtasks", "/Create", "/F", "/TN", "hoppin", "/SC", "ONSTART", "/RU", r"PC\kei",
                "/RP"
            ]
        );
        let u = uninstall_plan(Os::Windows, "hoppin", home);
        assert_eq!(shown(&u.commands[1]), "schtasks /Delete /F /TN hoppin");
        assert!(valid_name("hoppin-2").is_ok());
        assert!(valid_name("a b").is_err());
    }
}
