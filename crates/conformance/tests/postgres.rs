//! X1.2.b sur PostgreSQL (instance de `tools/db/postgres-test.sh`, rôle non
//! privilégié) : chaque cas DBAL tourne dans un schéma neuf, supprimé à la fin.
//! Données synthétiques.
//!
//! Le DSN vient de `ORM_TEST_POSTGRES_URL`. Avec la feature `test-postgres`, son absence
//! fait échouer chaque test ; sans elle, les tests sont compilés et déclarés ignorés.

mod support;

use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{Platform, Value};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use serde_json::json;
use support::*;

const ENGINE: &str = "postgres";
const MISSING: &str = "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` \
                       puis passer son fichier par --env-file (docs/moteur-rust.md § R3.3)";
const IGNORED: &str = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL";

/// DSN de l'instance de test ; sous la feature `test-postgres`, son absence échoue.
fn server() -> Option<String> {
    match std::env::var("ORM_TEST_POSTGRES_URL") {
        Ok(url) if !url.is_empty() => Some(url),
        _ if cfg!(feature = "test-postgres") => panic!("{MISSING}"),
        _ => None,
    }
}

/// Schéma annoncé par le programme sur stderr.
fn schema_of(stderr: &str) -> String {
    let start = stderr.find("x12_").expect("schéma annoncé sur stderr");
    stderr[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// Le schéma existe-t-il encore ?
fn schema_exists(url: &str, schema: &str) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("environnement Tokio");
    runtime.block_on(async {
        let mut session = Driver::from_url(url)
            .expect("DSN")
            .connect()
            .await
            .expect("connexion");
        let query = Query::new(
            Platform::Postgres,
            "SELECT count(*) FROM pg_namespace WHERE nspname = $1",
        )
        .with_params(vec![Value::from(schema)]);
        let mut result = DbalResult::new(session.query(query).await.expect("lecture"));
        let row = result
            .fetchNumeric()
            .await
            .expect("ligne")
            .expect("une ligne");
        row.get(0) != Ok(&Value::Integer(0))
    })
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn every_postgres_case_runs_and_drops_its_schema() {
    let Some(url) = server() else {
        return eprintln!("ignoré : {IGNORED}");
    };
    let cases = dbal_cases(ENGINE);
    assert_eq!(cases.len(), 14, "{cases:?}");
    for (id, _) in cases {
        let run = run_ok(ENGINE, &id);
        let schema = schema_of(&run.stderr);
        assert!(
            !schema_exists(&url, &schema),
            "{id} : schéma {schema} laissé"
        );
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn a_lost_commit_has_an_unknown_outcome_then_a_replaced_connection() {
    if server().is_none() {
        return eprintln!("ignoré : {IGNORED}");
    }
    let run = run_ok(ENGINE, "dbal.commit.connection-lost");
    let error = one(&run.events, 3, "error");
    assert_eq!(error["category"], json!("connection_lost"));
    assert_eq!(error["phase"], json!("commit"));
    assert_eq!(error["transient"], json!(false));
    assert_eq!(
        one(&run.events, 3, "result"),
        &json!({"commit_outcome": "unknown"})
    );
    assert_eq!(depths(&run.events), [1, 0]);
    assert_eq!(
        one(&run.events, 4, "result"),
        &json!({"connection": "replaced"})
    );
    let rows = &one(&run.events, 5, "db_state")["state"]["ledger_entry"]["values"];
    assert!(
        *rows == json!([]) || *rows == json!([[1, "un"]]),
        "état vérifiable : {rows}"
    );
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn a_postgres_error_carries_its_sql_state() {
    if server().is_none() {
        return eprintln!("ignoré : {IGNORED}");
    }
    let run = run_ok(ENGINE, "dbal.savepoint.rollback-child");
    assert_eq!(depths(&run.events), [1, 2, 1, 0]);
    let error = one(&run.events, 4, "error");
    assert_eq!(error["category"], json!("constraint_violation"));
    assert_eq!(error["constraint"], json!("unique"));
    assert_eq!(error["phase"], json!("execute"));
    assert_eq!(error["sql_state"], json!("23505"));
    assert!(error.get("engine_code").is_none(), "{error}");
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn integer_bounds_and_returned_keys_on_postgres() {
    if server().is_none() {
        return eprintln!("ignoré : {IGNORED}");
    }
    let run = run_ok(ENGINE, "dbal.values.integer-bounds");
    assert_eq!(
        one(&run.events, 5, "result")["rows"]["values"][0],
        json!([{"integer": "-9223372036854775808"}, "min"])
    );
    let run = run_ok(ENGINE, "dbal.keys.generated-order-line");
    assert_eq!(one(&run.events, 0, "result")["key"], json!(103));
}
