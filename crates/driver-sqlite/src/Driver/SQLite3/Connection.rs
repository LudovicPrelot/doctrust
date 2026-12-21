//! Miroir de `src/Driver/SQLite3/Connection.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : la session SQLite
//! concrétise `Driver::Connection` (`exec`, `query`) et `pool::Recover` du contrat R2.
//! Aucune parité avec la connexion PHP n'est revendiquée.
//!
//! Remise en état (docs/moteur-rust.md § R2.3 et R3.1) : la session suit la transaction
//! ouverte par les instructions de contrôle que lui envoie `transaction.rs` (`BEGIN`,
//! `COMMIT`, `ROLLBACK`, savepoints). L'état devient inconnu pendant l'attente d'une
//! instruction de contrôle (futur lâché), après un `COMMIT` ou un `ROLLBACK` en échec, et
//! pour toute autre forme de contrôle. Un flux abandonné, une transaction lâchée ou un état
//! non clos la signale. La remise en état lit alors l'état réel au moteur
//! (`sqlite3_get_autocommit`, DOCT-100), qui prime sur l'état suivi : en autocommit, aucun
//! `ROLLBACK` ; en transaction, `ROLLBACK` puis nouvelle lecture, et la session est
//! écartée si la transaction survit. Si l'état ne peut être lu, `ROLLBACK` est envoyé et
//! l'absence de transaction (`SQLITE_ERROR`) acceptée ; en SQLx 0.9.1 ce cas signifie un
//! worker arrêté, ce `ROLLBACK` échoue aussi et la session est écartée. La connexion est
//! enfin vérifiée (`ping`).
//!
//! Le classement vient de la table des formes de `doctrust_dbal::control`
//! (`Control::of`), selon la grammaire SQLite : `BEGIN [DEFERRED | IMMEDIATE | EXCLUSIVE]
//! [TRANSACTION]`, `COMMIT | END [TRANSACTION]`, `ROLLBACK [TRANSACTION]` (DOCT-121).
//!
//! `COMMIT` en échec (DOCT-119) : l'état est lu au moteur juste après. Transaction encore
//! ouverte (clé étrangère différée, `SQLITE_BUSY`) : l'erreur part telle quelle, et le
//! DBAL l'annule par la remise en état. Autocommit : aucune transaction n'était ouverte
//! au `COMMIT`, close par l'appelant ou annulée d'office par le moteur (`ON CONFLICT
//! ROLLBACK`, `RAISE(ROLLBACK)`, `SQLITE_FULL`…), et les écritures envoyées depuis sont
//! parties en autocommit. L'issue est alors inconnue (`CommitOutcome::Unknown`, posée ici
//! et conservée par le DBAL), comme si l'état ne peut être lu.
//!
//! Annulation côté moteur (docs/moteur-rust.md § R3.3, DOCT-106) : une instruction lâchée
//! (délai dépassé pendant `exec`, flux libéré avant sa fin) continuerait dans le fil de
//! SQLx, et la remise en état l'attendrait. Chaque connexion porte donc un rappel de
//! progression (`sqlite3_progress_handler` par l'API de SQLx, installé à l'ouverture sous
//! le verrou du handle, sans bloc unsafe) qui ne lit qu'un drapeau atomique. La remise en
//! état lève ce drapeau, obtient le verrou du handle, ce qui n'arrive qu'une fois
//! l'instruction interrompue (`SQLITE_INTERRUPT`) terminée, puis le rabaisse sous ce verrou
//! avant toute autre instruction. `sqlite3_interrupt` ne convient pas : sous le verrou,
//! plus rien ne s'exécute ; hors du verrou, le handle pourrait être fermé par le fil.
//!
//! Clé générée (docs/moteur-rust.md § R3.2) : `lastInsertId` lit
//! `sqlite3_last_insert_rowid` au moteur, sous le verrou du handle et donc après les
//! instructions déjà envoyées sur cette connexion, comme `lastInsertRowID()` en PHP.
//! 0 (aucune insertion sur cette connexion) donne `NoIdentityValue`, comme Doctrine.

