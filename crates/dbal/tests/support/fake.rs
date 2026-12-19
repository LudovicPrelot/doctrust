//! Faux pilote étroit du contrat DBAL (docs/moteur-rust.md § R2.2 et R2.4).
//!
//! Une session répond à chaque SQL par un script : nombre de lignes affectées, suite
//! d'étapes de flux (ligne, lecture lente, échec), échec ou exécution bloquée. Un flux
//! abandonné avant sa fin marque sa session à remettre en état. Les instructions de
//! transaction et de savepoint sont intégrées et les écritures `INSERT` suivies par
//! cadre ; un script les remplace pour injecter un échec (connexion perdue comprise).
//! Le connecteur et le minuteur synthétiques servent le pool.
//!
//! Pour le contrat réutilisable (R2.4), une session peut porter la table
//! `ledger_entry(id, label)` du jeu `ledger-v1`, partagée par toutes les connexions
//! d'un même connecteur : seules les lignes validées y entrent, les lignes d'une
//! transaction ouverte restent dans ses cadres. Le faux pilote n'interprète que le SQL
//! du contrat : `INSERT INTO ledger_entry (id, label) VALUES (…)` (clé primaire
//! unique) et `SELECT <id|label> [AS alias], … FROM ledger_entry [WHERE id = …]
//! ORDER BY id`.

#![allow(dead_code)]

use doctrust_dbal::pool::{Connector, Recover, Timer};
use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, CommitOutcome, DbError, DbErrorKind, Operation, Row, Value, ValueType,
};
use std::collections::{HashMap, VecDeque};
use std::future::{poll_fn, ready, Future};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

/// Étape d'un flux scripté.
#[derive(Debug, Clone)]
pub enum Step {
    Row(Row),
    /// Lecture lente : le prochain sondage rend `Pending` une fois.
    Slow,
    Fail(DbErrorKind),
}

/// Réponse scriptée à un SQL.
#[derive(Debug, Clone)]
pub enum Script {
    Affected(u64),
    Rows(Vec<Step>),
    Fail(DbErrorKind),
    /// Échec dont le pilote qualifie l'issue de `COMMIT` d'inconnue (aucune transaction
    /// ouverte au moment du `COMMIT`, DOCT-119).
    Unsure(DbErrorKind),
    /// Exécution qui ne rend jamais la main (dépassement de la limite d'exécution).
    Hang,
}

/// Lignes `(id)` de 1 à `count`, en étapes de flux.
pub fn id_rows(count: i64) -> Vec<Step> {
    let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
    (1..=count)
        .map(|id| Step::Row(Row::new(columns.clone(), vec![Value::from(id)]).unwrap()))
        .collect()
}

/// Lignes validées de `ledger_entry`, partagées par les connexions d'un connecteur :
/// `[id, label]`.
pub type Ledger = Arc<Mutex<Vec<Vec<Value>>>>;

/// Cadre d'une transaction ouverte (`BEGIN` ou savepoint) et ses écritures non
/// validées.
#[derive(Debug, Default, Clone)]
pub struct Frame {
    name: String,
    writes: Vec<String>,
    rows: Vec<Vec<Value>>,
}

#[derive(Debug, Default, Clone)]
pub struct FakeSession {
    scripts: HashMap<String, Script>,
    /// Numéro de la connexion physique attribué par le connecteur.
    pub id: usize,
    /// La remise en état échoue.
    pub fail_reset: bool,
    /// La remise en état ne rend jamais la main (futur abandonné en cours).
    pub hang_reset: bool,
    /// SQL reçus, dans l'ordre.
    pub received: Vec<String>,
    /// Session à remettre en état (flux abandonné, dépassement).
    pub dirty: bool,
    /// Nombre de remises en état effectuées.
    pub resets: usize,
    /// Capacité de la file intermédiaire annoncée par les flux.
    pub capacity: usize,
    /// Écritures (`INSERT` scriptés) validées.
    pub committed: Vec<String>,
    /// Transaction ouverte : un cadre pour `BEGIN` puis un par savepoint, avec ses
    /// écritures non validées.
    pub frames: Vec<Frame>,
    /// Connexion perdue : plus aucune remise en état possible.
    pub broken: bool,
    /// Table `ledger_entry` partagée, si la session la porte.
    pub ledger: Option<Ledger>,
    /// Clé de la dernière insertion de cette session ; 0 tant qu'il n'y en a pas
    /// (comme `sqlite3_last_insert_rowid`).
    pub last_insert_id: i64,
    /// Un COMMIT refusé laisse la transaction ouverte, comme SQLite ; sinon le moteur
    /// l'annule, comme PostgreSQL.
    pub keeps_transaction_on_refused_commit: bool,
}

