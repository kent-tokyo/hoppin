//! Industry-neutral text matching with explicit work and cell-size bounds.
use crate::edit_distance::Pattern;

pub(crate) const MAX_CHARS: usize = 512;
pub(crate) const MAX_KEYS: usize = 10000;
pub(crate) const WORK: usize = 4_000_000;
pub(crate) fn normalize(value: &str, enabled: bool) -> String {
    if enabled {
        hoppin_encoding::normalize::normalize_width(value.trim()).to_lowercase()
    } else {
        value.into()
    }
}
pub(crate) fn terms(
    values: impl Iterator<Item = Option<String>>,
    normalize_text: bool,
) -> Result<Vec<Option<String>>, String> {
    values
        .map(|v| {
            v.map(|v| {
                if v.chars().take(4097).count() > 4096 {
                    return Err(
                        "fuzzy input keys exceed 4096 characters before normalization".into(),
                    );
                }
                let text = normalize(&v, normalize_text);
                if text.chars().count() > MAX_CHARS {
                    Err("fuzzy keys exceed 512 characters after normalization".into())
                } else {
                    Ok(text)
                }
            })
            .transpose()
        })
        .collect()
}
/// One row's keys, prepared once to be scored against many others.
pub(crate) struct Query {
    keys: Vec<Option<Pattern<char>>>,
    threshold: f64,
}
impl Query {
    pub(crate) fn new(terms: &[Option<String>], threshold: f64) -> Self {
        let keys = terms
            .iter()
            .map(|t| {
                t.as_ref()
                    .map(|t| Pattern::new(&t.chars().collect::<Vec<_>>()))
            })
            .collect();
        Query { keys, threshold }
    }

    /// The lowest similarity of the keys. A score below the threshold may
    /// come back as any number below it.
    pub(crate) fn score(
        &self,
        other: &[Option<String>],
        remaining: &mut usize,
    ) -> Result<Option<f64>, String> {
        if self.keys.len() != other.len() {
            return Err("fuzzy key widths differ".into());
        }
        let mut score: f64 = 1.0;
        let mut chars = Vec::new();
        for (a, b) in self.keys.iter().zip(other) {
            match (a, b) {
                (None, None) => {}
                (None, Some(_)) | (Some(_), None) => return Ok(None),
                (Some(a), Some(b)) => {
                    chars.clear();
                    chars.extend(b.chars());
                    score = score.min(similarity(a, &chars, self.threshold, remaining)?);
                }
            }
        }
        Ok(Some(score))
    }
}
fn charge(remaining: &mut usize, cost: usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(cost)
        .ok_or("fuzzy comparison budget exceeded; use narrower block-by groups")?;
    Ok(())
}
fn similarity(
    pattern: &Pattern<char>,
    b: &[char],
    threshold: f64,
    remaining: &mut usize,
) -> Result<f64, String> {
    let a = pattern.text();
    let longer = a.len().max(b.len());
    if longer > MAX_CHARS {
        return Err("fuzzy keys exceed 512 characters".into());
    }
    if a == b {
        charge(remaining, a.len() + 1)?;
        return Ok(1.0);
    }
    charge(remaining, (a.len() + 1).saturating_mul(b.len() + 1))?;
    if a.is_empty() || b.is_empty() {
        return Ok(0.0);
    }
    // No more edits than this reach the threshold; one spare for rounding.
    let max = ((1.0 - threshold) * longer as f64) as usize + 1;
    let distance = pattern.distance_within(b, max);
    Ok(1.0 - distance as f64 / longer as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_that_reach_the_threshold_are_exact() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        const CHARS: [char; 4] = ['a', 'b', '株', '式'];
        for round in 0..4000 {
            let size = [8, 20, 100, 512][round % 4];
            let a: String = (0..next(size)).map(|_| CHARS[next(4)]).collect();
            let mut b: Vec<char> = a.chars().collect();
            for _ in 0..next(6) {
                if next(2) == 0 && !b.is_empty() {
                    b.remove(next(b.len()));
                } else if b.len() < MAX_CHARS {
                    b.insert(next(b.len() + 1), CHARS[next(4)]);
                }
            }
            let a = vec![Some(a)];
            let b = vec![Some(b.into_iter().collect::<String>())];
            let score = |threshold| {
                let mut remaining = WORK;
                let score = Query::new(&a, threshold).score(&b, &mut remaining);
                (score.unwrap().unwrap(), remaining)
            };
            // A threshold of 0 leaves nothing out.
            let (exact, charged) = score(0.0);
            for threshold in [0.5, 0.8, 0.9, 0.99, 1.0, exact] {
                let (found, remaining) = score(threshold);
                assert_eq!(remaining, charged);
                if exact >= threshold {
                    assert_eq!(found, exact, "{a:?} {b:?} {threshold}");
                } else {
                    assert!(found < threshold, "{a:?} {b:?} {threshold}");
                }
            }
        }
    }
}
