//! Scénario `reads` (docs/reference-php-et-memoire.md § X1.3 point 2) : page de racines,
//! export incrémental par clé et jointure parent-enfant, avec leurs compteurs.
//!
//! - **Initialisation**, hors section mesurée : tables
//!   `root (id BIGINT PRIMARY KEY, label TEXT NOT NULL)` et
//!   `child (id BIGINT PRIMARY KEY, root_id BIGINT NOT NULL REFERENCES root (id), label TEXT NOT NULL)`,
//!   index `child_root (root_id)`. La racine `r`, de 1 à `--roots`, porte `root-<r>` ;
//!   ses `--fanout` enfants ont les identifiants `(r - 1) × fanout + 1` à `r × fanout` et
//!   le libellé `child-<id>`. Écriture par instructions de 100 lignes, 1 000 lignes par
//!   transaction.
//! - **Section mesurée** : une lecture par étape, sur une session empruntée au pool,
//!   avec le même SQL sur les deux moteurs (seuls les marqueurs diffèrent) :
//!   - étape 0, `page` : 100 racines par clé, après la racine `(roots − 100) / 2` (0 s'il
//!     y en a 100 ou moins) ;
//!   - étape 1, `export` : toutes les racines, par paquets de `--chunk` lus par clé
//!     (`id >` la dernière clé lue), jusqu'au premier paquet incomplet, éventuellement
//!     vide ;
//!   - étape 2, `join` : les racines de la page jointes à leurs enfants, dans l'ordre
//!     (racine, enfant).
//! - **Mode** : `stream` consomme chaque ligne par `fetchNumeric` ; `buffered` garde chaque
//!   résultat complet par `fetchAllNumeric`, borné aux lignes attendues. Ce second mode est
//!   un témoin diagnostique, jamais présenté comme un flux : l'événement le nomme.
//! - **Vérification**, hors section mesurée : chaque lecture est comparée à son attente,
//!   calculée sans base (code 1 sinon).
//!
//! Compteurs, relevés au niveau de l'API publique (les pilotes n'en exposent pas, et le
//! contrat public reste inchangé) : SQL émis (textes distincts, dans l'ordre), allers-
//! retours (une instruction envoyée par `query`, la préparation interne du pilote n'est
//! pas vue), lignes et octets des valeurs consommées (8 par entier, longueur UTF-8 d'un
//! texte), empreinte FNV-1a 64 bits des lignes `"<v1>\t<v2>…\n"`.
//!
//! Événements par étape : `read`, `error` si la lecture échoue, `measure`
//! (`scope: first_row`, du début de la lecture, emprunt compris, à sa première ligne
//! consommée, si elle en a lu une), `measure` (`scope: query`, de même origine). À
//! l'étape qui suit : `measure` (`scope: run`, somme des durées des lectures).

use crate::access::{cells, Access, Cell, Dbal, Driver, Rows, Session};
use crate::entries::{fnv1a, FNV_OFFSET};
use crate::events::{Emitter, Phase};
use crate::fresh::Fresh;
use crate::harness::{micros, setup_failure, with_direct, Load, ACQUIRE_TIMEOUT};
use crate::observe;
use crate::Failure;
use doctrust_dbal::pool::{Connector, Lease, Pool, Timer};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{DbError, Platform, Value};
use serde_json::{json, Value as Json};
use std::io::Write;
use std::num::NonZeroUsize;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

/// Racines par page.
pub const PAGE: u64 = 100;

/// Lignes par instruction d'insertion, et par transaction, pendant l'initialisation.
const INSERT_ROWS: u64 = 100;
const SETUP_TRANSACTION_ROWS: u64 = 1_000;

const CREATE: [&str; 3] = [
    "CREATE TABLE root (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
    "CREATE TABLE child (id BIGINT PRIMARY KEY, root_id BIGINT NOT NULL REFERENCES root (id), \
     label TEXT NOT NULL)",
    "CREATE INDEX child_root ON child (root_id)",
];

