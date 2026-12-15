//! Valeurs canoniques de `contracts/fixtures/README.md` ↔ [`Value`] du DBAL.
//!
//! Un entier tient dans un nombre JSON tant qu'il reste dans ±(2^53 − 1), au-delà il
//! s'écrit `{"integer": "…"}` ; un flottant a une partie fractionnaire ou une forme
//! `{"float": …}` ; un `NULL` est toujours typé.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use doctrust_dbal::{Decimal, Value, ValueType};
use serde_json::{json, Number, Value as Json};
use std::collections::HashMap;
use std::fmt;

/// Plus grand entier exact d'un nombre JSON (2^53 − 1).
pub const MAX_SAFE: i64 = (1 << 53) - 1;

/// Valeur que le programme ne sait pas lier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalError {
    /// Forme qui n'est pas une valeur canonique.
    Malformed(String),
    /// Type canonique sans représentation dans le DBAL (`date`).
    Unsupported(&'static str),
    /// `{"ref": …}` sans valeur retenue par un `save_as` antérieur.
    UnknownRef(String),
}

impl fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CanonicalError::Malformed(form) => write!(f, "valeur non canonique : {form}"),
            CanonicalError::Unsupported(kind) => {
                write!(f, "valeur « {kind} » sans représentation dans le DBAL")
            }
            CanonicalError::UnknownRef(name) => {
                write!(f, "référence « {name} » sans valeur retenue")
            }
        }
    }
}

/// Nom canonique d'un type (`{"null": "<nom>"}`).
pub fn type_name(value_type: ValueType) -> &'static str {
    match value_type {
        ValueType::Boolean => "boolean",
        ValueType::Integer => "integer",
        ValueType::Float => "float",
        ValueType::Text => "text",
        ValueType::Bytes => "bytes",
        ValueType::Decimal { .. } => "decimal",
        ValueType::Date => "date",
        ValueType::Uuid => "uuid",
    }
}

/// Type d'un nom canonique ; un décimal sans précision devient `Decimal(38, 0)`.
pub fn value_type(name: &str) -> Option<ValueType> {
    Some(match name {
        "boolean" => ValueType::Boolean,
        "integer" => ValueType::Integer,
        "float" => ValueType::Float,
        "text" => ValueType::Text,
        "bytes" => ValueType::Bytes,
        "decimal" => ValueType::Decimal {
            precision: Decimal::MAX_PRECISION,
            scale: 0,
        },
        "date" => ValueType::Date,
        "uuid" => ValueType::Uuid,
        _ => return None,
    })
}

/// Forme canonique d'une valeur lue.
pub fn encode(value: &Value) -> Json {
    match value {
        Value::Null(value_type) => json!({"null": type_name(*value_type)}),
        Value::Boolean(flag) => json!(flag),
        Value::Integer(n) if (-MAX_SAFE..=MAX_SAFE).contains(n) => json!(n),
        Value::Integer(n) => json!({"integer": n.to_string()}),
        Value::Float(x) => encode_float(*x),
        Value::Text(text) => json!(text),
        Value::Bytes(bytes) => json!({"bytes": STANDARD.encode(bytes)}),
        Value::Decimal(decimal) => json!({"decimal": decimal.to_string()}),
    }
}

fn encode_float(x: f64) -> Json {
    if x.is_nan() {
        json!({"float": "NaN"})
    } else if x.is_infinite() {
        json!({"float": if x > 0.0 { "Infinity" } else { "-Infinity" }})
    } else if x == 0.0 && x.is_sign_negative() {
        json!({"float": "-0"})
    } else {
        // Fini : `from_f64` réussit, et le texte garde sa partie fractionnaire (`2.0`).
        Number::from_f64(x).map_or(Json::Null, Json::Number)
    }
}

