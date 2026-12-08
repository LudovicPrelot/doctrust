//! K1.2.a : chaque fichier miroir de doctrine/dbal garde le chemin relatif, la casse
//! et le nom de base de sa source, et sa cible est celle de `file-map.json`.

#[path = "../../support/file_map.rs"]
mod file_map;

use file_map::assert_mirror;

#[test]
fn connection_mirrors_src_connection_php() {
    use doctrust_dbal::Connection as m;
    assert_mirror(
        "doctrine/dbal",
        "src/Connection.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/dbal/src/Connection.rs",
        "doctrust_dbal::Connection",
    );
}
