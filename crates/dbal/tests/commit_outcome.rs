//! R2.3.e : un commit distingue validé (`Ok`), annulé avec certitude et issue
//! inconnue ; une issue inconnue invalide la session et l'appelant vérifie l'état
//! dans une nouvelle connexion ; les erreurs transitoires sont identifiées sans
//! relance implicite d'une écriture (docs/moteur-rust.md § R2.3). Données synthétiques.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::{Pool, Recover};
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{CommitOutcome, DbError, DbErrorKind, Operation, Platform};
use exec::block_on;
use fake::{FakeConnector, FakeSession, FakeTimer, Script};
use std::num::NonZeroUsize;
use std::time::Duration;

const A: &str = "INSERT INTO t (id) VALUES (1)";

fn query(sql: &str) -> Query {
    Query::new(Platform::Postgres, sql)
}

fn session() -> FakeSession {
    FakeSession::new().script(A, Script::Affected(1))
}

fn commit_with(session: &mut FakeSession) -> Result<(), DbError> {
    let mut transaction = block_on(Transaction::begin(session, Platform::Postgres)).unwrap();
    block_on(transaction.exec(query(A))).unwrap();
    block_on(transaction.commit())
}

fn count(session: &FakeSession, sql: &str) -> usize {
    session
        .received
        .iter()
        .filter(|received| *received == sql)
        .count()
}

#[test]
fn a_successful_commit_is_committed() {
    let mut session = session();
    commit_with(&mut session).unwrap();
    assert_eq!(session.committed, [A]);
}

#[test]
fn a_commit_refused_by_the_engine_is_rolled_back_with_certainty() {
    let mut session = session().script("COMMIT", Script::Fail(DbErrorKind::SerializationFailure));
    let error = commit_with(&mut session).expect_err("conflit de sérialisation");

    assert_eq!(error.operation(), Operation::Commit);
    assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));
    assert!(
        error.is_transient(),
        "une nouvelle transaction entière peut réussir"
    );
    assert!(session.visible().is_empty());
    assert!(!session.in_transaction());
    assert!(!session.needs_reset(), "état connu : session réutilisable");
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
    assert_eq!(count(&session, A), 1, "aucune écriture rejouée");
}

#[test]
fn a_connection_lost_during_commit_leaves_an_unknown_outcome() {
    let mut session = session().script("COMMIT", Script::Fail(DbErrorKind::ConnectionLost));
    let error = commit_with(&mut session).expect_err("connexion perdue");

    assert_eq!(error.commit_outcome(), Some(CommitOutcome::Unknown));
    assert!(
        !error.is_transient(),
        "l'effet n'est pas établi : pas de relance"
    );
    assert!(session.needs_reset(), "issue inconnue : session invalidée");
    assert_eq!(count(&session, "COMMIT"), 1);
}

#[test]
fn after_an_unknown_outcome_the_next_borrower_gets_a_new_connection() {
    let pool = Pool::new(
        FakeConnector::new(session().script("COMMIT", Script::Fail(DbErrorKind::ConnectionLost))),
        FakeTimer,
        NonZeroUsize::new(1).unwrap(),
        Duration::from_millis(5),
    );
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let mut transaction = block_on(lease.begin(Platform::Postgres)).unwrap();
        block_on(transaction.exec(query(A))).unwrap();
        let error = block_on(transaction.commit()).expect_err("connexion perdue");
        assert_eq!(error.commit_outcome(), Some(CommitOutcome::Unknown));
    }

    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(
        next.session().id,
        2,
        "vérification dans une nouvelle connexion"
    );
    assert_eq!(pool.connector().opened(), 2);
}

#[test]
fn a_commit_refused_before_sending_has_no_outcome() {
    let mut session = session();
    let mut outer = block_on(Transaction::begin(&mut session, Platform::Postgres)).unwrap();
    drop(block_on(outer.savepoint()).unwrap());
    let error = block_on(outer.commit()).expect_err("finalisation hors ordre");
    assert_eq!(error.kind(), DbErrorKind::TransactionState);
    assert_eq!(error.commit_outcome(), None, "aucun COMMIT envoyé");
}

#[test]
fn only_serialization_failures_and_deadlocks_are_transient() {
    let transient = |kind| DbError::new(Operation::Execute, kind).is_transient();
    assert!(transient(DbErrorKind::SerializationFailure));
    assert!(transient(DbErrorKind::Deadlock));
    for kind in [
        DbErrorKind::Timeout,
        DbErrorKind::Driver,
        DbErrorKind::BoundExceeded,
        DbErrorKind::ConnectionLost,
        DbErrorKind::ConstraintViolation,
        DbErrorKind::TransactionState,
    ] {
        assert!(!transient(kind), "{kind:?}");
    }
}
