//! R2.1.f : décimaux exacts, précision et échelle comprises dans le type ; texte décimal
//! explicite sur SQLite, `NUMERIC(p,s)` sur PostgreSQL ; dates et UUID hors matrice
//! (docs/moteur-rust.md § R2.1). Aucun calcul ne passe par un flottant.

use doctrust_dbal::conversion::{bind, decode, natively_ordered, supports};
use doctrust_dbal::{ConversionErrorKind, Decimal, Platform, Value, ValueType};

const MONEY: ValueType = ValueType::Decimal {
    precision: 10,
    scale: 2,
};

fn money(text: &str) -> Decimal {
    Decimal::parse(text, 10, 2).unwrap()
}

fn kind<T: std::fmt::Debug>(result: Result<T, ConversionErrorKind>) -> ConversionErrorKind {
    result.expect_err("accepté")
}

#[test]
fn a_negative_amount_keeps_its_scale() {
    let amount = money("-1234.5");
    assert_eq!(amount.unscaled(), -123_450);
    assert_eq!(amount.scale(), 2);
    assert_eq!(amount.precision(), 10);
    assert_eq!(amount.to_string(), "-1234.50");
    assert_eq!(amount.value_type(), MONEY);
    assert_eq!(Value::from(amount).value_type(), MONEY);
}

#[test]
fn amounts_are_exact_without_floats() {
    assert_eq!(money("0.1").unscaled(), 10);
    assert_eq!(money("0.2").unscaled(), 20);
    assert_eq!(money("0.30").unscaled(), money("0.3").unscaled());
    assert_eq!(money("-0.00").to_string(), "0.00");
    assert_eq!(money("007.10").to_string(), "7.10");
}

#[test]
fn trailing_zeros_beyond_the_scale_are_exact_other_digits_overflow() {
    assert_eq!(money("1.230").to_string(), "1.23");
    assert_eq!(
        kind(Decimal::parse("1.234", 10, 2)),
        ConversionErrorKind::Overflow
    );
}

#[test]
fn integer_digits_are_bounded_by_precision_minus_scale() {
    assert_eq!(money("99999999.99").to_string(), "99999999.99");
    assert_eq!(money("-99999999.99").to_string(), "-99999999.99");
    assert_eq!(
        kind(Decimal::parse("100000000.00", 10, 2)),
        ConversionErrorKind::Overflow
    );
}

#[test]
fn precision_38_is_the_limit() {
    let nines = "9".repeat(38);
    assert_eq!(Decimal::parse(&nines, 38, 0).unwrap().to_string(), nines);
    assert_eq!(
        kind(Decimal::parse(&"9".repeat(39), 38, 0)),
        ConversionErrorKind::Overflow
    );
    let fraction = format!("0.{nines}");
    assert_eq!(
        Decimal::parse(&fraction, 38, 38).unwrap().to_string(),
        fraction
    );
    for (precision, scale) in [(0, 0), (39, 0), (2, 3)] {
        assert_eq!(
            kind(Decimal::parse("1", precision, scale)),
            ConversionErrorKind::Unsupported,
            "({precision}, {scale})"
        );
        for driver in [Platform::Sqlite, Platform::Postgres] {
            assert!(!supports(driver, ValueType::Decimal { precision, scale }));
        }
    }
}

#[test]
fn malformed_decimal_text_is_rejected() {
    for text in [
        "", "-", "1.", ".5", "+1", "1e3", " 1", "1,5", "--1", "1.2.3", "١",
    ] {
        assert_eq!(
            kind(Decimal::parse(text, 10, 2)),
            ConversionErrorKind::Malformed,
            "{text:?}"
        );
    }
}

#[test]
fn sqlite_stores_decimals_as_explicit_text() {
    assert_eq!(
        bind(Platform::Sqlite, MONEY, &Value::from(money("-12.5"))),
        Ok(Value::Text("-12.50".to_owned()))
    );
    assert_eq!(
        decode(Platform::Sqlite, MONEY, Value::from("-12.50")),
        Ok(Value::from(money("-12.5")))
    );
    assert_eq!(
        decode(Platform::Sqlite, MONEY, Value::Integer(5)),
        Ok(Value::from(money("5")))
    );
    let errors = [
        (Value::from("12,50"), ConversionErrorKind::Malformed),
        (Value::from("1.234"), ConversionErrorKind::Overflow),
        (Value::Float(12.5), ConversionErrorKind::TypeMismatch),
        (Value::Integer(i64::MAX), ConversionErrorKind::Overflow),
    ];
    for (raw, expected) in errors {
        assert_eq!(
            decode(Platform::Sqlite, MONEY, raw.clone())
                .unwrap_err()
                .kind(),
            expected,
            "{raw:?}"
        );
    }
}

#[test]
fn postgres_stores_decimals_as_bounded_numeric() {
    assert_eq!(
        bind(Platform::Postgres, MONEY, &Value::from(money("-12.5"))),
        Ok(Value::from(money("-12.5")))
    );
    assert_eq!(
        decode(
            Platform::Postgres,
            MONEY,
            Value::from(Decimal::parse("3.1", 20, 1).unwrap())
        ),
        Ok(Value::from(money("3.10")))
    );
    assert_eq!(
        decode(Platform::Postgres, MONEY, Value::from("3.10"))
            .unwrap_err()
            .kind(),
        ConversionErrorKind::TypeMismatch
    );
}

#[test]
fn a_narrower_decimal_widens_and_a_lossy_one_overflows() {
    let narrow = Decimal::parse("123.4", 5, 1).unwrap();
    for driver in [Platform::Sqlite, Platform::Postgres] {
        assert!(bind(driver, MONEY, &Value::from(narrow)).is_ok());
        let lossy = Decimal::parse("1.234", 10, 3).unwrap();
        assert_eq!(
            bind(driver, MONEY, &Value::from(lossy)).unwrap_err().kind(),
            ConversionErrorKind::Overflow
        );
        let wide = Decimal::parse("123456789.5", 12, 1).unwrap();
        assert_eq!(
            bind(driver, MONEY, &Value::from(wide)).unwrap_err().kind(),
            ConversionErrorKind::Overflow
        );
    }
}

#[test]
fn a_decimal_null_carries_precision_and_scale() {
    assert_eq!(
        bind(Platform::Sqlite, MONEY, &Value::Null(MONEY)),
        Ok(Value::Null(ValueType::Text))
    );
    assert_eq!(
        decode(Platform::Postgres, MONEY, Value::Null(MONEY)),
        Ok(Value::Null(MONEY))
    );
    assert_eq!(MONEY.to_string(), "Decimal(10, 2)");
}

#[test]
fn sqlite_decimal_ordering_is_not_exposed() {
    assert!(!natively_ordered(Platform::Sqlite, MONEY));
    assert!(natively_ordered(Platform::Postgres, MONEY));
    assert!(natively_ordered(Platform::Sqlite, ValueType::Integer));
}

#[test]
fn dates_and_uuids_are_outside_the_matrix_and_rejected_before_execution() {
    for driver in [Platform::Sqlite, Platform::Postgres] {
        for value_type in [ValueType::Date, ValueType::Uuid] {
            assert!(!supports(driver, value_type));
            for value in [Value::Null(value_type), Value::from("2026-12-10")] {
                assert_eq!(
                    bind(driver, value_type, &value).unwrap_err().kind(),
                    ConversionErrorKind::Unsupported
                );
            }
            assert_eq!(
                decode(driver, value_type, Value::from("x"))
                    .unwrap_err()
                    .kind(),
                ConversionErrorKind::Unsupported
            );
        }
    }
}
