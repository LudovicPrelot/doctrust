//! La façade `doctrust` réexporte le modèle des valeurs de `doctrust-dbal`
//! (docs/moteur-rust.md § R2.1).

use doctrust::dbal::{Value, ValueType};

#[test]
fn the_facade_reexports_the_value_model() {
    let value = Value::Null(ValueType::Float);
    assert!(value.is_null());
    assert_eq!(value.value_type(), ValueType::Float);
}
