//! R3.2 : frontière du dialecte sur SQLite réel (docs/moteur-rust.md § R3.2). Les
//! fragments rendus par la plateforme (échappement, pagination, `RETURNING`) sont
//! exécutés ; la clé générée et les lignes affectées se lisent sur la connexion qui les
//! a produites, y compris quand deux sessions insèrent en alternance ; un nombre de
//! marqueurs faux est refusé avant exécution. Données synthétiques, tables
//! `sales_order` et `order_line` du jeu `commerce-v1`.

use doctrust_dbal::pool::Pool;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, DbErrorKind, Identifier, Operation, Platform, QueryError, Row, Value, ValueType,
};
use doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver;
use doctrust_driver_sqlite::TokioTimer;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const P: Platform = Platform::Sqlite;

/// Schéma SQLite de `commerce-v1` (X1.1) : `order_line.id` est l'alias du rowid.
const SALES_ORDER: &str = "CREATE TABLE sales_order (id INTEGER PRIMARY KEY, customer_id INTEGER NULL REFERENCES customer (id) DEFERRABLE INITIALLY IMMEDIATE, amount_minor INTEGER NOT NULL)";
const ORDER_LINE: &str = "CREATE TABLE order_line (id INTEGER PRIMARY KEY, order_id INTEGER NOT NULL REFERENCES sales_order (id) DEFERRABLE INITIALLY IMMEDIATE, sku TEXT NOT NULL, quantity INTEGER NOT NULL CHECK (quantity > 0))";
const CUSTOMER: &str = "CREATE TABLE customer (id INTEGER PRIMARY KEY, name TEXT NOT NULL)";

const BOUND: usize = 100;

fn pool(driver: Driver, size: usize) -> Pool<Driver, TokioTimer> {
    Pool::new(
        driver,
        TokioTimer,
        NonZeroUsize::new(size).unwrap(),
        Duration::from_secs(2),
    )
}

fn schema() -> [Query; 4] {
    [
        Query::new(P, CUSTOMER),
        Query::new(P, SALES_ORDER),
        Query::new(P, ORDER_LINE),
        Query::new(
            P,
            "INSERT INTO sales_order (id, customer_id, amount_minor) VALUES (1, NULL, 100)",
        ),
    ]
}

/// Ligne de commande sans clé fournie : le moteur la génère.
fn insert_line(sku: &str) -> Query {
    Query::new(
        P,
        "INSERT INTO order_line (order_id, sku, quantity) VALUES (1, ?, 1)",
    )
    .with_params(vec![sku.into()])
}

/// Même insertion, clé rendue par `RETURNING`.
fn insert_line_returning(sku: &str) -> Query {
    let id = Identifier::new("id").unwrap();
    let sql = format!(
        "INSERT INTO order_line (order_id, sku, quantity) VALUES (1, ?, 1){}",
        P.platform().returning_clause(&[id]).expect("une colonne")
    );
    Query::new(P, sql)
        .with_params(vec![sku.into()])
        .expecting(Arc::from([Column::new("id", ValueType::Integer)]))
}

fn sku_of(id: i64) -> Query {
    Query::new(P, "SELECT sku FROM order_line WHERE id = ?")
        .with_params(vec![id.into()])
        .expecting(Arc::from([Column::new("sku", ValueType::Text)]))
}

fn integers(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.get(0) {
            Ok(Value::Integer(n)) => *n,
            other => panic!("entier attendu, reçu {other:?}"),
        })
        .collect()
}

fn text(rows: &[Row]) -> String {
    match rows {
        [row] => match row.get(0) {
            Ok(Value::Text(text)) => text.clone(),
            other => panic!("texte attendu, reçu {other:?}"),
        },
        _ => panic!("une ligne attendue, reçu {}", rows.len()),
    }
}

/// Fichier de base temporaire, supprimé avec ses journaux WAL.
struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "doctrust-r32-{}-{}.sqlite",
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
fn the_schema_is_the_commerce_v1_dataset() {
    let dataset = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/fixtures/datasets/commerce-v1.json"
    ))
    .unwrap();
    for table in [CUSTOMER, SALES_ORDER, ORDER_LINE] {
        assert!(dataset.contains(table), "{table}");
    }
}

