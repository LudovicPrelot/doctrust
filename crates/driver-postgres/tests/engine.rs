//! R3.3.c : écarts propres à PostgreSQL, couverts hors du contrat commun
//! (docs/moteur-rust.md § R3.3) : limite de paramètres du message `Bind`, erreurs de
//! concurrence (`40001`, `40P01`), modes d'isolation et décimal exact (`NUMERIC`).
//! DOCT-116 : après un `COMMIT` refusé, que le serveur annule, la remise en état laisse
//! la session en autocommit. DOCT-119 : un `COMMIT` sur une transaction avortée est refusé
//! et annulé au lieu d'être rapporté validé ; sans transaction ouverte, il est refusé
//! d'issue inconnue. DOCT-120 : les instructions de contrôle passées à une transaction
//! sont refusées sans être envoyées ; le serveur refuse lui-même ce que la première
//! instruction ne montre pas. DOCT-121 : envoyées par `Lease::exec`, les formes longues
//! (`COMMIT WORK`, `START TRANSACTION`…) sont suivies comme leurs formes courtes, et celles
//! du `COMMIT` partent sous la forme vérifiée.
//!
//! Même instance que `round_trip.rs` : DSN de `ORM_TEST_POSTGRES_URL`, schéma propre à
//! chaque test sous le rôle non privilégié, feature `test-postgres` pour échouer si la
//! configuration manque. Données synthétiques.

use doctrust_dbal::pool::{Lease, Pool, Recover};
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, CommitOutcome, ConversionError, ConversionErrorKind, DbError, DbErrorKind, Decimal,
    Platform, QueryError, Row, Value, ValueType,
};
use doctrust_driver_postgres::Driver::PgSQL::Connection::TransactionState;
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use doctrust_driver_postgres::TokioTimer;
use std::future::Future;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const P: Platform = Platform::Postgres;

const SENSITIVE: &str = "valeur-liee-synthetique";

const BOUND: usize = 100;

const ACCOUNT: &str = "CREATE TABLE account (id BIGINT PRIMARY KEY, label TEXT NOT NULL)";

const AMOUNT: &str =
    "CREATE TABLE amount (id BIGINT PRIMARY KEY, exact NUMERIC(38, 10) NULL, loose NUMERIC NULL)";

const MISSING: &str = "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` \
                       puis passer son fichier par --env-file (docs/moteur-rust.md § R3.1)";

type PgLease<'p> = Lease<'p, Driver, TokioTimer>;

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

/// Exécute `body` dans un schéma vide propre au test, supprimé ensuite.
async fn in_schema<F, Fut>(body: F)
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = ()>,
{
    let Some(url) = server() else { return };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let schema = format!(
        "r33e_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );
    let admin = Driver::from_url(&url).expect("DSN");
    let mut session = admin.connect().await.expect("connexion d'administration");
    session
        .exec(Query::new(P, format!("CREATE SCHEMA {schema}")))
        .await
        .expect("schéma du test");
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
        Duration::from_secs(5),
    )
}

fn columns(columns: &[(&str, ValueType)]) -> Arc<[Column]> {
    columns
        .iter()
        .map(|(name, value_type)| Column::new(*name, *value_type))
        .collect()
}

fn insert_account(id: i64, label: &str) -> Query {
    Query::new(P, "INSERT INTO account (id, label) VALUES ($1, $2)")
        .with_params(vec![Value::from(id), Value::from(label)])
}

fn relabel(id: i64, label: &str) -> Query {
    Query::new(P, "UPDATE account SET label = $2 WHERE id = $1")
        .with_params(vec![Value::from(id), Value::from(label)])
}

fn labels() -> Query {
    Query::new(P, "SELECT label FROM account ORDER BY id")
        .expecting(columns(&[("label", ValueType::Text)]))
}

fn count() -> Query {
    Query::new(P, "SELECT count(*) AS n FROM account")
        .expecting(columns(&[("n", ValueType::Integer)]))
}

fn show_isolation() -> Query {
    Query::new(P, "SHOW transaction_isolation")
        .expecting(columns(&[("transaction_isolation", ValueType::Text)]))
}

fn texts(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| match row.get(0) {
            Ok(Value::Text(text)) => text.clone(),
            other => panic!("texte attendu, reçu {other:?}"),
        })
        .collect()
}

fn single_integer(rows: &[Row]) -> i64 {
    match rows {
        [row] => match row.get(0) {
            Ok(Value::Integer(n)) => *n,
            other => panic!("entier attendu, reçu {other:?}"),
        },
        _ => panic!("une ligne attendue, {} reçues", rows.len()),
    }
}

async fn read_all(lease: &mut PgLease<'_>, query: Query) -> Vec<Row> {
    let rows = lease.query(query).await.expect("query");
    rows.fetchAllNumeric(BOUND).await.expect("lecture")
}

/// Ni `Display` ni `Debug` de l'erreur et de ses causes ne reprennent la valeur liée.
fn assert_redacted(error: &DbError) {
    let mut shown = format!("{error} {error:?}");
    for cause in error.causes() {
        shown.push_str(&format!(" {cause} {cause:?}"));
    }
    assert!(!shown.contains(SENSITIVE), "{shown}");
}

