//! X1.2.b sur SQLite : le programme exécute les cas DBAL du corpus sur une base fraîche
//! et émet des traces bien formées. Les observations vérifiées ici sont celles que le
//! contrat R3.3 établit déjà ; la comparaison à l'attente des cas relève de X1.2.c.
//! Données synthétiques.

mod support;

use serde_json::{json, Value as Json};
use std::fs;
use support::*;

const ENGINE: &str = "sqlite";

#[test]
fn every_sqlite_case_runs_to_a_well_formed_trace() {
    let cases = dbal_cases(ENGINE);
    let runnable: Vec<&String> = cases
        .iter()
        .filter(|(_, requires)| !requires.iter().any(|r| r == "fault-injection"))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(runnable.len(), 13, "{runnable:?}");
    for id in runnable {
        run_ok(ENGINE, id);
    }
}

#[test]
fn a_failed_statement_in_a_savepoint_is_observed_then_rolled_back() {
    let run = run_ok(ENGINE, "dbal.savepoint.rollback-child");
    assert_eq!(depths(&run.events), [1, 2, 1, 0]);
    assert_eq!(one(&run.events, 1, "result"), &json!({"affected": 1}));
    let error = one(&run.events, 4, "error");
    assert_eq!(error["category"], json!("constraint_violation"));
    assert_eq!(error["constraint"], json!("unique"));
    assert_eq!(error["phase"], json!("execute"));
    assert_eq!(error["engine_code"], json!("SQLITE_CONSTRAINT_PRIMARYKEY"));
    assert_eq!(error["transient"], json!(false));
    assert!(at(&run.events, 4, "result").is_empty());
    assert_eq!(
        one(&run.events, 6, "result")["rows"],
        json!({"columns": ["id"], "values": [[10]]})
    );
    assert_eq!(
        one(&run.events, 8, "db_state")["state"]["ledger_entry"],
        json!({"columns": ["id", "label"], "values": []})
    );
}

#[test]
fn integer_bounds_come_back_in_canonical_form() {
    let run = run_ok(ENGINE, "dbal.values.integer-bounds");
    assert_eq!(
        one(&run.events, 5, "result")["rows"]["values"],
        json!([
            [{"integer": "-9223372036854775808"}, "min"],
            [0, "zéro"],
            [9007199254740991_i64, "plus grand entier JSON sûr"],
            [{"integer": "9223372036854775807"}, "max"]
        ])
    );
}

#[test]
fn an_empty_result_differs_from_a_typed_null_row() {
    let run = run_ok(ENGINE, "dbal.results.empty-vs-null-row");
    assert_eq!(
        one(&run.events, 1, "result"),
        &json!({"rows": {"values": []}}),
        "colonnes non observées sans ligne"
    );
    assert_eq!(
        one(&run.events, 2, "result"),
        &json!({"rows": {"columns": ["label"], "values": [[{"null": "text"}]]}})
    );
}

#[test]
fn a_returned_key_is_retained_and_reused() {
    let run = run_ok(ENGINE, "dbal.keys.generated-order-line");
    assert_eq!(
        one(&run.events, 0, "result"),
        &json!({"key": 103, "rows": {"columns": ["id"], "values": [[103]]}})
    );
    assert_eq!(
        one(&run.events, 1, "result")["rows"]["values"],
        json!([[11, "SKU-N", 3]])
    );
}

