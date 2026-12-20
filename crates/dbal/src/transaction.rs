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
//! Une unité imbriquée est un savepoint qui emprunte la transaction : la finaliser
//! hors ordre, avant son savepoint, ne compile pas.
//!
//! ```compile_fail
//! use doctrust_dbal::pool::Recover;
//! use doctrust_dbal::transaction::Transaction;
//!
//! async fn outer_first<S: Recover>(mut outer: Transaction<'_, S>) {
//!     let inner = outer.savepoint().await.unwrap();
//!     let _ = outer.commit().await; // savepoint toujours ouvert
//!     let _ = inner.commit().await;
//! }
//! ```
//!
//! Un savepoint lâché sans finalisation laisse un état inconnu : la transaction
//! englobante refuse alors son `commit` ([`DbErrorKind::TransactionState`]) mais
//! accepte son `rollback`.
//!
//! Garde de durée de vie : une transaction lâchée sans finalisation (fermeture
//! anticipée, futur abandonné pendant `commit` ou `rollback`) ne peut pas attendre un
//! rollback ; elle signale sa session à remettre en état ([`Recover::invalidate`]) et
//! le pool la vérifie avant tout nouvel emprunt.
//!
//! `COMMIT` refusé par le moteur : la session est remise en état aussitôt
//! ([`Recover::reset`]), car SQLite garde la transaction ouverte là où PostgreSQL
//! l'annule. L'issue annoncée, annulée avec certitude, est ainsi vraie sur la session
//! elle-même (DOCT-116). Si la remise en état réussit, la suite du bail s'exécute en
//! autocommit ; si elle échoue ([`DbError::cleanup`] présent), la session est
//! invalidée : l'appelant rend le bail, et le pool la remet en état ou l'écarte avant
//! tout nouvel emprunt.
//!
//! Exception (DOCT-119) : un refus dont le pilote n'a pas pu établir l'issue (aucune
//! transaction ouverte au `COMMIT`, ou état illisible) porte l'issue inconnue qu'il a
//! qualifiée. Ni remise
//! en état ni « annulée » : la session est invalidée, comme après une connexion perdue.
//!
//! Instructions de contrôle (DOCT-120) : `exec` et `query` refusent avant tout envoi
//! une instruction de contrôle de transaction (`BEGIN`, `START`, `COMMIT`, `END`,
//! `ROLLBACK`, `ABORT`, `SAVEPOINT`, `RELEASE`, `PREPARE TRANSACTION`, classées par
//! [`crate::control`]) : [`DbErrorKind::TransactionState`] sous l'opération de l'appel,
//! [`QueryError::TransactionControl`] en cause. Rien n'est envoyé, la transaction reste
//! ouverte et utilisable : l'appelant passe par `begin`, `savepoint`, `commit` et
//! `rollback`, seuls à envoyer ces instructions.

use crate::control::is_transaction_control;
use crate::error::{CommitOutcome, DbError, DbErrorKind, Operation, QueryError};
use crate::pool::Recover;
use crate::value::Platform;
use crate::Driver::Connection::Connection as DriverConnection;
use crate::Query::Query;
use crate::Result::Result as DbalResult;

/// Transaction ouverte sur une session exclusive, ou savepoint d'une transaction
/// ouverte (unité imbriquée).
pub struct Transaction<'c, S: Recover> {
    session: &'c mut S,
    platform: Platform,
    /// 0 pour la transaction, n pour le savepoint `spn`.
    depth: usize,
    finished: bool,
    /// Une unité imbriquée a été lâchée sans finalisation : son état est inconnu.
    poisoned: bool,
    /// Drapeau `poisoned` de l'unité englobante (savepoint uniquement).
    parent: Option<&'c mut bool>,
}

impl<'c, S: Recover> Transaction<'c, S> {
    /// Ouvre la transaction (`BEGIN`) sur la session empruntée.
    pub async fn begin(session: &'c mut S, platform: Platform) -> Result<Self, DbError> {
        control(session, platform, Operation::Begin, "BEGIN").await?;
        Ok(Self {
            session,
            platform,
            depth: 0,
            finished: false,
            poisoned: false,
            parent: None,
        })
    }

