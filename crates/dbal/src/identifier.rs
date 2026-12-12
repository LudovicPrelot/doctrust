//! Identifiant SQL validé : seule entrée des fragments que le DBAL génère lui-même
//! (docs/moteur-rust.md § R3.2). Les valeurs, elles, ne passent jamais par le texte SQL :
//! elles sont liées.
//!
//! La validation est commune aux deux moteurs : non vide, sans caractère NUL et d'au
//! plus 63 octets, limite de PostgreSQL (`NAMEDATALEN - 1`) au-delà de laquelle le
//! moteur tronquerait le nom sans le dire. L'échappement reste celui de la plateforme
//! (`quoteSingleIdentifier`) : un identifiant validé peut contenir des guillemets.

use crate::error::QueryError;
use std::fmt;

/// Longueur maximale, en octets, d'un identifiant accepté.
pub const MAX_IDENTIFIER_BYTES: usize = 63;

/// Nom de table, de colonne ou de schéma accepté pour la génération de SQL.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Identifier(String);

impl Identifier {
    /// Valide un nom brut ; le refus ne reprend pas le nom.
    pub fn new(name: &str) -> Result<Self, QueryError> {
        if name.is_empty() || name.contains('\0') || name.len() > MAX_IDENTIFIER_BYTES {
            return Err(QueryError::InvalidIdentifier);
        }
        Ok(Self(name.to_owned()))
    }

    /// Nom non échappé.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Identifier").field(&self.0).finish()
    }
}
