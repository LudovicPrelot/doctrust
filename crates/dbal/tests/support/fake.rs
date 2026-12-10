//! Faux pilote étroit du contrat DBAL (docs/moteur-rust.md § R2.2 et R2.4).
//!
//! Une session répond à chaque SQL par un script : nombre de lignes affectées, suite
//! d'étapes de flux (ligne, lecture lente, échec) ou échec. Un flux abandonné avant sa
//! fin marque sa session à remettre en état.

#![allow(dead_code)]

use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Driver::Result::Result as DriverResult;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{Column, DbError, DbErrorKind, Operation, Row, Value, ValueType};
use std::collections::{HashMap, VecDeque};
use std::future::{poll_fn, ready, Future};
use std::sync::Arc;
use std::task::Poll;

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
}

/// Lignes `(id)` de 1 à `count`, en étapes de flux.
pub fn id_rows(count: i64) -> Vec<Step> {
    let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
    (1..=count)
        .map(|id| Step::Row(Row::new(columns.clone(), vec![Value::from(id)]).unwrap()))
        .collect()
}

#[derive(Debug, Default)]
pub struct FakeSession {
    scripts: HashMap<String, Script>,
    /// SQL reçus, dans l'ordre.
    pub received: Vec<String>,
    /// Session à remettre en état (flux abandonné, dépassement).
    pub dirty: bool,
    /// Nombre de remises en état effectuées.
    pub resets: usize,
    /// Capacité de la file intermédiaire annoncée par les flux.
    pub capacity: usize,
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

    fn take(&mut self, query: &Query) -> Script {
        self.received.push(query.getSQL().to_owned());
        self.scripts
            .get(query.getSQL())
            .cloned()
            .unwrap_or(Script::Fail(DbErrorKind::Platform))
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
        ready(match self.take(&query) {
            Script::Affected(count) => Ok(count),
            Script::Rows(_) => Err(DbError::new(Operation::Execute, DbErrorKind::Platform)),
            Script::Fail(kind) => Err(DbError::new(Operation::Execute, kind)),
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
            Script::Affected(_) => Err(DbError::new(Operation::Query, DbErrorKind::Platform)),
            Script::Fail(kind) => Err(DbError::new(Operation::Query, kind)),
        })
    }
}
