//! Miroir de `src/Driver/PgSQL/Driver.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : le pilote ouvre les
//! sessions PostgreSQL du contrat R2 ([`Connector`]) au lieu de l'extension PHP `pgsql`.
//! `connect` garde le nom Doctrine ; aucune parité n'est revendiquée.
//!
//! Configuration (docs/moteur-rust.md § R3.1) :
//! - le DSN est fourni par l'appelant (en test : `ORM_TEST_POSTGRES_URL`) et n'est
//!   jamais affiché : [`Driver`] ne montre en débogage que l'hôte, le port et la base ;
//! - `search_path` peut viser un schéma isolé ([`Driver::with_search_path`]) ;
//! - une ouverture au-delà de `connect_timeout` échoue en [`DbErrorKind::Timeout`] ;
//! - l'isolation est celle du serveur (`read committed` par défaut) ;
//! - chaque session lit son `pg_backend_pid()` à l'ouverture, cible de l'annulation
//!   d'une instruction lâchée (DOCT-106) ;
//! - TLS : désactivé sauf feature `tls` (rustls) et `sslmode` dans le DSN.

use super::Connection::Connection;
use doctrust_dbal::pool::Connector;
use doctrust_dbal::{DbError, DbErrorKind, ErrorMessage, Operation, Platform};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{ConnectOptions as _, Connection as _};
use std::fmt;
use std::future::Future;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/PgSQL/Driver.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Délai par défaut d'ouverture d'une connexion.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Nom d'application annoncé au serveur (`pg_stat_activity`).
pub const APPLICATION_NAME: &str = "doctrust";

/// Pilote PostgreSQL : ouvre des sessions exclusives sur une base.
pub struct Driver {
    options: PgConnectOptions,
    connect_timeout: Duration,
    opened: AtomicUsize,
}

impl fmt::Debug for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Ni utilisateur ni mot de passe.
        f.debug_struct("Driver")
            .field("host", &self.options.get_host())
            .field("port", &self.options.get_port())
            .field("database", &self.options.get_database())
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}

/// DSN illisible ; le DSN lui-même n'est pas recopié.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidDsn;

impl fmt::Display for InvalidDsn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::AcquireInvalidDsn.write(f, &[&Platform::Postgres])
    }
}

impl std::error::Error for InvalidDsn {}

impl Driver {
    /// Pilote sur la base désignée par le DSN `postgres://…`.
    pub fn from_url(url: &str) -> Result<Self, DbError> {
        let options = PgConnectOptions::from_str(url).map_err(|_| {
            DbError::new(Operation::Acquire, DbErrorKind::Driver).with_source(InvalidDsn)
        })?;
        Ok(Self {
            // Ni SQL ni requête lente dans les journaux de SQLx.
            options: options
                .application_name(APPLICATION_NAME)
                .disable_statement_logging(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            opened: AtomicUsize::new(0),
        })
    }

    /// Chemin de recherche des sessions ouvertes (schéma isolé d'un test).
    pub fn with_search_path(mut self, schema: &str) -> Self {
        self.options = self.options.options([("search_path", schema)]);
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
        let opening = PgConnection::connect_with(&self.options);
        let connection = tokio::time::timeout(self.connect_timeout, opening)
            .await
            .map_err(|_| DbError::new(Operation::Acquire, DbErrorKind::Timeout))?
            .map_err(|e| crate::error::from_sqlx(Operation::Acquire, e))?;
        // Les annulations passent par une connexion annexe aux mêmes options, non
        // comptée dans `opened` : elle ne porte aucune session.
        let options = Arc::new(self.options.clone());
        let session = Connection::open(connection, options, self.connect_timeout).await?;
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
