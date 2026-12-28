//! Témoin de coût (docs/reference-php-et-memoire.md § X1.3 point 4) : la section mesurée
//! des charges exécutée directement par SQLx, sans doctrust, comme le ferait une
//! application.
//!
//! - **Réglages.** Ceux des pilotes de doctrust : sous SQLite, fichier en WAL, clés
//!   étrangères actives et file de lignes du pilote SQLite de doctrust, avec l'attente d'un
//!   écrivain concurrent que la charge fixe pour ses deux pilotes (`harness::BUSY_TIMEOUT`) ;
//!   sous PostgreSQL, DSN de `ORM_TEST_POSTGRES_URL`, nom d'application et `search_path` du
//!   schéma frais. Ni SQL ni requête lente dans les journaux de SQLx.
//! - **Pool.** Le `Pool` de SQLx, de la taille du pool de doctrust, même délai d'emprunt,
//!   sans test à l'emprunt ni fermeture des connexions inactives. SQLx teste chaque
//!   connexion à son retour (`ping`) : ce coût fait partie de la référence.
//! - **Valeurs.** Paramètres liés comme les lie doctrust (entiers et textes) ; valeurs lues
//!   par leur type déclaré, textes empruntés à la ligne.
//! - **Erreurs.** Classées par les tables `classify` des pilotes de doctrust, d'après le
//!   code du moteur, et sous l'opération où doctrust les rapporte (`Fetch` pour la lecture
//!   d'un flux, exécution comprise). Jamais de DSN ni de valeur dans un message.

use crate::access::{Access, Cell, Held, Hold, PoolState, Rows, Session, Transaction};
use crate::harness::{ACQUIRE_TIMEOUT, BUSY_TIMEOUT};
use crate::reads::Stop;
use doctrust_dbal::{CommitOutcome, DbError, DbErrorKind, Operation, Value};
use doctrust_driver_postgres::error as postgres;
use doctrust_driver_postgres::Driver::PgSQL::Driver::APPLICATION_NAME;
use doctrust_driver_sqlite::error as sqlite;
use doctrust_driver_sqlite::Driver::SQLite3::Driver::DEFAULT_ROW_BUFFER;
use futures_core::stream::BoxStream;
use sqlx::pool::{PoolConnection, PoolOptions};
use sqlx::postgres::{PgConnectOptions, PgRow, Postgres};
use sqlx::sqlite::{Sqlite, SqliteConnectOptions, SqliteError, SqliteJournalMode, SqliteRow};
use sqlx::{AssertSqlSafe, ConnectOptions as _, Connection as _, Row as _, Type, ValueRef as _};
use std::future::poll_fn;
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Pool SQLx du témoin, compte des connexions qu'il a ouvertes et baux en cours.
pub struct Direct {
    pool: Engine,
    opened: Arc<AtomicUsize>,
    held: Held,
}

enum Engine {
    Sqlite(sqlx::Pool<Sqlite>),
    Postgres(sqlx::Pool<Postgres>),
}

/// Options communes du pool : taille, délai d'emprunt, connexions gardées, compte des
/// connexions ouvertes.
fn options<DB: sqlx::Database>(size: u32, opened: &Arc<AtomicUsize>) -> PoolOptions<DB> {
    let counter = Arc::clone(opened);
    PoolOptions::<DB>::new()
        .max_connections(size)
        .min_connections(0)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .test_before_acquire(false)
        .idle_timeout(None)
        .max_lifetime(None)
        .after_connect(move |_, _| {
            counter.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(()) })
        })
}

