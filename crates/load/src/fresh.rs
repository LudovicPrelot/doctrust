//! Base fraîche d'une charge : création et suppression.
//!
//! - SQLite : un fichier neuf du dossier temporaire, supprimé avec ses journaux. Son
//!   chemin part sur stderr.
//! - PostgreSQL : un schéma neuf de la base désignée par `ORM_TEST_POSTGRES_URL`,
//!   supprimé par `DROP SCHEMA … CASCADE`. Son nom part sur stderr, jamais le DSN : les
//!   erreurs du DBAL sont expurgées.
//!
//! La suppression explicite rend son échec ; la garde `Drop` ne sert qu'en cas de
//! panique. Un programme tué (`SIGKILL`) laisse sa base, ce qu'aucune garde ne couvre :
//! le chemin ou le nom écrit sur stderr permet de la retrouver (`run.py load` le reporte).
//! Adapté de `crates/conformance/src/database.rs`, dupliqué parce que ce crate n'a pas
//! de bibliothèque.

use crate::direct::Direct;
use crate::harness::BUSY_TIMEOUT;
use doctrust_dbal::pool::{Connector, Timer};
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, Platform};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver as PgDriver;
use doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver as SqliteDriver;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::runtime::Runtime;

/// Variable d'environnement du DSN PostgreSQL ; sa valeur n'est jamais recopiée.
pub const POSTGRES_URL: &str = "ORM_TEST_POSTGRES_URL";

/// Moteur de la charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Sqlite,
    Postgres,
}

impl Engine {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sqlite" => Some(Engine::Sqlite),
            "postgres" => Some(Engine::Postgres),
            _ => None,
        }
    }

    /// Nom du moteur, celui de `--engine`.
    pub fn name(self) -> &'static str {
        match self {
            Engine::Sqlite => "sqlite",
            Engine::Postgres => "postgres",
        }
    }

    pub fn platform(self) -> Platform {
        match self {
            Engine::Sqlite => Platform::Sqlite,
            Engine::Postgres => Platform::Postgres,
        }
    }
}

/// Base fraîche : pilote qui y mène, minuteur du pool et suppression.
pub trait Fresh {
    type Driver: Connector;
    type Timer: Timer;

    /// Pilote d'une connexion neuve à la base.
    fn driver(&self) -> Result<Self::Driver, DbError>;

    fn timer(&self) -> Self::Timer;

    /// Sessions que `driver` a ouvertes depuis sa création : plus que le pool n'en garde
    /// si une session a été écartée et remplacée.
    fn opened(driver: &Self::Driver) -> usize;

    /// Pool SQLx du témoin sur la même base, mêmes réglages que le pilote, `size`
    /// connexions au plus.
    fn direct(&self, rt: &Runtime, size: u32) -> Result<Direct, DbError>;

    /// Supprime la base ; rend la raison d'un échec.
    fn remove(&mut self, rt: &Runtime) -> Result<(), String>;
}

/// Délai d'attente des verrous des sessions d'administration.
const LOCK_TIMEOUT: &str = "SET lock_timeout = '5s'";

/// Instant présent en nanosecondes, strictement croissant d'un appel à l'autre : rend
/// uniques les noms de base d'un même pid, même pour deux fils qui lisent la même heure.
/// Un nom garde ses deux nombres, pid et instant : `run.py load` relit celui du schéma.
fn nanos() -> u128 {
    static LAST: Mutex<u128> = Mutex::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    *last = now.max(*last + 1);
    *last
}

/// Fichier SQLite neuf du dossier temporaire.
pub struct SqliteFile {
    path: PathBuf,
    removed: bool,
}

/// Suffixes des fichiers d'une base SQLite : la base, ses journaux WAL et rollback.
const SQLITE_FILES: [&str; 4] = ["", "-wal", "-shm", "-journal"];

