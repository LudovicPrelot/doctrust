//! Miroir de `src/Mapping/ClassMetadataFactory.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour le registre des
//! métadonnées (docs/moteur-rust.md § R4.1) : `getOwningSide`, et `getMetadataFor` et
//! `getAllMetadata`, que Doctrine hérite de `doctrine/persistence`.
//!
//! Écarts assumés :
//! - toutes les entités se donnent à la construction, là où Doctrine les charge une à une,
//!   à la demande, par un pilote et un cache ;
//! - la construction contrôle toutes les relations entre les entités (`SchemaValidator`) et
//!   rend toutes les erreurs ensemble ; au chargement, Doctrine vérifie seulement que la
//!   classe visée existe ;
//! - le registre ne change plus ensuite : une métadonnée de Doctrine reste modifiable, et
//!   `setMetadataFor` la remplace.

use crate::mapping_errors::MappingErrors;
use crate::Mapping::AssociationMapping::AssociationMapping;
use crate::Mapping::ClassMetadata::ClassMetadata;
use crate::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use crate::Mapping::MappingException::MappingException;
use crate::Tools::SchemaValidator::validateClass;
use std::collections::hash_map::Entry;
use std::collections::HashMap;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/ClassMetadataFactory.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Registre des entités : contrôlé à sa construction, il ne change plus et se partage entre
/// des fils d'exécution.
///
/// ```
/// use doctrust_dbal::ValueType;
/// use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
/// use doctrust_orm::Mapping::ClassMetadataFactory::ClassMetadataFactory;
/// use doctrust_orm::Mapping::FieldMapping::FieldMapping;
///
/// let mut customer = ClassMetadata::new("Customer", "customer")?;
/// customer.mapField(FieldMapping {
///     id: true,
///     ..FieldMapping::new(ValueType::Integer, "id", "id")
/// })?;
/// let registry = ClassMetadataFactory::new(vec![customer])?;
/// assert_eq!(registry.getMetadataFor("Customer")?.getFieldNames(), ["id"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Même son propriétaire ne peut plus y modifier une entité :
///
/// ```compile_fail,E0596
/// use doctrust_orm::Mapping::ClassMetadataFactory::ClassMetadataFactory;
/// use doctrust_orm::Mapping::FieldMapping::FieldMapping;
///
/// fn change(registry: &mut ClassMetadataFactory, note: FieldMapping) {
///     registry.getMetadataFor("Customer").unwrap().mapField(note).unwrap();
/// }
/// ```
#[derive(Debug)]
pub struct ClassMetadataFactory {
    /// Dans l'ordre de leur déclaration.
    entities: Vec<ClassMetadata>,
    /// Position de chaque entité, par son nom.
    positions: HashMap<String, usize>,
}

impl ClassMetadataFactory {
    /// Registre de ces entités, ou les erreurs de leur mapping : les entités en double, puis
    /// celles de chaque entité, dans l'ordre de leur déclaration. Seule la première
    /// déclaration d'une entité en double est contrôlée.
    pub fn new(entities: Vec<ClassMetadata>) -> Result<Self, MappingErrors> {
        let mut errors = MappingErrors::new();
        let mut registry = Self {
            entities: Vec::with_capacity(entities.len()),
            positions: HashMap::with_capacity(entities.len()),
        };
        for class in entities {
            match registry.positions.entry(class.getName().to_owned()) {
                Entry::Vacant(position) => {
                    position.insert(registry.entities.len());
                    registry.entities.push(class);
                }
                Entry::Occupied(taken) => errors.push(MappingException::DuplicateEntity {
                    entity: taken.key().clone(),
                }),
            }
        }
        for class in &registry.entities {
            if let Err(error) = class.validateIdentifier() {
                errors.push(error);
            }
            validateClass(&registry, class, &mut errors);
        }
        if errors.total() == 0 {
            Ok(registry)
        } else {
            Err(errors)
        }
    }

    pub fn getMetadataFor(&self, className: &str) -> Result<&ClassMetadata, MappingException> {
        match self.positions.get(className) {
            Some(&position) => Ok(&self.entities[position]),
            None => Err(MappingException::ClassIsNotAValidEntityOrMappedSuperClass {
                entity: className.to_owned(),
            }),
        }
    }

    /// Toutes les entités, dans l'ordre de leur déclaration.
    pub fn getAllMetadata(&self) -> &[ClassMetadata] {
        &self.entities
    }

    /// Côté propriétaire d'une relation : elle-même, ou celle que désigne `mappedBy`.
    ///
    /// Il existe toujours pour une relation du registre.
    pub fn getOwningSide<'a>(
        &'a self,
        maybeOwningSide: &'a AssociationMapping,
    ) -> Result<&'a ManyToOneAssociationMapping, MappingException> {
        let inverse = match maybeOwningSide {
            AssociationMapping::ManyToOne(owning) => return Ok(owning),
            AssociationMapping::OneToMany(inverse) => inverse,
        };
        let target = self.getMetadataFor(&inverse.targetEntity)?;
        match target.getAssociationMapping(&inverse.mappedBy) {
            Ok(AssociationMapping::ManyToOne(owning)) => Ok(owning),
            _ => Err(MappingException::NoSingleAssociationJoinColumnFound {
                entity: inverse.targetEntity.clone(),
                field: inverse.mappedBy.clone(),
            }),
        }
    }
}
