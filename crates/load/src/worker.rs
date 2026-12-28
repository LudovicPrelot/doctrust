//! Scénarios `worker` et `slow-consumer` (docs/reference-php-et-memoire.md § X1.3
//! point 3) : un worker durable traite `--requests` lots émis au débit fixé
//! (`--rate` lots par seconde), jusqu'à `--concurrency` (au plus quatre) en même temps
//! dans ce seul processus, sur un pool de `--concurrency` sessions.
//!
//! - **Initialisation**, hors section mesurée : tables `slot (id, hits)`, ensemble borné
//!   de `--keys` clés à zéro, et `corpus (id, label)`, corpus de lecture stable de
//!   `--corpus` lignes `item-<id>`.
//! - **Lot `n`** (de 1 à `--requests`) : une écriture puis une lecture, chacune par son
//!   emprunt.
//!   - L'écriture incrémente `hits` de deux clés distinctes, dans l'ordre croissant (pas
//!     d'interblocage), dans une transaction. Tous les vingt lots (`worker`), elle insère
//!     ensuite une clé existante : la clé primaire la refuse, `rollback_after` annule le
//!     lot entier.
//!   - La lecture prend 64 lignes du corpus en keyset, plus que la file de 32 lignes du
//!     pilote SQLite : l'instruction est encore ouverte quand la lecture s'arrête ou
//!     ralentit. Tous les vingt-cinq lots (`worker`), elle s'arrête après 5 lignes et
//!     lâche son flux : le pilote doit signaler la session à remettre en état.
//!   - Après chaque échec, un nouvel emprunt travaille : il compte le corpus. Le pool
//!     rend ses sessions par une pile : sans `await` entre le retour et l'emprunt, c'est la
//!     session fautive qui revient, remise en état par le pool (ou écartée et remplacée
//!     si la remise en état échoue).
//!   - `slow-consumer` n'injecte aucune faute ; la ligne `k` d'une lecture n'est
//!     consommée qu'à `k × --consumer-delay-us` du début de la lecture, pendant que les
//!     écritures continuent. L'échéance est absolue : l'arrondi du minuteur, à la
//!     milliseconde, ne se cumule pas d'une ligne à l'autre.
//! - **Vérification**, hors section mesurée : chaque lot est comparé à son attente ; le
//!   pool doit avoir toutes ses sessions rendues (`idle` = `open`, de 1 à sa taille) sans
//!   en avoir remplacé aucune (`opened` = `open`) ; puis une connexion neuve relit `slot`.
//!
//! Les lots se terminent dans un ordre variable ; leurs événements sont émis ensuite, dans
//! l'ordre des lots : la trace est déterministe, hors durées et état du pool. Par étape
//! `n - 1` : `error` pour l'insertion refusée, `lot`, `measure` (`scope: first_row`, du
//! début de la lecture du lot, emprunt compris, à sa première ligne, si elle en a lu
//! une), `measure` (`scope: lot`, du départ à la fin du lot), `measure` (`scope: lag`,
//! retard du départ sur l'instant prévu). À
//! l'étape `--requests` : `measure` (`scope: run`, durée de la section mesurée), `pool`
//! (`size`, `open`, `idle`, `peak` : lots simultanés au plus, `opened` : sessions
//! ouvertes par le pilote) puis `db_state`.
//!
//! Sous `--observe`, l'échantillon d'un lot est pris à sa fin, dans `drive`, avec les lots
//! encore en vol et les baux en cours à cet instant ; il est gardé, sans allocation, puis
//! émis avec le lot, après sa `measure` de retard. Le relevé n'entre pas dans la durée du
//! lot échantillonné. Pris dans la boucle qui interroge les lots, il retarde un peu
//! celle-ci : il entre dans `lag`, dans `run` et, de quelques microsecondes, dans la durée
//! des autres lots en vol. Les deux pilotes le paient de la même façon.

use crate::access::{Access, Cell, Dbal, Driver, PoolState, Rows, Session, Transaction};
use crate::entries::{fnv1a, FNV_OFFSET};
use crate::events::{Emitter, Observer, Phase, Sample};
use crate::fresh::Fresh;
use crate::harness::{micros, setup_failure, with_direct, Load, ACQUIRE_TIMEOUT};
use crate::observe;
use crate::reads::{insert, int, marker, Stop};
use crate::writes::unit_outcome;
use crate::Failure;
use doctrust_dbal::pool::{Connector, Pool, Timer};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, DbErrorKind, Platform, Value};
use serde_json::{json, Value as Json};
use std::future::{poll_fn, Future};
use std::io::Write;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

/// Lots entre deux violations de contrainte injectées.
pub const VIOLATION_EVERY: u64 = 20;
/// Lots entre deux abandons de lecture.
pub const ABANDON_EVERY: u64 = 25;
/// Lignes du corpus lues par lot : plus que la file du pilote SQLite
/// (`DEFAULT_ROW_BUFFER`, 32 lignes), pour que l'instruction soit encore ouverte quand la
/// lecture s'arrête ou ralentit.
pub const SLICE: u64 = 64;
/// Lignes lues avant l'abandon.
pub const ABANDON_AFTER: u64 = 5;
/// Décalage de la tranche lue d'un lot au suivant.
pub const SLICE_STRIDE: u64 = 37;
/// Opérations simultanées au plus (§ X1.3 point 3).
pub const CONCURRENCY_MAX: u64 = 4;
/// Borne commune des lots, du débit, des clés et du corpus.
pub const COUNT_MAX: u64 = 1_000_000;
/// Attente par ligne la plus longue du consommateur lent (1 s).
pub const DELAY_MAX_US: u64 = 1_000_000;

