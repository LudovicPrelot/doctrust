//! Accès mesuré à la base, commun aux scénarios : par l'API publique de `doctrust-dbal`
//! ([`Dbal`]) ou directement par SQLx, témoin de coût ([`crate::direct::Direct`]).
//!
//! Les scénarios écrivent leurs unités mesurées une seule fois, sur ces traits : mêmes
//! instructions, mêmes paramètres et mêmes frontières de transaction pour les deux
//! pilotes. Initialisation et vérification, hors section mesurée, passent toujours par
//! doctrust : les deux bases sont relues par le même code.

use doctrust_dbal::pool::{Connector, Lease, Pool, Recover, Timer};
use doctrust_dbal::transaction::Transaction as DbalTransaction;
use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{DbError, Platform, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::reads::Stop;

/// Pilote de la section mesurée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// API publique de `doctrust-dbal`.
    Doctrust,
    /// SQLx en direct : témoin de coût.
    Sqlx,
}

impl Driver {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "doctrust" => Some(Driver::Doctrust),
            "sqlx" => Some(Driver::Sqlx),
            _ => None,
        }
    }
}

/// Valeur d'une ligne lue, empruntée à la ligne : entier ou texte, seuls types lus par
/// les charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell<'a> {
    Int(i64),
    Text(&'a str),
}

/// État du pool une fois toutes les sessions rendues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolState {
    /// Sessions ouvertes.
    pub open: usize,
    /// Sessions inactives.
    pub idle: usize,
    /// Connexions ouvertes par le pilote depuis sa création.
    pub opened: usize,
}

/// Pool de la section mesurée.
pub trait Access {
    type Lease<'a>: Session
    where
        Self: 'a;

    /// Emprunte une session.
    async fn acquire(&self) -> Result<Self::Lease<'_>, DbError>;

    /// État du pool, une fois rendues les sessions dont le retour est encore en cours.
    async fn state(&self) -> PoolState;

    /// Sessions prêtées en ce moment, sans rien attendre : les baux que la charge tient
    /// (relevé des échantillons sous `--observe`). Compté de la même façon pour les deux
    /// pilotes ([`Held`]), et non par l'état du pool : SQLx rend une connexion par une
    /// tâche à part, et la compterait encore prêtée après la fin de son bail.
    fn leased(&self) -> usize;
}

/// Baux en cours d'un pool de la section mesurée : un de plus à chaque emprunt, un de
/// moins quand le bail finit.
#[derive(Debug, Default)]
pub struct Held(AtomicUsize);

impl Held {
    /// Baux en cours.
    pub fn now(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }

    /// Compte un bail, décompté quand le jeton rendu est lâché.
    pub fn take(&self) -> Hold<'_> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Hold(&self.0)
    }
}

/// Jeton d'un bail en cours, gardé par la session empruntée.
#[derive(Debug)]
pub struct Hold<'h>(&'h AtomicUsize);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Session empruntée.
pub trait Session {
    type Transaction<'a>: Transaction
    where
        Self: 'a;
    type Rows<'a>: Rows
    where
        Self: 'a;

    async fn begin(&mut self) -> Result<Self::Transaction<'_>, DbError>;

    /// Envoie une lecture et ouvre le flux de son résultat.
    async fn query(&mut self, sql: &str, params: Vec<Value>) -> Result<Self::Rows<'_>, DbError>;

    /// Le pilote sait la session à remettre en état (flux abandonné). `None` : le pilote
    /// ne l'expose pas (SQLx teste la connexion à son retour au pool).
    fn needs_reset(&self) -> Option<bool>;
}

/// Transaction ouverte sur une session.
pub trait Transaction: Sized {
    /// Exécute une écriture ; rend les lignes touchées.
    async fn exec(&mut self, sql: &str, params: Vec<Value>) -> Result<u64, DbError>;

    async fn commit(self) -> Result<(), DbError>;

    /// Annule la transaction après `error` et rend l'erreur, avec l'échec de l'annulation
    /// s'il y en a un.
    async fn rollback_after(self, error: DbError) -> DbError;
}

