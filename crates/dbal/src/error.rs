//! Erreurs du modèle des valeurs et des opérations (docs/moteur-rust.md § R2.1 à R2.3).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. Un message nomme le pilote, les types et les
//! colonnes, jamais une valeur liée. Tout texte vient du catalogue
//! [`ErrorMessage`](crate::message::ErrorMessage).

use crate::message::{Description, ErrorMessage, Param};
use crate::value::{Platform, ValueType};
use std::fmt;

/// Catégorie d'une conversion rejetée : une seule par rejet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversionErrorKind {
    /// Le type reçu ne se convertit pas dans le type attendu.
    TypeMismatch,
    /// La valeur sort des bornes du type attendu (entier, précision, échelle).
    Overflow,
    /// La valeur a le bon type mais une forme invalide (booléen SQLite hors 0 et 1,
    /// décimal illisible, NaN refusé).
    Malformed,
    /// Le type attendu est absent de la matrice des capacités du pilote : rejet avant
    /// toute exécution.
    Unsupported,
}

impl ConversionErrorKind {
    /// Libellé de la catégorie dans le catalogue.
    pub fn message(self) -> ErrorMessage {
        match self {
            Self::TypeMismatch => ErrorMessage::ConversionTypeMismatch,
            Self::Overflow => ErrorMessage::ConversionOverflow,
            Self::Malformed => ErrorMessage::ConversionMalformed,
            Self::Unsupported => ErrorMessage::ConversionUnsupported,
        }
    }
}

/// Conversion rejetée entre une valeur et le type attendu par un pilote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionError {
    kind: ConversionErrorKind,
    driver: Platform,
    expected: ValueType,
    found: Option<ValueType>,
}

impl ConversionError {
    pub fn new(
        kind: ConversionErrorKind,
        driver: Platform,
        expected: ValueType,
        found: Option<ValueType>,
    ) -> Self {
        Self {
            kind,
            driver,
            expected,
            found,
        }
    }

    pub fn kind(&self) -> ConversionErrorKind {
        self.kind
    }

    pub fn platform(&self) -> Platform {
        self.driver
    }

    pub fn expected(&self) -> ValueType {
        self.expected
    }

    /// Type reçu, quand il est connu.
    pub fn found(&self) -> Option<ValueType> {
        self.found
    }
}

impl fmt::Display for ConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::ConversionRejected
            .write(f, &[&self.kind.message(), &self.driver, &self.expected])?;
        match &self.found {
            Some(found) => ErrorMessage::ConversionFound.write(f, &[found]),
            None => Ok(()),
        }
    }
}

impl std::error::Error for ConversionError {}

/// Accès à une colonne d'une ligne, ou construction d'une ligne, rejeté.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnError {
    /// Position hors de la ligne.
    OutOfRange { index: usize, len: usize },
    /// Aucune colonne ne porte ce nom.
    Unknown { name: String },
    /// Plusieurs colonnes portent ce nom : lire par position.
    Ambiguous { name: String, positions: Vec<usize> },
    /// Nombre de valeurs différent du nombre de colonnes.
    CountMismatch { columns: usize, values: usize },
    /// Valeur dont le type n'est pas celui de sa colonne.
    TypeMismatch {
        position: usize,
        expected: ValueType,
        found: ValueType,
    },
}

impl fmt::Display for ColumnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange { index, len } => {
                ErrorMessage::ColumnOutOfRange.write(f, &[index, len])
            }
            Self::Unknown { name } => ErrorMessage::ColumnUnknown.write(f, &[name]),
            Self::Ambiguous { name, positions } => {
                let positions: Vec<String> = positions.iter().map(usize::to_string).collect();
                ErrorMessage::ColumnAmbiguous.write(f, &[name, &positions.join(", ")])
            }
            Self::CountMismatch { columns, values } => {
                ErrorMessage::ColumnCountMismatch.write(f, &[values, columns])
            }
            Self::TypeMismatch {
                position,
                expected,
                found,
            } => ErrorMessage::ColumnTypeMismatch.write(f, &[position, expected, found]),
        }
    }
}

impl std::error::Error for ColumnError {}