impl Direct {
    /// Pool sur le fichier SQLite `path`. À créer dans le contexte du runtime Tokio.
    pub fn sqlite(path: &Path, size: u32) -> Self {
        let connect = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT)
            .row_buffer_size(DEFAULT_ROW_BUFFER)
            .disable_statement_logging();
        let opened = Arc::new(AtomicUsize::new(0));
        Self {
            pool: Engine::Sqlite(options(size, &opened).connect_lazy_with(connect)),
            opened,
            held: Held::default(),
        }
    }

    /// Pool sur le schéma `schema` de la base du DSN `url`. À créer dans le contexte du
    /// runtime Tokio. Un DSN illisible est refusé sans être recopié.
    pub fn postgres(url: &str, schema: &str, size: u32) -> Result<Self, DbError> {
        let connect = PgConnectOptions::from_str(url)
            .map_err(|_| DbError::new(Operation::Acquire, DbErrorKind::Driver))?
            .application_name(APPLICATION_NAME)
            .options([("search_path", schema)])
            .disable_statement_logging();
        let opened = Arc::new(AtomicUsize::new(0));
        Ok(Self {
            pool: Engine::Postgres(options(size, &opened).connect_lazy_with(connect)),
            opened,
            held: Held::default(),
        })
    }

    /// Ferme le pool et ses connexions, avant la vérification et la suppression de la base.
    pub async fn close(&self) {
        match &self.pool {
            Engine::Sqlite(pool) => pool.close().await,
            Engine::Postgres(pool) => pool.close().await,
        }
    }

    fn counts(&self) -> (usize, usize) {
        match &self.pool {
            Engine::Sqlite(pool) => (pool.size() as usize, pool.num_idle()),
            Engine::Postgres(pool) => (pool.size() as usize, pool.num_idle()),
        }
    }
}

/// Erreur SQLx dans les catégories de doctrust, comme ses pilotes la classent : le code du
/// moteur passe par la table `classify` du pilote SQLite (code étendu) ou PostgreSQL
/// (SQLSTATE), et les autres erreurs de SQLx suivent leur `from_sqlx`. Le message de SQLx
/// n'est pas gardé : seul le code du moteur l'est.
pub fn db_error(operation: Operation, error: &sqlx::Error) -> DbError {
    let kind = match error {
        sqlx::Error::Database(database) => {
            let code = database.code();
            let (kind, code) = if database.try_downcast_ref::<SqliteError>().is_some() {
                let code = code.and_then(|code| code.parse::<i64>().ok());
                (
                    code.map_or(DbErrorKind::Driver, sqlite::classify),
                    code.map(|code| code.to_string()),
                )
            } else {
                (
                    code.as_deref()
                        .map_or(DbErrorKind::Driver, postgres::classify),
                    code.map(|code| code.into_owned()),
                )
            };
            let error = DbError::new(operation, kind);
            return match code {
                Some(code) => error.with_code(code),
                None => error,
            };
        }
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::Protocol(_)
        | sqlx::Error::WorkerCrashed => DbErrorKind::ConnectionLost,
        sqlx::Error::PoolTimedOut => DbErrorKind::Timeout,
        _ => DbErrorKind::Driver,
    };
    DbError::new(operation, kind)
}

/// Paramètre que les charges ne lient jamais (raison sans valeur).
fn unbindable(value: &Value) -> DbError {
    let _ = value.value_type();
    DbError::new(Operation::Execute, DbErrorKind::Driver)
}

/// Requête SQLx de `sql`, paramètres liés dans l'ordre.
macro_rules! bound {
    ($db:ty, $sql:expr, $params:expr) => {{
        let mut query = sqlx::query::<$db>(AssertSqlSafe($sql.to_owned()));
        for value in $params {
            query = match value {
                Value::Integer(number) => query.bind(number),
                Value::Text(text) => query.bind(text),
                other => return Err(unbindable(&other)),
            };
        }
        query
    }};
}

impl Access for Direct {
    type Lease<'a> = DirectLease<'a>;

    async fn acquire(&self) -> Result<DirectLease<'_>, DbError> {
        let connection = match &self.pool {
            Engine::Sqlite(pool) => pool.acquire().await.map(Pooled::Sqlite),
            Engine::Postgres(pool) => pool.acquire().await.map(Pooled::Postgres),
        }
        .map_err(|error| db_error(Operation::Acquire, &error))?;
        Ok(DirectLease {
            connection,
            _hold: self.held.take(),
        })
    }

    async fn state(&self) -> PoolState {
        // SQLx rend une connexion par une tâche à part, qui la teste : on attend ces retours,
        // au plus le délai d'emprunt.
        let deadline = tokio::time::Instant::now() + ACQUIRE_TIMEOUT;
        let (mut open, mut idle) = self.counts();
        while idle < open && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(1)).await;
            (open, idle) = self.counts();
        }
        PoolState {
            open,
            idle,
            opened: self.opened.load(Ordering::Relaxed),
        }
    }

    fn leased(&self) -> usize {
        // Le bail finit quand la charge lâche la connexion, même si SQLx la rend plus tard,
        // par une tâche à part.
        self.held.now()
    }
}