const CREATE: [&str; 2] = [
    "CREATE TABLE slot (id BIGINT PRIMARY KEY, hits BIGINT NOT NULL)",
    "CREATE TABLE corpus (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
];
const COUNT: &str = "SELECT COUNT(*) FROM corpus";
const READ_SLOTS: &str = "SELECT id, hits FROM slot ORDER BY id";

/// Variante du worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// Violation tous les 20 lots, abandon de lecture tous les 25 (`worker`).
    Faults,
    /// Aucune faute ; chaque ligne lue attend ce délai (`slow-consumer`).
    SlowConsumer(Duration),
}

/// Worker durable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worker {
    requests: u64,
    concurrency: NonZeroUsize,
    rate: u64,
    keys: u64,
    corpus: u64,
    profile: Profile,
}

/// Contenu du lot `n` : clés écrites, faute d'écriture, tranche lue, abandon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LotPlan {
    pub keys: [u64; 2],
    pub violation: bool,
    /// La tranche lue commence après cet identifiant.
    pub after: u64,
    pub abandon: bool,
}

/// Ce qu'un lot a observé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lot {
    /// `committed`, `rolled_back` ou `unknown`.
    write: &'static str,
    /// `complete`, `abandoned` ou `failed`.
    read: &'static str,
    rows: u64,
    digest: u64,
    /// Nouveaux emprunts qui ont travaillé après un échec.
    recovered: u64,
}

impl Lot {
    pub fn to_json(&self) -> Json {
        json!({
            "write": self.write,
            "read": self.read,
            "rows": self.rows,
            "digest": format!("fnv1a64:{:016x}", self.digest),
            "recovered": self.recovered,
        })
    }

    /// Ajoute une ligne lue `(id, label)` à l'empreinte.
    fn push(&mut self, cells: &[Cell<'_>]) -> Result<(), String> {
        match cells {
            [Cell::Int(id), Cell::Text(label)] => {
                self.rows += 1;
                self.digest = fnv1a(self.digest, format!("{id}\t{label}\n").as_bytes());
                Ok(())
            }
            _ => Err(format!(
                "ligne de corpus inattendue : {} valeur(s)",
                cells.len()
            )),
        }
    }
}

/// Résumé de `slot` : lignes, somme des compteurs, empreinte des lignes `"<id>\t<hits>\n"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slots {
    rows: u64,
    hits: u64,
    digest: u64,
}

impl Default for Slots {
    fn default() -> Self {
        Self {
            rows: 0,
            hits: 0,
            digest: FNV_OFFSET,
        }
    }
}

impl Slots {
    fn push(&mut self, id: u64, hits: u64) {
        self.rows += 1;
        self.hits += hits;
        self.digest = fnv1a(self.digest, format!("{id}\t{hits}\n").as_bytes());
    }

    pub fn to_json(&self) -> Json {
        json!({
            "rows": self.rows,
            "hits": self.hits,
            "digest": format!("fnv1a64:{:016x}", self.digest),
        })
    }
}

/// Fin d'un lot.
struct Outcome {
    lot: Lot,
    errors: Vec<DbError>,
    /// Contrôle interne en échec (abandon non signalé, nouvel emprunt faux).
    problem: Option<String>,
    /// Du début de la lecture, emprunt compris, à sa première ligne ; aucune sans ligne lue.
    first_row: Option<Duration>,
    /// Du départ du lot à sa fin.
    elapsed: Duration,
    /// Retard du départ sur l'instant prévu (`Worker::offset`) : attente d'une place.
    lag: Duration,
    /// Échantillon pris à la fin du lot, sous observation.
    sample: Sample,
}

/// Lots en vol : indice et futur.
type InFlight<'a> = Vec<(usize, Pin<Box<dyn Future<Output = Outcome> + 'a>>)>;

/// SQL du worker, marqueurs de la plateforme.
struct Sql {
    update: String,
    insert: String,
    slice: String,
}

impl Sql {
    fn new(platform: Platform) -> Self {
        let (first, second) = (marker(platform, 1), marker(platform, 2));
        Self {
            update: format!("UPDATE slot SET hits = hits + 1 WHERE id = {first}"),
            insert: format!("INSERT INTO slot (id, hits) VALUES ({first}, {second})"),
            slice: format!(
                "SELECT id, label FROM corpus WHERE id > {first} ORDER BY id LIMIT {second}"
            ),
        }
    }
}

