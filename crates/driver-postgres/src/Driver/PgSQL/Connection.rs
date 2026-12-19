//! Miroir de `src/Driver/PgSQL/Connection.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json` : la session PostgreSQL
//! concrétise `Driver::Connection` (`exec`, `query`) et `pool::Recover` du contrat R2.
//! Aucune parité avec la connexion PHP n'est revendiquée.
//!
//! Remise en état (docs/moteur-rust.md § R2.3 et R3.1) : la session suit la transaction
//! ouverte par les instructions de contrôle que lui envoie `transaction.rs` (`BEGIN`,
//! `COMMIT`, `ROLLBACK`, savepoints). L'état devient inconnu pendant l'attente d'une
//! instruction de contrôle (futur lâché), après un `COMMIT` ou un `ROLLBACK` en échec, et
//! pour toute autre forme de contrôle. Un flux abandonné, une transaction lâchée ou un état
//! non clos la signale ; la remise en état envoie alors `ROLLBACK` et vérifie la
//! connexion (`ping`). Hors transaction, PostgreSQL répond à ce
//! `ROLLBACK` par un simple avertissement.
//!
//! Contrairement à SQLite (DOCT-100), l'état n'est pas lu au moteur : SQLx 0.9.1 garde
//! privé l'état de transaction de `ReadyForQuery` (`in_transaction` est `pub(crate)`), et
//! `is_in_transaction` ne voit que les transactions ouvertes par SQLx. Le `ROLLBACK`
//! reste donc systématique (docs/moteur-rust.md § R3.1).
//!
//! `COMMIT` vérifié (DOCT-119) : `COMMIT` et `END` partent sous la forme
//! `SAVEPOINT doctrust_commit; COMMIT`, en un seul message, pour que `Ok` signifie
//! « validé par le serveur ». Le savepoint échoue, et le `COMMIT` n'est pas exécuté, dans
//! deux cas (`TransactionState`) :
//! - transaction avortée par une instruction en échec (`25P02`) : le DBAL en fait un
//!   `COMMIT` refusé, annulé avec certitude, et remet la session en état ;
//! - aucune transaction ouverte (`25P01`) : close par l'appelant, dont les écritures ont
//!   pu partir en autocommit. L'issue est inconnue (`CommitOutcome::Unknown`, posée ici
//!   et conservée par le DBAL), jamais « annulée » ni « validée ».
//!
//! Aucun aller-retour de plus. Écart assumé avec Doctrine, dont le pilote PgSQL envoie
//! `COMMIT` seul et ne lit pas l'étiquette `ROLLBACK` qu'il reçoit alors : un `COMMIT`
//! brut hors transaction est ici refusé, comme sous SQLite. Seuls `COMMIT` et `END` sans
//! autre mot sont vérifiés (blancs et commentaires sautés par `doctrust_dbal::control`) :
//! les formes longues (`COMMIT WORK`, `COMMIT TRANSACTION`, `END TRANSACTION`) sont
//! classées ambiguës et partent telles quelles (DOCT-121). Dans une `Transaction`, le DBAL
//! refuse toute instruction de contrôle de l'appelant avant envoi (DOCT-120) : ce
//! classement ne sert qu'à ses propres instructions et à `Lease::exec`.
//!
//! Annulation côté serveur (docs/moteur-rust.md § R3.3, DOCT-106) : une instruction
//! lâchée (délai dépassé pendant `exec`, flux libéré avant sa fin) continuerait sur le
//! serveur, et SQLx en attendrait la fin avant tout autre échange. La remise en état
//! l'annule d'abord par `pg_cancel_backend`, depuis une connexion annexe ouverte avec les
//! mêmes options et sous le même rôle (aucun privilège requis), puis lit la réponse
//! qu'elle laisse. Courses résiduelles, toutes pessimistes : une instruction lâchée avant
//! même son envoi part au premier échange suivant, après l'annulation, qu'elle ne voit
//! pas, et la remise en état l'attend (borne : délai d'acquisition du pool) ; une
//! annulation qui tomberait sur l'échange suivant fait échouer la remise en état, et le
//! pool écarte la session. La connexion annexe occupe un emplacement de
//! `max_connections` et paie une authentification : sur un serveur saturé, l'annulation
//! échoue et la session est écartée puis rouverte. Le pid visé est celui d'une session
//! dont la socket est encore ouverte, donc vivante : il ne peut pas désigner un autre
//! client.