use super::Result::Result as SqliteResult;
use crate::bind::bind;
use crate::error;
use doctrust_dbal::control::Control;
use doctrust_dbal::pool::Recover;
use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{CommitOutcome, DbError, DbErrorKind, Operation, Platform};
use sqlx::sqlite::SqliteConnection;
use sqlx::Connection as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Instructions de la machine virtuelle SQLite entre deux lectures du drapeau
/// d'interruption : une lecture atomique toutes les mille, soit bien moins d'une
/// milliseconde entre la demande et l'arrêt d'une instruction qui calcule. Pendant
/// l'attente d'un verrou (`busy_timeout`), le rappel n'est pas appelé : l'instruction
/// s'arrête au plus tard au terme de cette attente.
pub const INTERRUPT_CHECK_OPS: i32 = 1000;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/SQLite3/Connection.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// État de la transaction tel que la session l'a suivi : table commune aux pilotes
/// (`Control::state_after`). Un `Control::Commit` en échec est qualifié à part, d'après
/// l'état lu au moteur ([`commit_outcome_after_failure`]).
pub use doctrust_dbal::control::TransactionState;

/// Issue d'un `COMMIT` en échec, d'après l'état lu ensuite au moteur (DOCT-119).
/// Transaction encore ouverte (clé étrangère différée, `SQLITE_BUSY`) : rien à
/// qualifier, le DBAL l'annule par la remise en état. Autocommit : aucune transaction
/// n'était ouverte au `COMMIT` (close par l'appelant, ou annulée d'office par le moteur,
/// des écritures ont pu partir en autocommit depuis), l'issue est inconnue. État
/// illisible : inconnue aussi.
fn commit_outcome_after_failure(engine: Option<TransactionState>) -> Option<CommitOutcome> {
    match engine {
        Some(TransactionState::Open | TransactionState::Unknown) => None,
        Some(TransactionState::Closed) | None => Some(CommitOutcome::Unknown),
    }
}

/// Session SQLite exclusive.
#[derive(Debug)]
pub struct Connection {
    connection: SqliteConnection,
    row_buffer: usize,
    /// Session invalidée (transaction lâchée) : à remettre en état.
    dirty: bool,
    /// Instruction lâchée (futur d'`exec` abandonné, flux libéré avant sa fin) : elle
    /// peut tourner encore dans le moteur, la remise en état l'interrompt d'abord.
    abandoned: bool,
    /// Drapeau lu par le rappel de progression : levé, il interrompt l'instruction.
    interrupt: Arc<AtomicBool>,
    transaction: TransactionState,
}

impl Connection {
    /// Session sur une connexion ouverte : installe le rappel de progression qui
    /// interrompt une instruction lâchée. Une erreur (fil de SQLx arrêté) porte
    /// l'opération `Acquire`.
    pub(crate) async fn open(
        mut connection: SqliteConnection,
        row_buffer: usize,
    ) -> std::result::Result<Self, DbError> {
        let interrupt = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&interrupt);
        let mut handle = connection
            .lock_handle()
            .await
            .map_err(|e| error::from_sqlx(Operation::Acquire, e))?;
        // Signal seul : le rappel ne fait que lire le drapeau, `false` interrompt.
        handle.set_progress_handler(INTERRUPT_CHECK_OPS, move || !flag.load(Ordering::Acquire));
        drop(handle);
        Ok(Self {
            connection,
            row_buffer,
            dirty: false,
            abandoned: false,
            interrupt,
            transaction: TransactionState::Closed,
        })
    }

    /// Interrompt l'instruction lâchée, si le moteur l'exécute encore. Le verrou du
    /// handle n'est obtenu qu'après la fin de cette instruction, dans la file du fil de
    /// SQLx ; le drapeau est rabaissé sous ce verrou, avant toute autre instruction.
    /// Abandonnée en cours (futur lâché pendant l'attente du verrou), l'interruption
    /// rabaisse quand même le drapeau, par sa garde : au pire l'instruction lâchée
    /// n'est pas interrompue, mais aucune instruction suivante ne l'est à tort.
    /// `abandoned` reste levé jusqu'à la fin de la remise en état, qui la reprend.
    async fn interrupt_abandoned(&mut self) -> std::result::Result<(), DbError> {
        let lowered = Lowered(Arc::clone(&self.interrupt));
        self.interrupt.store(true, Ordering::Release);
        let handle = self.connection.lock_handle().await;
        drop(lowered);
        drop(handle.map_err(|e| error::from_sqlx(Operation::Reset, e))?);
        Ok(())
    }

    /// État de la transaction suivi par la session.
    pub fn transaction_state(&self) -> TransactionState {
        self.transaction
    }

    /// État de la transaction lu au moteur (`sqlite3_get_autocommit`) : `Closed` en
    /// autocommit, `Open` sinon. Jamais `Unknown`. La lecture passe par la file du
    /// worker de SQLx, après les instructions déjà envoyées. Une erreur (worker de SQLx
    /// arrêté) porte l'opération de l'appelant.
    pub async fn engine_transaction_state(
        &mut self,
        operation: Operation,
    ) -> std::result::Result<TransactionState, DbError> {
        let mut handle = self
            .connection
            .lock_handle()
            .await
            .map_err(|e| error::from_sqlx(operation, e))?;
        let raw = handle.as_raw_handle();
        // SAFETY: `handle` garde le verrou de SQLx pendant l'appel : le worker ne fait
        // aucun appel FFI sur ce `sqlite3`, qui reste ouvert et non nul tant que le verrou
        // vit. `sqlite3_get_autocommit` ne fait que lire un drapeau de la connexion.
        let autocommit = unsafe { libsqlite3_sys::sqlite3_get_autocommit(raw.as_ptr()) };
        drop(handle);
        Ok(if autocommit != 0 {
            TransactionState::Closed
        } else {
            TransactionState::Open
        })
    }

    /// Rowid de la dernière insertion réussie sur cette connexion, lu au moteur ; 0 si
    /// aucune. Même file et même verrou que [`Self::engine_transaction_state`].
    async fn engine_last_insert_rowid(&mut self) -> std::result::Result<i64, DbError> {
        let mut handle = self
            .connection
            .lock_handle()
            .await
            .map_err(|e| error::from_sqlx(Operation::LastInsertId, e))?;
        let raw = handle.as_raw_handle();
        // SAFETY: `handle` garde le verrou de SQLx pendant l'appel : le worker ne fait
        // aucun appel FFI sur ce `sqlite3`, qui reste ouvert et non nul tant que le verrou
        // vit. `sqlite3_last_insert_rowid` ne fait que lire un champ de la connexion.
        let rowid = unsafe { libsqlite3_sys::sqlite3_last_insert_rowid(raw.as_ptr()) };
        drop(handle);
        Ok(rowid)
    }
}

