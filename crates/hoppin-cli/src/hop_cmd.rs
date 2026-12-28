//! `hoppin hop`: Apache Hop projects.

use std::path::PathBuf;

pub const HELP: &str = "\
hoppin hop: Apache Hop projects (.hpl pipelines, .hwf workflows)

Usage:
  hoppin hop analyze [--env FILE]... [--json] <project folder | file.hpl | file.hwf>
  hoppin hop script-fingerprint --step NAME [--json] <file.hpl>
  hoppin hop import  [--env FILE]... [-o FILE] [--force] [--json] [--dry-run] [--diff] [--generator-value] [--guard-csv] [--fallback-policy FILE] [--year-guard-policy FILE] [--csv-manifest FILE] [--staged-replace-policy FILE]
                     <project folder | file.hpl | file.hwf | unit-test.json>
  hoppin hop audit    [--env FILE]... [--json] <folder | definition.toml>
  hoppin hop reimport [--env FILE]... [--json] [--dry-run] [--backup] [--force]
                     <folder | definition.toml>
  hoppin hop compare [--env FILE]... [--param NAME=VALUE]... [--ignore-order]
                     (--hop HOP_FOLDER | --hop-output FILE) <file.hpl> [-- HOP_ARGS...]

analyze   reads every pipeline and workflow (and project-config.json,
          metadata/rdbms connections) and reports what it takes to move
          them to Hoppin: transform and action types with Hoppin's support,
          how many files each roadmap phase covers, and settings to check
          (undefined variables, connections that are not defined, pipelines
          that are run but do not exist). Nothing is changed or run.

import    converts a pipeline to a Hoppin pipeline definition (run it with
          `hoppin run`). Written next to the .hpl as <name>.hoppin.toml
          unless -o says otherwise; an existing file is kept unless --force.
          Settings Hoppin does not carry over are listed. Imports CSV /
          text / Excel input, Select Values, Filter Rows (with true / false
          targets), Add Constants, Dummy, text / Excel output and table
          input / output, with branches, merges and error routes;
          `analyze` says what other pipelines need. A workflow becomes a
          Hoppin workflow, and each pipeline and workflow it runs is
          imported next to its Hop file (existing files are kept unless
          --force), with the unit tests it runs. A pipeline unit test
          (metadata/unit-test/<name>.json) becomes <name>.test.toml next to
          it, for `hoppin test`, and its pipeline is imported too.

          --diff writes nothing: it converts again and shows what that
          would change in each definition converted before (steps and
          settings; not comments or canvas positions), for example after
          upgrading Hoppin. Exit status: 0 same, 2 different, 1 error.

audit     finds the definitions converted from Hop files (the .hpl or .hwf
          beside them) that a new import would write differently, and says
          why. Nothing is written. Exit status: 0 all current, 2 something
          to look at, 1 error.

reimport  converts those again. A definition that was not changed by hand
          since its import is rewritten. One converted by 0.8.21 or earlier
          cannot be told apart from an edited one: --backup rewrites it and
          keeps the old file as *.bak. One that was changed by hand needs
          --force (also kept as *.bak). Description, tags, accept-findings
          and step positions are carried over; other edits are not merged.

compare   runs a pipeline with Apache Hop and with Hoppin and compares the
          two outputs row by row. --hop names the Hop folder (or set
          HOP_HOME): Hoppin runs hop-run with --file, --runconfig local,
          the --param values and anything after `--` (for example
          -- -j my-project -e dev). --hop-output compares with a file Hop
          already wrote instead. Hoppin writes its output to a temporary
          folder, so Hop's file is kept. Numbers that are equal count as
          equal (12000 / 12,000 / 12000.00). Exit status: 0 same,
          2 different, 1 error.

Options:
  --env FILE   a Hop environment file (JSON with \"variables\"); its
               variables count as defined. Can be given more than once.
  --generator-value  read legacy RowGenerator string values from <value>.
               Conflicting nullif or set_empty_string settings stop import.
  --guard-csv  require at least one row in each matched CSV input file
               and CSV output, and fail child pipelines on rejected rows.
  --fallback-policy FILE  stage and publish explicitly selected fallback pairs.
  --year-guard-policy FILE  replace explicitly reviewed scripts with strict year guards.
  --staged-replace-policy FILE  replace reviewed SQL calls with guarded staged transactions.
  --csv-manifest FILE     require named CSV files and exact input row counts;
                          optionally verify SHA-256 and byte counts.
  --json       the report as JSON
  --param NAME=VALUE  a pipeline parameter, for both runs
  --ignore-order      sort both outputs before comparing (Hop may change the
                      order when a transform runs in several copies)
";

pub fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            Ok(0)
        }
        Some("analyze") => analyze(&args[1..]),
        Some("script-fingerprint") => script_fingerprint(&args[1..]),
        Some("import") => import(&args[1..]),
        Some("compare") => compare(&args[1..]),
        Some("audit") => crate::hop_audit::audit(&args[1..]),
        Some("reimport") => crate::hop_audit::reimport(&args[1..]),
        Some(other) => Err(format!(
            "unknown command `hoppin hop {other}` ({})",
            hoppin_engine::suggest::closest(
                other,
                [
                    "analyze",
                    "script-fingerprint",
                    "import",
                    "audit",
                    "reimport",
                    "compare"
                ]
            )
            .map(|c| format!("did you mean `{c}`?"))
            .unwrap_or_else(|| {
                "commands: analyze, script-fingerprint, import, audit, reimport, compare".into()
            })
        )),
    }
}

