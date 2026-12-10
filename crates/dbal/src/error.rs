//! Erreurs du modèle des valeurs (docs/moteur-rust.md § R2.1).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. Un message nomme le pilote, les types et les
//! colonnes, jamais une valeur liée.

use crate::value::{Driver, ValueType};
use std::fmt;

/// Catégorie d'une conversion rejetée : une seule par rejet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversionErrorKind {
    /// Le type reçu ne se convertit pas dans le type attendu.
    TypeMismatch,
    /// La valeur sort des bornes du type attendu (entier, précision, échelle).
    Overflow,
    /// La valeur a le bon type mais une forme invalide (booléen SQLite hors 0 et 1,
    /// décimal illisible, NaN refusé).
    Malformed,
    /// Le type attendu est absent de la matrice des capacités du pilote : rejet avant
    /// toute exécution.
    Unsupported,
}

impl ConversionErrorKind {
    fn label(self) -> &'static str {
        match self {
            Self::TypeMismatch => "type incompatible",
            Self::Overflow => "dépassement",
            Self::Malformed => "valeur mal formée",
            Self::Unsupported => "type non pris en charge",
        }
    }
}

/// Conversion rejetée entre une valeur et le type attendu par un pilote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionError {
    kind: ConversionErrorKind,
    driver: Driver,
    expected: ValueType,
    found: Option<ValueType>,
}

impl ConversionError {
    pub fn new(
        kind: ConversionErrorKind,
        driver: Driver,
        expected: ValueType,
        found: Option<ValueType>,
    ) -> Self {
        Self {
            kind,
            driver,
            expected,
            found,
        }
    }

    pub fn kind(&self) -> ConversionErrorKind {
        self.kind
    }

    pub fn driver(&self) -> Driver {
        self.driver
    }

    pub fn expected(&self) -> ValueType {
        self.expected
    }

    /// Type reçu, quand il est connu.
    pub fn found(&self) -> Option<ValueType> {
        self.found
    }
}

impl fmt::Display for ConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "conversion refusée ({}) : {}, attendu {}",
            self.kind.label(),
            self.driver,
            self.expected
        )?;
        match self.found {
            Some(found) => write!(f, ", reçu {found}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for ConversionError {}

/// Accès à une colonne d'une ligne, ou construction d'une ligne, rejeté.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnError {
    /// Position hors de la ligne.
    OutOfRange { index: usize, len: usize },
    /// Aucune colonne ne porte ce nom.
    Unknown { name: String },
    /// Plusieurs colonnes portent ce nom : lire par position.
    Ambiguous { name: String, positions: Vec<usize> },
    /// Nombre de valeurs différent du nombre de colonnes.
    CountMismatch { columns: usize, values: usize },
    /// Valeur dont le type n'est pas celui de sa colonne.
    TypeMismatch {
        position: usize,
        expected: ValueType,
        found: ValueType,
    },
}

impl fmt::Display for ColumnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange { index, len } => {
                write!(f, "colonne {index} hors de la ligne ({len} colonnes)")
            }
            Self::Unknown { name } => write!(f, "colonne inconnue « {name} »"),
            Self::Ambiguous { name, positions } => {
                let positions: Vec<String> = positions.iter().map(usize::to_string).collect();
                write!(
                    f,
                    "colonne ambiguë « {name} » : positions {}",
                    positions.join(", ")
                )
            }
            Self::CountMismatch { columns, values } => {
                write!(f, "{values} valeurs pour {columns} colonnes")
            }
            Self::TypeMismatch {
                position,
                expected,
                found,
            } => write!(f, "colonne {position} : attendu {expected}, reçu {found}"),
        }
    }
}

impl std::error::Error for ColumnError {}

/// Requête mal formée avant toute exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    /// Les positions commencent à 1.
    InvalidPosition { position: usize },
    /// Position non liée alors qu'une position plus grande l'est.
    MissingParameter { position: usize },
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPosition { position } => {
                write!(
                    f,
                    "position de paramètre invalide : {position} (à partir de 1)"
                )
            }
            Self::MissingParameter { position } => {
                write!(f, "paramètre {position} non lié")
            }
        }
    }
}

impl std::error::Error for QueryError {}