fn conversion_kind(error: &DbError) -> Option<ConversionErrorKind> {
    error
        .causes()
        .find_map(|cause| cause.downcast_ref::<ConversionError>())
        .map(ConversionError::kind)
}

/// `SELECT count(*)` sur `n` lignes `VALUES ($1), …, ($n)` : un marqueur par paramètre.
fn many_values(n: usize) -> Query {
    let markers = (1..=n)
        .map(|i| format!("(${i})"))
        .collect::<Vec<_>>()
        .join(",");
    Query::new(
        P,
        format!("SELECT count(*) AS n FROM (VALUES {markers}) AS v (x)"),
    )
    .with_params((0..n as i64).map(Value::Integer).collect())
    .expecting(columns(&[("n", ValueType::Integer)]))
}

/// Limite du protocole : 65535 paramètres passent ; un de plus est refusé avant envoi,
/// en `Driver` (et non en connexion perdue), et la session reste utilisable.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn the_parameter_limit_is_the_one_of_the_bind_message() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        let limit = Query::POSTGRES_PARAMETER_LIMIT;
        let rows = read_all(&mut lease, many_values(limit)).await;
        assert_eq!(single_integer(&rows), limit as i64);

        let error = lease
            .exec(many_values(limit + 1))
            .await
            .expect_err("au-delà de la limite");
        assert_eq!(error.kind(), DbErrorKind::Driver, "connexion intacte");
        assert_eq!(error.code(), None, "refus sans aller au serveur");
        assert!(error.causes().any(|cause| {
            cause.downcast_ref::<QueryError>()
                == Some(&QueryError::TooManyParameters {
                    bound: limit + 1,
                    limit,
                })
        }));
        assert!(!lease.session().needs_reset());
        let rows = read_all(&mut lease, many_values(3)).await;
        assert_eq!(single_integer(&rows), 3);
    })
    .await;
}

/// `40001` : en `REPEATABLE READ`, mettre à jour une ligne modifiée depuis l'instantané
/// échoue en `SerializationFailure` transitoire. La transaction s'annule et la valeur
/// validée ailleurs reste.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_concurrent_update_under_repeatable_read_is_a_transient_serialization_failure() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut first = pool.acquire().await.expect("acquire");
        let mut second = pool.acquire().await.expect("acquire");
        first.exec(Query::new(P, ACCOUNT)).await.expect("schéma");
        first
            .exec(insert_account(1, "initiale"))
            .await
            .expect("insert");

        let mut transaction = first.begin(P).await.expect("begin");
        transaction
            .exec(Query::new(
                P,
                "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
            ))
            .await
            .expect("niveau d'isolation");
        let snapshot = transaction.query(labels()).await.expect("query");
        assert_eq!(
            texts(&snapshot.fetchAllNumeric(BOUND).await.unwrap()),
            ["initiale"]
        );
        second
            .exec(relabel(1, "validée ailleurs"))
            .await
            .expect("écriture concurrente");

        let error = transaction
            .exec(relabel(1, SENSITIVE))
            .await
            .expect_err("conflit de sérialisation");
        assert_eq!(error.kind(), DbErrorKind::SerializationFailure);
        assert_eq!(error.code(), Some("40001"));
        assert!(error.is_transient());
        assert_redacted(&error);
        transaction.rollback().await.expect("rollback");
        assert_eq!(
            texts(&read_all(&mut first, labels()).await),
            ["validée ailleurs"]
        );
    })
    .await;
}

/// DOCT-116 : le serveur refuse le `COMMIT` d'une clé étrangère différée orpheline
/// (`23503`) et annule la transaction. L'issue est `RolledBack`, la remise en état faite
/// dès le refus laisse la session en autocommit et le même bail continue.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_commit_refused_by_a_deferred_foreign_key_leaves_no_open_transaction() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease
            .exec(Query::new(P, "CREATE TABLE parent (id BIGINT PRIMARY KEY)"))
            .await
            .expect("schéma");
        lease
            .exec(Query::new(
                P,
                "CREATE TABLE child (id BIGINT PRIMARY KEY, parent_id BIGINT NOT NULL \
                 REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED)",
            ))
            .await
            .expect("schéma");
        let child_count = || {
            Query::new(P, "SELECT count(*) AS n FROM child")
                .expecting(columns(&[("n", ValueType::Integer)]))
        };

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(Query::new(
                P,
                "INSERT INTO child (id, parent_id) VALUES (200, 99)",
            ))
            .await
            .expect("contrôle différé au COMMIT");
        let error = transaction
            .commit()
            .await
            .expect_err("clé étrangère orpheline");
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert_eq!(error.code(), Some("23503"));
        assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));
        assert!(error.cleanup().is_none(), "remise en état confirmée");

        assert_eq!(
            single_integer(&read_all(&mut lease, child_count()).await),
            0
        );
        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Closed
        );
        assert!(!lease.session().needs_reset(), "session réutilisable");

        lease
            .exec(Query::new(P, "INSERT INTO parent (id) VALUES (1)"))
            .await
            .expect("autocommit");
        lease
            .exec(Query::new(
                P,
                "INSERT INTO child (id, parent_id) VALUES (201, 1)",
            ))
            .await
            .expect("autocommit");
        drop(lease);
        let mut next = pool.acquire().await.expect("acquire");
        assert_eq!(single_integer(&read_all(&mut next, child_count()).await), 1);
    })
    .await;
}