fn script_fingerprint(args: &[String]) -> Result<u8, String> {
    let mut path = None;
    let mut step = None;
    let mut json = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--step" if step.is_none() => {
                step = Some(args.next().ok_or("--step needs a transform name")?.clone())
            }
            "--json" => json = true,
            value if value.starts_with('-') => {
                return Err(format!("unknown or repeated option {value}"));
            }
            value if path.is_none() => path = Some(PathBuf::from(value)),
            _ => return Err("give one pipeline file".into()),
        }
    }
    let path = path.ok_or("give one .hpl file")?;
    let step = step.ok_or("give --step NAME")?;
    let file = hoppin_hop::model::HopFile::read(&path)?;
    if file.kind != hoppin_hop::model::Kind::Pipeline {
        return Err("script fingerprint needs a pipeline".into());
    }
    let digest = hoppin_hop::import::year_guard_fingerprint(&file, &step)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "source": path, "step": step, "script_sha256": digest })
        );
    } else {
        println!("{digest}");
    }
    Ok(0)
}

fn analyze(args: &[String]) -> Result<u8, String> {
    let mut env = Vec::new();
    let mut json = false;
    let mut path: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--json" => json = true,
            "--env" => env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if let Some(p) = &path {
                    return Err(format!(
                        "give one project folder or file (got {} and {s})",
                        p.display()
                    ));
                }
                path = Some(PathBuf::from(s));
            }
        }
    }
    let path = path.ok_or(
        "give a Hop project folder or a .hpl / .hwf file, for example: hoppin hop analyze ./hop-project",
    )?;
    let report = hoppin_hop::analyze(&path, &env)?;
    if json {
        let s = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        println!("{s}");
    } else {
        print!("{}", report.to_text());
    }
    Ok(0)
}

/// The options of `hoppin hop import`.
struct ImportArgs {
    env: Vec<PathBuf>,
    out: Option<PathBuf>,
    force: bool,
    dry_run: bool,
    diff: bool,
    generator_value: bool,
    guard_csv: bool,
    fallback_config: Option<PathBuf>,
    year_config: Option<PathBuf>,
    manifest_config: Option<PathBuf>,
    staged_config: Option<PathBuf>,
    json: bool,
    path: Option<PathBuf>,
}

/// `None` after printing the help.
fn parse_import_args(args: &[String]) -> Result<Option<ImportArgs>, String> {
    let mut env = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut force = false;
    let mut dry_run = false;
    let mut diff = false;
    let mut generator_value = false;
    let mut guard_csv = false;
    let mut fallback_config: Option<PathBuf> = None;
    let mut year_config: Option<PathBuf> = None;
    let mut manifest_config: Option<PathBuf> = None;
    let mut staged_config: Option<PathBuf> = None;
    let mut json = false;
    let mut path: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "--force" => force = true,
            "--dry-run" => dry_run = true,
            "--diff" => diff = true,
            "--generator-value" => generator_value = true,
            "--guard-csv" => guard_csv = true,
            "--csv-manifest" => {
                if manifest_config.is_some() {
                    return Err("--csv-manifest can be specified once".into());
                }
                manifest_config = Some(PathBuf::from(
                    it.next().ok_or("--csv-manifest needs a JSON file")?,
                ));
                guard_csv = true;
            }
            "--year-guard-policy" => {
                if year_config.is_some() {
                    return Err("--year-guard-policy can be specified once".into());
                }
                year_config = Some(PathBuf::from(
                    it.next().ok_or("--year-guard-policy needs a JSON file")?,
                ));
                guard_csv = true;
            }
            "--fallback-policy" => {
                fallback_config = Some(PathBuf::from(
                    it.next().ok_or("--fallback-policy needs a JSON file")?,
                ));
                guard_csv = true;
            }
            "--staged-replace-policy" => {
                if staged_config.is_some() {
                    return Err("--staged-replace-policy can be specified once".into());
                }
                staged_config = Some(PathBuf::from(
                    it.next()
                        .ok_or("--staged-replace-policy needs a JSON file")?,
                ));
                guard_csv = true;
            }
            "--json" => json = true,
            "-o" | "--output" => {
                out = Some(PathBuf::from(it.next().ok_or("-o needs a file name")?))
            }
            "--env" => env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if path.is_some() {
                    return Err("give one project folder, .hpl or .hwf file".into());
                }
                path = Some(PathBuf::from(s));
            }
        }
    }
    if diff && (force || dry_run) {
        return Err("--diff writes nothing; leave out --force and --dry-run".into());
    }
    Ok(Some(ImportArgs {
        env,
        out,
        force,
        dry_run,
        diff,
        generator_value,
        guard_csv,
        fallback_config,
        year_config,
        manifest_config,
        staged_config,
        json,
        path,
    }))
}

