//! R3.3.c : écarts propres à SQLite, couverts hors du contrat commun
//! (docs/moteur-rust.md § R3.3) : limite de variables du moteur compilé, instantané
//! périmé (`SQLITE_BUSY_SNAPSHOT`), isolation d'une transaction de lecture en WAL et
//! représentations de stockage qui demandent un type attendu. DOCT-116 : un `COMMIT`
//! refusé laisse SQLite en transaction, que la session clôt avant de rendre l'issue.
//! DOCT-119 : sans transaction ouverte, le `COMMIT` est refusé d'issue inconnue ; sous la
//! résolution ABORT, une instruction refusée n'avorte pas la transaction, contrairement à
//! PostgreSQL. DOCT-120 : les instructions de contrôle passées à une transaction sont
//! refusées sans être envoyées, chaque instruction d'une chaîne étant examinée.
//! DOCT-121 : envoyées par `Lease::exec`, les formes longues (`BEGIN TRANSACTION`, `COMMIT
//! TRANSACTION`…) sont suivies comme leurs formes courtes.
//!
//! L'attente d'un écrivain concurrent puis `SQLITE_BUSY` est couverte par
//! `round_trip.rs`. Données synthétiques ; base en mémoire, ou fichier temporaire pour
//! les scénarios à plusieurs connexions.

use doctrust_dbal::pool::{Lease, Pool, Recover};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, CommitOutcome, ConversionError, ConversionErrorKind, DbError, DbErrorKind, Decimal,
    Platform, QueryError, Row, Value, ValueType,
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

const SENSITIVE: &str = "valeur-liee-synthetique";

const BOUND: usize = 100;

const ACCOUNT: &str = "CREATE TABLE account (id INTEGER PRIMARY KEY, label TEXT NOT NULL)";

/// Valeur par défaut de `SQLITE_MAX_VARIABLE_NUMBER` depuis SQLite 3.32, que
/// `libsqlite3-sys` 0.40.0 garde (SQLite 3.54.1 embarqué).
const SQLITE_VARIABLE_LIMIT: usize = 32_766;

type SqliteLease<'p> = Lease<'p, Driver, TokioTimer>;

fn pool(driver: Driver, size: usize) -> Pool<Driver, TokioTimer> {
    Pool::new(
        driver,
        TokioTimer,
        NonZeroUsize::new(size).unwrap(),
        Duration::from_secs(2),
    )
}

/// Fichier de base temporaire, supprimé avec ses journaux WAL.
struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "doctrust-r33e-{}-{}.sqlite",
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

fn columns(columns: &[(&str, ValueType)]) -> Arc<[Column]> {
    columns
        .iter()
        .map(|(name, value_type)| Column::new(*name, *value_type))
        .collect()
}

fn insert_account(id: i64, label: &str) -> Query {
    Query::new(P, "INSERT INTO account (id, label) VALUES (?, ?)")
        .with_params(vec![Value::from(id), Value::from(label)])
}

fn relabel(id: i64, label: &str) -> Query {
    Query::new(P, "UPDATE account SET label = ? WHERE id = ?")
        .with_params(vec![Value::from(label), Value::from(id)])
}

fn labels() -> Query {
    Query::new(P, "SELECT label FROM account ORDER BY id")
        .expecting(columns(&[("label", ValueType::Text)]))
}