/// DOCT-119 : une écriture refusée (`23505`) avorte la transaction, et le serveur
/// répondrait au `COMMIT` seul par `ROLLBACK`, sans erreur. Le `COMMIT` vérifié par le
/// serveur est refusé (`25P02`) : issue `RolledBack`, rien n'est écrit, et la session
/// reste réutilisable.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_commit_after_a_failed_statement_is_refused_and_rolled_back() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(insert_account(1, "alpha"))
            .await
            .expect("insertion");
        let duplicate = transaction
            .exec(insert_account(1, "beta"))
            .await
            .expect_err("clé primaire en double");
        assert_eq!(duplicate.code(), Some("23505"));
        // L'appelant rattrape l'erreur et valide quand même.
        let error = transaction
            .commit()
            .await
            .expect_err("transaction avortée : jamais validée");
        assert_eq!(error.kind(), DbErrorKind::TransactionState);
        assert_eq!(error.code(), Some("25P02"));
        assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));
        assert!(error.cleanup().is_none(), "remise en état confirmée");

        assert_eq!(single_integer(&read_all(&mut lease, count()).await), 0);
        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Closed
        );
        assert!(!lease.session().needs_reset(), "session réutilisable");
        lease
            .exec(insert_account(2, "gamma"))
            .await
            .expect("autocommit");
        drop(lease);
        let mut next = pool.acquire().await.expect("acquire");
        assert_eq!(texts(&read_all(&mut next, labels()).await), ["gamma"]);
    })
    .await;
}

/// Refus DOCT-120 d'une instruction de contrôle, avant tout envoi.
fn is_refused_control(error: &DbError) -> bool {
    error.kind() == DbErrorKind::TransactionState
        && error.code().is_none()
        && error
            .causes()
            .any(|cause| cause.downcast_ref() == Some(&QueryError::TransactionControl))
}

/// DOCT-120 : `ROLLBACK` puis `BEGIN` (faux `Ok`), `ROLLBACK AND CHAIN`, `COMMIT` puis
/// `BEGIN` (faux `RolledBack` au refus suivant), formes longues, commentaires imbriqués
/// et `PREPARE TRANSACTION` : tous refusés sans être envoyés, par `exec` comme par
/// `query`. Aucun n'atteint le serveur, la transaction n'est donc pas avortée : son
/// `COMMIT` valide toutes ses écritures, sur la même session.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn control_statements_are_refused_inside_a_transaction() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(insert_account(1, "alpha"))
            .await
            .expect("insertion");
        for sql in [
            "ROLLBACK",
            "BEGIN",
            "ROLLBACK AND CHAIN",
            "COMMIT",
            "commit and chain",
            "START TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            "ABORT",
            "END WORK",
            "/* a /* b */ c */ COMMIT",
            // Le serveur finit `--` au `\r` : la garde aussi.
            "-- annulation\rROLLBACK",
            "PREPARE TRANSACTION 'doctrust_x'",
            "RELEASE sp1",
        ] {
            let error = transaction.exec(Query::new(P, sql)).await.expect_err(sql);
            assert!(is_refused_control(&error), "{sql} : {error:?}");
        }
        let error = transaction
            .query(Query::new(P, "ROLLBACK"))
            .await
            .err()
            .expect("ROLLBACK refusé en flux");
        assert!(is_refused_control(&error), "{error:?}");
        transaction
            .exec(insert_account(2, "beta"))
            .await
            .expect("transaction saine");
        transaction
            .commit()
            .await
            .expect("transaction restée ouverte");

        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Closed
        );
        drop(lease);
        let mut next = pool.acquire().await.expect("acquire");
        assert_eq!(pool.connector().opened(), 1, "session réutilisée");
        assert_eq!(
            texts(&read_all(&mut next, labels()).await),
            ["alpha", "beta"]
        );
    })
    .await;
}

/// DOCT-120 : `SAVEPOINT sp1`, `RELEASE SAVEPOINT sp1` ou `ROLLBACK TO SAVEPOINT sp1` à
/// la main entreraient en collision avec le nommage des savepoints du DBAL : refusés, le
/// savepoint annulé ne défait que ses écritures.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn control_statements_are_refused_inside_a_savepoint() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(insert_account(1, "alpha"))
            .await
            .expect("insertion");
        {
            let mut savepoint = transaction.savepoint().await.expect("savepoint");
            for sql in [
                "SAVEPOINT sp1",
                "RELEASE SAVEPOINT sp1",
                "ROLLBACK TO SAVEPOINT sp1",
            ] {
                let error = savepoint.exec(Query::new(P, sql)).await.expect_err(sql);
                assert!(is_refused_control(&error), "{sql} : {error:?}");
            }
            savepoint
                .exec(insert_account(2, "beta"))
                .await
                .expect("insertion");
            savepoint.rollback().await.expect("rollback du savepoint");
        }
        transaction.commit().await.expect("commit");

        assert_eq!(texts(&read_all(&mut lease, labels()).await), ["alpha"]);
    })
    .await;
}

