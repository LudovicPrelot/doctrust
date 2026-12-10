//! R2.2.a : une requête porte un SQL de dialecte connu, des paramètres positionnels
//! typés et, au besoin, un schéma attendu ; `Statement::bindValue` garde le nom
//! Doctrine (docs/moteur-rust.md § R2.2).

use doctrust_dbal::Query::Query;
use doctrust_dbal::Statement::Statement;
use doctrust_dbal::{Column, Platform, QueryError, Value, ValueType};
use std::sync::Arc;

#[test]
fn a_query_carries_dialect_sql_and_ordered_typed_parameters() {
    let query = Query::new(Platform::Postgres, "SELECT $1, $2")
        .with_params(vec![Value::from(7_i64), Value::Null(ValueType::Text)]);
    assert_eq!(query.dialect(), Platform::Postgres);
    assert_eq!(query.getSQL(), "SELECT $1, $2");
    assert_eq!(
        query.getParams(),
        &[Value::Integer(7), Value::Null(ValueType::Text)]
    );
    assert!(query.expected().is_none());
}

#[test]
fn a_query_may_carry_its_expected_schema() {
    let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
    let query = Query::new(Platform::Sqlite, "SELECT id FROM t").expecting(columns.clone());
    assert!(Arc::ptr_eq(query.expected().unwrap(), &columns));
}

#[test]
fn bind_value_orders_parameters_by_position() {
    let mut statement = Statement::new(Platform::Sqlite, "SELECT ?, ?");
    statement.bindValue(2, "b").unwrap();
    statement.bindValue(1, 1_i64).unwrap();
    let query = statement.query().unwrap();
    assert_eq!(query.getParams(), &[Value::Integer(1), Value::from("b")]);
    assert_eq!(query.dialect(), Platform::Sqlite);
    assert_eq!(query.getSQL(), "SELECT ?, ?");
}

#[test]
fn binding_again_replaces_the_value() {
    let mut statement = Statement::new(Platform::Sqlite, "SELECT ?");
    statement.bindValue(1, 1_i64).unwrap();
    statement.bindValue(1, 2_i64).unwrap();
    assert_eq!(statement.query().unwrap().getParams(), &[Value::Integer(2)]);
}

#[test]
fn a_null_is_bound_explicitly_with_its_type() {
    let mut statement = Statement::new(Platform::Postgres, "SELECT $1");
    statement.bindValue(1, None::<i64>).unwrap();
    assert_eq!(
        statement.query().unwrap().getParams(),
        &[Value::Null(ValueType::Integer)]
    );
}

#[test]
fn positions_start_at_one_and_leave_no_gap() {
    let mut statement = Statement::new(Platform::Sqlite, "SELECT ?, ?, ?");
    assert_eq!(
        statement.bindValue(0, 1_i64),
        Err(QueryError::InvalidPosition { position: 0 })
    );
    statement.bindValue(1, 1_i64).unwrap();
    statement.bindValue(3, 3_i64).unwrap();
    assert_eq!(
        statement.query().unwrap_err(),
        QueryError::MissingParameter { position: 2 }
    );
}

#[test]
fn debug_output_hides_sql_text_and_bound_values() {
    let query = Query::new(Platform::Sqlite, "SELECT secret_column FROM t WHERE x = ?")
        .with_params(vec![Value::from("valeur-liée-confidentielle")]);
    let debug = format!("{query:?}");
    assert!(!debug.contains("secret_column"), "{debug}");
    assert!(!debug.contains("confidentielle"), "{debug}");
    assert!(debug.contains("Text"), "{debug}");
}

#[test]
fn get_types_follows_the_parameters() {
    let query = Query::new(Platform::Sqlite, "SELECT ?, ?")
        .with_params(vec![Value::from(true), Value::Null(ValueType::Bytes)]);
    assert_eq!(query.getTypes(), vec![ValueType::Boolean, ValueType::Bytes]);
}