impl Worker {
    /// Refuse un lot, un débit ou une concurrence nuls, plus de quatre opérations
    /// simultanées, moins de deux clés, un corpus plus court qu'une tranche, et toute
    /// valeur au-delà de [`COUNT_MAX`] ou [`DELAY_MAX_US`].
    pub fn new(
        requests: u64,
        concurrency: u64,
        rate: u64,
        keys: u64,
        corpus: u64,
        profile: Profile,
    ) -> Result<Self, String> {
        let within = |name: &str, value: u64, min: u64, max: u64| {
            if (min..=max).contains(&value) {
                Ok(value)
            } else {
                Err(format!("{name} : entre {min} et {max}, lu {value}"))
            }
        };
        within("--requests", requests, 1, COUNT_MAX)?;
        let concurrency = within("--concurrency", concurrency, 1, CONCURRENCY_MAX)?;
        within("--rate", rate, 1, COUNT_MAX)?;
        within("--keys", keys, 2, COUNT_MAX)?;
        within("--corpus", corpus, SLICE, COUNT_MAX)?;
        if let Profile::SlowConsumer(delay) = profile {
            let micros = u64::try_from(delay.as_micros()).unwrap_or(u64::MAX);
            within("--consumer-delay-us", micros, 1, DELAY_MAX_US)?;
        }
        Ok(Self {
            requests,
            concurrency: NonZeroUsize::new(usize::try_from(concurrency).expect("au plus 4"))
                .expect("au moins 1"),
            rate,
            keys,
            corpus,
            profile,
        })
    }

    /// Contenu du lot `n`, de 1 à `requests`.
    pub fn lot(&self, n: u64) -> LotPlan {
        let first = (n - 1) % self.keys + 1;
        let mut second = ((n - 1) * 7 + 3) % self.keys + 1;
        if second == first {
            second = first % self.keys + 1;
        }
        let faults = self.profile == Profile::Faults;
        LotPlan {
            keys: [first.min(second), first.max(second)],
            violation: faults && n.is_multiple_of(VIOLATION_EVERY),
            after: ((n - 1) * SLICE_STRIDE) % (self.corpus - SLICE + 1),
            abandon: faults && n.is_multiple_of(ABANDON_EVERY),
        }
    }

    /// Ce que le lot `n` doit observer.
    pub fn expected_lot(&self, n: u64) -> Lot {
        let plan = self.lot(n);
        let mut lot = Lot {
            write: if plan.violation {
                "rolled_back"
            } else {
                "committed"
            },
            read: if plan.abandon {
                "abandoned"
            } else {
                "complete"
            },
            rows: 0,
            digest: FNV_OFFSET,
            recovered: u64::from(plan.violation) + u64::from(plan.abandon),
        };
        let rows = if plan.abandon { ABANDON_AFTER } else { SLICE };
        for id in plan.after + 1..=plan.after + rows {
            let label = corpus_label(id);
            let id = i64::try_from(id).expect("identifiant borné par Worker::new");
            lot.push(&[Cell::Int(id), Cell::Text(&label)])
                .expect("ligne de corpus");
        }
        lot
    }

    /// État attendu de `slot` : chaque lot validé a compté ses deux clés.
    pub fn expected_slots(&self) -> Slots {
        let mut hits = vec![0_u64; usize::try_from(self.keys).expect("au plus 10^6 clés")];
        for n in 1..=self.requests {
            let plan = self.lot(n);
            if !plan.violation {
                for key in plan.keys {
                    hits[usize::try_from(key - 1).expect("clé bornée")] += 1;
                }
            }
        }
        let mut slots = Slots::default();
        for (index, count) in hits.into_iter().enumerate() {
            slots.push(index as u64 + 1, count);
        }
        slots
    }

    /// Instant de départ du lot d'indice `index` (dès 0) depuis le début de la section
    /// mesurée : `index / rate` secondes, sans dérive cumulée.
    pub fn offset(&self, index: u64) -> Duration {
        let nanos = u128::from(index) * 1_000_000_000 / u128::from(self.rate);
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }

    fn delay(&self) -> Option<Duration> {
        match self.profile {
            Profile::Faults => None,
            Profile::SlowConsumer(delay) => Some(delay),
        }
    }

    /// Écart du lot `n` à son attente, ou `None`.
    fn verdict(&self, n: u64, outcome: &Outcome) -> Option<String> {
        if let Some(problem) = &outcome.problem {
            return Some(format!("lot {n} : {problem}"));
        }
        let expected_errors = match (self.lot(n).violation, outcome.errors.as_slice()) {
            (true, [error]) => error.kind() == DbErrorKind::ConstraintViolation,
            (false, []) => true,
            _ => false,
        };
        if !expected_errors {
            let errors: Vec<String> = outcome.errors.iter().map(ToString::to_string).collect();
            return Some(format!(
                "lot {n} : erreurs inattendues [{}]",
                errors.join(" ; ")
            ));
        }
        let expected = self.expected_lot(n);
        (outcome.lot != expected).then(|| {
            format!(
                "lot {n} faux : attendu {}, observé {}",
                expected.to_json(),
                outcome.lot.to_json()
            )
        })
    }
}

/// Le pool a rendu toutes ses sessions, sans dépasser sa taille ni en remplacer aucune :
/// chaque session fautive a été remise en état.
fn pool_verdict(
    size: usize,
    open: usize,
    idle: usize,
    peak: usize,
    opened: usize,
) -> Option<String> {
    let sizes = 1..=size;
    (idle != open || !sizes.contains(&open) || !sizes.contains(&peak) || opened != open).then(|| {
        format!("pool : {open} session(s) ouverte(s), {idle} inactive(s), {opened} ouverte(s) par le pilote, {peak} lot(s) simultané(s) au plus, taille {size}")
    })
}

