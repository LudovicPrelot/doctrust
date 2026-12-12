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

#[test]
fn statement_mirrors_src_statement_php() {
    use doctrust_dbal::Statement as m;
    assert_mirror(
        "doctrine/dbal",
        "src/Statement.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/dbal/src/Statement.rs",
        "doctrust_dbal::Statement",
    );
}

#[test]
fn query_mirrors_src_query_php() {
    use doctrust_dbal::Query as m;
    assert_mirror(
        "doctrine/dbal",
        "src/Query.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/dbal/src/Query.rs",
        "doctrust_dbal::Query",
    );
}

#[test]
fn driver_connection_and_result_mirror_their_nested_paths() {
    use doctrust_dbal::Driver::{Connection as c, Result as r};
    assert_mirror(
        "doctrine/dbal",
        "src/Driver/Connection.php",
        (c::SOURCE, c::MIRROR_FILE, c::MIRROR_MODULE),
        "crates/dbal/src/Driver/Connection.rs",
        "doctrust_dbal::Driver::Connection",
    );
    assert_mirror(
        "doctrine/dbal",
        "src/Driver/Result.php",
        (r::SOURCE, r::MIRROR_FILE, r::MIRROR_MODULE),
        "crates/dbal/src/Driver/Result.rs",
        "doctrust_dbal::Driver::Result",
    );
}

#[test]
fn platforms_mirror_their_nested_paths() {
    use doctrust_dbal::Platforms::{
        AbstractPlatform as a, PostgreSQLPlatform as p, SQLitePlatform as s,
    };
    for (name, m) in [
        (
            "AbstractPlatform",
            (a::SOURCE, a::MIRROR_FILE, a::MIRROR_MODULE),
        ),
        (
            "PostgreSQLPlatform",
            (p::SOURCE, p::MIRROR_FILE, p::MIRROR_MODULE),
        ),
        (
            "SQLitePlatform",
            (s::SOURCE, s::MIRROR_FILE, s::MIRROR_MODULE),
        ),
    ] {
        assert_mirror(
            "doctrine/dbal",
            &format!("src/Platforms/{name}.php"),
            m,
            &format!("crates/dbal/src/Platforms/{name}.rs"),
            &format!("doctrust_dbal::Platforms::{name}"),
        );
    }
}

#[test]
fn sql_parser_and_visitor_mirror_their_nested_paths() {
    use doctrust_dbal::SQL::Parser::{self as p, Visitor as v};
    assert_mirror(
        "doctrine/dbal",
        "src/SQL/Parser.php",
        (p::SOURCE, p::MIRROR_FILE, p::MIRROR_MODULE),
        "crates/dbal/src/SQL/Parser.rs",
        "doctrust_dbal::SQL::Parser",
    );
    assert_mirror(
        "doctrine/dbal",
        "src/SQL/Parser/Visitor.php",
        (v::SOURCE, v::MIRROR_FILE, v::MIRROR_MODULE),
        "crates/dbal/src/SQL/Parser/Visitor.rs",
        "doctrust_dbal::SQL::Parser::Visitor",
    );
}

#[test]
fn result_mirrors_src_result_php() {
    use doctrust_dbal::Result as m;
    assert_mirror(
        "doctrine/dbal",
        "src/Result.php",
        (m::SOURCE, m::MIRROR_FILE, m::MIRROR_MODULE),
        "crates/dbal/src/Result.rs",
        "doctrust_dbal::Result",
    );
}
