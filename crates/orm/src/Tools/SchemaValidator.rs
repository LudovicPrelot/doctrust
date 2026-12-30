//! Miroir de `src/Tools/SchemaValidator.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour `validateClass` et les
//! relations que le moteur sait déclarer (docs/moteur-rust.md § R4.1). La comparaison du
//! mapping avec la base n'est pas portée (C7.1).
//!
//! Écarts assumés :
//! - Doctrine ne lance `validateClass` que par la commande `orm:validate-schema` et par le
//!   profileur de son bundle Symfony ; le registre (`ClassMetadataFactory`) la lance à sa
//!   construction et refuse le mapping ;
//! - un `inversedBy` absent est accepté, comme à l'exécution chez Doctrine ; la relation que
//!   désigne `mappedBy` doit alors tout de même viser l'entité, ce que Doctrine ne vérifie
//!   que par `inversedBy` ;
//! - une entité visée inconnue n'arrête pas le contrôle des relations suivantes.

use crate::mapping_errors::MappingErrors;
use crate::Mapping::AssociationMapping::AssociationMapping;
use crate::Mapping::ClassMetadata::ClassMetadata;
use crate::Mapping::ClassMetadataFactory::ClassMetadataFactory;
use crate::Mapping::MappingException::MappingException;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Tools/SchemaValidator.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Contrôle les relations de `class` avec les autres entités du registre.
pub(crate) fn validateClass(
    registry: &ClassMetadataFactory,
    class: &ClassMetadata,
    errors: &mut MappingErrors,
) {
    for association in class.getAssociationMappings() {
        // Noms que reprennent toutes les erreurs de cette relation.
        let names = || {
            (
                class.getName().to_owned(),
                association.fieldName().to_owned(),
                association.targetEntity().to_owned(),
            )
        };
        let Ok(metadata) = registry.getMetadataFor(association.targetEntity()) else {
            let (entity, field, target) = names();
            errors.push(MappingException::InvalidTargetEntityClass {
                entity,
                field,
                target,
            });
            continue;
        };
        match association {
            AssociationMapping::ManyToOne(owning) => {
                let column = &owning.joinColumn.referencedColumnName;
                match metadata.getSingleIdentifierColumnName() {
                    Ok(key) if key.as_str() != column => {
                        let (entity, field, target) = names();
                        errors.push(MappingException::InvalidReferencedColumn {
                            entity,
                            field,
                            column: column.clone(),
                            target,
                            key: key.as_str().to_owned(),
                        });
                    }
                    // Une entité visée sans clé a sa propre erreur.
                    _ => {}
                }
                if let Some(name) = &owning.inversedBy {
                    let answers = matches!(
                        metadata.getAssociationMapping(name),
                        Ok(AssociationMapping::OneToMany(inverse))
                            if inverse.targetEntity == class.getName()
                                && inverse.mappedBy == owning.fieldName
                    );
                    if !answers {
                        let (entity, field, target) = names();
                        errors.push(MappingException::InvalidInversedBy {
                            entity,
                            field,
                            target,
                            inversedBy: name.clone(),
                        });
                    }
                }
            }
            AssociationMapping::OneToMany(inverse) => {
                let answers = matches!(
                    metadata.getAssociationMapping(&inverse.mappedBy),
                    Ok(AssociationMapping::ManyToOne(owning))
                        if owning.targetEntity == class.getName()
                            && owning
                                .inversedBy
                                .as_ref()
                                .is_none_or(|name| *name == inverse.fieldName)
                );
                if !answers {
                    let (entity, field, target) = names();
                    errors.push(MappingException::InvalidMappedBy {
                        entity,
                        field,
                        target,
                        mappedBy: inverse.mappedBy.clone(),
                    });
                }
                for (name, _) in &inverse.orderBy {
                    let has_column = metadata.hasField(name)
                        || metadata.getSingleAssociationJoinColumnName(name).is_ok();
                    if !has_column {
                        let (entity, field, target) = names();
                        errors.push(MappingException::InvalidOrderBy {
                            entity,
                            field,
                            target,
                            sort: name.clone(),
                        });
                    }
                }
            }
        }
    }
}