use super::Result::Result as PgResult;
use crate::bind::bind;
use crate::error;
use doctrust_dbal::control;
use doctrust_dbal::pool::Recover;
use doctrust_dbal::Driver::Connection::Connection as DriverConnection;
use doctrust_dbal::Query::Query;
use doctrust_dbal::{CommitOutcome, DbError, DbErrorKind, Operation, Platform};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::Connection as _;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Driver/PgSQL/Connection.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// État de la transaction tel que la session l'a suivi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionState {
    Closed,
    Open,
    /// Un `COMMIT` ou un `ROLLBACK` a échoué : la transaction peut être close ou non.
    Unknown,
}

/// Instruction de contrôle de transaction reconnue dans le SQL envoyé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    /// `BEGIN` (et ses modes SQLite) : ouvre la transaction.
    Begin,
    /// `COMMIT` ou `END` seuls : la valident, envoyés sous la forme vérifiée
    /// [`COMMIT_IF_HEALTHY`].
    Commit,
    /// `ROLLBACK` seul : l'annule.
    End,
    /// Forme imbriquée émise par `transaction.rs` (`SAVEPOINT spN`, `RELEASE SAVEPOINT spN`,
    /// `ROLLBACK TO SAVEPOINT spN`) : ne change rien dans une transaction ouverte.
    Nested,
    /// Autre forme de contrôle, ou plusieurs instructions : l'état devient inconnu.
    Ambiguous,
    Other,
}

/// `COMMIT` vérifié par le serveur, en un seul message simple (DOCT-119). Sur une
/// transaction avortée, PostgreSQL répondrait au `COMMIT` seul par `ROLLBACK` sans erreur,
/// et hors transaction par un simple avertissement. Le savepoint qui le précède échoue
/// alors (`25P02`, `25P01`), et le serveur abandonne le reste du message : le `COMMIT`
/// n'est exécuté que dans une transaction saine, et son succès vaut validation.
const COMMIT_IF_HEALTHY: &str = "SAVEPOINT doctrust_commit; COMMIT";

/// SQLSTATE `no_active_sql_transaction` : le `COMMIT` vérifié n'a trouvé aucune
/// transaction ouverte, son issue est inconnue.
const NO_ACTIVE_TRANSACTION: &str = "25P01";

impl Control {
    /// Classement par les mots de tête que lit `doctrust_dbal::control`, partagé avec le
    /// refus de `Transaction` (DOCT-120) : blancs et commentaires sautés, littéraux et
    /// identifiants délimités en un seul jeton.
    fn of(sql: &str) -> Self {
        let statement = control::trim(sql).trim_end_matches(';');
        if statement.contains(';') {
            return Control::Ambiguous;
        }
        let words = control::leading_words(Platform::Postgres, statement, 5);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["BEGIN"] | ["BEGIN", "DEFERRED" | "IMMEDIATE" | "EXCLUSIVE"] => Control::Begin,
            ["COMMIT"] | ["END"] => Control::Commit,
            ["ROLLBACK"] => Control::End,
            ["SAVEPOINT", _] | ["RELEASE", "SAVEPOINT", _] | ["ROLLBACK", "TO", "SAVEPOINT", _] => {
                Control::Nested
            }
            [first, ..] if control::KEYWORDS.contains(first) => Control::Ambiguous,
            _ => Control::Other,
        }
    }

    /// État de transaction après l'instruction, d'après l'état antérieur et son issue.
    fn after(self, before: TransactionState, succeeded: bool) -> TransactionState {
        match (self, succeeded) {
            (Control::Begin, true) => TransactionState::Open,
            (Control::Begin, false) => before,
            (Control::Commit | Control::End, true) => TransactionState::Closed,
            (Control::Commit | Control::End, false) => TransactionState::Unknown,
            (Control::Nested, _) if before == TransactionState::Open => TransactionState::Open,
            (Control::Nested | Control::Ambiguous, _) => TransactionState::Unknown,
            (Control::Other, _) => before,
        }
    }
}

/// Session PostgreSQL exclusive.
#[derive(Debug)]
pub struct Connection {
    connection: PgConnection,
    /// Session invalidée (transaction lâchée) : à remettre en état.
    dirty: bool,
    /// Instruction lâchée (futur d'`exec` abandonné, flux libéré avant sa fin) : elle
    /// peut tourner encore sur le serveur, la remise en état l'annule d'abord.
    abandoned: bool,
    canceller: Canceller,
    transaction: TransactionState,
}