/// DOCT-120 : sous PostgreSQL, seule la première instruction est examinée, car le
/// serveur refuse lui-même ce qu'elle ne montre pas : plusieurs commandes dans une
/// instruction préparée (`42601`), `COMMIT` dans un bloc `DO` ouvert dans une
/// transaction (`2D000`). De même, `COMMIT` suivi d'une espace insécable est pour le
/// serveur un seul identifiant (`42601`) : la garde l'accepte, et le pilote ne doit pas y
/// voir un `COMMIT` qu'il remplacerait par un vrai. Ce refus avorte la transaction, dont
/// le `COMMIT` vérifié est refusé (`25P02`) et annulé : rien n'est validé, l'issue
/// rapportée est vraie.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn the_server_refuses_what_the_first_statement_does_not_show() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        for (sql, code) in [
            (
                "INSERT INTO account (id, label) VALUES (2, 'beta'); COMMIT",
                "42601",
            ),
            ("DO $$BEGIN COMMIT; END$$", "2D000"),
            ("COMMIT\u{a0}", "42601"),
        ] {
            let mut transaction = lease.begin(P).await.expect("begin");
            transaction
                .exec(insert_account(1, "alpha"))
                .await
                .expect("insertion");
            let error = transaction.exec(Query::new(P, sql)).await.expect_err(sql);
            assert_eq!(error.code(), Some(code), "{sql} : {error:?}");
            let error = transaction.commit().await.expect_err("transaction avortée");
            assert_eq!(error.code(), Some("25P02"), "{sql}");
            assert_eq!(
                error.commit_outcome(),
                Some(CommitOutcome::RolledBack),
                "{sql}"
            );
            assert_eq!(
                single_integer(&read_all(&mut lease, count()).await),
                0,
                "{sql} : rien n'est validé"
            );
        }
    })
    .await;
}

/// DOCT-119, au niveau du pilote : sans transaction ouverte (close ici par `ROLLBACK` ou
/// `COMMIT` envoyé par `Lease::exec`, hors de toute `Transaction`), le serveur
/// répondrait au `COMMIT` seul par un simple avertissement. Le `COMMIT` vérifié est
/// refusé (`25P01`) ; le pilote ne sait pas ce qu'est devenue la transaction : l'issue
/// est qualifiée d'inconnue, jamais validée ni annulée, et l'état suivi reste à vérifier.
/// DOCT-121 : les formes longues du `COMMIT` partent, comme lui, sous la forme vérifiée.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_commit_without_an_open_transaction_has_an_unknown_outcome() {
    in_schema(|url, schema| async move {
        for commit in ["COMMIT", "COMMIT TRANSACTION", "end work;"] {
            for (closer, durable) in [("ROLLBACK", vec![]), ("COMMIT", vec!["alpha"])] {
                let case = format!("{closer} puis {commit}");
                let pool = pool(&url, &schema, 1);
                let mut lease = pool.acquire().await.expect("acquire");
                lease
                    .exec(Query::new(P, "DROP TABLE IF EXISTS account"))
                    .await
                    .expect("schéma");
                lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

                lease.exec(Query::new(P, "BEGIN")).await.expect("BEGIN");
                lease
                    .exec(insert_account(1, "alpha"))
                    .await
                    .expect("insertion");
                lease.exec(Query::new(P, closer)).await.expect(closer);
                let error = lease
                    .exec(Query::new(P, commit))
                    .await
                    .expect_err("aucune transaction ouverte : rien à valider");
                assert_eq!(error.kind(), DbErrorKind::TransactionState, "{case}");
                assert_eq!(error.code(), Some("25P01"), "{case}");
                assert_eq!(
                    error.commit_outcome(),
                    Some(CommitOutcome::Unknown),
                    "{case}"
                );
                assert!(lease.session().needs_reset(), "{case} : état à vérifier");

                drop(lease);
                let mut next = pool.acquire().await.expect("acquire");
                assert_eq!(
                    pool.connector().opened(),
                    1,
                    "{case} : session remise en état, pas remplacée"
                );
                assert_eq!(
                    texts(&read_all(&mut next, labels()).await),
                    durable,
                    "{case}"
                );
            }
        }
    })
    .await;
}

