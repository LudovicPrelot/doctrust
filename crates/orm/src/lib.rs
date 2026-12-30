//! Miroir Rust de doctrine/orm (docs/compatibilite-php.md § K1.2).
//!
//! Chaque module calqué garde le chemin relatif, la casse et le nom de base de sa
//! source PHP et il est déclaré par `#[path]`. `#[allow(non_snake_case)]` est posé sur
//! le module calqué et s’hérite de tout son contenu : le compilateur n’y signale donc
//! pas un ajout du projet écrit en camelCase. Ce `lib.rs` est de l’infrastructure de
//! build.

#[allow(non_snake_case)]
#[path = "EntityManager.rs"]
pub mod EntityManager;

#[allow(non_snake_case)]
pub mod Internal {
    pub mod Hydration {
        // lib.rs est un fichier mod-rs : le chemin se résout dans src/Internal/Hydration/.
        #[path = "ObjectHydrator.rs"]
        pub mod ObjectHydrator;
    }
}

#[allow(non_snake_case)]
pub mod Mapping {
    // lib.rs est un fichier mod-rs : les chemins se résolvent dans src/Mapping/.
    #[path = "AssociationMapping.rs"]
    pub mod AssociationMapping;
    #[path = "ClassMetadata.rs"]
    pub mod ClassMetadata;
    #[path = "ClassMetadataFactory.rs"]
    pub mod ClassMetadataFactory;
    #[path = "FieldMapping.rs"]
    pub mod FieldMapping;
    #[path = "JoinColumnMapping.rs"]
    pub mod JoinColumnMapping;
    #[path = "ManyToOneAssociationMapping.rs"]
    pub mod ManyToOneAssociationMapping;
    #[path = "MappingException.rs"]
    pub mod MappingException;
    #[path = "OneToManyAssociationMapping.rs"]
    pub mod OneToManyAssociationMapping;
}

#[allow(non_snake_case)]
pub mod Tools {
    // lib.rs est un fichier mod-rs : le chemin se résout dans src/Tools/.
    #[path = "SchemaValidator.rs"]
    pub mod SchemaValidator;
}

pub mod entity_key;
pub mod mapping_config;
pub mod mapping_errors;
pub mod message;

pub use entity_key::{EntityKey, EntityKeyError};
pub use mapping_config::MappingConfigError;
pub use mapping_errors::{MappingErrors, MAX_ERRORS};
pub use message::ErrorMessage;
