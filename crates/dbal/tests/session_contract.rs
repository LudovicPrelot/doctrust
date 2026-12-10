//! R2.2.b : une session logique exclusive exécute (lignes affectées) ou ouvre un flux
//! qui l'emprunte jusqu'à sa libération ; la `Connection` Doctrine porte
//! `executeStatement` et `executeQuery` ; le trait du pilote n'expose aucun type de
//! bibliothèque tierce (docs/moteur-rust.md § R2.2).

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::Connection::Connection;
use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform, Value};
use exec::block_on;
use fake::{id_rows, FakeSession, Script, Step};

fn query(sql: &str) -> Query {
    Query::new(Platform::Sqlite, sql)
}

#[test]
fn execute_returns_the_affected_row_count() {
    let mut session = FakeSession::new().script("UPDATE t SET a = 1", Script::Affected(3));
    assert_eq!(
        block_on(session.exec(query("UPDATE t SET a = 1"))).unwrap(),
        3
    );
}

#[test]
fn a_query_stream_yields_its_rows_in_order_then_ends() {
    let mut session = FakeSession::new().script("SELECT id FROM t", Script::Rows(id_rows(3)));
    let ids = block_on(async {
        let mut stream = session.query(query("SELECT id FROM t")).await.unwrap();
        let mut ids = Vec::new();
        while let Some(row) = stream.fetchNumeric().await {
            ids.push(row.unwrap().get(0).unwrap().clone());
        }
        assert!(stream.fetchNumeric().await.is_none());
        ids
    });
    assert_eq!(
        ids,
        [Value::Integer(1), Value::Integer(2), Value::Integer(3)]
    );
}

#[test]
fn a_slow_read_is_resumed_by_the_consumer() {
    let mut steps = id_rows(2);
    steps.insert(1, Step::Slow);
    let mut session = FakeSession::new().script("SELECT id FROM t", Script::Rows(steps));
    let count = block_on(async {
        let mut stream = session.query(query("SELECT id FROM t")).await.unwrap();
        let mut count = 0;
        while let Some(row) = stream.fetchNumeric().await {
            row.unwrap();
            count += 1;
        }
        count
    });
    assert_eq!(count, 2);
}

#[test]
fn the_session_is_available_again_once_the_stream_is_released() {
    let mut session = FakeSession::new()
        .script("SELECT id FROM t", Script::Rows(id_rows(1)))
        .script("DELETE FROM t", Script::Affected(1));
    block_on(async {
        let mut stream = session.query(query("SELECT id FROM t")).await.unwrap();
        while stream.fetchNumeric().await.is_some() {}
        drop(stream);
        assert_eq!(session.exec(query("DELETE FROM t")).await.unwrap(), 1);
    });
    assert_eq!(session.received, ["SELECT id FROM t", "DELETE FROM t"]);
    assert!(!session.dirty);
}

#[test]
fn the_connection_keeps_doctrine_method_names() {
    let session = FakeSession::new()
        .script("INSERT INTO t VALUES (1)", Script::Affected(1))
        .script("SELECT id FROM t", Script::Rows(id_rows(2)));
    let mut connection = Connection::new(session);
    block_on(async {
        assert_eq!(
            connection
                .executeStatement(query("INSERT INTO t VALUES (1)"))
                .await
                .unwrap(),
            1
        );
        let mut stream = connection
            .executeQuery(query("SELECT id FROM t"))
            .await
            .unwrap();
        assert!(stream.fetchNumeric().await.unwrap().is_ok());
    });
}

#[test]
fn driver_failures_name_the_operation() {
    let mut session = FakeSession::new().script("BAD", Script::Fail(DbErrorKind::Platform));
    let error = block_on(session.exec(query("BAD"))).unwrap_err();
    assert_eq!(error.operation(), Operation::Execute);
    assert_eq!(error.kind(), DbErrorKind::Platform);
    let error = block_on(session.query(query("BAD"))).err().unwrap();
    assert_eq!(error.operation(), Operation::Query);
}

#[test]
fn the_driver_contract_depends_on_no_third_party_crate() {
    let manifest = include_str!("../Cargo.toml");
    assert!(
        !manifest.contains("[dependencies]"),
        "doctrust-dbal ne doit dépendre d'aucune bibliothèque : les types de pilote restent dans les adaptateurs"
    );
}