/// DOCT-121 : sur une transaction ouverte par `Lease::exec` puis avortée par une écriture
/// refusée (`23505`), le serveur répondrait aux formes longues du `COMMIT` envoyées seules
/// (`COMMIT WORK`, `END TRANSACTION`…) par l'étiquette `ROLLBACK`, sans erreur : le pilote
/// rendrait `Ok` sur des écritures annulées. Elles partent sous la forme vérifiée, comme
/// `COMMIT` (DOCT-119) : refus en `25P02`, et la remise en état clôt la transaction
/// avortée sur la même connexion. Rien n'est écrit.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_long_commit_on_an_aborted_transaction_is_refused() {
    in_schema(|url, schema| async move {
        for commit in [
            "COMMIT WORK",
            "commit transaction;",
            "END WORK",
            "END TRANSACTION AND NO CHAIN",
            "/* fin */ COMMIT AND NO CHAIN",
        ] {
            let pool = pool(&url, &schema, 1);
            let mut lease = pool.acquire().await.expect("acquire");
            lease
                .exec(Query::new(P, "DROP TABLE IF EXISTS account"))
                .await
                .expect("schéma");
            lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

            lease.exec(Query::new(P, "BEGIN")).await.expect("BEGIN");
            lease
                .exec(insert_account(1, "alpha"))
                .await
                .expect("insertion");
            let duplicate = lease
                .exec(insert_account(1, "beta"))
                .await
                .expect_err("clé primaire en double");
            assert_eq!(duplicate.code(), Some("23505"), "{commit}");
            let error = lease
                .exec(Query::new(P, commit))
                .await
                .expect_err("transaction avortée : jamais validée");
            assert_eq!(error.kind(), DbErrorKind::TransactionState, "{commit}");
            assert_eq!(error.code(), Some("25P02"), "{commit}");
            assert!(
                lease.session().needs_reset(),
                "{commit} : transaction avortée à clore"
            );

            drop(lease);
            let mut next = pool.acquire().await.expect("acquire");
            assert_eq!(
                pool.connector().opened(),
                1,
                "{commit} : session remise en état, pas remplacée"
            );
            assert_eq!(
                single_integer(&read_all(&mut next, count()).await),
                0,
                "{commit}"
            );
        }
    })
    .await;
}

/// DOCT-121 : `BEGIN` et `START TRANSACTION` avec leurs modes, `ROLLBACK WORK`, `ABORT` et
/// `COMMIT AND NO CHAIN`, envoyés par `Lease::exec`, sont suivis comme leurs formes
/// courtes : la transaction est vue ouverte, avec le niveau d'isolation demandé (le texte
/// part tel quel), puis close, et la session est rendue sans remise en état.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn long_begin_and_rollback_forms_need_no_reset() {
    in_schema(|url, schema| async move {
        for (begin, isolation, end, durable) in [
            (
                "START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE",
                "serializable",
                "ROLLBACK WORK",
                vec![],
            ),
            (
                "begin work isolation level repeatable read;",
                "repeatable read",
                "COMMIT AND NO CHAIN",
                vec!["alpha"],
            ),
            (
                "BEGIN TRANSACTION READ WRITE NOT DEFERRABLE",
                "read committed",
                "ABORT",
                vec![],
            ),
        ] {
            let pool = pool(&url, &schema, 1);
            let mut lease = pool.acquire().await.expect("acquire");
            lease
                .exec(Query::new(P, "DROP TABLE IF EXISTS account"))
                .await
                .expect("schéma");
            lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

            lease.exec(Query::new(P, begin)).await.expect(begin);
            assert_eq!(
                lease.session().transaction_state(),
                TransactionState::Open,
                "{begin}"
            );
            assert_eq!(
                texts(&read_all(&mut lease, show_isolation()).await),
                [isolation],
                "{begin}"
            );
            lease
                .exec(insert_account(1, "alpha"))
                .await
                .expect("insertion");
            lease.exec(Query::new(P, end)).await.expect(end);
            assert_eq!(
                lease.session().transaction_state(),
                TransactionState::Closed,
                "{end}"
            );
            assert!(
                !lease.session().needs_reset(),
                "{end} : aucune remise en état"
            );

            drop(lease);
            let mut next = pool.acquire().await.expect("acquire");
            assert_eq!(pool.connector().opened(), 1, "{end}");
            assert_eq!(
                texts(&read_all(&mut next, labels()).await),
                durable,
                "{end}"
            );
        }
    })
    .await;
}

/// DOCT-121 : le serveur refuse un commentaire `/*` non fermé (« unterminated /* comment »,
/// `42601`). Après `COMMIT`, il n'est pas lu comme un commentaire sauté : le pilote ne
/// substitue pas le `COMMIT` vérifié à une instruction que le serveur refuse, le SQL part
/// tel quel et son refus est rendu. La transaction, avortée, est close par la remise en
/// état : rien n'est validé.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn an_unterminated_comment_is_never_committed() {
    in_schema(|url, schema| async move {
        for commit in ["COMMIT /* fin", "commit work /* a /* b */"] {
            let pool = pool(&url, &schema, 1);
            let mut lease = pool.acquire().await.expect("acquire");
            lease
                .exec(Query::new(P, "DROP TABLE IF EXISTS account"))
                .await
                .expect("schéma");
            lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

            lease.exec(Query::new(P, "BEGIN")).await.expect("BEGIN");
            lease
                .exec(insert_account(1, "alpha"))
                .await
                .expect("insertion");
            let error = lease
                .exec(Query::new(P, commit))
                .await
                .expect_err("commentaire non fermé : refusé par le serveur");
            assert_eq!(error.code(), Some("42601"), "{commit}");
            assert!(
                lease.session().needs_reset(),
                "{commit} : transaction avortée à clore"
            );

            drop(lease);
            let mut next = pool.acquire().await.expect("acquire");
            assert_eq!(pool.connector().opened(), 1, "{commit}");
            assert_eq!(
                single_integer(&read_all(&mut next, count()).await),
                0,
                "{commit} : rien n'est validé"
            );
        }
    })
    .await;
}

