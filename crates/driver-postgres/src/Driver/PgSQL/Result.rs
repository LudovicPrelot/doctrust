//! Miroir de `src/Driver/PgSQL/Result.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : le flux PostgreSQL concrétise
//! `Driver::Result` du contrat R2 ; `fetchNumeric` garde le nom Doctrine. Aucune parité
//! n'est revendiquée.
//!
//! Le flux emprunte la session jusqu'à sa libération et lit une ligne par appel : la
//! ligne suivante n'est décodée du protocole qu'à la demande
//! ([`buffer_capacity`](DriverResult::buffer_capacity) vaut 1). Le tampon de réception
//! de SQLx (octets) et l'envoi du serveur s'y ajoutent. Une erreur est terminale. Un
//! flux libéré avant sa fin, ou après une erreur, signale sa session à remettre en état :
//! la remise en état annule d'abord la requête côté serveur.

use crate::decode;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::{Column, DbError, Operation, Row};
use futures_core::stream::BoxStream;
use sqlx::postgres::PgRow;
use std::future::poll_fn;
use std::sync::Arc;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/PgSQL/Result.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Flux de lignes d'une session PostgreSQL.
pub struct Result<'s> {
    rows: BoxStream<'s, std::result::Result<PgRow, sqlx::Error>>,
    expected: Option<Arc<[Column]>>,
    columns: Option<Arc<[Column]>>,
    capacity: usize,
    /// Drapeau « instruction lâchée » de la session empruntée : sa remise en état
    /// annule d'abord la requête côté serveur (DOCT-106).
    abandoned: &'s mut bool,
    /// Le moteur a signalé la fin du flux.
    exhausted: bool,
    /// Une erreur a été rendue : plus aucune ligne.
    failed: bool,
}

impl<'s> Result<'s> {
    pub(crate) fn new(
        rows: BoxStream<'s, std::result::Result<PgRow, sqlx::Error>>,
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
