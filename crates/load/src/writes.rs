//! Scénario `writes` (docs/reference-php-et-memoire.md § X1.3 point 1) : écritures par
//! lots déterministes et vérification de l'état final.
//!
//! - **Initialisation**, hors section mesurée : base fraîche et table
//!   `record (id BIGINT PRIMARY KEY, label TEXT NOT NULL)`.
//! - **Section mesurée** : un paquet par étape, chacun dans sa transaction (emprunt au
//!   pool, `begin`, une insertion par entrée, `commit`, retour au pool). Le paquet
//!   incomplet reçoit, après sa première moitié, la première entrée du paquet une
//!   seconde fois : la clé primaire la refuse, le paquet est annulé en entier
//!   (`rollback_after`) et la charge continue.
//! - **Vérification**, hors section mesurée : une connexion neuve relit la table en flux,
//!   dans l'ordre des identifiants, et compare son résumé à l'état attendu.
//!
//! Événements par étape : `result` (`affected`, `commit_outcome`), `error` pour un
//! paquet refusé, `measure` (`scope: batch`). À l'étape qui suit le dernier paquet :
//! `measure` (`scope: run`, somme des durées des paquets : l'émission des événements,
//! que ralentit un lecteur lent, n'y entre pas) puis `db_state`.

use crate::entries::{label, Plan, State};
use crate::events::{Emitter, Phase};
use crate::fresh::{Engine, Fresh, PostgresSchema, SqliteFile, POSTGRES_URL};
use crate::observe;
use crate::Failure;
use doctrust_dbal::pool::{Connector, Pool, Timer};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{CommitOutcome, DbError, DbErrorKind, Platform, Value};
use serde_json::json;
use std::io::Write;
use std::num::NonZeroUsize;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

/// Identifiant de la charge dans les événements.
pub const CASE: &str = "load.writes";

const CREATE_TABLE: &str = "CREATE TABLE record (id BIGINT PRIMARY KEY, label TEXT NOT NULL)";
const READ_STATE: &str = "SELECT id, label FROM record ORDER BY id";

/// Délai d'emprunt d'une session.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Exécute la charge `plan` sur `engine` ; les événements vont sur `out`.
///
/// Un DSN absent est refusé avant le premier événement : stdout reste vide. Ensuite la
/// trace va de `lifecycle start` à `lifecycle end`, même arrêtée, et la base est
/// supprimée dans tous les cas.
pub fn run<W: Write>(engine: Engine, plan: &Plan, out: W) -> Result<(), Failure> {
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
    let mut emitter = Emitter::new(CASE, out);
    emitter.emit(Phase::Setup, "lifecycle", json!({"status": "start"}))?;
    let outcome = match url {
        None => match SqliteFile::create() {
            Ok(fresh) => execute(&rt, platform, plan, fresh, &mut emitter),
            Err(e) => Err(Failure::Environment(format!("base SQLite : {e}"))),
        },
        Some(url) => match PostgresSchema::create(&rt, url) {
            Ok(fresh) => execute(&rt, platform, plan, fresh, &mut emitter),
            Err(error) => setup_failure(&mut emitter, platform, &error, "schéma PostgreSQL"),
        },
    };
    emitter.emit(Phase::Cleanup, "lifecycle", json!({"status": "end"}))?;
    outcome
}

/// Charge puis supprime la base ; le premier échec l'emporte, la suppression a lieu
/// dans tous les cas.
fn execute<F: Fresh, W: Write>(
    rt: &Runtime,
    platform: Platform,
    plan: &Plan,
    mut fresh: F,
    emitter: &mut Emitter<W>,
) -> Result<(), Failure> {
    let outcome = load(rt, platform, plan, &fresh, emitter);
    let removed = fresh
        .remove(rt)
        .map_err(|reason| Failure::Stopped(format!("nettoyage : {reason}")));
    if let (Err(_), Err(cleanup)) = (&outcome, &removed) {
        eprintln!("doctrust-load: {cleanup}");
    }
    outcome.and(removed)
}

