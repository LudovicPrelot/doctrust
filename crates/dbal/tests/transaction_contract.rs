//! R2.3.a : une transaction possède l'emprunt exclusif de sa session depuis `begin`
//! jusqu'à `commit` ou `rollback` ; le flux actif est fermé avant la finalisation
//! (vérifié à la compilation par les doctests de `transaction.rs`)
//! (docs/moteur-rust.md § R2.3). Données synthétiques uniquement.
//!
//! DOCT-120 : une instruction de contrôle de transaction passée à `exec` ou `query` est
//! refusée avant tout envoi ; la transaction reste ouverte et utilisable.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::Recover;
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, DbErrorKind, Operation, Platform, QueryError};
use exec::block_on;
use fake::{id_rows, FakeSession, Script};
use std::error::Error;

const INSERT: &str = "INSERT INTO t (id) VALUES (1)";

fn query(sql: &str) -> Query {
    Query::new(Platform::Sqlite, sql)
}

fn session() -> FakeSession {
    FakeSession::new()
        .script(INSERT, Script::Affected(1))
        .script("SELECT id FROM t", Script::Rows(id_rows(2)))
}

#[test]
fn a_committed_transaction_keeps_its_writes_on_the_same_session() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    assert_eq!(block_on(transaction.exec(query(INSERT))).unwrap(), 1);
    block_on(transaction.commit()).unwrap();

    assert_eq!(session.received, ["BEGIN", INSERT, "COMMIT"]);
    assert_eq!(session.committed, [INSERT]);
    assert!(!session.in_transaction());
    assert!(!session.needs_reset());
}

#[test]
fn a_rolled_back_transaction_discards_its_writes() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    block_on(transaction.exec(query(INSERT))).unwrap();
    block_on(transaction.rollback()).unwrap();

    assert_eq!(session.received, ["BEGIN", INSERT, "ROLLBACK"]);
    assert!(session.visible().is_empty());
    assert!(!session.needs_reset());
}

#[test]
fn a_stream_is_read_and_released_before_the_commit() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    {
        let rows = block_on(transaction.query(query("SELECT id FROM t"))).unwrap();
        let rows = block_on(rows.fetchAllNumeric(10)).unwrap();
        assert_eq!(rows.len(), 2);
    }
    block_on(transaction.commit()).unwrap();
    assert_eq!(session.received, ["BEGIN", "SELECT id FROM t", "COMMIT"]);
}

#[test]
fn an_unfinished_transaction_leaves_its_session_to_be_reset() {
    let mut session = session();
    {
        let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
        block_on(transaction.exec(query(INSERT))).unwrap();
        // Fermeture anticipée : ni commit ni rollback.
    }
    assert!(session.needs_reset(), "la garde signale la session");
    assert!(
        session.in_transaction(),
        "aucun rollback implicite synchrone"
    );
}

#[test]
fn a_failed_begin_reports_the_begin_operation_and_its_cause() {
    let mut session = session().script("BEGIN", Script::Fail(DbErrorKind::Driver));
    let error = block_on(Transaction::begin(&mut session, Platform::Sqlite))
        .err()
        .expect("BEGIN refusé");
    assert_eq!(error.operation(), Operation::Begin);
    assert_eq!(error.kind(), DbErrorKind::Driver);
    assert!(
        error.source().is_some(),
        "l'erreur du pilote reste en cause"
    );
    assert!(!session.needs_reset(), "aucune transaction ouverte");
}

/// Refus DOCT-120 : opération de l'appel, état de transaction, cause et message dédiés,
/// sans issue de commit ni SQL dans le texte.
fn assert_refused(error: &DbError, operation: Operation) {
    assert_eq!(error.operation(), operation);
    assert_eq!(error.kind(), DbErrorKind::TransactionState);
    assert_eq!(
        error
            .source()
            .and_then(|cause| cause.downcast_ref::<QueryError>()),
        Some(&QueryError::TransactionControl)
    );
    assert_eq!(error.commit_outcome(), None);
    let cause = error.source().map(ToString::to_string).unwrap_or_default();
    assert!(
        cause.contains("passer par begin, savepoint, commit ou rollback"),
        "{cause}"
    );
    for text in [error.to_string(), cause] {
        for sql in ["COMMIT", "ROLLBACK", "BEGIN", "SAVEPOINT", "work", "INSERT"] {
            assert!(!text.contains(sql), "{text}");
        }
    }
}

#[test]
fn control_statements_sent_by_the_caller_are_refused_before_sending() {
    for sql in [
        "COMMIT",
        "rollback work",
        "BEGIN",
        "SAVEPOINT sp1",
        "/* fin */ END",
        "INSERT INTO t (id) VALUES (1); COMMIT",
    ] {
        let mut session = session();
        let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
        let error = block_on(transaction.exec(query(sql))).expect_err(sql);
        assert_refused(&error, Operation::Execute);
        assert_eq!(
            block_on(transaction.exec(query(INSERT))).unwrap(),
            1,
            "la transaction reste utilisable"
        );
        block_on(transaction.commit()).unwrap();

        assert_eq!(
            session.received,
            ["BEGIN", INSERT, "COMMIT"],
            "{sql} non envoyé"
        );
        assert_eq!(session.committed, [INSERT]);
        assert!(!session.needs_reset());
    }
}

#[test]
fn a_control_statement_is_refused_as_a_stream_too() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    let error = block_on(transaction.query(query("ROLLBACK")))
        .err()
        .expect("ROLLBACK refusé");
    assert_refused(&error, Operation::Query);
    block_on(transaction.exec(query(INSERT))).unwrap();
    block_on(transaction.commit()).unwrap();

    assert_eq!(session.received, ["BEGIN", INSERT, "COMMIT"]);
    assert_eq!(session.committed, [INSERT]);
}

#[test]
fn a_savepoint_refuses_control_statements_too() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    {
        let mut savepoint = block_on(transaction.savepoint()).unwrap();
        let error =
            block_on(savepoint.exec(query("RELEASE SAVEPOINT sp1"))).expect_err("RELEASE refusé");
        assert_refused(&error, Operation::Execute);
        block_on(savepoint.exec(query(INSERT))).unwrap();
        block_on(savepoint.commit()).unwrap();
    }
    block_on(transaction.commit()).unwrap();

    assert_eq!(
        session.received,
        [
            "BEGIN",
            "SAVEPOINT sp1",
            INSERT,
            "RELEASE SAVEPOINT sp1",
            "COMMIT"
        ]
    );
    assert_eq!(session.committed, [INSERT]);
    assert!(!session.needs_reset());
}