/// Flux d'un résultat.
pub trait Rows: Sized {
    /// Ligne suivante, passée à `row` ; `None` à la fin du résultat.
    async fn next<R>(&mut self, row: impl FnOnce(&[Cell<'_>]) -> R) -> Result<Option<R>, Stop>;

    /// Lit tout le résultat en mémoire, au plus `bound` lignes, puis passe chaque ligne à
    /// `row` ; rend le nombre de lignes.
    async fn all(
        self,
        bound: usize,
        row: impl FnMut(&[Cell<'_>]) -> Result<(), String>,
    ) -> Result<u64, Stop>;
}

/// Valeurs d'une ligne du DBAL vues comme cellules ; refuse tout autre type que les
/// entiers et les textes (raison sans valeur liée).
pub fn cells(values: &[Value]) -> Result<Vec<Cell<'_>>, String> {
    values
        .iter()
        .map(|value| match value {
            Value::Integer(number) => Ok(Cell::Int(*number)),
            Value::Text(text) => Ok(Cell::Text(text)),
            other => Err(format!(
                "valeur inattendue de type {:?}",
                other.value_type()
            )),
        })
        .collect()
}

/// Pool du DBAL : la section mesurée passe par l'API publique de doctrust.
pub struct Dbal<'p, C: Connector, T: Timer> {
    pool: &'p Pool<C, T>,
    platform: Platform,
    opened: fn(&C) -> usize,
    held: Held,
}

impl<'p, C: Connector, T: Timer> Dbal<'p, C, T> {
    /// `opened` compte les connexions ouvertes par le pilote du pool.
    pub fn new(pool: &'p Pool<C, T>, platform: Platform, opened: fn(&C) -> usize) -> Self {
        Self {
            pool,
            platform,
            opened,
            held: Held::default(),
        }
    }
}

impl<C: Connector, T: Timer> Access for Dbal<'_, C, T> {
    type Lease<'a>
        = DbalLease<'a, C, T>
    where
        Self: 'a;

    async fn acquire(&self) -> Result<Self::Lease<'_>, DbError> {
        Ok(DbalLease {
            lease: self.pool.acquire().await?,
            platform: self.platform,
            _hold: self.held.take(),
        })
    }

    async fn state(&self) -> PoolState {
        // Le pool du DBAL reprend ses sessions dès leur retour : rien n'est en cours.
        PoolState {
            open: self.pool.open(),
            idle: self.pool.idle(),
            opened: (self.opened)(self.pool.connector()),
        }
    }

    fn leased(&self) -> usize {
        self.held.now()
    }
}

/// Session empruntée au pool du DBAL, comptée parmi les baux tant qu'elle est tenue.
pub struct DbalLease<'p, C: Connector, T: Timer> {
    lease: Lease<'p, C, T>,
    platform: Platform,
    _hold: Hold<'p>,
}

impl<C: Connector, T: Timer> Session for DbalLease<'_, C, T> {
    type Transaction<'a>
        = DbalTx<'a, C::Session>
    where
        Self: 'a;
    type Rows<'a>
        = DbalRows<<C::Session as DriverConnection>::Result<'a>>
    where
        Self: 'a;

    async fn begin(&mut self) -> Result<Self::Transaction<'_>, DbError> {
        let platform = self.platform;
        Ok(DbalTx {
            inner: self.lease.begin(platform).await?,
            platform,
        })
    }

    async fn query(&mut self, sql: &str, params: Vec<Value>) -> Result<Self::Rows<'_>, DbError> {
        let query = Query::new(self.platform, sql).with_params(params);
        Ok(DbalRows(self.lease.query(query).await?))
    }

    fn needs_reset(&self) -> Option<bool> {
        Some(self.lease.session().needs_reset())
    }
}

/// Transaction du DBAL.
pub struct DbalTx<'c, S: Recover> {
    inner: DbalTransaction<'c, S>,
    platform: Platform,
}

impl<S: Recover> Transaction for DbalTx<'_, S> {
    async fn exec(&mut self, sql: &str, params: Vec<Value>) -> Result<u64, DbError> {
        let query = Query::new(self.platform, sql).with_params(params);
        self.inner.exec(query).await
    }

    async fn commit(self) -> Result<(), DbError> {
        self.inner.commit().await
    }

    async fn rollback_after(self, error: DbError) -> DbError {
        self.inner.rollback_after(error).await
    }
}

/// Flux d'un résultat du DBAL.
pub struct DbalRows<R: doctrust_dbal::Driver::Result::Result>(DbalResult<R>);

impl<R: doctrust_dbal::Driver::Result::Result> Rows for DbalRows<R> {
    async fn next<O>(&mut self, row: impl FnOnce(&[Cell<'_>]) -> O) -> Result<Option<O>, Stop> {
        match self.0.fetchNumeric().await? {
            Some(values) => Ok(Some(row(&cells(values.values())?))),
            None => Ok(None),
        }
    }

    async fn all(
        self,
        bound: usize,
        mut row: impl FnMut(&[Cell<'_>]) -> Result<(), String>,
    ) -> Result<u64, Stop> {
        let mut rows = 0;
        for values in self.0.fetchAllNumeric(bound).await? {
            row(&cells(values.values())?)?;
            rows += 1;
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_is_held_until_it_is_dropped() {
        let held = Held::default();
        let first = held.take();
        let second = held.take();
        assert_eq!(held.now(), 2);
        drop(first);
        assert_eq!(held.now(), 1);
        drop(second);
        assert_eq!(held.now(), 0);
    }

    #[test]
    fn drivers_are_named() {
        assert_eq!(Driver::parse("doctrust"), Some(Driver::Doctrust));
        assert_eq!(Driver::parse("sqlx"), Some(Driver::Sqlx));
        assert_eq!(Driver::parse("SQLx"), None);
    }

    #[test]
    fn only_integers_and_texts_are_cells() {
        let values = [Value::from(7_i64), Value::from("item-7".to_owned())];
        assert_eq!(cells(&values), Ok(vec![Cell::Int(7), Cell::Text("item-7")]));
        let refused = cells(&[Value::from(1.5_f64)]).expect_err("réel refusé");
        assert!(!refused.contains("1.5"), "{refused}");
    }
}
