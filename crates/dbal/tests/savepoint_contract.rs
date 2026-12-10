//! R2.3.b : les unités imbriquées sont des savepoints de la transaction ouverte ; un
//! savepoint validé garde ses écritures sous le contrôle de la transaction extérieure,
//! son rollback annule ses seules écritures ; une finalisation hors ordre est rejetée
//! (à la compilation par les doctests de `transaction.rs`, à l'exécution ici)
//! (docs/moteur-rust.md § R2.3). Données synthétiques uniquement.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::Recover;
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform};
use exec::block_on;
use fake::{FakeSession, Script};

const A: &str = "INSERT INTO t (id) VALUES (1)";
const B: &str = "INSERT INTO t (id) VALUES (2)";
const C: &str = "INSERT INTO t (id) VALUES (3)";

fn query(sql: &str) -> Query {
    Query::new(Platform::Postgres, sql)
}

fn session() -> FakeSession {
    [A, B, C]
        .into_iter()
        .fold(FakeSession::new(), |session, sql| {
            session.script(sql, Script::Affected(1))
        })
}

fn begin(session: &mut FakeSession) -> Transaction<'_, FakeSession> {
    block_on(Transaction::begin(session, Platform::Postgres)).unwrap()
}

#[test]
fn a_released_savepoint_keeps_its_writes_under_the_outer_transaction() {
    let mut session = session();
    let mut outer = begin(&mut session);
    block_on(outer.exec(query(A))).unwrap();
    {
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(B))).unwrap();
        block_on(inner.commit()).unwrap();
    }
    block_on(outer.commit()).unwrap();

    assert_eq!(
        session.received,
        [
            "BEGIN",
            A,
            "SAVEPOINT sp1",
            B,
            "RELEASE SAVEPOINT sp1",
            "COMMIT"
        ]
    );
    assert_eq!(session.committed, [A, B]);
}

#[test]
fn an_outer_rollback_discards_the_writes_of_a_released_savepoint() {
    let mut session = session();
    let mut outer = begin(&mut session);
    {
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(B))).unwrap();
        block_on(inner.commit()).unwrap();
    }
    block_on(outer.rollback()).unwrap();
    assert!(session.visible().is_empty());
}

#[test]
fn a_savepoint_rollback_preserves_the_prior_state() {
    let mut session = session();
    let mut outer = begin(&mut session);
    block_on(outer.exec(query(A))).unwrap();
    {
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(B))).unwrap();
        block_on(inner.rollback()).unwrap();
    }
    block_on(outer.exec(query(C))).unwrap();
    block_on(outer.commit()).unwrap();

    assert_eq!(session.committed, [A, C]);
    assert!(session
        .received
        .contains(&"ROLLBACK TO SAVEPOINT sp1".to_owned()));
}

#[test]
fn nested_savepoints_are_named_by_depth() {
    let mut session = session();
    let mut outer = begin(&mut session);
    {
        let mut first = block_on(outer.savepoint()).unwrap();
        {
            let mut second = block_on(first.savepoint()).unwrap();
            block_on(second.exec(query(C))).unwrap();
            block_on(second.commit()).unwrap();
        }
        block_on(first.commit()).unwrap();
    }
    block_on(outer.commit()).unwrap();

    assert_eq!(
        session.received,
        [
            "BEGIN",
            "SAVEPOINT sp1",
            "SAVEPOINT sp2",
            C,
            "RELEASE SAVEPOINT sp2",
            "RELEASE SAVEPOINT sp1",
            "COMMIT",
        ]
    );
    assert_eq!(session.committed, [C]);
}

#[test]
fn an_unfinished_savepoint_forbids_the_outer_commit() {
    let mut session = session();
    let mut outer = begin(&mut session);
    {
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(B))).unwrap();
        // Savepoint lâché sans commit ni rollback.
    }
    let error = block_on(outer.commit()).expect_err("finalisation hors ordre");
    assert_eq!(error.operation(), Operation::Commit);
    assert_eq!(error.kind(), DbErrorKind::TransactionState);

    assert!(
        !session.received.contains(&"COMMIT".to_owned()),
        "aucun COMMIT envoyé"
    );
    assert!(session.committed.is_empty());
    assert!(session.needs_reset(), "transaction à annuler par le pool");
}

#[test]
fn an_outer_rollback_remains_possible_after_an_unfinished_savepoint() {
    let mut session = session();
    let mut outer = begin(&mut session);
    {
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(B))).unwrap();
    }
    block_on(outer.rollback()).unwrap();
    assert!(session.visible().is_empty());
    assert!(!session.needs_reset());
}
