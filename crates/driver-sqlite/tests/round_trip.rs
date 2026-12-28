//! R3.1 : SQLite exécute acquire, bind, stream et rollback à travers le contrat R2
//! (pool, transaction, flux), sur une base en mémoire puis sur un fichier temporaire
//! pour les scénarios à plusieurs connexions (docs/moteur-rust.md § R3.1).
//! Données synthétiques, table `ledger_entry` du jeu `ledger-v1`.

use doctrust_dbal::pool::{Pool, Recover};
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, DbErrorKind, ErrorMessage, Operation, Platform, Row, Value, ValueType,
};
use doctrust_driver_sqlite::Driver::SQLite3::Connection::TransactionState;
use doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver;
use doctrust_driver_sqlite::TokioTimer;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const P: Platform = Platform::Sqlite;

/// Schéma SQLite de `ledger_entry`, tel que versionné par X1.1.
const LEDGER: &str = "CREATE TABLE ledger_entry (id INTEGER PRIMARY KEY, label TEXT NULL)";

const SENSITIVE: &str = "valeur-liee-synthetique";

const BOUND: usize = 100;

fn pool(driver: Driver, size: usize) -> Pool<Driver, TokioTimer> {
    Pool::new(
        driver,
        TokioTimer,
        NonZeroUsize::new(size).unwrap(),
        Duration::from_secs(2),
    )
}

fn insert(id: i64, label: impl Into<Value>) -> Query {
    Query::new(P, "INSERT INTO ledger_entry (id, label) VALUES (?, ?)")
        .with_params(vec![Value::from(id), label.into()])
}

fn select_all() -> Query {
    let columns: Arc<[Column]> = Arc::from([
        Column::new("id", ValueType::Integer),
        Column::new("label", ValueType::Text),
    ]);
    Query::new(P, "SELECT id, label FROM ledger_entry ORDER BY id").expecting(columns)
}

fn ids(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.get(0) {
            Ok(Value::Integer(id)) => *id,
            other => panic!("identifiant entier attendu, reçu {other:?}"),
        })
        .collect()
}

/// Fichier de base temporaire, supprimé avec ses journaux WAL.
struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "doctrust-r31-{}-{}.sqlite",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

#[test]
fn the_schema_is_the_ledger_v1_dataset() {
    let dataset = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/fixtures/datasets/ledger-v1.json"
    ))
    .unwrap();
    assert!(dataset.contains(LEDGER), "schéma SQLite de ledger-v1");
}

/// acquire → bind → stream → rollback, sur une base en mémoire et une connexion.
#[tokio::test]
async fn acquire_bind_stream_rollback() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");

    let mut transaction = lease.begin(P).await.expect("begin");
    for (id, label) in [
        (i64::MAX, Value::from("quote ' et accents éàü 漢字")),
        (0, Value::from(None::<&str>)),
        (i64::MIN, Value::from("")),
    ] {
        let affected = transaction
            .exec(insert(id, label))
            .await
            .expect("insert lié");
        assert_eq!(affected, 1);
    }

    let mut rows = transaction.query(select_all()).await.expect("query");
    let first = rows
        .fetchNumeric()
        .await
        .expect("ligne")
        .expect("une ligne");
    assert_eq!(first.values(), [Value::Integer(i64::MIN), Value::from("")]);
    let second = rows
        .fetchNumeric()
        .await
        .expect("ligne")
        .expect("une ligne");
    assert_eq!(
        second.values(),
        [Value::Integer(0), Value::Null(ValueType::Text)]
    );
    let third = rows
        .fetchNumeric()
        .await
        .expect("ligne")
        .expect("une ligne");
    assert_eq!(
        third.get_by_name("label"),
        Ok(&Value::from("quote ' et accents éàü 漢字"))
    );
    assert!(rows.fetchNumeric().await.expect("fin").is_none());
    drop(rows);

    transaction.rollback().await.expect("rollback");
    let rows = lease.query(select_all()).await.expect("query");
    assert!(rows
        .fetchAllNumeric(BOUND)
        .await
        .expect("lecture")
        .is_empty());
    assert!(
        !lease.session().needs_reset(),
        "aucune transaction restée ouverte"
    );
    drop(lease);
    assert_eq!(pool.connector().opened(), 1);
}

