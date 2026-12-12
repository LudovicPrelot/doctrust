//! DOCT-99 : catalogue unique des messages d'erreur (docs/moteur-rust.md § R2.3).
//! Chaque cas a une clé stable et un gabarit dont l'arité est vérifiée ; `DbError`
//! choisit un message ciblé quand il s'applique, le générique sinon, et n'affiche
//! jamais un nom Debug.

use doctrust_dbal::message::{placeholders, write_template};
use doctrust_dbal::{
    CommitOutcome, DbError, DbErrorKind, EngineFault, ErrorMessage, Operation, Param, Platform,
};
use std::collections::HashSet;

const OPERATIONS: [Operation; 10] = [
    Operation::Acquire,
    Operation::Execute,
    Operation::Query,
    Operation::Fetch,
    Operation::Reset,
    Operation::Begin,
    Operation::Commit,
    Operation::Rollback,
    Operation::Savepoint,
    Operation::LastInsertId,
];

const KINDS: [DbErrorKind; 9] = [
    DbErrorKind::Timeout,
    DbErrorKind::Driver,
    DbErrorKind::BoundExceeded,
    DbErrorKind::ConnectionLost,
    DbErrorKind::ConstraintViolation,
    DbErrorKind::SerializationFailure,
    DbErrorKind::Deadlock,
    DbErrorKind::TransactionState,
    DbErrorKind::NoIdentityValue,
];

/// Noms Debug qui ne doivent jamais apparaître dans un message affiché.
const DEBUG_NAMES: [&str; 21] = [
    "Acquire",
    "Execute",
    "Query",
    "Fetch",
    "Reset",
    "Begin",
    "Commit",
    "Rollback",
    "Savepoint",
    "Timeout",
    "Driver",
    "BoundExceeded",
    "ConnectionLost",
    "ConstraintViolation",
    "SerializationFailure",
    "Deadlock",
    "TransactionState",
    "LastInsertId",
    "NoIdentityValue",
    "RolledBack",
    "Unknown",
];

#[test]
fn keys_are_unique_and_namespaced() {
    let mut seen = HashSet::new();
    for message in ErrorMessage::ALL {
        let key = message.key();
        let parts: Vec<&str> = key.split('.').collect();
        assert!(
            parts.len() == 3
                && parts[0] == "dbal"
                && parts[1..].iter().all(|part| {
                    !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                }),
            "clé hors format dbal.<domaine>.<cas> : {key}"
        );
        assert!(seen.insert(key), "clé en double : {key}");
    }
}

#[test]
fn each_template_has_its_declared_arity() {
    for message in ErrorMessage::ALL {
        assert_eq!(
            placeholders(message.template()),
            message.arity(),
            "{} : {}",
            message.key(),
            message.template()
        );
    }
}

#[test]
fn placeholders_are_replaced_in_order() {
    assert_eq!(
        ErrorMessage::ColumnTypeMismatch.render(&[&3, &"Integer", &"Text"]),
        "colonne 3 : attendu Integer, reçu Text"
    );
    let mut out = String::new();
    write_template(&mut out, "taux %s %% sur %s", &[&5, &"lignes"]).unwrap();
    assert_eq!(out, "taux 5 % sur lignes");
    assert_eq!(placeholders("100 %% et %s"), 1);
}

#[test]
fn operations_and_kinds_have_french_labels() {
    let operations: Vec<String> = OPERATIONS.iter().map(ToString::to_string).collect();
    assert_eq!(
        operations,
        [
            "acquisition d'une connexion",
            "exécution",
            "requête",
            "lecture d'une ligne",
            "remise en état de la session",
            "ouverture de la transaction",
            "validation de la transaction",
            "annulation de la transaction",
            "point de sauvegarde",
            "lecture de la clé générée",
        ]
    );
    let kinds: Vec<String> = KINDS.iter().map(ToString::to_string).collect();
    assert_eq!(
        kinds,
        [
            "délai dépassé",
            "échec du pilote",
            "borne de lecture dépassée",
            "connexion perdue",
            "contrainte d'intégrité violée",
            "conflit de sérialisation",
            "interblocage",
            "opération refusée dans l'état de la transaction",
            "aucune clé générée sur cette session",
        ]
    );
}

