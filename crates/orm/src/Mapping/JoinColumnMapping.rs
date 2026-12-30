//! Miroir de `src/Mapping/JoinColumnMapping.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour les propriétés que le
//! moteur utilise (docs/moteur-rust.md § R4.1) : `name`, `referencedColumnName` et
//! `nullable`. `onDelete`, que Doctrine lit pour ordonner les suppressions, attend R4.4.
//! Les autres propriétés de la contrainte servent à créer le schéma (C7.1).

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/JoinColumnMapping.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Colonne de jointure, portée par le côté propriétaire d'une relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinColumnMapping {
    /// Nom de la colonne, dans la table de l'entité.
    pub name: String,
    /// Nom de la colonne visée, dans la table de l'entité cible.
    pub referencedColumnName: String,
    /// La relation est facultative.
    pub nullable: bool,
}

impl JoinColumnMapping {
    /// Colonne d'une relation facultative : comme chez Doctrine, et à l'inverse d'un champ,
    /// elle accepte `NULL` par défaut.
    pub fn new(name: &str, referencedColumnName: &str) -> Self {
        Self {
            name: name.to_owned(),
            referencedColumnName: referencedColumnName.to_owned(),
            nullable: true,
        }
    }
}
