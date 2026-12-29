//! Catalogue unique des messages d'erreur du DBAL et des pilotes (docs/moteur-rust.md
//! § R2.3). Fichier propre au projet, déclaré dans `project_files` de
//! `contracts/compat/php/file-map.json`.
//!
//! Chaque cas d'[`ErrorMessage`] porte, comme un enum PHP adossé à une chaîne, une clé
//! stable (`dbal.<domaine>.<cas>`, réutilisable par la façade PHP), un gabarit en
//! français et son arité : le nombre de marqueurs `%s`, remplacés dans l'ordre par les
//! paramètres. `%%` produit un `%`. Les cas génériques couvrent toute erreur ; les cas
//! ciblés donnent un message plus précis et l'action à mener.
//!
//! Un paramètre est un identifiant (opération, catégorie, moteur, code, contrainte,
//! position, nom de colonne ou de type), jamais une valeur liée, un fragment de SQL ni
//! un message du moteur. [`Description`] livre un message avec ses paramètres, les
//! libellés gardant leur clé ([`Param::Label`]) pour une traduction par clé.
//!
//! Fragments : quelques cas (`dbal.error.code`, `dbal.error.cleanup`,
//! `dbal.engine.code`, `dbal.engine.constraint`, `dbal.conversion.found`) commencent
//! par « , » ou « ; » et suivent un message principal, dans cet ordre :
//! - `DbError` : sa description, puis `dbal.error.code` si un code moteur est connu,
//!   puis `dbal.error.cleanup` avec le rendu complet de l'erreur de nettoyage ;
//! - `EngineFault` : `dbal.engine.fault`, puis `dbal.engine.code`, puis
//!   `dbal.engine.constraint` ;
//! - `ConversionError` : `dbal.conversion.rejected`, puis `dbal.conversion.found`.

use std::fmt::{self, Display};

/// Déclare l'enum `ErrorMessage` d'un catalogue. Interne au projet, partagée avec
/// `doctrust-orm`, dont les clés commencent par `orm.` (docs/moteur-rust.md § R4.1).
#[doc(hidden)]
#[macro_export]
macro_rules! catalogue {
    ($($case:ident => ($key:literal, $template:literal, $arity:literal),)+) => {
        /// Message d'erreur du catalogue.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ErrorMessage {
            $($case,)+
        }

        impl ErrorMessage {
            /// Tous les cas, dans l'ordre de déclaration.
            pub const ALL: &'static [ErrorMessage] = &[$(ErrorMessage::$case,)+];

            /// Clé stable, `<paquet>.<domaine>.<cas>`.
            pub fn key(self) -> &'static str {
                match self {
                    $(ErrorMessage::$case => $key,)+
                }
            }

            /// Gabarit en français, à marqueurs `%s`.
            pub fn template(self) -> &'static str {
                match self {
                    $(ErrorMessage::$case => $template,)+
                }
            }

            /// Nombre de paramètres attendus.
            pub fn arity(self) -> usize {
                match self {
                    $(ErrorMessage::$case => $arity,)+
                }
            }

            /// Écrit le message, ses `%s` remplacés dans l'ordre par `args`.
            pub fn write(
                self,
                out: &mut impl ::std::fmt::Write,
                args: &[&dyn ::std::fmt::Display],
            ) -> ::std::fmt::Result {
                debug_assert_eq!(
                    args.len(),
                    self.arity(),
                    "{} attend {} paramètre(s)",
                    self.key(),
                    self.arity()
                );
                $crate::message::write_template(out, self.template(), args)
            }

            /// Message rendu dans une chaîne.
            pub fn render(self, args: &[&dyn ::std::fmt::Display]) -> String {
                let mut out = String::new();
                // Écrire dans une String n'échoue que si un paramètre échoue lui-même.
                let _ = self.write(&mut out, args);
                out
            }
        }

        impl ::std::fmt::Display for ErrorMessage {
            /// Gabarit brut, marqueurs compris (`%%` rendu `%`) : le libellé d'un cas sans
            /// paramètre. Pour un cas paramétré, passer par [`ErrorMessage::write`].
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                $crate::message::write_template(f, self.template(), &[])
            }
        }
    };
}

