//! Pool de sessions logiques (docs/moteur-rust.md § R2.2). Fichier propre au projet :
//! doctrine/dbal n'a pas de pool.
//!
//! - Une acquisition au-delà de son délai échoue sans session ([`DbErrorKind::Timeout`],
//!   [`Operation::Acquire`]) et ne garde aucune place réservée.
//! - Une exécution porte la limite de sa [`Query`] : au-delà, elle échoue en
//!   [`DbErrorKind::Timeout`] et le futur du pilote est abandonné.
//! - Une session dont une opération a été abandonnée (dépassement, futur lâché par
//!   l'appelant) ou que le pilote déclare à remettre en état (flux non terminé) est
//!   remise en état avant le prochain emprunt. Si la remise en état échoue, la
//!   connexion est écartée et le prochain emprunteur reçoit une nouvelle connexion.
//!
//! Le pool ne dépend d'aucun environnement d'exécution : le connecteur et le minuteur
//! sont injectés. Les délais sont des courses entre le futur de l'opération et celui
//! du minuteur ; l'annulation est l'abandon du futur perdant.

use crate::error::{DbError, DbErrorKind, Operation};
use crate::transaction::Transaction;
use crate::value::Platform;
use crate::Driver::Connection::Connection as DriverConnection;
use crate::Query::Query;
use crate::Result::Result as DbalResult;
use std::future::{poll_fn, Future};
use std::num::NonZeroUsize;
use std::pin::pin;
use std::sync::{Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

/// Session qui sait se remettre en état après une opération abandonnée.
pub trait Recover: DriverConnection {
    /// Le pilote sait la session à remettre en état (flux abandonné, par exemple).
    fn needs_reset(&self) -> bool;

    /// Remet la session en état (annule notamment une transaction restée ouverte) ;
    /// en cas d'échec, le pool l'écarte.
    fn reset(&mut self) -> impl Future<Output = Result<(), DbError>> + Send;

    /// Signale la session à remettre en état sans attendre (garde de durée de vie
    /// d'une transaction abandonnée) : [`Recover::needs_reset`] rend ensuite `true`.
    fn invalidate(&mut self);
}

/// Ouvre les connexions physiques du pool.
pub trait Connector: Send + Sync {
    type Session: Recover;

    fn connect(&self) -> impl Future<Output = Result<Self::Session, DbError>> + Send;
}

/// Minuteur de l'environnement d'exécution.
pub trait Timer: Send + Sync {
    /// Futur achevé une fois la durée écoulée.
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send;
}

struct Idle<S> {
    session: S,
    /// Une opération a été abandonnée : remise en état obligatoire.
    tainted: bool,
}

struct State<S> {
    idle: Vec<Idle<S>>,
    /// Places occupées : sessions prêtées, inactives ou en cours d'ouverture.
    open: usize,
    waiters: Vec<Waker>,
}

/// Pool borné de sessions exclusives.
pub struct Pool<C: Connector, T: Timer> {
    connector: C,
    timer: T,
    max_size: NonZeroUsize,
    acquire_timeout: Duration,
    state: Mutex<State<C::Session>>,
}

impl<C: Connector, T: Timer> Pool<C, T> {
    pub fn new(connector: C, timer: T, max_size: NonZeroUsize, acquire_timeout: Duration) -> Self {
        Self {
            connector,
            timer,
            max_size,
            acquire_timeout,
            state: Mutex::new(State {
                idle: Vec::new(),
                open: 0,
                waiters: Vec::new(),
            }),
        }
    }

    pub fn connector(&self) -> &C {
        &self.connector
    }

    /// Places occupées (sessions prêtées, inactives ou en cours d'ouverture).
    pub fn open(&self) -> usize {
        self.lock().open
    }

    /// Sessions inactives disponibles.
    pub fn idle(&self) -> usize {
        self.lock().idle.len()
    }

    /// Emprunte une session exclusive, remise en état si nécessaire, dans le délai
    /// d'acquisition.
    pub async fn acquire(&self) -> Result<Lease<'_, C, T>, DbError> {
        match within(&self.timer, Some(self.acquire_timeout), self.checkout()).await {
            Some(outcome) => outcome,
            None => Err(DbError::new(Operation::Acquire, DbErrorKind::Timeout)),
        }
    }

    async fn checkout(&self) -> Result<Lease<'_, C, T>, DbError> {
        // Abandonné à tout moment, le bail rend sa place ou sa session au pool.
        let mut lease = poll_fn(|context| self.reserve(context)).await;
        loop {
            let Some(session) = lease.session.as_mut() else {
                let session = self.connector.connect().await?;
                lease.session = Some(session);
                lease.tainted = false;
                return Ok(lease);
            };
            if lease.tainted || session.needs_reset() {
                lease.tainted = true;
                if session.reset().await.is_err() {
                    // Connexion écartée ; la place reste réservée pour une nouvelle.
                    lease.session = None;
                    continue;
                }
                lease.tainted = false;
            }
            return Ok(lease);
        }
    }

    fn reserve(&self, context: &mut Context<'_>) -> Poll<Lease<'_, C, T>> {
        let mut state = self.lock();
        if let Some(idle) = state.idle.pop() {
            return Poll::Ready(Lease {
                pool: self,
                session: Some(idle.session),
                tainted: idle.tainted,
            });
        }
        if state.open < self.max_size.get() {
            state.open += 1;
            return Poll::Ready(Lease {
                pool: self,
                session: None,
                tainted: false,
            });
        }
        if !state.waiters.iter().any(|w| w.will_wake(context.waker())) {
            state.waiters.push(context.waker().clone());
        }
        Poll::Pending
    }

    fn lock(&self) -> MutexGuard<'_, State<C::Session>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Emprunt exclusif d'une session du pool ; la rend au pool en fin de vie.
pub struct Lease<'p, C: Connector, T: Timer> {
    pool: &'p Pool<C, T>,
    session: Option<C::Session>,
    tainted: bool,
}