/// Requête mal formée avant toute exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    /// Les positions commencent à 1.
    InvalidPosition { position: usize },
    /// Position non liée alors qu'une position plus grande l'est.
    MissingParameter { position: usize },
    /// Identifiant refusé pour la génération de SQL ; le nom n'est pas repris.
    InvalidIdentifier,
    /// Le SQL déclare `declared` paramètres, `bound` sont liés.
    ParameterCount { declared: usize, bound: usize },
    /// Position liée qu'aucun marqueur `$n` n'utilise (PostgreSQL).
    UnusedParameter { position: usize },
    /// Marqueur nommé, ou numéroté en SQLite : non pris en charge.
    UnsupportedMarker,
    /// Plus de paramètres liés que le protocole du moteur n'en transporte
    /// (PostgreSQL : 65535).
    TooManyParameters { bound: usize, limit: usize },
    /// Instruction de contrôle de transaction (`BEGIN`, `COMMIT`, `ROLLBACK`…) passée à
    /// `Transaction::exec` ou `Transaction::query` : elle fausserait l'issue de `commit`
    /// (DOCT-120). Le SQL n'est pas repris.
    TransactionControl,
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPosition { position } => {
                ErrorMessage::QueryInvalidPosition.write(f, &[position])
            }
            Self::MissingParameter { position } => {
                ErrorMessage::QueryMissingParameter.write(f, &[position])
            }
            Self::InvalidIdentifier => ErrorMessage::QueryInvalidIdentifier.write(f, &[]),
            Self::ParameterCount { declared, bound } => {
                ErrorMessage::QueryParameterCount.write(f, &[declared, bound])
            }
            Self::UnusedParameter { position } => {
                ErrorMessage::QueryUnusedParameter.write(f, &[position])
            }
            Self::UnsupportedMarker => ErrorMessage::QueryUnsupportedMarker.write(f, &[]),
            Self::TooManyParameters { bound, limit } => {
                ErrorMessage::QueryTooManyParameters.write(f, &[bound, limit])
            }
            Self::TransactionControl => ErrorMessage::QueryTransactionControl.write(f, &[]),
        }
    }
}

impl std::error::Error for QueryError {}

/// Opération du contrat DBAL pendant laquelle une erreur survient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operation {
    Acquire,
    Execute,
    Query,
    Fetch,
    Reset,
    Begin,
    Commit,
    Rollback,
    Savepoint,
    /// Lecture de la clé générée par la dernière insertion de la session.
    LastInsertId,
}

impl Operation {
    /// Libellé de l'opération dans le catalogue.
    pub fn message(self) -> ErrorMessage {
        match self {
            Self::Acquire => ErrorMessage::OperationAcquire,
            Self::Execute => ErrorMessage::OperationExecute,
            Self::Query => ErrorMessage::OperationQuery,
            Self::Fetch => ErrorMessage::OperationFetch,
            Self::Reset => ErrorMessage::OperationReset,
            Self::Begin => ErrorMessage::OperationBegin,
            Self::Commit => ErrorMessage::OperationCommit,
            Self::Rollback => ErrorMessage::OperationRollback,
            Self::Savepoint => ErrorMessage::OperationSavepoint,
            Self::LastInsertId => ErrorMessage::OperationLastInsertId,
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message().write(f, &[])
    }
}

/// Catégorie portable d'une erreur du contrat DBAL : identique pour tous les
/// pilotes, le code propre au moteur est porté à part ([`DbError::code`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DbErrorKind {
    /// Délai d'acquisition ou limite d'exécution dépassé.
    Timeout,
    /// Échec rapporté par le pilote ou le moteur, sans catégorie plus précise.
    Driver,
    /// Lecture complète au-delà de la borne fixée par l'appelant.
    BoundExceeded,
    /// Connexion perdue : l'effet de l'opération en cours n'est pas connu.
    ConnectionLost,
    /// Contrainte d'intégrité violée.
    ConstraintViolation,
    /// Conflit de sérialisation (PostgreSQL `SERIALIZABLE`).
    SerializationFailure,
    /// Interblocage détecté par le moteur.
    Deadlock,
    /// Opération refusée dans l'état courant de la transaction.
    TransactionState,
    /// Aucune clé générée à lire sur la session (Doctrine
    /// `Driver\Exception\NoIdentityValue`).
    NoIdentityValue,
}

impl DbErrorKind {
    /// Erreur transitoire : une nouvelle tentative de la transaction entière peut
    /// réussir. Le contrat ne relance jamais implicitement une écriture ; le retry
    /// documenté porte sur une transaction entière dont l'échec est établi et dont
    /// les effets externes sont rejouables. Une connexion perdue n'est pas
    /// transitoire : l'effet de l'opération n'est pas établi.
    pub fn is_transient(self) -> bool {
        matches!(self, Self::SerializationFailure | Self::Deadlock)
    }

