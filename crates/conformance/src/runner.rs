//! Exécution d'un cas : base fraîche, chargement du jeu, opérations et nettoyage.
//!
//! Les unités de transaction du DBAL sont typées et s'empruntent l'une l'autre :
//! l'interprète les tient par récursion, un niveau par unité ouverte. La profondeur
//! émise (`tx_state`) est le nombre d'unités vivantes.

use crate::canonical;
use crate::database::{self, Engine, Fresh, PostgresSchema, SetupConnector, SqliteFile};
use crate::events::{Emitter, Phase};
use crate::fixture::{self, Dataset, Dialect, Op};
use crate::observe;
use doctrust_dbal::pool::{Connector, Lease, Pool, Recover, Timer};
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{CommitOutcome, DbError, Platform, Row, Value};
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::fmt;
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::time::Duration;
use tokio::runtime::Runtime;

/// Raison d'un arrêt, et code de sortie du programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Cas arrêté avant sa fin, ou base non supprimée : code 1.
    Stopped(String),
    /// Usage invalide ou cas que le programme ne sait pas exécuter : code 2.
    Usage(String),
    /// Environnement absent (DSN, base, capacité du moteur) : code 3.
    Environment(String),
}

impl Failure {
    pub fn code(&self) -> i32 {
        match self {
            Failure::Stopped(_) => 1,
            Failure::Usage(_) => 2,
            Failure::Environment(_) => 3,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Stopped(reason) | Failure::Usage(reason) | Failure::Environment(reason) => {
                f.write_str(reason)
            }
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Stopped(format!("sortie standard : {error}"))
    }
}

/// Délai d'emprunt de la connexion `main`.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Variable d'environnement du DSN PostgreSQL ; sa valeur n'est jamais recopiée.
pub const POSTGRES_URL: &str = "ORM_TEST_POSTGRES_URL";

/// Exécute le cas `case` du corpus `fixtures` sur `engine` ; les événements vont
/// sur `out`.
///
/// Tout refus (usage, capacité, DSN) précède le premier événement : stdout reste
/// vide. Ensuite la trace va de `lifecycle start` à `lifecycle end`, même arrêtée.
pub fn run_case<W: Write>(
    engine: Engine,
    fixtures: &Path,
    case: &Path,
    out: W,
) -> Result<(), Failure> {
    let case = fixture::read_case(case).map_err(Failure::Usage)?;
    let ops = fixture::plan(&case, engine).map_err(Failure::Usage)?;
    let dataset = fixture::read_dataset(fixtures, &case.fixture).map_err(Failure::Usage)?;
    let dialect = dataset.dialect(engine).ok_or_else(|| {
        Failure::Usage(format!(
            "le jeu {} n'a pas de dialecte {}",
            dataset.id,
            engine.name()
        ))
    })?;
    let rows = database::rows(engine.platform(), &dataset)
        .map_err(|error| Failure::Usage(format!("jeu {} : {error}", dataset.id)))?;
    if let Some(missing) = case.requires.iter().find(|c| !engine.supports(c)) {
        return Err(Failure::Environment(format!(
            "capacité « {missing} » indisponible sous {}",
            engine.name()
        )));
    }
    let url = match engine {
        Engine::Sqlite => None,
        Engine::Postgres => Some(std::env::var(POSTGRES_URL).map_err(|_| {
            Failure::Environment(format!("{POSTGRES_URL} absent : DSN PostgreSQL requis"))
        })?),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::Environment(format!("environnement Tokio : {e}")))?;

    let mut emitter = Emitter::new(&case.id, out);
    emitter.emit(Phase::Setup, "lifecycle", json!({"status": "start"}))?;
    let context = Context {
        rt: &rt,
        platform: engine.platform(),
        ops: &ops,
        dataset: &dataset,
        dialect,
        rows: &rows,
    };
    let outcome = match url {
        None => match SqliteFile::create() {
            Ok(fresh) => context.execute(fresh, &mut emitter),
            Err(e) => Err(Failure::Environment(format!("base SQLite : {e}"))),
        },
        Some(url) => match PostgresSchema::create(&rt, url) {
            Ok(fresh) => context.execute(fresh, &mut emitter),
            Err(error) => {
                let data = observe::error_data(Platform::Postgres, &error);
                emitter.emit(Phase::Setup, "error", data)?;
                Err(Failure::Environment(format!(
                    "schéma PostgreSQL impossible à créer : {error}"
                )))
            }
        },
    };
    emitter.emit(Phase::Cleanup, "lifecycle", json!({"status": "end"}))?;
    outcome
}

/// Ce que l'exécution d'un cas partage, quel que soit le moteur.
struct Context<'a> {
    rt: &'a Runtime,
    platform: Platform,
    ops: &'a [Op],
    dataset: &'a Dataset,
    dialect: &'a Dialect,
    /// Insertions du jeu, décodées avant le premier événement.
    rows: &'a [(String, Vec<Value>)],
}

