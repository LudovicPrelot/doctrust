//! R3.1 : les miroirs du pilote SQLite gardent le chemin, la casse et le nom de base de
//! leur source doctrine/dbal, dans la crate que `driver_crates` leur attribue.

#[path = "../../support/file_map.rs"]
mod file_map;

use file_map::assert_mirror;

#[test]
fn sqlite3_driver_connection_and_result_mirror_their_sources() {
    use doctrust_driver_sqlite::Driver::SQLite3::{Connection as c, Driver as d, Result as r};
    for (source, mirror, target, module) in [
        (
            "src/Driver/SQLite3/Driver.php",
            (d::SOURCE, d::MIRROR_FILE, d::MIRROR_MODULE),
            "crates/driver-sqlite/src/Driver/SQLite3/Driver.rs",
            "doctrust_driver_sqlite::Driver::SQLite3::Driver",
        ),
        (
            "src/Driver/SQLite3/Connection.php",
            (c::SOURCE, c::MIRROR_FILE, c::MIRROR_MODULE),
            "crates/driver-sqlite/src/Driver/SQLite3/Connection.rs",
            "doctrust_driver_sqlite::Driver::SQLite3::Connection",
        ),
        (
            "src/Driver/SQLite3/Result.php",
            (r::SOURCE, r::MIRROR_FILE, r::MIRROR_MODULE),
            "crates/driver-sqlite/src/Driver/SQLite3/Result.rs",
            "doctrust_driver_sqlite::Driver::SQLite3::Result",
        ),
    ] {
        assert_mirror("doctrine/dbal", source, mirror, target, module);
    }
}
