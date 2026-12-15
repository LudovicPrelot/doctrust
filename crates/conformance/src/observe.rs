//! Une [`DbError`] du DBAL vue comme événement `error` (`tools/bench/README.md`).
//!
//! - `category` : la catégorie portable ([`DbErrorKind`]) en snake_case ;
//! - `phase` : l'opération du contrat ([`Operation`]) en snake_case ;
//! - `transient` et `message` (texte expurgé du catalogue : ni SQL, ni valeur liée) ;
//! - `sql_state` : le code annoncé par l'API sous PostgreSQL ;
//! - `engine_code` : sous SQLite, le nom symbolique du code étendu annoncé
//!   (`1555` → `SQLITE_CONSTRAINT_PRIMARYKEY`), ou le nombre s'il est inconnu ;
//! - `constraint` : le type de contrainte, dérivé du code. Le DBAL ne l'expose pas : la
//!   classification suit les classes SQLSTATE 23xxx et les codes étendus
//!   `SQLITE_CONSTRAINT_*`.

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

/// Table des codes de résultat SQLite : chaque nom est celui d'une constante de
/// `libsqlite3-sys`, la valeur vient de la constante (une faute ne compile pas).
macro_rules! sqlite_codes {
    ($($name:ident),+ $(,)?) => {
        const SQLITE_CODES: &[(i32, &str)] = &[$((libsqlite3_sys::$name, stringify!($name))),+];
    };
}

sqlite_codes!(
    SQLITE_OK,
    SQLITE_ERROR,
    SQLITE_INTERNAL,
    SQLITE_PERM,
    SQLITE_ABORT,
    SQLITE_BUSY,
    SQLITE_LOCKED,
    SQLITE_NOMEM,
    SQLITE_READONLY,
    SQLITE_INTERRUPT,
    SQLITE_IOERR,
    SQLITE_CORRUPT,
    SQLITE_NOTFOUND,
    SQLITE_FULL,
    SQLITE_CANTOPEN,
    SQLITE_PROTOCOL,
    SQLITE_EMPTY,
    SQLITE_SCHEMA,
    SQLITE_TOOBIG,
    SQLITE_CONSTRAINT,
    SQLITE_MISMATCH,
    SQLITE_MISUSE,
    SQLITE_NOLFS,
    SQLITE_AUTH,
    SQLITE_FORMAT,
    SQLITE_RANGE,
    SQLITE_NOTADB,
    SQLITE_NOTICE,
    SQLITE_WARNING,
    SQLITE_ROW,
    SQLITE_DONE,
    SQLITE_ERROR_MISSING_COLLSEQ,
    SQLITE_ERROR_RETRY,
    SQLITE_ERROR_SNAPSHOT,
    SQLITE_ERROR_RESERVESIZE,
    SQLITE_ERROR_KEY,
    SQLITE_ERROR_UNABLE,
    SQLITE_IOERR_READ,
    SQLITE_IOERR_SHORT_READ,
    SQLITE_IOERR_WRITE,
    SQLITE_IOERR_FSYNC,
    SQLITE_IOERR_DIR_FSYNC,
    SQLITE_IOERR_TRUNCATE,
    SQLITE_IOERR_FSTAT,
    SQLITE_IOERR_UNLOCK,
    SQLITE_IOERR_RDLOCK,
    SQLITE_IOERR_DELETE,
    SQLITE_IOERR_BLOCKED,
    SQLITE_IOERR_NOMEM,
    SQLITE_IOERR_ACCESS,
    SQLITE_IOERR_CHECKRESERVEDLOCK,
    SQLITE_IOERR_LOCK,
    SQLITE_IOERR_CLOSE,
    SQLITE_IOERR_DIR_CLOSE,
    SQLITE_IOERR_SHMOPEN,
    SQLITE_IOERR_SHMSIZE,
    SQLITE_IOERR_SHMLOCK,
    SQLITE_IOERR_SHMMAP,
    SQLITE_IOERR_SEEK,
    SQLITE_IOERR_DELETE_NOENT,
    SQLITE_IOERR_MMAP,
    SQLITE_IOERR_GETTEMPPATH,
    SQLITE_IOERR_CONVPATH,
    SQLITE_IOERR_VNODE,
    SQLITE_IOERR_AUTH,
    SQLITE_IOERR_BEGIN_ATOMIC,
    SQLITE_IOERR_COMMIT_ATOMIC,
    SQLITE_IOERR_ROLLBACK_ATOMIC,
    SQLITE_IOERR_DATA,
    SQLITE_IOERR_CORRUPTFS,
    SQLITE_IOERR_IN_PAGE,
    SQLITE_IOERR_BADKEY,
    SQLITE_IOERR_CODEC,
    SQLITE_LOCKED_SHAREDCACHE,
    SQLITE_LOCKED_VTAB,
    SQLITE_BUSY_RECOVERY,
    SQLITE_BUSY_SNAPSHOT,
    SQLITE_BUSY_TIMEOUT,
    SQLITE_CANTOPEN_NOTEMPDIR,
    SQLITE_CANTOPEN_ISDIR,
    SQLITE_CANTOPEN_FULLPATH,
    SQLITE_CANTOPEN_CONVPATH,
    SQLITE_CANTOPEN_DIRTYWAL,
    SQLITE_CANTOPEN_SYMLINK,
    SQLITE_CORRUPT_VTAB,
    SQLITE_CORRUPT_SEQUENCE,
    SQLITE_CORRUPT_INDEX,
    SQLITE_READONLY_RECOVERY,
    SQLITE_READONLY_CANTLOCK,
    SQLITE_READONLY_ROLLBACK,
    SQLITE_READONLY_DBMOVED,
    SQLITE_READONLY_CANTINIT,
    SQLITE_READONLY_DIRECTORY,
    SQLITE_ABORT_ROLLBACK,
    SQLITE_CONSTRAINT_CHECK,
    SQLITE_CONSTRAINT_COMMITHOOK,
    SQLITE_CONSTRAINT_FOREIGNKEY,
    SQLITE_CONSTRAINT_FUNCTION,
    SQLITE_CONSTRAINT_NOTNULL,
    SQLITE_CONSTRAINT_PRIMARYKEY,
    SQLITE_CONSTRAINT_TRIGGER,
    SQLITE_CONSTRAINT_UNIQUE,
    SQLITE_CONSTRAINT_VTAB,
    SQLITE_CONSTRAINT_ROWID,
    SQLITE_CONSTRAINT_PINNED,
    SQLITE_CONSTRAINT_DATATYPE,
    SQLITE_NOTICE_RECOVER_WAL,
    SQLITE_NOTICE_RECOVER_ROLLBACK,
    SQLITE_NOTICE_RBU,
    SQLITE_WARNING_AUTOINDEX,
    SQLITE_AUTH_USER,
    SQLITE_OK_LOAD_PERMANENTLY,
    SQLITE_OK_SYMLINK,
);

