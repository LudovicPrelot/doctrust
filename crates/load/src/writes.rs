//! Scénarios `writes` (docs/reference-php-et-memoire.md § X1.3 point 1) et `growth`
//! (§ X1.3 point 3) : écritures par lots déterministes et vérification de l'état final.
//!
//! - **Initialisation**, hors section mesurée : base fraîche et table
//!   `record (id BIGINT PRIMARY KEY, label TEXT NOT NULL)`, ou `growth`, de même forme.
//! - **Section mesurée** : un paquet par étape, chacun dans sa transaction (emprunt au
//!   pool, `begin`, une insertion par entrée, `commit`, retour au pool). Le paquet
//!   incomplet reçoit, après sa première moitié, la première entrée du paquet une
//!   seconde fois : la clé primaire la refuse, le paquet est annulé en entier
//!   (`rollback_after`) et la charge continue.
//! - **Vérification**, hors section mesurée : une connexion neuve relit la table en flux,
//!   dans l'ordre des identifiants, et compare son résumé à l'état attendu.
//!
//! `writes` écrit le libellé `record-<id>`. `growth`, sans faute injectée, écrit une
//! charge utile de `--payload` octets ([`payload`]) : le stockage croît vite, ce que X1.4
//! exploite pour mesurer les caches de pages SQLite.
//!
//! Événements par étape : `result` (`affected`, `commit_outcome`), `error` pour un
//! paquet refusé, `measure` (`scope: batch`). À l'étape qui suit le dernier paquet :
//! `measure` (`scope: run`, somme des durées des paquets : l'émission des événements,
//! que ralentit un lecteur lent, n'y entre pas) puis `db_state`.

use crate::access::{Access, Dbal, Driver, Session, Transaction};
use crate::entries::{label, payload, Plan, State};
use crate::events::{Emitter, Phase};
use crate::fresh::Fresh;
use crate::harness::{micros, setup_failure, with_direct, Load, ACQUIRE_TIMEOUT};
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

/// Charge utile la plus grande admise par `growth` (1 Mio).
pub const PAYLOAD_MAX: usize = 1 << 20;

/// Charge d'écriture du plan : libellé `record-<id>` (`writes`) ou charge utile de
/// `payload` octets (`growth`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Writes {
    plan: Plan,
    payload: Option<usize>,
}

impl Writes {
    /// Scénario `writes`.
    pub fn records(plan: Plan) -> Self {
        Self {
            plan,
            payload: None,
        }
    }

    /// Scénario `growth` : sans faute injectée, charge utile de 1 à [`PAYLOAD_MAX`] octets.
    pub fn growth(plan: Plan, size: u64) -> Result<Self, String> {
        if plan.incomplete().is_some() {
            return Err("growth : aucune faute injectée".to_owned());
        }
        match usize::try_from(size) {
            Ok(size) if (1..=PAYLOAD_MAX).contains(&size) => Ok(Self {
                plan,
                payload: Some(size),
            }),
            _ => Err(format!(
                "--payload : entre 1 et {PAYLOAD_MAX} octets, lu {size}"
            )),
        }
    }

    fn table(&self) -> &'static str {
        if self.payload.is_some() {
            "growth"
        } else {
            "record"
        }
    }

    fn label(&self, id: u64) -> String {
        match self.payload {
            Some(size) => payload(id, size),
            None => label(id),
        }
    }
}

impl Load for Writes {
    fn case(&self) -> &'static str {
        if self.payload.is_some() {
            "load.growth"
        } else {
            "load.writes"
        }
    }

    fn load<F: Fresh, W: Write>(
        &self,
        rt: &Runtime,
        platform: Platform,
        fresh: &F,
        driver: Driver,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let plan = &self.plan;
        let table = self.table();
        let connector = match fresh.driver() {
            Ok(connector) => connector,
            Err(error) => return setup_failure(emitter, platform, &error, "base fraîche"),
        };
        let pool = Pool::new(connector, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT);
        if let Err(error) = rt.block_on(create_table(&pool, platform, table)) {
            return setup_failure(emitter, platform, &error, &format!("table {table}"));
        }

        let insert = insert_sql(platform, table);
        match driver {
            Driver::Doctrust => {
                let access = Dbal::new(&pool, platform, F::opened);
                self.batches(rt, &access, platform, &insert, emitter)?;
            }
            Driver::Sqlx => {
                drop(pool);
                with_direct(rt, fresh, 1, platform, emitter, |direct, emitter| {
                    self.batches(rt, direct, platform, &insert, emitter)
                })?;
            }
        }

        let after = Phase::Run(plan.batches());
        // Connexion neuve, hors du pool de la charge : l'état lu est celui qui a été validé.
        let reader = match fresh.driver() {
            Ok(connector) => {
                Pool::new(connector, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT)
            }
            Err(error) => {
                emitter.emit(after, "error", observe::error_data(platform, &error))?;
                return Err(Failure::Stopped(format!("relecture : {error}")));
            }
        };
        let observed = match rt.block_on(read_state(&reader, platform, table)) {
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
            json!({"state": {table: observed.to_json()}}),
        )?;
        let expected = plan.expected_by(|id| self.label(id));
        if observed != expected {
            return Err(Failure::Stopped(format!(
                "état final faux : attendu {}, observé {}",
                expected.to_json(),
                observed.to_json()
            )));
        }
        Ok(())
    }
}

