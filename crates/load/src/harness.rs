//! Cadre commun des charges : DSN, environnement Tokio, base fraîche, trace de
//! `lifecycle start` à `lifecycle end`, suppression de la base dans tous les cas.
//!
//! Chaque scénario implémente [`Load`] : initialisation hors section mesurée, section
//! mesurée, vérification. Le cadre ne connaît ni ses tables ni ses événements de run.

use crate::access::{Access as _, Driver};
use crate::direct::Direct;
use crate::events::{Emitter, Observer, Phase};
use crate::fresh::{Engine, Fresh, PostgresSchema, SqliteFile, POSTGRES_URL};
use crate::memory;
use crate::observe;
use crate::Failure;
use doctrust_dbal::{DbError, Platform};
use serde_json::json;
use std::io::Write;
use std::time::Duration;
use tokio::runtime::Runtime;

/// Délai d'emprunt d'une session.
pub const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Attente d'un écrivain concurrent par les sessions SQLite de la charge, sous les deux
/// pilotes. Un `COMMIT` tient le verrou d'écriture pendant son `fsync` (WAL, `synchronous`
/// FULL) ; sur un disque chargé, ce `fsync` peut se bloquer plusieurs secondes, et les
/// autres écrivains épuiseraient le délai par défaut du pilote (5 s). Le gel se voit alors
/// dans les mesures (durée et retard des lots) sans arrêter la charge. 60 s : le délai par
/// défaut de PDO SQLite.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(60);

/// Charge exécutée sur une base fraîche.
pub trait Load {
    /// Identifiant de la charge dans les événements (`case`).
    fn case(&self) -> &'static str;

