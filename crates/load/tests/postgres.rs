//! X1.3 sur PostgreSQL (instance de `tools/db/postgres-test.sh`, rôle non privilégié),
//! dans un schéma neuf supprimé à la fin. Données synthétiques.
//!
//! - X1.3.a : écritures par lots déterministes et état final vérifié.
//! - X1.3.b : page, export incrémental et jointure, avec leurs compteurs, identiques à
//!   ceux de SQLite au marqueur près.
//! - X1.3.c : worker durable avec ses fautes, consommateur lent et insertion à volume
//!   croissant ; lots identiques à ceux de SQLite.
//!
//! Le DSN vient de `ORM_TEST_POSTGRES_URL`. Avec la feature `test-postgres`, son absence
//! fait échouer chaque test ; sans elle, les tests sont compilés et déclarés ignorés.

mod support;

use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{Platform, Value};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use support::*;

const ENGINE: &str = "postgres";
/// SQLSTATE unique_violation.
const DUPLICATE: (&str, &str) = ("sql_state", "23505");
const MISSING: &str = "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` \
                       puis passer son fichier par --env-file (docs/moteur-rust.md § R3.3)";

/// DSN de l'instance de test ; sous la feature `test-postgres`, son absence échoue.
fn server() -> Option<String> {
    match std::env::var(POSTGRES_URL) {
        Ok(url) if !url.trim().is_empty() => Some(url),
        _ if cfg!(feature = "test-postgres") => panic!("{MISSING}"),
        _ => None,
    }
}