    /// Libellé de la catégorie dans le catalogue.
    pub fn message(self) -> ErrorMessage {
        match self {
            Self::Timeout => ErrorMessage::KindTimeout,
            Self::Driver => ErrorMessage::KindDriver,
            Self::BoundExceeded => ErrorMessage::KindBoundExceeded,
            Self::ConnectionLost => ErrorMessage::KindConnectionLost,
            Self::ConstraintViolation => ErrorMessage::KindConstraintViolation,
            Self::SerializationFailure => ErrorMessage::KindSerializationFailure,
            Self::Deadlock => ErrorMessage::KindDeadlock,
            Self::TransactionState => ErrorMessage::KindTransactionState,
            Self::NoIdentityValue => ErrorMessage::KindNoIdentityValue,
        }
    }
}

impl fmt::Display for DbErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message().write(f, &[])
    }
}

/// Cause d'une [`DbError`] rapportée par un moteur ou par son client, réduite à des
/// identifiants : moteur, famille de l'échec, code (SQLSTATE PostgreSQL, code étendu
/// SQLite) et contrainte nommée. Jamais le message ni le détail du moteur, qui peuvent
/// recopier des valeurs liées (`Key (id)=(…) already exists`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineFault {
    platform: Platform,
    family: &'static str,
    code: Option<String>,
    constraint: Option<String>,
}

impl EngineFault {
    /// `family` nomme l'origine côté client : `database`, `io`, `protocol`, `decode`…
    pub fn new(platform: Platform, family: &'static str) -> Self {
        Self {
            platform,
            family,
            code: None,
            constraint: None,
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// Nom de schéma de la contrainte en cause, sans valeur.
    pub fn with_constraint(mut self, constraint: impl Into<String>) -> Self {
        let constraint = constraint.into();
        // Un nom vide n'est pas une contrainte nommée.
        self.constraint = (!constraint.is_empty()).then_some(constraint);
        self
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }

    pub fn family(&self) -> &'static str {
        self.family
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn constraint(&self) -> Option<&str> {
        self.constraint.as_deref()
    }
}

impl fmt::Display for EngineFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ErrorMessage::EngineFault.write(f, &[&self.platform, &self.family])?;
        if let Some(code) = &self.code {
            let label = match self.platform {
                Platform::Postgres => "SQLSTATE",
                Platform::Sqlite => "code",
            };
            ErrorMessage::EngineCode.write(f, &[&label, code])?;
        }
        match &self.constraint {
            Some(constraint) => ErrorMessage::EngineConstraint.write(f, &[constraint]),
            None => Ok(()),
        }
    }
}

impl std::error::Error for EngineFault {}

/// Issue d'un `COMMIT` en échec ; un `commit` qui rend `Ok` est validé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommitOutcome {
    /// Le moteur a refusé la validation d'une transaction ouverte : elle est annulée
    /// avec certitude.
    RolledBack,
    /// L'issue n'a pas pu être établie : connexion perdue ou délai dépassé pendant le
    /// `COMMIT`, ou aucune transaction ouverte à ce moment (close par l'appelant ou
    /// annulée par le moteur, des écritures ont pu partir en autocommit, DOCT-119). La
    /// transaction a pu être validée ou non. La session est invalidée ; l'état se vérifie
    /// dans une nouvelle connexion.
    Unknown,
}

/// Erreur d'une opération du contrat DBAL.
///
/// Elle porte l'opération, une catégorie portable, le code moteur éventuel, la
/// chaîne des causes et, quand un nettoyage (rollback) a lui aussi échoué, l'erreur
/// de ce nettoyage : l'erreur d'origine reste l'erreur principale. Elle ne retient
/// ni SQL, ni valeur liée, ni identifiant d'accès.
#[derive(Debug)]
pub struct DbError {
    operation: Operation,
    kind: DbErrorKind,
    code: Option<String>,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
    cleanup: Option<Box<DbError>>,
    commit_outcome: Option<CommitOutcome>,
}

impl DbError {
    pub fn new(operation: Operation, kind: DbErrorKind) -> Self {
        Self {
            operation,
            kind,
            code: None,
            source: None,
            cleanup: None,
            commit_outcome: None,
        }
    }