#[test]
fn no_rendered_error_shows_a_debug_name() {
    // Causes balayées : aucune, SQLite (branche base verrouillée), PostgreSQL avec
    // contrainte nommée (branches de contrainte).
    let faults = || {
        [
            None,
            Some(EngineFault::new(Platform::Sqlite, "database").with_code("5")),
            Some(
                EngineFault::new(Platform::Postgres, "database")
                    .with_code("23505")
                    .with_constraint("ledger_entry_pkey"),
            ),
        ]
    };
    for operation in OPERATIONS {
        for kind in KINDS {
            for outcome in [
                None,
                Some(CommitOutcome::RolledBack),
                Some(CommitOutcome::Unknown),
            ] {
                for fault in faults() {
                    let mut error = DbError::new(operation, kind).with_code("23505");
                    if let Some(outcome) = outcome {
                        error = error.with_commit_outcome(outcome);
                    }
                    if let Some(fault) = fault {
                        error = error.with_source(fault);
                    }
                    let shown = error.to_string();
                    for name in DEBUG_NAMES {
                        assert!(!shown.contains(name), "{name} dans « {shown} »");
                    }
                    assert!(!shown.contains("%s"), "marqueur non remplacé : {shown}");
                }
            }
        }
    }
}

#[test]
fn the_generic_message_names_operation_and_kind() {
    let error = DbError::new(Operation::Execute, DbErrorKind::Driver).with_code("42P01");
    assert_eq!(error.message(), ErrorMessage::ErrorGeneric);
    assert_eq!(error.to_string(), "exécution : échec du pilote, code 42P01");
}

#[test]
fn an_unknown_commit_outcome_says_what_to_do() {
    let error = DbError::new(Operation::Commit, DbErrorKind::ConnectionLost)
        .with_commit_outcome(CommitOutcome::Unknown);
    assert_eq!(error.message(), ErrorMessage::CommitOutcomeUnknown);
    assert_eq!(
        error.to_string(),
        "validation de la transaction : connexion perdue, issue inconnue ; \
         vérifier l'état depuis une nouvelle connexion"
    );
}

#[test]
fn a_refused_commit_is_rolled_back() {
    let error = DbError::new(Operation::Commit, DbErrorKind::ConstraintViolation)
        .with_commit_outcome(CommitOutcome::RolledBack);
    assert_eq!(error.message(), ErrorMessage::CommitRolledBack);
    assert_eq!(
        error.to_string(),
        "validation de la transaction refusée (contrainte d'intégrité violée) : transaction annulée"
    );
}

#[test]
fn a_transient_failure_says_it_can_be_replayed() {
    for outcome in [None, Some(CommitOutcome::RolledBack)] {
        let mut error =
            DbError::new(Operation::Commit, DbErrorKind::SerializationFailure).with_code("40001");
        if let Some(outcome) = outcome {
            error = error.with_commit_outcome(outcome);
        }
        assert_eq!(error.message(), ErrorMessage::ErrorTransient);
        assert_eq!(
            error.to_string(),
            "validation de la transaction : conflit de sérialisation ; \
             la transaction entière peut être rejouée, code 40001"
        );
    }
}

#[test]
fn a_commit_timeout_is_not_called_a_lost_connection() {
    let error = DbError::new(Operation::Commit, DbErrorKind::Timeout)
        .with_commit_outcome(CommitOutcome::Unknown);
    assert_eq!(error.message(), ErrorMessage::CommitOutcomeUnknown);
    assert_eq!(
        error.to_string(),
        "validation de la transaction : délai dépassé, issue inconnue ; \
         vérifier l'état depuis une nouvelle connexion"
    );
}

#[test]
fn a_deferred_constraint_refused_at_commit_is_named() {
    let error = DbError::new(Operation::Commit, DbErrorKind::ConstraintViolation)
        .with_commit_outcome(CommitOutcome::RolledBack)
        .with_source(
            EngineFault::new(Platform::Postgres, "database")
                .with_code("23503")
                .with_constraint("ledger_entry_account_fkey"),
        );
    assert_eq!(error.message(), ErrorMessage::CommitConstraint);
    assert_eq!(
        error.describe().params,
        [Param::Raw("ledger_entry_account_fkey")]
    );
    assert_eq!(
        error.to_string(),
        "validation de la transaction refusée (contrainte ledger_entry_account_fkey violée) : \
         transaction annulée"
    );
}

#[test]
fn an_empty_constraint_name_is_not_a_named_constraint() {
    let fault = EngineFault::new(Platform::Postgres, "database").with_constraint("");
    assert_eq!(fault.constraint(), None);
    let error =
        DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation).with_source(fault);
    assert_eq!(error.message(), ErrorMessage::ErrorGeneric);
}

#[test]
fn an_acquire_timeout_has_its_own_message() {
    let error = DbError::new(Operation::Acquire, DbErrorKind::Timeout);
    assert_eq!(error.message(), ErrorMessage::PoolAcquireTimeout);
    // Base SQLite verrouillée à l'ouverture : le moteur est nommé, pas le pool.
    let busy = DbError::new(Operation::Acquire, DbErrorKind::Timeout)
        .with_source(EngineFault::new(Platform::Sqlite, "database").with_code("5"));
    assert_eq!(busy.message(), ErrorMessage::SqliteBusy);
}

