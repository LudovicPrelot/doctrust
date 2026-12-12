//! Miroir de `src/SQL/Parser/Visitor.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported`. Les trois méthodes Doctrine gardent leur nom ; le texte reçu est le
//! fragment exact du SQL. Ajout propre au projet : `accept_numbered_parameter`, pour les
//! marqueurs numérotés que Doctrine ne distingue pas (`$n` de PostgreSQL, `?NNN` de
//! SQLite).

/// Reçoit, dans l'ordre, les fragments du SQL découpé par le `Parser`.
pub trait Visitor {
    /// Marqueur positionnel `?`.
    fn acceptPositionalParameter(&mut self, sql: &str);

    /// Marqueur nommé (`:nom` ; en SQLite aussi `@nom` et `$nom`).
    fn acceptNamedParameter(&mut self, sql: &str);

    /// Marqueur numéroté (`$n` en PostgreSQL, `?n` en SQLite), avec son numéro.
    /// Propre au projet.
    fn accept_numbered_parameter(&mut self, sql: &str, n: usize);

    /// Tout autre fragment, littéraux et commentaires compris.
    fn acceptOther(&mut self, sql: &str);
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/SQL/Parser/Visitor.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