/// Connexion empruntée au pool SQLx, comptée parmi les baux tant qu'elle est tenue.
pub struct DirectLease<'p> {
    connection: Pooled,
    _hold: Hold<'p>,
}

enum Pooled {
    Sqlite(PoolConnection<Sqlite>),
    Postgres(PoolConnection<Postgres>),
}

impl Session for DirectLease<'_> {
    type Transaction<'a>
        = DirectTx<'a>
    where
        Self: 'a;
    type Rows<'a>
        = DirectRows<'a>
    where
        Self: 'a;

    async fn begin(&mut self) -> Result<DirectTx<'_>, DbError> {
        match &mut self.connection {
            Pooled::Sqlite(connection) => connection
                .begin()
                .await
                .map(DirectTx::Sqlite)
                .map_err(|error| db_error(Operation::Begin, &error)),
            Pooled::Postgres(connection) => connection
                .begin()
                .await
                .map(DirectTx::Postgres)
                .map_err(|error| db_error(Operation::Begin, &error)),
        }
    }

    async fn query(&mut self, sql: &str, params: Vec<Value>) -> Result<DirectRows<'_>, DbError> {
        Ok(match &mut self.connection {
            Pooled::Sqlite(connection) => {
                DirectRows::Sqlite(bound!(Sqlite, sql, params).fetch(&mut **connection))
            }
            Pooled::Postgres(connection) => {
                DirectRows::Postgres(bound!(Postgres, sql, params).fetch(&mut **connection))
            }
        })
    }

    fn needs_reset(&self) -> Option<bool> {
        None
    }
}

/// Transaction SQLx.
pub enum DirectTx<'c> {
    Sqlite(sqlx::Transaction<'c, Sqlite>),
    Postgres(sqlx::Transaction<'c, Postgres>),
}

impl Transaction for DirectTx<'_> {
    async fn exec(&mut self, sql: &str, params: Vec<Value>) -> Result<u64, DbError> {
        let done = match self {
            DirectTx::Sqlite(transaction) => bound!(Sqlite, sql, params)
                .execute(&mut **transaction)
                .await
                .map(|done| done.rows_affected()),
            DirectTx::Postgres(transaction) => bound!(Postgres, sql, params)
                .execute(&mut **transaction)
                .await
                .map(|done| done.rows_affected()),
        };
        done.map_err(|error| db_error(Operation::Execute, &error))
    }

    async fn commit(self) -> Result<(), DbError> {
        let done = match self {
            DirectTx::Sqlite(transaction) => transaction.commit().await,
            DirectTx::Postgres(transaction) => transaction.commit().await,
        };
        // SQLx ne dit pas si un `COMMIT` en échec a validé : issue inconnue.
        done.map_err(|error| {
            db_error(Operation::Commit, &error).with_commit_outcome(CommitOutcome::Unknown)
        })
    }

    async fn rollback_after(self, error: DbError) -> DbError {
        let done = match self {
            DirectTx::Sqlite(transaction) => transaction.rollback().await,
            DirectTx::Postgres(transaction) => transaction.rollback().await,
        };
        match done {
            Ok(()) => error,
            Err(cleanup) => error.with_cleanup(db_error(Operation::Rollback, &cleanup)),
        }
    }
}

