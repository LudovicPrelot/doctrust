//! Miroir de `src/Driver/SQLite3/Result.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : le flux SQLite concrétise
//! `Driver::Result` du contrat R2 ; `fetchNumeric` garde le nom Doctrine. Aucune parité
//! n'est revendiquée.
//!
//! Le flux emprunte la session jusqu'à sa libération et lit une ligne par appel. Les
//! lignes produites par le fil SQLite de SQLx passent par une file bornée
//! ([`buffer_capacity`](DriverResult::buffer_capacity), fixée par le pilote) ; SQLite
//! garde en outre ses propres pages en cache. Une erreur est terminale. Un flux libéré
//! avant sa fin, ou après une erreur, signale sa session à remettre en état : la
//! remise en état interrompt d'abord la requête encore en cours dans le moteur.

use crate::decode;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::{Column, DbError, Operation, Row};
use futures_core::stream::BoxStream;
use sqlx::sqlite::SqliteRow;
use std::future::poll_fn;
use std::sync::Arc;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/SQLite3/Result.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Flux de lignes d'une session SQLite.
pub struct Result<'s> {
    rows: BoxStream<'s, std::result::Result<SqliteRow, sqlx::Error>>,
    expected: Option<Arc<[Column]>>,
    columns: Option<Arc<[Column]>>,
    capacity: usize,
    /// Drapeau « instruction lâchée » de la session empruntée : sa remise en état
    /// interrompt d'abord ce que le moteur exécute encore (DOCT-106).
    abandoned: &'s mut bool,
    /// Le moteur a signalé la fin du flux.
    exhausted: bool,
    /// Une erreur a été rendue : plus aucune ligne.
    failed: bool,
}

impl<'s> Result<'s> {
    pub(crate) fn new(
        rows: BoxStream<'s, std::result::Result<SqliteRow, sqlx::Error>>,
        expected: Option<Arc<[Column]>>,
        capacity: usize,
        abandoned: &'s mut bool,
    ) -> Self {
        Self {
            rows,
            expected,
            columns: None,
            capacity,
            abandoned,
            exhausted: false,
            failed: false,
        }
    }
}

impl DriverResult for Result<'_> {
    async fn fetchNumeric(&mut self) -> Option<std::result::Result<Row, DbError>> {
        if self.exhausted || self.failed {
            return None;
        }
        let next = poll_fn(|context| self.rows.as_mut().poll_next(context)).await;
        let outcome = match next {
            None => {
                self.exhausted = true;
                return None;
            }
            Some(Err(e)) => Err(crate::error::from_sqlx(Operation::Fetch, e)),
            Some(Ok(row)) => decode::row(&row, self.expected.as_ref(), &mut self.columns),
        };
        self.failed = outcome.is_err();
        Some(outcome)
    }

    fn buffer_capacity(&self) -> usize {
        self.capacity
    }
}

impl Drop for Result<'_> {
    fn drop(&mut self) {
        if !self.exhausted {
            *self.abandoned = true;
        }
    }
}
