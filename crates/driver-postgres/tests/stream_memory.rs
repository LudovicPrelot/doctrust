//! R3.3.d : le flux PostgreSQL est mesuré (docs/moteur-rust.md § R3.3) : lignes émises,
//! tampon que l'adaptateur contrôle (`buffer_capacity`) et pic du tas, pour plusieurs
//! volumes consommés au fil de l'eau à capacité de tampon égale.
//!
//! Le pic est celui du tas Rust, compté par l'allocateur de `tests/support/counting_alloc.rs`
//! (fils de SQLx compris). Le serveur garde ses propres tampons hors du processus ; le
//! RSS du processus est affiché à titre informatif. Données synthétiques, générées par le
//! moteur ; DSN de `ORM_TEST_POSTGRES_URL`, comme `round_trip.rs`.

#[path = "../../../tests/support/counting_alloc.rs"]
mod counting_alloc;

use counting_alloc::{exclusive, peak_since, reset_peak, rss_kib};
use doctrust_dbal::pool::{Lease, Pool};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{Column, Platform, Value, ValueType};
use doctrust_driver_postgres::Driver::PgSQL::Connection::ROW_BUFFER;
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver;
use doctrust_driver_postgres::TokioTimer;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

const P: Platform = Platform::Postgres;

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

const VOLUMES: [usize; 3] = [1_000, 10_000, 100_000];

/// Écart toléré entre le pic du plus petit volume et celui du plus grand : sur 99 000
/// lignes d'écart, une rétention de plus de 0,17 octet par ligne est détectée.
const SLACK: usize = 16 * 1024;

type PgLease<'p> = Lease<'p, Driver, TokioTimer>;

/// `volume` lignes générées par le moteur : un entier et un texte synthétique.
fn series(volume: usize) -> Query {
    Query::new(
        P,
        "SELECT i, 'ligne-synthetique-' || lpad(i::text, 8, '0') AS label \
         FROM generate_series(1::int8, $1) AS s (i)",
    )
    .with_params(vec![Value::from(volume as i64)])
    .expecting(Arc::from([
        Column::new("i", ValueType::Integer),
        Column::new("label", ValueType::Text),
    ]))
}

/// Mesure d'un flux consommé au fil de l'eau.
#[derive(Debug)]
struct Measure {
    volume: usize,
    emitted: usize,
    buffer: usize,
    peak: usize,
    rss: Option<(u64, u64)>,
}

/// Consomme `volume` lignes une à une, sans les retenir.
async fn stream(lease: &mut PgLease<'_>, volume: usize) -> Measure {
    let base = reset_peak();
    let mut rows = lease.query(series(volume)).await.expect("query");
    let buffer = rows.buffer_capacity();
    let (mut emitted, mut sum) = (0_usize, 0_i64);
    while let Some(row) = rows.fetchNumeric().await.expect("ligne") {
        match row.get(0) {
            Ok(Value::Integer(i)) => sum += i,
            other => panic!("entier attendu, reçu {other:?}"),
        }
        emitted += 1;
    }
    drop(rows);
    let peak = peak_since(base);
    let n = volume as i64;
    assert_eq!(
        sum,
        n * (n + 1) / 2,
        "{volume} : chaque ligne émise une fois"
    );
    Measure {
        volume,
        emitted,
        buffer,
        peak,
        rss: rss_kib(),
    }
}

/// Témoin : la lecture complète retient toutes les lignes ; pic mesuré avant libération.
async fn collect(lease: &mut PgLease<'_>, volume: usize) -> usize {
    let base = reset_peak();
    let rows = lease.query(series(volume)).await.expect("query");
    let all = rows
        .fetchAllNumeric(volume)
        .await
        .expect("lecture complète");
    assert_eq!(all.len(), volume);
    let peak = peak_since(base);
    drop(all);
    peak
}

/// La mémoire d'un flux consommé au fil de l'eau ne croît pas avec le volume : chaque
/// ligne est émise une fois, le tampon reste d'une ligne, et le pic du plus grand
/// volume dépasse celui du plus petit de `SLACK` au plus. La lecture complète du plus
/// grand volume, elle, dépasse dix fois ce pic : la mesure voit bien la rétention des
/// lignes.
#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
)]
fn the_memory_of_a_consumed_stream_does_not_grow_with_its_volume() {
    let _measuring = exclusive();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(measure());
}

async fn measure() {
    let Some(url) = server() else { return };
    let pool = Pool::new(
        Driver::from_url(&url).expect("DSN"),
        TokioTimer,
        NonZeroUsize::new(1).unwrap(),
        Duration::from_secs(2),
    );
    let mut lease = pool.acquire().await.expect("acquire");
    // Échauffement : instruction préparée, caches et statiques paresseuses.
    stream(&mut lease, VOLUMES[0]).await;

    let mut measures = Vec::new();
    for volume in VOLUMES {
        measures.push(stream(&mut lease, volume).await);
    }
    let largest = *VOLUMES.last().unwrap();
    let collected = collect(&mut lease, largest).await;

    eprintln!("PostgreSQL, flux consommé au fil de l'eau (tas Rust ; RSS informatif) :");
    eprintln!(
        "volume | lignes émises | tampon | pic du tas (octets) | VmRSS / VmHWM du processus (Kio)"
    );
    for m in &measures {
        let rss = m
            .rss
            .map_or("n/d".to_owned(), |(rss, hwm)| format!("{rss} / {hwm}"));
        eprintln!(
            "{} | {} | {} | {} | {rss}",
            m.volume, m.emitted, m.buffer, m.peak
        );
    }
    eprintln!("témoin fetchAllNumeric({largest}) : pic du tas {collected} octets");

    for m in &measures {
        assert_eq!(m.emitted, m.volume, "lignes émises");
        assert_eq!(m.buffer, ROW_BUFFER, "lecture ligne à ligne sur la socket");
    }
    let (smallest, biggest) = (measures[0].peak, measures.last().unwrap().peak);
    assert!(
        biggest <= smallest + SLACK,
        "le pic croît avec le volume : {smallest} puis {biggest} octets"
    );
    assert!(
        collected > 10 * biggest,
        "témoin trop bas : lecture complète {collected}, flux {biggest} octets"
    );
}
