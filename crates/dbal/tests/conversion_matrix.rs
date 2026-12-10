//! R2.1.e : matrice de conversions par pilote, versionnée dans
//! `contracts/dbal/conversions.json` et vérifiée ici (docs/moteur-rust.md § R2.1).
//!
//! Le test `the_versioned_matrix_matches_the_code` recalcule la matrice depuis le
//! comportement de `bind` et `decode` et la compare au fichier versionné. Après un
//! changement voulu : `DOCTRUST_BLESS=1 cargo test -p doctrust-dbal --test conversion_matrix`,
//! puis incrémenter `MATRIX_VERSION`.

use doctrust_dbal::conversion::{bind, decode, natively_ordered, MATRIX_VERSION};
use doctrust_dbal::{ConversionErrorKind, Decimal, Platform, Value, ValueType};

const DRIVERS: [Platform; 2] = [Platform::Sqlite, Platform::Postgres];

fn kind(result: Result<Value, doctrust_dbal::ConversionError>) -> ConversionErrorKind {
    result.expect_err("conversion acceptée").kind()
}

#[test]
fn sqlite_stores_booleans_as_0_and_1() {
    assert_eq!(
        bind(Platform::Sqlite, ValueType::Boolean, &Value::from(true)),
        Ok(Value::Integer(1))
    );
    assert_eq!(
        bind(Platform::Sqlite, ValueType::Boolean, &Value::from(false)),
        Ok(Value::Integer(0))
    );
    assert_eq!(
        decode(Platform::Sqlite, ValueType::Boolean, Value::Integer(1)),
        Ok(Value::Boolean(true))
    );
    assert_eq!(
        decode(Platform::Sqlite, ValueType::Boolean, Value::Integer(0)),
        Ok(Value::Boolean(false))
    );
}

#[test]
fn a_sqlite_integer_is_read_as_boolean_only_when_expected() {
    assert_eq!(
        decode(Platform::Sqlite, ValueType::Integer, Value::Integer(1)),
        Ok(Value::Integer(1))
    );
    assert_eq!(
        kind(decode(
            Platform::Sqlite,
            ValueType::Boolean,
            Value::Integer(2)
        )),
        ConversionErrorKind::Malformed
    );
    assert_eq!(
        kind(decode(
            Platform::Sqlite,
            ValueType::Boolean,
            Value::from("1")
        )),
        ConversionErrorKind::TypeMismatch
    );
}

#[test]
fn postgres_booleans_are_native() {
    assert_eq!(
        bind(Platform::Postgres, ValueType::Boolean, &Value::from(true)),
        Ok(Value::Boolean(true))
    );
    assert_eq!(
        kind(decode(
            Platform::Postgres,
            ValueType::Boolean,
            Value::Integer(1)
        )),
        ConversionErrorKind::TypeMismatch
    );
}

#[test]
fn signed_64_bit_bounds_round_trip_on_both_drivers() {
    for driver in DRIVERS {
        for bound in [i64::MIN, -1, 0, i64::MAX] {
            let bound_value = bind(driver, ValueType::Integer, &Value::from(bound)).unwrap();
            assert_eq!(
                decode(driver, ValueType::Integer, bound_value),
                Ok(Value::Integer(bound)),
                "{driver} {bound}"
            );
        }
    }
}

#[test]
fn text_and_bytes_round_trip_unchanged() {
    for driver in DRIVERS {
        for (value_type, value) in [
            (ValueType::Text, Value::from("été ✓ 'quote' \"double\"")),
            (ValueType::Text, Value::from("")),
            (ValueType::Bytes, Value::from(vec![0_u8, 0xc3, 0x28, 0xff])),
        ] {
            let bound = bind(driver, value_type, &value).unwrap();
            assert_eq!(decode(driver, value_type, bound), Ok(value), "{driver}");
        }
    }
}

#[test]
fn a_value_of_another_type_is_a_type_mismatch() {
    for driver in DRIVERS {
        let error = bind(driver, ValueType::Integer, &Value::from("1")).unwrap_err();
        assert_eq!(error.kind(), ConversionErrorKind::TypeMismatch);
        assert_eq!(error.found(), Some(ValueType::Text));
        assert_eq!(
            kind(bind(
                driver,
                ValueType::Integer,
                &Value::Null(ValueType::Text)
            )),
            ConversionErrorKind::TypeMismatch
        );
        assert_eq!(
            kind(decode(driver, ValueType::Integer, Value::Float(1.0))),
            ConversionErrorKind::TypeMismatch
        );
    }
}

