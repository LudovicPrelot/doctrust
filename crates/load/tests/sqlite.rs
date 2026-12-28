//! X1.3 sur SQLite, dans un fichier neuf supprimé à la fin. Données synthétiques.
//!
//! - X1.3.a : écritures par lots déterministes et état final vérifié.
//! - X1.3.b : page, export incrémental et jointure, avec leurs compteurs, en flux et en
//!   témoin diagnostique `buffered`.
//! - X1.3.c : worker durable (fautes injectées, nouvel emprunt après chaque échec, pool
//!   rendu), consommateur lent et insertion à volume croissant.

mod support;

use serde_json::json;
use support::*;

const ENGINE: &str = "sqlite";
/// Code étendu SQLITE_CONSTRAINT_PRIMARYKEY.
const DUPLICATE: (&str, &str) = ("engine_code", "1555");

#[test]
fn twenty_thousand_entries_are_written_in_batches_and_verified() {
    let run = writes_ok(ENGINE, 20_000, 500, None, &[]);
    check_writes(&run.events, 20_000, 500, None, DUPLICATE);
}

#[test]
fn an_incomplete_batch_is_rolled_back_entirely_and_the_load_goes_on() {
    let run = writes_ok(ENGINE, 2_000, 500, Some(2), &[]);
    check_writes(&run.events, 2_000, 500, Some(2), DUPLICATE);
    assert_eq!(
        at(&run.events, 4, "db_state")[0]["state"]["record"]["rows"],
        json!(1_500)
    );
}

#[test]
fn a_short_last_batch_and_single_entry_batches_are_written() {
    let run = writes_ok(ENGINE, 1_203, 500, Some(2), &[]);
    check_writes(&run.events, 1_203, 500, Some(2), DUPLICATE);
    let run = writes_ok(ENGINE, 3, 1, Some(1), &[]);
    check_writes(&run.events, 3, 1, Some(1), DUPLICATE);
}

#[test]
fn the_first_and_the_last_batch_can_be_incomplete() {
    for incomplete in [0, 3] {
        let run = writes_ok(ENGINE, 2_000, 500, Some(incomplete), &[]);
        check_writes(&run.events, 2_000, 500, Some(incomplete), DUPLICATE);
    }
}

#[test]
fn two_runs_give_the_same_trace_apart_from_measures() {
    let first = writes_ok(ENGINE, 3_000, 500, Some(1), &[]);
    let second = writes_ok(ENGINE, 3_000, 500, Some(1), &[]);
    assert_eq!(
        without_measures(&first.events),
        without_measures(&second.events)
    );
}

#[test]
fn the_postgres_url_is_not_needed_under_sqlite() {
    writes_ok(ENGINE, 10, 5, None, &[(POSTGRES_URL, None)]);
    reads_ok(ENGINE, 10, 1, 5, None, &[(POSTGRES_URL, None)]);
    growth_ok(ENGINE, 10, 5, 16, &[(POSTGRES_URL, None)]);
    small_worker().run_ok(ENGINE, &[(POSTGRES_URL, None)]);
}

#[test]
fn the_reads_return_their_rows_and_counters() {
    let run = reads_ok(ENGINE, 250, 3, 100, None, &[]);
    check_reads(&run.events, ENGINE, 250, 3, 100, "stream");
    // Page centrée : racines 76 à 175 ; export en 3 paquets ; 300 lignes jointes.
    let reads = at(&run.events, 0, "read");
    assert_eq!(reads[0]["rows"], json!(100));
    assert_eq!(at(&run.events, 1, "read")[0]["round_trips"], json!(3));
    assert_eq!(at(&run.events, 2, "read")[0]["rows"], json!(300));
}

#[test]
fn the_buffered_witness_reads_the_same_rows_as_the_stream() {
    let stream = reads_ok(ENGINE, 250, 3, 100, Some("stream"), &[]);
    let buffered = reads_ok(ENGINE, 250, 3, 100, Some("buffered"), &[]);
    check_reads(&buffered.events, ENGINE, 250, 3, 100, "buffered");
    let without_mode = |run: &Run| -> Vec<serde_json::Value> {
        run.events
            .iter()
            .filter(|e| e["event"] == "read")
            .map(|e| {
                let mut data = e["data"].clone();
                data.as_object_mut().expect("objet").remove("mode");
                data
            })
            .collect()
    };
    assert_eq!(without_mode(&stream), without_mode(&buffered));
}

