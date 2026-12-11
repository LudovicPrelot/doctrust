//! Lecture d'une ligne SQLx en [`Row`] du contrat (docs/moteur-rust.md § R2.1 et
//! R3.1). Fichier propre au projet, sans source Doctrine.
//!
//! Le type de chaque colonne est celui du schéma attendu de la [`Query`], à défaut le
//! type déclaré de la colonne, à défaut celui de la valeur de la première ligne. La
//! valeur brute est lue selon sa classe de stockage SQLite, puis convertie dans ce type
//! par la matrice de R2 (`conversion::decode`) : un booléen relu depuis `0`/`1`, un
//! décimal depuis son texte. Un `NULL` porte le type de sa colonne.
//!
//! [`Query`]: doctrust_dbal::Query::Query

use crate::error;
use doctrust_dbal::conversion;
use doctrust_dbal::{
    Column, ColumnError, DbError, DbErrorKind, Operation, Platform, Row, Value, ValueType,
};
use sqlx::sqlite::SqliteRow;
use sqlx::{Column as _, Row as _, TypeInfo as _, ValueRef as _};
use std::sync::Arc;

/// Type d'une colonne SQLite déclarée, quand il est connu. `name` est le nom que SQLx
/// déduit du type déclaré par la règle d'affinité de SQLite (`VARCHAR(255)` donne `TEXT`,
/// `BIGINT` donne `INTEGER`) ; `NUMERIC` et les dates restent inconnus, et la colonne
/// prend alors le type attendu ou celui de la première valeur lue.
pub(crate) fn declared_type(name: &str) -> Option<ValueType> {
    match name.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT" | "BIGINT" | "INT8" => Some(ValueType::Integer),
        "REAL" | "FLOAT" | "DOUBLE" => Some(ValueType::Float),
        "TEXT" | "VARCHAR" | "CLOB" => Some(ValueType::Text),
        "BLOB" => Some(ValueType::Bytes),
        "BOOLEAN" => Some(ValueType::Boolean),
        _ => None,
    }
}

fn fetch_error(source: impl std::error::Error + Send + Sync + 'static) -> DbError {
    DbError::new(Operation::Fetch, DbErrorKind::Driver).with_source(source)
}

/// Valeur brute de la colonne `index`, selon sa classe de stockage ; `None` pour `NULL`.
fn raw(row: &SqliteRow, index: usize) -> Result<Option<Value>, DbError> {
    let value = row
        .try_get_raw(index)
        .map_err(|e| error::from_sqlx(Operation::Fetch, e))?;
    if value.is_null() {
        return Ok(None);
    }
    let storage = value.type_info().name().to_owned();
    let decoded = match storage.as_str() {
        "INTEGER" => row.try_get_unchecked::<i64, _>(index).map(Value::Integer),
        "REAL" => row.try_get_unchecked::<f64, _>(index).map(Value::Float),
        "TEXT" => row.try_get_unchecked::<String, _>(index).map(Value::Text),
        "BLOB" => row.try_get_unchecked::<Vec<u8>, _>(index).map(Value::Bytes),
        _ => return Err(fetch_error(error::UnknownStorage { position: index })),
    };
    decoded
        .map(Some)
        .map_err(|e| error::from_sqlx(Operation::Fetch, e))
}

/// Colonnes du résultat : noms du moteur, types attendus, déclarés ou observés.
fn columns(
    row: &SqliteRow,
    expected: Option<&Arc<[Column]>>,
    raws: &[Option<Value>],
) -> Result<Arc<[Column]>, DbError> {
    let found = row.columns();
    if let Some(expected) = expected {
        if expected.len() != found.len() {
            return Err(fetch_error(ColumnError::CountMismatch {
                columns: expected.len(),
                values: found.len(),
            }));
        }
    }
    found
        .iter()
        .enumerate()
        .map(|(position, column)| {
            let value_type = match expected {
                Some(expected) => Some(expected[position].value_type()),
                None => declared_type(column.type_info().name())
                    .or_else(|| raws[position].as_ref().map(Value::value_type)),
            };
            value_type
                .map(|value_type| Column::new(column.name(), value_type))
                .ok_or_else(|| fetch_error(error::UntypedColumn { position }))
        })
        .collect()
}

/// Ligne du contrat lue depuis `row` ; `shape` retient les colonnes de la première.
pub(crate) fn row(
    row: &SqliteRow,
    expected: Option<&Arc<[Column]>>,
    shape: &mut Option<Arc<[Column]>>,
) -> Result<Row, DbError> {
    let raws = (0..row.columns().len())
        .map(|index| raw(row, index))
        .collect::<Result<Vec<_>, _>>()?;
    let columns = match shape {
        Some(columns) => columns.clone(),
        None => shape.insert(columns(row, expected, &raws)?).clone(),
    };
    let values = raws
        .into_iter()
        .zip(columns.iter())
        .map(|(raw, column)| match raw {
            None => Ok(Value::Null(column.value_type())),
            Some(raw) => conversion::decode(Platform::Sqlite, column.value_type(), raw)
                .map_err(|e| error::conversion(Operation::Fetch, e)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Row::new(columns, values).map_err(fetch_error)
}