/// Consommation d'un résultat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Ligne par ligne (`fetchNumeric`).
    Stream,
    /// Résultat complet gardé en mémoire (`fetchAllNumeric`) : témoin diagnostique.
    Buffered,
}

impl Mode {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "stream" => Some(Mode::Stream),
            "buffered" => Some(Mode::Buffered),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Stream => "stream",
            Mode::Buffered => "buffered",
        }
    }
}

/// Forme de la charge de lecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    roots: u64,
    fanout: u64,
    chunk: u64,
    mode: Mode,
}

impl Shape {
    /// Refuse une charge vide, un identifiant d'enfant hors des entiers signés de
    /// 64 bits et un paquet d'export vide.
    pub fn new(roots: u64, fanout: u64, chunk: u64, mode: Mode) -> Result<Self, String> {
        let max = i64::MAX.unsigned_abs();
        if roots == 0 || roots > max {
            return Err(format!("--roots : entre 1 et {max}, lu {roots}"));
        }
        if fanout == 0
            || roots
                .checked_mul(fanout)
                .is_none_or(|children| children > max)
        {
            return Err(format!(
                "--fanout : au moins 1, et --roots × --fanout au plus {max}, lu {fanout}"
            ));
        }
        if chunk == 0 || chunk > max {
            return Err(format!("--chunk : entre 1 et {max}, lu {chunk}"));
        }
        Ok(Self {
            roots,
            fanout,
            chunk,
            mode,
        })
    }

    /// Racines de la page : 100 au plus, centrées.
    pub fn page(&self) -> RangeInclusive<u64> {
        let after = self.roots.saturating_sub(PAGE) / 2;
        after + 1..=(after + PAGE).min(self.roots)
    }

    /// Enfants de la racine `root`.
    pub fn children(&self, root: u64) -> RangeInclusive<u64> {
        (root - 1) * self.fanout + 1..=root * self.fanout
    }

    /// Racine de l'enfant `child`.
    fn parent(&self, child: u64) -> u64 {
        (child - 1) / self.fanout + 1
    }

    /// Compteurs attendus de la lecture `read`, calculés sans base.
    pub fn expected(&self, read: Read, platform: Platform) -> Tally {
        let mut tally = Tally::default();
        let push = |tally: &mut Tally, values: Vec<Value>| {
            tally.row(&cells(&values).expect("valeurs entières et textuelles"));
        };
        match read {
            Read::Page => {
                tally.statement(&keyset_sql(platform));
                for id in self.page() {
                    push(&mut tally, root_row(id));
                }
            }
            Read::Export => {
                for _ in 0..=self.roots / self.chunk {
                    tally.statement(&keyset_sql(platform));
                }
                for id in 1..=self.roots {
                    push(&mut tally, root_row(id));
                }
            }
            Read::Join => {
                tally.statement(&join_sql(platform));
                for root in self.page() {
                    for child in self.children(root) {
                        let mut values = root_row(root);
                        values.extend([int(child), Value::from(child_label(child))]);
                        push(&mut tally, values);
                    }
                }
            }
        }
        tally
    }
}

/// Lecture de la section mesurée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    Page,
    Export,
    Join,
}

/// Lectures, dans l'ordre des étapes.
pub const READS: [Read; 3] = [Read::Page, Read::Export, Read::Join];

impl Read {
    pub fn name(self) -> &'static str {
        match self {
            Read::Page => "page",
            Read::Export => "export",
            Read::Join => "join",
        }
    }
}

/// Compteurs et empreinte d'une lecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tally {
    sql: Vec<String>,
    round_trips: u64,
    rows: u64,
    bytes: u64,
    digest: u64,
    /// Première colonne de la dernière ligne : clé de reprise de l'export.
    last_key: Option<i64>,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            sql: Vec::new(),
            round_trips: 0,
            rows: 0,
            bytes: 0,
            digest: FNV_OFFSET,
            last_key: None,
        }
    }
}

