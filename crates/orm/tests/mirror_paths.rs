//! K1.2.a : chaque fichier miroir de doctrine/orm garde le chemin relatif, la casse
//! et le nom de base de sa source, et sa cible est celle de `file-map.json`.

#[path = "../../support/file_map.rs"]
mod file_map;

use file_map::{assert_mirror, rust_target};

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
fn lookup_is_bound_to_the_package() {
    assert_eq!(rust_target("doctrine/orm", "src/Connection.php"), None);
    assert_eq!(
        rust_target("doctrine/dbal", "src/Connection.php").as_deref(),
        Some("crates/dbal/src/Connection.rs")
    );
}
