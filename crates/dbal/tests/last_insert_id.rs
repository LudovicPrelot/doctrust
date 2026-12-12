//! R3.2.c : la clé générée se lit sur la session qui a inséré, par `lastInsertId`
//! (nom Doctrine), depuis la `Connection`, le bail du pool et la transaction. Sans
//! insertion préalable, la lecture échoue en `NoIdentityValue`, comme
//! `Driver\Exception\NoIdentityValue` de Doctrine.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::Pool;
use doctrust_dbal::Connection::Connection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform};
use exec::block_on;
use fake::{FakeConnector, FakeSession, FakeTimer};
use std::num::NonZeroUsize;
use std::time::Duration;

const P: Platform = Platform::Sqlite;

fn insert(id: i64) -> Query {
    Query::new(P, "INSERT INTO ledger_entry (id, label) VALUES (?, ?)")
        .with_params(vec![id.into(), "écriture synthétique".into()])
}

fn pool(size: usize) -> Pool<FakeConnector, FakeTimer> {
    Pool::new(
        FakeConnector::new(FakeSession::new().with_ledger()),
        FakeTimer,
        NonZeroUsize::new(size).unwrap(),
        Duration::from_millis(200),
    )
}

#[test]
fn the_connection_reads_the_key_of_its_own_insert() {
    let mut connection = Connection::new(FakeSession::new().with_ledger());
    block_on(async {
        assert_eq!(connection.executeStatement(insert(7)).await.unwrap(), 1);
        assert_eq!(connection.lastInsertId().await.unwrap(), 7);
        connection.executeStatement(insert(9)).await.unwrap();
        assert_eq!(connection.lastInsertId().await.unwrap(), 9);
    });
}

#[test]
fn without_an_insert_there_is_no_identity_value() {
    let mut connection = Connection::new(FakeSession::new().with_ledger());
    let error = block_on(connection.lastInsertId()).unwrap_err();
    assert_eq!(error.kind(), DbErrorKind::NoIdentityValue);
    assert_eq!(error.operation(), Operation::LastInsertId);
    let message = error.to_string();
    assert!(!message.contains("NoIdentityValue"), "{message}");
    assert!(!message.contains("LastInsertId"), "{message}");
}

#[test]
fn each_lease_reads_the_key_of_its_own_session() {
    let pool = pool(2);
    block_on(async {
        let mut first = pool.acquire().await.unwrap();
        let mut second = pool.acquire().await.unwrap();
        assert_ne!(first.session().id, second.session().id);
        first.exec(insert(1)).await.unwrap();
        second.exec(insert(2)).await.unwrap();
        assert_eq!(first.lastInsertId().await.unwrap(), 1);
        assert_eq!(second.lastInsertId().await.unwrap(), 2);
    });
}

#[test]
fn a_transaction_reads_the_key_of_its_insert() {
    let pool = pool(1);
    block_on(async {
        let mut lease = pool.acquire().await.unwrap();
        let mut transaction = lease.begin(P).await.unwrap();
        transaction.exec(insert(5)).await.unwrap();
        assert_eq!(transaction.lastInsertId().await.unwrap(), 5);
        transaction.commit().await.unwrap();
    });
}
