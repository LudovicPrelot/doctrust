//! Miroir de `src/Mapping/OneToManyAssociationMapping.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les propriétés que le
//! moteur utilise (docs/moteur-rust.md § R4.1) : `fieldName`, `targetEntity`, `mappedBy`
//! et `orderBy`. `mappedBy` se donne à la construction : une collection sans côté
//! propriétaire n'est pas représentable. `indexBy` n'est pas porté.

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/OneToManyAssociationMapping.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Sens d'un tri, d'après l'énumération `SortDirection` de PHP 8.6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// Collection : côté inverse d'une relation `ManyToOne` de l'entité visée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneToManyAssociationMapping {
    /// Nom de la collection dans l'entité.
    pub fieldName: String,
    /// Nom de l'entité visée.
    pub targetEntity: String,
    /// Relation propriétaire, dans l'entité visée.
    pub mappedBy: String,
    /// Tri de la collection, par champs ou relations propriétaires de l'entité visée.
    pub orderBy: Vec<(String, SortDirection)>,
}

impl OneToManyAssociationMapping {
    /// Collection sans tri.
    pub fn new(fieldName: &str, targetEntity: &str, mappedBy: &str) -> Self {
        Self {
            fieldName: fieldName.to_owned(),
            targetEntity: targetEntity.to_owned(),
            mappedBy: mappedBy.to_owned(),
            orderBy: Vec::new(),
        }
    }
}
