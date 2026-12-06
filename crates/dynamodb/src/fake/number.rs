//! DynamoDB's numbers: decimals of up to 38 significant digits, compared and added exactly.

use std::cmp::Ordering;

/// The most significant digits a DynamoDB number has.
const DIGITS: usize = 38;

/// A number as `mantissa × 10^-scale`, with no trailing zeros in the mantissa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Num {
    mantissa: i128,
    scale: i32,
}

impl Num {
    /// Read a number as DynamoDB writes it: `12`, `-0.5`, `1.25E+3`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (negative, rest) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (number, exponent) = match rest.find(['e', 'E']) {
            Some(at) => (&rest[..at], rest[at + 1..].parse::<i32>().ok()?),
            None => (rest, 0),
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if (whole.is_empty() && fraction.is_empty())
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }

        let digits: String = whole.chars().chain(fraction.chars()).collect();
        let digits = digits.trim_start_matches('0');
        let mut scale = i32::try_from(fraction.len()).ok()? - exponent;
        if digits.is_empty() {
            return Some(Self {
                mantissa: 0,
                scale: 0,
            });
        }
        let trimmed = digits.trim_end_matches('0');
        scale -= i32::try_from(digits.len() - trimmed.len()).ok()?;
        if trimmed.len() > DIGITS {
            return None;
        }
        let mantissa: i128 = trimmed.parse().ok()?;

        Some(Self {
            mantissa: if negative { -mantissa } else { mantissa },
            scale,
        })
    }

    fn digits(self) -> i32 {
        let mut count = 0;
        let mut rest = self.mantissa.unsigned_abs();
        while rest > 0 {
            rest /= 10;
            count += 1;
        }
        count
    }

    /// The power of ten of the first digit, for comparing sizes without overflowing.
    fn magnitude(self) -> i32 {
        self.digits() - self.scale
    }

    pub(crate) fn add(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let left = self
            .mantissa
            .checked_mul(10_i128.checked_pow(u32::try_from(scale - self.scale).ok()?)?)?;
        let right = other
            .mantissa
            .checked_mul(10_i128.checked_pow(u32::try_from(scale - other.scale).ok()?)?)?;
        let sum = left.checked_add(right)?;

        Self::parse(
            &Self {
                mantissa: sum,
                scale,
            }
            .to_string(),
        )
    }

    pub(crate) fn negate(self) -> Self {
        Self {
            mantissa: -self.mantissa,
            scale: self.scale,
        }
    }
}

impl PartialOrd for Num {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Num {
    fn cmp(&self, other: &Self) -> Ordering {
        let sign = |num: &Num| num.mantissa.signum();
        match sign(self).cmp(&sign(other)) {
            Ordering::Equal => {}
            unequal => return unequal,
        }
        if self.mantissa == 0 {
            return Ordering::Equal;
        }

        // Same sign: compare how large they are, then their digits at the same scale.
        let by_size = match self.magnitude().cmp(&other.magnitude()) {
            Ordering::Equal => {
                let scale = self.scale.max(other.scale);
                let align = |num: &Num| {
                    u32::try_from(scale - num.scale)
                        .ok()
                        .and_then(|power| 10_i128.checked_pow(power))
                        .and_then(|factor| {
                            num.mantissa
                                .unsigned_abs()
                                .checked_mul(factor.unsigned_abs())
                        })
                        .unwrap_or(u128::MAX)
                };
                align(self).cmp(&align(other))
            }
            unequal => unequal,
        };
        if self.mantissa < 0 {
            by_size.reverse()
        } else {
            by_size
        }
    }
}

impl std::fmt::Display for Num {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let sign = if self.mantissa < 0 { "-" } else { "" };

        if self.scale <= 0 {
            let zeros = if self.mantissa == 0 {
                0
            } else {
                self.scale.unsigned_abs() as usize
            };
            write!(formatter, "{sign}{digits}{}", "0".repeat(zeros))
        } else {
            let scale = self.scale as usize;
            if digits.len() > scale {
                let (whole, fraction) = digits.split_at(digits.len() - scale);
                write!(formatter, "{sign}{whole}.{fraction}")
            } else {
                write!(
                    formatter,
                    "{sign}0.{}{digits}",
                    "0".repeat(scale - digits.len())
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(text: &str) -> Num {
        Num::parse(text).unwrap()
    }

    #[test]
    fn numbers_are_read_and_written_in_their_shortest_form() {
        for (text, written) in [
            ("12", "12"),
            ("012.50", "12.5"),
            ("-0.0120", "-0.012"),
            ("1.25E+3", "1250"),
            ("1e-3", "0.001"),
            ("0", "0"),
            ("-0", "0"),
            ("100", "100"),
            (".5", "0.5"),
        ] {
            assert_eq!(num(text).to_string(), written, "{text}");
        }
        for invalid in ["", "abc", "1.2.3", "NaN", "--1", "1e", "."] {
            assert!(Num::parse(invalid).is_none(), "{invalid}");
        }
        assert!(Num::parse(&"9".repeat(39)).is_none());
        assert!(Num::parse(&"9".repeat(38)).is_some());
    }

    #[test]
    fn numbers_compare_by_value() {
        assert!(num("10") > num("9"));
        assert!(num("1.5") < num("1.50001"));
        assert!(num("-2") < num("-1"));
        assert!(num("-0.5") < num("0"));
        assert!(num("1e30") > num("999999999999"));
        assert_eq!(num("1.0").cmp(&num("1")), Ordering::Equal);
        assert!(num("0.001") < num("0.01"));
    }

    #[test]
    fn numbers_add_exactly() {
        assert_eq!(num("0.1").add(num("0.2")).unwrap().to_string(), "0.3");
        assert_eq!(num("10").add(num("-3")).unwrap().to_string(), "7");
        assert_eq!(num("5").add(num("5").negate()).unwrap().to_string(), "0");
        assert_eq!(num("1.5").add(num("100")).unwrap().to_string(), "101.5");
    }
}
