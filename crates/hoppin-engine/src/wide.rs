//! Exact decimals of up to 38 digits, the most a `NUMBER` of Snowflake (and
//! a `DECIMAL` of most databases) holds. [`rust_decimal`] keeps 28; what
//! fits there is calculated there, and only the rest here.

use std::cmp::Ordering;

use num_bigint::{BigInt, Sign};
use rust_decimal::RoundingStrategy;

/// The most digits kept, and the most places after the point.
pub(crate) const DIGITS: u32 = 38;

/// `mantissa / 10^scale`, at most [`DIGITS`] digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wide {
    mantissa: i128,
    scale: u32,
}

/// Why a calculation gave no number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    /// More than [`DIGITS`] digits.
    TooLong,
    /// Smaller than [`DIGITS`] places can tell from 0.
    TooSmall,
}

fn ten(n: u32) -> BigInt {
    BigInt::from(10u32).pow(n)
}

/// The number, dropping only zeros after the point to make it fit.
fn fit(mut m: BigInt, mut scale: u32) -> Result<Wide, Error> {
    let limit = ten(DIGITS);
    while m.magnitude() >= limit.magnitude() || scale > DIGITS {
        if scale == 0 || &m % 10u32 != BigInt::ZERO {
            return Err(Error::TooLong);
        }
        m /= 10u32;
        scale -= 1;
    }
    Ok(Wide {
        mantissa: i128::try_from(m).map_err(|_| Error::TooLong)?,
        scale,
    })
}

/// Whether a number cut toward zero moves one unit away from it: `half` is
/// how what was cut compares with half a unit (something was cut), `odd`
/// whether the last digit kept is.
fn rounds_away(strategy: RoundingStrategy, half: Ordering, odd: bool, negative: bool) -> bool {
    match strategy {
        RoundingStrategy::ToZero => false,
        RoundingStrategy::AwayFromZero => true,
        RoundingStrategy::ToNegativeInfinity => negative,
        RoundingStrategy::ToPositiveInfinity => !negative,
        RoundingStrategy::MidpointAwayFromZero => half.is_ge(),
        RoundingStrategy::MidpointTowardZero => half.is_gt(),
        _ => half.is_gt() || (half.is_eq() && odd),
    }
}

/// The magnitude `m`, below 10^38, without its last `drop` digits, rounded.
fn cut(m: u128, drop: u32, strategy: RoundingStrategy, negative: bool) -> u128 {
    // Past 38 digits all of `m` is cut, and is less than half a unit.
    let (mut q, rest, half) = match 10u128.checked_pow(drop) {
        Some(unit) => (m / unit, m % unit, (m % unit).cmp(&(unit - m % unit))),
        None => (0, m, Ordering::Less),
    };
    if rest != 0 && rounds_away(strategy, half, q % 2 != 0, negative) {
        q += 1;
    }
    q
}

/// `n / d` rounded half away from zero.
fn rounded(n: &BigInt, d: &BigInt) -> BigInt {
    let (mut q, r) = (n / d, n % d);
    if r.magnitude() * 2u32 >= *d.magnitude() {
        if (n.sign() == Sign::Minus) == (d.sign() == Sign::Minus) {
            q += 1;
        } else {
            q -= 1;
        }
    }
    q
}

impl Wide {
    /// `mantissa / 10^scale`, if it has few enough digits.
    pub(crate) fn new(mantissa: i128, scale: u32) -> Option<Wide> {
        (mantissa.unsigned_abs() < 10u128.pow(DIGITS) && scale <= DIGITS)
            .then_some(Wide { mantissa, scale })
    }

    /// The mantissa and the places after the point.
    pub(crate) fn parts(self) -> (i128, u32) {
        (self.mantissa, self.scale)
    }

    pub(crate) fn from_int(i: i64) -> Wide {
        Wide {
            mantissa: i.into(),
            scale: 0,
        }
    }