/// Valeur à lier ; `refs` porte les valeurs retenues par `save_as`.
pub fn decode(json: &Json, refs: &HashMap<String, Value>) -> Result<Value, CanonicalError> {
    let malformed = || CanonicalError::Malformed(json.to_string());
    match json {
        Json::Bool(flag) => Ok(Value::Boolean(*flag)),
        Json::String(text) => Ok(Value::Text(text.clone())),
        Json::Number(number) if number.is_f64() => {
            number.as_f64().map(Value::Float).ok_or_else(malformed)
        }
        Json::Number(number) => number.as_i64().map(Value::Integer).ok_or_else(malformed),
        Json::Object(object) if object.len() == 1 => {
            let (form, content) = object.iter().next().ok_or_else(malformed)?;
            let text = content.as_str();
            match (form.as_str(), text) {
                ("ref", Some(name)) => refs
                    .get(name)
                    .cloned()
                    .ok_or_else(|| CanonicalError::UnknownRef(name.to_owned())),
                ("null", Some(name)) => value_type(name).map(Value::Null).ok_or_else(malformed),
                ("integer", Some(digits)) => {
                    digits.parse().map(Value::Integer).map_err(|_| malformed())
                }
                ("float", Some(special)) => match special {
                    "NaN" => Ok(Value::Float(f64::NAN)),
                    "Infinity" => Ok(Value::Float(f64::INFINITY)),
                    "-Infinity" => Ok(Value::Float(f64::NEG_INFINITY)),
                    "-0" => Ok(Value::Float(-0.0)),
                    _ => Err(malformed()),
                },
                ("decimal", Some(digits)) => decode_decimal(digits).ok_or_else(malformed),
                ("bytes", Some(encoded)) => STANDARD
                    .decode(encoded)
                    .map(Value::Bytes)
                    .map_err(|_| malformed()),
                ("date", Some(_)) => Err(CanonicalError::Unsupported("date")),
                _ => Err(malformed()),
            }
        }
        _ => Err(malformed()),
    }
}