impl SqliteFile {
    /// Crée le fichier, vide : il ne peut pas désigner une base existante.
    pub fn create() -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "doctrust-load-{}-{}.sqlite",
            std::process::id(),
            nanos()
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        eprintln!("doctrust-load: base SQLite {}", path.display());
        Ok(Self {
            path,
            removed: false,
        })
    }

    /// Supprime la base et ses journaux. Sous Windows, un fichier encore ouvert par
    /// le fil d'une connexion qui se ferme résiste un instant : on réessaie.
    fn remove_files(path: &Path) -> Result<(), String> {
        for suffix in SQLITE_FILES {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            let file = PathBuf::from(file);
            let mut attempt = 0;
            loop {
                match std::fs::remove_file(&file) {
                    Ok(()) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                    Err(e) if attempt == 40 => {
                        return Err(format!("suppression de {} : {e}", file.display()))
                    }
                    Err(_) => {
                        attempt += 1;
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Fresh for SqliteFile {
    type Driver = SqliteDriver;
    type Timer = doctrust_driver_sqlite::TokioTimer;

    fn driver(&self) -> Result<SqliteDriver, DbError> {
        // L'attente d'un écrivain concurrent de la charge, pas le défaut du pilote.
        Ok(SqliteDriver::file(&self.path).with_busy_timeout(BUSY_TIMEOUT))
    }

    fn timer(&self) -> Self::Timer {
        doctrust_driver_sqlite::TokioTimer
    }

    fn opened(driver: &SqliteDriver) -> usize {
        driver.opened()
    }

    fn direct(&self, rt: &Runtime, size: u32) -> Result<Direct, DbError> {
        let _runtime = rt.enter();
        Ok(Direct::sqlite(&self.path, size))
    }

    fn remove(&mut self, _rt: &Runtime) -> Result<(), String> {
        self.removed = true;
        Self::remove_files(&self.path)
    }
}

impl Drop for SqliteFile {
    fn drop(&mut self) {
        if !self.removed {
            if let Err(reason) = Self::remove_files(&self.path) {
                eprintln!("doctrust-load: nettoyage en échec : {reason}");
            }
        }
    }
}

/// Schéma PostgreSQL neuf, sur la base du DSN.
pub struct PostgresSchema {
    url: String,
    name: String,
    removed: bool,
}

impl PostgresSchema {
    /// Crée le schéma par une session d'administration. Son nom part sur stderr : un
    /// schéma laissé par un programme tué se retrouve.
    pub fn create(rt: &Runtime, url: String) -> Result<Self, DbError> {
        let name = format!("x13_{}_{}", std::process::id(), nanos());
        eprintln!("doctrust-load: schéma PostgreSQL {name}");
        let quoted = quote(&name);
        admin(rt, &url, &[format!("CREATE SCHEMA {quoted}")])?;
        Ok(Self {
            url,
            name,
            removed: false,
        })
    }

    fn drop_schema(&self, rt: &Runtime) -> Result<(), String> {
        let quoted = quote(&self.name);
        admin(
            rt,
            &self.url,
            &[format!("DROP SCHEMA IF EXISTS {quoted} CASCADE")],
        )
        .map_err(|error| format!("suppression du schéma {} : {error}", self.name))
    }
}

/// Identifiant cité par PostgreSQL.
fn quote(identifier: &str) -> String {
    Platform::Postgres
        .platform()
        .quoteSingleIdentifier(identifier)
}

/// Exécute `statements` dans l'ordre sur une session hors pool ; s'arrête à la
/// première erreur, rendue sans DSN (erreurs expurgées du DBAL).
fn admin(rt: &Runtime, url: &str, statements: &[String]) -> Result<(), DbError> {
    rt.block_on(async {
        let mut session = PgDriver::from_url(url)?.connect().await?;
        session
            .exec(Query::new(Platform::Postgres, LOCK_TIMEOUT))
            .await?;
        for sql in statements {
            session
                .exec(Query::new(Platform::Postgres, sql.as_str()))
                .await?;
        }
        Ok(())
    })
}

impl Fresh for PostgresSchema {
    type Driver = PgDriver;
    type Timer = doctrust_driver_postgres::TokioTimer;

    fn driver(&self) -> Result<PgDriver, DbError> {
        Ok(PgDriver::from_url(&self.url)?.with_search_path(&self.name))
    }

    fn timer(&self) -> Self::Timer {
        doctrust_driver_postgres::TokioTimer
    }

    fn opened(driver: &PgDriver) -> usize {
        driver.opened()
    }

    fn direct(&self, rt: &Runtime, size: u32) -> Result<Direct, DbError> {
        let _runtime = rt.enter();
        Direct::postgres(&self.url, &self.name, size)
    }

    fn remove(&mut self, rt: &Runtime) -> Result<(), String> {
        self.removed = true;
        self.drop_schema(rt)
    }
}

impl Drop for PostgresSchema {
    fn drop(&mut self) {
        if self.removed {
            return;
        }
        let outcome = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("environnement Tokio : {e}"))
            .and_then(|rt| self.drop_schema(&rt));
        if let Err(reason) = outcome {
            eprintln!("doctrust-load: nettoyage en échec : {reason}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Access, Cell, Dbal, Rows, Session};
    use crate::harness::ACQUIRE_TIMEOUT;
    use doctrust_dbal::pool::Pool;
    use doctrust_driver_sqlite::Driver::SQLite3::Driver::DEFAULT_BUSY_TIMEOUT;
    use std::num::NonZeroUsize;
    use std::sync::Barrier;

    #[test]
    fn engines_are_named_and_mapped_to_their_platform() {
        assert_eq!(Engine::parse("sqlite"), Some(Engine::Sqlite));
        assert_eq!(Engine::parse("postgres"), Some(Engine::Postgres));
        assert_eq!(Engine::parse("mysql"), None);
        assert_eq!(Engine::Sqlite.platform(), Platform::Sqlite);
        assert_eq!(Engine::Postgres.platform(), Platform::Postgres);
        for engine in [Engine::Sqlite, Engine::Postgres] {
            assert_eq!(Engine::parse(engine.name()), Some(engine));
        }
    }

    #[test]
    fn a_sqlite_file_is_new_and_removed_with_its_journals() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("Tokio");
        let mut fresh = SqliteFile::create().expect("fichier");
        let path = fresh.path.clone();
        let journal = PathBuf::from(format!("{}-journal", path.display()));
        std::fs::write(&journal, b"").expect("journal");
        assert!(path.exists());
        fresh.remove(&rt).expect("suppression");
        assert!(!path.exists() && !journal.exists());
    }

    #[test]
    fn threads_that_read_the_same_time_name_different_databases() {
        // Les tests de ce programme créent leurs bases en parallèle, sous le même pid, et
        // l'horloge d'une machine virtuelle peut n'avancer que par pas de 100 ns.
        const THREADS: usize = 8;
        const NAMES: usize = 10_000;
        let start = Barrier::new(THREADS);
        let mut instants: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..THREADS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        (0..NAMES).map(|_| nanos()).collect::<Vec<_>>()
                    })
                })
                .collect();
            threads
                .into_iter()
                .flat_map(|thread| thread.join().expect("fil"))
                .collect()
        });
        instants.sort_unstable();
        instants.dedup();
        assert_eq!(instants.len(), THREADS * NAMES);
    }

    /// Attente d'un écrivain concurrent d'une session de `access`, lue au moteur
    /// (`PRAGMA busy_timeout`, en millisecondes) : les valeurs de chaque ligne.
    async fn busy_timeout_ms<A: Access>(access: &A) -> Vec<Option<i64>> {
        let mut lease = access.acquire().await.expect("emprunt");
        let mut rows = lease
            .query("PRAGMA busy_timeout", Vec::new())
            .await
            .expect("PRAGMA busy_timeout");
        let mut values = Vec::new();
        while let Some(value) = rows
            .next(|cells| match cells {
                [Cell::Int(ms)] => Some(*ms),
                _ => None,
            })
            .await
            .expect("ligne")
        {
            values.push(value);
        }
        values
    }

    #[test]
    fn both_drivers_wait_for_a_concurrent_writer_as_long_as_the_load_allows() {
        // Un COMMIT dont le fsync se bloque tient le verrou d'écriture : les sessions de la
        // charge l'attendent plus longtemps que le défaut du pilote, sous doctrust comme
        // sous le témoin.
        let expected = i64::try_from(BUSY_TIMEOUT.as_millis()).expect("millisecondes");
        let default = i64::try_from(DEFAULT_BUSY_TIMEOUT.as_millis()).expect("millisecondes");
        assert!(
            expected > default,
            "{expected} ms, défaut du pilote {default} ms"
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Tokio");
        let mut fresh = SqliteFile::create().expect("fichier");
        let pool = Pool::new(
            fresh.driver().expect("pilote"),
            fresh.timer(),
            NonZeroUsize::MIN,
            ACQUIRE_TIMEOUT,
        );
        let doctrust = rt.block_on(busy_timeout_ms(&Dbal::new(
            &pool,
            Platform::Sqlite,
            SqliteFile::opened,
        )));
        drop(pool);
        let direct = fresh.direct(&rt, 1).expect("témoin");
        let sqlx = rt.block_on(busy_timeout_ms(&direct));
        rt.block_on(direct.close());
        fresh.remove(&rt).expect("suppression");
        assert_eq!(doctrust, [Some(expected)], "doctrust");
        assert_eq!(sqlx, [Some(expected)], "témoin SQLx");
    }
}