fn import(args: &[String]) -> Result<u8, String> {
    let Some(ImportArgs {
        env,
        out,
        force,
        dry_run,
        diff,
        generator_value,
        guard_csv,
        fallback_config,
        year_config,
        manifest_config,
        staged_config,
        json,
        path,
    }) = parse_import_args(args)?
    else {
        return Ok(0);
    };
    let path = path.ok_or("give a .hpl or .hwf file, for example: hoppin hop import sales.hpl")?;
    let root = if path.is_dir() {
        if out.is_some() {
            return Err("-o needs a single input file".into());
        }
        Some(hoppin_core::paths::canonicalize(&path).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let manifest_policy = manifest_config
        .as_ref()
        .map(|config| {
            let root = root
                .as_ref()
                .ok_or("--csv-manifest requires a project folder")?;
            crate::hop_csv_manifest::Policy::load(root, config)
        })
        .transpose();
    let manifest_policy = match manifest_policy {
        Ok(policy) => policy,
        Err(error) => return import_failed(error, json, dry_run),
    };
    let year_policy = year_config
        .as_ref()
        .map(|config| {
            let root = root
                .as_ref()
                .ok_or("--year-guard-policy requires a project folder")?;
            crate::hop_year_policy::Policy::load(root, config)
        })
        .transpose();
    let year_policy = match year_policy {
        Ok(policy) => policy,
        Err(error) => return import_failed(error, json, dry_run),
    };
    let fallback_policy = fallback_config
        .as_ref()
        .map(|config| {
            let root = root
                .as_ref()
                .ok_or("--fallback-policy requires a project folder")?;
            crate::hop_fallback::Policy::load(
                root,
                config,
                &env,
                generator_value,
                year_policy.as_ref(),
            )
        })
        .transpose();
    let fallback_policy = match fallback_policy {
        Ok(policy) => policy,
        Err(error) => return import_failed(error, json, dry_run),
    };
    let staged_policy = staged_config
        .as_ref()
        .map(|config| {
            let root = root
                .as_ref()
                .ok_or("--staged-replace-policy requires a project folder")?;
            crate::hop_staged_policy::Policy::load(root, config, &env, generator_value)
        })
        .transpose();
    let staged_policy = match staged_policy {
        Ok(policy) => policy,
        Err(error) => return import_failed(error, json, dry_run),
    };
    let mut queue = Vec::new();
    if let Some(root) = &root {
        let mut inputs = Vec::new();
        hoppin_hop::analyze::collect_files(root, &mut inputs)?;
        if inputs.is_empty() {
            return Err(format!("{}: no .hpl or .hwf files found", root.display()));
        }
        inputs.sort();
        queue.extend(inputs.into_iter().map(|src| (default_output(&src), src)));
    } else {
        let out = out.unwrap_or_else(|| default_output(&path));
        queue.push((out, path.clone()));
    }
    if let Some(policy) = &manifest_policy
        && let Err(error) = policy.verify_collected(&queue)
    {
        return import_failed(error, json, dry_run);
    }
    if let Some(policy) = &year_policy
        && let Err(error) = policy.verify_collected(&queue)
    {
        return import_failed(error, json, dry_run);
    }
    if let Some(policy) = &staged_policy
        && let Err(error) = policy.verify_collected(&queue)
    {
        return import_failed(error, json, dry_run);
    }
    let policies = ImportPolicies {
        fallback: fallback_policy.as_ref(),
        year: year_policy.as_ref(),
        manifest: manifest_policy.as_ref(),
        staged: staged_policy.as_ref(),
    };
    let stamp = crate::hop_stamp::Stamp {
        guard_csv,
        generator_value,
        env: !env.is_empty(),
        policy: policies.fallback.is_some()
            || policies.year.is_some()
            || policies.manifest.is_some()
            || policies.staged.is_some(),
        ..Default::default()
    };
    let mut destinations = std::collections::BTreeMap::new();
    for (dst, src) in &queue {
        if let Some(previous) = destinations.insert(destination_key(dst), src.clone()) {
            return Err(format!(
                "{} and {} convert to the same TOML path {}",
                previous.display(),
                src.display(),
                dst.display()
            ));
        }
    }
    queue.reverse();
    let mut seen = std::collections::BTreeSet::new();
    let mut report = Vec::new();
    let mut failed = false;
    let mut changed = false;
    let mut pending_writes = Vec::new();
    while let Some((dst, src)) = queue.pop() {
        let key = hoppin_core::paths::canonicalize(&src).unwrap_or_else(|_| src.clone());
        if !seen.insert(key.clone()) {
            continue;
        }
        let top = root.is_none() && src == path;
        let mut found = None;
        let result = (|| {
            if root.as_ref().is_some_and(|root| !key.starts_with(root)) {
                return Err("referenced definition is outside the imported project folder".into());
            }
            let output_key = destination_key(&dst);
            if let Some(previous) = destinations.insert(output_key, src.clone())
                && hoppin_core::paths::canonicalize(&previous).ok().as_ref() != Some(&key)
                && previous != src
            {
                return Err(format!(
                    "output path is also used by {}",
                    previous.display()
                ));
            }
            if dst.exists() && !force && !dry_run && !diff {
                if top || guard_csv {
                    return Err(format!(
                        "{} already exists; use --force to replace it or -o for another name",
                        dst.display()
                    ));
                }
                return Ok(("kept", Vec::new(), Vec::new()));
            }
            let (text, notes, count, runs) =
                import_definition(&src, &env, generator_value, guard_csv, &policies)?;
            if diff {
                if !dst.exists() {
                    return Ok(("not_imported_yet", notes, runs));
                }
                let existing =
                    std::fs::read_to_string(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
                let c = crate::hop_diff::changes(&existing, &text)
                    .map_err(|e| format!("{}: {e}", dst.display()))?;
                let status = if c.diff.is_empty() {
                    "unchanged"
                } else {
                    "changed"
                };
                found = Some(c);
                return Ok((status, notes, runs));
            }
            if !dry_run {
                if guard_csv {
                    pending_writes.push((src.clone(), dst.clone(), text, notes.clone(), count));
                } else {
                    write_imported(&src, &dst, text, &notes, &count, &stamp, !json)?;
                }
            } else if !json {
                println!("{} -> {} (dry run, {count})", src.display(), dst.display());
                for note in &notes {
                    println!("  note: {note}");
                }
            }
            Ok((
                if notes.is_empty() {
                    "converted"
                } else {
                    "review"
                },
                notes,
                runs,
            ))
        })();
        let (status, notes) = match result {
            Ok((status, notes, runs)) => {
                if status == "kept" && !json {
                    println!(
                        "{} -> {} kept (it exists; --force replaces it)",
                        src.display(),
                        dst.display()
                    );
                }
                if diff && !json {
                    match (status, &found) {
                        ("changed", Some(c)) => {
                            println!("{}: a new import would change it", dst.display());
                            if !c.lost_brackets.is_empty() {
                                println!(
                                    "  JavaScript brackets were dropped by the earlier conversion \
                                     (0.8.16 or earlier): results can be wrong"
                                );
                            }
                            for line in c.diff.lines() {
                                println!("  {line}");
                            }
                        }
                        ("unchanged", _) => println!("{}: unchanged", dst.display()),
                        _ => println!("{}: not imported yet", src.display()),
                    }
                }
                changed |= status == "changed";
                queue.extend(
                    runs.into_iter()
                        .rev()
                        .map(|src| (default_output(&src), src)),
                );
                (status, notes)
            }
            Err(e) if top && !json => return Err(e),
            Err(e) => {
                failed = true;
                if !json {
                    eprintln!("  warning: {} was not imported: {e}", src.display());
                }
                ("not_imported", vec![e])
            }
        };
        if json {
            let mut item = serde_json::json!({
                "source": src, "output": dst, "status": status, "notes": notes,
            });
            if let Some(c) = found {
                item["diff"] = c.diff.into();
                item["lost_brackets"] = c.lost_brackets.into();
            }
            report.push(item);
        }
    }
    if guard_csv && !dry_run {
        if failed {
            for item in &mut report {
                if item["status"] == "converted" || item["status"] == "review" {
                    item["status"] = serde_json::json!("not_written");
                    item["notes"]
                        .as_array_mut()
                        .expect("report notes")
                        .push(serde_json::json!(
                            "another definition failed; guarded import wrote no files"
                        ));
                }
            }
            if !json {
                eprintln!("guarded import wrote no files because another definition failed");
            }
        } else {
            for (src, dst, text, notes, count) in pending_writes {
                write_imported(&src, &dst, text, &notes, &count, &stamp, !json)?;
            }
        }
    }
    if diff && let Some(root) = &root {
        for file in crate::hop_diff::without_source(root) {
            if json {
                report.push(serde_json::json!({ "output": file, "status": "source_missing" }));
            } else {
                println!(
                    "{}: its Hop file is not beside it; check it by hand",
                    file.display()
                );
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({ "ok": !failed, "dry_run": dry_run, "files": report })
            )
            .map_err(|e| e.to_string())?
        );
    }
    Ok(match (failed, changed) {
        (true, _) => 1,
        (false, true) => 2,
        (false, false) => 0,
    })
}

/// What an import without policy files writes for `src`, and its notes.
pub(crate) fn import_plain(
    src: &std::path::Path,
    env: &[PathBuf],
    generator_value: bool,
    guard_csv: bool,
) -> Result<(String, Vec<String>), String> {
    let none = ImportPolicies {
        fallback: None,
        year: None,
        manifest: None,
        staged: None,
    };
    import_definition(src, env, generator_value, guard_csv, &none).map(|r| (r.0, r.1))
}

/// Stops an import before it reads any definition: as a JSON report with
/// `--json`, otherwise as the command's error.
fn import_failed(error: String, json: bool, dry_run: bool) -> Result<u8, String> {
    if !json {
        return Err(error);
    }
    println!(
        "{}",
        serde_json::json!({ "ok": false, "dry_run": dry_run, "error": error })
    );
    Ok(1)
}

fn destination_key(path: &std::path::Path) -> String {
    // A project exported to a case-insensitive filesystem must still have
    // exactly one definition at each generated path.
    let parent = path.parent().unwrap_or(std::path::Path::new("."));
    let parent = hoppin_core::paths::canonicalize(parent).unwrap_or_else(|_| parent.to_owned());
    parent
        .join(path.file_name().unwrap_or_default())
        .to_string_lossy()
        .to_lowercase()
}

pub(crate) fn import_pipeline(
    src: &std::path::Path,
    env: &[PathBuf],
    generator: bool,
    policy: Option<&crate::hop_year_policy::Policy>,
) -> Result<hoppin_hop::import::Imported, String> {
    let guards = policy
        .map(|p| p.for_path(src))
        .transpose()?
        .unwrap_or_default();
    hoppin_hop::import::import_with_year_guards(src, env, generator, &guards)
}

struct ImportPolicies<'a> {
    fallback: Option<&'a crate::hop_fallback::Policy>,
    year: Option<&'a crate::hop_year_policy::Policy>,
    manifest: Option<&'a crate::hop_csv_manifest::Policy>,
    staged: Option<&'a crate::hop_staged_policy::Policy>,
}

fn import_definition(
    src: &std::path::Path,
    env: &[PathBuf],
    generator_value: bool,
    guard_csv: bool,
    policies: &ImportPolicies<'_>,
) -> Result<(String, Vec<String>, String, Vec<PathBuf>), String> {
    let ImportPolicies {
        fallback: fallback_policy,
        year: year_policy,
        manifest: manifest_policy,
        staged: staged_policy,
    } = *policies;
    if hoppin_hop::import_test::is_unit_test(src) {
        let i = hoppin_hop::import_test::import_test(src)?;
        let count = format!("{} expected data sets", i.test.expect.len());
        return Ok((
            hoppin_engine::unit_test::to_toml(&i.test),
            i.notes,
            count,
            i.runs,
        ));
    }
    match hoppin_hop::model::HopFile::read(src)?.kind {
        hoppin_hop::model::Kind::Pipeline => {
            let mut i = import_pipeline(src, env, generator_value, year_policy)?;
            if guard_csv
                && i.definition.steps.iter().any(|step| {
                    matches!(
                        step.kind,
                        hoppin_engine::definition::StepKind::CsvOutput { .. }
                    )
                })
            {
                i.definition.fail_on_rejected = true;
                if i.definition.steps.iter().any(|step| {
                    step.kind.writes()
                        || matches!(
                            step.kind,
                            hoppin_engine::definition::StepKind::Http(_)
                                | hoppin_engine::definition::StepKind::DbQuery(_)
                        )
                }) {
                    return Err("cannot guard CSV output in a pipeline with immediate external side effects".into());
                }
                if i.definition
                    .steps
                    .iter()
                    .filter(|step| step.kind.is_output())
                    .count()
                    != 1
                {
                    return Err("cannot guard multiple outputs as one atomic publication".into());
                }
                for step in &mut i.definition.steps {
                    if let hoppin_engine::definition::StepKind::CsvInput { min_file_rows, .. } =
                        &mut step.kind
                    {
                        *min_file_rows = (*min_file_rows).max(1);
                        i.notes.push(format!(
                            "{}: require at least one parsed row per input CSV file",
                            step.name
                        ));
                    }
                    if let hoppin_engine::definition::StepKind::CsvOutput {
                        min_rows,
                        hop_compat,
                        validate_csv,
                        footer,
                        ending_line,
                        line_ending,
                        ..
                    } = &mut step.kind
                    {
                        if *hop_compat
                            && (*footer
                                || ending_line.is_some()
                                || line_ending.as_deref() == Some("none"))
                        {
                            return Err(format!(
                                "{}: guarded Hop CSV output requires record terminators and no footer or ending line",
                                step.name
                            ));
                        }
                        *min_rows = (*min_rows).max(1);
                        if *hop_compat {
                            *validate_csv = true;
                        }
                        i.notes.push(format!(
                            "{}: require at least one output row and validate Hop CSV records",
                            step.name
                        ));
                    }
                }
            }
            if year_policy
                .map(|policy| policy.for_path(src))
                .transpose()?
                .is_some_and(|guards| !guards.is_empty())
                && (!i.definition.fail_on_rejected
                    || i.definition
                        .steps
                        .iter()
                        .filter(|step| {
                            matches!(
                                step.kind,
                                hoppin_engine::definition::StepKind::CsvOutput { .. }
                            )
                        })
                        .count()
                        != 1
                    || i.definition
                        .steps
                        .iter()
                        .filter(|step| step.kind.is_output())
                        .count()
                        != 1
                    || i.definition.steps.iter().any(|step| {
                        step.kind.writes()
                            || matches!(
                                step.kind,
                                hoppin_engine::definition::StepKind::Http(_)
                                    | hoppin_engine::definition::StepKind::DbQuery(_)
                            )
                    }))
            {
                return Err("year guard policy needs one guarded CSV output and no immediate external side effects".into());
            }
            if let Some(policy) = manifest_policy {
                policy.pipeline(src, &mut i.definition, &mut i.notes)?;
            }
            if let Some(policy) = fallback_policy {
                policy.pipeline(src, &mut i.definition, &mut i.notes)?;
            }
            let count = format!("{} steps", i.definition.steps.len());
            Ok((i.definition.to_toml(), i.notes, count, Vec::new()))
        }
        hoppin_hop::model::Kind::Workflow => {
            let mut i = hoppin_hop::import_wf::import_workflow(src, env)?;
            if guard_csv {
                if i.notes
                    .iter()
                    .any(|note| note.contains("names a variable without a default; import it"))
                {
                    return Err(
                        "guarded import requires every child definition to be resolved".into(),
                    );
                }
                let folder = hoppin_core::paths::canonicalize(src)
                    .map_err(|e| e.to_string())?
                    .parent()
                    .ok_or("workflow has no parent directory")?
                    .to_owned();
                let mut child_csv_cache = std::collections::HashMap::new();
                let mut sources = std::collections::HashMap::new();
                for source in &i.runs {
                    if source
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("hpl"))
                    {
                        sources.insert(crate::hop_fallback::source_output_path(source)?, source);
                    }
                }
                let mut guarded = Vec::new();
                for action in &i.definition.actions {
                    if matches!(
                        action.kind,
                        hoppin_engine::workflow::ActionKind::PipelineEachRow { .. }
                    ) {
                        return Err(format!(
                            "{}: guarded import does not cover a pipeline run once per result row",
                            action.name
                        ));
                    }
                    if matches!(
                        action.kind,
                        hoppin_engine::workflow::ActionKind::Pipeline { .. }
                    ) {
                        let output = crate::hop_fallback::action_output_path(
                            &i.definition,
                            &folder,
                            &action.name,
                        )?;
                        let source = sources.get(&output).ok_or_else(|| {
                            format!(
                                "{}: guarded import cannot resolve the child pipeline",
                                action.name
                            )
                        })?;
                        let has_csv = if let Some(cached) = child_csv_cache.get(*source) {
                            *cached
                        } else {
                            let child = import_pipeline(source, env, generator_value, year_policy)?;
                            let has_csv = child.definition.steps.iter().any(|step| {
                                matches!(
                                    step.kind,
                                    hoppin_engine::definition::StepKind::CsvOutput { .. }
                                )
                            });
                            child_csv_cache.insert((*source).clone(), has_csv);
                            has_csv
                        };
                        if has_csv {
                            guarded.push(action.name.clone());
                        }
                    }
                }
                for action in &mut i.definition.actions {
                    if guarded.contains(&action.name)
                        && let hoppin_engine::workflow::ActionKind::Pipeline {
                            fail_on_rejected,
                            wait,
                            ..
                        } = &mut action.kind
                    {
                        if *wait != hoppin_engine::workflow::ChildWait::UntilFinished {
                            return Err(format!(
                                "{}: guarded child must finish before the workflow continues",
                                action.name
                            ));
                        }
                        *fail_on_rejected = true;
                        i.notes.push(format!(
                            "{}: fail the child pipeline on rejected rows",
                            action.name
                        ));
                    }
                }
            }
            if let Some(policy) = fallback_policy {
                policy.workflow(src, &mut i.definition, &mut i.notes)?;
            }
            if let Some(policy) = staged_policy {
                policy.workflow(src, &mut i.definition, &mut i.notes)?;
            }
            let count = format!("{} actions", i.definition.actions.len());
            Ok((i.definition.to_toml(), i.notes, count, i.runs))
        }
    }
}

/// `sales.hpl` -> `sales.hoppin.toml` in the same folder (a unit test
/// `x.json` -> `x.test.toml`).
pub(crate) fn default_output(path: &std::path::Path) -> PathBuf {
    if path.extension().is_some_and(|e| e == "json") {
        return hoppin_hop::import_test::test_file_name(path);
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}.hoppin.toml"))
}

/// Writes an imported definition with its notes as a comment on top.
pub(crate) fn write_imported(
    path: &std::path::Path,
    out: &std::path::Path,
    mut text: String,
    notes: &[String],
    count: &str,
    options: &crate::hop_stamp::Stamp,
    verbose: bool,
) -> Result<(), String> {
    let same_folder =
        out.parent().map(|p| p.canonicalize().ok()) == path.parent().map(|p| p.canonicalize().ok());
    if !notes.is_empty() {
        let mut head = String::from("# Imported from ");
        head.push_str(
            &path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        head.push_str(". Not carried over:\n");
        for n in notes {
            head.push_str("#   ");
            head.push_str(n);
            head.push('\n');
        }
        text = head + &text;
    }
    if !out.to_string_lossy().ends_with(".test.toml") {
        text = crate::hop_stamp::add(text, path, options);
    }
    std::fs::write(out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    if !verbose {
        return Ok(());
    }
    println!("{} -> {} ({count})", path.display(), out.display());
    for n in notes {
        println!("  note: {n}");
    }
    if !same_folder {
        println!(
            "  note: relative paths in the definition are relative to its own folder ({})",
            out.parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        );
    }
    Ok(())
}

fn compare(args: &[String]) -> Result<u8, String> {
    use hoppin_engine::compare::{CompareOptions, compare};
    use hoppin_engine::runner::{self, Endpoint, RunOptions};

    let mut env = Vec::new();
    let mut params = Vec::new();
    let mut hop: Option<PathBuf> = None;
    let mut hop_output: Option<PathBuf> = None;
    let mut ignore_order = false;
    let mut path: Option<PathBuf> = None;
    let mut hop_args: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--" => {
                hop_args = it.by_ref().cloned().collect();
            }
            "--ignore-order" => ignore_order = true,
            "--env" => env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            "--hop" => {
                hop = Some(PathBuf::from(
                    it.next().ok_or("--hop needs the Hop folder")?,
                ))
            }
            "--hop-output" => {
                hop_output = Some(PathBuf::from(
                    it.next().ok_or("--hop-output needs the file Hop wrote")?,
                ))
            }
            "--param" | "-p" => {
                let v = it.next().ok_or("--param needs NAME=VALUE")?;
                let (k, v) = v
                    .split_once('=')
                    .ok_or_else(|| format!("--param {v}: write NAME=VALUE"))?;
                params.push((k.trim().to_string(), v.to_string()));
            }
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if path.is_some() {
                    return Err("give one .hpl or .hwf file".into());
                }
                path = Some(PathBuf::from(s));
            }
        }
    }
    let path =
        path.ok_or("give a .hpl file, for example: hoppin hop compare --hop ~/hop sales.hpl")?;
    let imported = hoppin_hop::import::import(&path, &env)?;
    let def = imported.definition;
    if let Some(step) = def.steps.iter().find(|step| step.kind.writes()) {
        return Err(format!(
            "step `{}` can have side effects; compare already-produced snapshots using compare-csv",
            step.name
        ));
    }
    let base_dir = hoppin_core::paths::canonicalize(&path)
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let opts = RunOptions {
        quality_review: None,
        reference_trace: None,
        base_dir,
        params: params.clone(),
        use_env: true,
        env_file: Vec::new(),
        // A comparison reads everything and leaves the saved checkpoints alone.
        state_file: Some(
            std::env::temp_dir().join(format!("hoppin-compare-{}.state.json", std::process::id())),
        ),
        full: true,
        progress: None,
        cancel: None,
        reject_file: None,
        resume_from: None,
        result_rows: None,
        capture: None,
        fail_on_rejected: false,
    };
    let plan = runner::plan(&def, &opts)?;
    let [(out_name, out_end)] = &plan.outputs[..] else {
        return Err(format!(
            "the pipeline has {} outputs; compare works with one output now",
            plan.outputs.len()
        ));
    };
    let Endpoint::File(hop_file) = out_end.clone() else {
        return Err(
            "compare works with file outputs (text / Excel) now; comparing tables comes later"
                .into(),
        );
    };
    let out_step = plan
        .steps
        .iter()
        .find(|s| s.name == *out_name)
        .expect("listed")
        .clone();

    // Hop's side.
    let hop_file = match (hop_output, hop) {
        (Some(f), _) => f,
        (None, hop) => {
            let dir = hop
                .or_else(|| std::env::var_os("HOP_HOME").map(PathBuf::from))
                .ok_or(
                    "give --hop <Hop folder> (or set HOP_HOME) to run the pipeline with Hop, \
                     or --hop-output <file> with what Hop already wrote",
                )?;
            run_hop(&dir, &path, &params, &hop_args, &hop_file)?;
            hop_file
        }
    };
    if !hop_file.is_file() {
        return Err(format!("{}: the file does not exist", hop_file.display()));
    }

    // Hoppin's side, into a temporary folder.
    let tmp = std::env::temp_dir().join(format!("hoppin-compare-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let name = hop_file
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "output".into());
    let ours = tmp.join(name);
    let ran = runner::run(&runner::with_output_file(&def, &ours)?, &opts)?;
    let r = &ran.report;
    println!(
        "Hoppin: {} rows read, {} written, {} left out by filters, {} rejected -> {}",
        r.read,
        r.written,
        r.skipped,
        r.rejected,
        ours.display()
    );

    let mut left = runner::read_output(&out_step, &hop_file)?;
    let mut right = runner::read_output(&out_step, &ours)?;
    let c = compare(
        left.as_mut(),
        right.as_mut(),
        CompareOptions {
            ignore_order,
            ..CompareOptions::default()
        },
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Hop:    {} rows in {}\nHoppin: {} rows",
        c.left_rows,
        hop_file.display(),
        c.right_rows
    );
    for n in &c.column_notes {
        println!("  {n}");
    }
    if c.is_same() {
        println!("same: every row matches");
        return Ok(0);
    }
    println!(
        "different: {} row(s) differ (first = Hop, second = Hoppin)",
        c.different_rows
    );
    for d in &c.differences {
        println!("  {d}");
    }
    if c.different_rows as usize > c.differences.len() {
        println!("  ...");
    }
    if !ignore_order && c.left_rows == c.right_rows && c.different_rows > 0 {
        println!("If only the row order differs, try --ignore-order.");
    }
    Ok(2)
}

