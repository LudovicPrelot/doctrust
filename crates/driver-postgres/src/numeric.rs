//! Décimal exact du contrat lié et lu en `NUMERIC` (docs/moteur-rust.md § R3.3).
//! Fichier propre au projet, sans source Doctrine.
//!
//! Format binaire de `NUMERIC` (`numeric_send` dans `src/backend/utils/adt/numeric.c`) :
//! nombre de chiffres (`i16`), poids (`i16`), signe (`u16`), échelle d'affichage
//! (`u16`), puis les chiffres en base 10000, du plus fort au plus faible. La valeur vaut
//! Σ chiffre[i] × 10000^(poids − i). Le décimal du contrat (`i128` non mis à l'échelle,
//! 38 chiffres au plus) passe par son écriture décimale : ni flottant, ni dépendance.
//!
//! En lecture, la valeur est rendue à son échelle minimale, puis la matrice de R2 la
//! met à l'échelle du type attendu : une perte y est un dépassement, jamais un arrondi.
//! `NaN` est une valeur mal formée, les infinis (PostgreSQL ≥ 14) et toute valeur de
//! plus de 38 chiffres, partie entière et décimales comprises, sont des dépassements. Les messages d'erreur du
//! format ne reprennent jamais la valeur.

use doctrust_dbal::{ConversionErrorKind, Decimal};
use sqlx::encode::{Encode, IsNull};
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueFormat, PgValueRef, Postgres};

/// OID du type `numeric` dans le catalogue PostgreSQL (`pg_type`), fixe.
const NUMERIC_OID: Oid = Oid(1700);

const POSITIVE: u16 = 0x0000;
const NEGATIVE: u16 = 0x4000;
const NAN: u16 = 0xC000;
const POSITIVE_INFINITY: u16 = 0xD000;
const NEGATIVE_INFINITY: u16 = 0xF000;

/// Chiffres décimaux d'un groupe en base 10000.
const GROUP: usize = 4;

const MAX_DIGITS: usize = Decimal::MAX_PRECISION as usize;

/// Décimal du contrat lié en `NUMERIC`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Numeric(pub(crate) Decimal);

impl sqlx::Type<Postgres> for Numeric {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(NUMERIC_OID)
    }
}

impl Encode<'_, Postgres> for Numeric {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        buf.extend_from_slice(&encode(self.0));
        Ok(IsNull::No)
    }
}

/// Groupes de quatre chiffres d'une suite de chiffres décimaux de longueur multiple de 4.
fn groups(digits: &str) -> impl Iterator<Item = i16> + '_ {
    digits.as_bytes().chunks(GROUP).map(|chunk| {
        chunk
            .iter()
            .fold(0_i16, |group, digit| group * 10 + i16::from(digit - b'0'))
    })
}

/// Forme binaire `NUMERIC` de `decimal`, échelle d'affichage comprise.
pub(crate) fn encode(decimal: Decimal) -> Vec<u8> {
    let scale = usize::from(decimal.scale());
    let mut digits = decimal.unscaled().unsigned_abs().to_string();
    if digits.len() <= scale {
        digits.insert_str(0, &"0".repeat(scale + 1 - digits.len()));
    }
    let (integer, fraction) = digits.split_at(digits.len() - scale);
    // Groupes alignés sur la virgule : zéros à gauche de la partie entière, à droite
    // de la partie décimale.
    let integer = "0".repeat((GROUP - integer.len() % GROUP) % GROUP) + integer;
    let fraction = fraction.to_owned() + &"0".repeat((GROUP - fraction.len() % GROUP) % GROUP);
    let mut digits: Vec<i16> = groups(&integer).collect();
    // Au plus 10 groupes entiers pour 38 chiffres : le poids tient dans un `i16`.
    let mut weight = digits.len() as i16 - 1;
    digits.extend(groups(&fraction));
    let leading = digits.iter().take_while(|&&group| group == 0).count();
    digits.drain(..leading);
    weight -= leading as i16;
    while digits.last() == Some(&0) {
        digits.pop();
    }
    if digits.is_empty() {
        weight = 0;
    }
    let sign = if decimal.unscaled() < 0 {
        NEGATIVE
    } else {
        POSITIVE
    };
    let mut out = Vec::with_capacity(8 + 2 * digits.len());
    out.extend_from_slice(&(digits.len() as i16).to_be_bytes());
    out.extend_from_slice(&weight.to_be_bytes());
    out.extend_from_slice(&sign.to_be_bytes());
    out.extend_from_slice(&u16::from(decimal.scale()).to_be_bytes());
    for group in digits {
        out.extend_from_slice(&group.to_be_bytes());
    }
    out
}

