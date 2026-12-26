//! What a fresh import of a Hop file would change in the definition that
//! was converted from it earlier (`hop import --diff`).

use std::path::Path;

/// The definition as text, without what does not affect a run: the
/// comments, where steps are drawn, notes and tags.
fn canonical(text: &str) -> Result<String, String> {
    use hoppin_engine::{definition, workflow};
    if workflow::is_workflow(text) {
        let mut d = workflow::parse(text)?;
        d.description = None;
        d.tags.clear();
        d.accept_findings.clear();
        d.layout.clear();
        d.canvas_notes.clear();
        d.setting_notes.clear();
        d.source_comments.clear();
        return Ok(d.to_toml());
    }
    match definition::parse(text) {
        Ok(mut d) => {
            d.description = None;
            d.tags.clear();
            d.accept_findings.clear();
            d.layout.clear();
            d.canvas_notes.clear();
            d.setting_notes.clear();
            d.source_comments.clear();
            for s in &mut d.steps {
                s.note = None;
            }
            Ok(d.to_toml())
        }
        // Unit tests and other TOML: compare what it says, not how.
        Err(e) => match toml::from_str::<toml::Table>(text) {
            Ok(t) if !t.contains_key("steps") => toml::to_string(&t).map_err(|e| e.to_string()),
            _ => Err(e),
        },
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Changes {
    /// `-` / `+` lines with a little context, empty when nothing changed.
    pub diff: String,
    /// New lines that only add brackets to an old line. Versions up to
    /// 0.8.16 dropped them from JavaScript arithmetic.
    pub lost_brackets: Vec<String>,
}

pub(crate) fn changes(existing: &str, fresh: &str) -> Result<Changes, String> {
    let old = canonical(existing)?;
    let new = canonical(fresh)?;
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let ops = line_diff(&old, &new);
    let bare = |l: &str| l.replace(['(', ')', ' '], "");
    let brackets = |l: &str| l.matches('(').count();
    let removed: Vec<&str> = ops
        .iter()
        .filter(|o| o.0 == '-')
        .map(|o| o.1.trim())
        .collect();
    let lost_brackets = ops
        .iter()
        .filter(|o| o.0 == '+')
        .map(|o| o.1.trim())
        .filter(|n| {
            removed
                .iter()
                .any(|o| bare(o) == bare(n) && brackets(n) > brackets(o))
        })
        .map(str::to_string)
        .collect();
    let mut diff = String::new();
    let mut skipped = false;
    for (i, (op, line)) in ops.iter().enumerate() {
        let near = ops[i.saturating_sub(2)..ops.len().min(i + 3)]
            .iter()
            .any(|o| o.0 != ' ');
        if near {
            if skipped && !diff.is_empty() {
                diff.push_str("...\n");
            }
            skipped = false;
            diff.push_str(&format!("{op} {line}\n"));
        } else {
            skipped = true;
        }
    }
    Ok(Changes {
        diff,
        lost_brackets,
    })
}

/// The lines of both with ' ', '-' or '+', from their longest common run.
fn line_diff<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(char, &'a str)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut out: Vec<(char, &str)> = old[..start].iter().map(|l| (' ', *l)).collect();
    // A table of common lengths; very large differences are shown whole.
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        out.extend(a.iter().map(|l| ('-', *l)));
        out.extend(b.iter().map(|l| ('+', *l)));
    } else {
        let w = b.len() + 1;
        let mut common = vec![0u32; (a.len() + 1) * w];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                common[i * w + j] = if a[i] == b[j] {
                    common[(i + 1) * w + j + 1] + 1
                } else {
                    common[(i + 1) * w + j].max(common[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                out.push((' ', a[i]));
                i += 1;
                j += 1;
            } else if i < a.len()
                && (j == b.len() || common[(i + 1) * w + j] >= common[i * w + j + 1])
            {
                out.push(('-', a[i]));
                i += 1;
            } else {
                out.push(('+', b[j]));
                j += 1;
            }
        }
    }
    out.extend(old[old.len() - end..].iter().map(|l| (' ', *l)));
    out
}

/// Definitions written by an import (`# Imported from x.hpl` or a
/// `.hoppin.toml` name) whose Hop file is no longer beside them.
pub(crate) fn without_source(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if let Some(stem) = e
                .file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".hoppin.toml"))
                && !["hpl", "hwf"]
                    .iter()
                    .any(|x| path.with_file_name(format!("{stem}.{x}")).exists())
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Warns before a run when the definition lost the brackets of its Hop
/// file's JavaScript (converted by 0.8.16 or earlier).
pub(crate) fn warn_lost_brackets(file: &Path) {
    let Some(stem) = file
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".hoppin.toml"))
    else {
        return;
    };
    let source = file.with_file_name(format!("{stem}.hpl"));
    if !std::fs::read_to_string(&source).is_ok_and(|s| s.contains("<type>ScriptValueMod</type>")) {
        return;
    }
    let (Ok(existing), Ok(fresh)) = (
        std::fs::read_to_string(file),
        hoppin_hop::import::import_with_year_guards(&source, &[], false, &[]),
    ) else {
        return;
    };
    let Ok(found) = changes(&existing, &fresh.definition.to_toml()) else {
        return;
    };
    if !found.lost_brackets.is_empty() {
        eprintln!(
            "warning: {} was converted by an older Hoppin that dropped brackets in JavaScript \
             arithmetic, so results can be wrong. Check it with `hoppin hop import --diff {}`.",
            file.display(),
            source.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "# Imported from a.hpl. Not carried over:\n#   x\nname = \"a\"\n\n\
        [[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\n\
        [[steps]]\nname = \"js\"\ntype = \"calc\"\ncolumns = { x = \"a + 1 * 2\" }\n";

    #[test]
    fn brackets_that_were_lost_are_named_and_layout_is_ignored() {
        let same = format!("{OLD}\n[layout]\nin = [1, 2]\n");
        let c = changes(OLD, &same).unwrap();
        assert_eq!(c.diff, "");
        let new = OLD.replace("a + 1 * 2", "(a + 1) * 2");
        let c = changes(OLD, &new).unwrap();
        assert_eq!(c.lost_brackets.len(), 1, "{}", c.diff);
        assert!(c.diff.contains("a + 1 * 2"), "{}", c.diff);
        let other = OLD.replace("a + 1 * 2", "a + 3");
        assert!(changes(OLD, &other).unwrap().lost_brackets.is_empty());
    }
}