impl<C: Connector, T: Timer> Lease<'_, C, T> {
    pub fn session(&self) -> &C::Session {
        self.session.as_ref().expect("bail sans session")
    }

    /// Exécute la requête dans sa limite de durée et rend les lignes affectées.
    pub async fn exec(&mut self, query: Query) -> Result<u64, DbError> {
        let limit = query.time_limit();
        let session = self.session.as_mut().expect("bail sans session");
        self.tainted = true;
        match within(&self.pool.timer, limit, session.exec(query)).await {
            Some(outcome) => {
                self.tainted = false;
                outcome
            }
            None => Err(DbError::new(Operation::Execute, DbErrorKind::Timeout)),
        }
    }

    /// Ouvre le flux du résultat ; la limite de durée couvre l'ouverture. Un flux
    /// abandonné avant sa fin est signalé par le pilote ([`Recover::needs_reset`]).
    pub async fn query(
        &mut self,
        query: Query,
    ) -> Result<DbalResult<<C::Session as DriverConnection>::Result<'_>>, DbError> {
        let limit = query.time_limit();
        let session = self.session.as_mut().expect("bail sans session");
        self.tainted = true;
        match within(&self.pool.timer, limit, session.query(query)).await {
            Some(outcome) => {
                self.tainted = false;
                outcome.map(DbalResult::new)
            }
            None => Err(DbError::new(Operation::Query, DbErrorKind::Timeout)),
        }
    }

    /// Clé générée par la dernière insertion de la session empruntée (§ R3.2). La
    /// lecture passe par la même session que l'insertion ; abandonnée en cours, elle
    /// laisse la session à remettre en état comme `exec`.
    #[allow(non_snake_case)]
    pub async fn lastInsertId(&mut self) -> Result<i64, DbError> {
        let session = self.session.as_mut().expect("bail sans session");
        self.tainted = true;
        let outcome = session.lastInsertId().await;
        self.tainted = false;
        outcome
    }
}

impl<C: Connector, T: Timer> Lease<'_, C, T> {
    /// Ouvre une transaction sur la session empruntée. Lâchée sans finalisation,
    /// elle signale la session ([`Recover::invalidate`]) : le pool l'annule par
    /// [`Recover::reset`] avant tout nouvel emprunt, ou l'écarte.
    pub async fn begin(
        &mut self,
        platform: Platform,
    ) -> Result<Transaction<'_, C::Session>, DbError> {
        let session = self.session.as_mut().expect("bail sans session");
        Transaction::begin(session, platform).await
    }
}

impl<C: Connector, T: Timer> Drop for Lease<'_, C, T> {
    fn drop(&mut self) {
        let mut state = self.pool.lock();
        match self.session.take() {
            Some(session) => state.idle.push(Idle {
                session,
                tainted: self.tainted,
            }),
            None => state.open -= 1,
        }
        let waiters = std::mem::take(&mut state.waiters);
        drop(state);
        waiters.into_iter().for_each(Waker::wake);
    }
}

/// Course entre `future` et le minuteur : `None` si la limite est atteinte d'abord.
async fn within<F: Future, T: Timer>(
    timer: &T,
    limit: Option<Duration>,
    future: F,
) -> Option<F::Output> {
    let Some(limit) = limit else {
        return Some(future.await);
    };
    let mut future = pin!(future);
    let mut sleep = pin!(timer.sleep(limit));
    poll_fn(|context| {
        if let Poll::Ready(output) = future.as_mut().poll(context) {
            return Poll::Ready(Some(output));
        }
        if sleep.as_mut().poll(context).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}