#[test]
fn a_typed_null_is_bound_with_the_driver_storage_type() {
    assert_eq!(
        bind(
            Platform::Sqlite,
            ValueType::Boolean,
            &Value::Null(ValueType::Boolean)
        ),
        Ok(Value::Null(ValueType::Integer))
    );
    assert_eq!(
        bind(
            Platform::Postgres,
            ValueType::Boolean,
            &Value::Null(ValueType::Boolean)
        ),
        Ok(Value::Null(ValueType::Boolean))
    );
    for driver in DRIVERS {
        assert_eq!(
            decode(driver, ValueType::Boolean, Value::Null(ValueType::Integer)),
            Ok(Value::Null(ValueType::Boolean))
        );
    }
}

#[test]
fn nan_is_rejected_by_sqlite_and_kept_by_postgres() {
    assert_eq!(
        kind(bind(
            Platform::Sqlite,
            ValueType::Float,
            &Value::from(f64::NAN)
        )),
        ConversionErrorKind::Malformed
    );
    match bind(Platform::Postgres, ValueType::Float, &Value::from(f64::NAN)) {
        Ok(Value::Float(f)) => assert!(f.is_nan()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn infinities_are_kept_by_both_drivers() {
    for driver in DRIVERS {
        for infinity in [f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                bind(driver, ValueType::Float, &Value::from(infinity)),
                Ok(Value::Float(infinity))
            );
        }
    }
}

#[test]
fn negative_zero_is_normalised_by_sqlite_and_kept_by_postgres() {
    match bind(Platform::Sqlite, ValueType::Float, &Value::from(-0.0_f64)) {
        Ok(Value::Float(f)) => assert!(f == 0.0 && f.is_sign_positive()),
        other => panic!("{other:?}"),
    }
    match bind(Platform::Postgres, ValueType::Float, &Value::from(-0.0_f64)) {
        Ok(Value::Float(f)) => assert!(f == 0.0 && f.is_sign_negative()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn sqlite_whole_reals_read_as_integers_become_floats_when_exact() {
    let exact = 1_i64 << 53;
    assert_eq!(
        decode(Platform::Sqlite, ValueType::Float, Value::Integer(exact)),
        Ok(Value::Float(exact as f64))
    );
    assert_eq!(
        decode(Platform::Sqlite, ValueType::Float, Value::Integer(-exact)),
        Ok(Value::Float(-exact as f64))
    );
    assert_eq!(
        kind(decode(
            Platform::Sqlite,
            ValueType::Float,
            Value::Integer(exact + 1)
        )),
        ConversionErrorKind::Overflow
    );
    assert_eq!(
        kind(decode(
            Platform::Postgres,
            ValueType::Float,
            Value::Integer(1)
        )),
        ConversionErrorKind::TypeMismatch
    );
}

// --- matrice versionnée -------------------------------------------------------

fn outcome(result: Result<Value, doctrust_dbal::ConversionError>) -> String {
    match result {
        Ok(Value::Float(f)) if f.is_nan() => "Float(NaN)".to_owned(),
        Ok(Value::Float(f)) if f.classify() == std::num::FpCategory::Zero => {
            format!("Float({}0)", if f.is_sign_negative() { "-" } else { "+" })
        }
        Ok(Value::Float(f)) if f.is_infinite() => {
            format!("Float({}inf)", if f > 0.0 { "+" } else { "-" })
        }
        Ok(Value::Null(value_type)) => format!("Null({value_type})"),
        Ok(Value::Text(text)) => format!("Text({text})"),
        Ok(Value::Decimal(decimal)) => format!("Decimal({decimal})"),
        Ok(value) => format!("{value:?}"),
        Err(error) => format!("rejet {:?}", error.kind()),
    }
}

const MONEY: ValueType = ValueType::Decimal {
    precision: 10,
    scale: 2,
};

fn money(text: &str) -> Value {
    Value::from(Decimal::parse(text, 10, 2).unwrap())
}

fn storage(driver: Platform, value_type: ValueType, sample: Value) -> String {
    bind(driver, value_type, &sample)
        .map(|v| v.value_type().to_string())
        .unwrap_or_else(|e| format!("rejet {:?}", e.kind()))
}

/// Matrice rendue en JSON depuis le comportement du code, triée et stable.
fn render() -> String {
    let mut drivers = Vec::new();
    for (name, driver) in [
        ("postgresql", Platform::Postgres),
        ("sqlite", Platform::Sqlite),
    ] {
        let samples = [
            (ValueType::Boolean, Value::from(true)),
            (ValueType::Bytes, Value::from(vec![1_u8])),
            (ValueType::Float, Value::from(1.5_f64)),
            (ValueType::Integer, Value::from(1_i64)),
            (ValueType::Text, Value::from("a")),
            (MONEY, money("1.5")),
            (ValueType::Date, Value::Null(ValueType::Date)),
            (ValueType::Uuid, Value::Null(ValueType::Uuid)),
        ];
        let mut lines: Vec<String> = samples
            .into_iter()
            .map(|(t, sample)| format!("\"storage.{t}\": \"{}\"", storage(driver, t, sample)))
            .collect();
        lines.extend(
            [ValueType::Integer, ValueType::Text, MONEY]
                .into_iter()
                .map(|t| format!("\"ordered.{t}\": \"{}\"", natively_ordered(driver, t))),
        );
        let f = ValueType::Float;
        let b = ValueType::Boolean;
        let cases = [
            ("bind.Boolean(false)", bind(driver, b, &Value::from(false))),
            ("bind.Boolean(true)", bind(driver, b, &Value::from(true))),
            (
                "bind.Float(+inf)",
                bind(driver, f, &Value::from(f64::INFINITY)),
            ),
            ("bind.Float(-0)", bind(driver, f, &Value::from(-0.0_f64))),
            (
                "bind.Float(-inf)",
                bind(driver, f, &Value::from(f64::NEG_INFINITY)),
            ),
            ("bind.Float(NaN)", bind(driver, f, &Value::from(f64::NAN))),
            ("bind.Null(Boolean)", bind(driver, b, &Value::Null(b))),
            (
                "decode.Boolean<-Integer(1)",
                decode(driver, b, Value::Integer(1)),
            ),
            (
                "decode.Boolean<-Integer(2)",
                decode(driver, b, Value::Integer(2)),
            ),
            (
                "decode.Float<-Integer(2^53)",
                decode(driver, f, Value::Integer(1 << 53)),
            ),
            (
                "decode.Float<-Integer(2^53+1)",
                decode(driver, f, Value::Integer((1 << 53) + 1)),
            ),
            (
                "decode.Integer<-Float(1)",
                decode(driver, ValueType::Integer, Value::Float(1.0)),
            ),
            (
                "bind.Decimal(10, 2)<-(-1234.5)",
                bind(driver, MONEY, &money("-1234.5")),
            ),
            (
                "bind.Decimal(10, 2)<-Decimal(10, 3)(1.234)",
                bind(
                    driver,
                    MONEY,
                    &Value::from(Decimal::parse("1.234", 10, 3).unwrap()),
                ),
            ),
            (
                "bind.Null(Decimal(10, 2))",
                bind(driver, MONEY, &Value::Null(MONEY)),
            ),
            (
                "decode.Decimal(10, 2)<-Text(1.234)",
                decode(driver, MONEY, Value::from("1.234")),
            ),
            (
                "decode.Decimal(10, 2)<-Text(-0.5)",
                decode(driver, MONEY, Value::from("-0.5")),
            ),
            (
                "decode.Decimal(10, 2)<-Float(0.5)",
                decode(driver, MONEY, Value::Float(0.5)),
            ),
            (
                "decode.Decimal(10, 2)<-Integer(7)",
                decode(driver, MONEY, Value::Integer(7)),
            ),
        ];
        lines.extend(
            cases
                .into_iter()
                .map(|(key, result)| format!("\"{key}\": \"{}\"", outcome(result))),
        );
        lines.sort();
        drivers.push(format!(
            "        \"{name}\": {{\n            {}\n        }}",
            lines.join(",\n            ")
        ));
    }
    format!(
        "{{\n    \"version\": {MATRIX_VERSION},\n    \"source\": \"crates/dbal/tests/conversion_matrix.rs\",\n    \"drivers\": {{\n{}\n    }}\n}}\n",
        drivers.join(",\n")
    )
}

#[test]
fn the_versioned_matrix_matches_the_code() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/dbal/conversions.json"
    );
    let rendered = render();
    if std::env::var_os("DOCTRUST_BLESS").is_some() {
        std::fs::write(path, &rendered).unwrap();
    }
    let versioned = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(
        versioned, rendered,
        "contracts/dbal/conversions.json diffère du code (voir l'en-tête du test)"
    );
}