impl Context<'_> {
    /// Charge le jeu dans la base fraîche, joue les opérations puis supprime la base.
    /// Le premier échec l'emporte ; la suppression a lieu dans tous les cas.
    fn execute<F: Fresh, W: Write>(
        &self,
        mut fresh: F,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let outcome = self.prepare_and_run(&fresh, emitter);
        let removed = fresh
            .remove(self.rt)
            .map_err(|reason| Failure::Stopped(format!("nettoyage : {reason}")));
        // Le premier échec fait le code de sortie ; un nettoyage manqué ensuite reste
        // signalé.
        if let (Err(_), Err(cleanup)) = (&outcome, &removed) {
            eprintln!("doctrust-conformance: {cleanup}");
        }
        outcome.and(removed)
    }

    fn prepare_and_run<F: Fresh, W: Write>(
        &self,
        fresh: &F,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let driver = match fresh.driver() {
            Ok(driver) => driver,
            Err(error) => return self.setup_failure(emitter, &error),
        };
        let connector =
            SetupConnector::new(driver, self.platform, self.dialect.connection_setup.clone());
        if let Err(error) =
            database::load(self.rt, self.platform, &connector, self.dialect, self.rows)
        {
            return self.setup_failure(emitter, &error);
        }
        let pool = Pool::new(connector, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT);
        let mut runner = Runner {
            context: self,
            fresh,
            pool: &pool,
            emitter,
            refs: HashMap::new(),
            next: 0,
        };
        runner.run()
    }

    /// Erreur observée pendant la préparation : émise en phase `setup`.
    fn setup_failure<W: Write>(
        &self,
        emitter: &mut Emitter<W>,
        error: &DbError,
    ) -> Result<(), Failure> {
        emitter.emit(
            Phase::Setup,
            "error",
            observe::error_data(self.platform, error),
        )?;
        Err(Failure::Environment(format!(
            "base fraîche impossible à préparer : {error}"
        )))
    }
}

/// Issue d'un niveau de transaction.
enum Exit {
    /// L'unité du niveau est finalisée : le niveau englobant reprend.
    Finalized,
    /// `close` ou `acquire` : les unités ouvertes sont lâchées jusqu'au bail.
    Unwind,
    /// `rollback` au-dessus de savepoints : ils sont lâchés (leur garde marque l'unité
    /// englobante), puis la transaction l'exécute.
    Rollback,
    /// Plus d'opération.
    End,
}

/// Interprète des opérations d'un cas sur la connexion logique `main`.
struct Runner<'a, 'e, F: Fresh, W: Write> {
    context: &'a Context<'a>,
    fresh: &'a F,
    pool: &'a Pool<SetupConnector<F::Driver>, F::Timer>,
    emitter: &'e mut Emitter<W>,
    /// Valeurs retenues par `save_as`.
    refs: HashMap<String, Value>,
    /// Indice de la prochaine opération.
    next: usize,
}

type Main<'a, F> = Lease<'a, SetupConnector<<F as Fresh>::Driver>, <F as Fresh>::Timer>;