fn count() -> Query {
    Query::new(P, "SELECT count(*) AS n FROM account")
        .expecting(columns(&[("n", ValueType::Integer)]))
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

async fn read(lease: &mut SqliteLease<'_>, query: Query) -> Result<Vec<Row>, DbError> {
    lease.query(query).await?.fetchAllNumeric(BOUND).await
}

async fn read_all(lease: &mut SqliteLease<'_>, query: Query) -> Vec<Row> {
    read(lease, query).await.expect("lecture")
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

/// `SELECT count(*)` sur `n` lignes `VALUES (?), …` : une variable par paramètre.
fn many_values(n: usize) -> Query {
    let markers = vec!["(?)"; n].join(",");
    Query::new(P, format!("SELECT count(*) AS n FROM (VALUES {markers})"))
        .with_params((0..n as i64).map(Value::Integer).collect())
        .expecting(columns(&[("n", ValueType::Integer)]))
}

/// La limite de variables est celle du moteur compilé : 32766 passent, une de plus est
/// refusée par SQLite à la préparation (`SQLITE_ERROR`, `Driver`), sans effet sur la
/// session.
#[tokio::test]
async fn the_variable_limit_is_the_one_of_the_compiled_engine() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    let rows = read_all(&mut lease, many_values(SQLITE_VARIABLE_LIMIT)).await;
    assert_eq!(
        single_integer(&rows),
        SQLITE_VARIABLE_LIMIT as i64,
        "limite liée à la compilation de libsqlite3-sys (0.40.0, SQLite 3.54.1) : à revoir si elle change"
    );

    let error = read(&mut lease, many_values(SQLITE_VARIABLE_LIMIT + 1))
        .await
        .expect_err("au-delà de la limite");
    assert_eq!(error.kind(), DbErrorKind::Driver, "connexion intacte");
    assert_eq!(
        error.code(),
        Some("1"),
        "SQLITE_ERROR ; sinon la limite compilée de libsqlite3-sys a changé"
    );
    let rows = read_all(&mut lease, many_values(3)).await;
    assert_eq!(single_integer(&rows), 3);
}

const PARENT: &str = "CREATE TABLE parent (id INTEGER PRIMARY KEY)";

const CHILD: &str = "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED)";

fn child_count() -> Query {
    Query::new(P, "SELECT count(*) AS n FROM child")
        .expecting(columns(&[("n", ValueType::Integer)]))
}

/// DOCT-116 : SQLite refuse le `COMMIT` d'une clé étrangère différée orpheline et garde
/// la transaction ouverte. La session la clôt par `ROLLBACK` avant de rendre l'issue
/// `RolledBack` : l'écriture refusée est invisible sur le même bail, qui continue en
/// autocommit.
#[tokio::test]
async fn a_commit_refused_by_a_deferred_foreign_key_leaves_no_open_transaction() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, PARENT)).await.expect("schéma");
    lease.exec(Query::new(P, CHILD)).await.expect("schéma");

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
    assert_eq!(error.commit_outcome(), Some(CommitOutcome::RolledBack));
    assert!(error.cleanup().is_none(), "ROLLBACK confirmé");

    assert_eq!(
        single_integer(&read_all(&mut lease, child_count()).await),
        0,
        "écriture refusée invisible sur le même bail"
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
    assert_eq!(
        single_integer(&read_all(&mut next, child_count()).await),
        1,
        "l'écriture suivante du bail est validée, pas défaite à la remise en état"
    );
}

/// Refus DOCT-120 d'une instruction de contrôle, avant tout envoi.
fn is_refused_control(error: &DbError) -> bool {
    error.kind() == DbErrorKind::TransactionState
        && error
            .causes()
            .any(|cause| cause.downcast_ref() == Some(&QueryError::TransactionControl))
}

/// DOCT-120 : `ROLLBACK` puis `BEGIN` (faux `Ok`), `COMMIT` puis `BEGIN` puis un refus
/// (faux `RolledBack`), formes longues et commentaire de tête : tous refusés sans être
/// envoyés, par `exec` comme par `query`. La transaction reste ouverte : une contrainte
/// violée ensuite n'annule que son instruction (résolution ABORT), et le `COMMIT` valide
/// toutes les écritures de la transaction, sur la même session.
#[tokio::test]
async fn control_statements_are_refused_inside_a_transaction() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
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
        "COMMIT",
        "BEGIN IMMEDIATE",
        "rollback transaction",
        "END",
        "/* fin */ COMMIT",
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
    let duplicate = transaction
        .exec(insert_account(1, "dup"))
        .await
        .expect_err("clé primaire en double");
    assert_eq!(duplicate.kind(), DbErrorKind::ConstraintViolation);
    transaction
        .exec(insert_account(2, "beta"))
        .await
        .expect("insertion");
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
}

