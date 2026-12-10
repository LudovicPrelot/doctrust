//! R2.1.c : une ligne se lit par position avec ses métadonnées de colonnes ; deux
//! alias identiques ne s'écrasent pas et une lecture par nom ambigu échoue
//! (docs/moteur-rust.md § R2.1).

use doctrust_dbal::{Column, ColumnError, Row, Value, ValueType};
use std::sync::Arc;

fn columns(spec: &[(&str, ValueType)]) -> Arc<[Column]> {
    spec.iter()
        .map(|(name, value_type)| Column::new(*name, *value_type))
        .collect()
}

#[test]
fn two_identical_aliases_stay_readable_by_index() {
    let row = Row::new(
        columns(&[("id", ValueType::Integer), ("id", ValueType::Integer)]),
        vec![Value::from(1_i64), Value::from(2_i64)],
    )
    .unwrap();
    assert_eq!(row.len(), 2);
    assert_eq!(row.get(0), Ok(&Value::Integer(1)));
    assert_eq!(row.get(1), Ok(&Value::Integer(2)));
    assert_eq!(row.columns()[1].name(), "id");
}

#[test]
fn reading_an_ambiguous_name_fails_and_names_the_positions() {
    let row = Row::new(
        columns(&[
            ("id", ValueType::Integer),
            ("name", ValueType::Text),
            ("id", ValueType::Integer),
        ]),
        vec![Value::from(1_i64), Value::from("a"), Value::from(2_i64)],
    )
    .unwrap();
    let error = row.get_by_name("id").unwrap_err();
    assert_eq!(
        error,
        ColumnError::Ambiguous {
            name: "id".to_owned(),
            positions: vec![0, 2],
        }
    );
    assert_eq!(error.to_string(), "colonne ambiguë « id » : positions 0, 2");
    assert_eq!(row.get_by_name("name"), Ok(&Value::Text("a".to_owned())));
}

#[test]
fn unknown_name_and_out_of_range_index_are_errors() {
    let row = Row::new(
        columns(&[("id", ValueType::Integer)]),
        vec![Value::from(1_i64)],
    )
    .unwrap();
    assert_eq!(
        row.get_by_name("missing"),
        Err(ColumnError::Unknown {
            name: "missing".to_owned()
        })
    );
    assert_eq!(
        row.get(1),
        Err(ColumnError::OutOfRange { index: 1, len: 1 })
    );
}

#[test]
fn values_must_match_the_column_metadata() {
    assert_eq!(
        Row::new(columns(&[("id", ValueType::Integer)]), vec![]).unwrap_err(),
        ColumnError::CountMismatch {
            columns: 1,
            values: 0
        }
    );
    assert_eq!(
        Row::new(
            columns(&[("id", ValueType::Integer)]),
            vec![Value::from("1")]
        )
        .unwrap_err(),
        ColumnError::TypeMismatch {
            position: 0,
            expected: ValueType::Integer,
            found: ValueType::Text,
        }
    );
}

#[test]
fn a_row_of_nulls_differs_from_an_empty_result() {
    let cols = columns(&[("a", ValueType::Text), ("b", ValueType::Integer)]);
    let empty: Vec<Row> = Vec::new();
    let nulls = [Row::new(
        cols.clone(),
        vec![Value::from(None::<String>), Value::from(None::<i64>)],
    )
    .unwrap()];
    assert!(empty.is_empty());
    assert_eq!(nulls.len(), 1);
    assert!(nulls[0].values().iter().all(Value::is_null));
    assert_eq!(
        nulls[0].get_by_name("b"),
        Ok(&Value::Null(ValueType::Integer))
    );
}

#[test]
fn rows_of_one_result_share_their_column_metadata() {
    let cols = columns(&[("id", ValueType::Integer)]);
    let first = Row::new(cols.clone(), vec![Value::from(1_i64)]).unwrap();
    let second = Row::new(cols.clone(), vec![Value::from(2_i64)]).unwrap();
    assert!(Arc::ptr_eq(first.columns_arc(), second.columns_arc()));
}