/// DOCT-121 : un `;` dans un littéral ne fait pas d'une écriture une instruction de
/// contrôle. Dans une `Transaction`, l'état reste ouvert : `lastInsertId` en échec
/// (`55000`, aucune séquence tirée) passe par son savepoint et n'avorte pas la
/// transaction, dont le `COMMIT` valide l'écriture. Hors transaction, la session est
/// rendue sans remise en état.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_semicolon_in_a_literal_is_not_a_control_statement() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(Query::new(
                P,
                "INSERT INTO account (id, label) VALUES (1, 'a;b')",
            ))
            .await
            .expect("insertion");
        let error = transaction
            .lastInsertId()
            .await
            .expect_err("aucune séquence tirée dans la session");
        assert_eq!(error.kind(), DbErrorKind::NoIdentityValue);
        transaction
            .commit()
            .await
            .expect("transaction saine : validée");

        lease
            .exec(Query::new(
                P,
                "INSERT INTO account (id, label) VALUES (2, 'c;d')",
            ))
            .await
            .expect("insertion hors transaction");
        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Closed
        );
        assert!(!lease.session().needs_reset(), "aucune remise en état");
        assert_eq!(texts(&read_all(&mut lease, labels()).await), ["a;b", "c;d"]);
    })
    .await;
}

/// DOCT-119, garde contre un refus à tort : une erreur rattrapée par `ROLLBACK TO
/// SAVEPOINT` rend la transaction saine, et son `COMMIT` vérifié est validé.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn an_error_caught_by_a_savepoint_still_commits() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        let mut transaction = lease.begin(P).await.expect("begin");
        transaction
            .exec(insert_account(1, "alpha"))
            .await
            .expect("insertion");
        let mut inner = transaction.savepoint().await.expect("savepoint");
        let duplicate = inner
            .exec(insert_account(1, "beta"))
            .await
            .expect_err("clé primaire en double");
        assert_eq!(duplicate.code(), Some("23505"));
        inner.rollback().await.expect("retour au savepoint");
        transaction
            .commit()
            .await
            .expect("transaction saine : validée");

        assert_eq!(texts(&read_all(&mut lease, labels()).await), ["alpha"]);
        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Closed
        );
    })
    .await;
}

/// `40P01` : deux transactions verrouillent deux lignes en ordre croisé. Le serveur en
/// interrompt une (`Deadlock`, transitoire) ; l'autre se poursuit et se valide.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn crossed_locks_end_in_exactly_one_transient_deadlock() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut first = pool.acquire().await.expect("acquire");
        let mut second = pool.acquire().await.expect("acquire");
        first.exec(Query::new(P, ACCOUNT)).await.expect("schéma");
        for id in [1, 2] {
            first
                .exec(insert_account(id, "initiale"))
                .await
                .expect("insert");
        }

        let mut left = first.begin(P).await.expect("begin");
        let mut right = second.begin(P).await.expect("begin");
        left.exec(relabel(1, "gauche")).await.expect("verrou 1");
        right.exec(relabel(2, "droite")).await.expect("verrou 2");
        let (left, right) = tokio::join!(
            async move {
                match left.exec(relabel(2, SENSITIVE)).await {
                    Ok(_) => left.commit().await.map(|()| "gauche"),
                    Err(error) => Err(left.rollback_after(error).await),
                }
            },
            async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                match right.exec(relabel(1, SENSITIVE)).await {
                    Ok(_) => right.commit().await.map(|()| "droite"),
                    Err(error) => Err(right.rollback_after(error).await),
                }
            },
        );
        let (winner, error) = match (left, right) {
            (Ok(winner), Err(error)) | (Err(error), Ok(winner)) => (winner, error),
            (left, right) => panic!("une seule transaction interrompue : {left:?} {right:?}"),
        };
        assert_eq!(error.kind(), DbErrorKind::Deadlock);
        assert_eq!(error.code(), Some("40P01"));
        assert!(error.is_transient());
        assert_redacted(&error);

        let expected = match winner {
            "gauche" => ["gauche", SENSITIVE],
            _ => [SENSITIVE, "droite"],
        };
        assert_eq!(texts(&read_all(&mut second, labels()).await), expected);
        assert!(!first.session().needs_reset() && !second.session().needs_reset());
    })
    .await;
}

