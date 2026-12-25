//! `hoppin users`: who may sign in to `hoppin serve`.

use std::path::PathBuf;

use hoppin_server::users::{Users, default_path, new_password};

const HELP: &str = "\
hoppin users: who may sign in to hoppin serve

Usage:
  hoppin users add NAME [--admin] [--role ROLE]... [--folder DIR]
  hoppin users password NAME [--folder DIR]
  hoppin users remove NAME [--folder DIR]
  hoppin users list [--folder DIR]
  hoppin users off [--folder DIR]

Commands:
  add        add a user and print a first password, which they change when
             they sign in; the first user must be an administrator
  password   give a user a new first password
  remove     remove a user
  list       show the users and their roles
  off        remove all users: hoppin serve asks no one to sign in any more

Options:
  --admin        may do everything, and manages users and roles
  --role ROLE    a role made on the Settings page of the web UI (repeat it
                 for more)
  --folder DIR   the folder hoppin serve works in (default: this folder)

Without users hoppin serve works as before. After the first user is added,
or after `off`, start it again. Roles say which pipelines and workflows a
user may view, run and edit; set them on the Settings page.

The limits hold in the web UI and its API. Someone who can use the command
line on this computer is not limited by them.";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Add {
        name: String,
        admin: bool,
        roles: Vec<String>,
    },
    Password(String),
    Remove(String),
    List,
    Off,
}

fn parse(args: &[String]) -> Result<Option<(Command, Option<PathBuf>)>, String> {
    let (mut words, mut roles) = (Vec::new(), Vec::new());
    let (mut admin, mut folder) = (false, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--admin" => admin = true,
            "--role" => roles.push(value()?),
            "--folder" => folder = Some(PathBuf::from(value()?)),
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            _ => words.push(arg.clone()),
        }
    }
    let Some(command) = words.first().cloned() else {
        return Ok(None);
    };
    let mut name = || match words.len() {
        1 => Err(format!("hoppin users {command} needs a name")),
        2 => Ok(words.remove(1)),
        _ => Err(format!(
            "one name at a time (quote a name with spaces): {}",
            words[1..].join(" ")
        )),
    };
    let command = match command.as_str() {
        "add" => Command::Add {
            name: name()?,
            admin,
            roles: std::mem::take(&mut roles),
        },
        "password" => Command::Password(name()?),
        "remove" => Command::Remove(name()?),
        "list" => Command::List,
        "off" => Command::Off,
        other => {
            return Err(format!(
                "unknown command `{other}`: use add, password, remove, list or off"
            ));
        }
    };
    if !matches!(command, Command::Add { .. }) && (admin || !roles.is_empty()) {
        return Err("--admin and --role go with `hoppin users add`".into());
    }
    Ok(Some((command, folder)))
}

/// Returns the exit status.
pub fn run(args: &[String]) -> Result<u8, String> {
    let Some((command, folder)) = parse(args)? else {
        println!("{HELP}");
        return Ok(0);
    };
    let folder = match folder {
        Some(f) => f,
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    if !folder.is_dir() {
        return Err(format!("--folder {}: no such folder", folder.display()));
    }
    let path = default_path(&folder);
    // Only adding makes the file.
    if !path.exists() && !matches!(command, Command::Add { .. }) {
        if command == Command::List {
            println!(
                "No users in {}: no one is asked to sign in.",
                folder.display()
            );
            return Ok(0);
        }
        return Err(format!("no users in {}", folder.display()));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let users = Users::open(&path).await?;
        match command {
            Command::Add { name, admin, roles } => {
                let first = users.list().await?.is_empty();
                if first && !admin {
                    return Err(format!(
                        "the first user must be an administrator: hoppin users add {name} --admin"
                    ));
                }
                let password = new_password()?;
                let user = users.add(&name, admin, &roles, &password).await?;
                println!("User:           {}", user.name);
                println!("First password: {password}");
                println!("(shown only now; it is changed at the first sign-in)");
                if first {
                    println!(
                        "Start hoppin serve in {} again: from now on it asks for a name and a password.",
                        folder.display()
                    );
                }
            }
            Command::Password(name) => {
                let password = new_password()?;
                users.set_password(&name, &password, true).await?;
                println!("First password: {password}");
                println!("(shown only now; it is changed at the next sign-in)");
            }
            Command::Remove(name) => {
                users.remove(&name).await?;
                println!("Removed {name}.");
            }
            Command::List => {
                let list = users.list().await?;
                if list.is_empty() {
                    println!("No users: no one is asked to sign in.");
                }
                for u in list {
                    let what = if u.admin {
                        "administrator".to_string()
                    } else if u.roles.is_empty() {
                        "no roles".to_string()
                    } else {
                        u.roles.join(", ")
                    };
                    println!("{}\t{what}", u.name);
                }
            }
            Command::Off => {
                users.remove_all().await?;
                println!("Removed all users (roles are kept). Start hoppin serve again: it asks no one to sign in.");
            }
        }
        Ok(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn commands() {
        let (c, folder) = parse(&s(&[
            "add", "田中", "--role", "a", "--role", "b", "--folder", "x",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            c,
            Command::Add {
                name: "田中".into(),
                admin: false,
                roles: s(&["a", "b"])
            }
        );
        assert_eq!(folder, Some(PathBuf::from("x")));
        assert!(parse(&[]).unwrap().is_none());
        for bad in [
            &["add"][..],
            &["add", "a", "b"],
            &["nope"],
            &["remove", "a", "--admin"],
            &["add", "a", "--nope"],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn users_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().display().to_string();
        let go = |v: &[&str]| run(&s(&[v, &["--folder", &folder]].concat()));
        assert!(go(&["remove", "a"]).is_err());
        assert!(go(&["list"]).is_ok());
        assert!(!default_path(dir.path()).exists());
        assert!(go(&["add", "a"]).is_err(), "not an administrator");
        assert!(go(&["add", "a", "--admin"]).is_ok());
        assert!(go(&["add", "b", "--role", "none"]).is_err());
        assert!(go(&["add", "b"]).is_ok());
        assert!(go(&["password", "b"]).is_ok());
        assert!(go(&["remove", "a"]).is_err(), "the last administrator");
        assert!(go(&["off"]).is_ok());
    }
}
