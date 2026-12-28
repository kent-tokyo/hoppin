//! Case-sensitive generic units. Exact definitions follow NIST SP 811 Appendix B.
//! Rational arithmetic rounds only once, at the declared output scale.
use super::*;
use crate::transform::Outcome;
use hoppin_core::data::DataType;
use num_bigint::{BigInt, Sign};
use serde::Serialize;
#[derive(Debug, Clone, Serialize)]
pub struct UnitInfo {
    pub symbol: &'static str,
    pub dimension: &'static str,
    pub numerator: &'static str,
    pub denominator: &'static str,
    pub shift: &'static str,
}
/// canonical = (value + shift) * numerator / denominator. Explicit US/Imperial labels avoid ambiguous gallons.
pub const CATALOG: &[UnitInfo] = &[
    UnitInfo {
        symbol: "nm",
        dimension: "length",
        numerator: "0.000000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "um",
        dimension: "length",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "µm",
        dimension: "length",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "mm",
        dimension: "length",
        numerator: "0.001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "cm",
        dimension: "length",
        numerator: "0.01",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "m",
        dimension: "length",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "km",
        dimension: "length",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "in",
        dimension: "length",
        numerator: "0.0254",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ft",
        dimension: "length",
        numerator: "0.3048",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "yd",
        dimension: "length",
        numerator: "0.9144",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "mi",
        dimension: "length",
        numerator: "1609.344",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "nmi",
        dimension: "length",
        numerator: "1852",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ug",
        dimension: "mass",
        numerator: "0.000000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "µg",
        dimension: "mass",
        numerator: "0.000000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "mg",
        dimension: "mass",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "g",
        dimension: "mass",
        numerator: "0.001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kg",
        dimension: "mass",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "t",
        dimension: "mass",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "oz",
        dimension: "mass",
        numerator: "0.028349523125",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "lb",
        dimension: "mass",
        numerator: "0.45359237",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ns",
        dimension: "time",
        numerator: "0.000000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "us",
        dimension: "time",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ms",
        dimension: "time",
        numerator: "0.001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "s",
        dimension: "time",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "min",
        dimension: "time",
        numerator: "60",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "h",
        dimension: "time",
        numerator: "3600",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "d",
        dimension: "time",
        numerator: "86400",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "week",
        dimension: "time",
        numerator: "604800",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "mm2",
        dimension: "area",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "cm2",
        dimension: "area",
        numerator: "0.0001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "m2",
        dimension: "area",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "km2",
        dimension: "area",
        numerator: "1000000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ha",
        dimension: "area",
        numerator: "10000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "in2",
        dimension: "area",
        numerator: "0.00064516",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ft2",
        dimension: "area",
        numerator: "0.09290304",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "acre",
        dimension: "area",
        numerator: "4046.8564224",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "uL",
        dimension: "volume",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "µL",
        dimension: "volume",
        numerator: "0.000001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "mL",
        dimension: "volume",
        numerator: "0.001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "L",
        dimension: "volume",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "m3",
        dimension: "volume",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "cm3",
        dimension: "volume",
        numerator: "0.001",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "in3",
        dimension: "volume",
        numerator: "0.016387064",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "ft3",
        dimension: "volume",
        numerator: "28.316846592",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "US-gal",
        dimension: "volume",
        numerator: "3.785411784",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "US-fl-oz",
        dimension: "volume",
        numerator: "0.0295735295625",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "Imp-gal",
        dimension: "volume",
        numerator: "4.54609",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "K",
        dimension: "temperature",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "C",
        dimension: "temperature",
        numerator: "1",
        denominator: "1",
        shift: "273.15",
    },
    UnitInfo {
        symbol: "°C",
        dimension: "temperature",
        numerator: "1",
        denominator: "1",
        shift: "273.15",
    },
    UnitInfo {
        symbol: "F",
        dimension: "temperature",
        numerator: "5",
        denominator: "9",
        shift: "459.67",
    },
    UnitInfo {
        symbol: "°F",
        dimension: "temperature",
        numerator: "5",
        denominator: "9",
        shift: "459.67",
    },
    UnitInfo {
        symbol: "Pa",
        dimension: "pressure",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kPa",
        dimension: "pressure",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "MPa",
        dimension: "pressure",
        numerator: "1000000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "bar",
        dimension: "pressure",
        numerator: "100000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "atm",
        dimension: "pressure",
        numerator: "101325",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "psi",
        dimension: "pressure",
        numerator: "4.4482216152605",
        denominator: "0.00064516",
        shift: "0",
    },
    UnitInfo {
        symbol: "J",
        dimension: "energy",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kJ",
        dimension: "energy",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "MJ",
        dimension: "energy",
        numerator: "1000000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "Wh",
        dimension: "energy",
        numerator: "3600",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kWh",
        dimension: "energy",
        numerator: "3600000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "W",
        dimension: "power",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kW",
        dimension: "power",
        numerator: "1000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "MW",
        dimension: "power",
        numerator: "1000000",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "m/s",
        dimension: "speed",
        numerator: "1",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "km/h",
        dimension: "speed",
        numerator: "5",
        denominator: "18",
        shift: "0",
    },
    UnitInfo {
        symbol: "mph",
        dimension: "speed",
        numerator: "0.44704",
        denominator: "1",
        shift: "0",
    },
    UnitInfo {
        symbol: "kn",
        dimension: "speed",
        numerator: "1852",
        denominator: "3600",
        shift: "0",
    },
];
#[derive(Clone)]
struct Exact {
    n: BigInt,
    d: BigInt,
}
impl Exact {
    fn parse(s: &str) -> Result<Self, DataError> {
        let s = s.trim();
        if s.len() > 128 {
            return Err(err("unit conversion decimal exceeds its text limit"));
        }
        let (negative, s) = if let Some(s) = s.strip_prefix('-') {
            (true, s)
        } else {
            (false, s.strip_prefix('+').unwrap_or(s))
        };
        let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
        if whole.is_empty()
            || !whole
                .bytes()
                .chain(frac.bytes())
                .all(|c| c.is_ascii_digit())
            || frac.len() > 28
            || whole.trim_start_matches('0').len() + frac.len() > 38
        {
            return Err(err(
                "unit conversion needs plain decimal text within 38 digits and 28 places; cast or normalize first",
            ));
        }
        let mut n = BigInt::parse_bytes(format!("{whole}{frac}").as_bytes(), 10)
            .ok_or_else(|| err("invalid unit conversion decimal"))?;
        if negative {
            n = -n;
        }
        Ok(Self {
            n,
            d: BigInt::from(10).pow(frac.len() as u32),
        })
    }
    fn add(&self, b: &Self) -> Self {
        Self {
            n: &self.n * &b.d + &b.n * &self.d,
            d: &self.d * &b.d,
        }
    }
    fn mul(&self, b: &Self) -> Self {
        Self {
            n: &self.n * &b.n,
            d: &self.d * &b.d,
        }
    }
    fn div(&self, b: &Self) -> Self {
        debug_assert!(b.n != BigInt::from(0));
        let n = &self.n * &b.d;
        let d = &self.d * &b.n;
        if d.sign() == Sign::Minus {
            Self { n: -n, d: -d }
        } else {
            Self { n, d }
        }
    }
    fn neg(&self) -> Self {
        Self {
            n: -&self.n,
            d: self.d.clone(),
        }
    }
    fn text(&self, scale: u8, rounding: UnitRounding) -> Result<String, DataError> {
        let negative = self.n.sign() == Sign::Minus;
        let numerator =
            if negative { -&self.n } else { self.n.clone() } * BigInt::from(10).pow(scale as u32);
        let mut q = &numerator / &self.d;
        let remainder = &numerator % &self.d;
        if remainder != BigInt::from(0) {
            if rounding == UnitRounding::Error {
                return Err(err(
                    "unit conversion requires rounding at the declared scale",
                ));
            }
            let twice = remainder * 2;
            if twice > self.d || (twice == self.d && &q % 2 != BigInt::from(0)) {
                q += 1;
            }
        }
        let mut digits = q.to_str_radix(10);
        if digits.len().saturating_sub(scale as usize) > 38 - scale as usize {
            return Err(err("unit conversion result exceeds decimal(38,scale)"));
        }
        if scale > 0 {
            if digits.len() <= scale as usize {
                digits = format!(
                    "{}{}",
                    "0".repeat(scale as usize + 1 - digits.len()),
                    digits
                );
            }
            digits.insert(digits.len() - scale as usize, '.');
            while digits.ends_with('0') {
                digits.pop();
            }
            if digits.ends_with('.') {
                digits.pop();
            }
        }
        if negative && q != BigInt::from(0) {
            digits.insert(0, '-');
        }
        Ok(digits)
    }
}
pub(super) struct Units {
    config: UnitOptions,
    index: usize,
    factor: Exact,
    offset: Exact,
}
impl Units {
    pub(super) fn new(config: UnitOptions) -> Self {
        Self {
            config,
            index: 0,
            factor: Exact::parse("1").unwrap(),
            offset: Exact::parse("0").unwrap(),
        }
    }
}
impl Transform for Units {
    fn output_schema(&mut self, s: &Schema) -> Result<Schema, DataError> {
        self.index = column(s, &self.config.column)?;
        if let Some(factor) = &self.config.factor {
            self.factor = Exact::parse(factor)?;
            self.offset = Exact::parse(self.config.offset.as_deref().unwrap_or("0"))?;
        } else {
            if self.config.offset.is_some() {
                return Err(err("custom offset requires factor"));
            }
            let a = CATALOG
                .iter()
                .find(|u| u.symbol == self.config.from)
                .ok_or_else(|| err("unknown source unit; supply factor for a custom conversion"))?;
            let b = CATALOG
                .iter()
                .find(|u| u.symbol == self.config.to)
                .ok_or_else(|| {
                    err("unknown destination unit; supply factor for a custom conversion")
                })?;
            if a.dimension != b.dimension {
                return Err(err("unit dimensions differ"));
            }
            self.factor = Exact::parse(a.numerator)?
                .div(&Exact::parse(a.denominator)?)
                .div(&Exact::parse(b.numerator)?.div(&Exact::parse(b.denominator)?));
            self.offset = Exact::parse(a.shift)?
                .mul(&self.factor)
                .add(&Exact::parse(b.shift)?.neg());
        }
        let mut out = s.clone();
        add(
            &mut out,
            &self.config.into,
            DataType::Decimal {
                precision: 38,
                scale: self.config.scale,
            },
        )?;
        Ok(out)
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let value = row
            .values
            .get(self.index)
            .ok_or_else(|| err("unit conversion row is missing its input column"))?;
        let converted = if value.is_null() {
            Value::Null
        } else {
            Value::Decimal(
                Exact::parse(&value.to_string())?
                    .mul(&self.factor)
                    .add(&self.offset)
                    .text(self.config.scale, self.config.rounding)?,
            )
        };
        row.values.push(converted);
        Ok(Outcome::Keep(row))
    }
}