/// Un flux abandonné est remis en état sur la même connexion, qui relit tout.
#[tokio::test]
async fn an_abandoned_stream_is_reset_on_the_same_connection() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");
    for id in 1..=40 {
        lease.exec(insert(id, "ligne")).await.expect("insert");
    }
    let mut rows = lease.query(select_all()).await.expect("query");
    assert!(rows.buffer_capacity() > 0);
    assert!(rows.fetchNumeric().await.expect("ligne").is_some());
    drop(rows);
    assert!(lease.session().needs_reset(), "flux abandonné signalé");
    drop(lease);

    let mut lease = pool.acquire().await.expect("acquire après remise en état");
    assert!(!lease.session().needs_reset());
    let rows = lease.query(select_all()).await.expect("query");
    let all = rows.fetchAllNumeric(BOUND).await.expect("lecture");
    assert_eq!(ids(&all), (1..=40).collect::<Vec<_>>());
    drop(lease);
    assert_eq!(
        pool.connector().opened(),
        1,
        "remise en état, pas remplacement"
    );
}

/// Une transaction lâchée sans finalisation est annulée avant le prochain emprunt.
#[tokio::test]
async fn a_dropped_transaction_is_rolled_back_by_the_pool() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");
    let mut transaction = lease.begin(P).await.expect("begin");
    transaction.exec(insert(1, "lâchée")).await.expect("insert");
    drop(transaction);
    drop(lease);

    let mut lease = pool.acquire().await.expect("acquire");
    let rows = lease.query(select_all()).await.expect("query");
    assert!(rows
        .fetchAllNumeric(BOUND)
        .await
        .expect("lecture")
        .is_empty());
    let mut again = lease.begin(P).await.expect("nouvelle transaction possible");
    again.exec(insert(2, "reprise")).await.expect("insert");
    again.commit().await.expect("commit");
    drop(lease);
    assert_eq!(
        pool.connector().opened(),
        1,
        "transaction annulée sur la même connexion, pas écartée"
    );
}

/// Les clés étrangères sont actives sur chaque connexion, et leur violation est une
/// erreur de contrainte typée, sans valeur liée ni SQL.
#[tokio::test]
async fn foreign_keys_are_enforced_on_every_connection() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 2);
    let mut first = pool.acquire().await.expect("acquire");
    let mut second = pool.acquire().await.expect("acquire");
    for lease in [&mut first, &mut second] {
        let pragma = Query::new(P, "PRAGMA foreign_keys")
            .expecting(Arc::from([Column::new("foreign_keys", ValueType::Integer)]));
        let rows = lease.query(pragma).await.expect("pragma");
        let rows = rows.fetchAllNumeric(1).await.expect("lecture");
        assert_eq!(rows[0].values(), [Value::Integer(1)]);
    }
    first
        .exec(Query::new(
            P,
            "CREATE TABLE parent (id INTEGER PRIMARY KEY)",
        ))
        .await
        .expect("parent");
    first
        .exec(Query::new(
            P,
            "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent (id), note TEXT)",
        ))
        .await
        .expect("child");
    let orphan = Query::new(
        P,
        "INSERT INTO child (id, parent_id, note) VALUES (?, ?, ?)",
    )
    .with_params(vec![
        Value::from(1i64),
        Value::from(42i64),
        Value::from(SENSITIVE),
    ]);
    let error = second.exec(orphan).await.expect_err("parent absent");
    assert_eq!(error.operation(), Operation::Execute);
    assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
    assert_eq!(error.code(), Some("787"), "SQLITE_CONSTRAINT_FOREIGNKEY");
    let shown = format!("{error} {error:?}");
    assert!(
        !shown.contains(SENSITIVE) && !shown.contains("INSERT"),
        "{shown}"
    );
}

