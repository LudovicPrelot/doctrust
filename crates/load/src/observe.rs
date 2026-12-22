//! Une [`DbError`] du DBAL vue comme événement `error` (`tools/bench/README.md`).
//!
//! - `category` : la catégorie portable ([`DbErrorKind`]) en snake_case ;
//! - `phase` : l'opération du contrat ([`Operation`]) en snake_case ;
//! - `transient` ;
//! - `sql_state` sous PostgreSQL, `engine_code` sous SQLite : le code annoncé par
//!   l'API, tel quel (code étendu numérique sous SQLite) ;
//! - `constraint` : le type de contrainte, dérivé du code.
//!
//! Pas de `message` : la trace d'une charge se compare telle quelle à celle du témoin
//! (X1.3.d), et ne porte ni SQL ni valeur liée.

use doctrust_dbal::{DbError, DbErrorKind, Operation, Platform};
use serde_json::{json, Value as Json};

/// Catégorie portable, nom de `DbErrorKind` en snake_case.
pub fn category(kind: DbErrorKind) -> &'static str {
    match kind {
        DbErrorKind::Timeout => "timeout",
        DbErrorKind::Driver => "driver",
        DbErrorKind::BoundExceeded => "bound_exceeded",
        DbErrorKind::ConnectionLost => "connection_lost",
        DbErrorKind::ConstraintViolation => "constraint_violation",
        DbErrorKind::SerializationFailure => "serialization_failure",
        DbErrorKind::Deadlock => "deadlock",
        DbErrorKind::TransactionState => "transaction_state",
        DbErrorKind::NoIdentityValue => "no_identity_value",
    }
}

/// Phase de l'erreur, nom de `Operation` en snake_case.
pub fn phase(operation: Operation) -> &'static str {
    match operation {
        Operation::Acquire => "acquire",
        Operation::Execute => "execute",
        Operation::Query => "query",
        Operation::Fetch => "fetch",
        Operation::Reset => "reset",
        Operation::Begin => "begin",
        Operation::Commit => "commit",
        Operation::Rollback => "rollback",
        Operation::Savepoint => "savepoint",
        Operation::LastInsertId => "last_insert_id",
    }
}

/// Type de contrainte désigné par le code annoncé : SQLSTATE sous PostgreSQL, code
/// étendu `SQLITE_CONSTRAINT_*` sous SQLite.
pub fn constraint(platform: Platform, code: &str) -> Option<&'static str> {
    match (platform, code) {
        (Platform::Postgres, "23505") => Some("unique"),
        (Platform::Postgres, "23503") => Some("foreign_key"),
        (Platform::Postgres, "23502") => Some("not_null"),
        (Platform::Postgres, "23514") => Some("check"),
        // PRIMARYKEY, UNIQUE, ROWID.
        (Platform::Sqlite, "1555" | "2067" | "2579") => Some("unique"),
        (Platform::Sqlite, "787") => Some("foreign_key"),
        (Platform::Sqlite, "1299") => Some("not_null"),
        (Platform::Sqlite, "275") => Some("check"),
        _ => None,
    }
}

/// Données de l'événement `error`.
pub fn error_data(platform: Platform, error: &DbError) -> Json {
    let mut data = json!({
        "category": category(error.kind()),
        "phase": phase(error.operation()),
        "transient": error.is_transient(),
    });
    if let Some(code) = error.code() {
        match platform {
            Platform::Postgres => data["sql_state"] = json!(code),
            Platform::Sqlite => data["engine_code"] = json!(code),
        }
        if let Some(kind) = constraint(platform, code) {
            data["constraint"] = json!(kind);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duplicate_key_is_a_unique_constraint_on_both_engines() {
        let error =
            DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation).with_code("23505");
        assert_eq!(
            error_data(Platform::Postgres, &error),
            json!({"category": "constraint_violation", "phase": "execute", "transient": false,
                   "sql_state": "23505", "constraint": "unique"})
        );
        let error =
            DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation).with_code("1555");
        assert_eq!(
            error_data(Platform::Sqlite, &error),
            json!({"category": "constraint_violation", "phase": "execute", "transient": false,
                   "engine_code": "1555", "constraint": "unique"})
        );
    }

    #[test]
    fn an_error_without_code_has_no_engine_field() {
        let error = DbError::new(Operation::Commit, DbErrorKind::SerializationFailure);
        assert_eq!(
            error_data(Platform::Postgres, &error),
            json!({"category": "serialization_failure", "phase": "commit", "transient": true})
        );
    }
}