/// Garde qui rabaisse le drapeau d'interruption à sa destruction : après le verrou
/// obtenu, ou si le futur de la remise en état est lâché avant.
struct Lowered(Arc<AtomicBool>);

impl Drop for Lowered {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Remise en état décidée d'après l'état lu au moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResetAction {
    /// Le moteur est en autocommit : aucun `ROLLBACK`.
    Nothing,
    /// Transaction ouverte au moteur : `ROLLBACK` strict, puis vérification.
    Rollback,
    /// État illisible : `ROLLBACK` qui tolère l'absence de transaction.
    BlindRollback,
}

impl ResetAction {
    fn of(engine: Option<TransactionState>) -> Self {
        match engine {
            Some(TransactionState::Closed) => ResetAction::Nothing,
            Some(TransactionState::Open | TransactionState::Unknown) => ResetAction::Rollback,
            None => ResetAction::BlindRollback,
        }
    }
}

impl DriverConnection for Connection {
    type Result<'s> = SqliteResult<'s>;

    async fn exec(&mut self, query: Query) -> std::result::Result<u64, DbError> {
        let control = Control::of(Platform::Sqlite, query.getSQL());
        let bound = bind(Operation::Execute, &query)?;
        let before = self.transaction;
        // Pessimiste tant que l'issue n'est pas connue : un futur lâché en cours
        // d'attente laisse le moteur exécuter l'instruction sans que la session le sache.
        if control != Control::Other {
            self.transaction = TransactionState::Unknown;
        }
        // Levé tant que l'instruction est en vol : un futur lâché (délai dépassé) le
        // laisse levé, et la remise en état interrompt l'instruction.
        self.abandoned = true;
        let mut outcome = bound
            .execute(&mut self.connection)
            .await
            .map(|done| done.rows_affected())
            .map_err(|e| error::from_sqlx(Operation::Execute, e));
        self.abandoned = false;
        if control == Control::Commit {
            if let Err(error) = outcome {
                // Lu après le `COMMIT`, dans la file du worker ; l'état suivi reste
                // inconnu et la remise en état relira le moteur.
                let engine = self.engine_transaction_state(Operation::Execute).await.ok();
                outcome = Err(match commit_outcome_after_failure(engine) {
                    Some(unknown) => error.with_commit_outcome(unknown),
                    None => error,
                });
            }
        }
        self.transaction = control.state_after(before, outcome.is_ok());
        outcome
    }