/// Lignes que l'adaptateur retient entre le serveur et l'appelant : une, lue à la
/// demande. Le tampon de réception de SQLx (octets du protocole) s'y ajoute.
pub const ROW_BUFFER: usize = 1;

/// Annulation de la requête en cours d'une session depuis une connexion annexe
/// (`pg_cancel_backend`), ouverte avec les options de la session et sous son rôle.
/// SQLx 0.9.1 garde privée la clé du `CancelRequest` du protocole (`process_id`,
/// `secret_key`).
pub(crate) struct Canceller {
    options: Arc<PgConnectOptions>,
    /// `pg_backend_pid()` de la session, lu à l'ouverture.
    pid: i32,
    connect_timeout: Duration,
}

/// Ni utilisateur ni mot de passe : seul le processus serveur visé.
impl fmt::Debug for Canceller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Canceller").field("pid", &self.pid).finish()
    }
}

impl Canceller {
    /// Demande l'annulation de la requête en cours du processus serveur. Un processus
    /// inactif l'ignore. Une connexion annexe impossible, ou une demande refusée
    /// (`false`), échoue : le pool écarte la session plutôt que d'attendre sa requête.
    async fn cancel(&self) -> std::result::Result<(), DbError> {
        let opening = PgConnection::connect_with(&self.options);
        let mut side = tokio::time::timeout(self.connect_timeout, opening)
            .await
            .map_err(|_| DbError::new(Operation::Reset, DbErrorKind::Timeout))?
            .map_err(|e| error::from_sqlx(Operation::Reset, e))?;
        let sent = sqlx::query_scalar::<_, bool>("SELECT pg_cancel_backend($1)")
            .bind(self.pid)
            .fetch_one(&mut side)
            .await;
        // La connexion annexe ne sert qu'à cette demande ; sa fermeture est sans enjeu.
        let _ = side.close().await;
        if sent.map_err(|e| error::from_sqlx(Operation::Reset, e))? {
            Ok(())
        } else {
            Err(DbError::new(Operation::Reset, DbErrorKind::Driver))
        }
    }
}

impl Connection {
    /// Session sur une connexion ouverte : lit son processus serveur, cible des
    /// annulations. Une erreur porte l'opération `Acquire`.
    pub(crate) async fn open(
        mut connection: PgConnection,
        options: Arc<PgConnectOptions>,
        connect_timeout: Duration,
    ) -> std::result::Result<Self, DbError> {
        let pid = sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()")
            .fetch_one(&mut connection)
            .await
            .map_err(|e| error::from_sqlx(Operation::Acquire, e))?;
        Ok(Self {
            connection,
            dirty: false,
            abandoned: false,
            canceller: Canceller {
                options,
                pid,
                connect_timeout,
            },
            transaction: TransactionState::Closed,
        })
    }

    /// État de la transaction suivi par la session.
    pub fn transaction_state(&self) -> TransactionState {
        self.transaction
    }

    /// Annule l'instruction lâchée, puis lit la réponse qu'elle laisse sur la
    /// connexion. SQLx rend l'erreur de la requête annulée (`57014`), ou celle d'une
    /// requête terminée en échec, au premier échange suivant : une erreur du serveur
    /// est donc tolérée une fois, et l'échange suivant (`ROLLBACK`, `ping`) part
    /// d'une connexion prête. Une erreur de transport échoue.
    async fn cancel_abandoned(&mut self) -> std::result::Result<(), DbError> {
        self.canceller.cancel().await?;
        match self.connection.ping().await {
            Ok(()) | Err(sqlx::Error::Database(_)) => Ok(()),
            Err(e) => Err(error::from_sqlx(Operation::Reset, e)),
        }
    }
}

impl DriverConnection for Connection {
    type Result<'s> = PgResult<'s>;

