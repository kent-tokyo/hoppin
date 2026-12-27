use super::*;

/// Grants as `rwx`-like letters: `v`iew, `r`un, `e`dit.
fn role(name: &str, grants: &[(&str, &str)], parameters: &[&str]) -> Role {
    Role {
        name: name.into(),
        grants: grants
            .iter()
            .map(|(w, can)| Grant {
                workflow: w.to_string(),
                can: Can {
                    view: can.contains('v'),
                    run: can.contains('r'),
                    edit: can.contains('e'),
                },
            })
            .collect(),
        parameters: parameters.iter().map(|s| s.to_string()).collect(),
        trusted: false,
    }
}

fn letters(roles: &[Role], path: &str) -> String {
    let can = allowed(roles, path).can;
    [(can.view, 'v'), (can.run, 'r'), (can.edit, 'e')]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, c)| *c)
        .collect()
}

#[test]
fn roles_cover_files_and_folders() {
    let sales = [role(
        "sales",
        &[("経理/*", "r"), ("all/**", "r"), ("a[1].toml", "r")],
        &["MONTH"],
    )];
    for yes in ["経理/x.toml", "all/x.toml", "all/b/x.toml", "a[1].toml"] {
        assert_eq!(letters(&sales, yes), "r", "{yes}");
    }
    for no in ["x.toml", "経理/b/x.toml", "経理部/x.toml", "All/x.toml"] {
        assert_eq!(letters(&sales, no), "", "{no}");
    }
}

#[test]
fn each_permission_stands_alone() {
    let roles = [role(
        "a",
        &[
            ("v", "v"),
            ("r", "r"),
            ("vr", "vr"),
            ("e", "e"),
            ("er", "er"),
        ],
        &["MONTH"],
    )];
    for (path, can) in [
        ("v", "v"),
        ("r", "r"),
        ("vr", "vr"),
        ("e", "ve"),
        ("er", "vre"),
    ] {
        assert_eq!(letters(&roles, path), can);
    }
    // Roles add up; parameters and trust stay with the files of a role.
    let mut b = role("b", &[("v", "r"), ("x", "e")], &["YEAR"]);
    b.trusted = true;
    let both = [roles[0].clone(), b];
    assert_eq!(letters(&both, "v"), "vr");
    assert_eq!(allowed(&both, "v").parameters, ["YEAR"]);
    assert_eq!(allowed(&both, "r").parameters, ["MONTH"]);
    assert!(!allowed(&both, "v").trusted && !allowed(&both, "e").trusted);
    assert!(allowed(&both, "x").trusted);
}

#[tokio::test]
async fn users_sign_in_and_out() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Users::of_folder(dir.path()).await.unwrap().is_none());
    let u = Users::open(&default_path(dir.path())).await.unwrap();
    assert!(Users::of_folder(dir.path()).await.unwrap().is_none());
    assert!(u.add("a", false, &[], "first password").await.is_err());
    assert!(u.add("Admin", true, &[], "short").await.is_err());
    u.add("Admin", true, &[], "first password").await.unwrap();
    assert!(
        u.add("ａｄｍｉｎ", true, &[], "first password")
            .await
            .is_err()
    );
    assert!(
        u.add("b", false, &["x".into()], "first password")
            .await
            .is_err()
    );
    u.save_role(&role("x", &[("*", "e"), ("y", "")], &[]))
        .await
        .unwrap();
    assert_eq!(u.roles().await.unwrap(), [role("x", &[("*", "ve")], &[])]);
    u.add("b", false, &["x".into()], "first password")
        .await
        .unwrap();
    assert!(Users::of_folder(dir.path()).await.unwrap().is_some());

    // The last administrator stays one.
    assert!(u.change("admin", false, &[]).await.is_err());
    assert!(u.remove("admin").await.is_err());

    let (who, session) = u.sign_in("B", "first password").await.unwrap();
    assert!(who.must_change && !who.admin);
    assert_eq!(u.of_session(&session).await.unwrap(), Some(who));
    let changed = u
        .change_own("b", "first password", "second password")
        .await
        .unwrap();
    assert_eq!(u.of_session(&session).await.unwrap(), None);
    assert!(!u.of_session(&changed).await.unwrap().unwrap().must_change);

    u.remove_role("x").await.unwrap();
    assert!(
        u.of_session(&changed)
            .await
            .unwrap()
            .unwrap()
            .roles
            .is_empty()
    );
    u.remove("b").await.unwrap();
    assert_eq!(u.of_session(&changed).await.unwrap(), None);

    let (_, session) = u.sign_in("admin", "first password").await.unwrap();
    u.sign_out(&session).await.unwrap();
    assert_eq!(u.of_session(&session).await.unwrap(), None);
    // Neither the password nor the session can be read from the file.
    let raw = std::fs::read(default_path(dir.path())).unwrap();
    assert!(!raw.windows(14).any(|w| w == b"first password"));
}

