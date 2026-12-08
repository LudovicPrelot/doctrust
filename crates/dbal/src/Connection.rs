//! Miroir de `src/Connection.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : le fichier fixe le
//! chemin et le nom ; aucune parité n'est revendiquée.

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Connection.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