/// Un écrivain attend la fin de la transaction concurrente dans son délai, et échoue
/// en `Timeout` (`SQLITE_BUSY`) au-delà.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_concurrent_writer_waits_then_times_out() {
    let db = TempDb::new();
    let pool = pool(
        Driver::file(&db.0).with_busy_timeout(Duration::from_secs(3)),
        2,
    );
    let mut holder = pool.acquire().await.expect("acquire");
    let mut waiter = pool.acquire().await.expect("acquire");
    holder.exec(Query::new(P, LEDGER)).await.expect("schéma");

    let mut transaction = holder.begin(P).await.expect("begin");
    transaction
        .exec(insert(1, "tenu"))
        .await
        .expect("verrou d'écriture pris");
    let started = Instant::now();
    let (waited, committed) = tokio::join!(waiter.exec(insert(2, "attend")), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        transaction.commit().await
    });
    committed.expect("commit");
    assert_eq!(waited.expect("écriture après attente"), 1);
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "attente observée"
    );
    drop((holder, waiter));

    let impatient = pool_with_short_wait(&db);
    let mut holder = impatient.acquire().await.expect("acquire");
    let mut waiter = impatient.acquire().await.expect("acquire");
    let mut transaction = holder.begin(P).await.expect("begin");
    transaction.exec(insert(3, "tenu")).await.expect("verrou");
    let error = waiter
        .exec(insert(4, "refusé"))
        .await
        .expect_err("verrou tenu");
    assert_eq!(error.kind(), DbErrorKind::Timeout);
    assert_eq!(error.message(), ErrorMessage::SqliteBusy);
    assert_eq!(
        error.code().map(|c| c.parse::<i64>().unwrap() & 0xff),
        Some(5)
    );
    transaction.rollback().await.expect("rollback");
    let rows = waiter.query(select_all()).await.expect("query");
    assert_eq!(ids(&rows.fetchAllNumeric(BOUND).await.unwrap()), [1, 2]);
}

fn pool_with_short_wait(db: &TempDb) -> Pool<Driver, TokioTimer> {
    pool(
        Driver::file(&db.0).with_busy_timeout(Duration::from_millis(50)),
        2,
    )
}

/// Par défaut, un écrivain attend 5 s un écrivain concurrent (docs/moteur-rust.md § R3),
/// en mémoire comme sur fichier ; `with_busy_timeout` remplace ce délai. Valeur relue
/// par `PRAGMA busy_timeout`, en millisecondes.
#[tokio::test]
async fn the_wait_for_a_concurrent_writer_is_five_seconds_by_default() {
    let db = TempDb::new();
    for (driver, expected) in [
        (Driver::memory(), 5_000),
        (Driver::file(&db.0), 5_000),
        (
            Driver::file(&db.0).with_busy_timeout(Duration::from_secs(3)),
            3_000,
        ),
    ] {
        let pool = pool(driver, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        let pragma = Query::new(P, "PRAGMA busy_timeout")
            .expecting(Arc::from([Column::new("timeout", ValueType::Integer)]));
        let rows = lease.query(pragma).await.expect("pragma");
        let rows = rows.fetchAllNumeric(1).await.expect("lecture");
        assert_eq!(rows[0].values(), [Value::Integer(expected)]);
    }
}

/// Un doublon de clé primaire : erreur de contrainte, code moteur, aucun secret.
#[tokio::test]
async fn a_duplicate_key_is_a_redacted_constraint_violation() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");
    lease.exec(insert(1, "premier")).await.expect("insert");
    let error = lease.exec(insert(1, SENSITIVE)).await.expect_err("doublon");
    assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
    assert_eq!(error.code(), Some("1555"), "SQLITE_CONSTRAINT_PRIMARYKEY");
    assert!(error.causes().next().is_some(), "cause du pilote jointe");
    let shown = format!("{error} {error:?}");
    assert!(
        !shown.contains(SENSITIVE) && !shown.contains("INSERT"),
        "{shown}"
    );
}

/// Une requête d'un autre dialecte ou d'un type hors matrice est refusée avant toute
/// exécution, et la session reste utilisable.
#[tokio::test]
async fn unsupported_requests_are_refused_before_execution() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");
    let postgres = Query::new(Platform::Postgres, "SELECT 1");
    let error = lease.exec(postgres).await.expect_err("dialecte");
    assert_eq!(error.kind(), DbErrorKind::Driver);
    let nan = insert(1, f64::NAN);
    assert_eq!(
        lease.exec(nan).await.expect_err("NaN").kind(),
        DbErrorKind::Driver
    );
    let date = insert(1, Value::Null(ValueType::Date));
    assert_eq!(
        lease.exec(date).await.expect_err("date").kind(),
        DbErrorKind::Driver
    );
    lease
        .exec(insert(1, "valide"))
        .await
        .expect("session intacte");
}

