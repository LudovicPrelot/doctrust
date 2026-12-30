//! Miroir de `src/Mapping/FieldMapping.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les propriétés que le
//! moteur utilise (docs/moteur-rust.md § R4.1) : `type`, `fieldName`, `columnName`, `id`,
//! `nullable`, `notInsertable` et `notUpdatable`. La précision et l'échelle d'un décimal
//! font partie de son type. La longueur, l'index, l'unicité et la définition SQL d'une
//! colonne servent à créer le schéma et ne sont pas portés (C7.1).

use doctrust_dbal::ValueType;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/FieldMapping.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Déclaration d'un champ et de sa colonne, contrôlée par `ClassMetadata::mapField`.
///
/// Un réglage s'écrit par sa propriété :
///
/// ```
/// use doctrust_dbal::ValueType;
/// use doctrust_orm::Mapping::FieldMapping::FieldMapping;
///
/// let note = FieldMapping {
///     nullable: true,
///     ..FieldMapping::new(ValueType::Text, "note", "note")
/// };
/// assert!(note.nullable && !note.notUpdatable);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldMapping {
    /// Type de la colonne, dans la matrice des valeurs du DBAL (§ R2.1).
    pub r#type: ValueType,
    /// Nom du champ dans l'entité.
    pub fieldName: String,
    /// Nom de la colonne.
    pub columnName: String,
    /// Le champ est la clé primaire de l'entité.
    pub id: bool,
    /// La colonne accepte `NULL` ; non par défaut.
    pub nullable: bool,
    /// Le champ est absent des insertions.
    pub notInsertable: bool,
    /// Le champ est absent des mises à jour.
    pub notUpdatable: bool,
}

impl FieldMapping {
    /// Champ ordinaire, non nul, inséré et mis à jour.
    pub fn new(r#type: ValueType, fieldName: &str, columnName: &str) -> Self {
        Self {
            r#type,
            fieldName: fieldName.to_owned(),
            columnName: columnName.to_owned(),
            id: false,
            nullable: false,
            notInsertable: false,
            notUpdatable: false,
        }
    }

    /// Le champ ne fait que lire sa colonne. Ce n'est jamais le cas de la clé, que
    /// l'application ou la base écrit.
    pub(crate) fn is_read_only(&self) -> bool {
        self.notInsertable && self.notUpdatable && !self.id
    }
}