/// `REPEATABLE READ` et `SERIALIZABLE` : posés en tête de transaction, ils figent
/// l'instantané jusqu'à sa fin. La transaction suivante de la même session revient à
/// `read committed`. Poser le niveau après une requête est une erreur d'état
/// (`25001`), et la transaction est annulée.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn an_isolation_level_holds_for_its_own_transaction_only() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 2);
        let mut reader = pool.acquire().await.expect("acquire");
        let mut writer = pool.acquire().await.expect("acquire");
        reader.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        for (id, level) in [(1_i64, "REPEATABLE READ"), (2, "SERIALIZABLE")] {
            let mut transaction = reader.begin(P).await.expect("begin");
            transaction
                .exec(Query::new(
                    P,
                    format!("SET TRANSACTION ISOLATION LEVEL {level}"),
                ))
                .await
                .expect("niveau d'isolation");
            let shown = transaction.query(show_isolation()).await.expect("show");
            let shown = texts(&shown.fetchAllNumeric(1).await.unwrap());
            assert_eq!(shown, [level.to_lowercase()]);
            let before = transaction.query(count()).await.expect("query");
            let before = single_integer(&before.fetchAllNumeric(1).await.unwrap());
            writer
                .exec(insert_account(id, "validée ailleurs"))
                .await
                .expect("insert concurrent");
            let after = transaction.query(count()).await.expect("query");
            assert_eq!(
                single_integer(&after.fetchAllNumeric(1).await.unwrap()),
                before,
                "{level} : instantané figé"
            );
            transaction.commit().await.expect("commit");

            let mut next = reader.begin(P).await.expect("begin");
            let shown = next.query(show_isolation()).await.expect("show");
            assert_eq!(
                texts(&shown.fetchAllNumeric(1).await.unwrap()),
                ["read committed"]
            );
            let now = next.query(count()).await.expect("query");
            assert_eq!(single_integer(&now.fetchAllNumeric(1).await.unwrap()), id);
            next.commit().await.expect("commit");
        }

        let mut late = reader.begin(P).await.expect("begin");
        let rows = late.query(count()).await.expect("query");
        rows.fetchAllNumeric(1).await.expect("lecture");
        let error = late
            .exec(Query::new(
                P,
                "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            ))
            .await
            .expect_err("niveau posé trop tard");
        assert_eq!(error.kind(), DbErrorKind::TransactionState);
        assert_eq!(error.code(), Some("25001"));
        late.rollback().await.expect("rollback");
        assert_eq!(single_integer(&read_all(&mut reader, count()).await), 2);
    })
    .await;
}

fn decimal(text: &str, precision: u8, scale: u8) -> Decimal {
    Decimal::parse(text, precision, scale).expect("décimal")
}

const EXACT: ValueType = ValueType::Decimal {
    precision: 38,
    scale: 10,
};

/// Un décimal reste exact de bout en bout : bornes de `NUMERIC(38, 10)`, plus petit pas,
/// valeur plus étroite élargie, `NULL` typé. Le serveur stocke la valeur exacte (lue en
/// texte), et la relecture rend le même décimal.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn decimals_round_trip_exactly() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, AMOUNT)).await.expect("schéma");
        let max = format!("{}.{}", "9".repeat(28), "9".repeat(10));
        let values = [
            Value::from(decimal(&max, 38, 10)),
            Value::from(decimal(&format!("-{max}"), 38, 10)),
            Value::from(decimal("0", 1, 0)),
            Value::from(decimal("0.0000000001", 10, 10)),
            Value::from(decimal("-0.0000000001", 10, 10)),
            Value::from(decimal("12.5", 3, 1)),
            Value::Null(EXACT),
        ];
        let stored = [
            max.clone(),
            format!("-{max}"),
            "0.0000000000".to_owned(),
            "0.0000000001".to_owned(),
            "-0.0000000001".to_owned(),
            "12.5000000000".to_owned(),
        ];
        for (id, value) in values.iter().enumerate() {
            lease
                .exec(
                    Query::new(P, "INSERT INTO amount (id, exact) VALUES ($1, $2)")
                        .with_params(vec![Value::from(id as i64), value.clone()]),
                )
                .await
                .expect("insert lié");
        }

        let as_text = Query::new(
            P,
            "SELECT exact::text AS exact FROM amount WHERE exact IS NOT NULL ORDER BY id",
        )
        .expecting(columns(&[("exact", ValueType::Text)]));
        assert_eq!(texts(&read_all(&mut lease, as_text).await), stored);

        let rows = read_all(
            &mut lease,
            Query::new(P, "SELECT exact FROM amount ORDER BY id")
                .expecting(columns(&[("exact", EXACT)])),
        )
        .await;
        for (row, value) in rows.iter().zip(&values) {
            let expected = match value {
                Value::Decimal(decimal) => Value::Decimal(decimal.rescale(38, 10).unwrap()),
                other => other.clone(),
            };
            assert_eq!(row.values(), [expected]);
        }

        let lone = Query::new(P, "SELECT $1 AS x")
            .with_params(vec![Value::Null(EXACT)])
            .expecting(columns(&[("x", EXACT)]));
        assert_eq!(
            read_all(&mut lease, lone).await[0].values(),
            [Value::Null(EXACT)]
        );
        let echoed = Query::new(P, "SELECT $1 AS x")
            .with_params(vec![Value::from(decimal("-12.50", 4, 2))])
            .expecting(columns(&[(
                "x",
                ValueType::Decimal {
                    precision: 4,
                    scale: 2,
                },
            )]));
        assert_eq!(
            read_all(&mut lease, echoed).await[0].values(),
            [Value::from(decimal("-12.50", 4, 2))]
        );
    })
    .await;
}

