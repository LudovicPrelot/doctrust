//! Miroir de `src/Statement.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : seul `bindValue` est
//! porté, pour des paramètres positionnels typés (docs/moteur-rust.md § R2.2) ; les
//! paramètres nommés et les autres méthodes de Doctrine restent à porter. Aucune parité
//! n'est revendiquée.

use crate::error::QueryError;
use crate::value::{Platform, Value};
use crate::Query::Query;
use std::collections::BTreeMap;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Statement.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Requête préparée : SQL d'un dialecte connu et valeurs liées par position (à partir
/// de 1, comme Doctrine).
#[derive(Debug, Clone)]
pub struct Statement {
    dialect: Platform,
    sql: String,
    params: BTreeMap<usize, Value>,
}

impl Statement {
    pub fn new(dialect: Platform, sql: impl Into<String>) -> Self {
        Self {
            dialect,
            sql: sql.into(),
            params: BTreeMap::new(),
        }
    }

    /// Lie une valeur typée à la position `param` (1 pour le premier marqueur) ; une
    /// nouvelle liaison remplace la précédente. `NULL` se lie par une valeur nulle
    /// typée, par exemple `None::<i64>`.
    pub fn bindValue(&mut self, param: usize, value: impl Into<Value>) -> Result<(), QueryError> {
        if param == 0 {
            return Err(QueryError::InvalidPosition { position: param });
        }
        self.params.insert(param, value.into());
        Ok(())
    }

    /// Requête à exécuter : chaque position de 1 à la plus grande liée doit l'être.
    pub fn query(&self) -> Result<Query, QueryError> {
        if let Some(position) = (1..=self.params.len()).find(|p| !self.params.contains_key(p)) {
            return Err(QueryError::MissingParameter { position });
        }
        let query = Query::new(self.dialect, self.sql.clone())
            .with_params(self.params.values().cloned().collect());
        query.check_parameters()?;
        Ok(query)
    }
}