/// Sonde un futur une seule fois puis le lâche, comme un délai ou un `select!`.
fn poll_once<F: std::future::Future>(future: F) {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let _ = future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(waker));
}

/// Session SQLite ouverte hors pool, sur une base en mémoire portant `ledger_entry`.
async fn session() -> doctrust_driver_sqlite::Driver::SQLite3::Connection::Connection {
    let mut session = Driver::memory().connect().await.expect("connexion");
    session.exec(Query::new(P, LEDGER)).await.expect("schéma");
    session
}

/// L'état lu au moteur prime sur l'état supposé : un savepoint hors transaction rend
/// l'état suivi inconnu, mais SQLite a bien ouvert une transaction, que la remise en
/// état annule.
#[tokio::test]
async fn reset_rolls_back_the_transaction_the_engine_reports() {
    let mut session = session().await;
    session
        .exec(Query::new(P, "SAVEPOINT sp1"))
        .await
        .expect("savepoint");
    assert_eq!(session.transaction_state(), TransactionState::Unknown);
    assert_eq!(
        session
            .engine_transaction_state(Operation::Execute)
            .await
            .expect("état lu"),
        TransactionState::Open,
        "SQLite a ouvert une transaction"
    );
    session.exec(insert(1, "annulée")).await.expect("insert");

    session.reset().await.expect("remise en état");

    assert_eq!(session.transaction_state(), TransactionState::Closed);
    assert_eq!(
        session
            .engine_transaction_state(Operation::Execute)
            .await
            .expect("état lu"),
        TransactionState::Closed
    );
    session
        .exec(insert(1, "reprise"))
        .await
        .expect("la ligne annulée a disparu");
}

/// Un `COMMIT` en échec rend l'état suivi inconnu alors que le moteur est en
/// autocommit : la remise en état le constate et garde la connexion.
#[tokio::test]
async fn reset_reads_autocommit_after_a_failed_commit() {
    let mut session = session().await;
    session
        .exec(Query::new(P, "COMMIT"))
        .await
        .expect_err("aucune transaction à valider");
    assert_eq!(session.transaction_state(), TransactionState::Unknown);
    assert!(session.needs_reset());
    assert_eq!(
        session
            .engine_transaction_state(Operation::Execute)
            .await
            .expect("état lu"),
        TransactionState::Closed
    );

    session.reset().await.expect("remise en état");

    assert!(!session.needs_reset());
    assert_eq!(session.transaction_state(), TransactionState::Closed);
}

/// Par le pool, la session dont le `COMMIT` a échoué est remise en état, pas remplacée.
#[tokio::test]
async fn the_pool_keeps_a_session_after_a_failed_commit() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease
        .exec(Query::new(P, "COMMIT"))
        .await
        .expect_err("aucune transaction à valider");
    drop(lease);
    let lease = pool.acquire().await.expect("acquire après remise en état");
    assert!(!lease.session().needs_reset());
    drop(lease);
    assert_eq!(
        pool.connector().opened(),
        1,
        "remise en état, pas remplacement"
    );
}

/// Un `BEGIN` lâché en cours d'attente laisse l'état inconnu : la remise en état
/// l'annule, et l'emprunteur suivant écrit hors transaction.
#[tokio::test]
async fn an_interrupted_begin_is_rolled_back_by_the_pool() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 2);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, LEDGER)).await.expect("schéma");
    poll_once(lease.exec(Query::new(P, "BEGIN")));
    assert!(lease.session().needs_reset(), "BEGIN interrompu signalé");
    drop(lease);

    let mut writer = pool.acquire().await.expect("acquire après remise en état");
    assert!(!writer.session().needs_reset());
    writer
        .exec(insert(1, "validée"))
        .await
        .expect("insert hors transaction");
    let mut reader = pool.acquire().await.expect("seconde connexion");
    let rows = reader.query(select_all()).await.expect("query");
    let all = rows.fetchAllNumeric(BOUND).await.expect("lecture");
    assert_eq!(ids(&all), vec![1], "écriture validée, visible ailleurs");
}
