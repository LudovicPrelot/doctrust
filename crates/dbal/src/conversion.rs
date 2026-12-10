//! Matrice des conversions par pilote (docs/moteur-rust.md § R2.1).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. La matrice est versionnée dans
//! `contracts/dbal/conversions.json`, que `crates/dbal/tests/conversion_matrix.rs`
//! recalcule depuis ce code.
//!
//! - `bind` vérifie la capacité du pilote avant toute exécution, puis le type, puis
//!   rend la valeur sous sa représentation de stockage.
//! - `decode` lit une valeur brute du pilote dans le type attendu par le mapping.
//!
//! Règles fixées :
//! - SQLite stocke un booléen en entier `0` ou `1` ; un entier n'est relu booléen que si
//!   le type attendu l'est, et un autre entier est une valeur mal formée.
//! - SQLite change `NaN` en `NULL` : `NaN` y est refusé (valeur mal formée). PostgreSQL
//!   le conserve. Les infinis sont conservés par les deux.
//! - SQLite peut stocker un réel entier sous forme d'entier et perd le signe de `-0` :
//!   `-0` y est normalisé en `+0` à la liaison. PostgreSQL le conserve.
//! - SQLite peut rendre un réel entier sous forme d'entier : il est relu flottant s'il
//!   est exactement représentable (|n| ≤ 2^53), dépassement sinon.
//! - Décimal exact `Decimal(p, s)` (1 ≤ p ≤ 38, s ≤ p) : texte décimal explicite à
//!   exactement `s` décimales sur SQLite (colonne d'affinité TEXT), `NUMERIC(p,s)` sur
//!   PostgreSQL. Une valeur plus étroite s'élargit ; toute perte est un dépassement. Sur
//!   SQLite, un entier se relit exactement, un réel est refusé (inexact). L'ordre d'un
//!   texte décimal n'est pas l'ordre numérique : le tri et l'agrégation des décimaux
//!   SQLite ne sont pas exposés (`natively_ordered`).
//! - Dates et UUID n'ont pas de représentation spécifiée par pilote : hors matrice, ils
//!   sont rejetés avant toute exécution.

use crate::decimal::Decimal;
use crate::error::{ConversionError, ConversionErrorKind};
use crate::value::{Platform, Value, ValueType};

/// Version de la matrice ; à incrémenter à chaque changement de
/// `contracts/dbal/conversions.json`.
pub const MATRIX_VERSION: u32 = 2;

/// Plus grand entier dont la conversion en `f64` est exacte.
const EXACT_FLOAT_INTEGER: i64 = 1 << 53;

/// Le pilote sait-il lier et lire ce type ? Un type absent est rejeté avant exécution.
pub fn supports(driver: Platform, value_type: ValueType) -> bool {
    match (driver, value_type) {
        (_, ValueType::Decimal { precision, scale }) => Decimal::is_valid_type(precision, scale),
        (_, ValueType::Date | ValueType::Uuid) => false,
        (
            _,
            ValueType::Boolean
            | ValueType::Integer
            | ValueType::Float
            | ValueType::Text
            | ValueType::Bytes,
        ) => true,
    }
}

/// Le moteur ordonne-t-il ce type selon sa valeur ? Le tri et l'agrégation ne sont
/// exposés que pour un type pris en charge et ordonné nativement.
pub fn natively_ordered(driver: Platform, value_type: ValueType) -> bool {
    supports(driver, value_type)
        && !matches!(
            (driver, value_type),
            (Platform::Sqlite, ValueType::Decimal { .. })
        )
}

/// Type sous lequel le pilote stocke une valeur du type attendu.
pub fn storage_type(driver: Platform, value_type: ValueType) -> ValueType {
    match (driver, value_type) {
        (Platform::Sqlite, ValueType::Boolean) => ValueType::Integer,
        (Platform::Sqlite, ValueType::Decimal { .. }) => ValueType::Text,
        (_, value_type) => value_type,
    }
}

fn error(
    kind: ConversionErrorKind,
    driver: Platform,
    expected: ValueType,
    found: Option<ValueType>,
) -> ConversionError {
    ConversionError::new(kind, driver, expected, found)
}

/// Valeur à lier pour un paramètre du type attendu, sous sa représentation de stockage.
pub fn bind(
    driver: Platform,
    expected: ValueType,
    value: &Value,
) -> Result<Value, ConversionError> {
    if !supports(driver, expected) {
        return Err(error(
            ConversionErrorKind::Unsupported,
            driver,
            expected,
            None,
        ));
    }
    let found = value.value_type();
    if let (ValueType::Decimal { precision, scale }, Value::Decimal(decimal)) = (expected, value) {
        let decimal = decimal
            .rescale(precision, scale)
            .map_err(|kind| error(kind, driver, expected, Some(found)))?;
        return Ok(match driver {
            Platform::Sqlite => Value::Text(decimal.to_string()),
            Platform::Postgres => Value::Decimal(decimal),
        });
    }
    if found != expected {
        return Err(error(
            ConversionErrorKind::TypeMismatch,
            driver,
            expected,
            Some(found),
        ));
    }
    Ok(match (driver, value) {
        (_, Value::Null(_)) => Value::Null(storage_type(driver, expected)),
        (Platform::Sqlite, Value::Boolean(b)) => Value::Integer(i64::from(*b)),
        (Platform::Sqlite, Value::Float(f)) if f.is_nan() => {
            return Err(error(
                ConversionErrorKind::Malformed,
                driver,
                expected,
                Some(found),
            ))
        }
        (Platform::Sqlite, Value::Float(f)) if *f == 0.0 => Value::Float(0.0),
        (_, value) => value.clone(),
    })
}

/// Valeur brute rendue par le pilote, lue dans le type attendu par le mapping.
pub fn decode(driver: Platform, expected: ValueType, raw: Value) -> Result<Value, ConversionError> {
    if !supports(driver, expected) {
        return Err(error(
            ConversionErrorKind::Unsupported,
            driver,
            expected,
            None,
        ));
    }
    let found = raw.value_type();
    let fail = |kind| error(kind, driver, expected, Some(found));
    match (driver, expected, raw) {
        (_, _, Value::Null(_)) => Ok(Value::Null(expected)),
        (Platform::Sqlite, ValueType::Boolean, Value::Integer(n)) => match n {
            0 => Ok(Value::Boolean(false)),
            1 => Ok(Value::Boolean(true)),
            _ => Err(fail(ConversionErrorKind::Malformed)),
        },
        (Platform::Sqlite, ValueType::Float, Value::Integer(n)) => {
            if (-EXACT_FLOAT_INTEGER..=EXACT_FLOAT_INTEGER).contains(&n) {
                Ok(Value::Float(n as f64))
            } else {
                Err(fail(ConversionErrorKind::Overflow))
            }
        }
        (Platform::Sqlite, ValueType::Decimal { precision, scale }, Value::Text(text)) => {
            Decimal::parse(&text, precision, scale)
                .map(Value::Decimal)
                .map_err(fail)
        }
        (Platform::Sqlite, ValueType::Decimal { precision, scale }, Value::Integer(n)) => {
            Decimal::new(i128::from(n), Decimal::MAX_PRECISION, 0)
                .and_then(|decimal| decimal.rescale(precision, scale))
                .map(Value::Decimal)
                .map_err(fail)
        }
        (_, ValueType::Decimal { precision, scale }, Value::Decimal(decimal)) => decimal
            .rescale(precision, scale)
            .map(Value::Decimal)
            .map_err(fail),
        (_, _, raw) if found == expected => Ok(raw),
        _ => Err(fail(ConversionErrorKind::TypeMismatch)),
    }
}
