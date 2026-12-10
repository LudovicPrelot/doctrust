//! Ligne de résultat lue par position (docs/moteur-rust.md § R2.1).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. Une ligne garde ses valeurs dans l'ordre des
//! colonnes avec leurs métadonnées : deux alias identiques restent lisibles par index,
//! et une lecture par un nom porté par plusieurs colonnes échoue. La projection ORM
//! fournit ses propres alias uniques.

use crate::error::ColumnError;
use crate::value::{Value, ValueType};
use std::sync::Arc;

/// Métadonnées d'une colonne de résultat : alias et type attendu.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Column {
    name: String,
    value_type: ValueType,
}

impl Column {
    pub fn new(name: impl Into<String>, value_type: ValueType) -> Self {
        Self {
            name: name.into(),
            value_type,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn value_type(&self) -> ValueType {
        self.value_type
    }
}

/// Ligne de résultat : une valeur par colonne, dans l'ordre des colonnes. Les lignes
/// d'un même résultat partagent leurs métadonnées.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    columns: Arc<[Column]>,
    values: Vec<Value>,
}

impl Row {
    /// Ligne dont chaque valeur, `NULL` compris, a le type attendu de sa colonne.
    pub fn new(columns: Arc<[Column]>, values: Vec<Value>) -> Result<Self, ColumnError> {
        if columns.len() != values.len() {
            return Err(ColumnError::CountMismatch {
                columns: columns.len(),
                values: values.len(),
            });
        }
        if let Some((position, (column, value))) = columns
            .iter()
            .zip(&values)
            .enumerate()
            .find(|(_, (column, value))| column.value_type != value.value_type())
        {
            return Err(ColumnError::TypeMismatch {
                position,
                expected: column.value_type,
                found: value.value_type(),
            });
        }
        Ok(Self { columns, values })
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Métadonnées partagées avec les autres lignes du résultat.
    pub fn columns_arc(&self) -> &Arc<[Column]> {
        &self.columns
    }

    pub fn values(&self) -> &[Value] {
        &self.values
    }

    /// Valeur à la position donnée.
    pub fn get(&self, index: usize) -> Result<&Value, ColumnError> {
        self.values.get(index).ok_or(ColumnError::OutOfRange {
            index,
            len: self.values.len(),
        })
    }

    /// Position de la seule colonne qui porte ce nom.
    pub fn position(&self, name: &str) -> Result<usize, ColumnError> {
        let positions: Vec<usize> = self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| column.name == name)
            .map(|(position, _)| position)
            .collect();
        match positions.as_slice() {
            [position] => Ok(*position),
            [] => Err(ColumnError::Unknown {
                name: name.to_owned(),
            }),
            _ => Err(ColumnError::Ambiguous {
                name: name.to_owned(),
                positions,
            }),
        }
    }

    /// Valeur de la seule colonne qui porte ce nom ; un nom ambigu est une erreur.
    pub fn get_by_name(&self, name: &str) -> Result<&Value, ColumnError> {
        self.position(name).map(|position| &self.values[position])
    }
}
