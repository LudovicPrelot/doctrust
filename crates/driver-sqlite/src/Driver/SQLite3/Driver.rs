//! Miroir de `src/Driver/SQLite3/Driver.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : le pilote ouvre les
//! sessions SQLite du contrat R2 ([`Connector`]) au lieu de l'extension PHP `sqlite3`.
//! `connect` garde le nom Doctrine ; aucune parité n'est revendiquée.
//!
//! Chaque connexion ouverte (docs/moteur-rust.md § R3.1) :
//! - active les contraintes de clés étrangères (`PRAGMA foreign_keys = ON` par connexion) ;
//! - attend un écrivain concurrent au plus `busy_timeout` ; au-delà, l'opération échoue
//!   en [`DbErrorKind::Timeout`] (`SQLITE_BUSY`) ;
//! - échoue en [`DbErrorKind::Timeout`] si l'ouverture dépasse `connect_timeout` ;
//! - porte le rappel de progression qui interrompt une instruction lâchée (DOCT-106).
//!
//! [`Driver::memory`] donne une base privée par connexion, pour les tests à une
//! connexion ; [`Driver::file`] une base partagée en journal WAL, pour les tests à
//! plusieurs connexions.

use super::Connection::Connection;
use doctrust_dbal::pool::Connector;
use doctrust_dbal::{DbError, DbErrorKind, Operation};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode};
use sqlx::{ConnectOptions as _, Connection as _};
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/SQLite3/Driver.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Attente par défaut d'un écrivain concurrent.
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Délai par défaut d'ouverture d'une connexion.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Lignes que la file entre le fil SQLite et le flux peut retenir.
pub const DEFAULT_ROW_BUFFER: usize = 32;

/// Pilote SQLite : ouvre des sessions exclusives sur une base.
#[derive(Debug)]
pub struct Driver {
    options: SqliteConnectOptions,
    connect_timeout: Duration,
    row_buffer: usize,
    opened: AtomicUsize,
}

impl Driver {
    fn new(options: SqliteConnectOptions) -> Self {
        Self {
            options: options
                .foreign_keys(true)
                .busy_timeout(DEFAULT_BUSY_TIMEOUT)
                .row_buffer_size(DEFAULT_ROW_BUFFER)
                // Ni SQL ni requête lente dans les journaux de SQLx.
                .disable_statement_logging(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            row_buffer: DEFAULT_ROW_BUFFER,
            opened: AtomicUsize::new(0),
        }
    }

    /// Base en mémoire, privée à chaque connexion.
    pub fn memory() -> Self {
        Self::new(SqliteConnectOptions::new().in_memory(true))
    }

    /// Base dans un fichier, créé au besoin et partagé par les connexions, en WAL.
    pub fn file(path: impl AsRef<Path>) -> Self {
        Self::new(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal),
        )
    }

    /// Attente maximale d'un écrivain concurrent avant `SQLITE_BUSY`.
    pub fn with_busy_timeout(mut self, timeout: Duration) -> Self {
        self.options = self.options.busy_timeout(timeout);
        self
    }

    /// Délai d'ouverture d'une connexion.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Connexions physiques ouvertes par ce pilote.
    pub fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    /// Ouvre une session exclusive.
    pub async fn connect(&self) -> Result<Connection, DbError> {
        let opening = SqliteConnection::connect_with(&self.options);
        let connection = tokio::time::timeout(self.connect_timeout, opening)
            .await
            .map_err(|_| DbError::new(Operation::Acquire, DbErrorKind::Timeout))?
            .map_err(|e| crate::error::from_sqlx(Operation::Acquire, e))?;
        let session = Connection::open(connection, self.row_buffer).await?;
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(session)
    }
}

impl Connector for Driver {
    type Session = Connection;

    fn connect(&self) -> impl Future<Output = Result<Connection, DbError>> + Send {
        Driver::connect(self)
    }
}
