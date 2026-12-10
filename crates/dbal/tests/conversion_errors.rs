//! R2.1.d : chaque conversion rejetée porte une seule catégorie structurée
//! (docs/moteur-rust.md § R2.1). Le message nomme le pilote et les types, jamais la
//! valeur liée.

use doctrust_dbal::{ConversionError, ConversionErrorKind, Platform, ValueType};
use std::error::Error;

#[test]
fn each_rejection_carries_one_category() {
    let kinds = [
        ConversionErrorKind::TypeMismatch,
        ConversionErrorKind::Overflow,
        ConversionErrorKind::Malformed,
        ConversionErrorKind::Unsupported,
    ];
    for (i, kind) in kinds.iter().enumerate() {
        let error = ConversionError::new(
            *kind,
            Platform::Sqlite,
            ValueType::Integer,
            Some(ValueType::Text),
        );
        assert_eq!(error.kind(), *kind);
        for other in kinds.iter().skip(i + 1) {
            assert_ne!(error.kind(), *other);
        }
    }
}

#[test]
fn the_error_names_driver_and_types() {
    let error = ConversionError::new(
        ConversionErrorKind::TypeMismatch,
        Platform::Postgres,
        ValueType::Boolean,
        Some(ValueType::Text),
    );
    assert_eq!(error.platform(), Platform::Postgres);
    assert_eq!(error.expected(), ValueType::Boolean);
    assert_eq!(error.found(), Some(ValueType::Text));
    assert_eq!(
        error.to_string(),
        "conversion refusée (type incompatible) : PostgreSQL, attendu Boolean, reçu Text"
    );
}

#[test]
fn categories_have_distinct_labels() {
    let labels: Vec<String> = [
        ConversionErrorKind::TypeMismatch,
        ConversionErrorKind::Overflow,
        ConversionErrorKind::Malformed,
        ConversionErrorKind::Unsupported,
    ]
    .into_iter()
    .map(|kind| ConversionError::new(kind, Platform::Sqlite, ValueType::Float, None).to_string())
    .collect();
    assert_eq!(
        labels,
        [
            "conversion refusée (type incompatible) : SQLite, attendu Float",
            "conversion refusée (dépassement) : SQLite, attendu Float",
            "conversion refusée (valeur mal formée) : SQLite, attendu Float",
            "conversion refusée (type non pris en charge) : SQLite, attendu Float",
        ]
    );
}

#[test]
fn a_conversion_error_is_a_std_error_without_source() {
    let error = ConversionError::new(
        ConversionErrorKind::Overflow,
        Platform::Sqlite,
        ValueType::Integer,
        None,
    );
    let boxed: Box<dyn Error> = Box::new(error);
    assert!(boxed.source().is_none());
}
