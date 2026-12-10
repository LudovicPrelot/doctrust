//! R2.2.c : le `Result` Doctrine se lit à la demande par `fetchNumeric` ; une erreur de
//! flux est terminale ; la lecture complète exige une borne fixée par l'appelant et ne
//! livre ses lignes qu'une fois le flux terminé avec succès (docs/moteur-rust.md § R2.2).

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::Connection::Connection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbErrorKind, Operation, Platform, Value};
use exec::block_on;
use fake::{id_rows, FakeSession, Script, Step};

const SQL: &str = "SELECT id FROM t";

fn connection(steps: Vec<Step>) -> Connection<FakeSession> {
    Connection::new(FakeSession::new().script(SQL, Script::Rows(steps)))
}

fn query() -> Query {
    Query::new(Platform::Sqlite, SQL)
}

#[test]
fn rows_are_fetched_one_at_a_time_in_order() {
    let mut connection = connection(id_rows(2));
    block_on(async {
        let mut result = connection.executeQuery(query()).await.unwrap();
        assert_eq!(result.buffer_capacity(), 16);
        let first = result.fetchNumeric().await.unwrap().unwrap();
        assert_eq!(first.get(0), Ok(&Value::Integer(1)));
        let second = result.fetchNumeric().await.unwrap().unwrap();
        assert_eq!(second.get(0), Ok(&Value::Integer(2)));
        assert!(result.fetchNumeric().await.unwrap().is_none());
        assert!(!result.has_failed());
    });
    assert!(!connection.session().dirty);
}

#[test]
fn a_stream_error_after_rows_is_terminal() {
    let mut steps = id_rows(2);
    steps.push(Step::Fail(DbErrorKind::Driver));
    steps.extend(id_rows(1));
    let mut connection = connection(steps);
    block_on(async {
        let mut result = connection.executeQuery(query()).await.unwrap();
        assert!(result.fetchNumeric().await.unwrap().is_some());
        assert!(result.fetchNumeric().await.unwrap().is_some());
        let error = result.fetchNumeric().await.unwrap_err();
        assert_eq!(
            (error.operation(), error.kind()),
            (Operation::Fetch, DbErrorKind::Driver)
        );
        assert!(result.has_failed());
        assert!(result.fetchNumeric().await.unwrap().is_none());
    });
}

#[test]
fn a_bounded_full_read_returns_every_row() {
    let mut connection = connection(id_rows(3));
    let rows = block_on(async {
        let result = connection.executeQuery(query()).await.unwrap();
        result.fetchAllNumeric(3).await.unwrap()
    });
    assert_eq!(rows.len(), 3);
    assert!(!connection.session().dirty);
}

#[test]
fn a_full_read_beyond_its_bound_fails_without_rows_and_abandons_the_stream() {
    let mut connection = connection(id_rows(5));
    let error = block_on(async {
        let result = connection.executeQuery(query()).await.unwrap();
        result.fetchAllNumeric(2).await.unwrap_err()
    });
    assert_eq!(
        (error.operation(), error.kind()),
        (Operation::Fetch, DbErrorKind::BoundExceeded)
    );
    assert!(
        connection.session().dirty,
        "flux abandonné : session à remettre en état"
    );
}

#[test]
fn rows_followed_by_an_error_do_not_form_a_result() {
    let mut steps = id_rows(2);
    steps.push(Step::Fail(DbErrorKind::Driver));
    let mut connection = connection(steps);
    let error = block_on(async {
        let result = connection.executeQuery(query()).await.unwrap();
        result.fetchAllNumeric(10).await.unwrap_err()
    });
    assert_eq!(error.kind(), DbErrorKind::Driver);
}

#[test]
fn an_empty_result_is_an_empty_list() {
    let mut connection = connection(Vec::new());
    let rows = block_on(async {
        let result = connection.executeQuery(query()).await.unwrap();
        result.fetchAllNumeric(0).await.unwrap()
    });
    assert!(rows.is_empty());
}

#[test]
fn a_slow_stream_is_read_to_its_end() {
    let mut steps = id_rows(3);
    steps.insert(0, Step::Slow);
    steps.insert(2, Step::Slow);
    let mut connection = connection(steps);
    let rows = block_on(async {
        let result = connection.executeQuery(query()).await.unwrap();
        result.fetchAllNumeric(3).await.unwrap()
    });
    assert_eq!(rows.len(), 3);
}

#[test]
fn freeing_a_result_early_abandons_the_stream() {
    let mut connection = connection(id_rows(3));
    block_on(async {
        let mut result = connection.executeQuery(query()).await.unwrap();
        assert!(result.fetchNumeric().await.unwrap().is_some());
        result.free();
    });
    assert!(connection.session().dirty);
}
