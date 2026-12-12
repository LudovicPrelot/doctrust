//! Liaison des paramètres d'une [`Query`] dans une requête SQLx (docs/moteur-rust.md
//! § R2.1 et R3.1). Fichier propre au projet, sans source Doctrine.
//!
//! Chaque paramètre passe d'abord par la matrice de R2 (`conversion::bind`), qui le
//! refuse avant toute exécution ou le rend sous sa représentation de stockage SQLite :
//! booléen en entier, décimal en texte à échelle fixe, `-0` normalisé, `NaN` refusé.

use crate::error;
use doctrust_dbal::conversion;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, Operation, Platform, Value};
use sqlx::sqlite::{Sqlite, SqliteArguments};
use sqlx::AssertSqlSafe;

/// Requête SQLx qui possède son SQL et ses arguments : son flux peut vivre aussi
/// longtemps que l'emprunt de la session.
pub(crate) type Bound = sqlx::query::Query<'static, Sqlite, SqliteArguments>;

/// Requête SQLx de `query`, paramètres liés, ou erreur avant toute exécution.
pub(crate) fn bind(operation: Operation, query: &Query) -> Result<Bound, DbError> {
    if query.dialect() != Platform::Sqlite {
        return Err(error::wrong_dialect(operation, query.dialect()));
    }
    query
        .check_parameters()
        .map_err(|e| error::malformed(operation, e))?;
    let mut bound = sqlx::query(AssertSqlSafe(query.getSQL().to_owned()));
    for value in query.getParams() {
        let stored = conversion::bind(Platform::Sqlite, value.value_type(), value)
            .map_err(|e| error::conversion(operation, e))?;
        bound = match stored {
            Value::Null(_) => bound.bind(None::<i64>),
            Value::Integer(n) => bound.bind(n),
            Value::Float(f) => bound.bind(f),
            Value::Text(text) => bound.bind(text),
            Value::Bytes(bytes) => bound.bind(bytes),
            // La matrice de R2 a déjà rendu booléens et décimaux sous leur stockage.
            Value::Boolean(_) | Value::Decimal(_) => {
                unreachable!("représentation de stockage SQLite")
            }
        };
    }
    Ok(bound)
}