impl FakeSession {
    pub fn new() -> Self {
        Self {
            capacity: 16,
            ..Self::default()
        }
    }

    pub fn script(mut self, sql: &str, script: Script) -> Self {
        self.scripts.insert(sql.to_owned(), script);
        self
    }

    /// Un COMMIT refusé laisse la transaction ouverte (comportement de SQLite).
    pub fn keeping_transaction_on_refused_commit(mut self) -> Self {
        self.keeps_transaction_on_refused_commit = true;
        self
    }

    /// Porte une table `ledger_entry` vide, que partageront ses copies.
    pub fn with_ledger(mut self) -> Self {
        self.ledger = Some(Ledger::default());
        self
    }

    /// Écritures visibles dans la session : validées puis en cours de transaction.
    pub fn visible(&self) -> Vec<String> {
        let pending = self.frames.iter().flat_map(|frame| frame.writes.iter());
        self.committed.iter().chain(pending).cloned().collect()
    }

    pub fn in_transaction(&self) -> bool {
        !self.frames.is_empty()
    }

    fn take(&mut self, query: &Query) -> Script {
        let sql = query.getSQL().to_owned();
        self.received.push(sql.clone());
        let script = match self.scripts.get(&sql) {
            Some(script) => script.clone(),
            None if self.ledger.is_some() && sql.contains("ledger_entry") => {
                self.ledger_statement(query)
            }
            None => self.control(&sql),
        };
        match &script {
            Script::Fail(DbErrorKind::ConnectionLost) => self.broken = true,
            // Un COMMIT refusé par le moteur annule la transaction (PostgreSQL), ou la
            // laisse ouverte (SQLite).
            Script::Fail(_) if sql == "COMMIT" && !self.keeps_transaction_on_refused_commit => {
                self.frames.clear()
            }
            Script::Affected(_) if sql.starts_with("INSERT") => match self.frames.last_mut() {
                Some(frame) => frame.writes.push(sql),
                None => self.committed.push(sql),
            },
            _ => {}
        }
        script
    }

    /// Instructions de transaction communes à SQLite et PostgreSQL.
    fn control(&mut self, sql: &str) -> Script {
        let refused = Script::Fail(DbErrorKind::TransactionState);
        let top_is = |frames: &[Frame], name: &str| {
            frames.len() > 1 && frames.last().is_some_and(|top| top.name == name)
        };
        if sql == "BEGIN" {
            if self.in_transaction() {
                return refused;
            }
            self.frames.push(Frame::default());
        } else if sql == "COMMIT" {
            let frames = std::mem::take(&mut self.frames);
            for frame in frames {
                self.committed.extend(frame.writes);
                if let Some(ledger) = &self.ledger {
                    ledger.lock().unwrap().extend(frame.rows);
                }
            }
        } else if sql == "ROLLBACK" {
            self.frames.clear();
        } else if let Some(name) = sql.strip_prefix("SAVEPOINT ") {
            if !self.in_transaction() {
                return refused;
            }
            self.frames.push(Frame {
                name: name.to_owned(),
                ..Frame::default()
            });
        } else if let Some(name) = sql.strip_prefix("RELEASE SAVEPOINT ") {
            if !top_is(&self.frames, name) {
                return refused;
            }
            let released = self.frames.pop().expect("savepoint ouvert");
            let outer = self.frames.last_mut().expect("transaction");
            outer.writes.extend(released.writes);
            outer.rows.extend(released.rows);
        } else if let Some(name) = sql.strip_prefix("ROLLBACK TO SAVEPOINT ") {
            if !top_is(&self.frames, name) {
                return refused;
            }
            let top = self.frames.last_mut().expect("savepoint ouvert");
            top.writes.clear();
            top.rows.clear();
        } else {
            return Script::Fail(DbErrorKind::Driver);
        }
        Script::Affected(0)
    }