/// DOCT-120 : `SAVEPOINT sp1` ou `RELEASE SAVEPOINT sp1` à la main entreraient en
/// collision avec le nommage des savepoints du DBAL : refusés, le savepoint annulé ne
/// défait que ses écritures.
#[tokio::test]
async fn control_statements_are_refused_inside_a_savepoint() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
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

    drop(lease);
    let mut next = pool.acquire().await.expect("acquire");
    assert_eq!(texts(&read_all(&mut next, labels()).await), ["alpha"]);
}

/// DOCT-120 : SQLite exécute chaque instruction d'une chaîne (constat sur
/// `Lease::exec`), d'où l'examen de chacune dans une transaction : `INSERT …; COMMIT`
/// est refusé en entier, son `INSERT` n'est pas exécuté. Le corps d'un trigger, découpé
/// comme le fait `sqlite3_complete`, reste accepté.
#[tokio::test]
async fn every_statement_of_a_sqlite_string_is_examined() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");
    lease
        .exec(Query::new(
            P,
            "INSERT INTO account (id, label) VALUES (10, 'x'); \
             INSERT INTO account (id, label) VALUES (11, 'y')",
        ))
        .await
        .expect("deux instructions");
    assert_eq!(
        single_integer(&read_all(&mut lease, count()).await),
        2,
        "les deux instructions sont exécutées"
    );

    let mut transaction = lease.begin(P).await.expect("begin");
    let error = transaction
        .exec(Query::new(
            P,
            "INSERT INTO account (id, label) VALUES (1, 'alpha'); COMMIT",
        ))
        .await
        .expect_err("COMMIT en seconde instruction");
    assert!(is_refused_control(&error), "{error:?}");
    transaction
        .exec(Query::new(
            P,
            "CREATE TRIGGER shout AFTER INSERT ON account BEGIN \
             UPDATE account SET label = upper(label) WHERE id = new.id; END",
        ))
        .await
        .expect("trigger accepté");
    transaction
        .exec(insert_account(2, "beta"))
        .await
        .expect("insertion");
    transaction.commit().await.expect("commit");

    drop(lease);
    let mut next = pool.acquire().await.expect("acquire");
    assert_eq!(
        texts(&read_all(&mut next, labels()).await),
        ["BETA", "x", "y"],
        "l'INSERT refusé n'est pas exécuté ; le trigger agit"
    );
}

