//! Liaison des paramètres d'une [`Query`] dans une requête SQLx (docs/moteur-rust.md
//! § R2.1 et R3.1). Fichier propre au projet, sans source Doctrine.
//!
//! Chaque paramètre passe d'abord par la matrice de R2 (`conversion::bind`), qui le
//! refuse avant toute exécution. Un `NULL` est lié avec le type PostgreSQL de son type
//! attendu (`BOOL`, `INT8`, `FLOAT8`, `TEXT`, `BYTEA`, `NUMERIC`) : le serveur ne sait
//! pas inférer celui d'un paramètre seul. Le décimal est lié en `NUMERIC` par
//! [`Numeric`], sans perte (docs/moteur-rust.md § R3.3).

use crate::error;
use crate::numeric::Numeric;
use doctrust_dbal::conversion;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    ConversionError, ConversionErrorKind, DbError, Operation, Platform, Value, ValueType,
};
use sqlx::postgres::{PgArguments, Postgres};
use sqlx::AssertSqlSafe;

/// Requête SQLx qui possède son SQL et ses arguments : son flux peut vivre aussi
/// longtemps que l'emprunt de la session.
pub(crate) type Bound = sqlx::query::Query<'static, Postgres, PgArguments>;

fn unsupported(operation: Operation, value_type: ValueType) -> DbError {
    error::conversion(
        operation,
        ConversionError::new(
            ConversionErrorKind::Unsupported,
            Platform::Postgres,
            value_type,
            None,
        ),
    )
}

/// Requête SQLx de `query`, paramètres liés, ou erreur avant toute exécution.
pub(crate) fn bind(operation: Operation, query: &Query) -> Result<Bound, DbError> {
    if query.dialect() != Platform::Postgres {
        return Err(error::wrong_dialect(operation, query.dialect()));
    }
    query
        .check_parameters()
        .map_err(|e| error::malformed(operation, e))?;
    let mut bound = sqlx::query(AssertSqlSafe(query.getSQL().to_owned()));
    for value in query.getParams() {
        let stored = conversion::bind(Platform::Postgres, value.value_type(), value)
            .map_err(|e| error::conversion(operation, e))?;
        bound = match stored {
            Value::Null(ValueType::Boolean) => bound.bind(None::<bool>),
            Value::Null(ValueType::Integer) => bound.bind(None::<i64>),
            Value::Null(ValueType::Float) => bound.bind(None::<f64>),
            Value::Null(ValueType::Text) => bound.bind(None::<String>),
            Value::Null(ValueType::Bytes) => bound.bind(None::<Vec<u8>>),
            Value::Null(ValueType::Decimal { .. }) => bound.bind(None::<Numeric>),
            Value::Null(other) => return Err(unsupported(operation, other)),
            Value::Boolean(b) => bound.bind(b),
            Value::Integer(n) => bound.bind(n),
            Value::Float(f) => bound.bind(f),
            Value::Text(text) => bound.bind(text),
            Value::Bytes(bytes) => bound.bind(bytes),
            Value::Decimal(decimal) => bound.bind(Numeric(decimal)),
        };
    }
    Ok(bound)
}