impl Tally {
    /// Compte une instruction envoyée ; son texte n'est relevé qu'une fois.
    fn statement(&mut self, sql: &str) {
        self.round_trips += 1;
        if !self.sql.iter().any(|seen| seen == sql) {
            self.sql.push(sql.to_owned());
        }
    }

    /// Compte une ligne consommée (entiers et textes).
    fn row(&mut self, cells: &[Cell<'_>]) {
        let mut line = String::new();
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                line.push('\t');
            }
            match cell {
                Cell::Int(number) => {
                    self.bytes += 8;
                    line.push_str(&number.to_string());
                }
                Cell::Text(text) => {
                    self.bytes += text.len() as u64;
                    line.push_str(text);
                }
            }
        }
        line.push('\n');
        self.rows += 1;
        self.digest = fnv1a(self.digest, line.as_bytes());
        self.last_key = match cells.first() {
            Some(Cell::Int(key)) => Some(*key),
            _ => None,
        };
    }

    pub fn to_json(&self, read: Read, mode: Mode) -> Json {
        json!({
            "query": read.name(),
            "mode": mode.as_str(),
            "sql": self.sql,
            "round_trips": self.round_trips,
            "rows": self.rows,
            "bytes": self.bytes,
            "digest": format!("fnv1a64:{:016x}", self.digest),
        })
    }
}

/// Charge de lecture de la forme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reads(pub Shape);

impl Load for Reads {
    fn case(&self) -> &'static str {
        "load.reads"
    }

    fn load<F: Fresh, W: Write>(
        &self,
        rt: &Runtime,
        platform: Platform,
        fresh: &F,
        driver: Driver,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let shape = &self.0;
        let connector = match fresh.driver() {
            Ok(connector) => connector,
            Err(error) => return setup_failure(emitter, platform, &error, "base fraîche"),
        };
        let pool = Pool::new(connector, fresh.timer(), NonZeroUsize::MIN, ACQUIRE_TIMEOUT);
        if let Err(error) = rt.block_on(setup(&pool, platform, shape)) {
            return setup_failure(emitter, platform, &error, "données de lecture");
        }
        match driver {
            Driver::Doctrust => {
                let access = Dbal::new(&pool, platform, F::opened);
                self.queries(rt, &access, platform, emitter)
            }
            Driver::Sqlx => {
                drop(pool);
                with_direct(rt, fresh, 1, platform, emitter, |direct, emitter| {
                    self.queries(rt, direct, platform, emitter)
                })
            }
        }
    }
}

impl Reads {
    /// Section mesurée : une lecture par étape, puis la durée de la charge.
    fn queries<A: Access, W: Write>(
        &self,
        rt: &Runtime,
        access: &A,
        platform: Platform,
        emitter: &mut Emitter<W>,
    ) -> Result<(), Failure> {
        let shape = &self.0;
        let mut total = Duration::ZERO;
        for (index, read) in (0u64..).zip(READS) {
            let step = Phase::Run(index);
            let begun = Instant::now();
            let mut first_row = None;
            let outcome = rt.block_on(perform(access, platform, shape, read, &mut first_row));
            let elapsed = begun.elapsed();
            total += elapsed;
            // Hors de la durée mesurée : la lecture est finie, et son bail aussi.
            let sample = emitter.sample(0, access.leased());
            let stop = match outcome {
                Ok(tally) => {
                    emitter.emit(step, "read", tally.to_json(read, shape.mode))?;
                    verdict(shape, read, platform, &tally)
                }
                Err(Stop::Db(error)) => {
                    emitter.emit(step, "error", observe::error_data(platform, &error))?;
                    Some(format!("lecture {} : {error}", read.name()))
                }
                Err(Stop::Shape(reason)) => Some(format!("lecture {} : {reason}", read.name())),
            };
            if let Some(at) = first_row {
                emitter.emit(
                    step,
                    "measure",
                    json!({"scope": "first_row", "elapsed_us": micros(at.duration_since(begun))}),
                )?;
            }
            emitter.emit(
                step,
                "measure",
                json!({"scope": "query", "elapsed_us": micros(elapsed)}),
            )?;
            emitter.emit_sample(step, sample)?;
            if let Some(reason) = stop {
                return Err(Failure::Stopped(reason));
            }
        }
        emitter.emit(
            Phase::Run(READS.len() as u64),
            "measure",
            json!({"scope": "run", "elapsed_us": micros(total)}),
        )?;
        Ok(())
    }
}

