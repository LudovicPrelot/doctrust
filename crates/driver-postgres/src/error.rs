//! Erreurs de SQLx traduites dans le contrat DBAL (docs/moteur-rust.md § R2.3 et R3.1).
//! Fichier propre au projet, sans source Doctrine.
//!
//! La catégorie portable vient du SQLSTATE ; le code est porté par [`DbError::code`].
//! La cause jointe est l'[`EngineFault`] commune du DBAL, qui garde le SQLSTATE et le nom de la
//! contrainte, jamais le message ni le détail du serveur : PostgreSQL y recopie les
//! valeurs en cause (`Key (id)=(…) already exists`).

use doctrust_dbal::{
    ConversionError, DbError, DbErrorKind, EngineFault, ErrorMessage, Operation, Platform,
    QueryError,
};
use std::fmt;

/// Dialecte d'une requête différent de celui du pilote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongDialect {
    pub found: Platform,
}

impl fmt::Display for WrongDialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::DriverWrongDialect.write(f, &[&self.found, &Platform::Postgres])
    }
}

impl std::error::Error for WrongDialect {}

/// Type de colonne PostgreSQL que l'adaptateur ne lit pas encore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedColumn {
    pub position: usize,
    pub type_name: String,
}

impl fmt::Display for UnsupportedColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::FetchUnsupportedColumn
            .write(f, &[&self.position, &Platform::Postgres, &self.type_name])
    }
}

impl std::error::Error for UnsupportedColumn {}

/// Catégorie portable d'un SQLSTATE.
pub fn classify(sqlstate: &str) -> DbErrorKind {
    match sqlstate {
        "40001" => DbErrorKind::SerializationFailure,
        "40P01" => DbErrorKind::Deadlock,
        // query_canceled : statement_timeout ou annulation.
        "57014" => DbErrorKind::Timeout,
        // admin_shutdown, crash_shutdown, cannot_connect_now.
        "57P01" | "57P02" | "57P03" => DbErrorKind::ConnectionLost,
        _ if sqlstate.starts_with("23") => DbErrorKind::ConstraintViolation,
        _ if sqlstate.starts_with("25") => DbErrorKind::TransactionState,
        _ if sqlstate.starts_with("08") => DbErrorKind::ConnectionLost,
        _ => DbErrorKind::Driver,
    }
}

/// Erreur de SQLx survenue pendant `operation`.
pub(crate) fn from_sqlx(operation: Operation, error: sqlx::Error) -> DbError {
    let (category, kind, code, constraint) = match &error {
        sqlx::Error::Database(database) => {
            let code = database.code().map(|code| code.into_owned());
            let kind = code.as_deref().map_or(DbErrorKind::Driver, classify);
            let constraint = database.constraint().map(str::to_owned);
            ("database", kind, code, constraint)
        }
        sqlx::Error::Io(_) => ("io", DbErrorKind::ConnectionLost, None, None),
        sqlx::Error::Protocol(_) => ("protocol", DbErrorKind::ConnectionLost, None, None),
        sqlx::Error::Tls(_) => ("tls", DbErrorKind::ConnectionLost, None, None),
        sqlx::Error::PoolTimedOut => ("pool", DbErrorKind::Timeout, None, None),
        sqlx::Error::Encode(_) => ("encode", DbErrorKind::Driver, None, None),
        sqlx::Error::Decode(_) | sqlx::Error::ColumnDecode { .. } => {
            ("decode", DbErrorKind::Driver, None, None)
        }
        _ => ("driver", DbErrorKind::Driver, None, None),
    };
    let mut db_error = DbError::new(operation, kind);
    if let Some(code) = &code {
        db_error = db_error.with_code(code.clone());
    }
    let mut fault = EngineFault::new(Platform::Postgres, category);
    if let Some(code) = code {
        fault = fault.with_code(code);
    }
    if let Some(constraint) = constraint {
        fault = fault.with_constraint(constraint);
    }
    db_error.with_source(fault)
}

/// Conversion refusée par la matrice de R2 pendant `operation`.
pub(crate) fn conversion(operation: Operation, error: ConversionError) -> DbError {
    DbError::new(operation, DbErrorKind::Driver).with_source(error)
}

/// Échec de `SELECT LASTVAL()` : `55000` (`object_not_in_prerequisite_state`, aucun
/// `nextval` dans la session) devient `NoIdentityValue`, comme dans Doctrine.
pub(crate) fn last_insert_id(error: sqlx::Error) -> DbError {
    let error = from_sqlx(Operation::LastInsertId, error);
    if error.code() != Some("55000") {
        return error;
    }
    DbError::new(Operation::LastInsertId, DbErrorKind::NoIdentityValue)
        .with_code("55000")
        .with_source(EngineFault::new(Platform::Postgres, "database").with_code("55000"))
}

/// Marqueurs du SQL incohérents avec les paramètres liés, refusés avant exécution
/// (docs/moteur-rust.md § R3.2).
pub(crate) fn malformed(operation: Operation, error: QueryError) -> DbError {
    DbError::new(operation, DbErrorKind::Driver).with_source(error)
}

/// Requête d'un autre dialecte.
pub(crate) fn wrong_dialect(operation: Operation, found: Platform) -> DbError {
    DbError::new(operation, DbErrorKind::Driver).with_source(WrongDialect { found })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlstates_map_to_portable_kinds() {
        for (sqlstate, kind) in [
            ("23505", DbErrorKind::ConstraintViolation),
            ("23503", DbErrorKind::ConstraintViolation),
            ("23502", DbErrorKind::ConstraintViolation),
            ("40001", DbErrorKind::SerializationFailure),
            ("40P01", DbErrorKind::Deadlock),
            ("25P02", DbErrorKind::TransactionState),
            ("57014", DbErrorKind::Timeout),
            ("08006", DbErrorKind::ConnectionLost),
            ("57P01", DbErrorKind::ConnectionLost),
            ("42P01", DbErrorKind::Driver),
        ] {
            assert_eq!(classify(sqlstate), kind, "{sqlstate}");
        }
        assert!(classify("40001").is_transient() && classify("40P01").is_transient());
        assert!(
            !classify("08006").is_transient(),
            "connexion perdue : effet inconnu"
        );
    }

    #[test]
    fn the_fault_shows_neither_message_nor_value() {
        let error = from_sqlx(
            Operation::Execute,
            sqlx::Error::Protocol("valeur-liee-synthetique".to_owned()),
        );
        let shown = format!("{error} {error:?} {}", error.causes().next().unwrap());
        assert!(!shown.contains("valeur-liee-synthetique"), "{shown}");
        assert_eq!(error.kind(), DbErrorKind::ConnectionLost);
    }
}