#[test]
fn an_abandoned_stream_leaves_an_available_connection() {
    let run = run_ok(ENGINE, "dbal.stream.interrupted-read");
    assert_eq!(
        one(&run.events, 3, "result")["rows"]["values"],
        json!([[1, "un"]])
    );
    assert!(
        at(&run.events, 4, "result").is_empty(),
        "close n'observe rien"
    );
    assert_eq!(
        one(&run.events, 5, "result"),
        &json!({"connection": "available"})
    );
    assert_eq!(
        one(&run.events, 6, "result")["rows"]["values"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
}

#[test]
fn a_commit_reports_its_outcome_and_the_state_is_read_from_a_new_connection() {
    let run = run_ok(ENGINE, "dbal.transactions.commit-and-rollback");
    assert_eq!(depths(&run.events), [1, 0, 1, 0]);
    assert_eq!(
        one(&run.events, 2, "db_state")["state"]["ledger_entry"]["values"],
        json!([]),
        "écriture non validée invisible d'une autre connexion"
    );
    assert_eq!(
        one(&run.events, 3, "result"),
        &json!({"commit_outcome": "committed"})
    );
    assert_eq!(
        one(&run.events, 4, "db_state")["state"]["ledger_entry"]["values"],
        json!([[1, "validée"]])
    );
}

/// DOCT-116 : SQLite garde la transaction ouverte après le COMMIT refusé ; le DBAL la
/// clôt avant de rendre l'issue, et la lecture de l'étape 4, sur la même connexion, ne
/// voit plus la ligne refusée.
#[test]
fn a_refused_commit_leaves_no_trace_on_the_same_connection() {
    let run = run_ok(ENGINE, "dbal.commit.deferred-foreign-key-refused");
    assert_eq!(
        one(&run.events, 3, "result"),
        &json!({"commit_outcome": "rolled_back"})
    );
    assert_eq!(
        one(&run.events, 4, "result")["rows"]["values"],
        json!([]),
        "ligne 200 refusée"
    );
}

#[test]
fn the_state_covers_every_table_of_the_dataset() {
    let run = run_ok(ENGINE, "dbal.commit.deferred-foreign-key-refused");
    let state = &one(&run.events, 5, "db_state")["state"];
    assert_eq!(
        state["customer"]["columns"],
        json!(["id", "name"]),
        "{state}"
    );
    assert_eq!(
        state["sales_order"]["values"].as_array().map(Vec::len),
        Some(203),
        "3 commandes initiales et 200 générées"
    );
    assert_eq!(
        state["sales_order"]["values"][2],
        json!([12, {"null": "integer"}, 990])
    );
    assert_eq!(
        state["order_line"]["columns"],
        json!(["id", "order_id", "sku", "quantity"])
    );
}

#[test]
fn each_run_starts_from_a_fresh_database() {
    let first = run_ok(ENGINE, "dbal.errors.unique-violation");
    let second = run_ok(ENGINE, "dbal.errors.unique-violation");
    assert_eq!(first.events, second.events);
    assert_eq!(one(&first.events, 0, "result"), &json!({"affected": 1}));
}

/// Corpus forgé à un cas, sur `ledger-v1`.
fn forged(dir: &Scratch, id: &str, engines: &str, operations: &str) -> std::path::PathBuf {
    forged_case(dir, id, "ledger-v1", engines, operations, "")
}

/// Cas forgé sur le jeu `fixture` du corpus `dir` (`ledger-v1` y est toujours copié) ;
/// `extra` ajoute des champs au cas.
fn forged_case(
    dir: &Scratch,
    id: &str,
    fixture: &str,
    engines: &str,
    operations: &str,
    extra: &str,
) -> std::path::PathBuf {
    let datasets = dir.path().join("datasets");
    let dbal = dir.path().join("dbal");
    fs::create_dir_all(&datasets).expect("datasets/");
    fs::create_dir_all(&dbal).expect("dbal/");
    fs::copy(
        fixtures().join("datasets/ledger-v1.json"),
        datasets.join("ledger-v1.json"),
    )
    .expect("copie du jeu");
    let case = dbal.join(format!("{}.json", id.strip_prefix("dbal.").expect("dbal.")));
    fs::write(
        &case,
        format!(
            r#"{{"schema_version": 1, "id": "{id}", "layer": "dbal", "title": "Cas forgé pour les tests",
                "covers": ["forged"], "fixture": "{fixture}", "engines": [{engines}], "requires": [],
                "seed": 1, "operations": [{operations}]{extra}}}"#
        ),
    )
    .expect("cas forgé");
    case
}

/// Jeu forgé `id` sur `ledger_entry` : `schema` SQLite et lignes initiales donnés.
fn forged_dataset(dir: &Scratch, id: &str, schema: &str, values: &str) {
    let datasets = dir.path().join("datasets");
    fs::create_dir_all(&datasets).expect("datasets/");
    fs::write(
        datasets.join(format!("{id}.json")),
        format!(
            r#"{{"schema_version": 1, "id": "{id}", "description": "Jeu forgé pour les tests.",
                "dialects": {{"sqlite": {{"schema": [{schema}]}}}},
                "tables": {{"ledger_entry": {{"columns": {{"id": {{"type": "integer"}}, "label": {{"type": "text"}}}},
                            "primary_key": ["id"]}}}},
                "initial_state": {{"ledger_entry": {{"columns": ["id", "label"], "values": [{values}]}}}}}}"#
        ),
    )
    .expect("jeu forgé");
}

const INSERT_ONE: &str = r#"{"op": "exec", "sql": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)", "params": [1, "un"]}"#;

