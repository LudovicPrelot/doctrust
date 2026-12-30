//! K1.2.a : chaque fichier miroir de doctrine/orm garde le chemin relatif, la casse
//! et le nom de base de sa source, et sa cible est celle de `file-map.json`.

#[path = "../../support/file_map.rs"]
mod file_map;

use file_map::{assert_mirror, rust_target};
use std::path::Path;

#[test]
fn entity_manager_mirrors_src_entity_manager_php() {
    use doctrust_orm::EntityManager as m;
    assert_mirror(
        "doctrine/orm",
        "src/EntityManager.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/EntityManager.rs",
        "doctrust_orm::EntityManager",
    );
}

#[test]
fn object_hydrator_mirrors_its_nested_internal_path() {
    use doctrust_orm::Internal::Hydration::ObjectHydrator as m;
    assert_mirror(
        "doctrine/orm",
        "src/Internal/Hydration/ObjectHydrator.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Internal/Hydration/ObjectHydrator.rs",
        "doctrust_orm::Internal::Hydration::ObjectHydrator",
    );
}

#[test]
fn class_metadata_mirrors_its_mapping_path() {
    use doctrust_orm::Mapping::ClassMetadata as m;
    assert_mirror(
        "doctrine/orm",
        "src/Mapping/ClassMetadata.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Mapping/ClassMetadata.rs",
        "doctrust_orm::Mapping::ClassMetadata",
    );
}

#[test]
fn field_mapping_mirrors_its_mapping_path() {
    use doctrust_orm::Mapping::FieldMapping as m;
    assert_mirror(
        "doctrine/orm",
        "src/Mapping/FieldMapping.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Mapping/FieldMapping.rs",
        "doctrust_orm::Mapping::FieldMapping",
    );
}

#[test]
fn the_association_mappings_mirror_their_mapping_path() {
    use doctrust_orm::Mapping as m;
    let mirrors = [
        (
            "AssociationMapping",
            m::AssociationMapping::SOURCE,
            m::AssociationMapping::MIRROR_FILE,
            m::AssociationMapping::MIRROR_MODULE,
        ),
        (
            "JoinColumnMapping",
            m::JoinColumnMapping::SOURCE,
            m::JoinColumnMapping::MIRROR_FILE,
            m::JoinColumnMapping::MIRROR_MODULE,
        ),
        (
            "ManyToOneAssociationMapping",
            m::ManyToOneAssociationMapping::SOURCE,
            m::ManyToOneAssociationMapping::MIRROR_FILE,
            m::ManyToOneAssociationMapping::MIRROR_MODULE,
        ),
        (
            "OneToManyAssociationMapping",
            m::OneToManyAssociationMapping::SOURCE,
            m::OneToManyAssociationMapping::MIRROR_FILE,
            m::OneToManyAssociationMapping::MIRROR_MODULE,
        ),
    ];
    for (name, source, file, module) in mirrors {
        assert_mirror(
            "doctrine/orm",
            &format!("src/Mapping/{name}.php"),
            (source, file, module),
            &format!("crates/orm/src/Mapping/{name}.rs"),
            &format!("doctrust_orm::Mapping::{name}"),
        );
    }
}

#[test]
fn class_metadata_factory_mirrors_its_mapping_path() {
    use doctrust_orm::Mapping::ClassMetadataFactory as m;
    assert_mirror(
        "doctrine/orm",
        "src/Mapping/ClassMetadataFactory.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Mapping/ClassMetadataFactory.rs",
        "doctrust_orm::Mapping::ClassMetadataFactory",
    );
}

#[test]
fn schema_validator_mirrors_its_tools_path() {
    use doctrust_orm::Tools::SchemaValidator as m;
    assert_mirror(
        "doctrine/orm",
        "src/Tools/SchemaValidator.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Tools/SchemaValidator.rs",
        "doctrust_orm::Tools::SchemaValidator",
    );
}

#[test]
fn mapping_exception_mirrors_its_mapping_path() {
    use doctrust_orm::Mapping::MappingException as m;
    assert_mirror(
        "doctrine/orm",
        "src/Mapping/MappingException.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/orm/src/Mapping/MappingException.rs",
        "doctrust_orm::Mapping::MappingException",
    );
}

/// Renommer un test porté casserait en silence son lien avec le test Doctrine.
#[test]
fn every_ported_test_named_by_the_manifest_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| {
        std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let map = read("contracts/compat/php/file-map.json");
    let references: Vec<&str> = map
        .split("\"rust\": \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert!(!references.is_empty());
    for reference in references {
        let (file, test) = reference.split_once("::").expect("<fichier>::<test>");
        assert!(read(file).contains(&format!("fn {test}()")), "{reference}");
    }
}

#[test]
fn lookup_is_bound_to_the_package() {
    assert_eq!(rust_target("doctrine/orm", "src/Connection.php"), None);
    assert_eq!(
        rust_target("doctrine/dbal", "src/Connection.php").as_deref(),
        Some("crates/dbal/src/Connection.rs")
    );
}
