//! R2.3.d : un chemin d'erreur appelle `rollback` et attend sa réponse, dont l'échec
//! est joint à l'erreur d'origine ; une transaction abandonnée (fermeture anticipée,
//! futur lâché pendant `commit`) laisse sa session au pool, qui ne la réutilise
//! qu'une fois son état vérifié (docs/moteur-rust.md § R2.3). Données synthétiques.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::{Pool, Recover};
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform};
use exec::block_on;
use fake::{FakeConnector, FakeSession, FakeTimer, Script};
use std::future::Future;
use std::num::NonZeroUsize;
use std::task::{Context, Waker};
use std::time::Duration;

const A: &str = "INSERT INTO t (id) VALUES (1)";
const DUPLICATE: &str = "INSERT INTO t (id) VALUES (1) -- doublon";

fn query(sql: &str) -> Query {
    Query::new(Platform::Sqlite, sql)
}

fn session() -> FakeSession {
    FakeSession::new()
        .script(A, Script::Affected(1))
        .script(DUPLICATE, Script::Fail(DbErrorKind::ConstraintViolation))
}

fn pool(template: FakeSession) -> Pool<FakeConnector, FakeTimer> {
    Pool::new(
        FakeConnector::new(template),
        FakeTimer,
        NonZeroUsize::new(1).unwrap(),
        Duration::from_millis(5),
    )
}

#[test]
fn an_error_path_awaits_its_rollback_and_returns_the_original_error() {
    let mut session = session();
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    block_on(transaction.exec(query(A))).unwrap();
    let failure = block_on(transaction.exec(query(DUPLICATE))).expect_err("doublon");
    let error = block_on(transaction.rollback_after(failure));

    assert_eq!(error.operation(), Operation::Execute);
    assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
    assert!(error.cleanup().is_none(), "rollback réussi");
    assert_eq!(
        session.received.last().map(String::as_str),
        Some("ROLLBACK")
    );
    assert!(session.visible().is_empty());
    assert!(!session.needs_reset());
}

#[test]
fn a_failed_rollback_is_joined_to_the_original_error() {
    let mut session = session().script("ROLLBACK", Script::Fail(DbErrorKind::ConnectionLost));
    let mut transaction = block_on(Transaction::begin(&mut session, Platform::Sqlite)).unwrap();
    let failure = block_on(transaction.exec(query(DUPLICATE))).expect_err("doublon");
    let error = block_on(transaction.rollback_after(failure));

    assert_eq!(
        error.operation(),
        Operation::Execute,
        "l'origine reste principale"
    );
    let cleanup = error.cleanup().expect("échec du rollback joint");
    assert_eq!(cleanup.operation(), Operation::Rollback);
    assert_eq!(cleanup.kind(), DbErrorKind::ConnectionLost);
    assert!(
        session.needs_reset(),
        "rollback non confirmé : session à vérifier"
    );
}

#[test]
fn a_transaction_closed_early_is_rolled_back_by_the_pool_before_reuse() {
    let pool = pool(session());
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let mut transaction = block_on(lease.begin(Platform::Sqlite)).unwrap();
        block_on(transaction.exec(query(A))).unwrap();
        // Fermeture anticipée : ni commit ni rollback.
    }

    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().id, 1, "même connexion, vérifiée");
    assert_eq!(next.session().resets, 1);
    assert!(!next.session().in_transaction());
    assert!(
        next.session().visible().is_empty(),
        "écriture non validée annulée"
    );
}

#[test]
fn an_abandoned_commit_leaves_the_session_to_be_checked_by_the_pool() {
    let pool = pool(session().script("COMMIT", Script::Hang));
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let mut transaction = block_on(lease.begin(Platform::Sqlite)).unwrap();
        block_on(transaction.exec(query(A))).unwrap();
        let mut commit = Box::pin(transaction.commit());
        let mut context = Context::from_waker(Waker::noop());
        assert!(commit.as_mut().poll(&mut context).is_pending());
        // L'appelant abandonne le futur pendant le commit.
    }

    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().resets, 1);
    assert!(!next.session().in_transaction());
}