/// DOCT-119, au niveau du pilote : sans transaction ouverte (close ici par `ROLLBACK` ou
/// `COMMIT` envoyé par `Lease::exec`, hors de toute `Transaction`), SQLite refuse le
/// `COMMIT` (« cannot commit - no transaction is active »). Le moteur est lu en
/// autocommit : l'issue est qualifiée d'inconnue, jamais validée ni annulée, et l'état
/// suivi reste à vérifier. `SQLITE_ERROR` est générique : la catégorie reste `Driver`,
/// là où PostgreSQL rend `TransactionState`. DOCT-121 : les formes longues du `COMMIT`
/// (`COMMIT TRANSACTION`, `END TRANSACTION`) sont qualifiées comme lui.
#[tokio::test]
async fn a_commit_without_an_open_transaction_has_an_unknown_outcome() {
    for commit in ["COMMIT", "COMMIT TRANSACTION", "end transaction;"] {
        for (closer, durable) in [("ROLLBACK", vec![]), ("COMMIT", vec!["alpha"])] {
            let case = format!("{closer} puis {commit}");
            let db = TempDb::new();
            let pool = pool(Driver::file(&db.0), 1);
            let mut lease = pool.acquire().await.expect("acquire");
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
            assert_eq!(error.kind(), DbErrorKind::Driver, "{case}");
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
}

/// DOCT-121 : les formes longues de la grammaire SQLite (`BEGIN [DEFERRED | IMMEDIATE |
/// EXCLUSIVE] TRANSACTION`, `COMMIT TRANSACTION`, `END TRANSACTION`, `ROLLBACK
/// TRANSACTION`), envoyées par `Lease::exec`, sont suivies comme leurs formes courtes :
/// la transaction est vue ouverte, puis close, et la session est rendue sans remise en
/// état, sur la même connexion.
#[tokio::test]
async fn long_control_forms_are_tracked_without_a_reset() {
    for (begin, end, durable) in [
        ("BEGIN TRANSACTION", "COMMIT TRANSACTION", vec!["alpha"]),
        (
            "begin immediate transaction;",
            "END TRANSACTION",
            vec!["alpha"],
        ),
        (
            "BEGIN EXCLUSIVE TRANSACTION",
            "rollback transaction",
            vec![],
        ),
    ] {
        let db = TempDb::new();
        let pool = pool(Driver::file(&db.0), 1);
        let mut lease = pool.acquire().await.expect("acquire");
        lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

        lease.exec(Query::new(P, begin)).await.expect(begin);
        assert_eq!(
            lease.session().transaction_state(),
            TransactionState::Open,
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
}

/// DOCT-121 : un `;` dans un littéral ne fait pas d'une écriture une instruction de
/// contrôle. L'état suivi ne change pas, hors transaction comme dans une transaction
/// ouverte par `Lease::exec`, et la session est rendue sans remise en état.
#[tokio::test]
async fn a_semicolon_in_a_literal_is_not_a_control_statement() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

    lease
        .exec(Query::new(
            P,
            "INSERT INTO account (id, label) VALUES (1, 'a;b')",
        ))
        .await
        .expect("insertion");
    assert_eq!(
        lease.session().transaction_state(),
        TransactionState::Closed
    );
    lease.exec(Query::new(P, "BEGIN")).await.expect("BEGIN");
    lease
        .exec(Query::new(
            P,
            "UPDATE account SET label = 'c;d' WHERE id = 1",
        ))
        .await
        .expect("mise à jour");
    assert_eq!(lease.session().transaction_state(), TransactionState::Open);
    lease.exec(Query::new(P, "COMMIT")).await.expect("COMMIT");
    assert!(!lease.session().needs_reset(), "aucune remise en état");

    drop(lease);
    let mut next = pool.acquire().await.expect("acquire");
    assert_eq!(pool.connector().opened(), 1);
    assert_eq!(texts(&read_all(&mut next, labels()).await), ["c;d"]);
}

/// DOCT-119 : une résolution de conflit `ROLLBACK` annule toute la transaction au moteur,
/// sans que la session le sache ; l'écriture suivante part en autocommit et devient
/// durable. Le `COMMIT` est refusé, le moteur lu en autocommit : jamais rapporté annulé,
/// l'issue est inconnue.
#[tokio::test]
async fn a_transaction_rolled_back_by_the_engine_has_an_unknown_commit_outcome() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease.exec(Query::new(P, ACCOUNT)).await.expect("schéma");

    let mut transaction = lease.begin(P).await.expect("begin");
    transaction
        .exec(insert_account(1, "alpha"))
        .await
        .expect("insertion");
    let conflict = transaction
        .exec(Query::new(
            P,
            "INSERT OR ROLLBACK INTO account (id, label) VALUES (1, 'dup')",
        ))
        .await
        .expect_err("clé primaire en double, résolution ROLLBACK");
    assert_eq!(conflict.kind(), DbErrorKind::ConstraintViolation);
    transaction
        .exec(insert_account(2, "beta"))
        .await
        .expect("écriture partie en autocommit");
    let error = transaction
        .commit()
        .await
        .expect_err("transaction déjà annulée par le moteur");
    assert_eq!(error.commit_outcome(), Some(CommitOutcome::Unknown));
    assert!(error.cleanup().is_none(), "aucune remise en état tentée");
    assert!(lease.session().needs_reset(), "session à remettre en état");

    drop(lease);
    let mut next = pool.acquire().await.expect("acquire");
    assert_eq!(
        pool.connector().opened(),
        1,
        "session remise en état, pas remplacée"
    );
    assert_eq!(
        texts(&read_all(&mut next, labels()).await),
        ["beta"],
        "l'écriture d'après l'annulation est durable : « annulée » serait faux"
    );
}

/// DOCT-119, écart propre au moteur : sous la résolution de conflit par défaut (ABORT),
/// une contrainte violée n'annule que l'instruction, la transaction reste ouverte et son
/// `COMMIT` valide les autres écritures. PostgreSQL, lui, avorte la transaction et refuse
/// le `COMMIT` (`25P02`). Les résolutions `ROLLBACK` et certaines erreurs du moteur
/// annulent toute la transaction (test précédent).
#[tokio::test]
async fn a_failed_statement_does_not_abort_the_transaction() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 1);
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
    assert_eq!(duplicate.kind(), DbErrorKind::ConstraintViolation);
    transaction
        .commit()
        .await
        .expect("résolution ABORT : seule l'instruction refusée est annulée");

    drop(lease);
    let mut next = pool.acquire().await.expect("acquire");
    assert_eq!(texts(&read_all(&mut next, labels()).await), ["alpha"]);
}

