//! Transactions du contrat DBAL (docs/moteur-rust.md § R2.3). Fichier propre au
//! projet : Doctrine gère les transactions dans `Connection.php`, sans type dédié.
//!
//! Une [`Transaction`] possède l'emprunt exclusif de sa session depuis `begin` jusqu'à
//! `commit` ou `rollback`. Le flux ouvert par [`Transaction::query`] emprunte la
//! transaction : il doit être fermé avant la finalisation.
//!
//! ```compile_fail
//! use doctrust_dbal::pool::Recover;
//! use doctrust_dbal::transaction::Transaction;
//! use doctrust_dbal::Query::Query;
//!
//! async fn commit_while_reading<S: Recover>(mut transaction: Transaction<'_, S>, query: Query) {
//!     let rows = transaction.query(query).await;
//!     let _ = transaction.commit().await; // flux toujours ouvert
//!     drop(rows);
//! }
//! ```
//!
//! Une fois le flux fermé, la transaction se finalise :
//!
//! ```
//! use doctrust_dbal::pool::Recover;
//! use doctrust_dbal::transaction::Transaction;
//! use doctrust_dbal::Query::Query;
//!
//! async fn commit_after_reading<S: Recover>(mut transaction: Transaction<'_, S>, query: Query) {
//!     let rows = transaction.query(query).await;
//!     drop(rows);
//!     let _ = transaction.commit().await;
//! }
//! ```
//!
//! Garde de durée de vie : une transaction lâchée sans finalisation (fermeture
//! anticipée, futur abandonné pendant `commit` ou `rollback`) ne peut pas attendre un
//! rollback ; elle signale sa session à remettre en état ([`Recover::invalidate`]) et
//! le pool la vérifie avant tout nouvel emprunt.

use crate::error::{DbError, Operation};
use crate::pool::Recover;
use crate::value::Platform;
use crate::Driver::Connection::Connection as DriverConnection;
use crate::Query::Query;
use crate::Result::Result as DbalResult;

/// Transaction ouverte sur une session exclusive.
pub struct Transaction<'c, S: Recover> {
    session: &'c mut S,
    platform: Platform,
    finished: bool,
}

impl<'c, S: Recover> Transaction<'c, S> {
    /// Ouvre la transaction (`BEGIN`) sur la session empruntée.
    pub async fn begin(session: &'c mut S, platform: Platform) -> Result<Self, DbError> {
        control(session, platform, Operation::Begin, "BEGIN").await?;
        Ok(Self {
            session,
            platform,
            finished: false,
        })
    }

    /// Exécute la requête dans la transaction et rend les lignes affectées.
    pub async fn exec(&mut self, query: Query) -> Result<u64, DbError> {
        self.session.exec(query).await
    }

    /// Ouvre un flux dans la transaction ; il l'emprunte jusqu'à sa fermeture.
    pub async fn query(
        &mut self,
        query: Query,
    ) -> Result<DbalResult<<S as DriverConnection>::Result<'_>>, DbError> {
        self.session.query(query).await.map(DbalResult::new)
    }

    /// Valide la transaction (`COMMIT`).
    pub async fn commit(mut self) -> Result<(), DbError> {
        control(self.session, self.platform, Operation::Commit, "COMMIT").await?;
        self.finished = true;
        Ok(())
    }

    /// Annule la transaction (`ROLLBACK`) et attend la réponse du moteur.
    pub async fn rollback(mut self) -> Result<(), DbError> {
        control(self.session, self.platform, Operation::Rollback, "ROLLBACK").await?;
        self.finished = true;
        Ok(())
    }
}

impl<S: Recover> Drop for Transaction<'_, S> {
    fn drop(&mut self) {
        if !self.finished {
            self.session.invalidate();
        }
    }
}

/// Instruction de contrôle de transaction, commune à SQLite et PostgreSQL ; un échec
/// est rapporté sous l'opération de transaction, l'erreur du pilote en cause.
async fn control<S: Recover>(
    session: &mut S,
    platform: Platform,
    operation: Operation,
    sql: &str,
) -> Result<(), DbError> {
    session
        .exec(Query::new(platform, sql))
        .await
        .map(|_| ())
        .map_err(|error| during(operation, error))
}

/// Même catégorie et même code, sous `operation`, avec l'erreur d'origine en cause.
fn during(operation: Operation, error: DbError) -> DbError {
    let mut wrapped = DbError::new(operation, error.kind());
    if let Some(code) = error.code() {
        wrapped = wrapped.with_code(code.to_owned());
    }
    wrapped.with_source(error)
}
