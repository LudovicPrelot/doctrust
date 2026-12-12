//! Miroir de `src/Platforms/SQLitePlatform.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` pour la frontière du dialecte (docs/moteur-rust.md § R3.2) : marqueur
//! `?`, pagination (`LIMIT -1` quand seul l'offset est demandé, SQLite refusant
//! `OFFSET` sans `LIMIT`) et capacités testées. `RETURNING` est disponible depuis
//! SQLite 3.35 ; le pilote embarque 3.54.1 (`libsqlite3-sys` 0.40.0).

use super::AbstractPlatform::AbstractPlatform;

/// Dialecte SQLite.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SQLitePlatform;

impl AbstractPlatform for SQLitePlatform {
    fn placeholder(&self, _n: usize) -> String {
        "?".to_owned()
    }

    fn doModifyLimitQuery(&self, query: &str, limit: Option<u64>, offset: u64) -> String {
        if limit.is_none() && offset > 0 {
            return format!("{query} LIMIT -1 OFFSET {offset}");
        }
        match limit {
            Some(limit) if offset > 0 => format!("{query} LIMIT {limit} OFFSET {offset}"),
            Some(limit) => format!("{query} LIMIT {limit}"),
            None => query.to_owned(),
        }
    }

    fn supports_returning(&self) -> bool {
        true
    }

    fn supportsIdentityColumns(&self) -> bool {
        true
    }
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Platforms/SQLitePlatform.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