    async fn exec(&mut self, query: Query) -> std::result::Result<u64, DbError> {
        let control = Control::of(query.getSQL());
        let bound = bind(Operation::Execute, &query)?;
        let before = self.transaction;
        // Pessimiste tant que l'issue n'est pas connue : un futur lâché en cours
        // d'attente laisse le moteur exécuter l'instruction sans que la session le sache.
        if control != Control::Other {
            self.transaction = TransactionState::Unknown;
        }
        // Levé tant que l'instruction est en vol : un futur lâché (délai dépassé) le
        // laisse levé, et la remise en état annule l'instruction côté serveur.
        self.abandoned = true;
        let outcome = match control {
            Control::Commit => {
                sqlx::raw_sql(COMMIT_IF_HEALTHY)
                    .execute(&mut self.connection)
                    .await
            }
            _ => bound.execute(&mut self.connection).await,
        }
        .map(|done| done.rows_affected())
        .map_err(|e| error::from_sqlx(Operation::Execute, e))
        .map_err(|error| match control {
            // Aucune transaction ouverte : ce qu'est devenue la précédente n'est pas
            // établi (close par l'appelant, écritures parties en autocommit).
            Control::Commit if error.code() == Some(NO_ACTIVE_TRANSACTION) => {
                error.with_commit_outcome(CommitOutcome::Unknown)
            }
            _ => error,
        });
        self.abandoned = false;
        self.transaction = control.after(before, outcome.is_ok());
        outcome
    }

    async fn query(&mut self, query: Query) -> std::result::Result<PgResult<'_>, DbError> {
        let bound = bind(Operation::Query, &query)?;
        let expected = query.expected().cloned();
        // Emprunts disjoints pour toute la durée du flux : la connexion pour les
        // lignes, le drapeau pour signaler un abandon.
        let Self {
            connection,
            abandoned,
            ..
        } = self;
        Ok(PgResult::new(
            bound.fetch(connection),
            expected,
            ROW_BUFFER,
            abandoned,
        ))
    }

    /// Repli Doctrine (`SELECT LASTVAL()`), sur cette même session : dernière valeur
    /// produite par `nextval` dans la session, quelle que soit la table. Un trigger qui
    /// tire une autre séquence la fausse ; `INSERT … RETURNING` reste le chemin
    /// recommandé (docs/moteur-rust.md § R3.2). SQLSTATE `55000` (aucun `nextval` dans la
    /// session) donne `NoIdentityValue`, comme Doctrine.
    ///
    /// Dans une transaction ouverte, un `LASTVAL()` en échec l'avorterait (SQLSTATE
    /// `25P02` sur toute instruction suivante) : la lecture y est encadrée par le savepoint
    /// `doctrust_last_insert_id`, annulé en cas d'échec puis relâché, de sorte que la
    /// transaction de l'appelant reste utilisable. L'état est inconnu pendant l'opération
    /// et redevient ouvert quand le nettoyage réussit.
    async fn lastInsertId(&mut self) -> std::result::Result<i64, DbError> {
        if self.transaction != TransactionState::Open {
            return lastval(&mut self.connection).await;
        }
        self.transaction = TransactionState::Unknown;
        control(&mut self.connection, "SAVEPOINT doctrust_last_insert_id").await?;
        let value = lastval(&mut self.connection).await;
        let mut cleanup = Ok(());
        if value.is_err() {
            cleanup = control(
                &mut self.connection,
                "ROLLBACK TO SAVEPOINT doctrust_last_insert_id",
            )
            .await;
        }
        if cleanup.is_ok() {
            cleanup = control(
                &mut self.connection,
                "RELEASE SAVEPOINT doctrust_last_insert_id",
            )
            .await;
        }
        match (value, cleanup) {
            (value, Ok(())) => {
                self.transaction = TransactionState::Open;
                value
            }
            (Ok(_), Err(cleanup)) => Err(cleanup),
            (Err(error), Err(cleanup)) => Err(error.with_cleanup(cleanup)),
        }
    }
}

/// `SELECT LASTVAL()` sur la session ; `55000` donne `NoIdentityValue`.
async fn lastval(connection: &mut PgConnection) -> std::result::Result<i64, DbError> {
    sqlx::query_scalar::<_, i64>("SELECT LASTVAL()")
        .fetch_one(connection)
        .await
        .map_err(error::last_insert_id)
}

/// Instruction de savepoint propre à `lastInsertId`.
async fn control(
    connection: &mut PgConnection,
    sql: &'static str,
) -> std::result::Result<(), DbError> {
    sqlx::query(sql)
        .execute(connection)
        .await
        .map(drop)
        .map_err(|e| error::from_sqlx(Operation::LastInsertId, e))
}

impl Recover for Connection {
    fn needs_reset(&self) -> bool {
        self.dirty || self.abandoned || self.transaction != TransactionState::Closed
    }