/// Nom symbolique d'un code de résultat SQLite, primaire ou étendu.
pub fn sqlite_code_name(code: i32) -> Option<&'static str> {
    SQLITE_CODES
        .iter()
        .find(|(value, _)| *value == code)
        .map(|(_, name)| *name)
}

/// Type de contrainte (`unique`, `foreign_key`, `not_null`, `check`) désigné par le
/// code annoncé : SQLSTATE sous PostgreSQL, code étendu sous SQLite.
pub fn constraint(platform: Platform, code: &str) -> Option<&'static str> {
    match platform {
        Platform::Postgres => match code {
            "23505" => Some("unique"),
            "23503" => Some("foreign_key"),
            "23502" => Some("not_null"),
            "23514" => Some("check"),
            _ => None,
        },
        Platform::Sqlite => match code.parse::<i32>().ok()? {
            libsqlite3_sys::SQLITE_CONSTRAINT_PRIMARYKEY
            | libsqlite3_sys::SQLITE_CONSTRAINT_UNIQUE
            | libsqlite3_sys::SQLITE_CONSTRAINT_ROWID => Some("unique"),
            libsqlite3_sys::SQLITE_CONSTRAINT_FOREIGNKEY => Some("foreign_key"),
            libsqlite3_sys::SQLITE_CONSTRAINT_NOTNULL => Some("not_null"),
            libsqlite3_sys::SQLITE_CONSTRAINT_CHECK => Some("check"),
            _ => None,
        },
    }
}

