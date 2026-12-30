//! Miroir de `src/Mapping/MappingException.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les erreurs que le
//! mapping du moteur sait produire (docs/moteur-rust.md § R4.1). Un constructeur statique
//! de Doctrine devient une variante du même nom, et son texte vient du catalogue de
//! l'ORM (`orm.mapping.*`).
//!
//! Variantes propres au projet :
//! - `InvalidEntityName`, `InvalidTableName`, `InvalidFieldName`, `InvalidColumnName` et
//!   `UnsupportedType` : Doctrine ne contrôle pas la forme d'un nom, et un type inconnu n'y
//!   échoue qu'à sa première utilisation ;
//! - `CompositeIdentifier`, `NullableIdentifier`, `InvalidIdentifierType`,
//!   `InvalidGeneratedIdentifierType` et `IdentifierNotInsertable` : Doctrine accepte une
//!   clé composite ; à la déclaration, il ne contrôle ni la nullité, ni le type d'une clé,
//!   ni son exclusion des insertions ;
//! - `InvalidAssociationProperty` et `ColumnWrittenTwice` : Doctrine ne contrôle ni la forme
//!   des noms d'une relation, ni le partage de sa colonne ;
//! - `DuplicateOrderBy` : chez Doctrine, le dernier sens d'un champ répété l'emporte ;
//! - `DuplicateEntity` : une classe PHP n'existe qu'une fois ;
//! - `InvalidReferencedColumn`, `InvalidMappedBy`, `InvalidInversedBy` et `InvalidOrderBy` :
//!   chez Doctrine, des textes que rend `SchemaValidator`. Un tri faux y lève aussi une
//!   autre exception, à la lecture de la collection.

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
    /// Champ ou relation sans nom.
    MissingFieldName { entity: String },
    /// Nom de champ ou de relation trop long ou avec un caractère de contrôle.
    InvalidFieldName { entity: String },
    /// Nom mal formé pour la colonne d'un champ ou d'une relation.
    InvalidColumnName { entity: String, field: String },
    /// Nom déjà pris par un champ ou une relation de l'entité.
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
    /// Entité sans clé primaire.
    IdentifierRequired { entity: String },
    /// Seconde clé `field`, alors que `other` est déjà la clé.
    CompositeIdentifier {
        entity: String,
        field: String,
        other: String,
    },
    /// Clé qui accepte `NULL`.
    NullableIdentifier { entity: String, field: String },
    /// Clé ni entière, ni textuelle, ni en octets.
    InvalidIdentifierType {
        entity: String,
        field: String,
        r#type: ValueType,
    },
    /// Clé générée par la base, mais pas entière.
    InvalidGeneratedIdentifierType {
        entity: String,
        field: String,
        r#type: ValueType,
    },
    /// Clé donnée par l'application, mais exclue des insertions.
    IdentifierNotInsertable { entity: String, field: String },
    /// Propriété `property` d'une relation, qui ne contient pas un nom bien formé.
    InvalidAssociationProperty {
        entity: String,
        field: String,
        property: &'static str,
    },
    /// Collection triée plusieurs fois par `sort`.
    DuplicateOrderBy {
        entity: String,
        field: String,
        sort: String,
    },
    /// Colonne de la relation `association`, que le champ `field` écrit aussi.
    ColumnWrittenTwice {
        entity: String,
        column: String,
        field: String,
        association: String,
    },
    /// Deux entités du même nom dans un registre.
    DuplicateEntity { entity: String },
    /// Relation vers une entité `target` absente du registre.
    InvalidTargetEntityClass {
        entity: String,
        field: String,
        target: String,
    },
    /// Colonne visée `column`, qui n'est pas la clé `key` de l'entité `target`.
    InvalidReferencedColumn {
        entity: String,
        field: String,
        column: String,
        target: String,
        key: String,
    },
    /// Collection dont `mappedBy` ne désigne pas la relation propriétaire correspondante.
    InvalidMappedBy {
        entity: String,
        field: String,
        target: String,
        mappedBy: String,
    },
    /// Relation dont `inversedBy` ne désigne pas la collection correspondante.
    InvalidInversedBy {
        entity: String,
        field: String,
        target: String,
        inversedBy: String,
    },
    /// Collection triée par `sort`, qui n'a pas de colonne dans l'entité `target`.
    InvalidOrderBy {
        entity: String,
        field: String,
        target: String,
        sort: String,
    },
    /// Entité demandée à un registre qui ne la connaît pas.
    ClassIsNotAValidEntityOrMappedSuperClass { entity: String },
    /// Clé demandée à une entité qui n'en a pas.
    NoIdDefined { entity: String },
    /// Aucun champ, ou aucune relation, de ce nom dans l'entité.
    MappingNotFound { entity: String, field: String },
    /// Aucun champ ni relation pour cette colonne dans l'entité.
    NoFieldNameFoundForColumn { entity: String, column: String },
    /// Colonne de jointure demandée à une collection, ou à une relation inconnue.
    NoSingleAssociationJoinColumnFound { entity: String, field: String },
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
            Self::IdentifierRequired { entity } => {
                (M::MappingIdentifierRequired, vec![shown(entity)])
            }
            Self::CompositeIdentifier {
                entity,
                field,
                other,
            } => (
                M::MappingCompositeIdentifier,
                vec![shown(entity), shown(field), shown(other)],
            ),
            Self::NullableIdentifier { entity, field } => (
                M::MappingNullableIdentifier,
                vec![shown(entity), shown(field)],
            ),
            Self::InvalidIdentifierType {
                entity,
                field,
                r#type,
            } => (
                M::MappingInvalidIdentifierType,
                vec![shown(entity), shown(field), r#type.to_string()],
            ),
            Self::InvalidGeneratedIdentifierType {
                entity,
                field,
                r#type,
            } => (
                M::MappingInvalidGeneratedIdentifierType,
                vec![shown(entity), shown(field), r#type.to_string()],
            ),
            Self::IdentifierNotInsertable { entity, field } => (
                M::MappingIdentifierNotInsertable,
                vec![shown(entity), shown(field)],
            ),
            Self::InvalidAssociationProperty {
                entity,
                field,
                property,
            } => (
                M::MappingInvalidAssociationProperty,
                vec![shown(entity), shown(field), (*property).to_owned()],
            ),
            Self::DuplicateOrderBy {
                entity,
                field,
                sort,
            } => (
                M::MappingDuplicateOrderBy,
                vec![shown(entity), shown(field), shown(sort)],
            ),
            Self::ColumnWrittenTwice {
                entity,
                column,
                field,
                association,
            } => (
                M::MappingColumnWrittenTwice,
                vec![
                    shown(entity),
                    shown(column),
                    shown(field),
                    shown(association),
                ],
            ),
            Self::NoSingleAssociationJoinColumnFound { entity, field } => (
                M::MappingNoSingleAssociationJoinColumnFound,
                vec![shown(entity), shown(field)],
            ),
            Self::DuplicateEntity { entity } => (M::MappingDuplicateEntity, vec![shown(entity)]),
            Self::InvalidTargetEntityClass {
                entity,
                field,
                target,
            } => (
                M::MappingInvalidTargetEntityClass,
                vec![shown(entity), shown(field), shown(target)],
            ),
            Self::InvalidReferencedColumn {
                entity,
                field,
                column,
                target,
                key,
            } => (
                M::MappingInvalidReferencedColumn,
                vec![
                    shown(entity),
                    shown(field),
                    shown(key),
                    shown(target),
                    shown(column),
                ],
            ),
            Self::InvalidMappedBy {
                entity,
                field,
                target,
                mappedBy,
            } => (
                M::MappingInvalidMappedBy,
                vec![
                    shown(entity),
                    shown(field),
                    shown(mappedBy),
                    shown(target),
                    shown(entity),
                    shown(field),
                ],
            ),
            Self::InvalidInversedBy {
                entity,
                field,
                target,
                inversedBy,
            } => (
                M::MappingInvalidInversedBy,
                vec![
                    shown(entity),
                    shown(field),
                    shown(inversedBy),
                    shown(target),
                    shown(entity),
                    shown(field),
                ],
            ),
            Self::InvalidOrderBy {
                entity,
                field,
                target,
                sort,
            } => (
                M::MappingInvalidOrderBy,
                vec![shown(entity), shown(field), shown(sort), shown(target)],
            ),
            Self::ClassIsNotAValidEntityOrMappedSuperClass { entity } => (
                M::MappingClassIsNotAValidEntityOrMappedSuperClass,
                vec![shown(entity)],
            ),
            Self::NoIdDefined { entity } => (M::MappingNoIdDefined, vec![shown(entity)]),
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