/// Erreur observée pendant l'initialisation : émise en phase `setup`.
fn setup_failure<W: Write>(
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

fn load<F: Fresh, W: Write>(
    rt: &Runtime,
    platform: Platform,
    plan: &Plan,
    fresh: &F,
    emitter: &mut Emitter<W>,
) -> Result<(), Failure> {
    let driver = match fresh.driver() {
        Ok(driver) => driver,
        Err(error) => return setup_failure(emitter, platform, &error, "base fraîche"),
    };
    let pool = Pool::new(driver, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT);
    if let Err(error) = rt.block_on(create_table(&pool, platform)) {
        return setup_failure(emitter, platform, &error, "table record");
    }

    let insert = insert_sql(platform);
    let mut total = Duration::ZERO;
    let mut stop = None;
    for index in 0..plan.batches() {
        let step = Phase::Run(index);
        let incomplete = plan.incomplete() == Some(index);
        let begun = Instant::now();
        let outcome = rt.block_on(write_batch(
            &pool,
            platform,
            &insert,
            plan.batch(index),
            incomplete,
        ));
        let elapsed = begun.elapsed();
        total += elapsed;
        match outcome {
            Ok(affected) => {
                emitter.emit(
                    step,
                    "result",
                    json!({"affected": affected, "commit_outcome": "committed"}),
                )?;
                if incomplete {
                    stop = Some(format!(
                        "paquet {index} validé : la faute injectée n'a pas été refusée"
                    ));
                }
            }
            Err(error) => {
                let outcome = unit_outcome(&error);
                emitter.emit(step, "error", observe::error_data(platform, &error))?;
                emitter.emit(step, "result", json!({"commit_outcome": outcome}))?;
                let expected = incomplete
                    && error.kind() == DbErrorKind::ConstraintViolation
                    && outcome == "rolled_back";
                if !expected {
                    stop = Some(format!("paquet {index} : {error}"));
                }
            }
        }
        emitter.emit(
            step,
            "measure",
            json!({"scope": "batch", "elapsed_us": micros(elapsed)}),
        )?;
        if stop.is_some() {
            break;
        }
    }
    if let Some(reason) = stop {
        return Err(Failure::Stopped(reason));
    }

    let after = Phase::Run(plan.batches());
    emitter.emit(
        after,
        "measure",
        json!({"scope": "run", "elapsed_us": micros(total)}),
    )?;
    // Connexion neuve, hors du pool de la charge : l'état lu est celui qui a été validé.
    let reader = match fresh.driver() {
        Ok(driver) => Pool::new(driver, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT),
        Err(error) => {
            emitter.emit(after, "error", observe::error_data(platform, &error))?;
            return Err(Failure::Stopped(format!("relecture : {error}")));
        }
    };
    let observed = match rt.block_on(read_state(&reader, platform)) {
        Ok(Ok(state)) => state,
        Ok(Err(reason)) => return Err(Failure::Stopped(format!("relecture : {reason}"))),
        Err(error) => {
            emitter.emit(after, "error", observe::error_data(platform, &error))?;
            return Err(Failure::Stopped(format!("relecture : {error}")));
        }
    };
    emitter.emit(
        after,
        "db_state",
        json!({"state": {"record": observed.to_json()}}),
    )?;
    let expected = plan.expected();
    if observed != expected {
        return Err(Failure::Stopped(format!(
            "état final faux : attendu {}, observé {}",
            expected.to_json(),
            observed.to_json()
        )));
    }
    Ok(())
}

/// Issue d'une unité en échec : annulée avec certitude, sauf issue de `COMMIT` inconnue
/// ou rollback non confirmé.
fn unit_outcome(error: &DbError) -> &'static str {
    match error.commit_outcome() {
        Some(CommitOutcome::Unknown) => "unknown",
        Some(CommitOutcome::RolledBack) => "rolled_back",
        None if error.cleanup().is_some() => "unknown",
        None => "rolled_back",
    }
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// `INSERT` d'une entrée, marqueurs de la plateforme.
fn insert_sql(platform: Platform) -> String {
    let (id, label) = match platform {
        Platform::Sqlite => ("?", "?"),
        Platform::Postgres => ("$1", "$2"),
    };
    format!("INSERT INTO record (id, label) VALUES ({id}, {label})")
}

/// Requête d'insertion de l'entrée `id`.
fn entry(platform: Platform, insert: &str, id: u64) -> Query {
    let key = i64::try_from(id).expect("identifiant borné par Plan::new");
    Query::new(platform, insert).with_params(vec![Value::from(key), Value::from(label(id))])
}

async fn create_table<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
) -> Result<(), DbError> {
    let mut lease = pool.acquire().await?;
    lease.exec(Query::new(platform, CREATE_TABLE)).await?;
    Ok(())
}

