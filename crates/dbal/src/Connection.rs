//! Miroir de `src/Connection.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : `executeStatement` et
//! `executeQuery` gardent les noms Doctrine et portent une [`Query`] typée ; les autres
//! méthodes de Doctrine restent à porter. Aucune parité n'est revendiquée.
//!
//! La connexion possède sa session logique exclusive (docs/moteur-rust.md § R2.2). Le
//! flux rendu par `executeQuery` l'emprunte jusqu'à sa libération :
//!
//! ```compile_fail
//! use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
//! use doctrust_dbal::Connection::Connection;
//! use doctrust_dbal::Query::Query;
//!
//! async fn two_streams<S: DriverConnection>(connection: &mut Connection<S>, query: Query) {
//!     let first = connection.executeQuery(query.clone()).await;
//!     let second = connection.executeQuery(query).await; // emprunt toujours actif
//!     drop((first, second));
//! }
//! ```
//!
//! Une fois le premier flux libéré, la connexion sert à nouveau :
//!
//! ```
//! use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
//! use doctrust_dbal::Connection::Connection;
//! use doctrust_dbal::Query::Query;
//!
//! async fn one_after_the_other<S: DriverConnection>(connection: &mut Connection<S>, query: Query) {
//!     let first = connection.executeQuery(query.clone()).await;
//!     drop(first);
//!     let second = connection.executeQuery(query).await;
//!     drop(second);
//! }
//! ```

use crate::error::DbError;
use crate::Driver::Connection::Connection as DriverConnection;
use crate::Query::Query;
use crate::Result::Result as DbalResult;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Connection.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Connexion Doctrine sur une session logique exclusive.
#[derive(Debug)]
pub struct Connection<S: DriverConnection> {
    session: S,
}

impl<S: DriverConnection> Connection<S> {
    pub fn new(session: S) -> Self {
        Self { session }
    }

    /// Exécute une requête d'écriture et rend le nombre de lignes affectées.
    pub async fn executeStatement(&mut self, query: Query) -> Result<u64, DbError> {
        self.session.exec(query).await
    }

    /// Exécute une requête de lecture et ouvre son résultat, qui emprunte la connexion.
    pub async fn executeQuery(
        &mut self,
        query: Query,
    ) -> Result<DbalResult<S::Result<'_>>, DbError> {
        self.session.query(query).await.map(DbalResult::new)
    }

    /// Clé générée par la dernière insertion, lue sur la même session.
    pub async fn lastInsertId(&mut self) -> Result<i64, DbError> {
        self.session.lastInsertId().await
    }

    /// Session sous-jacente.
    pub fn session(&self) -> &S {
        &self.session
    }

    /// Rend la session sous-jacente.
    pub fn into_session(self) -> S {
        self.session
    }
}