#[test]
fn a_stopped_case_still_removes_its_database() {
    for (id, rest, stop) in [
        (
            "dbal.forged.begin-refused-by-the-engine",
            r#"{"op": "exec", "sql": "BEGIN"}, {"op": "begin"}, {"op": "commit"}"#,
            "étape 3",
        ),
        (
            "dbal.forged.unknown-reference",
            r#"{"op": "query", "sql": "SELECT label FROM ledger_entry WHERE id = ?", "params": [{"ref": "absent"}]}"#,
            "étape 1",
        ),
    ] {
        let corpus = Scratch::new("forged");
        let case = forged(&corpus, id, r#""sqlite""#, &format!("{INSERT_ONE}, {rest}"));
        let tmp = Scratch::new("stopped");
        let run = run(ENGINE, corpus.path(), &case, tmp.path(), &[]);
        assert_eq!(run.code, Some(1), "{id} : {}", run.stderr);
        assert!(run.stderr.contains(stop), "{id} : {}", run.stderr);
        check_trace(id, &run.events);
        assert_eq!(one(&run.events, 0, "result"), &json!({"affected": 1}));
        assert!(
            tmp.entries().is_empty(),
            "{id} : base laissée {:?}",
            tmp.entries()
        );
    }
}

#[test]
fn what_the_api_cannot_express_is_refused_before_any_event() {
    let corpus = Scratch::new("refused");
    forged_dataset(
        &corpus,
        "dated-v1",
        r#""CREATE TABLE ledger_entry (id INTEGER PRIMARY KEY, label TEXT NULL)""#,
        r#"[1, {"date": "2026-01-01"}]"#,
    );
    let dated_param = r#"{"op": "exec", "sql": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)", "params": [2, {"date": "2026-01-01"}]}"#;
    let seeded = r#", "initial_state": {"ledger_entry": {"columns": ["id", "label"], "values": [[5, "cinq"]]}}"#;
    for (id, fixture, operations, extra) in [
        (
            "dbal.forged.commit-without-transaction",
            "ledger-v1",
            r#"{"op": "commit"}"#,
            "",
        ),
        (
            "dbal.forged.commit-over-a-savepoint",
            "ledger-v1",
            r#"{"op": "begin"}, {"op": "savepoint", "name": "a"}, {"op": "commit"}"#,
            "",
        ),
        (
            "dbal.forged.acquire-in-a-transaction",
            "ledger-v1",
            r#"{"op": "begin"}, {"op": "acquire"}, {"op": "commit"}"#,
            "",
        ),
        ("dbal.forged.dated-parameter", "ledger-v1", dated_param, ""),
        (
            "dbal.forged.dated-dataset",
            "dated-v1",
            r#"{"op": "state"}"#,
            "",
        ),
        (
            "dbal.forged.seeded-case",
            "ledger-v1",
            r#"{"op": "state"}"#,
            seeded,
        ),
    ] {
        let case = forged_case(&corpus, id, fixture, r#""sqlite""#, operations, extra);
        let tmp = Scratch::new("refused-tmp");
        let run = run(ENGINE, corpus.path(), &case, tmp.path(), &[]);
        assert_eq!(run.code, Some(2), "{id} : {}", run.stderr);
        assert!(run.stdout.is_empty(), "{id} : {}", run.stdout);
        assert!(tmp.entries().is_empty(), "{id} : {:?}", tmp.entries());
    }
}

#[test]
fn a_setup_failure_is_observed_and_still_removes_its_database() {
    let corpus = Scratch::new("broken");
    forged_dataset(
        &corpus,
        "broken-v1",
        r#""CREATE TABLE ledger_entry (id INTEGER PRIMARY KEY, label TEXT NULL""#,
        "",
    );
    let id = "dbal.forged.broken-schema";
    let case = forged_case(
        &corpus,
        id,
        "broken-v1",
        r#""sqlite""#,
        r#"{"op": "state"}"#,
        "",
    );
    let tmp = Scratch::new("broken-tmp");
    let run = run(ENGINE, corpus.path(), &case, tmp.path(), &[]);
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    check_trace(id, &run.events);
    let kinds: Vec<(&Json, &Json)> = run
        .events
        .iter()
        .map(|e| (&e["phase"], &e["event"]))
        .collect();
    assert_eq!(
        kinds,
        [
            (&json!("setup"), &json!("lifecycle")),
            (&json!("setup"), &json!("error")),
            (&json!("cleanup"), &json!("lifecycle")),
        ]
    );
    assert!(tmp.entries().is_empty(), "{:?}", tmp.entries());
}

#[test]
fn a_rollback_over_an_open_savepoint_ends_the_whole_transaction() {
    let corpus = Scratch::new("rollback");
    let id = "dbal.forged.rollback-over-a-savepoint";
    let insert_two = r#"{"op": "exec", "sql": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)", "params": [2, "deux"]}"#;
    let case = forged(
        &corpus,
        id,
        r#""sqlite""#,
        &format!(
            r#"{{"op": "begin"}}, {INSERT_ONE}, {{"op": "savepoint", "name": "a"}}, {insert_two}, {{"op": "rollback"}}, {{"op": "state"}}"#
        ),
    );
    let tmp = Scratch::new("rollback-tmp");
    let run = run(ENGINE, corpus.path(), &case, tmp.path(), &[]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    check_trace(id, &run.events);
    assert_eq!(depths(&run.events), [1, 2, 0]);
    assert_eq!(one(&run.events, 4, "tx_state"), &json!({"depth": 0}));
    assert!(at(&run.events, 4, "error").is_empty());
    assert_eq!(
        one(&run.events, 5, "db_state")["state"]["ledger_entry"]["values"],
        json!([])
    );
    assert!(tmp.entries().is_empty(), "{:?}", tmp.entries());
}

#[test]
fn fault_injection_is_refused_on_sqlite_before_any_event() {
    let tmp = Scratch::new("fault");
    let run = run(
        ENGINE,
        &fixtures(),
        &case_path("dbal.commit.connection-lost"),
        tmp.path(),
        &[],
    );
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(run.stderr.contains("fault-injection"), "{}", run.stderr);
    assert!(tmp.entries().is_empty());
}

#[test]
fn what_the_program_cannot_run_is_a_usage_failure() {
    let fixtures = fixtures();
    let fixtures = fixtures.to_str().expect("chemin UTF-8");
    let orm = fs::read_dir(support::fixtures().join("orm"))
        .expect("orm/")
        .next()
        .expect("un cas ORM")
        .expect("entrée")
        .path();
    let orm = orm.to_str().expect("chemin UTF-8").to_owned();
    let corpus = Scratch::new("usage");
    let postgres_only = forged(
        &corpus,
        "dbal.forged.postgres-only",
        r#""postgres""#,
        r#"{"op": "state"}"#,
    );
    let postgres_only = postgres_only.to_str().expect("chemin UTF-8").to_owned();
    let corpus_path = corpus.path().to_str().expect("chemin UTF-8").to_owned();
    for args in [
        vec![],
        vec![
            "--engine",
            "mysql",
            "--fixtures",
            fixtures,
            "--case",
            "x.json",
        ],
        vec![
            "--engine",
            "sqlite",
            "--fixtures",
            fixtures,
            "--case",
            "absent.json",
        ],
        vec!["--engine", "sqlite", "--fixtures", fixtures, "--case", &orm],
        vec![
            "--engine",
            "sqlite",
            "--fixtures",
            &corpus_path,
            "--case",
            &postgres_only,
        ],
    ] {
        let run = run_args(&args);
        assert_eq!(run.code, Some(2), "{args:?} : {}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?} : {}", run.stdout);
    }
}

#[test]
fn a_postgres_dsn_never_leaks_into_events_or_diagnostics() {
    const PASSWORD: &str = "pw-synthetique-x12";
    let tmp = Scratch::new("dsn");
    let url = format!("postgres://doctrust_test:{PASSWORD}@127.0.0.1:1/doctrust_test");
    let id = "dbal.values.utf8-and-quotes";
    let run = run(
        "postgres",
        &fixtures(),
        &case_path(id),
        tmp.path(),
        &[("ORM_TEST_POSTGRES_URL", Some(&url))],
    );
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    assert!(!run.stdout.contains(PASSWORD), "{}", run.stdout);
    assert!(!run.stderr.contains(PASSWORD), "{}", run.stderr);
    check_trace(id, &run.events);
}

#[test]
fn a_missing_dsn_is_an_environment_failure() {
    let tmp = Scratch::new("no-dsn");
    let run = run(
        "postgres",
        &fixtures(),
        &case_path("dbal.values.utf8-and-quotes"),
        tmp.path(),
        &[("ORM_TEST_POSTGRES_URL", None)],
    );
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(
        run.stderr.contains("ORM_TEST_POSTGRES_URL"),
        "{}",
        run.stderr
    );
}
