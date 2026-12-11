//! R2.3.c : `DbError` conserve l'opération, la catégorie portable, le code moteur et
//! la chaîne des causes ; l'erreur de nettoyage reste accessible avec l'erreur
//! d'origine ; ni SQL, ni valeur liée, ni identifiant d'accès dans les messages
//! (docs/moteur-rust.md § R2.3). Données synthétiques uniquement.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, DbErrorKind, Operation, Platform, Value};
use exec::block_on;
use fake::{FakeSession, Script};
use std::error::Error;
use std::fmt;

/// Erreur moteur synthétique qui a elle-même une cause.
#[derive(Debug)]
struct EngineError {
    message: &'static str,
    cause: Option<Box<EngineError>>,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl Error for EngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

#[test]
fn an_error_keeps_operation_category_and_engine_code() {
    let error =
        DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation).with_code("23505");
    assert_eq!(error.operation(), Operation::Execute);
    assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
    assert_eq!(error.code(), Some("23505"));
    assert_eq!(
        DbError::new(Operation::Query, DbErrorKind::Driver).code(),
        None
    );
}

#[test]
fn the_cause_chain_is_walkable_to_its_root() {
    let error =
        DbError::new(Operation::Commit, DbErrorKind::ConnectionLost).with_source(EngineError {
            message: "écriture sur la socket impossible",
            cause: Some(Box::new(EngineError {
                message: "connexion réinitialisée par le pair",
                cause: None,
            })),
        });
    let causes: Vec<String> = error.causes().map(ToString::to_string).collect();
    assert_eq!(
        causes,
        [
            "écriture sur la socket impossible",
            "connexion réinitialisée par le pair"
        ]
    );
    assert_eq!(error.source().unwrap().to_string(), causes[0]);
}

#[test]
fn a_cleanup_error_stays_attached_to_the_original_error() {
    let original = DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation)
        .with_code("23505")
        .with_cleanup(DbError::new(
            Operation::Rollback,
            DbErrorKind::ConnectionLost,
        ));

    assert_eq!(
        original.operation(),
        Operation::Execute,
        "l'origine reste principale"
    );
    let cleanup = original.cleanup().expect("erreur de nettoyage jointe");
    assert_eq!(cleanup.operation(), Operation::Rollback);
    assert_eq!(cleanup.kind(), DbErrorKind::ConnectionLost);
    let message = original.to_string();
    assert!(message.contains("23505"), "{message}");
    assert!(message.contains("nettoyage"), "{message}");
}

#[test]
fn the_message_names_neither_sql_nor_bound_values() {
    const SECRET: &str = "mot-de-passe-synthétique";
    let mut session = FakeSession::new().script(
        "UPDATE account SET token = ?",
        Script::Fail(DbErrorKind::ConstraintViolation),
    );
    let query = Query::new(Platform::Postgres, "UPDATE account SET token = ?")
        .with_params(vec![Value::from(SECRET)]);
    let error = block_on(session.exec(query)).expect_err("échec scripté");

    for rendered in [error.to_string(), format!("{error:?}")] {
        assert!(!rendered.contains(SECRET), "{rendered}");
        assert!(!rendered.contains("UPDATE account"), "{rendered}");
    }
}

#[test]
fn transaction_operations_are_named() {
    for operation in [
        Operation::Begin,
        Operation::Commit,
        Operation::Rollback,
        Operation::Savepoint,
    ] {
        let message = DbError::new(operation, DbErrorKind::Driver).to_string();
        // Libellé français du catalogue, jamais le nom Debug.
        assert!(message.starts_with(&operation.to_string()), "{message}");
        assert!(!message.contains(&format!("{operation:?}")), "{message}");
    }
}
