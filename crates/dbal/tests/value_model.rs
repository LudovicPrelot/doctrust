//! R2.1.b : valeurs de départ et `NULL` typé (docs/moteur-rust.md § R2.1).
//! Chaque valeur porte son type ; un `NULL` porte le type attendu, y compris quand
//! le moteur ne saurait pas l'inférer.

use doctrust_dbal::{Value, ValueType};

#[test]
fn every_starting_value_reports_its_type() {
    let cases = [
        (Value::from(true), ValueType::Boolean),
        (Value::from(42_i64), ValueType::Integer),
        (Value::from(1.5_f64), ValueType::Float),
        (Value::from("texte"), ValueType::Text),
        (Value::from(String::from("texte")), ValueType::Text),
        (Value::from(vec![0_u8, 255]), ValueType::Bytes),
        (Value::from(&b"\x00\xff"[..]), ValueType::Bytes),
    ];
    for (value, expected) in cases {
        assert_eq!(value.value_type(), expected, "{value:?}");
        assert!(!value.is_null(), "{value:?}");
    }
}

#[test]
fn signed_64_bit_integers_keep_their_bounds() {
    assert_eq!(Value::from(i64::MIN), Value::Integer(i64::MIN));
    assert_eq!(Value::from(i64::MAX), Value::Integer(i64::MAX));
}

#[test]
fn text_is_kept_as_utf8_and_bytes_as_is() {
    assert_eq!(
        Value::from("été ✓ 日本 'quote'"),
        Value::Text("été ✓ 日本 'quote'".to_owned())
    );
    assert_eq!(
        Value::from(vec![0xc3_u8, 0x28]),
        Value::Bytes(vec![0xc3, 0x28])
    );
}

#[test]
fn a_null_carries_its_expected_type() {
    let cases = [
        (Value::from(None::<bool>), ValueType::Boolean),
        (Value::from(None::<i64>), ValueType::Integer),
        (Value::from(None::<f64>), ValueType::Float),
        (Value::from(None::<String>), ValueType::Text),
        (Value::from(None::<Vec<u8>>), ValueType::Bytes),
    ];
    for (value, expected) in cases {
        assert_eq!(value, Value::Null(expected));
        assert!(value.is_null());
        assert_eq!(value.value_type(), expected);
    }
}

#[test]
fn nulls_of_different_types_are_distinct() {
    assert_ne!(
        Value::Null(ValueType::Integer),
        Value::Null(ValueType::Text)
    );
}

#[test]
fn some_is_the_plain_value() {
    assert_eq!(Value::from(Some(7_i64)), Value::Integer(7));
    assert_eq!(Value::from(Some("a")), Value::Text("a".to_owned()));
}

#[test]
fn empty_text_and_empty_bytes_are_not_null() {
    for value in [Value::from(""), Value::from(Vec::<u8>::new())] {
        assert!(!value.is_null(), "{value:?}");
    }
}