/// Runs `hop-run` from the Hop folder `dir` and checks that it wrote `out`.
fn run_hop(
    dir: &std::path::Path,
    hpl: &std::path::Path,
    params: &[(String, String)],
    extra: &[String],
    out: &std::path::Path,
) -> Result<(), String> {
    let script = dir.join(if cfg!(windows) {
        "hop-run.bat"
    } else {
        "hop-run.sh"
    });
    if !script.is_file() {
        return Err(format!(
            "{} not found; --hop (or HOP_HOME) must be the Apache Hop folder",
            script.display()
        ));
    }
    let hpl =
        hoppin_core::paths::canonicalize(hpl).map_err(|e| format!("{}: {e}", hpl.display()))?;
    let before = std::fs::metadata(out).and_then(|m| m.modified()).ok();
    let mut cmd = std::process::Command::new(&script);
    cmd.current_dir(dir)
        .arg(format!("--file={}", hpl.display()))
        .arg("--runconfig=local");
    if !params.is_empty() {
        let list: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        cmd.arg(format!("--parameters={}", list.join(",")));
    }
    cmd.args(extra);
    println!("Hop: running {} ...", script.display());
    let status = cmd
        .status()
        .map_err(|e| format!("cannot run {}: {e}", script.display()))?;
    if !status.success() {
        return Err(format!(
            "Hop failed ({status}); see its log above. Nothing was compared"
        ));
    }
    let after = std::fs::metadata(out).and_then(|m| m.modified()).ok();
    if after.is_none() || after == before {
        return Err(format!(
            "Hop finished but did not write {}; if Hop writes elsewhere (other variables or environment), use --hop-output",
            out.display()
        ));
    }
    Ok(())
}
