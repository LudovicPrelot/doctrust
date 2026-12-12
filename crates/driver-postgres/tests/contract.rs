//! R3.3 : le contrat DBAL de `tests/contracts/dbal.rs` exécuté sur PostgreSQL
//! (docs/moteur-rust.md § R3.3), sur l'instance de test isolée
//! (`tools/db/postgres-test.sh`) et sous son rôle non privilégié. Chaque connecteur
//! travaille dans son propre schéma, `ledger-v1`, supprimé à la fin du test.
//! Données synthétiques.
//!
//! Le DSN vient de `ORM_TEST_POSTGRES_URL`. Avec la feature `test-postgres`, son
//! absence fait échouer chaque test avec un message explicite ; sans elle, les tests
//! sont compilés et déclarés ignorés.
//!
//! La coupure pendant `COMMIT` n'est injectée que dans le schéma du scénario d'issue
//! inconnue : un trigger de contrainte différé, déclenché au `COMMIT`, termine sa
//! propre session une seule fois (séquence, non transactionnelle).

#[macro_use]
#[path = "../../../tests/contracts/dbal.rs"]
mod dbal;

use dbal::{Engine, FAULT_ROWS};
use doctrust_dbal::pool::Pool;
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{Column, DbError, DbErrorKind, Platform, ValueType};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use doctrust_driver_postgres::TokioTimer;
use std::cell::RefCell;
use std::future::Future;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const P: Platform = Platform::Postgres;

/// Table de `ledger-v1` et ses colonnes PostgreSQL, telles que versionnées par X1.1.
const TABLE: &str = "ledger_entry";
const LEDGER_COLUMNS: &str = "(id BIGINT PRIMARY KEY, label TEXT NULL)";

const MISSING: &str = "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` \
                       puis passer son fichier par --env-file (docs/moteur-rust.md § R3.3)";

/// `(id)` de 1 à `FAULT_ROWS`, puis une division par zéro (`22012`) à la ligne
/// suivante.
fn failing_sql() -> String {
    let next = FAULT_ROWS + 1;
    format!(
        "SELECT CASE WHEN x <= {FAULT_ROWS} THEN x ELSE 1 / (x - {next}) END AS id \
         FROM generate_series(1::bigint, {next}) AS x"
    )
}

/// `(id)` de 1 à `FAULT_ROWS`, chaque ligne précédée d'une attente du serveur.
fn slow_sql() -> String {
    format!(
        "SELECT x AS id FROM generate_series(1::bigint, {FAULT_ROWS}) AS x \
         CROSS JOIN LATERAL pg_sleep(0.02 + 0 * x)"
    )
}

/// DSN de l'instance de test ; sous la feature `test-postgres`, son absence échoue.
fn server() -> Option<String> {
    match std::env::var("ORM_TEST_POSTGRES_URL") {
        Ok(url) if !url.is_empty() => Some(url),
        _ if cfg!(feature = "test-postgres") => panic!("{MISSING}"),
        _ => {
            eprintln!("ignoré : {MISSING}");
            None
        }
    }
}

/// PostgreSQL soumis au contrat : DSN, environnement Tokio et schémas du test.
struct PgEngine {
    url: String,
    runtime: tokio::runtime::Runtime,
    schemas: RefCell<Vec<String>>,
}

impl PgEngine {
    fn from_env() -> Option<Self> {
        let url = server()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("environnement Tokio");
        Some(Self {
            url,
            runtime,
            schemas: RefCell::new(Vec::new()),
        })
    }

    fn stream(sql: String) -> Query {
        let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
        Query::new(P, sql).expecting(columns)
    }

    /// Exécute `statements` dans l'ordre, sur une session d'administration hors pool ;
    /// s'arrête à la première erreur, rendue sans DSN (erreurs expurgées du DBAL).
    fn try_admin(&self, statements: &[String]) -> Result<(), DbError> {
        self.runtime.block_on(async {
            let mut session = Driver::from_url(&self.url)?.connect().await?;
            for sql in statements {
                session.exec(Query::new(P, sql.as_str())).await?;
            }
            Ok(())
        })
    }

    fn admin(&self, statements: &[String]) {
        if let Err(error) = self.try_admin(statements) {
            panic!("instruction d'administration : {error}");
        }
    }
}

/// Supprime les schémas du test sans paniquer : une seconde panique pendant le
/// déroulement d'une première arrêterait tout le binaire de test.
impl Drop for PgEngine {
    fn drop(&mut self) {
        for schema in self.schemas.borrow().iter() {
            if let Err(error) = self.try_admin(&[format!("DROP SCHEMA IF EXISTS {schema} CASCADE")])
            {
                eprintln!("nettoyage du schéma {schema} en échec : {error}");
            }
        }
    }
}

impl Engine for PgEngine {
    type Connector = Driver;
    type Timer = TokioTimer;

    fn platform(&self) -> Platform {
        P
    }