/// Écart documenté : le décimal est lié avec son propre type, et PostgreSQL applique
/// ensuite le typmod de la colonne en arrondissant sans erreur. Un décimal plus fin que
/// la colonne perd ses dernières décimales ; un décimal trop large échoue (`22003`).
/// L'appelant (le mapping) lie donc à l'échelle déclarée de la colonne.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_wider_scale_is_rounded_by_the_server_on_write() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, AMOUNT)).await.expect("schéma");
        let insert = |id: i64, value: Decimal| {
            Query::new(P, "INSERT INTO amount (id, exact) VALUES ($1, $2)")
                .with_params(vec![Value::from(id), Value::from(value)])
        };
        for (id, text) in [(1, "0.00000000001"), (2, "0.00000000005")] {
            lease
                .exec(insert(id, decimal(text, 12, 11)))
                .await
                .expect("arrondi par le serveur");
        }
        let as_text = Query::new(P, "SELECT exact::text AS exact FROM amount ORDER BY id")
            .expecting(columns(&[("exact", ValueType::Text)]));
        assert_eq!(
            texts(&read_all(&mut lease, as_text).await),
            ["0.0000000000", "0.0000000001"]
        );

        let error = lease
            .exec(insert(3, decimal(&"9".repeat(29), 29, 0)))
            .await
            .expect_err("partie entière trop large pour NUMERIC(38, 10)");
        assert_eq!(error.kind(), DbErrorKind::Driver);
        assert_eq!(error.code(), Some("22003"));
        assert_redacted(&error);
    })
    .await;
}

/// Lecture d'un `NUMERIC` qui n'a pas de décimal du type attendu : dépassement ou
/// valeur mal formée, jamais un arrondi ; sans schéma attendu, colonne refusée.
#[tokio::test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
async fn a_decimal_that_does_not_fit_is_refused_never_rounded() {
    in_schema(|url, schema| async move {
        let pool = pool(&url, &schema, 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, AMOUNT)).await.expect("schéma");
        lease
            .exec(Query::new(
                P,
                "INSERT INTO amount (id, loose) VALUES \
                 (1, '123.456'), (2, 'NaN'), (3, '1e40'), (4, 'Infinity'), \
                 (5, '0.00000000000000000000000000000000000000001')",
            ))
            .await
            .expect("insert");

        async fn read(
            lease: &mut PgLease<'_>,
            id: i64,
            precision: u8,
            scale: u8,
        ) -> Result<Vec<Row>, DbError> {
            let query = Query::new(P, "SELECT loose FROM amount WHERE id = $1")
                .with_params(vec![Value::from(id)])
                .expecting(columns(&[(
                    "loose",
                    ValueType::Decimal { precision, scale },
                )]));
            lease.query(query).await?.fetchAllNumeric(1).await
        }

        let exact = read(&mut lease, 1, 6, 3).await.expect("123.456 tient");
        assert_eq!(exact[0].values(), [Value::from(decimal("123.456", 6, 3))]);
        for (id, precision, scale, kind) in [
            (1, 5, 2, ConversionErrorKind::Overflow),
            (2, 38, 0, ConversionErrorKind::Malformed),
            (3, 38, 0, ConversionErrorKind::Overflow),
            (4, 38, 0, ConversionErrorKind::Overflow),
            (5, 38, 38, ConversionErrorKind::Overflow),
        ] {
            let error = read(&mut lease, id, precision, scale)
                .await
                .expect_err("sans décimal du contrat");
            assert_eq!(error.kind(), DbErrorKind::Driver, "{id}");
            assert_eq!(conversion_kind(&error), Some(kind), "{id}");
        }

        let untyped = lease
            .query(Query::new(P, "SELECT loose FROM amount WHERE id = 1"))
            .await
            .expect("query");
        let error = untyped
            .fetchAllNumeric(1)
            .await
            .expect_err("précision inconnue");
        assert_eq!(error.kind(), DbErrorKind::Driver);
        assert!(
            error
                .causes()
                .any(|cause| cause.to_string().contains("NUMERIC")),
            "{error:?}"
        );
        assert_eq!(
            single_integer(
                &read_all(
                    &mut lease,
                    Query::new(P, "SELECT count(*) AS n FROM amount")
                        .expecting(columns(&[("n", ValueType::Integer)]))
                )
                .await
            ),
            5,
            "session utilisable"
        );
    })
    .await;
}
