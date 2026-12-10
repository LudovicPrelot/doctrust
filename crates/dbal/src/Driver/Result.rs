//! Miroir de `src/Driver/Result.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : `fetchNumeric` garde le
//! nom Doctrine et rend une ligne positionnelle ; les autres méthodes restent à porter.
//! Aucune parité n'est revendiquée.
//!
//! Flux de lignes lu à la demande (docs/moteur-rust.md § R2.2) : le consommateur
//! déclenche chaque lecture par `fetchNumeric().await`. Libérer le résultat (le
//! détruire) rend la session ; un résultat abandonné avant sa fin laisse la session à
//! remettre en état.

use crate::error::DbError;
use crate::row::Row;
use std::future::Future;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/Result.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Flux de lignes d'un pilote.
pub trait Result: Send {
    /// Ligne suivante ; `None` à la fin. Une erreur est terminale : le flux ne
    /// produit plus rien ensuite.
    fn fetchNumeric(
        &mut self,
    ) -> impl Future<Output = Option<std::result::Result<Row, DbError>>> + Send;

    /// Nombre de lignes que la file intermédiaire contrôlée par l'adaptateur peut
    /// retenir ; les tampons propres au pilote sont documentés par l'adaptateur.
    fn buffer_capacity(&self) -> usize;
}