#[test]
fn the_description_keeps_labels_as_keys() {
    let error = DbError::new(Operation::Reset, DbErrorKind::ConnectionLost);
    let description = error.describe();
    assert_eq!(description.message, ErrorMessage::ErrorGeneric);
    assert_eq!(
        description.params,
        [
            Param::Label(ErrorMessage::OperationReset),
            Param::Label(ErrorMessage::KindConnectionLost),
        ]
    );
    let keys: Vec<&str> = description
        .params
        .iter()
        .map(|param| match param {
            Param::Label(message) => message.key(),
            Param::Raw(text) => text,
        })
        .collect();
    assert_eq!(keys, ["dbal.operation.reset", "dbal.kind.connection_lost"]);
}

#[test]
fn every_case_displays_its_template_without_panicking() {
    for message in ErrorMessage::ALL {
        assert_eq!(
            message.to_string(),
            message.template().replace("%%", "%"),
            "{}",
            message.key()
        );
    }
}

#[test]
fn the_template_engine_keeps_edge_cases() {
    let render = |template: &str, args: &[&dyn std::fmt::Display]| {
        let mut out = String::new();
        write_template(&mut out, template, args).unwrap();
        out
    };
    assert_eq!(render("fin %", &[]), "fin %");
    assert_eq!(render("%x inconnu", &[]), "%x inconnu");
    assert_eq!(
        render("« %s » ok", &[&"%s"]),
        "« %s » ok",
        "paramètre non réinterprété"
    );
    assert_eq!(render("é%sà", &[&"ü"]), "éüà");
    assert_eq!(
        render("%s et %s", &[&1]),
        "1 et %s",
        "paramètre manquant visible"
    );
    assert_eq!(render("%s", &[&1, &2]), "1", "paramètre en trop ignoré");
}

#[test]
fn a_busy_sqlite_database_is_named() {
    let error = DbError::new(Operation::Execute, DbErrorKind::Timeout)
        .with_code("5")
        .with_source(EngineFault::new(Platform::Sqlite, "database").with_code("5"));
    assert_eq!(error.message(), ErrorMessage::SqliteBusy);
    assert_eq!(
        error.to_string(),
        "exécution : base SQLite verrouillée par un autre écrivain au-delà du délai, code 5"
    );
    // Un délai PostgreSQL (57014) garde le générique.
    let postgres = DbError::new(Operation::Execute, DbErrorKind::Timeout)
        .with_source(EngineFault::new(Platform::Postgres, "database").with_code("57014"));
    assert_eq!(postgres.message(), ErrorMessage::ErrorGeneric);
}

#[test]
fn a_named_constraint_is_shown() {
    let fault = EngineFault::new(Platform::Postgres, "database")
        .with_code("23505")
        .with_constraint("ledger_entry_pkey");
    let error = DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation)
        .with_code("23505")
        .with_source(fault.clone());
    assert_eq!(error.message(), ErrorMessage::ErrorConstraint);
    assert_eq!(
        error.to_string(),
        "exécution : contrainte ledger_entry_pkey violée, code 23505"
    );
    assert_eq!(
        fault.to_string(),
        "PostgreSQL : échec database, SQLSTATE 23505, contrainte ledger_entry_pkey"
    );
    // Sans contrainte nommée (SQLite), le générique.
    let sqlite = DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation)
        .with_source(EngineFault::new(Platform::Sqlite, "database").with_code("1555"));
    assert_eq!(sqlite.message(), ErrorMessage::ErrorGeneric);
}

#[test]
fn the_cleanup_failure_follows_the_original_error() {
    let error = DbError::new(Operation::Execute, DbErrorKind::ConstraintViolation)
        .with_code("23505")
        .with_cleanup(DbError::new(
            Operation::Rollback,
            DbErrorKind::ConnectionLost,
        ));
    assert_eq!(
        error.to_string(),
        "exécution : contrainte d'intégrité violée, code 23505 ; \
         échec du nettoyage : annulation de la transaction : connexion perdue"
    );
}

#[test]
fn an_engine_fault_shows_identifiers_only() {
    assert_eq!(
        EngineFault::new(Platform::Sqlite, "database")
            .with_code("1555")
            .to_string(),
        "SQLite : échec database, code 1555"
    );
    assert_eq!(
        EngineFault::new(Platform::Postgres, "io").to_string(),
        "PostgreSQL : échec io"
    );
}