/// Décimal du type le plus étroit qui le contient : l'échelle écrite fait partie de
/// la valeur (`-12.50` est un `Decimal(4, 2)`).
fn decode_decimal(text: &str) -> Option<Value> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let scale = u8::try_from(fraction.len()).ok()?;
    let significant = integer.trim_start_matches('0').len() + fraction.len();
    let precision = u8::try_from(significant.max(1)).ok()?.max(scale);
    Decimal::parse(text, precision, scale)
        .ok()
        .map(Value::Decimal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doctrust_dbal::Decimal;
    use serde_json::json;

    fn none() -> HashMap<String, Value> {
        HashMap::new()
    }

    #[test]
    fn integers_stay_numbers_up_to_the_safe_bound() {
        assert_eq!(
            encode(&Value::Integer(MAX_SAFE)),
            json!(9007199254740991_i64)
        );
        assert_eq!(
            encode(&Value::Integer(-MAX_SAFE)),
            json!(-9007199254740991_i64)
        );
        assert_eq!(encode(&Value::Integer(0)), json!(0));
    }

    #[test]
    fn integers_beyond_the_safe_bound_are_typed_strings() {
        assert_eq!(
            encode(&Value::Integer(MAX_SAFE + 1)),
            json!({"integer": "9007199254740992"})
        );
        assert_eq!(
            encode(&Value::Integer(i64::MIN)),
            json!({"integer": "-9223372036854775808"})
        );
        assert_eq!(
            encode(&Value::Integer(i64::MAX)),
            json!({"integer": "9223372036854775807"})
        );
    }

    #[test]
    fn floats_keep_a_fraction_or_a_typed_form() {
        assert_eq!(encode(&Value::Float(1.5)).to_string(), "1.5");
        assert_eq!(encode(&Value::Float(2.0)).to_string(), "2.0");
        assert_eq!(encode(&Value::Float(f64::NAN)), json!({"float": "NaN"}));
        assert_eq!(
            encode(&Value::Float(f64::INFINITY)),
            json!({"float": "Infinity"})
        );
        assert_eq!(
            encode(&Value::Float(f64::NEG_INFINITY)),
            json!({"float": "-Infinity"})
        );
        assert_eq!(encode(&Value::Float(-0.0)), json!({"float": "-0"}));
    }

    #[test]
    fn nulls_are_typed() {
        assert_eq!(
            encode(&Value::Null(ValueType::Text)),
            json!({"null": "text"})
        );
        assert_eq!(
            encode(&Value::Null(ValueType::Integer)),
            json!({"null": "integer"})
        );
        assert_eq!(
            encode(&Value::Null(ValueType::Decimal {
                precision: 10,
                scale: 2
            })),
            json!({"null": "decimal"})
        );
    }

    #[test]
    fn texts_booleans_bytes_and_decimals() {
        assert_eq!(encode(&Value::from("l'été")), json!("l'été"));
        assert_eq!(encode(&Value::Boolean(true)), json!(true));
        assert_eq!(
            encode(&Value::Bytes(vec![0, 1, 254, 255])),
            json!({"bytes": "AAH+/w=="})
        );
        let decimal = Decimal::parse("-12.50", 10, 2).expect("décimal");
        assert_eq!(
            encode(&Value::Decimal(decimal)),
            json!({"decimal": "-12.50"})
        );
    }

    #[test]
    fn canonical_forms_decode_to_values() {
        let refs = none();
        assert_eq!(decode(&json!(42), &refs), Ok(Value::Integer(42)));
        assert_eq!(
            decode(&json!({"integer": "-9223372036854775808"}), &refs),
            Ok(Value::Integer(i64::MIN))
        );
        assert_eq!(decode(&json!(1.5), &refs), Ok(Value::Float(1.5)));
        assert_eq!(decode(&json!(2.0), &refs), Ok(Value::Float(2.0)));
        assert_eq!(decode(&json!("texte"), &refs), Ok(Value::from("texte")));
        assert_eq!(decode(&json!(false), &refs), Ok(Value::Boolean(false)));
        assert_eq!(
            decode(&json!({"null": "text"}), &refs),
            Ok(Value::Null(ValueType::Text))
        );
        assert_eq!(
            decode(&json!({"bytes": "AAH+/w=="}), &refs),
            Ok(Value::Bytes(vec![0, 1, 254, 255]))
        );
        assert_eq!(
            decode(&json!({"decimal": "-12.50"}), &refs),
            Ok(Value::Decimal(
                Decimal::parse("-12.50", 4, 2).expect("décimal")
            ))
        );
        match decode(&json!({"float": "NaN"}), &refs) {
            Ok(Value::Float(x)) => assert!(x.is_nan()),
            other => panic!("NaN attendu, reçu {other:?}"),
        }
        match decode(&json!({"float": "-0"}), &refs) {
            Ok(Value::Float(x)) => assert!(x == 0.0 && x.is_sign_negative()),
            other => panic!("-0 attendu, reçu {other:?}"),
        }
    }

    #[test]
    fn a_reference_takes_the_retained_value() {
        let mut refs = none();
        refs.insert("line".to_owned(), Value::Integer(103));
        assert_eq!(
            decode(&json!({"ref": "line"}), &refs),
            Ok(Value::Integer(103))
        );
        assert_eq!(
            decode(&json!({"ref": "absent"}), &refs),
            Err(CanonicalError::UnknownRef("absent".to_owned()))
        );
    }

    #[test]
    fn forms_without_a_dbal_value_are_refused() {
        let refs = none();
        assert_eq!(
            decode(&json!({"date": "2026-12-13"}), &refs),
            Err(CanonicalError::Unsupported("date"))
        );
        assert!(matches!(
            decode(&json!(null), &refs),
            Err(CanonicalError::Malformed(_))
        ));
        assert!(matches!(
            decode(&json!({"integer": "12x"}), &refs),
            Err(CanonicalError::Malformed(_))
        ));
        assert!(matches!(
            decode(&json!({"null": "inconnu"}), &refs),
            Err(CanonicalError::Malformed(_))
        ));
    }

    #[test]
    fn encoding_then_decoding_gives_back_the_value() {
        let refs = none();
        for value in [
            Value::Integer(i64::MIN),
            Value::Integer(MAX_SAFE),
            Value::Float(-3.25),
            Value::from("« 東京 »"),
            Value::Bytes(b"\x00\x7f".to_vec()),
            Value::Null(ValueType::Bytes),
        ] {
            assert_eq!(decode(&encode(&value), &refs), Ok(value));
        }
    }
}
