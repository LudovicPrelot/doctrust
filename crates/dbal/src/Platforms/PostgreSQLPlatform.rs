//! Miroir de `src/Platforms/PostgreSQLPlatform.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` pour la frontière du dialecte (docs/moteur-rust.md § R3.2) : marqueurs
//! natifs `$n`, pagination par défaut de Doctrine, `RETURNING`, séquences, colonnes
//! d'identité et schémas.

use super::AbstractPlatform::AbstractPlatform;

/// Dialecte PostgreSQL.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostgreSQLPlatform;

impl AbstractPlatform for PostgreSQLPlatform {
    fn placeholder(&self, n: usize) -> String {
        format!("${n}")
    }

    fn supports_returning(&self) -> bool {
        true
    }

    fn supportsSequences(&self) -> bool {
        true
    }

    fn supportsIdentityColumns(&self) -> bool {
        true
    }

    fn supportsSchemas(&self) -> bool {
        true
    }
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Platforms/PostgreSQLPlatform.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