/// Flux d'un résultat SQLx.
pub enum DirectRows<'c> {
    Sqlite(BoxStream<'c, Result<SqliteRow, sqlx::Error>>),
    Postgres(BoxStream<'c, Result<PgRow, sqlx::Error>>),
}

/// Valeurs d'une ligne par leur type : entier ou texte, emprunté à la ligne.
macro_rules! row_cells {
    ($db:ty, $row:expr) => {{
        let row = $row;
        let mut cells = Vec::with_capacity(row.len());
        for index in 0..row.len() {
            let raw = row
                .try_get_raw(index)
                .map_err(|error| Stop::Db(db_error(Operation::Fetch, &error)))?;
            let kind = raw.type_info();
            let cell = if !raw.is_null() && <i64 as Type<$db>>::compatible(&kind) {
                row.try_get_unchecked::<i64, _>(index).map(Cell::Int)
            } else if !raw.is_null() && <&str as Type<$db>>::compatible(&kind) {
                row.try_get_unchecked::<&str, _>(index).map(Cell::Text)
            } else {
                return Err(Stop::Shape(format!(
                    "valeur inattendue de type {kind} en colonne {index}"
                )));
            };
            cells.push(cell.map_err(|error| Stop::Db(db_error(Operation::Fetch, &error)))?);
        }
        cells
    }};
}

impl DirectRows<'_> {
    async fn sqlite(&mut self) -> Option<Result<SqliteRow, sqlx::Error>> {
        match self {
            DirectRows::Sqlite(stream) => {
                poll_fn(|context| stream.as_mut().poll_next(context)).await
            }
            DirectRows::Postgres(_) => unreachable!("flux PostgreSQL"),
        }
    }

    async fn postgres(&mut self) -> Option<Result<PgRow, sqlx::Error>> {
        match self {
            DirectRows::Postgres(stream) => {
                poll_fn(|context| stream.as_mut().poll_next(context)).await
            }
            DirectRows::Sqlite(_) => unreachable!("flux SQLite"),
        }
    }
}

impl Rows for DirectRows<'_> {
    async fn next<O>(&mut self, row: impl FnOnce(&[Cell<'_>]) -> O) -> Result<Option<O>, Stop> {
        let read = |error: sqlx::Error| Stop::Db(db_error(Operation::Fetch, &error));
        match self {
            DirectRows::Sqlite(_) => match self.sqlite().await {
                None => Ok(None),
                Some(next) => {
                    let values = next.map_err(read)?;
                    Ok(Some(row(&row_cells!(Sqlite, &values))))
                }
            },
            DirectRows::Postgres(_) => match self.postgres().await {
                None => Ok(None),
                Some(next) => {
                    let values = next.map_err(read)?;
                    Ok(Some(row(&row_cells!(Postgres, &values))))
                }
            },
        }
    }

    async fn all(
        mut self,
        bound: usize,
        mut row: impl FnMut(&[Cell<'_>]) -> Result<(), String>,
    ) -> Result<u64, Stop> {
        let exceeded = || Stop::Db(DbError::new(Operation::Fetch, DbErrorKind::BoundExceeded));
        let read = |error: sqlx::Error| Stop::Db(db_error(Operation::Fetch, &error));
        let mut count = 0;
        match self {
            DirectRows::Sqlite(_) => {
                let mut rows = Vec::new();
                while let Some(next) = self.sqlite().await {
                    if rows.len() == bound {
                        return Err(exceeded());
                    }
                    rows.push(next.map_err(read)?);
                }
                for values in &rows {
                    row(&row_cells!(Sqlite, values))?;
                    count += 1;
                }
            }
            DirectRows::Postgres(_) => {
                let mut rows = Vec::new();
                while let Some(next) = self.postgres().await {
                    if rows.len() == bound {
                        return Err(exceeded());
                    }
                    rows.push(next.map_err(read)?);
                }
                for values in &rows {
                    row(&row_cells!(Postgres, values))?;
                    count += 1;
                }
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_errors_keep_only_their_category_and_code() {
        let timeout = db_error(Operation::Acquire, &sqlx::Error::PoolTimedOut);
        assert_eq!(timeout.kind(), DbErrorKind::Timeout);
        let lost = db_error(
            Operation::Commit,
            &sqlx::Error::Io(std::io::Error::other("coupure")),
        );
        assert_eq!(lost.kind(), DbErrorKind::ConnectionLost);
        assert_eq!(lost.operation(), Operation::Commit);
        assert!(!format!("{lost}").contains("coupure"), "{lost}");
        let crashed = db_error(Operation::Fetch, &sqlx::Error::WorkerCrashed);
        assert_eq!(crashed.kind(), DbErrorKind::ConnectionLost);
        let other = db_error(Operation::Query, &sqlx::Error::RowNotFound);
        assert_eq!(other.kind(), DbErrorKind::Driver);
    }
}