catalogue! {
    // Libellés des opérations du contrat.
    OperationAcquire => ("dbal.operation.acquire", "acquisition d'une connexion", 0),
    OperationExecute => ("dbal.operation.execute", "exécution", 0),
    OperationQuery => ("dbal.operation.query", "requête", 0),
    OperationFetch => ("dbal.operation.fetch", "lecture d'une ligne", 0),
    OperationReset => ("dbal.operation.reset", "remise en état de la session", 0),
    OperationBegin => ("dbal.operation.begin", "ouverture de la transaction", 0),
    OperationCommit => ("dbal.operation.commit", "validation de la transaction", 0),
    OperationRollback => ("dbal.operation.rollback", "annulation de la transaction", 0),
    OperationSavepoint => ("dbal.operation.savepoint", "point de sauvegarde", 0),
    OperationLastInsertId => ("dbal.operation.last_insert_id", "lecture de la clé générée", 0),
    // Libellés des catégories portables.
    KindTimeout => ("dbal.kind.timeout", "délai dépassé", 0),
    KindDriver => ("dbal.kind.driver", "échec du pilote", 0),
    KindBoundExceeded => ("dbal.kind.bound_exceeded", "borne de lecture dépassée", 0),
    KindConnectionLost => ("dbal.kind.connection_lost", "connexion perdue", 0),
    KindConstraintViolation => ("dbal.kind.constraint_violation", "contrainte d'intégrité violée", 0),
    KindSerializationFailure => ("dbal.kind.serialization_failure", "conflit de sérialisation", 0),
    KindDeadlock => ("dbal.kind.deadlock", "interblocage", 0),
    KindTransactionState => ("dbal.kind.transaction_state", "opération refusée dans l'état de la transaction", 0),
    KindNoIdentityValue => ("dbal.kind.no_identity_value", "aucune clé générée sur cette session", 0),
    // Erreur d'opération : générique, puis ciblés.
    ErrorGeneric => ("dbal.error.generic", "%s : %s", 2),
    ErrorTransient => ("dbal.error.transient", "%s : %s ; la transaction entière peut être rejouée", 2),
    ErrorConstraint => ("dbal.error.constraint", "%s : contrainte %s violée", 2),
    CommitOutcomeUnknown => ("dbal.commit.outcome_unknown", "validation de la transaction : %s, issue inconnue ; vérifier l'état depuis une nouvelle connexion", 1),
    CommitRolledBack => ("dbal.commit.rolled_back", "validation de la transaction refusée (%s) : transaction annulée", 1),
    CommitConstraint => ("dbal.commit.constraint", "validation de la transaction refusée (contrainte %s violée) : transaction annulée", 1),
    PoolAcquireTimeout => ("dbal.pool.acquire_timeout", "acquisition d'une connexion : délai dépassé ; pool saturé ou connexion au moteur trop lente", 0),
    SqliteBusy => ("dbal.sqlite.busy", "%s : base SQLite verrouillée par un autre écrivain au-delà du délai", 1),
    ErrorCode => ("dbal.error.code", ", code %s", 1),
    ErrorCleanup => ("dbal.error.cleanup", " ; échec du nettoyage : %s", 1),
    // Cause rapportée par le moteur, sans son message.
    EngineFault => ("dbal.engine.fault", "%s : échec %s", 2),
    EngineCode => ("dbal.engine.code", ", %s %s", 2),
    EngineConstraint => ("dbal.engine.constraint", ", contrainte %s", 1),
    // Conversions de la matrice R2.
    ConversionTypeMismatch => ("dbal.conversion.type_mismatch", "type incompatible", 0),
    ConversionOverflow => ("dbal.conversion.overflow", "dépassement", 0),
    ConversionMalformed => ("dbal.conversion.malformed", "valeur mal formée", 0),
    ConversionUnsupported => ("dbal.conversion.unsupported", "type non pris en charge", 0),
    ConversionRejected => ("dbal.conversion.rejected", "conversion refusée (%s) : %s, attendu %s", 3),
    ConversionFound => ("dbal.conversion.found", ", reçu %s", 1),
    // Lignes et colonnes.
    ColumnOutOfRange => ("dbal.column.out_of_range", "colonne %s hors de la ligne (%s colonnes)", 2),
    ColumnUnknown => ("dbal.column.unknown", "colonne inconnue « %s »", 1),
    ColumnAmbiguous => ("dbal.column.ambiguous", "colonne ambiguë « %s » : positions %s", 2),
    ColumnCountMismatch => ("dbal.column.count_mismatch", "%s valeurs pour %s colonnes", 2),
    ColumnTypeMismatch => ("dbal.column.type_mismatch", "colonne %s : attendu %s, reçu %s", 3),
    // Requêtes mal formées.
    QueryInvalidPosition => ("dbal.query.invalid_position", "position de paramètre invalide : %s (à partir de 1)", 1),
    QueryMissingParameter => ("dbal.query.missing_parameter", "paramètre %s non lié", 1),
    QueryInvalidIdentifier => ("dbal.query.invalid_identifier", "identifiant SQL invalide : vide, avec un caractère NUL ou de plus de 63 octets", 0),
    QueryParameterCount => ("dbal.query.parameter_count", "marqueurs déclarés : %s, paramètres liés : %s", 2),
    QueryUnusedParameter => ("dbal.query.unused_parameter", "paramètre %s lié mais absent du SQL", 1),
    QueryUnsupportedMarker => ("dbal.query.unsupported_marker", "marqueur nommé ou numéroté non pris en charge", 0),
    QueryTooManyParameters => ("dbal.query.too_many_parameters", "paramètres liés : %s, au plus %s pour ce moteur : découper la requête", 2),
    QueryTransactionControl => ("dbal.query.transaction_control", "instruction de contrôle de transaction refusée dans une transaction : passer par begin, savepoint, commit ou rollback", 0),
    // Pilotes.
    DriverWrongDialect => ("dbal.driver.wrong_dialect", "requête %s envoyée au pilote %s", 2),
    FetchUnknownStorage => ("dbal.fetch.unknown_storage", "colonne %s : classe de stockage %s inconnue", 2),
    FetchUntypedColumn => ("dbal.fetch.untyped_column", "colonne %s sans type attendu ni déclaré : schéma attendu requis", 1),
    FetchUnsupportedColumn => ("dbal.fetch.unsupported_column", "colonne %s : type %s %s non pris en charge", 3),
    AcquireInvalidDsn => ("dbal.acquire.invalid_dsn", "DSN %s illisible", 1),
}

