//! Décimal exact borné par sa précision et son échelle (docs/moteur-rust.md § R2.1).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. La valeur est un entier non mis à l'échelle
//! (`i128`, 38 chiffres au plus) : aucun calcul ne passe par un flottant. La précision
//! et l'échelle font partie du type ; une valeur qui n'y tient pas sans perte est un
//! dépassement, jamais un arrondi.

use crate::error::ConversionErrorKind;
use crate::value::ValueType;
use std::fmt;

/// Décimal exact : `unscaled / 10^scale`, au plus `precision` chiffres significatifs.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    unscaled: i128,
    precision: u8,
    scale: u8,
}

impl Decimal {
    /// Précision la plus grande prise en charge (celle d'un `i128`).
    pub const MAX_PRECISION: u8 = 38;

    /// Précision et échelle prises en charge : 1 ≤ precision ≤ 38, scale ≤ precision.
    pub fn is_valid_type(precision: u8, scale: u8) -> bool {
        (1..=Self::MAX_PRECISION).contains(&precision) && scale <= precision
    }

    /// Décimal `unscaled / 10^scale` du type `Decimal(precision, scale)`.
    pub fn new(unscaled: i128, precision: u8, scale: u8) -> Result<Self, ConversionErrorKind> {
        if !Self::is_valid_type(precision, scale) {
            return Err(ConversionErrorKind::Unsupported);
        }
        if unscaled.unsigned_abs() >= 10_u128.pow(u32::from(precision)) {
            return Err(ConversionErrorKind::Overflow);
        }
        Ok(Self {
            unscaled,
            precision,
            scale,
        })
    }

    /// Lit un texte décimal strict `-?[0-9]+(\.[0-9]+)?` dans `Decimal(precision, scale)`.
    /// Des zéros au-delà de l'échelle sont exacts ; tout autre chiffre en trop est un
    /// dépassement.
    pub fn parse(text: &str, precision: u8, scale: u8) -> Result<Self, ConversionErrorKind> {
        if !Self::is_valid_type(precision, scale) {
            return Err(ConversionErrorKind::Unsupported);
        }
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (integer, fraction) = match unsigned.split_once('.') {
            Some((integer, fraction)) => (integer, fraction),
            None => (unsigned, ""),
        };
        let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !digits(integer) || (unsigned.contains('.') && !digits(fraction)) {
            return Err(ConversionErrorKind::Malformed);
        }
        let integer = integer.trim_start_matches('0');
        let kept = fraction.len().min(usize::from(scale));
        if fraction[kept..].bytes().any(|b| b != b'0') {
            return Err(ConversionErrorKind::Overflow);
        }
        if integer.len() > usize::from(precision - scale) {
            return Err(ConversionErrorKind::Overflow);
        }
        let mut unscaled: i128 = 0;
        let padding = usize::from(scale) - kept;
        let all = integer
            .bytes()
            .chain(fraction[..kept].bytes())
            .chain(std::iter::repeat_n(b'0', padding));
        for digit in all {
            unscaled = unscaled * 10 + i128::from(digit - b'0');
        }
        Self::new(
            if negative { -unscaled } else { unscaled },
            precision,
            scale,
        )
    }

    /// Même valeur dans `Decimal(precision, scale)`, sans perte, ou dépassement.
    pub fn rescale(&self, precision: u8, scale: u8) -> Result<Self, ConversionErrorKind> {
        if !Self::is_valid_type(precision, scale) {
            return Err(ConversionErrorKind::Unsupported);
        }
        let unscaled = if scale >= self.scale {
            10_i128
                .checked_pow(u32::from(scale - self.scale))
                .and_then(|factor| self.unscaled.checked_mul(factor))
                .ok_or(ConversionErrorKind::Overflow)?
        } else {
            let factor = 10_i128.pow(u32::from(self.scale - scale));
            if self.unscaled % factor != 0 {
                return Err(ConversionErrorKind::Overflow);
            }
            self.unscaled / factor
        };
        Self::new(unscaled, precision, scale)
    }

    pub fn unscaled(&self) -> i128 {
        self.unscaled
    }

    pub fn precision(&self) -> u8 {
        self.precision
    }

    pub fn scale(&self) -> u8 {
        self.scale
    }

    pub fn value_type(&self) -> ValueType {
        ValueType::Decimal {
            precision: self.precision,
            scale: self.scale,
        }
    }
}

/// Texte canonique : signe, partie entière sans zéro inutile, exactement `scale`
/// décimales.
impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.unscaled.unsigned_abs().to_string();
        let scale = usize::from(self.scale);
        let digits = format!("{digits:0>width$}", width = scale + 1);
        let (integer, fraction) = digits.split_at(digits.len() - scale);
        let sign = if self.unscaled < 0 { "-" } else { "" };
        if scale == 0 {
            write!(f, "{sign}{integer}")
        } else {
            write!(f, "{sign}{integer}.{fraction}")
        }
    }
}

impl fmt::Debug for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Decimal({self} as {})", self.value_type())
    }
}