    /// A plain number (`-12.50`), never rounded.
    pub(crate) fn parse(s: &str) -> Option<Wide> {
        let (negative, s) = match s.strip_prefix('-') {
            Some(s) => (true, s),
            None => (false, s.strip_prefix('+').unwrap_or(s)),
        };
        let (whole, mut fraction) = s.split_once('.').unwrap_or((s, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let whole = whole.trim_start_matches('0');
        // Zeros at the end are not digits that would be lost.
        while fraction.ends_with('0')
            && (fraction.len() > DIGITS as usize || whole.len() + fraction.len() > DIGITS as usize)
        {
            fraction = &fraction[..fraction.len() - 1];
        }
        if fraction.len() > DIGITS as usize {
            return None;
        }
        let digits = format!("{whole}{fraction}");
        let digits = digits.trim_start_matches('0');
        if digits.len() > DIGITS as usize {
            return None;
        }
        let m: i128 = if digits.is_empty() {
            0
        } else {
            digits.parse().ok()?
        };
        Some(Wide {
            mantissa: if negative { -m } else { m },
            scale: fraction.len() as u32,
        })
    }

    pub(crate) fn is_zero(self) -> bool {
        self.mantissa == 0
    }

    pub(crate) fn neg(self) -> Wide {
        Wide {
            mantissa: -self.mantissa,
            ..self
        }
    }

    /// The mantissas at the larger of the two scales.
    fn aligned(self, other: Wide) -> (BigInt, BigInt, u32) {
        let scale = self.scale.max(other.scale);
        let at = |w: Wide| BigInt::from(w.mantissa) * ten(scale - w.scale);
        (at(self), at(other), scale)
    }

    /// The sum where 128 bits hold it as it is, which is almost always.
    fn add_narrow(self, other: Wide) -> Option<Wide> {
        let scale = self.scale.max(other.scale);
        let at = |w: Wide| w.mantissa.checked_mul(10i128.checked_pow(scale - w.scale)?);
        Wide::new(at(self)?.checked_add(at(other)?)?, scale)
    }

    pub(crate) fn add(self, other: Wide) -> Result<Wide, Error> {
        if let Some(sum) = self.add_narrow(other) {
            return Ok(sum);
        }
        let (a, b, scale) = self.aligned(other);
        fit(a + b, scale)
    }

    pub(crate) fn mul(self, other: Wide) -> Result<Wide, Error> {
        fit(
            BigInt::from(self.mantissa) * BigInt::from(other.mantissa),
            self.scale + other.scale,
        )
    }

    /// The remainder, with the sign of `self`. `other` is not 0.
    pub(crate) fn rem(self, other: Wide) -> Result<Wide, Error> {
        let (a, b, scale) = self.aligned(other);
        fit(a % b, scale)
    }

    /// `self / other` (`other` not 0) rounded to `places` places, or to more
    /// when it is small, so that it keeps its leading digits; to fewer when
    /// it is so large that they do not fit. Without zeros at the end.
    pub(crate) fn div(self, other: Wide, places: u32) -> Result<Wide, Error> {
        let at = |places: u32| {
            let n = BigInt::from(self.mantissa) * ten(other.scale + places);
            let d = BigInt::from(other.mantissa) * ten(self.scale);
            rounded(&n, &d)
        };
        let mut scale = places;
        let mut q = at(scale);
        // Below 0.1: as many leading digits as a larger result would keep.
        while !self.is_zero() && scale < DIGITS && q.magnitude() < ten(places - 1).magnitude() {
            scale += 1;
            q = at(scale);
        }
        if q == BigInt::ZERO && !self.is_zero() {
            return Err(Error::TooSmall);
        }
        while q.magnitude() >= ten(DIGITS).magnitude() && scale > 0 {
            scale -= 1;
            q = at(scale);
        }
        while scale > 0 && &q % 10u32 == BigInt::ZERO {
            q /= 10u32;
            scale -= 1;
        }
        fit(q, scale)
    }

    pub(crate) fn is_negative(self) -> bool {
        self.mantissa < 0
    }

    /// Rounded to `places` places after the point (before it, when negative),
    /// keeping fewer places when it has fewer.
    pub(crate) fn round(self, places: i64, strategy: RoundingStrategy) -> Result<Wide, Error> {
        let keep = u32::try_from(places.clamp(0, i64::from(DIGITS))).unwrap_or(0);
        let drop = i64::from(self.scale).saturating_sub(places);
        if drop <= 0 {
            return Ok(self);
        }
        // Past all the digits, one more place changes nothing.
        let drop = u32::try_from(drop.min(i64::from(2 * DIGITS + 1))).unwrap_or(0);
        let q = cut(
            self.mantissa.unsigned_abs(),
            drop,
            strategy,
            self.is_negative(),
        );
        let mut q = i128::try_from(q).map_err(|_| Error::TooLong)?;
        if self.is_negative() {
            q = -q;
        }
        if places < 0 && q != 0 {
            let zeros = u32::try_from(places.unsigned_abs()).unwrap_or(u32::MAX);
            q = 10i128
                .checked_pow(zeros)
                .and_then(|unit| q.checked_mul(unit))
                .ok_or(Error::TooLong)?;
        }
        Wide::new(q, keep).ok_or(Error::TooLong)
    }

    pub(crate) fn to_f64(self) -> f64 {
        self.to_string().parse().unwrap_or(f64::NAN)
    }
}

impl std::fmt::Display for Wide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let scale = self.scale as usize;
        let sign = if self.mantissa < 0 { "-" } else { "" };
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let digits = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = digits.split_at(digits.len() - scale);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

#[cfg(test)]
#[path = "../tests/unit/wide_tests.rs"]
mod tests;

#[cfg(kani)]
#[path = "../tests/kani/wide.rs"]
mod proofs;
