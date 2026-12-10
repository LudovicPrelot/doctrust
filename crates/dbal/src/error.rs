//! Erreurs du modèle des valeurs et des opérations (docs/moteur-rust.md § R2.1 à R2.3).
//!
//! Module propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`. Un message nomme le pilote, les types et les
//! colonnes, jamais une valeur liée.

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
    fn label(self) -> &'static str {
        match self {
            Self::TypeMismatch => "type incompatible",
            Self::Overflow => "dépassement",
            Self::Malformed => "valeur mal formée",
            Self::Unsupported => "type non pris en charge",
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
        write!(
            f,
            "conversion refusée ({}) : {}, attendu {}",
            self.kind.label(),
            self.driver,
            self.expected
        )?;
        match self.found {
            Some(found) => write!(f, ", reçu {found}"),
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
                write!(f, "colonne {index} hors de la ligne ({len} colonnes)")
            }
            Self::Unknown { name } => write!(f, "colonne inconnue « {name} »"),
            Self::Ambiguous { name, positions } => {
                let positions: Vec<String> = positions.iter().map(usize::to_string).collect();
                write!(
                    f,
                    "colonne ambiguë « {name} » : positions {}",
                    positions.join(", ")
                )
            }
            Self::CountMismatch { columns, values } => {
                write!(f, "{values} valeurs pour {columns} colonnes")
            }
            Self::TypeMismatch {
                position,
                expected,
                found,
            } => write!(f, "colonne {position} : attendu {expected}, reçu {found}"),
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
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPosition { position } => {
                write!(
                    f,
                    "position de paramètre invalide : {position} (à partir de 1)"
                )
            }
            Self::MissingParameter { position } => {
                write!(f, "paramètre {position} non lié")
            }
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
}

/// Issue d'un `COMMIT` en échec ; un `commit` qui rend `Ok` est validé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommitOutcome {
    /// Le moteur a refusé la validation : la transaction est annulée avec certitude.
    RolledBack,
    /// La connexion est tombée pendant le `COMMIT` : la transaction a pu être
    /// validée ou non. La session est invalidée ; l'état se vérifie dans une
    /// nouvelle connexion.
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

    /// Même erreur, avec l'issue du `COMMIT` qui l'a produite.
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
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "échec de {:?} ({:?})", self.operation, self.kind)?;
        if let Some(code) = &self.code {
            write!(f, ", code {code}")?;
        }
        if let Some(outcome) = self.commit_outcome {
            write!(f, ", issue du commit : {outcome:?}")?;
        }
        if let Some(cleanup) = &self.cleanup {
            write!(f, " ; nettoyage : {cleanup}")?;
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