/// Raison d'arrêter la charge si la lecture `read` a observé autre chose que son attente.
fn verdict(shape: &Shape, read: Read, platform: Platform, observed: &Tally) -> Option<String> {
    let expected = shape.expected(read, platform);
    (*observed != expected).then(|| {
        format!(
            "lecture {} fausse : attendu {}, observé {}",
            read.name(),
            expected.to_json(read, shape.mode),
            observed.to_json(read, shape.mode)
        )
    })
}

/// Clé de reprise de l'export après un paquet plein : la dernière clé lue, qui doit
/// avancer. Sans cette garde, un paramètre mal lié rendrait toujours le même paquet plein
/// et l'export ne finirait pas.
fn resume_after(after: i64, last_key: Option<i64>) -> Result<i64, String> {
    match last_key {
        Some(key) if key > after => Ok(key),
        Some(key) => Err(format!(
            "export : clé {key} lue après la clé {after}, sans avancer"
        )),
        None => Err("export : paquet plein sans clé".to_owned()),
    }
}

/// Arrêt d'une lecture : erreur du DBAL, ou ligne de forme inattendue (raison sans valeur liée).
#[derive(Debug)]
pub enum Stop {
    Db(DbError),
    Shape(String),
}

impl From<DbError> for Stop {
    fn from(error: DbError) -> Self {
        Stop::Db(error)
    }
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Stop::Shape(reason)
    }
}

pub fn int(value: u64) -> Value {
    Value::from(i64::try_from(value).expect("entier borné par Shape::new et Worker::new"))
}

fn root_label(id: u64) -> String {
    format!("root-{id}")
}

fn child_label(id: u64) -> String {
    format!("child-{id}")
}

fn root_row(id: u64) -> Vec<Value> {
    vec![int(id), Value::from(root_label(id))]
}

/// Marqueur du paramètre `position` (à partir de 1).
pub fn marker(platform: Platform, position: usize) -> String {
    match platform {
        Platform::Sqlite => "?".to_owned(),
        Platform::Postgres => format!("${position}"),
    }
}

/// Paquet de racines par clé : `id` au-delà de la clé donnée, `LIMIT` donné.
pub fn keyset_sql(platform: Platform) -> String {
    format!(
        "SELECT id, label FROM root WHERE id > {} ORDER BY id LIMIT {}",
        marker(platform, 1),
        marker(platform, 2)
    )
}

/// Racines d'un intervalle de clés jointes à leurs enfants.
pub fn join_sql(platform: Platform) -> String {
    format!(
        "SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id \
         WHERE r.id > {} AND r.id <= {} ORDER BY r.id, c.id",
        marker(platform, 1),
        marker(platform, 2)
    )
}

/// `INSERT` de `rows` lignes de `width` valeurs dans `target`.
fn insert_sql(platform: Platform, target: &str, width: usize, rows: usize) -> String {
    let tuples: Vec<String> = (0..rows)
        .map(|row| {
            let values: Vec<String> = (1..=width)
                .map(|column| marker(platform, row * width + column))
                .collect();
            format!("({})", values.join(", "))
        })
        .collect();
    format!("INSERT INTO {target} VALUES {}", tuples.join(", "))
}

