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
use std::future::Future;
use std::num::NonZeroUsize;
use std::task::{Context, Waker};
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
    assert_eq!(session.resets, 1, "remise en état dès le refus");
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
    assert_eq!(count(&session, A), 1, "aucune écriture rejouée");
}

/// DOCT-116 : SQLite laisse la transaction ouverte après un COMMIT refusé ; la remise
/// en état la clôt avant de rendre l'issue.
#[test]
fn a_commit_refused_by_an_engine_that_keeps_the_transaction_closes_it() {
    let mut session = session()
        .keeping_transaction_on_refused_commit()
        .script("COMMIT", Script::Fail(DbErrorKind::ConstraintViolation));
    let error = commit_with(&mut session).expect_err("clé étrangère différée");

    assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));
    assert!(error.cleanup().is_none(), "clôture confirmée");
    assert!(!session.in_transaction(), "aucune transaction ouverte");
    assert!(session.visible().is_empty(), "écriture refusée invisible");
    assert_eq!(session.resets, 1);
    assert!(!session.needs_reset(), "session réutilisable");
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
    assert_eq!(count(&session, A), 1, "aucune écriture rejouée");
}

#[test]
fn after_a_refused_commit_the_lease_continues_in_autocommit() {
    const B: &str = "INSERT INTO t (id) VALUES (2)";
    let pool = Pool::new(
        FakeConnector::new(
            session()
                .script(B, Script::Affected(1))
                .keeping_transaction_on_refused_commit()
                .script("COMMIT", Script::Fail(DbErrorKind::ConstraintViolation)),
        ),
        FakeTimer,
        NonZeroUsize::new(1).unwrap(),
        Duration::from_millis(5),
    );
    let mut lease = block_on(pool.acquire()).unwrap();
    let mut transaction = block_on(lease.begin(Platform::Postgres)).unwrap();
    block_on(transaction.exec(query(A))).unwrap();
    let error = block_on(transaction.commit()).expect_err("clé étrangère différée");
    assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));

    block_on(lease.exec(query(B))).unwrap();
    assert_eq!(
        lease.session().committed,
        [B],
        "l'écriture suivante du bail est validée seule, hors de la transaction refusée"
    );
    assert!(!lease.session().in_transaction());
}

#[test]
fn a_failed_close_after_a_refused_commit_invalidates_the_session() {
    let mut session = session()
        .keeping_transaction_on_refused_commit()
        .script("COMMIT", Script::Fail(DbErrorKind::ConstraintViolation));
    session.fail_reset = true;
    let error = commit_with(&mut session).expect_err("clé étrangère différée");

    assert_eq!(
        error.commit_outcome(),
        Some(CommitOutcome::RolledBack),
        "le moteur a refusé : rien n'est validé"
    );
    let cleanup = error
        .cleanup()
        .expect("échec de la clôture joint à l'erreur");
    assert_eq!(cleanup.operation(), Operation::Reset);
    assert!(session.needs_reset(), "session invalidée");
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
    assert!(session.committed.is_empty());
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
    assert_eq!(session.resets, 0, "remise en état laissée au pool");
    assert!(error.cleanup().is_none());
    assert_eq!(count(&session, "COMMIT"), 1);
}

#[test]
fn a_commit_timeout_leaves_an_unknown_outcome() {
    let mut session = session().script("COMMIT", Script::Fail(DbErrorKind::Timeout));
    let error = commit_with(&mut session).expect_err("délai dépassé");

    assert_eq!(error.commit_outcome(), Some(CommitOutcome::Unknown));
    assert!(session.needs_reset(), "issue inconnue : session invalidée");
    assert_eq!(session.resets, 0, "remise en état laissée au pool");
    assert!(error.cleanup().is_none());
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
}

/// DOCT-119 : le pilote qualifie d'inconnue l'issue d'un COMMIT refusé faute de
/// transaction ouverte (close par l'appelant ou annulée par le moteur, des écritures
/// ont pu partir en autocommit). Le DBAL la conserve au lieu d'annoncer une annulation
/// certaine, et ne remet pas la session en état : la garde l'invalide.
#[test]
fn a_commit_outcome_the_driver_cannot_establish_stays_unknown() {
    let mut session = session().script("COMMIT", Script::Unsure(DbErrorKind::TransactionState));
    let error = commit_with(&mut session).expect_err("aucune transaction ouverte");

    assert_eq!(error.operation(), Operation::Commit);
    assert_eq!(error.kind(), DbErrorKind::TransactionState);
    assert_eq!(
        error.commit_outcome(),
        Some(CommitOutcome::Unknown),
        "jamais « annulé avec certitude »"
    );
    assert!(session.needs_reset(), "issue inconnue : session invalidée");
    assert_eq!(session.resets, 0, "remise en état laissée au pool");
    assert!(error.cleanup().is_none());
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
}

/// Seul le COMMIT de la transaction remet la session en état : un savepoint refusé
/// laisse la transaction englobante ouverte, que l'appelant annule.
#[test]
fn a_refused_savepoint_release_keeps_the_outer_transaction() {
    const RELEASE: &str = "RELEASE SAVEPOINT sp1";
    let mut session = session().script(RELEASE, Script::Fail(DbErrorKind::ConstraintViolation));
    {
        let mut outer = block_on(Transaction::begin(&mut session, Platform::Postgres)).unwrap();
        let mut inner = block_on(outer.savepoint()).unwrap();
        block_on(inner.exec(query(A))).unwrap();
        let error = block_on(inner.commit()).expect_err("savepoint refusé");
        assert_eq!(error.commit_outcome(), None, "aucun COMMIT envoyé");
        assert!(error.cleanup().is_none());
        block_on(outer.rollback()).expect("transaction englobante toujours ouverte");
    }

    assert_eq!(session.resets, 0, "pas de remise en état pour un savepoint");
    assert!(!session.needs_reset());
    assert!(!session.in_transaction());
    assert!(
        session.visible().is_empty(),
        "écriture annulée par l'appelant"
    );
    assert_eq!(count(&session, RELEASE), 1);
    assert_eq!(count(&session, "ROLLBACK"), 1);
}

/// Futur abandonné pendant la clôture qui suit un COMMIT refusé : la garde marque la
/// session à remettre en état, et la transaction refusée reste à clore par le pool.
#[test]
fn a_commit_dropped_during_the_close_leaves_the_session_to_be_reset() {
    let mut session = session()
        .keeping_transaction_on_refused_commit()
        .script("COMMIT", Script::Fail(DbErrorKind::ConstraintViolation));
    session.hang_reset = true;
    {
        let mut transaction =
            block_on(Transaction::begin(&mut session, Platform::Postgres)).unwrap();
        block_on(transaction.exec(query(A))).unwrap();
        let mut commit = Box::pin(transaction.commit());
        let mut context = Context::from_waker(Waker::noop());
        assert!(
            commit.as_mut().poll(&mut context).is_pending(),
            "clôture en cours"
        );
        // L'appelant abandonne le futur pendant la clôture.
    }

    assert!(session.needs_reset(), "garde : session à remettre en état");
    assert!(
        session.in_transaction(),
        "transaction refusée encore ouverte"
    );
    assert!(session.committed.is_empty());
    assert_eq!(count(&session, "COMMIT"), 1, "aucune relance implicite");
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
