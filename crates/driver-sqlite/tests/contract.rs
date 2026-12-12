//! R3.3 : le contrat DBAL de `tests/contracts/dbal.rs` exécuté sur SQLite
//! (docs/moteur-rust.md § R3.3). Chaque connecteur porte son propre fichier de base
//! temporaire, schéma `ledger-v1`, supprimé avec ses journaux WAL à la fin du test.
//! Données synthétiques.
//!
//! Écart de capacité : un moteur embarqué n'a pas de lien à perdre pendant `COMMIT` ;
//! le scénario d'issue inconnue est déclaré ignoré, avec sa raison.

#[macro_use]
#[path = "../../../tests/contracts/dbal.rs"]
mod dbal;

use dbal::{Engine, FAULT_ROWS};
use doctrust_dbal::pool::Pool;
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{Column, DbErrorKind, Platform, ValueType};
use doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver;
use doctrust_driver_sqlite::TokioTimer;
use std::cell::RefCell;
use std::future::Future;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const P: Platform = Platform::Sqlite;

/// Schéma SQLite de `ledger_entry`, tel que versionné par X1.1.
const LEDGER: &str = "CREATE TABLE ledger_entry (id INTEGER PRIMARY KEY, label TEXT NULL)";

/// `(id)` de 1 à `FAULT_ROWS`, puis un dépassement d'entier à la ligne suivante :
/// `abs` de `i64::MIN` (`x - i64::MAX - (FAULT_ROWS + 2)` à `x = FAULT_ROWS + 1`,
/// sans dépassement intermédiaire). L'argument dépend de `x`, pour que SQLite ne
/// l'évalue pas une seule fois en tête de requête.
fn failing_sql() -> String {
    let next = FAULT_ROWS + 1;
    let offset = FAULT_ROWS + 2;
    format!(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {next}) \
         SELECT CASE WHEN x <= {FAULT_ROWS} THEN x ELSE abs(x - {} - {offset}) END AS id \
         FROM c",
        i64::MAX
    )
}

/// `(id)` de 1 à `FAULT_ROWS`, chaque ligne précédée d'un calcul du moteur. SQLite
/// n'a pas de `sleep` : la lenteur vient d'une sous-requête récursive corrélée.
fn slow_sql() -> String {
    format!(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {FAULT_ROWS}) \
         SELECT x AS id FROM c WHERE (\
             WITH RECURSIVE k(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM k WHERE i < 100000 + x) \
             SELECT max(i) FROM k\
         ) > 0"
    )
}

/// Fichier de base temporaire, supprimé avec ses journaux WAL.
struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "doctrust-r33-{}-{}.sqlite",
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

/// SQLite soumis au contrat : un environnement Tokio et les bases du test.
struct SqliteEngine {
    runtime: tokio::runtime::Runtime,
    dbs: RefCell<Vec<TempDb>>,
}

impl SqliteEngine {
    fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("environnement Tokio");
        Self {
            runtime,
            dbs: RefCell::new(Vec::new()),
        }
    }

    fn stream(sql: String) -> Query {
        let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
        Query::new(P, sql).expecting(columns)
    }
}

impl Engine for SqliteEngine {
    type Connector = Driver;
    type Timer = TokioTimer;

    fn platform(&self) -> Platform {
        P
    }

    /// Nouvelle base fichier, schéma posé par une connexion hors pool ; le connecteur
    /// rendu est neuf, son compteur ne compte que les connexions du contrat.
    fn connector(&self) -> Driver {
        let db = TempDb::new();
        self.runtime.block_on(async {
            let mut session = Driver::file(&db.0).connect().await.expect("connexion");
            session
                .exec(Query::new(P, LEDGER))
                .await
                .expect("schéma ledger-v1");
        });
        let driver = Driver::file(&db.0);
        self.dbs.borrow_mut().push(db);
        driver
    }

    fn timer(&self) -> TokioTimer {
        TokioTimer
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    fn failing_stream(&self) -> Query {
        Self::stream(failing_sql())
    }

    fn slow_stream(&self) -> Query {
        Self::stream(slow_sql())
    }

    fn cut_next_commit(&self, _connector: &Driver) {
        unreachable!("scénario ignoré : SQLite n'a pas de lien à perdre");
    }

    fn opened(&self, connector: &Driver) -> usize {
        connector.opened()
    }

    /// `SQLITE_CONSTRAINT_PRIMARYKEY`.
    fn duplicate_key_code(&self) -> Option<&'static str> {
        Some("1555")
    }
}

dbal_contract!(
    SqliteEngine::new(),
    without_connection_loss =
        "SQLite embarqué : pas de lien à perdre pendant COMMIT (docs/moteur-rust.md § R3.3)",
);