/// Données de l'événement `error`.
pub fn error_data(platform: Platform, error: &DbError) -> Json {
    let mut data = json!({
        "category": category(error.kind()),
        "phase": phase(error.operation()),
        "transient": error.is_transient(),
        "message": error.to_string(),
    });
    if let Some(code) = error.code() {
        match platform {
            Platform::Postgres => data["sql_state"] = json!(code),
            Platform::Sqlite => {
                let name = code.parse().ok().and_then(sqlite_code_name);
                data["engine_code"] = json!(name.unwrap_or(code));
            }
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
    use serde_json::json;

    #[test]
    fn sqlite_codes_have_their_symbolic_names() {
        for (code, name) in [
            (1555, "SQLITE_CONSTRAINT_PRIMARYKEY"),
            (2067, "SQLITE_CONSTRAINT_UNIQUE"),
            (787, "SQLITE_CONSTRAINT_FOREIGNKEY"),
            (1299, "SQLITE_CONSTRAINT_NOTNULL"),
            (275, "SQLITE_CONSTRAINT_CHECK"),
            (19, "SQLITE_CONSTRAINT"),
            (5, "SQLITE_BUSY"),
            (517, "SQLITE_BUSY_SNAPSHOT"),
            (1, "SQLITE_ERROR"),
        ] {
            assert_eq!(sqlite_code_name(code), Some(name), "{code}");
        }
        assert_eq!(sqlite_code_name(999_999), None);
    }

    #[test]
    fn the_constraint_type_follows_the_announced_code() {
        for (code, expected) in [
            ("23505", Some("unique")),
            ("23503", Some("foreign_key")),
            ("23502", Some("not_null")),
            ("23514", Some("check")),
            ("23P01", None),
            ("40001", None),
        ] {
            assert_eq!(constraint(Platform::Postgres, code), expected, "{code}");
        }
        for (code, expected) in [
            ("1555", Some("unique")),
            ("2067", Some("unique")),
            ("2579", Some("unique")),
            ("787", Some("foreign_key")),
            ("1299", Some("not_null")),
            ("275", Some("check")),
            ("19", None),
            ("5", None),
            ("pas un code", None),
        ] {
            assert_eq!(constraint(Platform::Sqlite, code), expected, "{code}");
        }
    }

    #[test]
    fn every_category_is_snake_case() {
        for (kind, name) in [
            (DbErrorKind::Timeout, "timeout"),
            (DbErrorKind::Driver, "driver"),
            (DbErrorKind::BoundExceeded, "bound_exceeded"),
            (DbErrorKind::ConnectionLost, "connection_lost"),
            (DbErrorKind::ConstraintViolation, "constraint_violation"),
            (DbErrorKind::SerializationFailure, "serialization_failure"),
            (DbErrorKind::Deadlock, "deadlock"),
            (DbErrorKind::TransactionState, "transaction_state"),
            (DbErrorKind::NoIdentityValue, "no_identity_value"),
        ] {
            assert_eq!(category(kind), name);
        }
    }

    #[test]
    fn every_phase_is_snake_case() {
        for (operation, name) in [
            (Operation::Acquire, "acquire"),
            (Operation::Execute, "execute"),
            (Operation::Query, "query"),
            (Operation::Fetch, "fetch"),
            (Operation::Reset, "reset"),
            (Operation::Begin, "begin"),
            (Operation::Commit, "commit"),
            (Operation::Rollback, "rollback"),
            (Operation::Savepoint, "savepoint"),
            (Operation::LastInsertId, "last_insert_id"),
        ] {
            assert_eq!(phase(operation), name);
        }
    }

    #[test]
    fn a_sqlite_error_carries_its_engine_code_and_constraint() {
        let error =
            DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation).with_code("1555");
        let data = error_data(Platform::Sqlite, &error);
        assert_eq!(data["category"], json!("constraint_violation"));
        assert_eq!(data["phase"], json!("execute"));
        assert_eq!(data["constraint"], json!("unique"));
        assert_eq!(data["engine_code"], json!("SQLITE_CONSTRAINT_PRIMARYKEY"));
        assert_eq!(data["transient"], json!(false));
        assert!(data["message"].is_string());
        assert!(data.get("sql_state").is_none());
    }

    #[test]
    fn a_postgres_error_carries_its_sql_state() {
        let error =
            DbError::new(Operation::Commit, DbErrorKind::ConstraintViolation).with_code("23503");
        let data = error_data(Platform::Postgres, &error);
        assert_eq!(data["sql_state"], json!("23503"));
        assert_eq!(data["constraint"], json!("foreign_key"));
        assert_eq!(data["phase"], json!("commit"));
        assert!(data.get("engine_code").is_none());
    }

    #[test]
    fn an_error_without_code_has_neither_code_nor_constraint() {
        let error = DbError::new(Operation::Commit, DbErrorKind::ConnectionLost);
        let data = error_data(Platform::Postgres, &error);
        assert_eq!(data["category"], json!("connection_lost"));
        for absent in ["sql_state", "engine_code", "constraint"] {
            assert!(data.get(absent).is_none(), "{absent}");
        }
    }

    #[test]
    fn an_unknown_sqlite_code_is_kept_as_a_number() {
        let error = DbError::new(Operation::Execute, DbErrorKind::Driver).with_code("999999");
        assert_eq!(
            error_data(Platform::Sqlite, &error)["engine_code"],
            json!("999999")
        );
    }
}
