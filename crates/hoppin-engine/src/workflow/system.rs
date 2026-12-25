//! `check-system`: CPU, memory and disk use of the computer running Hoppin.

use super::*;

/// The limit of each measure when a `check-system` action names none.
const DEFAULT_LIMIT: f64 = 90.0;

/// How long the CPU is watched when `seconds` is not given. One busy moment
/// is not a problem, so the use is averaged.
const DEFAULT_SECONDS: u64 = 10;

/// Settings of a `check-system` action. Limits are percentages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemCheck {
    pub max_cpu: Option<String>,
    pub max_memory: Option<String>,
    pub max_disk: Option<String>,
    /// A folder on the disk to check; the workflow's folder if not given.
    pub folder: Option<String>,
    /// Seconds the CPU use is averaged over.
    pub seconds: Option<String>,
    /// Gets the measured values as text, also when the action fails.
    pub result_variable: Option<String>,
}

impl SystemCheck {
    /// Checks the values that do not wait for a parameter.
    pub(super) fn validate(&self) -> Result<(), String> {
        let fixed = |v: &Option<String>| v.clone().filter(|v| !v.contains("${"));
        for (key, limit) in self.limits() {
            if let Some(v) = fixed(limit) {
                parse_percent(key, &v)?;
            }
        }
        if let Some(v) = fixed(&self.seconds) {
            parse_seconds(&v)?;
        }
        Ok(())
    }

    fn limits(&self) -> [(&'static str, &Option<String>); 3] {
        [
            ("max-cpu", &self.max_cpu),
            ("max-memory", &self.max_memory),
            ("max-disk", &self.max_disk),
        ]
    }

    /// Every setting that may hold a `${NAME}`.
    pub fn texts_mut(&mut self) -> impl Iterator<Item = &mut String> + '_ {
        [
            &mut self.max_cpu,
            &mut self.max_memory,
            &mut self.max_disk,
            &mut self.folder,
            &mut self.seconds,
        ]
        .into_iter()
        .flatten()
    }
}

fn parse_percent(key: &str, v: &str) -> Result<f64, String> {
    v.trim()
        .trim_end_matches('%')
        .trim_end()
        .parse::<f64>()
        .ok()
        .filter(|n| *n > 0.0 && *n <= 100.0)
        .ok_or_else(|| {
            format!("{key} = \"{v}\": write a percentage above 0 and up to 100, such as 90")
        })
}

fn parse_seconds(v: &str) -> Result<u64, String> {
    v.trim()
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=3600).contains(n))
        .ok_or_else(|| {
            format!("seconds = \"{v}\": write a whole number from 1 to 3600, such as 10")
        })
}

/// `CPU 97.2% (limit 90%), memory 41.0%`, and whether a limit was reached.
fn report(measured: &[(&str, f64, f64)]) -> (String, bool) {
    let mut high = false;
    let parts: Vec<String> = measured
        .iter()
        .map(|(name, used, limit)| {
            // Compare what is shown, so "90.0% (limit 90%)" is never a pass.
            let used = (used * 10.0).round() / 10.0;
            if used >= *limit {
                high = true;
                format!("{name} {used:.1}% (limit {limit}%)")
            } else {
                format!("{name} {used:.1}%")
            }
        })
        .collect();
    (parts.join(", "), high)
}

fn memory_percent() -> Result<f64, String> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    match system.total_memory() {
        0 => Err("cannot read the memory use of this computer".into()),
        total => Ok(system.used_memory() as f64 * 100.0 / total as f64),
    }
}

/// Counts space reserved for the system as used: files cannot go there.
fn disk_percent(folder: &Path) -> Result<f64, String> {
    let failed = |e: String| format!("cannot read the disk use of {}: {e}", folder.display());
    // Windows answers for the drive even when the folder does not exist.
    std::fs::metadata(folder).map_err(|e| failed(e.to_string()))?;
    let space = fs4::statvfs(folder).map_err(|e| failed(e.to_string()))?;
    match space.total_space() {
        0 => Err(failed("its size is reported as 0".into())),
        total => Ok(100.0 - space.available_space() as f64 * 100.0 / total as f64),
    }
}

