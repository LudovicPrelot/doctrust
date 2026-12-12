//! Miroir de `src/Driver/Connection.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : `exec` et `query`
//! gardent les noms Doctrine et portent une [`Query`] typée ; `lastInsertId` (R3.2)
//! rend un entier, la seule forme de clé générée prise en charge ; les autres
//! méthodes restent à porter. Aucune parité n'est revendiquée.
//!
//! Contrat asynchrone des pilotes (docs/moteur-rust.md § R2.2). Une API asynchrone
//! unique couvre l'exécution et la lecture : le client PostgreSQL peut céder la main
//! pendant les entrées-sorties et les deux pilotes partagent le même contrat de durée
//! de vie. Aucun type de bibliothèque tierce n'apparaît ici : les adaptateurs (R3)
//! concrétisent ce trait à la compilation.
//!
//! Une connexion de pilote est une session logique exclusive. Le résultat ouvert par
//! [`Connection::query`] l'emprunte jusqu'à sa libération : un second résultat ou une
//! exécution pendant la lecture ne compile pas.

use crate::error::DbError;
use crate::Driver::Result::Result as DriverResult;
use crate::Query::Query;
use std::future::Future;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/Connection.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Session logique exclusive d'un pilote.
pub trait Connection: Send {
    /// Résultat qui emprunte la session jusqu'à sa libération.
    type Result<'s>: DriverResult
    where
        Self: 's;

    /// Exécute la requête et rend le nombre de lignes affectées.
    fn exec(
        &mut self,
        query: Query,
    ) -> impl Future<Output = std::result::Result<u64, DbError>> + Send;

    /// Exécute la requête et ouvre le flux de son résultat.
    fn query(
        &mut self,
        query: Query,
    ) -> impl Future<Output = std::result::Result<Self::Result<'_>, DbError>> + Send;

    /// Clé générée par la dernière insertion de cette session, lue sur cette même
    /// session (docs/moteur-rust.md § R3.2). Sans clé à lire :
    /// [`DbErrorKind::NoIdentityValue`](crate::DbErrorKind::NoIdentityValue).
    fn lastInsertId(&mut self) -> impl Future<Output = std::result::Result<i64, DbError>> + Send;
}
