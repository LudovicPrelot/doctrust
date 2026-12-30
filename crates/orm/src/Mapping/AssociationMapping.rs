//! Miroir de `src/Mapping/AssociationMapping.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` (docs/moteur-rust.md § R4.1).
//! La classe abstraite de Doctrine devient une énumération de ses deux formes portées :
//! `ManyToOne`, toujours propriétaire, et `OneToMany`, toujours inverse.
//!
//! `OneToOne`, `ManyToMany`, les cascades, la suppression des orphelins et la relation
//! qui sert de clé ne se déclarent pas (C7.1). Le mode de chargement se choisit par
//! requête (R4.3).

use crate::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use crate::Mapping::OneToManyAssociationMapping::OneToManyAssociationMapping;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/AssociationMapping.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Relation déclarée par une entité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssociationMapping {
    ManyToOne(ManyToOneAssociationMapping),
    OneToMany(OneToManyAssociationMapping),
}

impl AssociationMapping {
    /// Nom de la relation dans l'entité.
    pub fn fieldName(&self) -> &str {
        match self {
            Self::ManyToOne(mapping) => &mapping.fieldName,
            Self::OneToMany(mapping) => &mapping.fieldName,
        }
    }

    /// Nom de l'entité visée.
    pub fn targetEntity(&self) -> &str {
        match self {
            Self::ManyToOne(mapping) => &mapping.targetEntity,
            Self::OneToMany(mapping) => &mapping.targetEntity,
        }
    }
}
