//! Industry-neutral text matching with explicit work and cell-size bounds.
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
pub(crate) fn score(
    a: &[Option<String>],
    b: &[Option<String>],
    remaining: &mut usize,
) -> Result<Option<f64>, String> {
    if a.len() != b.len() {
        return Err("fuzzy key widths differ".into());
    }
    let mut score: f64 = 1.0;
    for (a, b) in a.iter().zip(b) {
        match (a, b) {
            (None, None) => {}
            (None, Some(_)) | (Some(_), None) => return Ok(None),
            (Some(a), Some(b)) => score = score.min(similarity(a, b, remaining)?),
        }
    }
    Ok(Some(score))
}
fn charge(remaining: &mut usize, cost: usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(cost)
        .ok_or("fuzzy comparison budget exceeded; use narrower block-by groups")?;
    Ok(())
}
fn similarity(a: &str, b: &str, remaining: &mut usize) -> Result<f64, String> {
    let a = a.chars().collect::<Vec<_>>();
    let b = b.chars().collect::<Vec<_>>();
    if a.len().max(b.len()) > MAX_CHARS {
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
    let mut previous = (0..=b.len()).collect::<Vec<_>>();
    let mut next = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        next[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            next[j + 1] = (next[j] + 1)
                .min(previous[j + 1] + 1)
                .min(previous[j] + usize::from(x != y));
        }
        std::mem::swap(&mut previous, &mut next);
    }
    Ok(1.0 - previous[b.len()] as f64 / a.len().max(b.len()) as f64)
}