#[tokio::test]
async fn returning_gives_the_generated_key() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    let mut keys = Vec::new();
    for sku in ["SKU-A", "SKU-B"] {
        let rows = lease.query(insert_line_returning(sku)).await.unwrap();
        keys.extend(integers(&rows.fetchAllNumeric(BOUND).await.unwrap()));
    }
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1]);
    let rows = lease.query(sku_of(keys[1])).await.unwrap();
    assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), "SKU-B");
}

#[tokio::test]
async fn last_insert_id_reads_the_key_of_the_insert() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    let error = lease.lastInsertId().await.unwrap_err();
    assert_eq!(error.kind(), DbErrorKind::NoIdentityValue);
    assert_eq!(error.operation(), Operation::LastInsertId);

    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    assert_eq!(lease.exec(insert_line("SKU-A")).await.unwrap(), 1);
    let key = lease.lastInsertId().await.unwrap();
    let rows = lease.query(sku_of(key)).await.unwrap();
    assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), "SKU-A");

    // RETURNING et lastInsertId désignent la même ligne.
    let rows = lease.query(insert_line_returning("SKU-B")).await.unwrap();
    let returned = integers(&rows.fetchAllNumeric(BOUND).await.unwrap());
    assert_eq!(returned, [lease.lastInsertId().await.unwrap()]);
}

/// La clé lue est celle de la session, pas la dernière de la base : deux sessions
/// insèrent en alternance, puis en parallèle.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_concurrent_session_reads_its_own_key() {
    let db = TempDb::new();
    let pool = pool(Driver::file(&db.0), 2);
    let mut first = pool.acquire().await.unwrap();
    let mut second = pool.acquire().await.unwrap();
    for statement in schema() {
        first.exec(statement).await.unwrap();
    }

    first.exec(insert_line("A-1")).await.unwrap();
    second.exec(insert_line("B-1")).await.unwrap();
    let (a, b) = (
        first.lastInsertId().await.unwrap(),
        second.lastInsertId().await.unwrap(),
    );
    assert!(a < b, "la seconde insertion est la plus récente de la base");
    let rows = first.query(sku_of(a)).await.unwrap();
    assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), "A-1");

    async fn run(
        lease: &mut doctrust_dbal::pool::Lease<'_, Driver, TokioTimer>,
        tag: &str,
    ) -> Vec<(i64, i64, String)> {
        let mut seen = Vec::new();
        for n in 0..20 {
            let sku = format!("{tag}-{n}");
            let rows = lease.query(insert_line_returning(&sku)).await.unwrap();
            let [returned] = integers(&rows.fetchAllNumeric(BOUND).await.unwrap())[..] else {
                panic!("une clé attendue");
            };
            let last = lease.lastInsertId().await.unwrap();
            seen.push((returned, last, sku));
        }
        seen
    }
    let (left, right) = tokio::join!(run(&mut first, "A"), run(&mut second, "B"));
    let mut keys = Vec::new();
    for (returned, last, sku) in left.into_iter().chain(right) {
        assert_eq!(returned, last, "{sku}");
        let rows = first.query(sku_of(returned)).await.unwrap();
        assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), sku);
        keys.push(returned);
    }
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 40, "clés distinctes");
}

#[tokio::test]
async fn exec_returns_the_rows_affected_on_its_connection() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    for sku in ["A", "B", "C"] {
        lease.exec(insert_line(sku)).await.unwrap();
    }
    let update = Query::new(
        P,
        "UPDATE order_line SET quantity = quantity + ? WHERE order_id = ?",
    )
    .with_params(vec![2_i64.into(), 1_i64.into()]);
    assert_eq!(lease.exec(update).await.unwrap(), 3);
    let none =
        Query::new(P, "DELETE FROM order_line WHERE order_id = ?").with_params(vec![99_i64.into()]);
    assert_eq!(lease.exec(none).await.unwrap(), 0);
}

