//! R3.1 : PostgreSQL exécute acquire, bind, stream et rollback à travers le contrat R2
//! (pool, transaction, flux), sur une instance de test isolée (docs/moteur-rust.md
//! § R3.1). Données synthétiques, table `ledger_entry` du jeu `ledger-v1`.
//!
//! Le DSN vient de `ORM_TEST_POSTGRES_URL` (`tools/db/postgres-test.sh up`). Avec la
//! feature `test-postgres`, son absence fait échouer chaque test avec un message
//! explicite ; sans elle, les tests sont compilés et se signalent ignorés. Chaque test
//! travaille dans son propre schéma, créé puis supprimé, sous un rôle non privilégié.

use doctrust_dbal::pool::{Pool, Recover};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, DbErrorKind, ErrorMessage, Operation, Platform, Row, Value, ValueType,
};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use doctrust_driver_postgres::TokioTimer;
use std::future::Future;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const P: Platform = Platform::Postgres;

/// Schéma PostgreSQL de `ledger_entry`, tel que versionné par X1.1.
const LEDGER: &str = "CREATE TABLE ledger_entry (id BIGINT PRIMARY KEY, label TEXT NULL)";

const SENSITIVE: &str = "valeur-liee-synthetique";

const BOUND: usize = 100;

const MISSING: &str = "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` \
                       puis passer son fichier par --env-file (docs/moteur-rust.md § R3.1)";

/// DSN de l'instance de test, ou `None` (test ignoré) hors feature `test-postgres`.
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

/// Exécute `body` dans un schéma propre au test, supprimé ensuite.
async fn in_schema<F, Fut>(body: F)
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = ()>,
{
    let Some(url) = server() else { return };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let schema = format!(
        "r31_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );
    let admin = Driver::from_url(&url).expect("DSN");
    let mut session = admin.connect().await.expect("connexion d'administration");
    use doctrust_dbal::Driver::Connection::Connection as _;
    session
        .exec(Query::new(P, format!("CREATE SCHEMA {schema}")))
        .await
        .expect("schéma du test");
    session
        .exec(Query::new(
            P,
            format!("CREATE TABLE {schema}.{}", &LEDGER[13..]),
        ))
        .await
        .expect("ledger_entry");
    body(url, schema.clone()).await;
    session
        .exec(Query::new(P, format!("DROP SCHEMA {schema} CASCADE")))
        .await
        .expect("nettoyage du schéma");
}

fn pool(url: &str, schema: &str, size: usize) -> Pool<Driver, TokioTimer> {
    Pool::new(
        Driver::from_url(url).expect("DSN").with_search_path(schema),
        TokioTimer,
        NonZeroUsize::new(size).unwrap(),
        Duration::from_millis(500),
    )
}

fn insert(id: i64, label: impl Into<Value>) -> Query {
    Query::new(P, "INSERT INTO ledger_entry (id, label) VALUES ($1, $2)")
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

#[test]
fn the_schema_is_the_ledger_v1_dataset() {
    let dataset = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/fixtures/datasets/ledger-v1.json"
    ))
    .unwrap();
    assert!(dataset.contains(LEDGER), "schéma PostgreSQL de ledger-v1");
    assert!(LEDGER.starts_with("CREATE TABLE ledger_entry "));
}

/// acquire → bind → stream → rollback ; une seconde connexion ne voit rien.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn acquire_bind_stream_rollback() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut lease = pool.acquire().await.expect("acquire");
        let mut transaction = lease.begin(P).await.expect("begin");
        for (id, label) in [
            (i64::MAX, Value::from("quote ' et accents éàü 漢字")),
            (0, Value::from(None::<&str>)),
            (i64::MIN, Value::from("")),
        ] {
            assert_eq!(
                transaction
                    .exec(insert(id, label))
                    .await
                    .expect("insert lié"),
                1
            );
        }

        let mut rows = transaction.query(select_all()).await.expect("query");
        assert_eq!(rows.buffer_capacity(), 1);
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

        let mut observer = pool.acquire().await.expect("seconde connexion");
        let seen = observer.query(select_all()).await.expect("query");
        assert!(
            seen.fetchAllNumeric(BOUND)
                .await
                .expect("lecture")
                .is_empty(),
            "non validé"
        );
        drop(observer);

        transaction.rollback().await.expect("rollback");
        let rows = lease.query(select_all()).await.expect("query");
        assert!(rows
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture")
            .is_empty());
        assert!(!lease.session().needs_reset());
    })
    .await;
}

/// Un `NULL` seul est lié avec son type : le serveur n'a pas à l'inférer.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_lone_typed_null_needs_no_cast() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        let query = Query::new(P, "SELECT $1 IS NULL AS missing, $2 AS kept")
            .with_params(vec![Value::Null(ValueType::Integer), Value::from(true)]);
        let rows = lease.query(query).await.expect("query sans cast");
        let rows = rows.fetchAllNumeric(1).await.expect("lecture");
        assert_eq!(
            rows[0].values(),
            [Value::Boolean(true), Value::Boolean(true)]
        );
    })
    .await;
}