    /// Lignes de `ledger_entry` visibles dans la session : validées, puis écrites par
    /// sa transaction ouverte.
    fn ledger_rows(&self) -> Vec<Vec<Value>> {
        let ledger = self.ledger.as_ref().expect("table ledger_entry");
        let mut rows = ledger.lock().unwrap().clone();
        rows.extend(self.frames.iter().flat_map(|f| f.rows.iter().cloned()));
        rows
    }

    /// SQL du contrat sur `ledger_entry` ; tout autre SQL échoue en `Driver`.
    fn ledger_statement(&mut self, query: &Query) -> Script {
        let sql = query.getSQL();
        let params = query.getParams();
        if sql.starts_with("INSERT INTO ledger_entry (id, label) VALUES") {
            let [Value::Integer(id), label] = params else {
                return Script::Fail(DbErrorKind::Driver);
            };
            if label.value_type() != ValueType::Text {
                return Script::Fail(DbErrorKind::Driver);
            }
            let key = *id;
            let id = Value::Integer(key);
            if self.ledger_rows().iter().any(|row| row[0] == id) {
                return Script::Fail(DbErrorKind::ConstraintViolation);
            }
            let row = vec![id, label.clone()];
            match self.frames.last_mut() {
                Some(frame) => frame.rows.push(row),
                None => self.ledger.as_ref().unwrap().lock().unwrap().push(row),
            }
            self.last_insert_id = key;
            return Script::Affected(1);
        }
        self.ledger_select(sql, params)
            .unwrap_or(Script::Fail(DbErrorKind::Driver))
    }

    fn ledger_select(&self, sql: &str, params: &[Value]) -> Option<Script> {
        let rest = sql.strip_prefix("SELECT ")?;
        let (projection, rest) = rest.split_once(" FROM ledger_entry")?;
        let filter = match rest {
            " ORDER BY id" => None,
            _ if rest.starts_with(" WHERE id = ") && rest.ends_with(" ORDER BY id") => {
                Some(params.first()?.clone())
            }
            _ => return None,
        };
        let mut positions = Vec::new();
        let mut columns = Vec::new();
        for item in projection.split(", ") {
            let (source, alias) = item.split_once(" AS ").unwrap_or((item, item));
            let (position, value_type) = match source {
                "id" => (0, ValueType::Integer),
                "label" => (1, ValueType::Text),
                _ => return None,
            };
            positions.push(position);
            columns.push(Column::new(alias, value_type));
        }
        let columns: Arc<[Column]> = columns.into();
        let mut rows = self.ledger_rows();
        rows.retain(|row| filter.as_ref().is_none_or(|id| &row[0] == id));
        rows.sort_by_key(|row| match row[0] {
            Value::Integer(id) => id,
            _ => unreachable!("clé entière"),
        });
        let steps = rows
            .into_iter()
            .map(|row| {
                let values = positions.iter().map(|&p| row[p].clone()).collect();
                Step::Row(Row::new(columns.clone(), values).expect("ligne typée"))
            })
            .collect();
        Some(Script::Rows(steps))
    }
}

pub struct FakeStream<'s> {
    session: &'s mut FakeSession,
    steps: VecDeque<Step>,
    done: bool,
}

impl DriverResult for FakeStream<'_> {
    fn fetchNumeric(
        &mut self,
    ) -> impl Future<Output = Option<std::result::Result<Row, DbError>>> + Send {
        poll_fn(move |context| {
            if self.done {
                return Poll::Ready(None);
            }
            match self.steps.pop_front() {
                None => {
                    self.done = true;
                    Poll::Ready(None)
                }
                Some(Step::Slow) => {
                    context.waker().wake_by_ref();
                    Poll::Pending
                }
                Some(Step::Row(row)) => Poll::Ready(Some(Ok(row))),
                Some(Step::Fail(kind)) => {
                    self.done = true;
                    Poll::Ready(Some(Err(DbError::new(Operation::Fetch, kind))))
                }
            }
        })
    }

    fn buffer_capacity(&self) -> usize {
        self.session.capacity
    }
}

impl Drop for FakeStream<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.session.dirty = true;
        }
    }
}

impl DriverConnection for FakeSession {
    type Result<'s> = FakeStream<'s>;