#[tokio::test]
async fn guesses_have_to_wait() {
    let dir = tempfile::tempdir().unwrap();
    let u = Users::open(&default_path(dir.path())).await.unwrap();
    u.add("admin", true, &[], "first password").await.unwrap();
    for _ in 0..TRIES {
        assert_eq!(
            u.sign_in("admin", "guess").await.err(),
            Some(Refused::Wrong)
        );
    }
    assert!(matches!(
        u.sign_in("admin", "first password").await,
        Err(Refused::Wait(1..=30))
    ));
    assert_eq!(
        u.sign_in("nobody", "guess").await.err(),
        Some(Refused::Wrong)
    );
    // A password set anew lets the user in at once.
    u.set_password("admin", "another password", true)
        .await
        .unwrap();
    assert!(u.sign_in("admin", "another password").await.is_ok());
}

#[tokio::test]
async fn guesses_sent_at_once_have_to_wait_too() {
    let dir = tempfile::tempdir().unwrap();
    let u = Users::open(&default_path(dir.path())).await.unwrap();
    u.add("admin", true, &[], "first password").await.unwrap();
    let u = std::sync::Arc::new(u);
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let u = u.clone();
        all.spawn(async move { u.sign_in("admin", "guess").await.err() });
    }
    let answers = all.join_all().await;
    let looked_at = answers.iter().filter(|a| **a == Some(Refused::Wrong));
    assert_eq!(looked_at.count(), TRIES as usize);
    assert!(matches!(
        u.sign_in("admin", "first password").await,
        Err(Refused::Wait(_))
    ));
}

/// Writes what [`allowed`] answers for every case, for
/// `formal/access/Check.lean` to compare with its model.
#[test]
fn access_matrix() {
    let Ok(file) = std::env::var("HOPPIN_ACCESS_CASES") else {
        return;
    };
    let patterns = ["a/x", "a/*", "a/**", "ab/*", "*", "**"];
    let paths = [
        "a/x", "a/y", "a/b/x", "ab/x", "a/.h", "a/.h/x", "a/b/.h", "x", ".h",
    ];
    let mut roles = Vec::new();
    for (p, pattern) in patterns.iter().enumerate() {
        for bits in 0..8 {
            for trusted in [false, true] {
                // A second grant, to add up within one role.
                let other = patterns[(p + 1 + bits) % patterns.len()];
                let second = if bits % 3 == 0 { "010" } else { "100" };
                let first = format!("{}{}{}", bits >> 2 & 1, bits >> 1 & 1, bits & 1);
                roles.push((trusted, [(*pattern, first), (other, second.to_string())]));
            }
        }
    }
    let built = |n: usize| {
        let (trusted, grants) = &roles[n];
        let grants: Vec<(&str, String)> = grants
            .iter()
            .map(|(w, bits)| {
                let can = "vre"
                    .chars()
                    .zip(bits.chars())
                    .filter_map(|(c, b)| (b == '1').then_some(c))
                    .collect();
                (*w, can)
            })
            .collect();
        let grants: Vec<(&str, &str)> = grants.iter().map(|(w, c)| (*w, c.as_str())).collect();
        let parameter = format!("p{n}");
        let mut r = role("r", &grants, &[&parameter]);
        r.trusted = *trusted;
        r
    };
    let told = |n: usize| {
        let (trusted, grants) = &roles[n];
        let grants: Vec<String> = grants.iter().map(|(w, b)| format!("{w}={b}")).collect();
        format!("{},p{n},{}", u8::from(*trusted), grants.join("+"))
    };
    let mut out = String::new();
    for i in 0..roles.len() {
        for j in (i % 7..roles.len()).step_by(7) {
            let pair = [built(i), built(j)];
            for path in paths {
                let a = allowed(&pair, path);
                out.push_str(&format!(
                    "{path} {};{} {}{}{}{}:{}\n",
                    told(i),
                    told(j),
                    u8::from(a.can.view),
                    u8::from(a.can.run),
                    u8::from(a.can.edit),
                    u8::from(a.trusted),
                    a.parameters.join(","),
                ));
            }
        }
    }
    std::fs::write(file, out).unwrap();
}