    /// Ouvre une unité imbriquée (`SAVEPOINT`). Elle emprunte cette unité jusqu'à sa
    /// finalisation : l'unité englobante ne se finalise pas avant elle.
    pub async fn savepoint(&mut self) -> Result<Transaction<'_, S>, DbError> {
        let depth = self.depth + 1;
        let sql = format!("SAVEPOINT sp{depth}");
        control(self.session, self.platform, Operation::Savepoint, &sql).await?;
        Ok(Transaction {
            session: &mut *self.session,
            platform: self.platform,
            depth,
            finished: false,
            poisoned: false,
            parent: Some(&mut self.poisoned),
        })
    }

    /// Exécute la requête dans la transaction et rend les lignes affectées. Une
    /// instruction de contrôle de transaction est refusée sans être envoyée.
    pub async fn exec(&mut self, query: Query) -> Result<u64, DbError> {
        refuse_control(Operation::Execute, &query)?;
        self.session.exec(query).await
    }

    /// Ouvre un flux dans la transaction ; il l'emprunte jusqu'à sa fermeture. Une
    /// instruction de contrôle de transaction est refusée sans être envoyée.
    pub async fn query(
        &mut self,
        query: Query,
    ) -> Result<DbalResult<<S as DriverConnection>::Result<'_>>, DbError> {
        refuse_control(Operation::Query, &query)?;
        self.session.query(query).await.map(DbalResult::new)
    }

    /// Clé générée par la dernière insertion, lue dans la transaction.
    #[allow(non_snake_case)]
    pub async fn lastInsertId(&mut self) -> Result<i64, DbError> {
        self.session.lastInsertId().await
    }

    /// Valide la transaction (`COMMIT`) ou le savepoint (`RELEASE SAVEPOINT`), dont
    /// les écritures restent sous le contrôle de l'unité englobante. Refusé
    /// ([`DbErrorKind::TransactionState`]) si une unité imbriquée a été lâchée sans
    /// finalisation.
    ///
    /// `Ok` : validé. Un `COMMIT` de la transaction en échec porte son issue
    /// ([`DbError::commit_outcome`]) :
    /// - refusé par le moteur, la transaction est annulée avec certitude. Certains
    ///   moteurs la laissent pourtant ouverte (SQLite, sur une clé étrangère différée) :
    ///   la session est donc remise en état ([`Recover::reset`]) avant de rendre
    ///   l'issue. Si cette remise en état réussit, la session reste utilisable, en
    ///   autocommit. Si elle échoue, son échec est joint à l'erreur
    ///   ([`DbError::cleanup`]) et la session est invalidée : rendre le bail plutôt
    ///   que de s'en resservir. L'issue reste annulée, puisque rien n'est relancé ;
    /// - connexion perdue ou délai dépassé, l'issue est inconnue et la session est
    ///   invalidée ;
    /// - issue que le pilote n'a pas pu établir, qualifiée d'inconnue sur son erreur
    ///   ([`DbError::with_commit_outcome`]) : aucune transaction n'était ouverte au
    ///   moment du `COMMIT` (annulée par le moteur, comme le fait SQLite sur
    ///   `INSERT OR ROLLBACK` ou `RAISE(ROLLBACK)` : des écritures ont pu partir en
    ///   autocommit depuis), ou son état n'a pas pu être lu (SQLite). L'issue reste
    ///   inconnue, aucune remise en état n'est tentée et la session est invalidée
    ///   (DOCT-119).
    ///
    /// Aucun `COMMIT` ni aucune écriture n'est relancé implicitement. L'appelant ne peut
    /// pas clore ni rouvrir la transaction à l'insu de ce contrat : [`Transaction::exec`]
    /// et [`Transaction::query`] refusent les instructions de contrôle (DOCT-120).
    pub async fn commit(mut self) -> Result<(), DbError> {
        if self.poisoned {
            return Err(DbError::new(
                Operation::Commit,
                DbErrorKind::TransactionState,
            ));
        }
        let sql = match self.depth {
            0 => "COMMIT".to_owned(),
            depth => format!("RELEASE SAVEPOINT sp{depth}"),
        };
        match control(self.session, self.platform, Operation::Commit, &sql).await {
            Ok(()) => {
                self.finished = true;
                Ok(())
            }
            Err(error) if self.depth == 0 => match error.kind() {
                // Issue inconnue, d'après la catégorie ou qualifiée par le pilote : la
                // garde invalide la session.
                _ if error.commit_outcome() == Some(CommitOutcome::Unknown) => Err(error),
                DbErrorKind::ConnectionLost | DbErrorKind::Timeout => {
                    Err(error.with_commit_outcome(CommitOutcome::Unknown))
                }
                // Refusé par le moteur : la remise en état clôt une transaction restée
                // ouverte (DOCT-116). En échec, la garde invalide la session.
                _ => {
                    let error = error.with_commit_outcome(CommitOutcome::RolledBack);
                    match self.session.reset().await {
                        Ok(()) => {
                            self.finished = true;
                            Err(error)
                        }
                        Err(cleanup) => Err(error.with_cleanup(cleanup)),
                    }
                }
            },
            Err(error) => Err(error),
        }
    }

    /// Annule la transaction (`ROLLBACK`) ou les seules écritures du savepoint
    /// (`ROLLBACK TO SAVEPOINT` puis `RELEASE SAVEPOINT`, l'état antérieur est
    /// préservé), et attend la réponse du moteur.
    pub async fn rollback(mut self) -> Result<(), DbError> {
        match self.depth {
            0 => control(self.session, self.platform, Operation::Rollback, "ROLLBACK").await?,
            depth => {
                let to = format!("ROLLBACK TO SAVEPOINT sp{depth}");
                control(self.session, self.platform, Operation::Rollback, &to).await?;
                let release = format!("RELEASE SAVEPOINT sp{depth}");
                control(self.session, self.platform, Operation::Rollback, &release).await?;
            }
        }
        self.finished = true;
        Ok(())
    }

    /// Chemin d'erreur : annule l'unité, attend la réponse du moteur et rend
    /// l'erreur d'origine, à laquelle l'échec éventuel du rollback est joint
    /// ([`DbError::cleanup`]). Un rollback non confirmé laisse la session à vérifier.
    pub async fn rollback_after(self, error: DbError) -> DbError {
        match self.rollback().await {
            Ok(()) => error,
            Err(cleanup) => error.with_cleanup(cleanup),
        }
    }
}

