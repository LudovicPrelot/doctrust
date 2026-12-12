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

use crate::error::QueryError;
use crate::row::Column;
use crate::value::{Platform, Value, ValueType};
use crate::SQL::Parser::Parser;
use crate::SQL::Parser::Visitor::Visitor;
use std::collections::BTreeSet;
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
    /// Nombre de paramètres qu'un message `Bind` PostgreSQL transporte (entier non
    /// signé de 16 bits).
    pub const POSTGRES_PARAMETER_LIMIT: usize = u16::MAX as usize;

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

    /// Contrôle avant exécution des marqueurs du SQL contre les paramètres liés
    /// (docs/moteur-rust.md § R3.2). SQLite : autant de `?` que de paramètres.
    /// PostgreSQL : le plus grand `$n` égale le nombre de paramètres et chaque position
    /// apparaît, au plus [`Self::POSTGRES_PARAMETER_LIMIT`] fois. Les marqueurs nommés ou
    /// numérotés en SQLite sont refusés. La limite de SQLite
    /// (`SQLITE_MAX_VARIABLE_NUMBER`) dépend de sa compilation : le moteur la fait
    /// respecter lui-même, en erreur `Driver` sans effet.
    pub fn check_parameters(&self) -> Result<(), QueryError> {
        let mut markers = Markers::default();
        Parser::new(self.dialect).parse(&self.sql, &mut markers);
        if markers.unsupported {
            return Err(QueryError::UnsupportedMarker);
        }
        let bound = self.params.len();
        match self.dialect {
            Platform::Sqlite => {
                if !markers.numbered.is_empty() {
                    return Err(QueryError::UnsupportedMarker);
                }
                if markers.positional != bound {
                    return Err(QueryError::ParameterCount {
                        declared: markers.positional,
                        bound,
                    });
                }
            }
            Platform::Postgres => {
                // `$0` n'existe pas : PostgreSQL numérote à partir de 1.
                if markers.numbered.contains(&0) {
                    return Err(QueryError::UnsupportedMarker);
                }
                // Le message `Bind` porte le nombre de paramètres sur 16 bits.
                if bound > Self::POSTGRES_PARAMETER_LIMIT {
                    return Err(QueryError::TooManyParameters {
                        bound,
                        limit: Self::POSTGRES_PARAMETER_LIMIT,
                    });
                }
                let declared = markers.numbered.last().copied().unwrap_or(0);
                if declared != bound {
                    return Err(QueryError::ParameterCount { declared, bound });
                }
                if let Some(position) = (1..=bound).find(|p| !markers.numbered.contains(p)) {
                    return Err(QueryError::UnusedParameter { position });
                }
            }
        }
        Ok(())
    }
}

/// Marqueurs relevés par le `Parser`.
#[derive(Default)]
struct Markers {
    positional: usize,
    numbered: BTreeSet<usize>,
    unsupported: bool,
}

impl Visitor for Markers {
    fn acceptPositionalParameter(&mut self, _sql: &str) {
        self.positional += 1;
    }

    fn acceptNamedParameter(&mut self, _sql: &str) {
        self.unsupported = true;
    }

    fn accept_numbered_parameter(&mut self, _sql: &str, n: usize) {
        self.numbered.insert(n);
    }

    fn acceptOther(&mut self, _sql: &str) {}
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
