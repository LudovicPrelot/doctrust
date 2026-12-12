//! Erreurs de SQLx traduites dans le contrat DBAL (docs/moteur-rust.md § R2.3 et R3.1).
//! Fichier propre au projet, sans source Doctrine.
//!
//! La catégorie portable vient du code étendu de SQLite ; le code est porté par
//! [`DbError::code`]. La cause jointe est l'[`EngineFault`] commune du DBAL, qui ne garde ni le message
//! du moteur ni aucun détail : une valeur liée ou un fragment de SQL ne peut pas y
//! apparaître.

use doctrust_dbal::{
    ConversionError, DbError, DbErrorKind, EngineFault, ErrorMessage, Operation, Platform,
    QueryError,
};
use std::fmt;

/// Code primaire `SQLITE_BUSY` : verrou tenu par un autre écrivain au-delà du délai.
const BUSY: i64 = 5;
/// Code étendu `SQLITE_BUSY_SNAPSHOT`.
const BUSY_SNAPSHOT: i64 = 517;
/// Code primaire `SQLITE_LOCKED` : table verrouillée dans la même connexion partagée.
const LOCKED: i64 = 6;
/// Code primaire `SQLITE_CONSTRAINT`.
const CONSTRAINT: i64 = 19;
/// Code primaire `SQLITE_ERROR` (erreur générique, dont `ROLLBACK` hors transaction).
pub(crate) const GENERIC: i64 = 1;

/// Dialecte d'une requête différent de celui du pilote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongDialect {
    pub found: Platform,
}

impl fmt::Display for WrongDialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::DriverWrongDialect.write(f, &[&self.found, &Platform::Sqlite])
    }
}

impl std::error::Error for WrongDialect {}

/// Classe de stockage SQLite inattendue pour une valeur lue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownStorage {
    pub position: usize,
}

impl fmt::Display for UnknownStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::FetchUnknownStorage.write(f, &[&self.position, &Platform::Sqlite])
    }
}

impl std::error::Error for UnknownStorage {}

/// Colonne sans type attendu, sans type déclaré et dont la première valeur est `NULL` :
/// le `NULL` ne peut pas être typé. La requête doit fournir son schéma attendu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UntypedColumn {
    pub position: usize,
}

impl fmt::Display for UntypedColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::FetchUntypedColumn.write(f, &[&self.position])
    }
}

impl std::error::Error for UntypedColumn {}

/// Catégorie portable d'un code étendu de SQLite.
pub fn classify(code: i64) -> DbErrorKind {
    // SQLITE_BUSY_SNAPSHOT : instantané de lecture périmé, signalé sans attente ; la
    // transaction entière se rejoue, comme après un conflit de sérialisation.
    if code == BUSY_SNAPSHOT {
        return DbErrorKind::SerializationFailure;
    }
    match code & 0xff {
        CONSTRAINT => DbErrorKind::ConstraintViolation,
        BUSY => DbErrorKind::Timeout,
        // SQLITE_LOCKED : conflit interne à la connexion, qu'une attente ne lève pas.
        LOCKED => DbErrorKind::Driver,
        _ => DbErrorKind::Driver,
    }
}

/// Code étendu numérique d'une erreur de base SQLite, s'il y en a un.
pub(crate) fn engine_code(error: &sqlx::Error) -> Option<i64> {
    match error {
        sqlx::Error::Database(database) => database.code()?.parse().ok(),
        _ => None,
    }
}

/// Erreur de SQLx survenue pendant `operation`.
pub(crate) fn from_sqlx(operation: Operation, error: sqlx::Error) -> DbError {
    let (category, kind) = match &error {
        sqlx::Error::Database(_) => (
            "database",
            engine_code(&error).map_or(DbErrorKind::Driver, classify),
        ),
        sqlx::Error::Io(_) => ("io", DbErrorKind::ConnectionLost),
        sqlx::Error::Protocol(_) => ("protocol", DbErrorKind::ConnectionLost),
        sqlx::Error::WorkerCrashed => ("worker", DbErrorKind::ConnectionLost),
        sqlx::Error::PoolTimedOut => ("pool", DbErrorKind::Timeout),
        sqlx::Error::Encode(_) => ("encode", DbErrorKind::Driver),
        sqlx::Error::Decode(_) | sqlx::Error::ColumnDecode { .. } => {
            ("decode", DbErrorKind::Driver)
        }
        _ => ("driver", DbErrorKind::Driver),
    };
    let code = engine_code(&error).map(|code| code.to_string());
    let mut db_error = DbError::new(operation, kind);
    if let Some(code) = &code {
        db_error = db_error.with_code(code.clone());
    }
    let mut fault = EngineFault::new(Platform::Sqlite, category);
    if let Some(code) = code {
        fault = fault.with_code(code);
    }
    db_error.with_source(fault)
}

/// Conversion refusée par la matrice de R2 pendant `operation`.
pub(crate) fn conversion(operation: Operation, error: ConversionError) -> DbError {
    DbError::new(operation, DbErrorKind::Driver).with_source(error)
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
    fn extended_codes_map_to_portable_kinds() {
        // SQLITE_CONSTRAINT_PRIMARYKEY, _UNIQUE, _FOREIGNKEY, _NOTNULL.
        for code in [1555, 2067, 787, 1299, 19] {
            assert_eq!(classify(code), DbErrorKind::ConstraintViolation, "{code}");
        }
        assert_eq!(
            classify(517),
            DbErrorKind::SerializationFailure,
            "BUSY_SNAPSHOT"
        );
        // SQLITE_BUSY, SQLITE_BUSY_RECOVERY.
        for code in [5, 261] {
            assert_eq!(classify(code), DbErrorKind::Timeout, "{code}");
        }
        // SQLITE_ERROR, SQLITE_LOCKED, SQLITE_LOCKED_SHAREDCACHE.
        for code in [1, 6, 262] {
            assert_eq!(classify(code), DbErrorKind::Driver, "{code}");
        }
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