    /// Initialise la base, exécute la section mesurée par `driver` et vérifie le
    /// résultat ; les événements de setup et de run vont sur `emitter`. Initialisation et
    /// vérification passent par doctrust quel que soit le pilote.
    fn load<F: Fresh, W: Write>(
        &self,
        rt: &Runtime,
        platform: Platform,
        fresh: &F,
        driver: Driver,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure>;
}

/// Exécute `load` sur `engine` ; les événements vont sur `out`, sous l'observation
/// `observer` s'il y en a une.
///
/// Un DSN absent est refusé avant le premier événement : stdout reste vide. Ensuite la
/// trace va de `lifecycle start` à `lifecycle end`, même arrêtée, et la base est
/// supprimée dans tous les cas. Sous observation, l'événement `engine` suit
/// `lifecycle start` : il nomme le processus mesuré, celui-ci, et dit si le moteur y est
/// embarqué (SQLite) ou non (le serveur PostgreSQL n'est pas compté).
pub fn run<L: Load, W: Write>(
    engine: Engine,
    driver: Driver,
    load: &L,
    out: W,
    observer: Option<Observer>,
) -> Result<(), Failure> {
    let url = match engine {
        Engine::Sqlite => None,
        Engine::Postgres => match std::env::var(POSTGRES_URL) {
            Ok(url) if !url.trim().is_empty() => Some(url),
            _ => {
                return Err(Failure::Environment(format!(
                    "{POSTGRES_URL} absente ou vide : DSN PostgreSQL requis"
                )))
            }
        },
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::Environment(format!("environnement Tokio : {e}")))?;
    let platform = engine.platform();
    let mut emitter = Emitter::new(load.case(), out).observed_by(observer);
    emitter.emit(Phase::Setup, "lifecycle", json!({"status": "start"}))?;
    if observer.is_some() {
        emitter.emit(
            Phase::Setup,
            "engine",
            json!({
                "pid": std::process::id(),
                "engine": engine.name(),
                "embedded": engine == Engine::Sqlite,
                "source": memory::SOURCE,
            }),
        )?;
    }
    let outcome = match url {
        None => match SqliteFile::create() {
            Ok(fresh) => execute(&rt, platform, driver, load, fresh, &mut emitter),
            Err(e) => Err(Failure::Environment(format!("base SQLite : {e}"))),
        },
        Some(url) => match PostgresSchema::create(&rt, url) {
            Ok(fresh) => execute(&rt, platform, driver, load, fresh, &mut emitter),
            Err(error) => setup_failure(&mut emitter, platform, &error, "schéma PostgreSQL"),
        },
    };
    emitter.emit(Phase::Cleanup, "lifecycle", json!({"status": "end"}))?;
    outcome
}

/// Charge puis supprime la base ; le premier échec l'emporte, la suppression a lieu
/// dans tous les cas.
fn execute<L: Load, F: Fresh, W: Write>(
    rt: &Runtime,
    platform: Platform,
    driver: Driver,
    load: &L,
    mut fresh: F,
    emitter: &mut Emitter<W>,
) -> Result<(), Failure> {
    let outcome = load.load(rt, platform, &fresh, driver, emitter);
    let removed = fresh
        .remove(rt)
        .map_err(|reason| Failure::Stopped(format!("nettoyage : {reason}")));
    if let (Err(_), Err(cleanup)) = (&outcome, &removed) {
        eprintln!("doctrust-load: {cleanup}");
    }
    outcome.and(removed)
}

/// Erreur observée pendant l'initialisation : émise en phase `setup`, code 3.
pub fn setup_failure<W: Write>(
    emitter: &mut Emitter<W>,
    platform: Platform,
    error: &DbError,
    what: &str,
) -> Result<(), Failure> {
    emitter.emit(Phase::Setup, "error", observe::error_data(platform, error))?;
    Err(Failure::Environment(format!(
        "{what} impossible à préparer : {error}"
    )))
}

/// Exécute `measure` sur le pool SQLx du témoin, de `size` connexions, puis le ferme avant
/// la vérification. Un pool impossible à préparer est une erreur de setup.
///
/// Le pool de doctrust sort de l'initialisation avec une session ouverte et inactive. Le
/// témoin ouvre donc la sienne, et attend son retour, avant la mesure : aucune des deux
/// mesures ne compte l'ouverture de la première connexion.
pub fn with_direct<F: Fresh, W: Write>(
    rt: &Runtime,
    fresh: &F,
    size: u32,
    platform: Platform,
    emitter: &mut Emitter<W>,
    measure: impl FnOnce(&Direct, &mut Emitter<W>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let direct = match fresh.direct(rt, size) {
        Ok(direct) => direct,
        Err(error) => return setup_failure(emitter, platform, &error, "pool SQLx du témoin"),
    };
    let warmed = rt.block_on(async {
        drop(direct.acquire().await?);
        direct.state().await;
        Ok::<(), DbError>(())
    });
    if let Err(error) = warmed {
        rt.block_on(direct.close());
        return setup_failure(emitter, platform, &error, "pool SQLx du témoin");
    }
    let outcome = measure(&direct, emitter);
    rt.block_on(direct.close());
    outcome
}

/// Durée en microsecondes, saturée.
pub fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entries::Plan;
    use crate::reads::{Mode, Reads, Shape};
    use crate::worker::{Profile, Worker};
    use crate::writes::Writes;
    use doctrust_dbal::{DbErrorKind, Operation};
    use std::cell::Cell;
    use std::rc::Rc;

    /// Base fraîche dont le pilote est refusé (`file` absent), dont le témoin SQLx est
    /// refusé (`witness_fails`) ou dont la suppression échoue ; compte ses suppressions.
    struct Faulty {
        file: Option<SqliteFile>,
        witness_fails: bool,
        remove_fails: bool,
        removals: Rc<Cell<u32>>,
    }

    impl Fresh for Faulty {
        type Driver = <SqliteFile as Fresh>::Driver;
        type Timer = <SqliteFile as Fresh>::Timer;

        fn driver(&self) -> Result<Self::Driver, DbError> {
            match &self.file {
                Some(file) => file.driver(),
                None => Err(DbError::new(Operation::Acquire, DbErrorKind::Driver)),
            }
        }

        fn timer(&self) -> Self::Timer {
            doctrust_driver_sqlite::TokioTimer
        }

        fn opened(driver: &Self::Driver) -> usize {
            <SqliteFile as Fresh>::opened(driver)
        }

        fn direct(&self, rt: &Runtime, size: u32) -> Result<Direct, DbError> {
            match &self.file {
                Some(file) if !self.witness_fails => file.direct(rt, size),
                _ => Err(DbError::new(Operation::Acquire, DbErrorKind::Driver)),
            }
        }

        fn remove(&mut self, rt: &Runtime) -> Result<(), String> {
            self.removals.set(self.removals.get() + 1);
            if let Some(file) = self.file.as_mut() {
                file.remove(rt)?;
            }
            if self.remove_fails {
                Err("suppression refusée".to_owned())
            } else {
                Ok(())
            }
        }
    }

    fn runtime() -> Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Tokio")
    }