#[test]
fn the_export_ends_on_an_empty_chunk_or_a_short_one() {
    // 200 racines en paquets de 100 : un troisième paquet, vide, clôt l'export.
    let run = reads_ok(ENGINE, 200, 1, 100, None, &[]);
    check_reads(&run.events, ENGINE, 200, 1, 100, "stream");
    // Moins de racines qu'une page, paquet plus grand que la table, fort fan-out.
    let run = reads_ok(ENGINE, 42, 50, 500, Some("buffered"), &[]);
    check_reads(&run.events, ENGINE, 42, 50, 500, "buffered");
    assert_eq!(at(&run.events, 2, "read")[0]["rows"], json!(2_100));
    // Paquets d'une racine.
    let run = reads_ok(ENGINE, 3, 2, 1, None, &[]);
    check_reads(&run.events, ENGINE, 3, 2, 1, "stream");
}

#[test]
fn two_reads_runs_give_the_same_trace_apart_from_measures() {
    let first = reads_ok(ENGINE, 150, 2, 40, None, &[]);
    let second = reads_ok(ENGINE, 150, 2, 40, None, &[]);
    assert_eq!(
        without_measures(&first.events),
        without_measures(&second.events)
    );
}

#[test]
fn a_bad_command_line_is_a_usage_failure() {
    let tmp = Scratch::new("usage");
    let base = ["--engine", "sqlite", "--scenario", "writes"];
    let with = |extra: &[&'static str]| -> Vec<&'static str> {
        base.iter().chain(extra.iter()).copied().collect()
    };
    let reads = |extra: &[&'static str]| -> Vec<&'static str> {
        ["--engine", "sqlite", "--scenario", "reads"]
            .iter()
            .chain(extra.iter())
            .copied()
            .collect()
    };
    // Charge du worker valide, sauf l'option remplacée ou ajoutée.
    let worker = |extra: &[&'static str]| -> Vec<&'static str> {
        let mut args = vec![
            "--engine",
            "sqlite",
            "--scenario",
            "worker",
            "--requests",
            "10",
            "--concurrency",
            "2",
            "--rate",
            "1000",
            "--keys",
            "4",
            "--corpus",
            "64",
        ];
        for pair in extra.chunks(2) {
            match args.iter().position(|arg| *arg == pair[0]) {
                Some(at) => args[at + 1] = pair[1],
                None => args.extend_from_slice(pair),
            }
        }
        args
    };
    for args in [
        vec![],
        with(&["--rows", "10"]),
        with(&["--batch-size", "5"]),
        with(&["--rows", "0", "--batch-size", "5"]),
        with(&["--rows", "10", "--batch-size", "0"]),
        with(&["--rows", "-1", "--batch-size", "5"]),
        with(&["--rows", "dix", "--batch-size", "5"]),
        with(&["--rows", "9223372036854775808", "--batch-size", "5"]),
        with(&[
            "--rows",
            "10",
            "--batch-size",
            "5",
            "--incomplete-batch",
            "2",
        ]),
        with(&["--rows", "10", "--batch-size", "5", "--seed", "1"]),
        with(&["--rows", "10", "--batch-size", "5", "--rows", "10"]),
        with(&["--rows", "10", "--batch-size"]),
        vec![
            "--engine",
            "mysql",
            "--scenario",
            "writes",
            "--rows",
            "1",
            "--batch-size",
            "1",
        ],
        vec![
            "--engine",
            "sqlite",
            "--scenario",
            "reads",
            "--rows",
            "1",
            "--batch-size",
            "1",
        ],
        with(&["--rows", "10", "--batch-size", "5", "--chunk", "5"]),
        reads(&["--roots", "10", "--fanout", "2"]),
        reads(&["--roots", "0", "--fanout", "2", "--chunk", "5"]),
        reads(&["--roots", "10", "--fanout", "0", "--chunk", "5"]),
        reads(&["--roots", "10", "--fanout", "2", "--chunk", "0"]),
        reads(&[
            "--roots",
            "4611686018427387904",
            "--fanout",
            "2",
            "--chunk",
            "5",
        ]),
        reads(&[
            "--roots", "10", "--fanout", "2", "--chunk", "5", "--mode", "all",
        ]),
        reads(&[
            "--roots",
            "10",
            "--fanout",
            "2",
            "--chunk",
            "5",
            "--incomplete-batch",
            "0",
        ]),
        worker(&["--requests", "10", "--concurrency", "5"]),
        worker(&["--requests", "10", "--concurrency", "0"]),
        worker(&["--keys", "1"]),
        worker(&["--corpus", "63"]),
        worker(&["--rate", "0"]),
        worker(&["--consumer-delay-us", "10"]),
        worker(&["--payload", "8"]),
        vec![
            "--engine",
            "sqlite",
            "--scenario",
            "growth",
            "--rows",
            "10",
            "--batch-size",
            "5",
            "--payload",
            "0",
        ],
    ] {
        let run = run(&args, tmp.path(), &[]);
        assert_eq!(run.code, Some(2), "{args:?}\n{}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?} : {}", run.stdout);
        assert!(run.stderr.contains("usage"), "{args:?} : {}", run.stderr);
    }
    assert!(tmp.entries().is_empty(), "base laissée {:?}", tmp.entries());
}

#[test]
fn postgres_without_its_url_is_an_environment_failure() {
    let tmp = Scratch::new("no-url");
    let args = writes_args("postgres", 10, 5, None);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    for env in [
        &[(POSTGRES_URL, None)][..],
        &[(POSTGRES_URL, Some(" "))][..],
    ] {
        let run = run(&args, tmp.path(), env);
        assert_eq!(run.code, Some(3), "{}", run.stderr);
        assert!(run.stdout.is_empty(), "{}", run.stdout);
        assert!(run.stderr.contains(POSTGRES_URL), "{}", run.stderr);
    }
}

#[test]
fn the_version_names_the_build_profile() {
    // run.py endurance (X1.4) refuse de mesurer un build debug : il lit ce profil ici.
    let output = std::process::Command::new(BIN)
        .arg("--version")
        .output()
        .expect("lancement du programme");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(output.stdout).expect("stdout en UTF-8"),
        format!("doctrust-load {} ({profile})\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(output.stderr.is_empty());
}

/// Petit worker : 100 lots, quatre à la fois, soit 5 violations et 4 abandons de lecture.
fn small_worker() -> WorkerLoad {
    WorkerLoad {
        requests: 100,
        concurrency: 4,
        rate: 100_000,
        keys: 8,
        corpus: 200,
        delay_us: None,
    }
}

/// Valeur entière `name` de l'unique événement `kind` de l'étape `step`.
fn number(events: &[serde_json::Value], step: u64, kind: &str, name: &str) -> u64 {
    let found = at(events, step, kind);
    assert_eq!(found.len(), 1, "étape {step} : {found:?}");
    found[0][name].as_u64().expect("entier")
}

#[test]
fn the_worker_recovers_after_each_fault_and_gets_every_session_back() {
    let load = small_worker();
    let run = load.run_ok(ENGINE, &[]);
    let pool = load.check(&run.events, DUPLICATE);
    assert!(pool["peak"].as_u64() >= Some(2), "lots simultanés : {pool}");
    let recovered: u64 = (0..100)
        .map(|step| number(&run.events, step, "lot", "recovered"))
        .sum();
    assert_eq!(recovered, 5 + 4, "un nouvel emprunt après chaque faute");
    // 100 000 lots par seconde, quatre à la fois : les lots attendent une place et partent
    // en retard sur leur instant prévu.
    let late = (0..100)
        .filter(|&step| measured(&run.events, step, "lag") > 0)
        .count();
    assert!(late > 0, "aucun lot en retard");
    assert_eq!(
        at(&run.events, 100, "db_state")[0]["state"]["slot"]["hits"],
        json!(2 * 95)
    );
}

#[test]
fn the_worker_keeps_its_fixed_rate() {
    // 11 lots à 10 par seconde : le dernier part une seconde après le premier. Sans débit,
    // ces lots courts (deux à la fois) finiraient en quelques dizaines de millisecondes.
    let load = WorkerLoad {
        requests: 11,
        concurrency: 2,
        rate: 10,
        keys: 4,
        corpus: 64,
        delay_us: None,
    };
    let run = load.run_ok(ENGINE, &[]);
    load.check(&run.events, DUPLICATE);
    let elapsed = number(&run.events, 11, "measure", "elapsed_us");
    assert!(elapsed >= 1_000_000, "{elapsed} µs");
}

/// Durée en µs de la mesure `scope` de l'étape `step`.
fn measured(events: &[serde_json::Value], step: u64, scope: &str) -> u64 {
    let found: Vec<_> = at(events, step, "measure")
        .into_iter()
        .filter(|m| m["scope"] == scope)
        .collect();
    assert_eq!(found.len(), 1, "étape {step}, {scope} : {found:?}");
    found[0]["elapsed_us"].as_u64().expect("entier")
}

#[test]
fn a_single_session_comes_back_healthy_after_each_fault() {
    // Un pool d'une session : chaque faute est réparée sur elle, jamais remplacée.
    let load = WorkerLoad {
        requests: 50,
        concurrency: 1,
        ..small_worker()
    };
    let run = load.run_ok(ENGINE, &[]);
    let pool = load.check(&run.events, DUPLICATE);
    assert_eq!(
        pool,
        json!({"size": 1, "open": 1, "idle": 1, "peak": 1, "opened": 1})
    );
    let recovered: u64 = (0..50)
        .map(|step| number(&run.events, step, "lot", "recovered"))
        .sum();
    assert_eq!(recovered, 2 + 2, "violations 20 et 40, abandons 25 et 50");
}

#[test]
fn the_slow_consumer_reads_every_row_while_writes_go_on() {
    let load = WorkerLoad {
        requests: 40,
        concurrency: 4,
        rate: 100_000,
        keys: 6,
        corpus: 200,
        delay_us: Some(500),
    };
    let run = load.run_ok(ENGINE, &[]);
    load.check(&run.events, DUPLICATE);
    // 64 lignes lues à 500 µs chacune : chaque lot dure au moins 32 ms. Pas de borne haute
    // en temps réel : elle mesurerait le tic de l'horloge système (15,6 ms sous Windows) et
    // la charge du poste. Les échéances absolues sont vérifiées sur l'horloge virtuelle de
    // Tokio (worker::tests). Les lots se chevauchent : leurs durées cumulées font plus du
    // double de celle de la charge.
    let lots: Vec<u64> = (0..40)
        .map(|step| measured(&run.events, step, "lot"))
        .collect();
    for (n, elapsed) in (1..).zip(&lots) {
        assert!(*elapsed >= 32_000, "lot {n} : {elapsed} µs");
    }
    let total: u64 = lots.iter().sum();
    let run_us = measured(&run.events, 40, "run");
    assert!(total > 2 * run_us, "lots {total} µs, charge {run_us} µs");
}

#[test]
fn two_worker_runs_give_the_same_trace_apart_from_measures_and_pool() {
    let load = small_worker();
    let first = load.run_ok(ENGINE, &[]);
    let second = load.run_ok(ENGINE, &[]);
    assert_eq!(
        without_measures_and_pool(&first.events),
        without_measures_and_pool(&second.events)
    );
}

#[test]
fn growth_writes_its_payload_and_verifies_it() {
    let run = growth_ok(ENGINE, 300, 100, 2_048, &[]);
    check_growth(&run.events, 300, 100, 2_048);
    let run = growth_ok(ENGINE, 7, 3, 1, &[]);
    check_growth(&run.events, 7, 3, 1);
}

#[test]
fn the_sqlx_witness_replays_every_load_with_the_same_trace() {
    let run = same_as_witness(
        ENGINE,
        &writes_args(ENGINE, 2_000, 100, Some(7)),
        WRITES_CASE,
        &[],
    );
    check_writes(&run.events, 2_000, 100, Some(7), DUPLICATE);
    let run = same_as_witness(
        ENGINE,
        &growth_args(ENGINE, 300, 100, 2_048),
        GROWTH_CASE,
        &[],
    );
    check_growth(&run.events, 300, 100, 2_048);
    for mode in ["stream", "buffered"] {
        let args = reads_args(ENGINE, 1_000, 3, 250, Some(mode));
        let run = same_as_witness(ENGINE, &args, READS_CASE, &[]);
        check_reads(&run.events, ENGINE, 1_000, 3, 250, mode);
    }
    // Fautes, reprises et pool rendu sans session remplacée, sur le pool de SQLx.
    let worker = small_worker();
    let run = same_as_witness(ENGINE, &worker.args(ENGINE), WORKER_CASE, &[]);
    worker.check(&run.events, DUPLICATE);
    let slow = WorkerLoad {
        requests: 20,
        delay_us: Some(200),
        ..small_worker()
    };
    let run = same_as_witness(ENGINE, &slow.args(ENGINE), SLOW_CASE, &[]);
    slow.check(&run.events, DUPLICATE);
}

/// Charges observées : arguments, cas, portée de la mesure qui clôt une unité, unités.
fn observed_loads() -> Vec<(Vec<String>, &'static str, &'static str, u64)> {
    let worker = small_worker();
    let slow = WorkerLoad {
        requests: 20,
        delay_us: Some(200),
        ..small_worker()
    };
    vec![
        (
            writes_args(ENGINE, 2_000, 500, Some(1)),
            WRITES_CASE,
            "batch",
            4,
        ),
        (
            growth_args(ENGINE, 300, 100, 2_048),
            GROWTH_CASE,
            "batch",
            3,
        ),
        (
            reads_args(ENGINE, 250, 3, 100, None),
            READS_CASE,
            "query",
            3,
        ),
        (worker.args(ENGINE), WORKER_CASE, "lag", worker.requests),
        (slow.args(ENGINE), SLOW_CASE, "lag", slow.requests),
    ]
}

#[test]
fn observing_adds_the_engine_and_one_sample_after_each_unit() {
    for (args, case, after, units) in observed_loads() {
        let plain = load_ok(ENGINE, &args, case, &[]);
        let run = load_ok(ENGINE, &observed(&args), case, &[]);
        let samples = check_observation(&run, ENGINE, after);
        assert_eq!(samples.len() as u64, units, "{case}");
        // Hors de ce qu'ajoute l'observation, la trace reste celle de X1.3.
        assert_eq!(
            without_measures_and_pool(&without_observation(&run.events)),
            without_measures_and_pool(&plain.events),
            "{case}"
        );
        assert_eq!(without_observation(&plain.events), plain.events, "{case}");
        check_leases(&samples, after, case);
    }
}

/// Valeur entière `name` d'un échantillon.
fn field(sample: &serde_json::Value, name: &str) -> u64 {
    sample[name].as_u64().expect(name)
}

/// Lots en vol et baux d'échantillons de la même charge, quel que soit le pilote.
fn check_leases(samples: &[serde_json::Value], after: &str, case: &str) {
    if after == "lag" {
        // Lots simultanés : un lot finit alors qu'un autre est encore en vol. Un lot tient
        // au plus un bail, et celui qui vient de finir a rendu le sien.
        let width = small_worker().concurrency;
        assert!(
            samples.iter().all(|s| field(s, "in_flight") < width),
            "{case}"
        );
        assert!(
            samples
                .iter()
                .all(|s| field(s, "leased") <= field(s, "in_flight")),
            "{case} : {samples:?}"
        );
        assert!(samples.iter().any(|s| field(s, "in_flight") > 0), "{case}");
    } else {
        // Unités successives : rien en vol, et le bail de l'unité finie est rendu.
        for sample in samples {
            assert_eq!(
                (field(sample, "in_flight"), field(sample, "leased")),
                (0, 0),
                "{case}"
            );
        }
        let at: Vec<u64> = samples.iter().map(|s| field(s, "at_us")).collect();
        let peaks: Vec<u64> = samples.iter().map(|s| field(s, "peak_bytes")).collect();
        assert!(at.is_sorted() && peaks.is_sorted(), "{case} : {samples:?}");
    }
}

#[test]
fn observing_a_long_worker_does_not_grow_the_memory_it_measures() {
    // Le worker garde l'échantillon de chaque lot jusqu'à la fin de la charge : s'il
    // allouait, la mémoire relevée croîtrait avec le nombre de lots (environ 0,8 Kio par lot
    // pour un JSON gardé, soit près de 2,4 Mo ici). Sans allocation, il ne croît pas d'une
    // page sur 6 000 lots.
    let load = WorkerLoad {
        requests: 3_000,
        concurrency: 1,
        ..small_worker()
    };
    let run = load_ok(ENGINE, &observed(&load.args(ENGINE)), WORKER_CASE, &[]);
    let samples = check_observation(&run, ENGINE, "lag");
    let (first, last) = (
        field(&samples[0], "rss_bytes"),
        field(&samples[2_999], "rss_bytes"),
    );
    assert!(
        last.saturating_sub(first) < 1 << 20,
        "RSS de {first} octets au premier lot, {last} au dernier"
    );
}

#[test]
fn the_sqlx_witness_is_observed_the_same_way() {
    for (args, case, after, units) in observed_loads() {
        let args = observed(&args);
        let doctrust = load_ok(ENGINE, &args, case, &[]);
        let sqlx = load_ok(ENGINE, &witness(&args), case, &[]);
        for run in [&doctrust, &sqlx] {
            let samples = check_observation(run, ENGINE, after);
            assert_eq!(samples.len() as u64, units, "{case}");
            // Les baux se comptent de même sous SQLx, qui rend pourtant ses connexions
            // par une tâche à part.
            check_leases(&samples, after, case);
        }
        assert_eq!(
            without_measures_and_pool(&without_observation(&doctrust.events)),
            without_measures_and_pool(&without_observation(&sqlx.events)),
            "{case}"
        );
    }
}