impl Writes {
    /// Section mesurée : un paquet par étape, puis la durée de la charge.
    fn batches<A: Access, W: Write>(
        &self,
        rt: &Runtime,
        access: &A,
        platform: Platform,
        insert: &str,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let plan = &self.plan;
        let mut total = Duration::ZERO;
        let mut stop = None;
        for index in 0..plan.batches() {
            let step = Phase::Run(index);
            let incomplete = plan.incomplete() == Some(index);
            let begun = Instant::now();
            let outcome = rt.block_on(write_batch(
                access,
                insert,
                |id| self.label(id),
                plan.batch(index),
                incomplete,
            ));
            let elapsed = begun.elapsed();
            total += elapsed;
            // Hors de la durée mesurée : le paquet est fini, et son bail aussi.
            let sample = emitter.sample(0, access.leased());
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
            emitter.emit_sample(step, sample)?;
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
        Ok(())
    }
}

/// Issue d'une unité en échec : annulée avec certitude, sauf issue de `COMMIT` inconnue
/// ou rollback non confirmé.
pub fn unit_outcome(error: &DbError) -> &'static str {
    match error.commit_outcome() {
        Some(CommitOutcome::Unknown) => "unknown",
        Some(CommitOutcome::RolledBack) => "rolled_back",
        None if error.cleanup().is_some() => "unknown",
        None => "rolled_back",
    }
}

/// `INSERT` d'une entrée dans `table`, marqueurs de la plateforme.
fn insert_sql(platform: Platform, table: &str) -> String {
    let (id, label) = match platform {
        Platform::Sqlite => ("?", "?"),
        Platform::Postgres => ("$1", "$2"),
    };
    format!("INSERT INTO {table} (id, label) VALUES ({id}, {label})")
}

/// Paramètres de l'insertion de l'entrée `id`, de libellé `label`.
fn entry(id: u64, label: String) -> Vec<Value> {
    let key = i64::try_from(id).expect("identifiant borné par Plan::new");
    vec![Value::from(key), Value::from(label)]
}

async fn create_table<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
    table: &str,
) -> Result<(), DbError> {
    let mut lease = pool.acquire().await?;
    let create = format!("CREATE TABLE {table} (id BIGINT PRIMARY KEY, label TEXT NOT NULL)");
    lease.exec(Query::new(platform, create)).await?;
    Ok(())
}

/// Écrit le paquet `ids` dans sa transaction et rend le nombre de lignes validées. Un
/// paquet `incomplete` reçoit, après sa première moitié, sa première entrée une seconde
/// fois. En échec, l'unité est annulée (`rollback_after`) et l'erreur rendue.
async fn write_batch<A: Access>(
    access: &A,
    insert: &str,
    label: impl Fn(u64) -> String,
    ids: RangeInclusive<u64>,
    incomplete: bool,
) -> Result<u64, DbError> {
    let first = *ids.start();
    let fault_after = incomplete.then(|| first + (ids.end() - first) / 2);
    let mut lease = access.acquire().await?;
    let mut transaction = lease.begin().await?;
    let mut affected = 0;
    for id in ids {
        let mut statements = vec![id];
        if fault_after == Some(id) {
            statements.push(first);
        }
        for key in statements {
            match transaction.exec(insert, entry(key, label(key))).await {
                Ok(rows) => affected += rows,
                Err(error) => return Err(transaction.rollback_after(error).await),
            }
        }
    }
    transaction.commit().await?;
    Ok(affected)
}

/// Relit `table` dans l'ordre des identifiants. L'erreur du DBAL est rendue à part
/// d'une ligne de forme inattendue.
async fn read_state<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
    table: &str,
) -> Result<Result<State, String>, DbError> {
    let mut lease = pool.acquire().await?;
    let sql = format!("SELECT id, label FROM {table} ORDER BY id");
    let mut result = lease.query(Query::new(platform, sql)).await?;
    let mut state = State::default();
    while let Some(row) = result.fetchNumeric().await? {
        match (row.get(0), row.get(1)) {
            (Ok(Value::Integer(id)), Ok(Value::Text(label))) if *id > 0 => {
                state.push(id.unsigned_abs(), label)
            }
            (id, Ok(Value::Text(label))) => {
                return Ok(Err(format!(
                    "ligne inattendue : id {id:?}, libellé de {} octets",
                    label.len()
                )))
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

    #[test]
    fn inserts_use_the_platform_markers() {
        assert_eq!(
            insert_sql(Platform::Sqlite, "record"),
            "INSERT INTO record (id, label) VALUES (?, ?)"
        );
        assert_eq!(
            insert_sql(Platform::Postgres, "growth"),
            "INSERT INTO growth (id, label) VALUES ($1, $2)"
        );
    }

    #[test]
    fn growth_writes_its_payload_without_a_fault() {
        let plan = Plan::new(10, 4, None).expect("plan");
        let growth = Writes::growth(plan, 32).expect("growth");
        assert_eq!(
            (growth.case(), growth.table(), growth.label(3)),
            ("load.growth", "growth", payload(3, 32))
        );
        let writes = Writes::records(plan);
        assert_eq!(
            (writes.case(), writes.table(), writes.label(3)),
            ("load.writes", "record", "record-3".to_owned())
        );
        let faulty = Plan::new(10, 4, Some(1)).expect("plan");
        assert!(Writes::growth(faulty, 32).is_err());
        assert!(Writes::growth(plan, 0).is_err());
        assert!(Writes::growth(plan, PAYLOAD_MAX as u64).is_ok());
        assert!(Writes::growth(plan, PAYLOAD_MAX as u64 + 1).is_err());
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
}