impl<S: Recover> Drop for Transaction<'_, S> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        match self.parent.as_deref_mut() {
            // Savepoint : l'unité englobante ne peut plus être validée, mais son
            // rollback reste possible.
            Some(parent) => *parent = true,
            None => self.session.invalidate(),
        }
    }
}

/// Refus, avant tout envoi, d'une instruction de contrôle de transaction passée par
/// l'appelant (DOCT-120) ; le SQL n'est pas repris dans l'erreur.
fn refuse_control(operation: Operation, query: &Query) -> Result<(), DbError> {
    if is_transaction_control(query.dialect(), query.getSQL()) {
        return Err(DbError::new(operation, DbErrorKind::TransactionState)
            .with_source(QueryError::TransactionControl));
    }
    Ok(())
}

/// Instruction de contrôle de transaction, commune à SQLite et PostgreSQL ; un échec
/// est rapporté sous l'opération de transaction, l'erreur du pilote en cause. Ce chemin
/// interne n'est pas soumis à [`refuse_control`].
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

/// Même catégorie, même code et même issue de `COMMIT` qualifiée par le pilote, sous
/// `operation`, avec l'erreur d'origine en cause.
fn during(operation: Operation, error: DbError) -> DbError {
    let mut wrapped = DbError::new(operation, error.kind());
    if let Some(code) = error.code() {
        wrapped = wrapped.with_code(code.to_owned());
    }
    if let Some(outcome) = error.commit_outcome() {
        wrapped = wrapped.with_commit_outcome(outcome);
    }
    wrapped.with_source(error)
}