#[tokio::test]
async fn the_rendered_pagination_runs() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    for sku in ["A", "B", "C", "D"] {
        lease.exec(insert_line(sku)).await.unwrap();
    }
    let base = "SELECT id FROM order_line ORDER BY id";
    let page = |limit, offset| {
        Query::new(P, P.platform().modifyLimitQuery(base, limit, offset))
            .expecting(Arc::from([Column::new("id", ValueType::Integer)]))
    };
    for (limit, offset, expected) in [
        (None, 0, vec![1, 2, 3, 4]),
        (Some(2), 0, vec![1, 2]),
        (Some(2), 1, vec![2, 3]),
        (None, 3, vec![4]),
    ] {
        let rows = lease.query(page(limit, offset)).await.unwrap();
        assert_eq!(
            integers(&rows.fetchAllNumeric(BOUND).await.unwrap()),
            expected,
            "{limit:?} {offset}"
        );
    }
}

#[tokio::test]
async fn a_quoted_identifier_with_quotes_and_utf8_runs() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    let platform = P.platform();
    let table = platform.quoteSingleIdentifier(r#"ligne "spéciale""#);
    let column = platform.quoteSingleIdentifier(r#"libellé"#);
    lease
        .exec(Query::new(
            P,
            format!("CREATE TABLE {table} ({column} TEXT NOT NULL)"),
        ))
        .await
        .unwrap();
    lease
        .exec(
            Query::new(P, format!("INSERT INTO {table} ({column}) VALUES (?)"))
                .with_params(vec!["été".into()]),
        )
        .await
        .unwrap();
    let rows = lease
        .query(
            Query::new(P, format!("SELECT {column} FROM {table}"))
                .expecting(Arc::from([Column::new("libellé", ValueType::Text)])),
        )
        .await
        .unwrap();
    assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), "été");
}

#[tokio::test]
async fn a_marker_count_mismatch_is_refused_before_execution() {
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    let wrong = Query::new(
        P,
        "INSERT INTO order_line (order_id, sku, quantity) VALUES (1, ?, ?)",
    )
    .with_params(vec!["SKU".into()]);
    let error = lease.exec(wrong).await.unwrap_err();
    assert_eq!(error.kind(), DbErrorKind::Driver);
    assert_eq!(error.operation(), Operation::Execute);
    let cause = error
        .causes()
        .find_map(|c| c.downcast_ref::<QueryError>())
        .expect("cause QueryError");
    assert_eq!(
        *cause,
        QueryError::ParameterCount {
            declared: 2,
            bound: 1
        }
    );
    assert!(!error.to_string().contains("SKU"), "{error}");

    let count = Query::new(P, "SELECT COUNT(*) FROM order_line")
        .expecting(Arc::from([Column::new("n", ValueType::Integer)]));
    let rows = lease.query(count).await.unwrap();
    assert_eq!(integers(&rows.fetchAllNumeric(BOUND).await.unwrap()), [0]);
}

#[tokio::test]
async fn declared_savepoint_capabilities_run() {
    let platform = P.platform();
    assert!(platform.supportsSavepoints() && platform.supportsReleaseSavepoints());
    assert!(platform.supportsIdentityColumns());
    let pool = pool(Driver::memory(), 1);
    let mut lease = pool.acquire().await.unwrap();
    for statement in schema() {
        lease.exec(statement).await.unwrap();
    }
    let mut outer = lease.begin(P).await.unwrap();
    let mut inner = outer.savepoint().await.unwrap();
    inner.exec(insert_line("SP")).await.unwrap();
    let key = inner.lastInsertId().await.unwrap();
    inner.commit().await.unwrap(); // RELEASE SAVEPOINT
    outer.commit().await.unwrap();
    let rows = lease.query(sku_of(key)).await.unwrap();
    assert_eq!(text(&rows.fetchAllNumeric(BOUND).await.unwrap()), "SP");
}