impl Ctx<'_> {
    pub(super) fn check_system_action(&mut self, check: &SystemCheck) -> Result<String, String> {
        let mut limits = [None; 3];
        for (slot, (key, limit)) in limits.iter_mut().zip(check.limits()) {
            if let Some(v) = limit {
                *slot = Some(parse_percent(key, &self.sub(v)?)?);
            }
        }
        if limits.iter().all(Option::is_none) {
            limits = [Some(DEFAULT_LIMIT); 3];
        }
        let seconds = match &check.seconds {
            Some(s) => parse_seconds(&self.sub(s)?)?,
            None => DEFAULT_SECONDS,
        };
        let folder = match &check.folder {
            Some(f) => self.path(f)?,
            None => definition::resolve_path(".", self.base),
        };
        let [cpu, memory, disk] = limits;
        let mut measured = Vec::new();
        if let Some(limit) = cpu {
            let mut system = sysinfo::System::new();
            system.refresh_cpu_usage();
            self.wait_action(&seconds)?;
            system.refresh_cpu_usage();
            if system.cpus().is_empty() {
                return Err("cannot read the CPU use of this computer".into());
            }
            measured.push(("CPU", f64::from(system.global_cpu_usage()), limit));
        }
        if let Some(limit) = memory {
            measured.push(("memory", memory_percent()?, limit));
        }
        if let Some(limit) = disk {
            measured.push(("disk", disk_percent(&folder)?, limit));
        }
        let (text, high) = report(&measured);
        if let Some(name) = &check.result_variable {
            match self.values.iter_mut().find(|(key, _)| key == name) {
                Some((_, value)) => *value = text.clone(),
                None => self.values.push((name.clone(), text.clone())),
            }
        }
        if high { Err(text) } else { Ok(text) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_toml(src: &str) -> WorkflowResult {
        let opts = RunOptions {
            base_dir: std::env::temp_dir(),
            ..RunOptions::default()
        };
        run(&parse(src).unwrap(), &opts).unwrap()
    }

    fn act(rest: &str) -> String {
        format!("[[actions]]\nname='pc'\ntype='check-system'\n{rest}\n")
    }

    #[test]
    fn reports_every_value_and_marks_the_high_ones() {
        let (text, high) = report(&[("CPU", 97.24, 90.0), ("memory", 41.0, 85.5)]);
        assert_eq!(text, "CPU 97.2% (limit 90%), memory 41.0%");
        assert!(high);
        assert!(!report(&[("disk", 89.94, 90.0)]).1);
        assert!(report(&[("disk", 89.96, 90.0)]).1);
    }

    #[test]
    fn measures_this_computer() {
        // Every measure is a real percentage, also with no limit given.
        let r = run_toml(&act("seconds=1"));
        let m = &r.actions[0].message;
        for name in ["CPU ", "memory ", "disk "] {
            assert!(m.contains(name), "{m}");
        }
        for part in m.split(", ") {
            let n: f64 = part.split([' ', '%']).nth(1).unwrap().parse().unwrap();
            assert!((0.0..=100.0).contains(&n), "{m}");
        }
        assert!(memory_percent().unwrap() > 0.0);
        // Only what was asked for is measured.
        let r = run_toml(&act("max-memory=100"));
        let m = &r.actions[0].message;
        assert!(r.ok && m.starts_with("memory ") && !m.contains(','), "{m}");
        let r = run_toml(&act("max-disk=100\nfolder='no-such-folder-here'"));
        assert!(!r.ok && r.actions[0].message.contains("no-such-folder-here"));
    }

    #[test]
    fn a_failure_hop_gets_the_values() {
        for (limit, reached) in [("0.1", true), ("100", false)] {
            let r = run_toml(&format!(
                "[parameters]\nLIMIT='{limit}'\n{}[[actions]]\nname='tell'\ntype='log'\ntext='high: ${{STATUS}}'\n[[hops]]\nfrom='pc'\nto='tell'\nwhen='failure'\n",
                act("max-memory='${LIMIT}'\nresult-variable='STATUS'")
            ));
            assert!(r.ok);
            assert_eq!(r.actions.len() == 2, reached, "{limit}");
            if reached {
                let m = &r.actions[1].message;
                assert!(
                    m.starts_with("high: memory ") && m.contains("(limit 0.1%)"),
                    "{m}"
                );
            }
        }
        // A mistake in a parameter is reported when it runs.
        let r = run_toml(&format!(
            "[parameters]\nLIMIT='lots'\n{}",
            act("max-memory='${LIMIT}'")
        ));
        assert!(!r.ok && r.actions[0].message.contains("such as 90"));
    }

    #[test]
    fn reads_and_writes_its_settings() {
        let all = "max-cpu=90\nmax-memory='85%'\nmax-disk='${D}'\nfolder='data'\nseconds=30\nresult-variable='S'";
        for rest in ["", all] {
            let def = parse(&act(rest)).unwrap();
            assert_eq!(parse(&def.to_toml()).unwrap(), def);
        }
        for bad in [
            "max-cpu=0",
            "max-cpu=101",
            "max-memory='high'",
            "max-disk=-5",
            "max-disk='NaN'",
            "seconds=0",
            "seconds=1.5",
            "seconds=9999",
        ] {
            let e = parse(&act(bad)).unwrap_err();
            assert!(e.contains("such as"), "{bad}: {e}");
        }
        assert!(parse(&act("cpu=90")).unwrap_err().contains("max-cpu"));
    }
}
