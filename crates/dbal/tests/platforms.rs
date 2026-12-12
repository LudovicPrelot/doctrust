//! R3.2.a : chaque moteur expose ses marqueurs, l'échappement des identifiants, la
//! pagination, la clause `RETURNING` et les seules capacités couvertes par un test.
//! Les rendus suivent `doctrine/dbal` (src/Platforms/) ; les ajouts propres au projet
//! sont signalés.

use doctrust_dbal::Platforms::AbstractPlatform::AbstractPlatform;
use doctrust_dbal::Platforms::PostgreSQLPlatform::PostgreSQLPlatform;
use doctrust_dbal::Platforms::SQLitePlatform::SQLitePlatform;
use doctrust_dbal::{Identifier, Platform};

const BOTH: [Platform; 2] = [Platform::Sqlite, Platform::Postgres];

#[test]
fn each_platform_enum_value_resolves_to_its_dialect() {
    assert_eq!(Platform::Sqlite.platform().placeholder(1), "?");
    assert_eq!(Platform::Postgres.platform().placeholder(1), "$1");
}

#[test]
fn placeholders_follow_the_engine_syntax() {
    let sqlite = SQLitePlatform;
    let postgres = PostgreSQLPlatform;
    assert_eq!([sqlite.placeholder(1), sqlite.placeholder(7)], ["?", "?"]);
    assert_eq!(
        [postgres.placeholder(1), postgres.placeholder(7)],
        ["$1", "$7"]
    );
}

#[test]
fn quote_single_identifier_doubles_the_quote_character() {
    for platform in BOTH {
        let p = platform.platform();
        assert_eq!(p.quoteSingleIdentifier("ledger_entry"), r#""ledger_entry""#);
        assert_eq!(p.quoteSingleIdentifier(r#"a"b"#), r#""a""b""#);
        assert_eq!(p.quoteSingleIdentifier(r#"""#), r#""""""#);
        assert_eq!(p.quoteSingleIdentifier("écriture"), "\"écriture\"");
        // Un point reste dans l'identifiant : il ne sépare rien.
        assert_eq!(p.quoteSingleIdentifier("a.b"), r#""a.b""#);
    }
}

#[test]
fn quote_identifier_quotes_each_dotted_part() {
    for platform in BOTH {
        let p = platform.platform();
        assert_eq!(p.quoteIdentifier("ledger_entry"), r#""ledger_entry""#);
        assert_eq!(
            p.quoteIdentifier("app.ledger_entry"),
            r#""app"."ledger_entry""#
        );
        assert_eq!(p.quoteIdentifier(r#"a"b.c"#), r#""a""b"."c""#);
    }
}

#[test]
fn limit_and_offset_follow_doctrine_by_default() {
    let p = PostgreSQLPlatform;
    let sql = "SELECT id FROM ledger_entry ORDER BY id";
    assert_eq!(p.modifyLimitQuery(sql, None, 0), sql);
    assert_eq!(
        p.modifyLimitQuery(sql, Some(10), 0),
        format!("{sql} LIMIT 10")
    );
    assert_eq!(
        p.modifyLimitQuery(sql, Some(10), 20),
        format!("{sql} LIMIT 10 OFFSET 20")
    );
    assert_eq!(
        p.modifyLimitQuery(sql, None, 20),
        format!("{sql} OFFSET 20")
    );
    assert_eq!(
        p.modifyLimitQuery(sql, Some(0), 0),
        format!("{sql} LIMIT 0")
    );
}

#[test]
fn sqlite_needs_a_limit_before_an_offset() {
    let p = SQLitePlatform;
    let sql = "SELECT id FROM ledger_entry ORDER BY id";
    assert_eq!(p.modifyLimitQuery(sql, None, 0), sql);
    assert_eq!(
        p.modifyLimitQuery(sql, Some(10), 0),
        format!("{sql} LIMIT 10")
    );
    assert_eq!(
        p.modifyLimitQuery(sql, Some(10), 20),
        format!("{sql} LIMIT 10 OFFSET 20")
    );
    assert_eq!(
        p.modifyLimitQuery(sql, None, 20),
        format!("{sql} LIMIT -1 OFFSET 20")
    );
}

#[test]
fn returning_clause_quotes_validated_identifiers() {
    let id = Identifier::new("id").unwrap();
    let odd = Identifier::new(r#"a"b"#).unwrap();
    for platform in BOTH {
        let p = platform.platform();
        assert!(p.supports_returning(), "{platform}");
        assert_eq!(
            p.returning_clause(std::slice::from_ref(&id)).as_deref(),
            Some(r#" RETURNING "id""#)
        );
        assert_eq!(
            p.returning_clause(&[id.clone(), odd.clone()]).as_deref(),
            Some(r#" RETURNING "id", "a""b""#)
        );
        // Une clause vide serait du SQL invalide : rien n'est généré.
        assert_eq!(p.returning_clause(&[]), None, "{platform}");
    }
}

#[test]
fn declared_capabilities_match_doctrine_for_each_engine() {
    // (savepoints, release, identité, séquences, schémas)
    let sqlite = Platform::Sqlite.platform();
    let postgres = Platform::Postgres.platform();
    let caps = |p: &dyn AbstractPlatform| {
        (
            p.supportsSavepoints(),
            p.supportsReleaseSavepoints(),
            p.supportsIdentityColumns(),
            p.supportsSequences(),
            p.supportsSchemas(),
        )
    };
    assert_eq!(caps(sqlite), (true, true, true, false, false));
    assert_eq!(caps(postgres), (true, true, true, true, true));
}
