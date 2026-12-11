//! R3.1 : les miroirs du pilote PostgreSQL gardent le chemin, la casse et le nom de base de
//! leur source doctrine/dbal, dans la crate que `driver_crates` leur attribue.

#[path = "../../support/file_map.rs"]
mod file_map;

use file_map::assert_mirror;

#[test]
fn pgsql_driver_connection_and_result_mirror_their_sources() {
    use doctrust_driver_postgres::Driver::PgSQL::{Connection as c, Driver as d, Result as r};
    for (source, mirror, target, module) in [
        (
            "src/Driver/PgSQL/Driver.php",
            (d::SOURCE, d::MIRROR_FILE, d::MIRROR_MODULE),
            "crates/driver-postgres/src/Driver/PgSQL/Driver.rs",
            "doctrust_driver_postgres::Driver::PgSQL::Driver",
        ),
        (
            "src/Driver/PgSQL/Connection.php",
            (c::SOURCE, c::MIRROR_FILE, c::MIRROR_MODULE),
            "crates/driver-postgres/src/Driver/PgSQL/Connection.rs",
            "doctrust_driver_postgres::Driver::PgSQL::Connection",
        ),
        (
            "src/Driver/PgSQL/Result.php",
            (r::SOURCE, r::MIRROR_FILE, r::MIRROR_MODULE),
            "crates/driver-postgres/src/Driver/PgSQL/Result.rs",
            "doctrust_driver_postgres::Driver::PgSQL::Result",
        ),
    ] {
        assert_mirror("doctrine/dbal", source, mirror, target, module);
    }
}
