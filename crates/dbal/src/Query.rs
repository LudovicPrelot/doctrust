//! Miroir de `src/Query.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : `getSQL`, `getParams` et
//! `getTypes` gardent les noms Doctrine ; aucune parité n'est revendiquée. Le contrat
//! DBAL (docs/moteur-rust.md § R2.2) y ajoute le dialecte connu du SQL, des paramètres
//! positionnels typés (un `NULL` porte son type, `getTypes` en est déduit), au besoin
//! le schéma attendu du résultat et une limite de durée d'exécution. Le générateur ORM
//! traite les identifiants à part, via ses métadonnées et le dialecte.
//!
//! Sa forme de débogage ne montre ni le texte SQL ni les valeurs liées : seulement le
//! dialecte, la longueur du SQL et le type de chaque paramètre.

use crate::row::Column;
use crate::value::{Platform, Value, ValueType};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// SQL d'un dialecte connu avec ses paramètres positionnels typés.
#[derive(Clone, PartialEq)]
pub struct Query {
    dialect: Platform,
    sql: String,
    params: Vec<Value>,
    expected: Option<Arc<[Column]>>,
    time_limit: Option<Duration>,
}

impl Query {
    pub fn new(dialect: Platform, sql: impl Into<String>) -> Self {
        Self {
            dialect,
            sql: sql.into(),
            params: Vec::new(),
            expected: None,
            time_limit: None,
        }
    }

    /// Paramètres positionnels, dans l'ordre des marqueurs du SQL.
    pub fn with_params(mut self, params: Vec<Value>) -> Self {
        self.params = params;
        self
    }

    /// Schéma attendu du résultat.
    pub fn expecting(mut self, columns: Arc<[Column]>) -> Self {
        self.expected = Some(columns);
        self
    }

    /// Durée d'exécution au-delà de laquelle le pilote annule la requête.
    pub fn with_time_limit(mut self, limit: Duration) -> Self {
        self.time_limit = Some(limit);
        self
    }

    pub fn dialect(&self) -> Platform {
        self.dialect
    }

    pub fn getSQL(&self) -> &str {
        &self.sql
    }

    pub fn getParams(&self) -> &[Value] {
        &self.params
    }

    /// Type de chaque paramètre, dans l'ordre.
    pub fn getTypes(&self) -> Vec<ValueType> {
        self.params.iter().map(Value::value_type).collect()
    }

    pub fn expected(&self) -> Option<&Arc<[Column]>> {
        self.expected.as_ref()
    }

    pub fn time_limit(&self) -> Option<Duration> {
        self.time_limit
    }
}

impl fmt::Debug for Query {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let types: Vec<String> = self
            .params
            .iter()
            .map(|value| value.value_type().to_string())
            .collect();
        f.debug_struct("Query")
            .field("dialect", &self.dialect)
            .field("sql_len", &self.sql.len())
            .field("param_types", &types)
            .field("expected_columns", &self.expected.as_ref().map(|c| c.len()))
            .field("time_limit", &self.time_limit)
            .finish()
    }
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Query.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