    /// Nouveau schéma portant `ledger_entry` ; le connecteur y pointe par son chemin
    /// de recherche. Le schéma est noté avant sa création, pour être supprimé même si
    /// la création de la table échoue.
    fn connector(&self) -> Driver {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let schema = format!(
            "r33_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        self.schemas.borrow_mut().push(schema.clone());
        self.admin(&[
            format!("CREATE SCHEMA {schema}"),
            format!("CREATE TABLE {schema}.{TABLE} {LEDGER_COLUMNS}"),
        ]);
        Driver::from_url(&self.url)
            .expect("DSN")
            .with_search_path(&schema)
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

    /// Le prochain `COMMIT` qui a écrit dans `ledger_entry` termine sa propre session
    /// (`57P01`) avant de valider : le client perd le lien sans connaître l'issue.
    /// Le `Driver` ne rend pas son schéma : le scénario n'ouvre qu'un connecteur, dont
    /// le schéma est le seul du test.
    fn cut_next_commit(&self, _connector: &Driver) {
        let schema = match self.schemas.borrow().as_slice() {
            [schema] => schema.clone(),
            other => panic!("un seul connecteur attendu, {} ouverts", other.len()),
        };
        self.admin(&[
            format!("CREATE SEQUENCE {schema}.cut_once"),
            format!(
                "CREATE FUNCTION {schema}.cut_commit() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN \
                     IF nextval('{schema}.cut_once') = 1 THEN \
                         PERFORM pg_terminate_backend(pg_backend_pid()); \
                     END IF; \
                     RETURN NULL; \
                 END $$"
            ),
            format!(
                "CREATE CONSTRAINT TRIGGER cut_commit AFTER INSERT ON {schema}.{TABLE} \
                 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION {schema}.cut_commit()"
            ),
        ]);
    }

    fn opened(&self, connector: &Driver) -> usize {
        connector.opened()
    }

    /// `unique_violation`.
    fn duplicate_key_code(&self) -> Option<&'static str> {
        Some("23505")
    }
}

#[test]
fn the_schema_is_the_ledger_v1_dataset() {
    let dataset = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/fixtures/datasets/ledger-v1.json"
    ))
    .unwrap();
    let ledger = format!("CREATE TABLE {TABLE} {LEDGER_COLUMNS}");
    assert!(dataset.contains(&ledger), "schéma PostgreSQL de ledger-v1");
}

dbal_contract!(optional PgEngine::from_env(), server_feature = "test-postgres");

// --- Annulation côté serveur (DOCT-106) ----------------------------------------
//
// Une lecture longue lâchée (délai dépassé, flux abandonné) est annulée par la remise
// en état (`pg_cancel_backend` depuis une connexion annexe) : la session unique du
// pool est rendue, remise en état, bien avant la fin de la requête.

/// Échéance des scénarios d'annulation : délai d'acquisition du pool à une connexion.
const DEADLINE: Duration = Duration::from_secs(2);

/// Lecture longue d'une seule ligne : le serveur attend une minute.
fn long_read() -> Query {
    Query::new(P, "SELECT pg_sleep(60)")
}

/// Flux d'un milliard de lignes : sans annulation, la remise en état devrait toutes
/// les drainer avant que le serveur ne rende la main. La fonction est dans la liste de
/// sélection, évaluée ligne à ligne : dans `FROM`, elle serait matérialisée sur disque.
fn long_stream() -> Query {
    PgEngine::stream("SELECT generate_series(1::bigint, 1000000000) AS id".into())
}

fn single_pool(engine: &PgEngine) -> Pool<Driver, TokioTimer> {
    Pool::new(engine.connector(), TokioTimer, NonZeroUsize::MIN, DEADLINE)
}

/// Lecture de vérification, même charge que la vérification SQLite.
const WORK: &str = "SELECT count(*) FROM generate_series(1, 100000)";

/// La session unique est rendue avant l'échéance, répond, et n'a pas été remplacée.
async fn assert_freed(pool: &Pool<Driver, TokioTimer>) {
    let started = Instant::now();
    let mut lease = pool
        .acquire()
        .await
        .expect("connexion rendue avant l'échéance");
    lease
        .exec(Query::new(P, WORK))
        .await
        .expect("connexion utilisable");
    let rows = lease
        .query(PgEngine::stream("SELECT id FROM ledger_entry".into()))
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

/// Scénario d'annulation sur le serveur de test, ou annonce de son absence.
fn on_server(scenario: impl FnOnce(&PgEngine)) {
    if let Some(engine) = PgEngine::from_env() {
        scenario(&engine);
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
fn a_timed_out_long_read_is_interrupted_and_frees_the_connection() {
    on_server(|engine| {
        let pool = single_pool(engine);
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
    });
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
fn an_abandoned_long_stream_is_interrupted_and_frees_the_connection() {
    on_server(|engine| {
        let pool = single_pool(engine);
        engine.block_on(async {
            let mut lease = pool.acquire().await.expect("emprunt");
            let mut result = lease.query(long_stream()).await.expect("ouverture");
            assert!(result.fetchNumeric().await.expect("ligne").is_some());
            drop(result);
            drop(lease);
            assert_freed(&pool).await;
        });
    });
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
fn a_slow_consumer_then_abandon_frees_the_connection() {
    on_server(|engine| {
        let pool = single_pool(engine);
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
    });
}

/// Une lecture lâchée dans une transaction : annulée côté serveur, puis la
/// transaction est annulée par la remise en état, sans l'écriture lâchée.
#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
fn an_abandoned_statement_inside_a_transaction_is_rolled_back_and_frees_the_connection() {
    on_server(|engine| {
        let pool = single_pool(engine);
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
                tokio::time::timeout(Duration::from_millis(100), transaction.exec(long_read()))
                    .await;
            assert!(lapsed.is_err(), "lecture longue lâchée");
            drop(transaction);
            drop(lease);
            assert_freed(&pool).await;
        });
    });
}
