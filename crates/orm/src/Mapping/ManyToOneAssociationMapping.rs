//! Miroir de `src/Mapping/ManyToOneAssociationMapping.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les propriétés que le
//! moteur utilise (docs/moteur-rust.md § R4.1) : `fieldName`, `targetEntity`, `inversedBy`
//! et la colonne de jointure. Doctrine garde une liste, `joinColumns`, pour viser une clé
//! composite ; une seule colonne est possible ici, `joinColumn`.

use crate::Mapping::JoinColumnMapping::JoinColumnMapping;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/ManyToOneAssociationMapping.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Relation propriétaire : plusieurs entités peuvent viser la même.
///
/// ```
/// use doctrust_orm::Mapping::JoinColumnMapping::JoinColumnMapping;
/// use doctrust_orm::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
///
/// // Une commande a toujours un client.
/// let customer = ManyToOneAssociationMapping {
///     inversedBy: Some("orders".into()),
///     ..ManyToOneAssociationMapping::new(
///         "customer",
///         "Customer",
///         JoinColumnMapping {
///             nullable: false,
///             ..JoinColumnMapping::new("customer_id", "id")
///         },
///     )
/// };
/// assert!(!customer.joinColumn.nullable);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManyToOneAssociationMapping {
    /// Nom de la relation dans l'entité.
    pub fieldName: String,
    /// Nom de l'entité visée.
    pub targetEntity: String,
    /// Colonne qui porte la clé de l'entité visée.
    pub joinColumn: JoinColumnMapping,
    /// Collection de l'entité visée qui rend cette relation dans l'autre sens.
    pub inversedBy: Option<String>,
}

impl ManyToOneAssociationMapping {
    /// Relation sans côté inverse.
    pub fn new(fieldName: &str, targetEntity: &str, joinColumn: JoinColumnMapping) -> Self {
        Self {
            fieldName: fieldName.to_owned(),
            targetEntity: targetEntity.to_owned(),
            joinColumn,
            inversedBy: None,
        }
    }
}