    async fn query(&mut self, query: Query) -> std::result::Result<SqliteResult<'_>, DbError> {
        let bound = bind(Operation::Query, &query)?;
        let expected = query.expected().cloned();
        // Emprunts disjoints pour toute la durée du flux : la connexion pour les
        // lignes, le drapeau pour signaler un abandon.
        let Self {
            connection,
            row_buffer,
            abandoned,
            ..
        } = self;
        Ok(SqliteResult::new(
            bound.fetch(connection),
            expected,
            *row_buffer,
            abandoned,
        ))
    }

    async fn lastInsertId(&mut self) -> std::result::Result<i64, DbError> {
        match self.engine_last_insert_rowid().await? {
            0 => Err(DbError::new(
                Operation::LastInsertId,
                DbErrorKind::NoIdentityValue,
            )),
            rowid => Ok(rowid),
        }
    }
}

impl Recover for Connection {
    fn needs_reset(&self) -> bool {
        self.dirty || self.abandoned || self.transaction != TransactionState::Closed
    }

    async fn reset(&mut self) -> std::result::Result<(), DbError> {
        if self.abandoned {
            self.interrupt_abandoned().await?;
        }
        if self.needs_reset() {
            let engine = self.engine_transaction_state(Operation::Reset).await.ok();
            match ResetAction::of(engine) {
                ResetAction::Nothing => {}
                ResetAction::Rollback => {
                    sqlx::query("ROLLBACK")
                        .execute(&mut self.connection)
                        .await
                        .map_err(|e| error::from_sqlx(Operation::Reset, e))?;
                    // Une session dont la transaction survit au ROLLBACK est écartée.
                    // Garde non couverte par un test : la provoquer suppose un moteur fautif.
                    if self.engine_transaction_state(Operation::Reset).await?
                        != TransactionState::Closed
                    {
                        return Err(DbError::new(
                            Operation::Reset,
                            DbErrorKind::TransactionState,
                        ));
                    }
                }
                ResetAction::BlindRollback => {
                    // Avec SQLx 0.9.1, la lecture n'échoue que si le worker est arrêté :
                    // ce ROLLBACK échoue alors aussi, et le pool écarte la session.
                    // La tolérance de SQLITE_ERROR ne vaut que pour un autre échec futur.
                    let rollback = sqlx::query("ROLLBACK").execute(&mut self.connection).await;
                    match rollback {
                        Ok(_) => {}
                        // Aucune transaction active : close par un échec de fin, jamais
                        // ouverte, ou annulée d'office par SQLite (SQLITE_FULL, IOERR…).
                        Err(e) if error::engine_code(&e) == Some(error::GENERIC) => {}
                        Err(e) => return Err(error::from_sqlx(Operation::Reset, e)),
                    }
                }
            }
            self.transaction = TransactionState::Closed;
        }
        self.connection
            .ping()
            .await
            .map_err(|e| error::from_sqlx(Operation::Reset, e))?;
        self.dirty = false;
        self.abandoned = false;
        Ok(())
    }

