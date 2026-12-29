//! R4.1.b : une entité a une clé primaire d'une seule colonne, non nulle, entière, textuelle
//! ou en octets, donnée par l'application ou générée par la base. Une clé invalide est
//! refusée, et la valeur d'une clé ne paraît dans aucun message.

use doctrust_dbal::{Decimal, Value, ValueType};
use doctrust_orm::Mapping::ClassMetadata::{ClassMetadata, GeneratorType};
use doctrust_orm::Mapping::FieldMapping::FieldMapping;
use doctrust_orm::Mapping::MappingException::MappingException;
use doctrust_orm::{EntityKey, EntityKeyError};
use std::collections::HashMap;

const DECIMAL: ValueType = ValueType::Decimal {
    precision: 10,
    scale: 2,
};

fn key(r#type: ValueType) -> FieldMapping {
    FieldMapping {
        id: true,
        ..FieldMapping::new(r#type, "id", "customer_id")
    }
}

/// Entité dont le premier champ n'est pas la clé.
fn customer(r#type: ValueType) -> ClassMetadata {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    customer
        .mapField(FieldMapping::new(ValueType::Text, "name", "full_name"))
        .unwrap();
    customer.mapField(key(r#type)).unwrap();
    customer
}

/// Champs écrits par une insertion, puis par une mise à jour.
fn written(entity: &ClassMetadata) -> [Vec<&str>; 2] {
    [entity.insertable_columns(), entity.updatable_columns()]
        .map(|columns| columns.into_iter().map(|(field, _)| field).collect())
}

#[test]
fn an_entity_names_its_key_and_its_column() {
    let customer = customer(ValueType::Integer);
    assert_eq!(customer.getSingleIdentifierFieldName(), Ok("id"));
    assert_eq!(
        customer.getSingleIdentifierColumnName().unwrap().as_str(),
        "customer_id"
    );
    assert!(customer.isIdentifier("id"));
    assert!(!customer.isIdentifier("name") && !customer.isIdentifier("unknown"));
    assert_eq!(customer.validateIdentifier(), Ok(()));
}

#[test]
fn an_entity_without_a_key_is_refused() {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    customer
        .mapField(FieldMapping::new(ValueType::Integer, "id", "id"))
        .unwrap();
    let entity = || "Customer".to_owned();
    assert_eq!(
        customer.validateIdentifier(),
        Err(MappingException::IdentifierRequired { entity: entity() })
    );
    let missing = MappingException::NoIdDefined { entity: entity() };
    assert_eq!(
        customer.getSingleIdentifierFieldName(),
        Err(missing.clone())
    );
    assert_eq!(
        customer.getSingleIdentifierColumnName(),
        Err(missing.clone())
    );
    assert_eq!(
        EntityKey::new(&customer, Value::Integer(1)),
        Err(EntityKeyError::Mapping(missing))
    );
}

#[test]
fn a_second_key_is_refused_and_leaves_the_first() {
    let mut customer = customer(ValueType::Integer);
    let before = customer.clone();
    let second = FieldMapping {
        id: true,
        ..FieldMapping::new(ValueType::Integer, "tenant", "tenant_id")
    };
    assert_eq!(
        customer.mapField(second),
        Err(MappingException::CompositeIdentifier {
            entity: "Customer".into(),
            field: "tenant".into(),
            other: "id".into()
        })
    );
    assert_eq!(customer, before);
}

#[test]
fn a_nullable_key_is_refused() {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    assert_eq!(
        customer.mapField(FieldMapping {
            nullable: true,
            ..key(ValueType::Integer)
        }),
        Err(MappingException::NullableIdentifier {
            entity: "Customer".into(),
            field: "id".into()
        })
    );
    assert!(!customer.hasField("id"));
}

#[test]
fn a_key_is_an_integer_a_text_or_bytes() {
    for r#type in [ValueType::Integer, ValueType::Text, ValueType::Bytes] {
        assert_eq!(customer(r#type).validateIdentifier(), Ok(()), "{type}");
    }
    for r#type in [ValueType::Boolean, ValueType::Float, DECIMAL] {
        let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
        assert_eq!(
            customer.mapField(key(r#type)),
            Err(MappingException::InvalidIdentifierType {
                entity: "Customer".into(),
                field: "id".into(),
                r#type
            })
        );
        assert!(!customer.hasField("id"));
    }
}

#[test]
fn an_assigned_key_is_inserted_and_never_updated() {
    let customer = customer(ValueType::Text);
    assert!(!customer.usesIdGenerator());
    assert_eq!(written(&customer), [vec!["name", "id"], vec!["name"]]);
}

#[test]
fn a_generated_key_is_neither_inserted_nor_updated() {
    let mut customer = customer(ValueType::Integer);
    customer.setIdGeneratorType(GeneratorType::Identity);
    assert!(customer.usesIdGenerator());
    assert_eq!(customer.validateIdentifier(), Ok(()));
    assert_eq!(written(&customer), [vec!["name"], vec!["name"]]);
}

#[test]
fn only_an_integer_key_is_generated_by_the_database() {
    for r#type in [ValueType::Text, ValueType::Bytes] {
        let mut customer = customer(r#type);
        customer.setIdGeneratorType(GeneratorType::Identity);
        assert_eq!(
            customer.validateIdentifier(),
            Err(MappingException::InvalidGeneratedIdentifierType {
                entity: "Customer".into(),
                field: "id".into(),
                r#type
            })
        );
    }
}

/// Une clé donnée par l'application mais absente des insertions ne serait jamais écrite.
#[test]
fn an_assigned_key_cannot_be_left_out_of_insertions() {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    customer
        .mapField(FieldMapping {
            notInsertable: true,
            ..key(ValueType::Integer)
        })
        .unwrap();
    assert_eq!(
        customer.validateIdentifier(),
        Err(MappingException::IdentifierNotInsertable {
            entity: "Customer".into(),
            field: "id".into()
        })
    );
    customer.setIdGeneratorType(GeneratorType::Identity);
    assert_eq!(customer.validateIdentifier(), Ok(()));
}

#[test]
fn equal_keys_find_the_same_entry() {
    let customers = customer(ValueType::Integer);
    let key = |value: i64| EntityKey::new(&customers, value.into()).unwrap();
    let mut index = HashMap::from([(key(1), "one"), (key(-2), "two")]);
    assert_eq!(index.get(&key(1)), Some(&"one"));
    assert_eq!(index.get(&key(-2)), Some(&"two"));
    assert_eq!(index.get(&key(2)), None);
    assert_eq!(index.insert(key(1), "again"), Some("one"));

    // Un texte et ses octets sont deux clés différentes, et la casse compte.
    let text = |value: &str| EntityKey::new(&customer(ValueType::Text), value.into()).unwrap();
    let bytes = |value: &[u8]| EntityKey::new(&customer(ValueType::Bytes), value.into()).unwrap();
    assert_eq!(text("a"), text("a"));
    assert_ne!(text("a"), text("A"));
    assert_eq!(bytes(b"a"), bytes(b"a"));
    assert_ne!(text("a"), bytes(b"a"));
}

#[test]
fn a_key_of_another_type_or_null_is_refused() {
    let values = [
        Value::Integer(1),
        Value::Text("1".into()),
        Value::Bytes(b"1".to_vec()),
        Value::Boolean(true),
        Value::Float(1.0),
        Value::Decimal(Decimal::parse("1.00", 10, 2).unwrap()),
    ];
    for expected in [ValueType::Integer, ValueType::Text, ValueType::Bytes] {
        let customer = customer(expected);
        let entity = || "Customer".to_owned();
        for value in &values {
            let found = value.value_type();
            let key = EntityKey::new(&customer, value.clone());
            if found == expected {
                assert!(key.is_ok(), "{expected}");
            } else {
                assert_eq!(
                    key,
                    Err(EntityKeyError::TypeMismatch {
                        entity: entity(),
                        expected,
                        found
                    })
                );
            }
            assert_eq!(
                EntityKey::new(&customer, Value::Null(found)),
                Err(EntityKeyError::Null { entity: entity() })
            );
        }
    }
}

#[test]
fn the_value_of_a_key_is_never_shown() {
    for (r#type, value) in [
        (ValueType::Integer, Value::Integer(4217)),
        (ValueType::Text, Value::Text("4217".into())),
        (ValueType::Bytes, Value::Bytes(b"4217".to_vec())),
    ] {
        let key = EntityKey::new(&customer(r#type), value.clone()).unwrap();
        assert_eq!(format!("{key:?}"), format!("EntityKey({type})"));

        let other = match r#type {
            ValueType::Text => ValueType::Integer,
            _ => ValueType::Text,
        };
        let refused = EntityKey::new(&customer(other), value).unwrap_err();
        for shown in [format!("{refused:?}"), refused.to_string()] {
            assert!(!shown.contains("4217") && !shown.contains("52"), "{shown}");
        }
    }
}
