//! Erreurs d'un mapping refusé (docs/moteur-rust.md § R4.1). Fichier propre au projet,
//! déclaré dans `project_files` de `contracts/compat/php/file-map.json` : à l'exécution,
//! Doctrine s'arrête à la première erreur.

use crate::message::ErrorMessage;
use crate::Mapping::MappingException::MappingException;
use std::fmt;

/// Nombre maximal d'erreurs que garde [`MappingErrors`].
pub const MAX_ERRORS: usize = 100;

/// Erreurs d'un mapping refusé : toutes sont comptées, les [`MAX_ERRORS`] premières sont
/// gardées.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingErrors {
    errors: Vec<MappingException>,
    total: usize,
}

impl MappingErrors {
    pub(crate) fn new() -> Self {
        Self {
            errors: Vec::new(),
            total: 0,
        }
    }

    pub(crate) fn push(&mut self, error: MappingException) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(error);
        }
        self.total += 1;
    }

    /// Premières erreurs, au plus [`MAX_ERRORS`].
    pub fn errors(&self) -> &[MappingException] {
        &self.errors
    }

    /// Nombre d'erreurs trouvées, gardées ou non.
    pub fn total(&self) -> usize {
        self.total
    }

    /// Cas du catalogue ; sa clé est stable.
    pub fn message(&self) -> ErrorMessage {
        ErrorMessage::MappingRefused
    }
}

/// Une ligne d'en-tête, puis une ligne par erreur gardée.
impl fmt::Display for MappingErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message()
            .write(f, &[&self.total, &self.errors.len()])?;
        self.errors
            .iter()
            .try_for_each(|error| write!(f, "\n- {error}"))
    }
}

impl std::error::Error for MappingErrors {}
