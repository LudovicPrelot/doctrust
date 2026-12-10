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

use crate::error::{ConversionError, ConversionErrorKind};
use crate::value::{Driver, Value, ValueType};

/// Version de la matrice ; à incrémenter à chaque changement de
/// `contracts/dbal/conversions.json`.
pub const MATRIX_VERSION: u32 = 1;

/// Plus grand entier dont la conversion en `f64` est exacte.
const EXACT_FLOAT_INTEGER: i64 = 1 << 53;

/// Le pilote sait-il lier et lire ce type ? Un type absent est rejeté avant exécution.
pub fn supports(driver: Driver, value_type: ValueType) -> bool {
    match (driver, value_type) {
        (
            Driver::Sqlite | Driver::Postgres,
            ValueType::Boolean
            | ValueType::Integer
            | ValueType::Float
            | ValueType::Text
            | ValueType::Bytes,
        ) => true,
    }
}

/// Type sous lequel le pilote stocke une valeur du type attendu.
pub fn storage_type(driver: Driver, value_type: ValueType) -> ValueType {
    match (driver, value_type) {
        (Driver::Sqlite, ValueType::Boolean) => ValueType::Integer,
        (_, value_type) => value_type,
    }
}

fn error(
    kind: ConversionErrorKind,
    driver: Driver,
    expected: ValueType,
    found: Option<ValueType>,
) -> ConversionError {
    ConversionError::new(kind, driver, expected, found)
}

/// Valeur à lier pour un paramètre du type attendu, sous sa représentation de stockage.
pub fn bind(driver: Driver, expected: ValueType, value: &Value) -> Result<Value, ConversionError> {
    if !supports(driver, expected) {
        return Err(error(
            ConversionErrorKind::Unsupported,
            driver,
            expected,
            None,
        ));
    }
    let found = value.value_type();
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
        (Driver::Sqlite, Value::Boolean(b)) => Value::Integer(i64::from(*b)),
        (Driver::Sqlite, Value::Float(f)) if f.is_nan() => {
            return Err(error(
                ConversionErrorKind::Malformed,
                driver,
                expected,
                Some(found),
            ))
        }
        (Driver::Sqlite, Value::Float(f)) if *f == 0.0 => Value::Float(0.0),
        (_, value) => value.clone(),
    })
}

/// Valeur brute rendue par le pilote, lue dans le type attendu par le mapping.
pub fn decode(driver: Driver, expected: ValueType, raw: Value) -> Result<Value, ConversionError> {
    if !supports(driver, expected) {
        return Err(error(
            ConversionErrorKind::Unsupported,
            driver,
            expected,
            None,
        ));
    }
    let found = raw.value_type();
    match (driver, expected, raw) {
        (_, _, Value::Null(_)) => Ok(Value::Null(expected)),
        (Driver::Sqlite, ValueType::Boolean, Value::Integer(n)) => match n {
            0 => Ok(Value::Boolean(false)),
            1 => Ok(Value::Boolean(true)),
            _ => Err(error(
                ConversionErrorKind::Malformed,
                driver,
                expected,
                Some(found),
            )),
        },
        (Driver::Sqlite, ValueType::Float, Value::Integer(n)) => {
            if (-EXACT_FLOAT_INTEGER..=EXACT_FLOAT_INTEGER).contains(&n) {
                Ok(Value::Float(n as f64))
            } else {
                Err(error(
                    ConversionErrorKind::Overflow,
                    driver,
                    expected,
                    Some(found),
                ))
            }
        }
        (_, _, raw) if found == expected => Ok(raw),
        _ => Err(error(
            ConversionErrorKind::TypeMismatch,
            driver,
            expected,
            Some(found),
        )),
    }
}