/// Échéance de la ligne `rows` d'une lecture lente, depuis son début.
fn paced(delay: Duration, rows: u64) -> Duration {
    delay.saturating_mul(u32::try_from(rows).unwrap_or(u32::MAX))
}

impl Load for Worker {
    fn case(&self) -> &'static str {
        match self.profile {
            Profile::Faults => "load.worker",
            Profile::SlowConsumer(_) => "load.slow-consumer",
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
        let connector = match fresh.driver() {
            Ok(connector) => connector,
            Err(error) => return setup_failure(emitter, platform, &error, "base fraîche"),
        };
        let pool = Pool::new(connector, fresh.timer(), self.concurrency, ACQUIRE_TIMEOUT);
        if let Err(error) = rt.block_on(setup(&pool, platform, self)) {
            return setup_failure(emitter, platform, &error, "tables slot et corpus");
        }
        match driver {
            Driver::Doctrust => {
                let access = Dbal::new(&pool, platform, F::opened);
                self.lots(rt, &access, platform, emitter)?;
            }
            Driver::Sqlx => {
                drop(pool);
                let size = u32::try_from(self.concurrency.get()).expect("au plus quatre sessions");
                with_direct(rt, fresh, size, platform, emitter, |direct, emitter| {
                    self.lots(rt, direct, platform, emitter)
                })?;
            }
        }

        let after = Phase::Run(self.requests);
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
        let observed = match rt.block_on(read_slots(&reader, platform)) {
            Ok(slots) => slots,
            Err(Stop::Shape(reason)) => {
                return Err(Failure::Stopped(format!("relecture : {reason}")))
            }
            Err(Stop::Db(error)) => {
                emitter.emit(after, "error", observe::error_data(platform, &error))?;
                return Err(Failure::Stopped(format!("relecture : {error}")));
            }
        };
        emitter.emit(
            after,
            "db_state",
            json!({"state": {"slot": observed.to_json()}}),
        )?;
        let expected = self.expected_slots();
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

impl Worker {
    /// Section mesurée : les lots, émis dans leur ordre, la durée de la charge et l'état
    /// du pool.
    fn lots<A: Access, W: Write>(
        &self,
        rt: &Runtime,
        access: &A,
        platform: Platform,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let sql = Sql::new(platform);
        let begun = Instant::now();
        let (outcomes, peak) = rt.block_on(drive(self, access, &sql, emitter.observer()));
        let elapsed = begun.elapsed();
        for (index, mut outcome) in (0..).zip(outcomes) {
            let step = Phase::Run(index);
            for error in &outcome.errors {
                emitter.emit(step, "error", observe::error_data(platform, error))?;
            }
            emitter.emit(step, "lot", outcome.lot.to_json())?;
            if let Some(first_row) = outcome.first_row {
                emitter.emit(
                    step,
                    "measure",
                    json!({"scope": "first_row", "elapsed_us": micros(first_row)}),
                )?;
            }
            emitter.emit(
                step,
                "measure",
                json!({"scope": "lot", "elapsed_us": micros(outcome.elapsed)}),
            )?;
            emitter.emit(
                step,
                "measure",
                json!({"scope": "lag", "elapsed_us": micros(outcome.lag)}),
            )?;
            emitter.emit_sample(step, outcome.sample.take())?;
            if let Some(reason) = self.verdict(index + 1, &outcome) {
                return Err(Failure::Stopped(reason));
            }
        }

        let after = Phase::Run(self.requests);
        emitter.emit(
            after,
            "measure",
            json!({"scope": "run", "elapsed_us": micros(elapsed)}),
        )?;
        let size = self.concurrency.get();
        let PoolState { open, idle, opened } = rt.block_on(access.state());
        emitter.emit(
            after,
            "pool",
            json!({"size": size, "open": open, "idle": idle, "peak": peak, "opened": opened}),
        )?;
        if let Some(reason) = pool_verdict(size, open, idle, peak, opened) {
            return Err(Failure::Stopped(reason));
        }
        Ok(())
    }
}

/// Libellé de la ligne `id` du corpus.
fn corpus_label(id: u64) -> String {
    format!("item-{id}")
}

async fn setup<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
    worker: &Worker,
) -> Result<(), DbError> {
    let mut lease = pool.acquire().await?;
    for sql in CREATE {
        lease.exec(Query::new(platform, sql)).await?;
    }
    insert(
        &mut lease,
        platform,
        "slot (id, hits)",
        2,
        worker.keys,
        |id| vec![int(id), int(0)],
    )
    .await?;
    insert(
        &mut lease,
        platform,
        "corpus (id, label)",
        2,
        worker.corpus,
        |id| vec![int(id), Value::from(corpus_label(id))],
    )
    .await
}

/// Lance les lots à leur instant (`Worker::offset`), au plus `concurrency` en même
/// temps, et rend leurs fins dans l'ordre des lots avec le nombre de lots simultanés au
/// plus. Un lot en retard part dès qu'une place se libère. Sous `observer`, chaque lot
/// est échantillonné à sa fin, avec les lots encore en vol et les sessions prêtées.
async fn drive<A: Access>(
    worker: &Worker,
    access: &A,
    sql: &Sql,
    observer: Option<Observer>,
) -> (Vec<Outcome>, usize) {
    let total = usize::try_from(worker.requests).expect("au plus 10^6 lots");
    let width = worker.concurrency.get();
    let mut outcomes: Vec<Option<Outcome>> = (0..total).map(|_| None).collect();
    let mut in_flight: InFlight<'_> = Vec::new();
    let start = tokio::time::Instant::now();
    let mut tick = Box::pin(tokio::time::sleep_until(start));
    let (mut next, mut peak) = (0_usize, 0_usize);
    poll_fn(|context| loop {
        let mut progressed = false;
        while next < total && in_flight.len() < width && tick.as_mut().poll(context).is_ready() {
            let n = next as u64 + 1;
            let lag = tokio::time::Instant::now().saturating_duration_since(tick.deadline());
            in_flight.push((next, Box::pin(run_lot(worker, access, sql, n, lag))));
            next += 1;
            peak = peak.max(in_flight.len());
            tick.as_mut().reset(start + worker.offset(next as u64));
            progressed = true;
        }
        let mut index = 0;
        while index < in_flight.len() {
            if let Poll::Ready(mut outcome) = in_flight[index].1.as_mut().poll(context) {
                let (lot, _) = in_flight.swap_remove(index);
                outcome.sample = observer.map(|o| o.sample(in_flight.len(), access.leased()));
                outcomes[lot] = Some(outcome);
                progressed = true;
            } else {
                index += 1;
            }
        }
        if next == total && in_flight.is_empty() {
            return Poll::Ready(());
        }
        if !progressed {
            return Poll::Pending;
        }
    })
    .await;
    let outcomes = outcomes
        .into_iter()
        .map(|outcome| outcome.expect("lot achevé"))
        .collect();
    (outcomes, peak)
}

/// Lot `n` : écriture, lecture, et un nouvel emprunt après chaque échec.
async fn run_lot<A: Access>(
    worker: &Worker,
    access: &A,
    sql: &Sql,
    n: u64,
    lag: Duration,
) -> Outcome {
    let begun = Instant::now();
    let plan = worker.lot(n);
    let mut errors = Vec::new();
    let mut problem = None;
    let mut lot = Lot {
        write: "committed",
        read: "failed",
        rows: 0,
        digest: FNV_OFFSET,
        recovered: 0,
    };
    let mut stopped = |stop: Stop, errors: &mut Vec<DbError>| match stop {
        Stop::Db(error) => errors.push(error),
        Stop::Shape(reason) => {
            problem.get_or_insert(reason);
        }
    };
    if let Err(error) = write(access, sql, &plan).await {
        lot.write = unit_outcome(&error);
        errors.push(error);
    }
    if lot.write != "committed" {
        match probe(access, worker.corpus).await {
            Ok(()) => lot.recovered += 1,
            Err(stop) => stopped(stop, &mut errors),
        }
    }
    let mut first_row = None;
    if let Err(stop) = read(access, sql, &plan, worker.delay(), &mut lot, &mut first_row).await {
        stopped(stop, &mut errors);
    }
    if lot.read != "complete" {
        match probe(access, worker.corpus).await {
            Ok(()) => lot.recovered += 1,
            Err(stop) => stopped(stop, &mut errors),
        }
    }
    Outcome {
        lot,
        errors,
        problem,
        first_row,
        elapsed: begun.elapsed(),
        lag,
        sample: None,
    }
}

/// Incrémente les deux clés du lot dans une transaction ; tous les vingt lots, insère
/// ensuite une clé existante, que la clé primaire refuse. En échec, l'unité est annulée.
async fn write<A: Access>(access: &A, sql: &Sql, plan: &LotPlan) -> Result<(), DbError> {
    let mut lease = access.acquire().await?;
    let mut transaction = lease.begin().await?;
    let mut statements: Vec<(&str, Vec<Value>)> = plan
        .keys
        .iter()
        .map(|&key| (sql.update.as_str(), vec![int(key)]))
        .collect();
    if plan.violation {
        statements.push((sql.insert.as_str(), vec![int(plan.keys[0]), int(0)]));
    }
    for (statement, params) in statements {
        if let Err(error) = transaction.exec(statement, params).await {
            return Err(transaction.rollback_after(error).await);
        }
    }
    transaction.commit().await
}

/// Lit la tranche du lot dans `lot` ; l'abandonne après 5 lignes si le lot l'exige, et
/// vérifie alors que le pilote signale la session à remettre en état. `first_row` reçoit
/// le temps écoulé du début de la lecture, emprunt compris, à sa première ligne, relevé
/// avant l'attente du consommateur lent.
async fn read<A: Access>(
    access: &A,
    sql: &Sql,
    plan: &LotPlan,
    delay: Option<Duration>,
    lot: &mut Lot,
    first_row: &mut Option<Duration>,
) -> Result<(), Stop> {
    // Horloge de Tokio, la même que std hors des tests à horloge virtuelle.
    let begun = tokio::time::Instant::now();
    let mut lease = access.acquire().await?;
    {
        let params = vec![int(plan.after), int(SLICE)];
        let started = tokio::time::Instant::now();
        let mut result = lease.query(&sql.slice, params).await?;
        while !(plan.abandon && lot.rows == ABANDON_AFTER) {
            let Some(pushed) = result.next(|cells| lot.push(cells)).await? else {
                break;
            };
            pushed?;
            if first_row.is_none() {
                *first_row = Some(begun.elapsed());
            }
            if let Some(delay) = delay {
                tokio::time::sleep_until(started + paced(delay, lot.rows)).await;
            }
        }
    }
    if plan.abandon {
        if lease.needs_reset() == Some(false) {
            return Err(Stop::Shape(
                "flux abandonné sans session à remettre en état".to_owned(),
            ));
        }
        lot.read = "abandoned";
    } else {
        lot.read = "complete";
    }
    Ok(())
}

/// Nouvel emprunt après un échec : la session rendue est remise en état et compte le
/// corpus.
async fn probe<A: Access>(access: &A, corpus: u64) -> Result<(), Stop> {
    let mut lease = access.acquire().await?;
    if lease.needs_reset() == Some(true) {
        return Err(Stop::Shape(
            "nouvel emprunt : session prêtée sans remise en état".to_owned(),
        ));
    }
    let mut result = lease.query(COUNT, Vec::new()).await?;
    let mut counts = Vec::new();
    while let Some(count) = result
        .next(|cells| match cells {
            [Cell::Int(count)] => Some(*count),
            _ => None,
        })
        .await?
    {
        counts.push(count);
    }
    match counts.as_slice() {
        [Some(count)] if u64::try_from(*count) == Ok(corpus) => Ok(()),
        _ => Err(Stop::Shape(format!(
            "nouvel emprunt : compte du corpus faux ({} ligne(s) rendue(s))",
            counts.len()
        ))),
    }
}

async fn read_slots<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
) -> Result<Slots, Stop> {
    let mut lease = pool.acquire().await?;
    let mut result = lease.query(Query::new(platform, READ_SLOTS)).await?;
    let mut slots = Slots::default();
    while let Some(row) = result.fetchNumeric().await? {
        match row.values() {
            [Value::Integer(id), Value::Integer(hits)] if *id > 0 && *hits >= 0 => {
                slots.push(id.unsigned_abs(), hits.unsigned_abs())
            }
            values => {
                return Err(Stop::Shape(format!(
                    "ligne de slot inattendue : {} valeur(s)",
                    values.len()
                )))
            }
        }
    }
    Ok(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doctrust_dbal::Operation;

    fn worker(requests: u64, keys: u64, corpus: u64) -> Worker {
        Worker::new(requests, 4, 1_000, keys, corpus, Profile::Faults).expect("worker")
    }

    #[test]
    fn faults_follow_their_rhythm_and_slow_consumers_have_none() {
        let faulty = worker(2_000, 16, 500);
        let violations = (1..=2_000).filter(|&n| faulty.lot(n).violation).count();
        let abandons = (1..=2_000).filter(|&n| faulty.lot(n).abandon).count();
        assert_eq!((violations, abandons), (100, 80));
        assert!(faulty.lot(20).violation && !faulty.lot(20).abandon);
        assert!(faulty.lot(25).abandon && !faulty.lot(25).violation);
        assert!(faulty.lot(100).violation && faulty.lot(100).abandon);
        let slow = Worker::new(
            2_000,
            4,
            1_000,
            16,
            500,
            Profile::SlowConsumer(Duration::from_micros(50)),
        )
        .expect("worker");
        assert!((1..=2_000).all(|n| !slow.lot(n).violation && !slow.lot(n).abandon));
        assert_eq!(slow.case(), "load.slow-consumer");
        assert_eq!(faulty.case(), "load.worker");
    }

    #[test]
    fn each_lot_writes_two_ordered_keys_and_reads_a_full_slice() {
        for keys in [2, 3, 7, 16] {
            let worker = worker(500, keys, SLICE);
            for n in 1..=500 {
                let plan = worker.lot(n);
                let [low, high] = plan.keys;
                assert!(
                    1 <= low && low < high && high <= keys,
                    "{keys} clés, lot {n} : {plan:?}"
                );
                assert_eq!(plan.after, 0, "corpus d'une seule tranche");
            }
        }
        let worker = worker(500, 16, 200);
        for n in 1..=500 {
            let plan = worker.lot(n);
            assert!(plan.after + SLICE <= 200, "lot {n} : {plan:?}");
        }
        assert_eq!(worker.lot(1).after, 0);
        assert_eq!(worker.lot(2).after, 37);
        assert_eq!(worker.lot(5).after, 148 % 137);
    }

    #[test]
    fn the_expected_lot_reads_its_slice_and_counts_its_recoveries() {
        let worker = worker(100, 4, 200);
        let lot = worker.expected_lot(100);
        assert_eq!(
            (lot.write, lot.read, lot.rows, lot.recovered),
            ("rolled_back", "abandoned", 5, 2)
        );
        let after = worker.lot(100).after;
        let mut digest = FNV_OFFSET;
        for id in after + 1..=after + 5 {
            digest = fnv1a(digest, format!("{id}\titem-{id}\n").as_bytes());
        }
        assert_eq!(lot.digest, digest);
        let lot = worker.expected_lot(1);
        assert_eq!(
            (lot.write, lot.read, lot.rows, lot.recovered),
            ("committed", "complete", SLICE, 0)
        );
    }

    #[test]
    fn the_expected_slots_count_only_the_committed_lots() {
        let worker = worker(40, 3, SLICE);
        let mut hits = [0_u64; 3];
        for n in (1..=40_u64).filter(|n| !n.is_multiple_of(20)) {
            for key in worker.lot(n).keys {
                hits[key as usize - 1] += 1;
            }
        }
        let mut slots = Slots::default();
        for (id, count) in (1..).zip(hits) {
            slots.push(id, count);
        }
        assert_eq!(worker.expected_slots(), slots);
        assert_eq!(slots.hits, 2 * 38);
    }

    #[test]
    fn lots_start_at_the_fixed_rate_without_drift() {
        let worker = Worker::new(10, 1, 3, 2, SLICE, Profile::Faults).expect("worker");
        assert_eq!(worker.offset(0), Duration::ZERO);
        assert_eq!(worker.offset(1), Duration::from_nanos(333_333_333));
        assert_eq!(worker.offset(3), Duration::from_secs(1));
        assert_eq!(worker.offset(3_000), Duration::from_secs(1_000));
    }

    #[test]
    fn a_worker_out_of_bounds_is_refused() {
        let slow = Profile::SlowConsumer(Duration::from_micros(10));
        assert!(Worker::new(1, 1, 1, 2, SLICE, Profile::Faults).is_ok());
        assert!(Worker::new(COUNT_MAX, 4, COUNT_MAX, COUNT_MAX, COUNT_MAX, slow).is_ok());
        for (requests, concurrency, rate, keys, corpus) in [
            (0, 1, 1, 2, SLICE),
            (1, 0, 1, 2, SLICE),
            (1, 5, 1, 2, SLICE),
            (1, 1, 0, 2, SLICE),
            (1, 1, 1, 1, SLICE),
            (1, 1, 1, 2, SLICE - 1),
            (COUNT_MAX + 1, 1, 1, 2, SLICE),
            (1, 1, COUNT_MAX + 1, 2, SLICE),
            (1, 1, 1, COUNT_MAX + 1, SLICE),
            (1, 1, 1, 2, COUNT_MAX + 1),
        ] {
            assert!(
                Worker::new(requests, concurrency, rate, keys, corpus, Profile::Faults).is_err(),
                "{requests} {concurrency} {rate} {keys} {corpus}"
            );
        }
        for delay in [Duration::ZERO, Duration::from_micros(DELAY_MAX_US + 1)] {
            assert!(Worker::new(1, 1, 1, 2, SLICE, Profile::SlowConsumer(delay)).is_err());
        }
    }

    #[test]
    fn a_lot_unlike_its_expectation_stops_the_load() {
        let worker = worker(40, 4, SLICE);
        let outcome = |n: u64, errors: Vec<DbError>| Outcome {
            lot: worker.expected_lot(n),
            errors,
            problem: None,
            first_row: None,
            elapsed: Duration::ZERO,
            lag: Duration::ZERO,
            sample: None,
        };
        let refused = || DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation);
        assert_eq!(worker.verdict(1, &outcome(1, vec![])), None);
        assert_eq!(worker.verdict(20, &outcome(20, vec![refused()])), None);
        let missing = worker
            .verdict(20, &outcome(20, vec![]))
            .expect("erreur attendue");
        assert!(
            missing.starts_with("lot 20 : erreurs inattendues"),
            "{missing}"
        );
        let extra = worker
            .verdict(1, &outcome(1, vec![refused()]))
            .expect("erreur en trop");
        assert!(extra.starts_with("lot 1 : erreurs inattendues"), "{extra}");
        let lost = DbError::new(Operation::Execute, DbErrorKind::ConnectionLost);
        assert!(worker.verdict(20, &outcome(20, vec![lost])).is_some());
        let mut wrong = outcome(1, vec![]);
        wrong.lot.recovered = 1;
        let reason = worker.verdict(1, &wrong).expect("lot faux");
        assert!(reason.starts_with("lot 1 faux"), "{reason}");
        let mut checked = outcome(1, vec![]);
        checked.problem = Some("flux abandonné sans session à remettre en état".to_owned());
        assert_eq!(
            worker.verdict(1, &checked).as_deref(),
            Some("lot 1 : flux abandonné sans session à remettre en état")
        );
    }

    #[test]
    fn the_pool_must_have_every_session_back() {
        assert_eq!(pool_verdict(4, 4, 4, 4, 4), None);
        assert_eq!(pool_verdict(4, 1, 1, 1, 1), None);
        assert!(
            pool_verdict(4, 4, 3, 4, 4).is_some(),
            "une session non rendue"
        );
        assert!(
            pool_verdict(4, 5, 5, 4, 5).is_some(),
            "plus de sessions que la taille"
        );
        assert!(
            pool_verdict(4, 4, 4, 5, 4).is_some(),
            "plus de lots que la taille"
        );
        assert!(pool_verdict(4, 4, 4, 0, 4).is_some(), "aucun lot");
        assert!(pool_verdict(4, 0, 0, 1, 0).is_some(), "aucune session");
        assert!(
            pool_verdict(4, 2, 2, 2, 3).is_some(),
            "une session écartée et remplacée"
        );
    }

    #[test]
    fn paced_is_the_delay_times_the_row_number() {
        // Sans cumul d'arrondi : 64 lignes à 500 µs font 32 ms, pas 64 attentes d'1 ms.
        assert_eq!(
            paced(Duration::from_micros(500), SLICE),
            Duration::from_millis(32)
        );
        assert_eq!(paced(Duration::from_millis(1), 0), Duration::ZERO);
        assert_eq!(paced(Duration::MAX, 2), Duration::MAX);
    }

    /// Pool dont l'emprunt prend la durée donnée et dont la session rend sa tranche sans
    /// attendre : seuls l'emprunt et l'attente du consommateur lent font avancer l'horloge.
    struct ReadyAccess(Duration);
    struct ReadySession;
    struct ReadyRows(u64);
    struct NoTransaction;

    impl Access for ReadyAccess {
        type Lease<'a>
            = ReadySession
        where
            Self: 'a;

        async fn acquire(&self) -> Result<Self::Lease<'_>, DbError> {
            tokio::time::sleep(self.0).await;
            Ok(ReadySession)
        }

        async fn state(&self) -> PoolState {
            unreachable!("la lecture ne consulte pas le pool")
        }

        fn leased(&self) -> usize {
            unreachable!("la lecture ne consulte pas le pool")
        }
    }

    impl Session for ReadySession {
        type Transaction<'a>
            = NoTransaction
        where
            Self: 'a;
        type Rows<'a>
            = ReadyRows
        where
            Self: 'a;

        async fn begin(&mut self) -> Result<Self::Transaction<'_>, DbError> {
            unreachable!("la lecture n'ouvre pas de transaction")
        }

        async fn query(
            &mut self,
            _sql: &str,
            _params: Vec<Value>,
        ) -> Result<Self::Rows<'_>, DbError> {
            Ok(ReadyRows(SLICE))
        }

        fn needs_reset(&self) -> Option<bool> {
            Some(false)
        }
    }

    impl Transaction for NoTransaction {
        async fn exec(&mut self, _sql: &str, _params: Vec<Value>) -> Result<u64, DbError> {
            unreachable!("la lecture n'écrit pas")
        }

        async fn commit(self) -> Result<(), DbError> {
            unreachable!("la lecture n'ouvre pas de transaction")
        }

        async fn rollback_after(self, error: DbError) -> DbError {
            error
        }
    }

    impl Rows for ReadyRows {
        async fn next<O>(&mut self, row: impl FnOnce(&[Cell<'_>]) -> O) -> Result<Option<O>, Stop> {
            if self.0 == 0 {
                return Ok(None);
            }
            self.0 -= 1;
            Ok(Some(row(&[Cell::Int(1), Cell::Text("ligne")])))
        }

        async fn all(
            self,
            _bound: usize,
            _row: impl FnMut(&[Cell<'_>]) -> Result<(), String>,
        ) -> Result<u64, Stop> {
            unreachable!("le consommateur lent lit en flux")
        }
    }

    #[test]
    fn a_slow_consumer_reads_its_slice_on_absolute_deadlines() {
        // Horloge virtuelle : la durée ne dépend ni de la machine ni du tic de l'horloge
        // système. Tokio arrondit chaque échéance au tic de 1 ms suivant, compté depuis le
        // démarrage du runtime ; l'horloge en pause part d'un tic. Une attente relative de
        // 500 µs par ligne ferait donc 64 ms, des échéances absolues 500 µs × SLICE = 32 ms,
        // après l'emprunt d'un tic entier (1 ms).
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .expect("runtime");
        let plan = LotPlan {
            keys: [1, 2],
            violation: false,
            after: 0,
            abandon: false,
        };
        let mut lot = Lot {
            write: "committed",
            read: "failed",
            rows: 0,
            digest: FNV_OFFSET,
            recovered: 0,
        };
        let sql = Sql::new(Platform::Sqlite);
        let delay = Some(Duration::from_micros(500));
        let acquire = Duration::from_millis(1);
        let mut first_row = None;
        let (outcome, elapsed) = rt.block_on(async {
            let started = tokio::time::Instant::now();
            let access = ReadyAccess(acquire);
            let outcome = read(&access, &sql, &plan, delay, &mut lot, &mut first_row).await;
            (outcome, started.elapsed())
        });
        outcome.expect("lecture");
        assert_eq!((lot.read, lot.rows), ("complete", SLICE));
        assert_eq!(elapsed, acquire + Duration::from_micros(500 * SLICE));
        // La première ligne est relevée à son arrivée, emprunt compris, avant l'attente du
        // consommateur.
        assert_eq!(first_row, Some(acquire));
    }

    #[test]
    fn the_sql_differs_by_its_markers_only() {
        let sqlite = Sql::new(Platform::Sqlite);
        let postgres = Sql::new(Platform::Postgres);
        assert_eq!(
            sqlite.update,
            "UPDATE slot SET hits = hits + 1 WHERE id = ?"
        );
        assert_eq!(
            postgres.insert,
            "INSERT INTO slot (id, hits) VALUES ($1, $2)"
        );
        assert_eq!(
            postgres.slice.replace("$1", "?").replace("$2", "?"),
            sqlite.slice
        );
    }
}