/// `SQLITE_BUSY_SNAPSHOT` : en WAL, une transaction qui a lu avant une écriture validée
/// ailleurs ne peut plus écrire. Le refus est immédiat (aucune attente du délai
/// `busy_timeout`), transitoire, et la transaction rejouée réussit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_snapshot_is_an_immediate_transient_serialization_failure() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 2);
    let mut reader = pool.acquire().await.expect("acquire");
    let mut writer = pool.acquire().await.expect("acquire");
    reader.exec(Query::new(P, ACCOUNT)).await.expect("schéma");
    reader
        .exec(insert_account(1, "initiale"))
        .await
        .expect("insert");

    let mut transaction = reader.begin(P).await.expect("begin");
    let snapshot = transaction.query(labels()).await.expect("query");
    assert_eq!(
        texts(&snapshot.fetchAllNumeric(BOUND).await.unwrap()),
        ["initiale"]
    );
    writer
        .exec(relabel(1, "validée ailleurs"))
        .await
        .expect("écriture concurrente");

    let started = Instant::now();
    let error = transaction
        .exec(relabel(1, SENSITIVE))
        .await
        .expect_err("instantané périmé");
    assert!(started.elapsed() < Duration::from_secs(1), "sans attente");
    assert_eq!(error.kind(), DbErrorKind::SerializationFailure);
    assert_eq!(error.code(), Some("517"), "SQLITE_BUSY_SNAPSHOT");
    assert!(error.is_transient());
    assert_redacted(&error);
    transaction.rollback().await.expect("rollback");

    let mut retry = reader.begin(P).await.expect("begin");
    retry
        .exec(relabel(1, SENSITIVE))
        .await
        .expect("transaction rejouée");
    retry.commit().await.expect("commit");
    assert_eq!(texts(&read_all(&mut writer, labels()).await), [SENSITIVE]);
}

/// Isolation SQLite en WAL : une transaction `BEGIN` (différée) prend son instantané à
/// sa première lecture, pas à son ouverture, puis le garde jusqu'à sa fin. Les
/// écrivains, eux, sont sérialisés (`round_trip.rs`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_transaction_keeps_the_snapshot_of_its_first_read() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 2);
    let mut reader = pool.acquire().await.expect("acquire");
    let mut writer = pool.acquire().await.expect("acquire");
    reader.exec(Query::new(P, ACCOUNT)).await.expect("schéma");
    reader
        .exec(insert_account(1, "initiale"))
        .await
        .expect("insert");

    let mut transaction = reader.begin(P).await.expect("begin");
    writer
        .exec(insert_account(2, "avant la première lecture"))
        .await
        .expect("insert");
    let first = transaction.query(count()).await.expect("query");
    assert_eq!(single_integer(&first.fetchAllNumeric(1).await.unwrap()), 2);
    writer
        .exec(insert_account(3, "après la première lecture"))
        .await
        .expect("insert");
    let again = transaction.query(count()).await.expect("query");
    assert_eq!(
        single_integer(&again.fetchAllNumeric(1).await.unwrap()),
        2,
        "instantané figé"
    );
    transaction.commit().await.expect("commit");
    assert_eq!(single_integer(&read_all(&mut reader, count()).await), 3);
}

fn decimal(text: &str, precision: u8, scale: u8) -> Decimal {
    Decimal::parse(text, precision, scale).expect("décimal")
}

const AMOUNT: ValueType = ValueType::Decimal {
    precision: 10,
    scale: 2,
};