/// Décimal de la valeur `NUMERIC` lue, à son échelle minimale. L'erreur externe est un
/// défaut du format (rendu en `Decode`, donc `Driver`) ; l'interne, une valeur sans décimal
/// du contrat.
pub(crate) fn decode(
    value: PgValueRef<'_>,
) -> Result<Result<Decimal, ConversionErrorKind>, BoxDynError> {
    match value.format() {
        PgValueFormat::Binary => from_binary(value.as_bytes()?),
        PgValueFormat::Text => from_text(value.as_str()?),
    }
}

fn field(bytes: &[u8], at: usize) -> Result<[u8; 2], BoxDynError> {
    bytes
        .get(at..at + 2)
        .map(|pair| [pair[0], pair[1]])
        .ok_or_else(|| "NUMERIC binaire tronqué".into())
}

/// Lecture du format binaire.
pub(crate) fn from_binary(
    bytes: &[u8],
) -> Result<Result<Decimal, ConversionErrorKind>, BoxDynError> {
    let count = i16::from_be_bytes(field(bytes, 0)?);
    let weight = i32::from(i16::from_be_bytes(field(bytes, 2)?));
    let sign = u16::from_be_bytes(field(bytes, 4)?);
    let count =
        usize::try_from(count).map_err(|_| "NUMERIC binaire : nombre de chiffres négatif")?;
    if bytes.len() != 8 + 2 * count {
        return Err("NUMERIC binaire : longueur incohérente".into());
    }
    let negative = match sign {
        POSITIVE => false,
        NEGATIVE => true,
        NAN => return Ok(Err(ConversionErrorKind::Malformed)),
        POSITIVE_INFINITY | NEGATIVE_INFINITY => return Ok(Err(ConversionErrorKind::Overflow)),
        _ => return Err("NUMERIC binaire : signe inconnu".into()),
    };
    if count == 0 {
        return Ok(exact(false, "", ""));
    }
    // Chiffres décimaux avant la virgule : (poids + 1) groupes. Au-delà de 38 chiffres
    // d'un côté ou de l'autre, la valeur ne tient pas : inutile de l'écrire.
    let point = (weight + 1) * GROUP as i32;
    if point > (MAX_DIGITS + GROUP) as i32 || -point > MAX_DIGITS as i32 {
        return Ok(Err(ConversionErrorKind::Overflow));
    }
    let mut digits = String::with_capacity(GROUP * count);
    for index in 0..count {
        let group = i16::from_be_bytes(field(bytes, 8 + 2 * index)?);
        if !(0..10_000).contains(&group) {
            return Err("NUMERIC binaire : chiffre hors base 10000".into());
        }
        digits.push_str(&format!("{group:04}"));
    }
    let (integer, fraction) = if point <= 0 {
        (
            String::new(),
            "0".repeat(point.unsigned_abs() as usize) + &digits,
        )
    } else if point as usize >= digits.len() {
        (
            digits.clone() + &"0".repeat(point as usize - digits.len()),
            String::new(),
        )
    } else {
        let (integer, fraction) = digits.split_at(point as usize);
        (integer.to_owned(), fraction.to_owned())
    };
    Ok(exact(negative, &integer, &fraction))
}

