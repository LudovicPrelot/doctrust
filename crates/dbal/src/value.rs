//! Modèle des valeurs échangées avec un pilote (docs/moteur-rust.md § R2.1).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json` : il n'est le miroir d'aucune source Doctrine.
//!
//! Chaque valeur porte son type. Un `NULL` porte le type attendu, que le moteur ne sait
//! pas toujours inférer (PostgreSQL pour un paramètre seul) : un `NULL` sans type n'est
//! pas constructible.

use std::fmt;

/// Type attendu d'une valeur, d'un paramètre ou d'une colonne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueType {
    /// Booléen.
    Boolean,
    /// Entier signé de 64 bits.
    Integer,
    /// Flottant de 64 bits.
    Float,
    /// Texte UTF-8.
    Text,
    /// Suite d'octets.
    Bytes,
}

impl fmt::Display for ValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Famille de moteur dont le pilote fixe la matrice des conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Driver {
    Sqlite,
    Postgres,
}

impl fmt::Display for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Driver::Sqlite => "SQLite",
            Driver::Postgres => "PostgreSQL",
        })
    }
}

/// Valeur liée à un paramètre ou lue dans une colonne.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `NULL` du type attendu.
    Null(ValueType),
    Boolean(bool),
    Integer(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Value {
    /// Type de la valeur ; pour un `NULL`, le type attendu qu'il porte.
    pub fn value_type(&self) -> ValueType {
        match self {
            Value::Null(value_type) => *value_type,
            Value::Boolean(_) => ValueType::Boolean,
            Value::Integer(_) => ValueType::Integer,
            Value::Float(_) => ValueType::Float,
            Value::Text(_) => ValueType::Text,
            Value::Bytes(_) => ValueType::Bytes,
        }
    }

    /// Vrai pour un `NULL`, faux pour toute autre valeur, texte ou octets vides compris.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null(_))
    }
}

/// Type Rust qui se convertit en [`Value`] d'un type connu : `None` en devient le
/// `NULL` typé.
pub trait Typed: Into<Value> {
    /// Type attendu des valeurs de ce type Rust.
    const VALUE_TYPE: ValueType;
}

macro_rules! typed {
    ($($rust:ty => $variant:ident),* $(,)?) => {$(
        impl From<$rust> for Value {
            fn from(value: $rust) -> Self {
                Value::$variant(value.into())
            }
        }

        impl Typed for $rust {
            const VALUE_TYPE: ValueType = ValueType::$variant;
        }
    )*};
}

typed! {
    bool => Boolean,
    i64 => Integer,
    f64 => Float,
    String => Text,
    &str => Text,
    Vec<u8> => Bytes,
    &[u8] => Bytes,
}

impl<T: Typed> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Value::Null(T::VALUE_TYPE), Into::into)
    }
}