impl<'a, F: Fresh, W: Write> Runner<'a, '_, F, W> {
    /// Niveau 0 : le bail, emprunté à la première opération qui en a besoin.
    fn run(&mut self) -> Result<(), Failure> {
        let ops = self.context.ops;
        let mut lease: Option<Main<'a, F>> = None;
        while let Some(op) = ops.get(self.next) {
            let step = self.next;
            self.next += 1;
            match op {
                Op::Exec { .. } | Op::Query { .. } => {
                    if let Some(lease) = self.lease(&mut lease, step)? {
                        self.statement(lease, step, op)?;
                    }
                }
                Op::Begin => {
                    let Some(held) = self.lease(&mut lease, step)? else {
                        continue;
                    };
                    match self.context.rt.block_on(held.begin(self.context.platform)) {
                        Ok(tx) => {
                            self.tx_state(step, 1)?;
                            if let Exit::End = self.level(tx, 1, None)? {
                                return Ok(());
                            }
                        }
                        Err(error) => {
                            self.error(step, &error)?;
                            self.tx_state(step, 0)?;
                        }
                    }
                }
                Op::Close => lease = None,
                Op::Acquire => {
                    lease = None;
                    let before = self.pool.connector().opened();
                    match self.context.rt.block_on(self.pool.acquire()) {
                        Ok(acquired) => {
                            let replaced = before > 0 && self.pool.connector().opened() > before;
                            let connection = if replaced { "replaced" } else { "available" };
                            self.emit(step, "result", json!({"connection": connection}))?;
                            lease = Some(acquired);
                        }
                        Err(error) => self.error(step, &error)?,
                    }
                }
                Op::State => self.state(step)?,
                Op::CutNextCommit => self.cut_next_commit(step)?,
                Op::Commit
                | Op::Rollback
                | Op::Savepoint(_)
                | Op::ReleaseSavepoint(_)
                | Op::RollbackSavepoint(_) => {
                    return Err(diverged(step, op, "aucune transaction ouverte"));
                }
            }
        }
        Ok(())
    }

    /// Bail tenu, ou emprunté maintenant ; `None` si l'emprunt a échoué (observé).
    fn lease<'l>(
        &mut self,
        lease: &'l mut Option<Main<'a, F>>,
        step: usize,
    ) -> Result<Option<&'l mut Main<'a, F>>, Failure> {
        if lease.is_none() {
            match self.context.rt.block_on(self.pool.acquire()) {
                Ok(acquired) => *lease = Some(acquired),
                Err(error) => {
                    self.error(step, &error)?;
                    return Ok(None);
                }
            }
        }
        Ok(lease.as_mut())
    }

    /// Niveau `depth` ≥ 1 : la transaction (1) ou le savepoint `name` (≥ 2).
    fn level<S: Recover>(
        &mut self,
        mut tx: Transaction<'_, S>,
        depth: usize,
        name: Option<&str>,
    ) -> Result<Exit, Failure> {
        let ops = self.context.ops;
        let rt = self.context.rt;
        while let Some(op) = ops.get(self.next) {
            let step = self.next;
            match op {
                // Rejoués par le niveau 0 une fois les unités lâchées.
                Op::Close | Op::Acquire => return Ok(Exit::Unwind),
                Op::Rollback if depth > 1 => return Ok(Exit::Rollback),
                _ => self.next += 1,
            }
            match op {
                Op::Exec { .. } | Op::Query { .. } => self.statement(&mut tx, step, op)?,
                Op::State => self.state(step)?,
                Op::CutNextCommit => self.cut_next_commit(step)?,
                Op::Savepoint(child_name) => match rt.block_on(tx.savepoint()) {
                    Ok(child) => {
                        self.tx_state(step, depth + 1)?;
                        match self.level(child, depth + 1, Some(child_name))? {
                            Exit::Finalized | Exit::Rollback => {}
                            exit => return Ok(exit),
                        }
                    }
                    Err(error) => {
                        self.error(step, &error)?;
                        self.tx_state(step, depth)?;
                    }
                },
                Op::ReleaseSavepoint(released) | Op::RollbackSavepoint(released) => {
                    if name != Some(released.as_str()) {
                        return Err(diverged(step, op, "savepoint non ouvert à ce niveau"));
                    }
                    let outcome = match op {
                        Op::ReleaseSavepoint(_) => rt.block_on(tx.commit()),
                        _ => rt.block_on(tx.rollback()),
                    };
                    if let Err(error) = outcome {
                        self.error(step, &error)?;
                    }
                    self.tx_state(step, depth - 1)?;
                    return Ok(Exit::Finalized);
                }
                Op::Commit if depth > 1 => {
                    return Err(diverged(step, op, "savepoint encore ouvert"));
                }
                Op::Commit => {
                    match rt.block_on(tx.commit()) {
                        Ok(()) => {
                            self.emit(step, "result", json!({"commit_outcome": "committed"}))?
                        }
                        Err(error) => {
                            self.error(step, &error)?;
                            if let Some(outcome) = error.commit_outcome() {
                                let outcome = match outcome {
                                    CommitOutcome::RolledBack => "rolled_back",
                                    CommitOutcome::Unknown => "unknown",
                                };
                                self.emit(step, "result", json!({"commit_outcome": outcome}))?;
                            }
                        }
                    }
                    self.tx_state(step, 0)?;
                    return Ok(Exit::Finalized);
                }
                Op::Rollback => {
                    if let Err(error) = rt.block_on(tx.rollback()) {
                        self.error(step, &error)?;
                    }
                    self.tx_state(step, 0)?;
                    return Ok(Exit::Finalized);
                }
                Op::Begin => return Err(diverged(step, op, "transaction déjà ouverte")),
                Op::Close | Op::Acquire => unreachable!("rendus au niveau 0"),
            }
        }
        Ok(Exit::End)
    }

    /// `exec` ou `query` sur le bail ou sur l'unité ouverte.
    fn statement<X: Statements>(
        &mut self,
        target: &mut X,
        step: usize,
        op: &Op,
    ) -> Result<(), Failure> {
        let platform = self.context.platform;
        let rt = self.context.rt;
        match op {
            Op::Exec { sql, params } => {
                let query =
                    Query::new(platform, sql.as_str()).with_params(self.params(step, params)?);
                match rt.block_on(target.exec(query)) {
                    Ok(affected) => self.emit(step, "result", json!({"affected": affected})),
                    Err(error) => self.error(step, &error),
                }
            }
            Op::Query {
                sql,
                params,
                read,
                save_as,
            } => {
                let query =
                    Query::new(platform, sql.as_str()).with_params(self.params(step, params)?);
                let (rows, failure) = match rt.block_on(target.rows(query, *read)) {
                    Ok(read) => read,
                    Err(error) => return self.error(step, &error),
                };
                let mut data = Map::new();
                if let (Some(name), Some(first)) = (save_as, rows.first()) {
                    if let Some(key) = first.values().first() {
                        data.insert("key".to_owned(), canonical::encode(key));
                        self.refs.insert(name.clone(), key.clone());
                    }
                }
                data.insert("rows".to_owned(), rows_json(&rows));
                self.emit(step, "result", Json::Object(data))?;
                match failure {
                    Some(error) => self.error(step, &error),
                    None => Ok(()),
                }
            }
            _ => unreachable!("instruction attendue"),
        }
    }

    fn params(&self, step: usize, params: &[Json]) -> Result<Vec<Value>, Failure> {
        params
            .iter()
            .map(|param| canonical::decode(param, &self.refs))
            .collect::<Result<_, _>>()
            .map_err(|error| Failure::Stopped(format!("étape {step} : {error}")))
    }

    fn state(&mut self, step: usize) -> Result<(), Failure> {
        let read = database::read_state(
            self.pool.connector(),
            self.context.platform,
            self.context.dataset,
        );
        match self.context.rt.block_on(read) {
            Ok(state) => self.emit(step, "db_state", json!({"state": state})),
            Err(error) => self.error(step, &error),
        }
    }

    /// Panne posée par une session d'administration ; son échec arrête le cas.
    fn cut_next_commit(&mut self, step: usize) -> Result<(), Failure> {
        let tables: Vec<&str> = self
            .context
            .dataset
            .tables
            .iter()
            .map(|(table, _)| table.as_str())
            .collect();
        self.fresh
            .cut_next_commit(self.context.rt, &tables)
            .map_err(|reason| Failure::Stopped(format!("étape {step} : {reason}")))
    }

    fn tx_state(&mut self, step: usize, depth: usize) -> Result<(), Failure> {
        self.emit(step, "tx_state", json!({"depth": depth}))
    }

    fn error(&mut self, step: usize, error: &DbError) -> Result<(), Failure> {
        let data = observe::error_data(self.context.platform, error);
        self.emit(step, "error", data)
    }

    fn emit(&mut self, step: usize, event: &str, data: Json) -> Result<(), Failure> {
        Ok(self.emitter.emit(Phase::Run(step), event, data)?)
    }
}

