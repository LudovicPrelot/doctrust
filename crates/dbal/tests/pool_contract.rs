//! R2.2.d : délai d'acquisition, limite d'exécution et remise en état. Le prochain
//! emprunteur reçoit une session remise en état ou une nouvelle connexion ; une
//! acquisition au-delà de son délai échoue sans session (docs/moteur-rust.md § R2.2).
//! Données synthétiques uniquement.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::pool::Pool;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform};
use exec::block_on;
use fake::{id_rows, FakeConnector, FakeSession, FakeTimer, Script};
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

const ACQUIRE_TIMEOUT: Duration = Duration::from_millis(5);

fn query(sql: &str) -> Query {
    Query::new(Platform::Sqlite, sql)
}

fn template() -> FakeSession {
    FakeSession::new()
        .script("SELECT id FROM t", Script::Rows(id_rows(3)))
        .script("UPDATE t SET a = 1", Script::Affected(2))
        .script("SELECT pg_sleep(60)", Script::Hang)
}

fn pool(size: usize, template: FakeSession) -> Pool<FakeConnector, FakeTimer> {
    Pool::new(
        FakeConnector::new(template),
        FakeTimer,
        NonZeroUsize::new(size).unwrap(),
        ACQUIRE_TIMEOUT,
    )
}

#[test]
fn a_session_is_returned_to_the_pool_and_reused() {
    let pool = pool(1, template());
    let first = block_on(pool.acquire()).unwrap();
    assert_eq!(first.session().id, 1);
    drop(first);
    assert_eq!((pool.open(), pool.idle()), (1, 1));

    let second = block_on(pool.acquire()).unwrap();
    assert_eq!(second.session().id, 1);
    assert_eq!(pool.connector().opened(), 1);
}

#[test]
fn an_acquisition_beyond_its_timeout_fails_without_a_session() {
    let pool = pool(1, template());
    let held = block_on(pool.acquire()).unwrap();

    let error = block_on(pool.acquire()).err().expect("délai dépassé");
    assert_eq!(error.operation(), Operation::Acquire);
    assert_eq!(error.kind(), DbErrorKind::Timeout);
    assert_eq!(
        pool.open(),
        1,
        "aucune connexion ouverte pour l'emprunt expiré"
    );
    assert_eq!(pool.connector().opened(), 1);
    drop(held);
}

#[test]
fn a_waiting_borrower_receives_the_released_session() {
    let pool = pool(1, template());
    let held = block_on(pool.acquire()).unwrap();

    let mut waiting = pin!(pool.acquire());
    let mut context = Context::from_waker(Waker::noop());
    assert!(waiting.as_mut().poll(&mut context).is_pending());
    drop(held);
    let Poll::Ready(Ok(lease)) = waiting.as_mut().poll(&mut context) else {
        panic!("la session libérée revient à l'emprunteur en attente");
    };
    assert_eq!(lease.session().id, 1);
}

#[test]
fn an_abandoned_stream_is_reset_before_the_next_borrower() {
    let pool = pool(1, template());
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let mut rows = block_on(lease.query(query("SELECT id FROM t"))).unwrap();
        assert!(block_on(rows.fetchNumeric()).unwrap().is_some());
        // Abandon avant la fin du flux.
    }

    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().id, 1, "même connexion physique");
    assert!(!next.session().dirty);
    assert_eq!(next.session().resets, 1);
}

#[test]
fn a_failed_reset_discards_the_connection_for_a_new_one() {
    let mut failing = template();
    failing.fail_reset = true;
    let pool = pool(1, failing);
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let rows = block_on(lease.query(query("SELECT id FROM t"))).unwrap();
        drop(rows);
    }

    // La remise en état de la connexion 1 échoue : elle est écartée.
    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().id, 2, "connexion écartée puis remplacée");
    assert!(!next.session().dirty);
    assert_eq!(pool.open(), 1);
    assert_eq!(pool.connector().opened(), 2);
}

#[test]
fn an_execution_beyond_its_time_limit_fails_and_the_session_is_reset() {
    let pool = pool(1, template());
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let limited = query("SELECT pg_sleep(60)").with_time_limit(Duration::from_millis(3));
        let error = block_on(lease.exec(limited)).expect_err("limite dépassée");
        assert_eq!(error.operation(), Operation::Execute);
        assert_eq!(error.kind(), DbErrorKind::Timeout);
    }

    let mut next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().id, 1);
    assert_eq!(next.session().resets, 1, "remise en état après dépassement");
    assert_eq!(block_on(next.exec(query("UPDATE t SET a = 1"))).unwrap(), 2);
}

#[test]
fn a_completed_execution_within_its_limit_keeps_the_session_clean() {
    let pool = pool(1, template());
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let limited = query("UPDATE t SET a = 1").with_time_limit(Duration::from_millis(3));
        assert_eq!(block_on(lease.exec(limited)).unwrap(), 2);
    }
    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().resets, 0);
}

#[test]
fn a_cancelled_execution_resets_the_session_before_reuse() {
    let pool = pool(1, template());
    {
        let mut lease = block_on(pool.acquire()).unwrap();
        let mut running = Box::pin(lease.exec(query("SELECT pg_sleep(60)")));
        let mut context = Context::from_waker(Waker::noop());
        assert!(running.as_mut().poll(&mut context).is_pending());
        // L'appelant abandonne le futur en cours d'exécution.
    }

    let next = block_on(pool.acquire()).unwrap();
    assert_eq!(next.session().resets, 1);
}

#[test]
fn a_failed_connection_releases_its_slot() {
    let pool = pool(1, template());
    pool.connector().refuse.store(true, Ordering::SeqCst);
    let error = block_on(pool.acquire()).err().expect("connexion refusée");
    assert_eq!(error.operation(), Operation::Acquire);
    assert_eq!(error.kind(), DbErrorKind::Driver);
    assert_eq!(pool.open(), 0);

    let lease = block_on(pool.acquire()).unwrap();
    assert_eq!(lease.session().id, 1);
}

#[test]
fn pool_futures_are_send() {
    fn assert_send<F: Future + Send>(_: F) {}
    let pool = pool(1, template());
    assert_send(pool.acquire());
}