/// Schéma annoncé par le programme sur stderr.
fn schema_of(stderr: &str) -> String {
    let start = stderr.find("x13_").expect("schéma annoncé sur stderr");
    stderr[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// Le schéma existe-t-il encore ?
fn schema_exists(url: &str, schema: &str) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("environnement Tokio");
    runtime.block_on(async {
        let mut session = Driver::from_url(url)
            .expect("DSN")
            .connect()
            .await
            .expect("connexion");
        let query = Query::new(
            Platform::Postgres,
            "SELECT count(*) FROM pg_namespace WHERE nspname = $1",
        )
        .with_params(vec![Value::from(schema)]);
        let mut result = DbalResult::new(session.query(query).await.expect("lecture"));
        let row = result
            .fetchNumeric()
            .await
            .expect("ligne")
            .expect("une ligne");
        matches!(row.get(0), Ok(Value::Integer(1)))
    })
}

/// Mot de passe du DSN (`scheme://role:mot-de-passe@hôte…`), s'il en porte un.
fn password_of(url: &str) -> Option<&str> {
    let (credentials, _) = url.split_once("://")?.1.rsplit_once('@')?;
    credentials
        .split_once(':')
        .map(|(_, password)| password)
        .filter(|password| !password.is_empty())
}

/// Lance la charge d'écriture et vérifie ce que vérifie [`left_nothing`].
fn writes_on_server(rows: u64, batch: u64, incomplete: Option<u64>) -> Option<Run> {
    let url = server()?;
    let run = writes_ok(ENGINE, rows, batch, incomplete, &[]);
    left_nothing(&url, &run);
    Some(run)
}

/// Lance la charge de lecture et vérifie ce que vérifie [`left_nothing`].
fn reads_on_server(roots: u64, fanout: u64, chunk: u64, mode: Option<&str>) -> Option<Run> {
    let url = server()?;
    let run = reads_ok(ENGINE, roots, fanout, chunk, mode, &[]);
    left_nothing(&url, &run);
    Some(run)
}

/// Le schéma de la charge a disparu ; ni le DSN ni son mot de passe ne sont sortis.
fn left_nothing(url: &str, run: &Run) {
    let schema = schema_of(&run.stderr);
    assert!(!schema_exists(url, &schema), "schéma {schema} laissé");
    for secret in std::iter::once(url).chain(password_of(url)) {
        assert!(
            !run.stdout.contains(secret) && !run.stderr.contains(secret),
            "DSN ou mot de passe écrit par le programme"
        );
    }
}

#[test]
fn the_password_is_read_from_the_dsn() {
    assert_eq!(
        password_of("postgres://role:s3cret@db:5432/base?sslmode=disable"),
        Some("s3cret")
    );
    assert_eq!(password_of("postgres://role@db/base"), None);
    assert_eq!(password_of("postgres://role:@db/base"), None);
    assert_eq!(password_of("db/base"), None);
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn twenty_thousand_entries_are_written_in_batches_and_verified() {
    let Some(run) = writes_on_server(20_000, 500, None) else {
        return;
    };
    check_writes(&run.events, 20_000, 500, None, DUPLICATE);
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn an_incomplete_batch_is_rolled_back_entirely_and_the_load_goes_on() {
    for (rows, incomplete) in [(2_000, 2), (1_203, 2), (2_000, 0)] {
        let Some(run) = writes_on_server(rows, 500, Some(incomplete)) else {
            return;
        };
        check_writes(&run.events, rows, 500, Some(incomplete), DUPLICATE);
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn two_runs_give_the_same_trace_apart_from_measures() {
    let Some(first) = writes_on_server(3_000, 500, Some(1)) else {
        return;
    };
    let second = writes_on_server(3_000, 500, Some(1)).expect("serveur");
    assert_eq!(
        without_measures(&first.events),
        without_measures(&second.events)
    );
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn the_reads_return_their_rows_and_counters_in_both_modes() {
    for mode in ["stream", "buffered"] {
        let Some(run) = reads_on_server(250, 3, 100, Some(mode)) else {
            return;
        };
        check_reads(&run.events, ENGINE, 250, 3, 100, mode);
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn the_reads_match_sqlite_apart_from_their_markers() {
    for (roots, fanout, chunk) in [(250, 3, 100), (200, 1, 100), (42, 50, 500)] {
        let Some(server) = reads_on_server(roots, fanout, chunk, None) else {
            return;
        };
        check_reads(&server.events, ENGINE, roots, fanout, chunk, "stream");
        let file = reads_ok("sqlite", roots, fanout, chunk, None, &[]);
        assert_eq!(
            reads_with_neutral_markers(&server.events),
            reads_with_neutral_markers(&file.events),
            "forme {roots} × {fanout}, paquets de {chunk}"
        );
    }
}

/// Worker de 200 lots, quatre à la fois : 10 violations, 8 abandons de lecture.
const WORKER: WorkerLoad = WorkerLoad {
    requests: 200,
    concurrency: 4,
    rate: 100_000,
    keys: 8,
    corpus: 200,
    delay_us: None,
};

/// Lance une charge de worker et vérifie ce que vérifie [`left_nothing`].
fn worker_on_server(load: &WorkerLoad) -> Option<Run> {
    let url = server()?;
    let run = load.run_ok(ENGINE, &[]);
    left_nothing(&url, &run);
    Some(run)
}

/// Événements `lot` d'une trace, dans l'ordre.
fn lots(events: &[serde_json::Value]) -> Vec<serde_json::Value> {
    events
        .iter()
        .filter(|e| e["event"] == "lot")
        .map(|e| e["data"].clone())
        .collect()
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn the_worker_recovers_after_each_fault_and_matches_sqlite() {
    let Some(server) = worker_on_server(&WORKER) else {
        return;
    };
    WORKER.check(&server.events, DUPLICATE);
    let file = WORKER.run_ok("sqlite", &[]);
    assert_eq!(lots(&server.events), lots(&file.events));
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn the_slow_consumer_and_the_growth_run_on_the_server() {
    let slow = WorkerLoad {
        requests: 40,
        delay_us: Some(500),
        ..WORKER
    };
    let Some(run) = worker_on_server(&slow) else {
        return;
    };
    slow.check(&run.events, DUPLICATE);
    let url = server().expect("serveur");
    let run = growth_ok(ENGINE, 300, 100, 2_048, &[]);
    left_nothing(&url, &run);
    check_growth(&run.events, 300, 100, 2_048);
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn the_sqlx_witness_replays_every_load_with_the_same_trace() {
    let Some(url) = server() else {
        return;
    };
    let slow = WorkerLoad {
        requests: 20,
        delay_us: Some(200),
        ..WORKER
    };
    for (args, case) in [
        (writes_args(ENGINE, 2_000, 100, Some(7)), WRITES_CASE),
        (growth_args(ENGINE, 300, 100, 2_048), GROWTH_CASE),
        (
            reads_args(ENGINE, 1_000, 3, 250, Some("stream")),
            READS_CASE,
        ),
        (
            reads_args(ENGINE, 1_000, 3, 250, Some("buffered")),
            READS_CASE,
        ),
        (WORKER.args(ENGINE), WORKER_CASE),
        (slow.args(ENGINE), SLOW_CASE),
    ] {
        let run = same_as_witness(ENGINE, &args, case, &[]);
        left_nothing(&url, &run);
        if case == WORKER_CASE {
            WORKER.check(&run.events, DUPLICATE);
        }
        if case == SLOW_CASE {
            slow.check(&run.events, DUPLICATE);
        }
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn observing_the_worker_leaves_the_server_out() {
    let Some(url) = server() else {
        return;
    };
    let args = observed(&WORKER.args(ENGINE));
    let run = load_ok(ENGINE, &args, WORKER_CASE, &[]);
    left_nothing(&url, &run);
    WORKER.check(&without_observation(&run.events), DUPLICATE);
    let sqlx = load_ok(ENGINE, &witness(&args), WORKER_CASE, &[]);
    left_nothing(&url, &sqlx);
    for run in [&run, &sqlx] {
        // Le serveur n'est pas dans le processus mesuré : `embedded` vaut false.
        let samples = check_observation(run, ENGINE, "lag");
        assert_eq!(samples.len() as u64, WORKER.requests);
        // Sous les deux pilotes, un lot tient au plus un bail, et celui qui vient de finir
        // a rendu le sien.
        let count = |sample: &serde_json::Value, name: &str| sample[name].as_u64().expect(name);
        assert!(
            samples
                .iter()
                .all(|s| count(s, "leased") <= count(s, "in_flight")),
            "{samples:?}"
        );
    }
}