/// Le cas demande ce que l'état des unités ne permet pas : rien n'est inventé.
fn diverged(step: usize, op: &Op, reason: &str) -> Failure {
    Failure::Stopped(format!("étape {step} : {} impossible, {reason}", op.name()))
}

/// `{"columns", "values"}` des lignes lues ; sans ligne, les colonnes ne sont pas
/// observées (le DBAL ne les expose qu'avec une ligne).
fn rows_json(rows: &[Row]) -> Json {
    let values: Vec<Json> = rows
        .iter()
        .map(|row| Json::Array(row.values().iter().map(canonical::encode).collect()))
        .collect();
    match rows.first() {
        Some(first) => {
            let columns: Vec<&str> = first.columns().iter().map(|c| c.name()).collect();
            json!({"columns": columns, "values": values})
        }
        None => json!({"values": values}),
    }
}

/// Ce qu'un bail et une unité ouverte ont en commun : exécuter et lire.
trait Statements {
    async fn exec(&mut self, query: Query) -> Result<u64, DbError>;

    /// Lignes lues, au plus `read`, et l'erreur qui a interrompu le flux.
    async fn rows(
        &mut self,
        query: Query,
        read: Option<usize>,
    ) -> Result<(Vec<Row>, Option<DbError>), DbError>;
}

