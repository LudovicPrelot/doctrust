//! R2.4 : contrat DBAL exécutable sans serveur (docs/moteur-rust.md § R2.4).
//!
//! Les scénarios de `tests/contracts/dbal.rs`, réutilisés par R3 sur SQLite et
//! PostgreSQL, tournent ici sur le faux pilote étroit, une fois par dialecte. Le faux
//! pilote simule la lecture lente, l'erreur après plusieurs lignes, l'interruption du
//! consommateur, l'échec SQL suivi d'un rollback et le commit d'issue inconnue.
//! Données synthétiques.

#[path = "support/exec.rs"]
mod exec;
#[path = "support/fake.rs"]
mod fake;

#[macro_use]
#[path = "../../../tests/contracts/dbal.rs"]
mod dbal;

use dbal::{Engine, FAULT_ROWS};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{Column, DbErrorKind, Platform, ValueType};
use fake::{id_rows, FakeConnector, FakeSession, FakeTimer, Script, Step};
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const FAILING: &str = "SELECT id FROM failing_stream";
const SLOW: &str = "SELECT id FROM slow_stream";

/// Faux moteur : une table `ledger_entry` partagée par connecteur et des flux de
/// faute scriptés.
struct FakeEngine(Platform);

impl FakeEngine {
    fn stream(&self, sql: &str) -> Query {
        let columns: Arc<[Column]> = Arc::from([Column::new("id", ValueType::Integer)]);
        Query::new(self.0, sql).expecting(columns)
    }
}

impl Engine for FakeEngine {
    type Connector = FakeConnector;
    type Timer = FakeTimer;

    fn platform(&self) -> Platform {
        self.0
    }

    fn connector(&self) -> FakeConnector {
        let mut failing = id_rows(FAULT_ROWS);
        failing.push(Step::Fail(DbErrorKind::Driver));
        let slow = id_rows(FAULT_ROWS)
            .into_iter()
            .flat_map(|row| [Step::Slow, row])
            .collect();
        FakeConnector::new(
            FakeSession::new()
                .with_ledger()
                .script(FAILING, Script::Rows(failing))
                .script(SLOW, Script::Rows(slow)),
        )
    }

    fn timer(&self) -> FakeTimer {
        FakeTimer
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        exec::block_on(future)
    }

    fn failing_stream(&self) -> Query {
        self.stream(FAILING)
    }

    fn slow_stream(&self) -> Query {
        self.stream(SLOW)
    }

    fn cut_next_commit(&self, connector: &FakeConnector) {
        connector.cut_commit.store(true, Ordering::SeqCst);
    }

    fn opened(&self, connector: &FakeConnector) -> usize {
        connector.opened()
    }

    /// Le faux pilote rend la catégorie sans cause du moteur.
    fn duplicate_key_code(&self) -> Option<&'static str> {
        None
    }
}

mod sqlite {
    use super::*;

    dbal_contract!(FakeEngine(Platform::Sqlite));
}

mod postgres {
    use super::*;

    dbal_contract!(FakeEngine(Platform::Postgres));
}
