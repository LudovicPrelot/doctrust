//! X1.3.a sur SQLite : écritures par lots déterministes dans un fichier neuf, supprimé
//! à la fin, et état final vérifié. Données synthétiques.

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
}

#[test]
fn a_bad_command_line_is_a_usage_failure() {
    let tmp = Scratch::new("usage");
    let base = ["--engine", "sqlite", "--scenario", "writes"];
    let with = |extra: &[&'static str]| -> Vec<&'static str> {
        base.iter().chain(extra.iter()).copied().collect()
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