impl<C: Connector, T: Timer> Statements for Lease<'_, C, T> {
    async fn exec(&mut self, query: Query) -> Result<u64, DbError> {
        Lease::exec(self, query).await
    }

    async fn rows(
        &mut self,
        query: Query,
        read: Option<usize>,
    ) -> Result<(Vec<Row>, Option<DbError>), DbError> {
        let result = Lease::query(self, query).await?;
        Ok(collect(result, read).await)
    }
}

impl<S: Recover> Statements for Transaction<'_, S> {
    async fn exec(&mut self, query: Query) -> Result<u64, DbError> {
        Transaction::exec(self, query).await
    }

    async fn rows(
        &mut self,
        query: Query,
        read: Option<usize>,
    ) -> Result<(Vec<Row>, Option<DbError>), DbError> {
        let result = Transaction::query(self, query).await?;
        Ok(collect(result, read).await)
    }
}

/// Lit le flux ligne à ligne ; `read` le lâche après n lignes.
async fn collect<R: DriverResult>(
    mut result: DbalResult<R>,
    read: Option<usize>,
) -> (Vec<Row>, Option<DbError>) {
    let mut rows = Vec::new();
    while read.is_none_or(|n| rows.len() < n) {
        match result.fetchNumeric().await {
            Ok(Some(row)) => rows.push(row),
            Ok(None) => break,
            Err(error) => return (rows, Some(error)),
        }
    }
    (rows, None)
}