    async fn reset(&mut self) -> std::result::Result<(), DbError> {
        if self.abandoned {
            self.cancel_abandoned().await?;
        }
        if self.needs_reset() {
            let rollback = sqlx::query("ROLLBACK").execute(&mut self.connection).await;
            // Hors transaction, PostgreSQL répond par un avertissement, pas une erreur.
            rollback.map_err(|e| error::from_sqlx(Operation::Reset, e))?;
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
    use super::{Control, TransactionState};
    use doctrust_dbal::{control, Platform};

    #[test]
    fn control_statements_are_recognised() {
        assert_eq!(Control::of("BEGIN"), Control::Begin);
        assert_eq!(Control::of("begin immediate;"), Control::Begin);
        assert_eq!(Control::of("COMMIT"), Control::Commit);
        assert_eq!(Control::of("end;"), Control::Commit);
        assert_eq!(Control::of("ROLLBACK"), Control::End);
        assert_eq!(Control::of("ROLLBACK TO SAVEPOINT sp1"), Control::Nested);
        assert_eq!(Control::of("SAVEPOINT sp1"), Control::Nested);
        assert_eq!(Control::of("RELEASE SAVEPOINT sp1"), Control::Nested);
        assert_eq!(Control::of("INSERT INTO t VALUES (1)"), Control::Other);
        // Mots lus par doctrust_dbal::control : commentaires sautés (imbriqués), jetons
        // délimités.
        assert_eq!(Control::of("/* a /* b */ c */ COMMIT"), Control::Commit);
        assert_eq!(Control::of("-- annulation\nROLLBACK"), Control::End);
        assert_eq!(Control::of("COMMIT -- fin"), Control::Commit);
        assert_eq!(Control::of("SAVEPOINT\"sp 1\""), Control::Nested);
        assert_eq!(Control::of("SELECT 'COMMIT'"), Control::Other);
        // `--` finit au `\r` comme au `\n` sous PostgreSQL, comme au serveur.
        assert_eq!(Control::of("-- x\rCOMMIT"), Control::Commit);
    }

    /// Ce que le refus de DOCT-120 laisse passer n'est jamais classé comme une
    /// instruction de contrôle : sinon `Control::Commit` substituerait un vrai
    /// `COMMIT` (`COMMIT_IF_HEALTHY`) à une instruction que le serveur aurait refusée.
    #[test]
    fn what_the_guard_accepts_is_never_classified_as_control() {
        for sql in [
            "COMMIT\u{a0}",
            "\u{a0}END",
            "\u{85}COMMIT",
            "END\u{2028}",
            "SELECT 1; COMMIT",
            "\"COMMIT\"",
            "COMMIT$x",
            "begin_at",
            "SELECT 'COMMIT'",
            "PREPARE q AS SELECT 1",
        ] {
            assert!(
                !control::is_transaction_control(Platform::Postgres, sql),
                "{sql:?}"
            );
            assert!(
                matches!(Control::of(sql), Control::Other | Control::Ambiguous),
                "{sql:?}"
            );
        }
    }

    #[test]
    fn other_control_forms_make_the_state_unknown() {
        for sql in [
            "ROLLBACK TRANSACTION TO SAVEPOINT sp1",
            "ROLLBACK WORK TO sp1",
            "COMMIT AND CHAIN",
            "START TRANSACTION",
            "BEGIN TRANSACTION",
            "SELECT 1; BEGIN",
        ] {
            assert_eq!(Control::of(sql), Control::Ambiguous, "{sql}");
            assert_eq!(
                Control::of(sql).after(TransactionState::Open, true),
                TransactionState::Unknown
            );
        }
        assert_eq!(
            Control::of("SAVEPOINT sp1").after(TransactionState::Closed, true),
            TransactionState::Unknown,
            "savepoint hors transaction"
        );
        assert_eq!(
            Control::of("BEGIN").after(TransactionState::Closed, false),
            TransactionState::Closed
        );
    }

    /// Le `COMMIT` vérifié change la forme envoyée, pas le suivi de l'état.
    #[test]
    fn a_commit_ends_the_transaction_like_a_rollback() {
        for before in [
            TransactionState::Closed,
            TransactionState::Open,
            TransactionState::Unknown,
        ] {
            for succeeded in [true, false] {
                assert_eq!(
                    Control::Commit.after(before, succeeded),
                    Control::End.after(before, succeeded),
                    "{before:?}, {succeeded}"
                );
            }
        }
        assert_eq!(
            Control::Commit.after(TransactionState::Open, false),
            TransactionState::Unknown,
            "COMMIT refusé : session à remettre en état"
        );
    }
}