/// Paramètre d'un message : un libellé du catalogue (traduisible par sa clé) ou un
/// identifiant brut (code, contrainte, nom), jamais une valeur liée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param<'a> {
    Label(ErrorMessage),
    Raw(&'a str),
}

impl Display for Param<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Param::Label(message) => message.write(f, &[]),
            Param::Raw(text) => f.write_str(text),
        }
    }
}

/// Message et paramètres d'une erreur, prêts à rendre ou à traduire par clé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description<'a> {
    pub message: ErrorMessage,
    pub params: Vec<Param<'a>>,
}

impl Display for Description<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let params: Vec<&dyn Display> = self.params.iter().map(|p| p as &dyn Display).collect();
        self.message.write(f, &params)
    }
}

/// Nombre de marqueurs `%s` d'un gabarit, `%%` exclu.
pub fn placeholders(template: &str) -> usize {
    let mut count = 0;
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('s') => count += 1,
                Some('%') => {}
                _ => {}
            }
        }
    }
    count
}

/// Écrit `template`, ses `%s` remplacés dans l'ordre par `args` et `%%` par `%`.
/// Un `%s` sans paramètre reste tel quel ; un paramètre en trop est ignoré.
pub fn write_template(
    out: &mut impl fmt::Write,
    template: &str,
    args: &[&dyn Display],
) -> fmt::Result {
    let mut args = args.iter();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.write_char(c)?;
            continue;
        }
        match chars.next() {
            Some('s') => match args.next() {
                Some(arg) => write!(out, "{arg}")?,
                None => out.write_str("%s")?,
            },
            Some('%') => out.write_char('%')?,
            Some(other) => {
                out.write_char('%')?;
                out.write_char(other)?;
            }
            None => out.write_char('%')?,
        }
    }
    Ok(())
}