/// Écrit le paquet `ids` dans sa transaction et rend le nombre de lignes validées. Un
/// paquet `incomplete` reçoit, après sa première moitié, sa première entrée une seconde
/// fois. En échec, l'unité est annulée (`rollback_after`) et l'erreur rendue.
async fn write_batch<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
    insert: &str,
    ids: RangeInclusive<u64>,
    incomplete: bool,
) -> Result<u64, DbError> {
    let first = *ids.start();
    let fault_after = incomplete.then(|| first + (ids.end() - first) / 2);
    let mut lease = pool.acquire().await?;
    let mut transaction = lease.begin(platform).await?;
    let mut affected = 0;
    for id in ids {
        let mut statements = vec![id];
        if fault_after == Some(id) {
            statements.push(first);
        }
        for key in statements {
            match transaction.exec(entry(platform, insert, key)).await {
                Ok(rows) => affected += rows,
                Err(error) => return Err(transaction.rollback_after(error).await),
            }
        }
    }
    transaction.commit().await?;
    Ok(affected)
}

/// Relit la table dans l'ordre des identifiants. L'erreur du DBAL est rendue à part
/// d'une ligne de forme inattendue.
async fn read_state<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
) -> Result<Result<State, String>, DbError> {
    let mut lease = pool.acquire().await?;
    let mut result = lease.query(Query::new(platform, READ_STATE)).await?;
    let mut state = State::default();
    while let Some(row) = result.fetchNumeric().await? {
        match (row.get(0), row.get(1)) {
            (Ok(Value::Integer(id)), Ok(Value::Text(label))) if *id > 0 => {
                state.push(id.unsigned_abs(), label)
            }
            (id, label) => {
                return Ok(Err(format!(
                    "ligne inattendue : id {id:?}, libellé {label:?}"
                )))
            }
        }
    }
    Ok(Ok(state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doctrust_dbal::Operation;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn inserts_use_the_platform_markers() {
        assert_eq!(
            insert_sql(Platform::Sqlite),
            "INSERT INTO record (id, label) VALUES (?, ?)"
        );
        assert_eq!(
            insert_sql(Platform::Postgres),
            "INSERT INTO record (id, label) VALUES ($1, $2)"
        );
    }

    #[test]
    fn a_failed_unit_is_rolled_back_unless_its_outcome_is_unknown() {
        let refused = || DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation);
        assert_eq!(unit_outcome(&refused()), "rolled_back");
        let unconfirmed = refused().with_cleanup(DbError::new(
            Operation::Rollback,
            DbErrorKind::ConnectionLost,
        ));
        assert_eq!(unit_outcome(&unconfirmed), "unknown");
        let commit = DbError::new(Operation::Commit, DbErrorKind::ConnectionLost)
            .with_commit_outcome(CommitOutcome::Unknown);
        assert_eq!(unit_outcome(&commit), "unknown");
        let commit = DbError::new(Operation::Commit, DbErrorKind::ConstraintViolation)
            .with_commit_outcome(CommitOutcome::RolledBack);
        assert_eq!(unit_outcome(&commit), "rolled_back");
    }

    /// Base fraîche dont le pilote est refusé (`file` absent) ou dont la suppression
    /// échoue ; compte ses suppressions.
    struct Faulty {
        file: Option<SqliteFile>,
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
        let plan = Plan::new(4, 2, None).expect("plan");
        for remove_fails in [false, true] {
            let removals = Rc::new(Cell::new(0));
            let fresh = Faulty {
                file: None,
                remove_fails,
                removals: Rc::clone(&removals),
            };
            let mut emitter = Emitter::new(CASE, Vec::new());
            let outcome = execute(&rt, Platform::Sqlite, &plan, fresh, &mut emitter);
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
        let plan = Plan::new(4, 2, None).expect("plan");
        let removals = Rc::new(Cell::new(0));
        let fresh = Faulty {
            file: Some(SqliteFile::create().expect("fichier")),
            remove_fails: true,
            removals: Rc::clone(&removals),
        };
        let mut emitter = Emitter::new(CASE, Vec::new());
        let outcome = execute(&rt, Platform::Sqlite, &plan, fresh, &mut emitter);
        assert!(
            matches!(&outcome, Err(Failure::Stopped(reason)) if reason.starts_with("nettoyage")),
            "{outcome:?}"
        );
        assert_eq!(removals.get(), 1);
        let events = events(emitter.into_inner());
        assert_eq!(events.last().expect("événements")["event"], "db_state");
    }
}