/// Représentations de stockage SQLite : un booléen est un entier `0`/`1`, un décimal un
/// texte à échelle fixe. Sans type attendu, ils se relisent sous leur stockage ; avec
/// lui, en booléen et en décimal exact. Une colonne d'affinité `NUMERIC` change le texte
/// décimal en réel : le décimal exact y est refusé (un entier s'y relit exactement), et
/// un réel entier y devient entier, relu flottant si on l'attend.
#[tokio::test]
async fn storage_representations_need_the_expected_type() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.expect("acquire");
    lease
        .exec(Query::new(
            P,
            "CREATE TABLE stored (id INTEGER PRIMARY KEY, flag INTEGER NULL, \
             amount TEXT NULL, loose NUMERIC NULL)",
        ))
        .await
        .expect("schéma");
    let insert = |id: i64, flag: Value, amount: Value, loose: Value| {
        Query::new(
            P,
            "INSERT INTO stored (id, flag, amount, loose) VALUES (?, ?, ?, ?)",
        )
        .with_params(vec![Value::from(id), flag, amount, loose])
    };
    for query in [
        insert(
            1,
            Value::Boolean(true),
            Value::from(decimal("12.50", 10, 2)),
            Value::from(decimal("12.50", 10, 2)),
        ),
        insert(
            2,
            Value::Boolean(false),
            Value::from(decimal("-0.05", 10, 2)),
            Value::from(decimal("3", 1, 0)),
        ),
        insert(3, Value::Integer(2), Value::Null(AMOUNT), Value::Float(2.0)),
    ] {
        lease.exec(query).await.expect("insert lié");
    }

    let storage = Query::new(
        P,
        "SELECT typeof(flag) || ' ' || typeof(amount) || ' ' || typeof(loose) AS t \
         FROM stored ORDER BY id",
    )
    .expecting(columns(&[("t", ValueType::Text)]));
    assert_eq!(
        texts(&read_all(&mut lease, storage).await),
        [
            "integer text real",
            "integer text integer",
            "integer null integer"
        ]
    );

    let stored = |expected: Option<Arc<[Column]>>| {
        let query = Query::new(
            P,
            "SELECT flag, amount FROM stored WHERE id < 3 ORDER BY id",
        );
        match expected {
            Some(expected) => query.expecting(expected),
            None => query,
        }
    };
    let rows = read_all(&mut lease, stored(None)).await;
    assert_eq!(rows[0].values(), [Value::Integer(1), Value::from("12.50")]);
    assert_eq!(rows[1].values(), [Value::Integer(0), Value::from("-0.05")]);
    let typed = columns(&[("flag", ValueType::Boolean), ("amount", AMOUNT)]);
    let rows = read_all(&mut lease, stored(Some(typed))).await;
    assert_eq!(
        rows[0].values(),
        [Value::Boolean(true), Value::from(decimal("12.50", 10, 2))]
    );
    assert_eq!(
        rows[1].values(),
        [Value::Boolean(false), Value::from(decimal("-0.05", 10, 2))]
    );

    let loose = |id: i64, value_type: ValueType| {
        Query::new(P, "SELECT loose FROM stored WHERE id = ?")
            .with_params(vec![Value::from(id)])
            .expecting(columns(&[("loose", value_type)]))
    };
    let error = read(&mut lease, loose(1, AMOUNT))
        .await
        .expect_err("réel inexact");
    assert_eq!(
        conversion_kind(&error),
        Some(ConversionErrorKind::TypeMismatch)
    );
    assert_eq!(
        read_all(&mut lease, loose(2, AMOUNT)).await[0].values(),
        [Value::from(decimal("3.00", 10, 2))]
    );
    assert_eq!(
        read_all(&mut lease, loose(3, ValueType::Float)).await[0].values(),
        [Value::Float(2.0)]
    );
    assert_eq!(
        read_all(&mut lease, loose(3, ValueType::Integer)).await[0].values(),
        [Value::Integer(2)]
    );

    let flag = Query::new(P, "SELECT flag FROM stored WHERE id = 3")
        .expecting(columns(&[("flag", ValueType::Boolean)]));
    let error = read(&mut lease, flag).await.expect_err("ni 0 ni 1");
    assert_eq!(
        conversion_kind(&error),
        Some(ConversionErrorKind::Malformed)
    );
}