    fn exec(
        &mut self,
        query: Query,
    ) -> impl Future<Output = std::result::Result<u64, DbError>> + Send {
        let (hang, mut outcome) = match self.take(&query) {
            Script::Affected(count) => (false, Some(Ok(count))),
            Script::Rows(_) => (
                false,
                Some(Err(DbError::new(Operation::Execute, DbErrorKind::Driver))),
            ),
            Script::Fail(kind) => (false, Some(Err(DbError::new(Operation::Execute, kind)))),
            Script::Unsure(kind) => (
                false,
                Some(Err(DbError::new(Operation::Execute, kind)
                    .with_commit_outcome(CommitOutcome::Unknown))),
            ),
            Script::Hang => (true, None),
        };
        poll_fn(move |context| {
            if hang {
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            Poll::Ready(outcome.take().expect("futur sondé après achèvement"))
        })
    }

    fn query(
        &mut self,
        query: Query,
    ) -> impl Future<Output = std::result::Result<FakeStream<'_>, DbError>> + Send {
        ready(match self.take(&query) {
            Script::Rows(steps) => Ok(FakeStream {
                session: self,
                steps: steps.into(),
                done: false,
            }),
            Script::Affected(_) | Script::Hang => {
                Err(DbError::new(Operation::Query, DbErrorKind::Driver))
            }
            Script::Fail(kind) | Script::Unsure(kind) => Err(DbError::new(Operation::Query, kind)),
        })
    }

    fn lastInsertId(&mut self) -> impl Future<Output = std::result::Result<i64, DbError>> + Send {
        ready(match self.last_insert_id {
            0 => Err(DbError::new(
                Operation::LastInsertId,
                DbErrorKind::NoIdentityValue,
            )),
            key => Ok(key),
        })
    }
}

impl Recover for FakeSession {
    fn needs_reset(&self) -> bool {
        self.dirty
    }

    fn reset(&mut self) -> impl Future<Output = std::result::Result<(), DbError>> + Send {
        let mut outcome = if self.hang_reset {
            None
        } else if self.broken {
            Some(Err(DbError::new(
                Operation::Reset,
                DbErrorKind::ConnectionLost,
            )))
        } else if self.fail_reset {
            Some(Err(DbError::new(Operation::Reset, DbErrorKind::Driver)))
        } else {
            // La remise en état annule toute transaction restée ouverte.
            self.frames.clear();
            self.dirty = false;
            self.resets += 1;
            Some(Ok(()))
        };
        poll_fn(move |_| match outcome.take() {
            Some(outcome) => Poll::Ready(outcome),
            None => Poll::Pending,
        })
    }

    fn invalidate(&mut self) {
        self.dirty = true;
    }
}

/// Connecteur scripté : chaque connexion est une copie numérotée du modèle.
#[derive(Debug)]
pub struct FakeConnector {
    template: FakeSession,
    /// Connexions physiques ouvertes.
    pub opened: AtomicUsize,
    /// La prochaine ouverture échoue.
    pub refuse: AtomicBool,
    /// La prochaine connexion ouverte perd son lien pendant `COMMIT`.
    pub cut_commit: AtomicBool,
}

impl FakeConnector {
    pub fn new(template: FakeSession) -> Self {
        Self {
            template,
            opened: AtomicUsize::new(0),
            refuse: AtomicBool::new(false),
            cut_commit: AtomicBool::new(false),
        }
    }

    pub fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }
}

impl Connector for FakeConnector {
    type Session = FakeSession;

    fn connect(&self) -> impl Future<Output = std::result::Result<FakeSession, DbError>> + Send {
        ready(if self.refuse.swap(false, Ordering::SeqCst) {
            Err(DbError::new(Operation::Acquire, DbErrorKind::Driver))
        } else {
            let mut session = self.template.clone();
            if self.cut_commit.swap(false, Ordering::SeqCst) {
                session = session.script("COMMIT", Script::Fail(DbErrorKind::ConnectionLost));
            }
            session.id = self.opened.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(session)
        })
    }
}

/// Minuteur synthétique : un délai de `n` ms expire au `n + 1`-ième sondage.
#[derive(Debug, Default)]
pub struct FakeTimer;

impl Timer for FakeTimer {
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        let mut remaining = duration.as_millis();
        poll_fn(move |context| {
            if remaining == 0 {
                Poll::Ready(())
            } else {
                remaining -= 1;
                context.waker().wake_by_ref();
                Poll::Pending
            }
        })
    }
}