/// Un flux abandonné en cours de lecture est remis en état sur la même connexion.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn an_abandoned_stream_is_reset_on_the_same_connection() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        let many = Query::new(P, "SELECT g FROM generate_series(1, 20000) AS g")
            .expecting(Arc::from([Column::new("g", ValueType::Integer)]));
        let mut rows = lease.query(many.clone()).await.expect("query");
        assert!(rows.fetchNumeric().await.expect("ligne").is_some());
        drop(rows);
        assert!(lease.session().needs_reset(), "flux abandonné signalé");
        drop(lease);

        let mut lease = pool.acquire().await.expect("acquire après remise en état");
        let rows = lease.query(many).await.expect("query");
        let all = rows
            .fetchAllNumeric(20_000)
            .await
            .expect("lecture complète");
        assert_eq!(all.len(), 20_000);
        assert_eq!(ids(&all[..3]), [1, 2, 3]);
        drop(lease);
        assert_eq!(
            pool.connector().opened(),
            1,
            "remise en état, pas remplacement"
        );
    })
    .await;
}

/// Une transaction lâchée est annulée avant le prochain emprunt.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_dropped_transaction_is_rolled_back_by_the_pool() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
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
    })
    .await;
}

/// Isolation par défaut : `read committed`, une écriture validée ailleurs devient
/// visible dans la transaction ouverte (lecture non répétable).
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn the_default_isolation_is_read_committed() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut reader = pool.acquire().await.expect("acquire");
        let show = Query::new(P, "SHOW transaction_isolation").expecting(Arc::from([Column::new(
            "transaction_isolation",
            ValueType::Text,
        )]));
        let level = reader.query(show).await.expect("show");
        let level = level.fetchAllNumeric(1).await.expect("lecture");
        assert_eq!(level[0].values(), [Value::from("read committed")]);

        let mut transaction = reader.begin(P).await.expect("begin");
        let before = transaction.query(select_all()).await.expect("query");
        assert!(before.fetchAllNumeric(BOUND).await.unwrap().is_empty());
        let mut writer = pool.acquire().await.expect("acquire");
        writer
            .exec(insert(7, "validée ailleurs"))
            .await
            .expect("insert");
        drop(writer);
        let after = transaction.query(select_all()).await.expect("query");
        assert_eq!(ids(&after.fetchAllNumeric(BOUND).await.unwrap()), [7]);
        transaction.commit().await.expect("commit");
    })
    .await;
}

/// Délais du pool : un emprunt au-delà du délai d'acquisition échoue sans session.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn the_pool_acquire_timeout_is_enforced() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let held = pool.acquire().await.expect("acquire");
        let error = pool.acquire().await.err().expect("pool épuisé");
        assert_eq!(error.operation(), Operation::Acquire);
        assert_eq!(error.kind(), DbErrorKind::Timeout);
        drop(held);
        pool.acquire().await.expect("place rendue");
    })
    .await;
}

/// Doublon de clé : contrainte typée, SQLSTATE, sans la valeur que PostgreSQL recopie
/// dans son détail ni le SQL.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_duplicate_key_is_a_redacted_constraint_violation() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(insert(1, SENSITIVE))
            .await
            .expect("insert");
        let failure = transaction
            .exec(
                Query::new(P, "INSERT INTO ledger_entry (id, label) VALUES ($1, $2)")
                    .with_params(vec![Value::from(1i64), Value::from(SENSITIVE)]),
            )
            .await
            .expect_err("doublon");
        let error = transaction.rollback_after(failure).await;
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert_eq!(error.code(), Some("23505"));
        assert_eq!(error.message(), ErrorMessage::ErrorConstraint);
        let message = error.to_string();
        assert!(
            message.contains("contrainte ledger_entry_pkey violée"),
            "{message}"
        );
        assert!(error.cleanup().is_none(), "rollback confirmé");
        let cause = error.causes().next().expect("cause du serveur").to_string();
        assert!(cause.contains("ledger_entry_pkey"), "{cause}");
        let shown = format!("{error} {error:?} {cause}");
        assert!(
            !shown.contains(SENSITIVE) && !shown.contains("INSERT"),
            "{shown}"
        );
        assert!(
            !shown.contains("(id)=(1)"),
            "détail du serveur exposé : {shown}"
        );
    })
    .await;
}

/// Rôle non privilégié, et DSN jamais affiché par le pilote.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn the_test_role_is_unprivileged_and_the_dsn_hidden() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let shown = format!("{:?}", pool.connector());
        let secret = url.split('@').next().unwrap().rsplit(':').next().unwrap();
        assert!(!shown.contains(secret), "mot de passe affiché : {shown}");
        let mut lease = pool.acquire().await.expect("acquire");
        let query = Query::new(
            P,
            "SELECT rolsuper, rolcreatedb, rolcreaterole FROM pg_roles WHERE rolname = current_user",
        )
        .expecting(Arc::from([
            Column::new("rolsuper", ValueType::Boolean),
            Column::new("rolcreatedb", ValueType::Boolean),
            Column::new("rolcreaterole", ValueType::Boolean),
        ]));
        let rows = lease.query(query).await.expect("query");
        let rows = rows.fetchAllNumeric(1).await.expect("lecture");
        assert_eq!(rows[0].values(), [const { Value::Boolean(false) }; 3]);
    })
    .await;
}

/// Sonde un futur une seule fois puis le lâche, comme un délai ou un `select!`.
fn poll_once<F: Future>(future: F) {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let _ = future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(waker));
}

/// Un `BEGIN` lâché en cours d'attente laisse l'état inconnu : la remise en état
/// l'annule, et l'emprunteur suivant écrit hors transaction.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn an_interrupted_begin_is_rolled_back_by_the_pool() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut lease = pool.acquire().await.expect("acquire");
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
    })
    .await;
}