async fn setup<C: Connector, T: Timer>(
    pool: &Pool<C, T>,
    platform: Platform,
    shape: &Shape,
) -> Result<(), DbError> {
    let mut lease = pool.acquire().await?;
    for sql in CREATE {
        lease.exec(Query::new(platform, sql)).await?;
    }
    insert(
        &mut lease,
        platform,
        "root (id, label)",
        2,
        shape.roots,
        root_row,
    )
    .await?;
    insert(
        &mut lease,
        platform,
        "child (id, root_id, label)",
        3,
        shape.roots * shape.fanout,
        |child| {
            vec![
                int(child),
                int(shape.parent(child)),
                Value::from(child_label(child)),
            ]
        },
    )
    .await
}

/// Écrit les lignes 1 à `count` de `target`, produites par `values`, en transactions de
/// 1 000 lignes et instructions de 100 lignes.
pub async fn insert<C: Connector, T: Timer>(
    lease: &mut Lease<'_, C, T>,
    platform: Platform,
    target: &str,
    width: usize,
    count: u64,
    values: impl Fn(u64) -> Vec<Value>,
) -> Result<(), DbError> {
    let mut first = 1;
    while first <= count {
        let last = (first + SETUP_TRANSACTION_ROWS - 1).min(count);
        let mut transaction = lease.begin(platform).await?;
        let mut start = first;
        while start <= last {
            let end = (start + INSERT_ROWS - 1).min(last);
            let rows = usize::try_from(end - start + 1).expect("au plus 100 lignes");
            let query = Query::new(platform, insert_sql(platform, target, width, rows))
                .with_params((start..=end).flat_map(&values).collect());
            if let Err(error) = transaction.exec(query).await {
                return Err(transaction.rollback_after(error).await);
            }
            start = end + 1;
        }
        transaction.commit().await?;
        first = last + 1;
    }
    Ok(())
}

/// Exécute la lecture `read` et rend ses compteurs ; `first_row` reçoit l'instant de sa
/// première ligne consommée.
async fn perform<A: Access>(
    access: &A,
    platform: Platform,
    shape: &Shape,
    read: Read,
    first_row: &mut Option<Instant>,
) -> Result<Tally, Stop> {
    let mut lease = access.acquire().await?;
    let mut tally = Tally::default();
    let mode = shape.mode;
    match read {
        Read::Page => {
            let page = shape.page();
            let params = vec![int(page.start() - 1), int(PAGE)];
            fetch(
                &mut lease,
                &mut tally,
                &keyset_sql(platform),
                params,
                mode,
                PAGE,
                first_row,
            )
            .await?;
        }
        Read::Export => {
            let sql = keyset_sql(platform);
            let mut after = 0;
            loop {
                let params = vec![Value::from(after), int(shape.chunk)];
                let rows = fetch(
                    &mut lease,
                    &mut tally,
                    &sql,
                    params,
                    mode,
                    shape.chunk,
                    first_row,
                )
                .await?;
                if rows < shape.chunk {
                    break;
                }
                after = resume_after(after, tally.last_key)?;
            }
        }
        Read::Join => {
            let page = shape.page();
            let params = vec![int(page.start() - 1), int(*page.end())];
            let bound = (page.end() - page.start() + 1) * shape.fanout;
            fetch(
                &mut lease,
                &mut tally,
                &join_sql(platform),
                params,
                mode,
                bound,
                first_row,
            )
            .await?;
        }
    }
    Ok(tally)
}