    /// Même erreur, avec l'issue du `COMMIT` qui l'a produite. Un pilote qui ne peut pas
    /// établir l'issue d'un `COMMIT` refusé (aucune transaction ouverte) la qualifie
    /// d'inconnue ; [`crate::transaction::Transaction::commit`] la conserve (DOCT-119).
    pub fn with_commit_outcome(mut self, outcome: CommitOutcome) -> Self {
        self.commit_outcome = Some(outcome);
        self
    }

    /// Issue d'un `COMMIT` envoyé puis en échec ; `None` si aucun `COMMIT` n'a été
    /// envoyé (refus préalable, autre opération).
    pub fn commit_outcome(&self) -> Option<CommitOutcome> {
        self.commit_outcome
    }

    /// Voir [`DbErrorKind::is_transient`].
    pub fn is_transient(&self) -> bool {
        self.kind.is_transient()
    }

    /// Même erreur, causée par `source`.
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// Même erreur, avec le code du moteur (SQLSTATE PostgreSQL, code étendu SQLite).
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// Même erreur, avec l'échec du nettoyage qui l'a suivie.
    pub fn with_cleanup(mut self, cleanup: DbError) -> Self {
        self.cleanup = Some(Box::new(cleanup));
        self
    }

    pub fn operation(&self) -> Operation {
        self.operation
    }

    pub fn kind(&self) -> DbErrorKind {
        self.kind
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// Échec du nettoyage (rollback) survenu après cette erreur.
    pub fn cleanup(&self) -> Option<&DbError> {
        self.cleanup.as_deref()
    }

    /// Chaîne des causes, de la cause directe à la cause racine.
    pub fn causes(&self) -> impl Iterator<Item = &(dyn std::error::Error + 'static)> {
        std::iter::successors(std::error::Error::source(self), |cause| cause.source())
    }

    /// Cause directe rapportée par le moteur, s'il y en a une.
    pub fn engine_fault(&self) -> Option<&EngineFault> {
        self.source.as_deref()?.downcast_ref::<EngineFault>()
    }

    /// Message du catalogue qui décrit cette erreur : le premier cas ciblé qui
    /// s'applique, à défaut le générique (opération et catégorie).
    pub fn message(&self) -> ErrorMessage {
        self.describe().message
    }

    /// Message et paramètres de cette erreur : seule décision de wording du DBAL.
    /// Le rendu complet ajoute le code moteur puis l'erreur de nettoyage (voir
    /// [`crate::message`]).
    pub fn describe(&self) -> Description<'_> {
        let operation = Param::Label(self.operation.message());
        let kind = Param::Label(self.kind.message());
        let fault = self.engine_fault();
        let constraint = fault.and_then(EngineFault::constraint);
        let (message, params) = match (self.commit_outcome, self.kind, constraint) {
            (Some(CommitOutcome::Unknown), _, _) => {
                (ErrorMessage::CommitOutcomeUnknown, vec![kind])
            }
            (_, kind_, _) if kind_.is_transient() => {
                (ErrorMessage::ErrorTransient, vec![operation, kind])
            }
            (Some(CommitOutcome::RolledBack), DbErrorKind::ConstraintViolation, Some(name)) => {
                (ErrorMessage::CommitConstraint, vec![Param::Raw(name)])
            }
            (Some(CommitOutcome::RolledBack), _, _) => (ErrorMessage::CommitRolledBack, vec![kind]),
            (None, DbErrorKind::Timeout, _)
                if fault.is_some_and(|fault| {
                    fault.platform() == Platform::Sqlite && fault.family() == "database"
                }) =>
            {
                (ErrorMessage::SqliteBusy, vec![operation])
            }
            (None, DbErrorKind::Timeout, _)
                if self.operation == Operation::Acquire && fault.is_none() =>
            {
                (ErrorMessage::PoolAcquireTimeout, vec![])
            }
            (None, DbErrorKind::ConstraintViolation, Some(name)) => (
                ErrorMessage::ErrorConstraint,
                vec![operation, Param::Raw(name)],
            ),
            _ => (ErrorMessage::ErrorGeneric, vec![operation, kind]),
        };
        Description { message, params }
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.describe().fmt(f)?;
        if let Some(code) = &self.code {
            ErrorMessage::ErrorCode.write(f, &[code])?;
        }
        if let Some(cleanup) = &self.cleanup {
            ErrorMessage::ErrorCleanup.write(f, &[cleanup])?;
        }
        Ok(())
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}
