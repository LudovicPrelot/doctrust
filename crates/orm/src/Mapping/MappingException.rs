//! Miroir de `src/Mapping/MappingException.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les erreurs que le
//! mapping du moteur sait produire (docs/moteur-rust.md § R4.1). Un constructeur statique
//! de Doctrine devient une variante du même nom, et son texte vient du catalogue de
//! l'ORM (`orm.mapping.*`).
//!
//! Variantes propres au projet : `InvalidEntityName`, `InvalidTableName`,
//! `InvalidFieldName`, `InvalidColumnName` et `UnsupportedType`. Doctrine ne contrôle pas
//! la forme d'un nom, et un type inconnu n'y échoue qu'à sa première utilisation.

use crate::message::ErrorMessage;
use crate::Mapping::ClassMetadata::{is_forbidden, MAX_NAME_BYTES};
use doctrust_dbal::ValueType;
use std::fmt;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/MappingException.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Mapping refusé, ou élément demandé absent d'un mapping.
///
/// Un nom refusé pour sa forme n'est pas repris.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingException {
    /// Nom d'entité vide, trop long ou avec un caractère de contrôle.
    InvalidEntityName,
    /// Nom de table ou de schéma mal formé.
    InvalidTableName { entity: String },
    /// Champ déclaré sans nom.
    MissingFieldName { entity: String },
    /// Nom de champ trop long ou avec un caractère de contrôle.
    InvalidFieldName { entity: String },
    /// Nom de colonne mal formé.
    InvalidColumnName { entity: String, field: String },
    /// Champ déclaré deux fois.
    DuplicateFieldMapping { entity: String, field: String },
    /// Colonne de `field` déjà prise par `other`, casse ASCII ignorée.
    DuplicateColumnName {
        entity: String,
        column: String,
        field: String,
        other: String,
    },
    /// Type absent de la matrice des valeurs.
    UnsupportedType {
        entity: String,
        field: String,
        r#type: ValueType,
    },
    /// Aucun champ de ce nom dans l'entité.
    MappingNotFound { entity: String, field: String },
    /// Aucun champ pour cette colonne dans l'entité.
    NoFieldNameFoundForColumn { entity: String, column: String },
}

impl MappingException {
    /// Cas du catalogue ; sa clé est stable.
    pub fn message(&self) -> ErrorMessage {
        self.describe().0
    }

    /// Message et ses paramètres, dans l'ordre du gabarit.
    fn describe(&self) -> (ErrorMessage, Vec<String>) {
        use ErrorMessage as M;
        match self {
            Self::InvalidEntityName => (M::MappingInvalidEntityName, vec![]),
            Self::InvalidTableName { entity } => (M::MappingInvalidTableName, vec![shown(entity)]),
            Self::MissingFieldName { entity } => (M::MappingMissingFieldName, vec![shown(entity)]),
            Self::InvalidFieldName { entity } => (M::MappingInvalidFieldName, vec![shown(entity)]),
            Self::InvalidColumnName { entity, field } => (
                M::MappingInvalidColumnName,
                vec![shown(entity), shown(field)],
            ),
            Self::DuplicateFieldMapping { entity, field } => (
                M::MappingDuplicateFieldMapping,
                vec![shown(entity), shown(field)],
            ),
            Self::DuplicateColumnName {
                entity,
                column,
                field,
                other,
            } => (
                M::MappingDuplicateColumnName,
                vec![shown(entity), shown(column), shown(field), shown(other)],
            ),
            Self::UnsupportedType {
                entity,
                field,
                r#type,
            } => (
                M::MappingUnsupportedType,
                vec![shown(entity), shown(field), r#type.to_string()],
            ),
            Self::MappingNotFound { entity, field } => {
                (M::MappingNotFound, vec![shown(entity), shown(field)])
            }
            Self::NoFieldNameFoundForColumn { entity, column } => (
                M::MappingNoFieldNameFoundForColumn,
                vec![shown(entity), shown(column)],
            ),
        }
    }
}

/// Nom repris dans un message : borné, un caractère refusé dans un nom remplacé par
/// `U+FFFD`. Un nom déclaré passe tel quel ; un nom demandé par l'appelant n'a pas été
/// contrôlé.
fn shown(name: &str) -> String {
    name.chars()
        .take(MAX_NAME_BYTES)
        .map(|c| if is_forbidden(c) { '\u{fffd}' } else { c })
        .collect()
}

impl fmt::Display for MappingException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (message, params) = self.describe();
        let params: Vec<&dyn fmt::Display> = params.iter().map(|p| p as _).collect();
        message.write(f, &params)
    }
}

impl std::error::Error for MappingException {}