    fn events(out: Vec<u8>) -> Vec<serde_json::Value> {
        String::from_utf8(out)
            .expect("UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect()
    }

    #[test]
    fn the_base_is_removed_when_its_driver_is_refused() {
        let rt = runtime();
        let load = Writes::records(Plan::new(4, 2, None).expect("plan"));
        for remove_fails in [false, true] {
            let removals = Rc::new(Cell::new(0));
            let fresh = Faulty {
                file: None,
                witness_fails: false,
                remove_fails,
                removals: Rc::clone(&removals),
            };
            let mut emitter = Emitter::new(load.case(), Vec::new());
            let outcome = execute(
                &rt,
                Platform::Sqlite,
                Driver::Doctrust,
                &load,
                fresh,
                &mut emitter,
            );
            // Le refus du pilote l'emporte sur l'échec de la suppression.
            assert!(
                matches!(&outcome, Err(Failure::Environment(reason)) if reason.starts_with("base fraîche")),
                "suppression en échec : {remove_fails} ; {outcome:?}"
            );
            assert_eq!(removals.get(), 1);
            let events = events(emitter.into_inner());
            assert_eq!(events.len(), 1, "{events:?}");
            assert_eq!(
                (&events[0]["phase"], &events[0]["event"]),
                (&json!("setup"), &json!("error"))
            );
        }
    }

    #[test]
    fn a_failed_removal_stops_a_conforming_load() {
        let rt = runtime();
        let load = Writes::records(Plan::new(4, 2, None).expect("plan"));
        let removals = Rc::new(Cell::new(0));
        let fresh = Faulty {
            file: Some(SqliteFile::create().expect("fichier")),
            witness_fails: false,
            remove_fails: true,
            removals: Rc::clone(&removals),
        };
        let mut emitter = Emitter::new(load.case(), Vec::new());
        let outcome = execute(
            &rt,
            Platform::Sqlite,
            Driver::Doctrust,
            &load,
            fresh,
            &mut emitter,
        );
        assert!(
            matches!(&outcome, Err(Failure::Stopped(reason)) if reason.starts_with("nettoyage")),
            "{outcome:?}"
        );
        assert_eq!(removals.get(), 1);
        let events = events(emitter.into_inner());
        assert_eq!(events.last().expect("événements")["event"], "db_state");
    }

    /// Lance `load` sur une vraie base SQLite dont le témoin SQLx est refusé.
    fn without_witness<L: Load>(rt: &Runtime, load: &L, driver: Driver) -> Result<(), Failure> {
        let fresh = Faulty {
            file: Some(SqliteFile::create().expect("fichier")),
            witness_fails: true,
            remove_fails: false,
            removals: Rc::new(Cell::new(0)),
        };
        let mut emitter = Emitter::new(load.case(), Vec::new());
        execute(rt, Platform::Sqlite, driver, load, fresh, &mut emitter)
    }

    #[test]
    fn the_sqlx_driver_measures_on_the_witness_pool() {
        // Les traces des deux pilotes sont identiques par construction : seul le refus du
        // pool SQLx montre que --driver sqlx mesure bien sur lui, dans chaque scénario.
        let rt = runtime();
        let writes = Writes::records(Plan::new(4, 2, None).expect("plan"));
        let reads = Reads(Shape::new(3, 2, 2, Mode::Stream).expect("forme"));
        let worker = Worker::new(3, 2, 1_000, 4, 64, Profile::Faults).expect("worker");
        for driver in [Driver::Sqlx, Driver::Doctrust] {
            let outcomes = [
                without_witness(&rt, &writes, driver),
                without_witness(&rt, &reads, driver),
                without_witness(&rt, &worker, driver),
            ];
            for outcome in outcomes {
                match driver {
                    Driver::Sqlx => assert!(
                        matches!(&outcome, Err(Failure::Environment(reason)) if reason.starts_with("pool SQLx du témoin")),
                        "{outcome:?}"
                    ),
                    Driver::Doctrust => assert!(outcome.is_ok(), "{outcome:?}"),
                }
            }
        }
    }

    #[test]
    fn the_witness_pool_starts_like_doctrust_with_one_idle_connection() {
        // Comme le pool de doctrust après l'initialisation : la mesure ne compte l'ouverture
        // d'aucune première connexion.
        let rt = runtime();
        let mut file = SqliteFile::create().expect("fichier");
        let mut emitter = Emitter::new("load.writes", Vec::new());
        let mut before = None;
        let outcome = with_direct(
            &rt,
            &file,
            4,
            Platform::Sqlite,
            &mut emitter,
            |direct, _| {
                before = Some(rt.block_on(crate::access::Access::state(direct)));
                Ok(())
            },
        );
        file.remove(&rt).expect("suppression");
        assert!(outcome.is_ok(), "{outcome:?}");
        let state = before.expect("mesure lancée");
        assert_eq!((state.open, state.idle, state.opened), (1, 1, 1));
    }
}