// --- Annulation côté moteur (DOCT-106) -----------------------------------------
//
// Une lecture longue lâchée (délai dépassé, flux abandonné) est interrompue par la
// remise en état : la session unique du pool est rendue, remise en état, bien avant la
// fin de la requête (plusieurs minutes sans interruption).

/// Échéance des scénarios d'annulation : délai d'acquisition du pool à une connexion.
const DEADLINE: Duration = Duration::from_secs(2);

/// Fin de la récursion des lectures longues : plusieurs minutes de calcul.
const LONG: i64 = 10_000_000_000;

/// Lecture longue d'une seule ligne : le moteur calcule sans rien livrer.
fn long_read() -> Query {
    Query::new(
        P,
        format!(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {LONG}) \
             SELECT count(*) AS n FROM c"
        ),
    )
}

/// `(id)` de 1 à `FAULT_ROWS` livrés aussitôt, puis une ligne qui demande plusieurs
/// minutes de calcul : le flux est lâché pendant que le moteur la cherche.
fn long_stream() -> Query {
    SqliteEngine::stream(format!(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {LONG}) \
         SELECT x AS id FROM c WHERE x <= {FAULT_ROWS} OR x = {LONG}"
    ))
}

fn single_pool(engine: &SqliteEngine) -> Pool<Driver, TokioTimer> {
    Pool::new(engine.connector(), TokioTimer, NonZeroUsize::MIN, DEADLINE)
}

/// Lecture de vérification, bien au-delà de `INTERRUPT_CHECK_OPS` instructions.
const WORK: &str =
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 100000) \
                    SELECT count(*) FROM c";

/// La session unique est rendue avant l'échéance, répond, et n'a pas été remplacée.
async fn assert_freed(pool: &Pool<Driver, TokioTimer>) {
    let started = Instant::now();
    let mut lease = pool
        .acquire()
        .await
        .expect("connexion rendue avant l'échéance");
    // Assez long pour que le rappel de progression soit consulté : un drapeau
    // d'interruption resté levé ferait échouer cette lecture.
    lease
        .exec(Query::new(P, WORK))
        .await
        .expect("connexion utilisable");
    let rows = lease
        .query(SqliteEngine::stream("SELECT id FROM ledger_entry".into()))
        .await
        .expect("lecture")
        .fetchAllNumeric(10)
        .await
        .expect("lecture complète");
    assert!(rows.is_empty(), "aucune écriture lâchée n'a survécu");
    assert!(
        started.elapsed() < DEADLINE,
        "rendue en {:?}",
        started.elapsed()
    );
    assert_eq!(
        pool.connector().opened(),
        1,
        "remise en état, pas remplacement"
    );
}

#[test]
fn a_timed_out_long_read_is_interrupted_and_frees_the_connection() {
    let engine = SqliteEngine::new();
    let pool = single_pool(&engine);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let error = lease
            .exec(long_read().with_time_limit(Duration::from_millis(100)))
            .await
            .expect_err("délai dépassé");
        assert_eq!(error.kind(), DbErrorKind::Timeout);
        drop(lease);
        assert_freed(&pool).await;
    });
}

#[test]
fn an_abandoned_long_stream_is_interrupted_and_frees_the_connection() {
    let engine = SqliteEngine::new();
    let pool = single_pool(&engine);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let mut result = lease.query(long_stream()).await.expect("ouverture");
        assert!(result.fetchNumeric().await.expect("ligne").is_some());
        drop(result);
        drop(lease);
        assert_freed(&pool).await;
    });
}

#[test]
fn a_slow_consumer_then_abandon_frees_the_connection() {
    let engine = SqliteEngine::new();
    let pool = single_pool(&engine);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let mut result = lease.query(long_stream()).await.expect("ouverture");
        for _ in 0..FAULT_ROWS {
            assert!(result.fetchNumeric().await.expect("ligne").is_some());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        drop(result);
        drop(lease);
        assert_freed(&pool).await;
    });
}

/// `SQLITE_INTERRUPT` dans une transaction l'annule d'office : la remise en état lit
/// l'état au moteur (DOCT-100) et rend la session sans l'écriture lâchée.
#[test]
fn an_abandoned_statement_inside_a_transaction_is_rolled_back_and_frees_the_connection() {
    let engine = SqliteEngine::new();
    let pool = single_pool(&engine);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(Query::new(
                P,
                "INSERT INTO ledger_entry (id, label) VALUES (1, 'synthetique')",
            ))
            .await
            .expect("insertion");
        let lapsed =
            tokio::time::timeout(Duration::from_millis(100), transaction.exec(long_read())).await;
        assert!(lapsed.is_err(), "lecture longue lâchée");
        drop(transaction);
        drop(lease);
        assert_freed(&pool).await;
    });
}