    fn invalidate(&mut self) {
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{commit_outcome_after_failure, ResetAction, TransactionState};
    use doctrust_dbal::control::{self, Control};
    use doctrust_dbal::{CommitOutcome, Platform};

    /// Classement du pilote : table de `doctrust_dbal::control`, grammaire SQLite.
    fn of(sql: &str) -> Control {
        Control::of(Platform::Sqlite, sql)
    }

    #[test]
    fn control_statements_are_recognised() {
        assert_eq!(of("BEGIN"), Control::Begin);
        assert_eq!(of("begin immediate;"), Control::Begin);
        assert_eq!(of("COMMIT"), Control::Commit);
        assert_eq!(of("end;"), Control::Commit);
        assert_eq!(of("ROLLBACK"), Control::End);
        assert_eq!(of("ROLLBACK TO SAVEPOINT sp1"), Control::Nested);
        assert_eq!(of("SAVEPOINT sp1"), Control::Nested);
        assert_eq!(of("RELEASE SAVEPOINT sp1"), Control::Nested);
        assert_eq!(of("INSERT INTO t VALUES (1)"), Control::Other);
        // Mots lus par doctrust_dbal::control : commentaires sautés, jetons délimités.
        assert_eq!(of("/* fin */ COMMIT"), Control::Commit);
        assert_eq!(of("-- annulation\nROLLBACK"), Control::End);
        assert_eq!(of("COMMIT -- fin"), Control::Commit);
        assert_eq!(of("SAVEPOINT\"sp 1\""), Control::Nested);
        assert_eq!(of("SELECT 'COMMIT'"), Control::Other);
        // `--` finit au seul `\n` sous SQLite : tout le texte est un commentaire.
        assert_eq!(of("-- x\rCOMMIT"), Control::Other);
    }

    /// DOCT-121 : le pilote lit la grammaire SQLite. Les formes propres à PostgreSQL
    /// (`WORK`, `CHAIN`, `ABORT`, `START`), que SQLite refuse, restent ambiguës.
    #[test]
    fn long_forms_follow_the_sqlite_grammar() {
        assert_eq!(of("COMMIT TRANSACTION"), Control::Commit);
        assert_eq!(of("end transaction;"), Control::Commit);
        assert_eq!(of("ROLLBACK TRANSACTION"), Control::End);
        assert_eq!(of("BEGIN EXCLUSIVE TRANSACTION"), Control::Begin);
        for sql in [
            "COMMIT WORK",
            "ROLLBACK AND NO CHAIN",
            "ABORT",
            "START TRANSACTION",
        ] {
            assert_eq!(of(sql), Control::Ambiguous, "{sql}");
        }
    }

    /// Ce que le refus de DOCT-120 laisse passer n'est jamais une instruction de contrôle
    /// pour le pilote, ni reconnue ni ambiguë : le pilote et la garde lisent le même
    /// texte (blancs ASCII seulement, mêmes commentaires, mêmes littéraux), et une
    /// écriture ne demande pas de remise en état.
    #[test]
    fn what_the_guard_accepts_is_never_classified_as_control() {
        for sql in [
            "COMMIT\u{a0}",
            "\u{a0}END",
            "\u{85}COMMIT",
            "END\u{2028}",
            "-- x\rCOMMIT",
            "\"COMMIT\"",
            "COMMIT$x",
            "begin_at",
            "SELECT 'COMMIT'",
            "INSERT OR ROLLBACK INTO t VALUES (1)",
            "INSERT INTO t VALUES (1, 'a;b')",
            "SELECT 1; SELECT 2",
        ] {
            assert!(
                !control::is_transaction_control(Platform::Sqlite, sql),
                "{sql:?}"
            );
            assert_eq!(of(sql), Control::Other, "{sql:?}");
        }
    }

    #[test]
    fn other_control_forms_make_the_state_unknown() {
        for sql in [
            "ROLLBACK TRANSACTION TO SAVEPOINT sp1",
            "ROLLBACK WORK TO sp1",
            "COMMIT AND CHAIN",
            "COMMIT TRANSACTION t1",
            "SELECT 1; BEGIN",
        ] {
            assert_eq!(of(sql), Control::Ambiguous, "{sql}");
            assert_eq!(
                of(sql).state_after(TransactionState::Open, true),
                TransactionState::Unknown
            );
        }
        assert_eq!(
            of("SAVEPOINT sp1").state_after(TransactionState::Closed, true),
            TransactionState::Unknown,
            "savepoint hors transaction"
        );
        assert_eq!(
            of("BEGIN").state_after(TransactionState::Closed, false),
            TransactionState::Closed
        );
    }

    #[test]
    fn the_engine_state_decides_the_reset() {
        assert_eq!(
            ResetAction::of(Some(TransactionState::Closed)),
            ResetAction::Nothing,
            "autocommit lu au moteur : aucun ROLLBACK"
        );
        assert_eq!(
            ResetAction::of(Some(TransactionState::Open)),
            ResetAction::Rollback
        );
        assert_eq!(
            ResetAction::of(Some(TransactionState::Unknown)),
            ResetAction::Rollback
        );
        assert_eq!(
            ResetAction::of(None),
            ResetAction::BlindRollback,
            "état illisible : ROLLBACK toléré"
        );
    }

    /// DOCT-119 : seul un `COMMIT` en échec qui laisse la transaction ouverte peut être
    /// annulé avec certitude par la remise en état.
    #[test]
    fn a_failed_commit_without_an_open_transaction_has_an_unknown_outcome() {
        assert_eq!(
            commit_outcome_after_failure(Some(TransactionState::Open)),
            None,
            "transaction ouverte : annulée par la remise en état"
        );
        assert_eq!(
            commit_outcome_after_failure(Some(TransactionState::Unknown)),
            None
        );
        assert_eq!(
            commit_outcome_after_failure(Some(TransactionState::Closed)),
            Some(CommitOutcome::Unknown),
            "autocommit : des écritures ont pu partir"
        );
        assert_eq!(
            commit_outcome_after_failure(None),
            Some(CommitOutcome::Unknown),
            "état illisible"
        );
    }
}
