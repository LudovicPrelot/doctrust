//! Lecture d'une ligne SQLx en [`Row`] du contrat (docs/moteur-rust.md § R2.1 et
//! R3.1). Fichier propre au projet, sans source Doctrine.
//!
//! Le type de chaque colonne est celui du schéma attendu de la [`Query`], à défaut celui
//! que PostgreSQL déclare pour la colonne. La valeur brute est lue selon le type
//! PostgreSQL de la colonne (`INT2`/`INT4`/`INT8` en entier de 64 bits, `FLOAT4`/`FLOAT8`
//! en flottant, `TEXT`/`VARCHAR`/`BPCHAR`/`NAME` en texte, `BOOL`, `BYTEA`, `NUMERIC` en
//! décimal exact), puis convertie dans le type attendu par la matrice de R2. Les autres
//! types sont refusés en lecture. Un `NULL` porte le type de sa colonne.
//!
//! `NUMERIC` exige un schéma attendu : SQLx ne rend pas la précision ni l'échelle
//! déclarées de la colonne, et le décimal du contrat les porte dans son type
//! (docs/moteur-rust.md § R3.3).
//!
//! [`Query`]: doctrust_dbal::Query::Query

use crate::error;
use crate::numeric;
use doctrust_dbal::conversion;
use doctrust_dbal::{
    Column, ColumnError, ConversionError, DbError, DbErrorKind, Operation, Platform, Row, Value,
    ValueType,
};
use sqlx::postgres::PgRow;
use sqlx::{Column as _, Row as _, TypeInfo as _, ValueRef as _};
use std::sync::Arc;

fn fetch_error(source: impl std::error::Error + Send + Sync + 'static) -> DbError {
    DbError::new(Operation::Fetch, DbErrorKind::Driver).with_source(source)
}

/// Type du contrat d'un type de colonne PostgreSQL lu par l'adaptateur.
pub(crate) fn column_type(name: &str) -> Option<ValueType> {
    match name {
        "BOOL" => Some(ValueType::Boolean),
        "INT2" | "INT4" | "INT8" => Some(ValueType::Integer),
        "FLOAT4" | "FLOAT8" => Some(ValueType::Float),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" => Some(ValueType::Text),
        "BYTEA" => Some(ValueType::Bytes),
        _ => None,
    }
}

/// Valeur brute de la colonne `index`, selon son type PostgreSQL ; `None` pour `NULL`.
/// `expected` qualifie le refus d'un `NUMERIC` sans décimal du contrat.
fn raw(row: &PgRow, index: usize, expected: ValueType) -> Result<Option<Value>, DbError> {
    let value = row
        .try_get_raw(index)
        .map_err(|e| error::from_sqlx(Operation::Fetch, e))?;
    if value.is_null() {
        return Ok(None);
    }
    let type_name = row.columns()[index].type_info().name().to_owned();
    if type_name == "NUMERIC" {
        return match numeric::decode(value) {
            Ok(Ok(decimal)) => Ok(Some(Value::Decimal(decimal))),
            Ok(Err(kind)) => Err(error::conversion(
                Operation::Fetch,
                ConversionError::new(kind, Platform::Postgres, expected, None),
            )),
            Err(format) => Err(error::from_sqlx(
                Operation::Fetch,
                sqlx::Error::Decode(format),
            )),
        };
    }
    let decoded = match type_name.as_str() {
        "BOOL" => row.try_get::<bool, _>(index).map(Value::Boolean),
        "INT2" => row
            .try_get::<i16, _>(index)
            .map(|n| Value::Integer(n.into())),
        "INT4" => row
            .try_get::<i32, _>(index)
            .map(|n| Value::Integer(n.into())),
        "INT8" => row.try_get::<i64, _>(index).map(Value::Integer),
        "FLOAT4" => row.try_get::<f32, _>(index).map(|f| Value::Float(f.into())),
        "FLOAT8" => row.try_get::<f64, _>(index).map(Value::Float),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" => row.try_get::<String, _>(index).map(Value::Text),
        "BYTEA" => row.try_get::<Vec<u8>, _>(index).map(Value::Bytes),
        _ => {
            return Err(fetch_error(error::UnsupportedColumn {
                position: index,
                type_name,
            }))
        }
    };
    decoded
        .map(Some)
        .map_err(|e| error::from_sqlx(Operation::Fetch, e))
}

/// Colonnes du résultat : noms du serveur, types attendus ou déclarés.
fn columns(row: &PgRow, expected: Option<&Arc<[Column]>>) -> Result<Arc<[Column]>, DbError> {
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
            let declared = column.type_info().name();
            let value_type = match expected {
                Some(expected) => Some(expected[position].value_type()),
                None => column_type(declared),
            };
            value_type
                .map(|value_type| Column::new(column.name(), value_type))
                .ok_or_else(|| {
                    fetch_error(error::UnsupportedColumn {
                        position,
                        type_name: declared.to_owned(),
                    })
                })
        })
        .collect()
}

/// Ligne du contrat lue depuis `row` ; `shape` retient les colonnes de la première.
pub(crate) fn row(
    row: &PgRow,
    expected: Option<&Arc<[Column]>>,
    shape: &mut Option<Arc<[Column]>>,
) -> Result<Row, DbError> {
    let columns = match shape {
        Some(columns) => columns.clone(),
        None => shape.insert(columns(row, expected)?).clone(),
    };
    let values = columns
        .iter()
        .enumerate()
        .map(
            |(index, column)| match raw(row, index, column.value_type())? {
                None => Ok(Value::Null(column.value_type())),
                Some(raw) => conversion::decode(Platform::Postgres, column.value_type(), raw)
                    .map_err(|e| error::conversion(Operation::Fetch, e)),
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Row::new(columns, values).map_err(fetch_error)
}