/// Envoie une instruction et consomme son résultat selon `mode` ; rend ses lignes.
/// `bound` borne la lecture complète du mode `buffered`. `first_row` reçoit l'instant de
/// la première ligne consommée, s'il est encore vide : en `buffered`, celle-ci n'arrive
/// qu'une fois le résultat gardé.
async fn fetch<S: Session>(
    lease: &mut S,
    tally: &mut Tally,
    sql: &str,
    params: Vec<Value>,
    mode: Mode,
    bound: u64,
    first_row: &mut Option<Instant>,
) -> Result<u64, Stop> {
    tally.statement(sql);
    let mut result = lease.query(sql, params).await?;
    let mut consume = |cells: &[Cell<'_>]| {
        if first_row.is_none() {
            *first_row = Some(Instant::now());
        }
        tally.row(cells);
    };
    match mode {
        Mode::Stream => {
            let mut rows = 0;
            while result.next(&mut consume).await?.is_some() {
                rows += 1;
            }
            Ok(rows)
        }
        Mode::Buffered => {
            let bound = usize::try_from(bound).unwrap_or(usize::MAX);
            result
                .all(bound, |cells| {
                    consume(cells);
                    Ok(())
                })
                .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(roots: u64, fanout: u64, chunk: u64) -> Shape {
        Shape::new(roots, fanout, chunk, Mode::Stream).expect("forme")
    }

    #[test]
    fn a_shape_out_of_bounds_is_refused() {
        let max = i64::MAX.unsigned_abs();
        assert!(Shape::new(0, 1, 1, Mode::Stream).is_err());
        assert!(Shape::new(max + 1, 1, 1, Mode::Stream).is_err());
        assert!(Shape::new(1, 0, 1, Mode::Stream).is_err());
        assert!(Shape::new(2, max / 2 + 1, 1, Mode::Stream).is_err());
        assert!(Shape::new(u64::MAX, u64::MAX, 1, Mode::Stream).is_err());
        assert!(Shape::new(1, 1, 0, Mode::Stream).is_err());
        assert!(Shape::new(1, 1, max + 1, Mode::Stream).is_err());
        assert!(Shape::new(2, max / 2, max, Mode::Buffered).is_ok());
        assert_eq!(Mode::parse("buffered"), Some(Mode::Buffered));
        assert_eq!(Mode::parse("stream"), Some(Mode::Stream));
        assert_eq!(Mode::parse("memory"), None);
    }

    #[test]
    fn the_page_is_centred_and_holds_at_most_one_hundred_roots() {
        assert_eq!(shape(1_000, 1, 1).page(), 451..=550);
        assert_eq!(shape(1_001, 1, 1).page(), 451..=550);
        assert_eq!(shape(101, 1, 1).page(), 1..=100);
        assert_eq!(shape(100, 1, 1).page(), 1..=100);
        assert_eq!(shape(42, 1, 1).page(), 1..=42);
    }

    #[test]
    fn children_belong_to_their_root() {
        let shape = shape(10, 3, 1);
        assert_eq!(shape.children(1), 1..=3);
        assert_eq!(shape.children(10), 28..=30);
        for root in 1..=10 {
            assert!(shape
                .children(root)
                .all(|child| shape.parent(child) == root));
        }
    }

    #[test]
    fn the_sql_differs_between_engines_by_its_markers_only() {
        assert_eq!(
            keyset_sql(Platform::Sqlite),
            "SELECT id, label FROM root WHERE id > ? ORDER BY id LIMIT ?"
        );
        assert_eq!(
            keyset_sql(Platform::Postgres),
            "SELECT id, label FROM root WHERE id > $1 ORDER BY id LIMIT $2"
        );
        assert_eq!(
            join_sql(Platform::Postgres),
            "SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id \
             WHERE r.id > $1 AND r.id <= $2 ORDER BY r.id, c.id"
        );
        assert_eq!(
            join_sql(Platform::Sqlite).replace('?', "$"),
            join_sql(Platform::Postgres)
                .replace("$1", "$")
                .replace("$2", "$")
        );
        assert_eq!(
            insert_sql(Platform::Postgres, "root (id, label)", 2, 2),
            "INSERT INTO root (id, label) VALUES ($1, $2), ($3, $4)"
        );
        assert_eq!(
            insert_sql(Platform::Sqlite, "child (id, root_id, label)", 3, 1),
            "INSERT INTO child (id, root_id, label) VALUES (?, ?, ?)"
        );
    }

    #[test]
    fn a_row_is_counted_in_bytes_and_digested() {
        let mut tally = Tally::default();
        tally.row(&cells(&root_row(1)).expect("ligne"));
        assert_eq!((tally.rows, tally.bytes, tally.last_key), (1, 14, Some(1)));
        assert_eq!(tally.digest, fnv1a(FNV_OFFSET, b"1\troot-1\n"));
        tally.statement("SELECT 1");
        tally.statement("SELECT 1");
        tally.statement("SELECT 2");
        assert_eq!(tally.round_trips, 3);
        assert_eq!(tally.sql, ["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn the_export_ends_on_its_first_incomplete_chunk() {
        let trips = |roots, chunk| {
            shape(roots, 1, chunk)
                .expected(Read::Export, Platform::Sqlite)
                .round_trips
        };
        // 500 + 500 + un paquet vide ; 500 + 500 + 1 ; un seul paquet incomplet.
        assert_eq!(trips(1_000, 500), 3);
        assert_eq!(trips(1_001, 500), 3);
        assert_eq!(trips(10, 500), 1);
        assert_eq!(trips(1, 1), 2);
    }

    #[test]
    fn the_join_reads_every_child_of_the_page() {
        let expected = shape(1_000, 3, 500).expected(Read::Join, Platform::Postgres);
        assert_eq!((expected.rows, expected.round_trips), (300, 1));
        let first = [
            int(451),
            Value::from(root_label(451)),
            int(1_351),
            Value::from(child_label(1_351)),
        ];
        let mut tally = Tally::default();
        tally.row(&cells(&first).expect("ligne"));
        assert_eq!(tally.bytes, 8 + 8 + 8 + 10);
        let json = expected.to_json(Read::Join, Mode::Buffered);
        assert_eq!(json["query"], "join");
        assert_eq!(json["mode"], "buffered");
        assert_eq!(json["sql"], json!([join_sql(Platform::Postgres)]));
    }

    #[test]
    fn a_read_unlike_its_expectation_stops_the_load() {
        let shape = shape(250, 3, 100);
        for read in READS {
            let expected = shape.expected(read, Platform::Sqlite);
            assert_eq!(verdict(&shape, read, Platform::Sqlite, &expected), None);
            let mut extra_row = expected.clone();
            extra_row.row(&cells(&root_row(1)).expect("ligne"));
            let mut extra_trip = expected.clone();
            extra_trip.round_trips += 1;
            let mut other_sql = expected.clone();
            other_sql.sql = vec![keyset_sql(Platform::Postgres)];
            for observed in [extra_row, extra_trip, other_sql] {
                let reason = verdict(&shape, read, Platform::Sqlite, &observed).expect("arrêt");
                assert!(
                    reason.starts_with(&format!("lecture {} fausse", read.name())),
                    "{reason}"
                );
            }
        }
    }

    #[test]
    fn the_export_resumes_only_after_a_greater_key() {
        assert_eq!(resume_after(0, Some(100)), Ok(100));
        assert_eq!(resume_after(100, Some(200)), Ok(200));
        // Clé figée ou en recul : l'export s'arrête au lieu de relire le même paquet.
        assert!(resume_after(100, Some(100)).is_err());
        assert!(resume_after(100, Some(1)).is_err());
        assert!(resume_after(100, None).is_err());
    }

    /// Session dont le résultat rend trois lignes, chacune 1 ms après l'appel à `next` qui
    /// la demande ; `given` garde l'instant où chaque ligne est rendue.
    struct Stamped {
        given: Vec<Instant>,
    }
    struct StampedRows<'a> {
        left: u64,
        given: &'a mut Vec<Instant>,
    }
    struct NoTransaction;

    impl Session for Stamped {
        type Transaction<'a>
            = NoTransaction
        where
            Self: 'a;
        type Rows<'a>
            = StampedRows<'a>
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
            Ok(StampedRows {
                left: 3,
                given: &mut self.given,
            })
        }

        fn needs_reset(&self) -> Option<bool> {
            Some(false)
        }
    }

    impl crate::access::Transaction for NoTransaction {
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

    impl Rows for StampedRows<'_> {
        async fn next<O>(&mut self, row: impl FnOnce(&[Cell<'_>]) -> O) -> Result<Option<O>, Stop> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            std::thread::sleep(Duration::from_millis(1));
            self.given.push(Instant::now());
            Ok(Some(row(&[Cell::Int(1), Cell::Text("ligne")])))
        }

        async fn all(
            self,
            _bound: usize,
            _row: impl FnMut(&[Cell<'_>]) -> Result<(), String>,
        ) -> Result<u64, Stop> {
            unreachable!("la lecture se fait en flux")
        }
    }

    #[test]
    fn the_first_row_is_stamped_when_it_arrives() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("Tokio");
        let mut session = Stamped { given: Vec::new() };
        let mut tally = Tally::default();
        let mut first_row = None;
        let rows = rt
            .block_on(fetch(
                &mut session,
                &mut tally,
                "SELECT ?",
                Vec::new(),
                Mode::Stream,
                3,
                &mut first_row,
            ))
            .expect("lecture");
        assert_eq!((rows, tally.rows), (3, 3));
        let at = first_row.expect("première ligne");
        // Relevée à la première ligne, avant que la deuxième ne soit rendue.
        let given = &session.given;
        assert!(given[0] <= at && at < given[1], "{at:?} hors de {given:?}");
    }

    #[test]
    fn the_buffered_witness_keeps_whole_results_within_their_bound() {
        use crate::fresh::SqliteFile;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Tokio");
        let mut file = SqliteFile::create().expect("fichier");
        let pool = Pool::new(
            file.driver().expect("pilote"),
            file.timer(),
            NonZeroUsize::MIN,
            ACQUIRE_TIMEOUT,
        );
        let shape = shape(5, 1, 5);
        rt.block_on(setup(&pool, Platform::Sqlite, &shape))
            .expect("données");
        let sql = keyset_sql(Platform::Sqlite);
        async fn five<A: Access>(
            access: &A,
            sql: &str,
            mode: Mode,
            bound: u64,
        ) -> (Result<u64, Stop>, u64, bool) {
            let mut lease = access.acquire().await.expect("emprunt");
            let mut tally = Tally::default();
            let mut first_row = None;
            let params = vec![Value::from(0i64), int(5)];
            let outcome = fetch(
                &mut lease,
                &mut tally,
                sql,
                params,
                mode,
                bound,
                &mut first_row,
            )
            .await;
            (outcome, tally.rows, first_row.is_some())
        }
        let check = |runs: [(Result<u64, Stop>, u64, bool); 3], driver: &str| {
            // Cinq lignes : le flux ignore la borne, le résultat complet la respecte. Une
            // lecture qui n'a consommé aucune ligne n'a pas de première ligne.
            let [stream, whole, bounded] = runs;
            assert!(matches!(stream, (Ok(5), 5, true)), "{driver} : {stream:?}");
            assert!(matches!(whole, (Ok(5), 5, true)), "{driver} : {whole:?}");
            match bounded {
                (Err(Stop::Db(error)), 0, false) => {
                    assert_eq!(error.kind(), doctrust_dbal::DbErrorKind::BoundExceeded)
                }
                other => panic!("{driver} : borne dépassée attendue, lu {other:?}"),
            }
        };
        let dbal = Dbal::new(&pool, Platform::Sqlite, <SqliteFile as Fresh>::opened);
        let direct = file.direct(&rt, 1).expect("témoin");
        check(
            rt.block_on(async {
                [
                    five(&dbal, &sql, Mode::Stream, 2).await,
                    five(&dbal, &sql, Mode::Buffered, 5).await,
                    five(&dbal, &sql, Mode::Buffered, 2).await,
                ]
            }),
            "doctrust",
        );
        check(
            rt.block_on(async {
                [
                    five(&direct, &sql, Mode::Stream, 2).await,
                    five(&direct, &sql, Mode::Buffered, 5).await,
                    five(&direct, &sql, Mode::Buffered, 2).await,
                ]
            }),
            "sqlx",
        );
        rt.block_on(direct.close());
        drop(pool);
        file.remove(&rt).expect("suppression");
    }
}