/// Lecture du format texte (`numeric_out`), sans exposant.
pub(crate) fn from_text(text: &str) -> Result<Result<Decimal, ConversionErrorKind>, BoxDynError> {
    match text {
        "NaN" => return Ok(Err(ConversionErrorKind::Malformed)),
        "Infinity" | "-Infinity" => return Ok(Err(ConversionErrorKind::Overflow)),
        _ => {}
    }
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if integer.is_empty() || !digits(integer) || !digits(fraction) {
        return Err("NUMERIC texte illisible".into());
    }
    Ok(exact(negative, integer, fraction))
}

/// Décimal de partie entière `integer` et décimale `fraction`, à l'échelle minimale.
fn exact(negative: bool, integer: &str, fraction: &str) -> Result<Decimal, ConversionErrorKind> {
    let integer = integer.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    if integer.len() + fraction.len() > MAX_DIGITS {
        return Err(ConversionErrorKind::Overflow);
    }
    let zero = integer.is_empty() && fraction.is_empty();
    let text = format!(
        "{}{}{}{}",
        if negative && !zero { "-" } else { "" },
        if integer.is_empty() { "0" } else { integer },
        if fraction.is_empty() { "" } else { "." },
        fraction
    );
    // Au plus 38 chiffres en tout : l'échelle tient dans un `u8` et sous la précision.
    Decimal::parse(&text, Decimal::MAX_PRECISION, fraction.len() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str, precision: u8, scale: u8) -> Decimal {
        Decimal::parse(text, precision, scale).expect("décimal")
    }

    /// En-tête puis chiffres en base 10000, comme `numeric_send`.
    fn wire(weight: i16, sign: u16, scale: u16, digits: &[i16]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(digits.len() as i16).to_be_bytes());
        out.extend_from_slice(&weight.to_be_bytes());
        out.extend_from_slice(&sign.to_be_bytes());
        out.extend_from_slice(&scale.to_be_bytes());
        for digit in digits {
            out.extend_from_slice(&digit.to_be_bytes());
        }
        out
    }

    /// Formes binaires que PostgreSQL envoie pour les mêmes valeurs (`numeric_send`).
    #[test]
    fn encoding_matches_the_server_wire_format() {
        for (text, precision, scale, expected) in [
            ("0", 1, 0, wire(0, POSITIVE, 0, &[])),
            ("0.00", 3, 2, wire(0, POSITIVE, 2, &[])),
            ("12.50", 10, 2, wire(0, POSITIVE, 2, &[12, 5000])),
            ("-12.50", 10, 2, wire(0, NEGATIVE, 2, &[12, 5000])),
            ("10000", 5, 0, wire(1, POSITIVE, 0, &[1])),
            ("0.0001", 4, 4, wire(-1, POSITIVE, 4, &[1])),
            ("0.00000001", 8, 8, wire(-2, POSITIVE, 8, &[1])),
            (
                "123456789.123",
                12,
                3,
                wire(2, POSITIVE, 3, &[1, 2345, 6789, 1230]),
            ),
        ] {
            assert_eq!(encode(decimal(text, precision, scale)), expected, "{text}");
        }
    }

    /// Aller-retour exact, bornes de 38 chiffres comprises.
    #[test]
    fn every_decimal_round_trips_through_the_binary_format() {
        let max = "9".repeat(38);
        for (text, precision, scale) in [
            ("0".to_owned(), 1, 0),
            ("-0.5".to_owned(), 1, 1),
            ("12.50".to_owned(), 10, 2),
            ("-12.50".to_owned(), 10, 2),
            ("1".to_owned(), 38, 0),
            (max.clone(), 38, 0),
            (format!("-{max}"), 38, 0),
            (format!("0.{max}"), 38, 38),
            (format!("{}.{}", &max[..28], &max[..10]), 38, 10),
            (format!("0.{}1", "0".repeat(37)), 38, 38),
        ] {
            let original = decimal(&text, precision, scale);
            let read = from_binary(&encode(original))
                .expect("format")
                .expect("décimal");
            assert_eq!(
                read.rescale(precision, scale),
                Ok(original),
                "{text} relu {read}"
            );
        }
    }

    #[test]
    fn reading_keeps_the_minimal_scale_and_the_text_format_agrees() {
        let read = from_binary(&wire(0, POSITIVE, 2, &[12, 5000]))
            .unwrap()
            .unwrap();
        assert_eq!((read.unscaled(), read.scale()), (125, 1));
        assert_eq!(read.precision(), Decimal::MAX_PRECISION);
        assert_eq!(from_text("12.50").unwrap(), Ok(read));
        for (text, unscaled) in [("-0.000", 0), ("-1000000", -1_000_000)] {
            let read = from_text(text).unwrap().unwrap();
            assert_eq!((read.unscaled(), read.scale()), (unscaled, 0), "{text}");
        }
    }

    #[test]
    fn values_without_a_contract_decimal_are_refused() {
        assert_eq!(
            from_binary(&wire(0, NAN, 0, &[])).unwrap(),
            Err(ConversionErrorKind::Malformed)
        );
        for sign in [POSITIVE_INFINITY, NEGATIVE_INFINITY] {
            assert_eq!(
                from_binary(&wire(0, sign, 0, &[])).unwrap(),
                Err(ConversionErrorKind::Overflow)
            );
        }
        assert_eq!(
            from_text("NaN").unwrap(),
            Err(ConversionErrorKind::Malformed)
        );
        assert_eq!(
            from_text("-Infinity").unwrap(),
            Err(ConversionErrorKind::Overflow)
        );
        // 39 chiffres en tout : 10^38 (100 × 10000^9), 38 chiffres et une décimale,
        // 10^-39 (10 × 10000^-10) ; 10^-37 tient encore.
        assert_eq!(
            from_binary(&wire(9, POSITIVE, 0, &[100])).unwrap(),
            Err(ConversionErrorKind::Overflow)
        );
        let long = format!("{}.5", "9".repeat(38));
        assert_eq!(
            from_text(&long).unwrap(),
            Err(ConversionErrorKind::Overflow)
        );
        assert_eq!(
            from_binary(&wire(-10, POSITIVE, 39, &[10])).unwrap(),
            Err(ConversionErrorKind::Overflow)
        );
        let tiny = from_binary(&wire(-10, POSITIVE, 37, &[1000]))
            .unwrap()
            .unwrap();
        assert_eq!((tiny.unscaled(), tiny.scale()), (1, 37));
        // 10^40000 : refusé sans écrire tous ses zéros.
        assert_eq!(
            from_binary(&wire(10_000, POSITIVE, 0, &[1])).unwrap(),
            Err(ConversionErrorKind::Overflow)
        );
    }

    /// Un format illisible est une erreur de décodage (`Driver`, famille `decode`), comme
    /// `decode.rs` la rend : ni connexion perdue, ni valeur du contrat.
    #[test]
    fn a_malformed_wire_value_is_a_format_error() {
        use doctrust_dbal::{DbErrorKind, Operation};
        let mut truncated = wire(0, POSITIVE, 2, &[12, 5000]);
        truncated.pop();
        for bytes in [
            truncated,
            wire(0, 0x1234, 0, &[1]),
            wire(0, POSITIVE, 0, &[10_000]),
            wire(0, POSITIVE, 0, &[-1]),
            vec![0, 1],
        ] {
            let format = from_binary(&bytes).expect_err("format refusé");
            let error = crate::error::from_sqlx(Operation::Fetch, sqlx::Error::Decode(format));
            assert_eq!(error.kind(), DbErrorKind::Driver);
            assert_eq!(error.engine_fault().map(|f| f.family()), Some("decode"));
        }
        let mut negative_count = wire(0, POSITIVE, 0, &[]);
        negative_count[..2].copy_from_slice(&(-1_i16).to_be_bytes());
        assert!(from_binary(&negative_count).is_err());
        assert!(from_text("1e5").is_err());
        assert!(from_text(".5").is_err());
    }
}
