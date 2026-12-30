//! Clé primaire d'une entité, comparable et hachable (docs/moteur-rust.md § R4.1).
//! Fichier propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`.
//!
//! `Value` porte des flottants et n'est donc ni `Eq` ni `Hash` : elle ne peut pas indexer
//! la carte d'identité de R4.2. [`EntityKey`] n'accepte que les types admis pour une clé,
//! et seulement celui que l'entité déclare.

use crate::message::ErrorMessage;
use crate::Mapping::ClassMetadata::ClassMetadata;
use crate::Mapping::MappingException::MappingException;
use doctrust_dbal::{Value, ValueType};
use std::fmt;

/// Valeur de la clé primaire d'une entité, du type déclaré et jamais nulle.
///
/// Elle ne nomme pas son entité : un client et une commande de clé 1 ont des clés égales.
///
/// ```
/// use doctrust_dbal::ValueType;
/// use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
/// use doctrust_orm::Mapping::FieldMapping::FieldMapping;
/// use doctrust_orm::EntityKey;
///
/// let mut customer = ClassMetadata::new("Customer", "customer")?;
/// customer.mapField(FieldMapping {
///     id: true,
///     ..FieldMapping::new(ValueType::Integer, "id", "id")
/// })?;
/// let key = EntityKey::new(&customer, 42_i64.into())?;
/// assert_eq!(key, EntityKey::new(&customer, 42_i64.into())?);
/// assert!(EntityKey::new(&customer, "42".into()).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EntityKey(Key);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Integer(i64),
    Text(String),
    Bytes(Vec<u8>),
}

impl EntityKey {
    /// Clé d'une entité de `metadata`, si `value` est du type déclaré pour sa clé.
    pub fn new(metadata: &ClassMetadata, value: Value) -> Result<Self, EntityKeyError> {
        let field = metadata.getSingleIdentifierFieldName()?;
        let expected = metadata.getFieldMapping(field)?.r#type;
        let entity = || metadata.getName().to_owned();
        match (expected, value) {
            (_, Value::Null(_)) => Err(EntityKeyError::Null { entity: entity() }),
            (ValueType::Integer, Value::Integer(value)) => Ok(Self(Key::Integer(value))),
            (ValueType::Text, Value::Text(value)) => Ok(Self(Key::Text(value))),
            (ValueType::Bytes, Value::Bytes(value)) => Ok(Self(Key::Bytes(value))),
            (_, value) => Err(EntityKeyError::TypeMismatch {
                entity: entity(),
                expected,
                found: value.value_type(),
            }),
        }
    }
}

/// N'affiche que le type : une clé donnée par l'application peut être une donnée
/// personnelle.
impl fmt::Debug for EntityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r#type = match self.0 {
            Key::Integer(_) => ValueType::Integer,
            Key::Text(_) => ValueType::Text,
            Key::Bytes(_) => ValueType::Bytes,
        };
        write!(f, "EntityKey({type})")
    }
}

/// Valeur refusée comme clé d'une entité ; elle n'est pas reprise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityKeyError {
    /// L'entité n'a pas de clé.
    Mapping(MappingException),
    /// La valeur est nulle.
    Null { entity: String },
    /// La valeur n'est pas du type déclaré.
    TypeMismatch {
        entity: String,
        expected: ValueType,
        found: ValueType,
    },
}

impl EntityKeyError {
    /// Cas du catalogue ; sa clé est stable.
    pub fn message(&self) -> ErrorMessage {
        match self {
            Self::Mapping(error) => error.message(),
            Self::Null { .. } => ErrorMessage::KeyNull,
            Self::TypeMismatch { .. } => ErrorMessage::KeyTypeMismatch,
        }
    }
}

impl fmt::Display for EntityKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mapping(error) => error.fmt(f),
            Self::Null { entity } => self.message().write(f, &[entity]),
            Self::TypeMismatch {
                entity,
                expected,
                found,
            } => self.message().write(f, &[entity, found, expected]),
        }
    }
}

impl std::error::Error for EntityKeyError {}

impl From<MappingException> for EntityKeyError {
    fn from(error: MappingException) -> Self {
        Self::Mapping(error)
    }
}
