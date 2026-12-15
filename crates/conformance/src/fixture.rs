//! Cas et jeux de `contracts/fixtures/` (docs/reference-php-et-memoire.md § X1.1).
//!
//! Le corpus est validé avant toute exécution par `tools/fixtures/validate.py` ; ce
//! module ne relit que ce que le programme exécute. Les objets dont l'ordre compte
//! (tables, colonnes, état initial, que les clés étrangères imposent de charger dans
//! l'ordre du fichier) sont lus dans l'ordre du texte, sans passer par une table
//! triée.

use crate::canonical;
use crate::database::Engine;
use crate::placeholders;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::marker::PhantomData;
use std::path::Path;

/// Cas de conformité, réduit à ce que le programme exécute.
#[derive(Debug, Deserialize)]
pub struct Case {
    pub id: String,
    pub layer: String,
    pub fixture: String,
    pub engines: Vec<String>,
    #[serde(default)]
    pub requires: Vec<String>,
    /// État initial propre au cas : lu pour être refusé, jamais ignoré.
    #[serde(default)]
    pub initial_state: Option<Json>,
    pub operations: Vec<RawOperation>,
}

/// Opération telle qu'écrite dans le cas ; [`plan`] la traduit pour un moteur.
#[derive(Debug, Deserialize)]
pub struct RawOperation {
    pub op: String,
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub sql: Option<Sql>,
    #[serde(default)]
    pub params: Vec<Json>,
    #[serde(default)]
    pub save_as: Option<String>,
    #[serde(default)]
    pub read: Option<usize>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// SQL portable à marqueurs `?`, ou texte natif par moteur.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Sql {
    Portable(String),
    PerEngine(BTreeMap<String, String>),
}

/// Opération prête pour un moteur : SQL choisi et marqueurs traduits.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Exec {
        sql: String,
        params: Vec<Json>,
    },
    Query {
        sql: String,
        params: Vec<Json>,
        read: Option<usize>,
        save_as: Option<String>,
    },
    Begin,
    Commit,
    Rollback,
    Savepoint(String),
    ReleaseSavepoint(String),
    RollbackSavepoint(String),
    Acquire,
    Close,
    State,
    /// `fault` `connection_lost_on_next_commit`.
    CutNextCommit,
}

/// Jeu de données : SQL par dialecte, tables et lignes initiales.
#[derive(Debug, Deserialize)]
pub struct Dataset {
    pub id: String,
    pub dialects: BTreeMap<String, Dialect>,
    #[serde(deserialize_with = "ordered")]
    pub tables: Vec<(String, Table)>,
    #[serde(default, deserialize_with = "ordered")]
    pub initial_state: Vec<(String, TableRows)>,
    #[serde(default)]
    pub generate: Vec<Generator>,
}

#[derive(Debug, Deserialize)]
pub struct Dialect {
    #[serde(default)]
    pub connection_setup: Vec<String>,
    pub schema: Vec<String>,
    #[serde(default)]
    pub after_initial_state: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Table {
    #[serde(deserialize_with = "ordered")]
    pub columns: Vec<(String, ColumnSpec)>,
    pub primary_key: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct ColumnSpec {
    #[serde(rename = "type")]
    pub value_type: String,
}

#[derive(Debug, Deserialize)]
pub struct TableRows {
    pub columns: Vec<String>,
    pub values: Vec<Vec<Json>>,
}

/// Lignes générées sans hasard : la ligne i prend `value`, `from + i × step` ou
/// `cycle[i mod n]`.
#[derive(Debug, Deserialize)]
pub struct Generator {
    pub table: String,
    pub count: usize,
    #[serde(deserialize_with = "ordered")]
    pub columns: Vec<(String, Rule)>,
}

#[derive(Debug, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub value: Option<Json>,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub step: Option<i64>,
    #[serde(default)]
    pub cycle: Option<Vec<Json>>,
}

impl Dataset {
    /// SQL du jeu pour `engine`.
    pub fn dialect(&self, engine: Engine) -> Option<&Dialect> {
        self.dialects.get(engine.name())
    }
}

/// Objet JSON lu dans l'ordre du texte.
fn ordered<'de, D, T>(deserializer: D) -> Result<Vec<(String, T)>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct InOrder<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for InOrder<T> {
        type Value = Vec<(String, T)>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("un objet JSON")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(entry) = map.next_entry()? {
                entries.push(entry);
            }
            Ok(entries)
        }
    }

    deserializer.deserialize_map(InOrder(PhantomData))
}

/// Lit le cas `path`.
pub fn read_case(path: &Path) -> Result<Case, String> {
    let text =
        std::fs::read(path).map_err(|e| format!("cas {} illisible : {e}", path.display()))?;
    serde_json::from_slice(&text).map_err(|e| format!("cas {} mal formé : {e}", path.display()))
}

/// Lit le jeu `id` sous `<fixtures>/datasets/`. L'identifiant suit le motif du corpus
/// (`[a-z]+(-[a-z0-9]+)*-v[0-9]+`) : il ne désigne jamais un fichier hors du dossier.
pub fn read_dataset(fixtures: &Path, id: &str) -> Result<Dataset, String> {
    if !dataset_id(id) {
        return Err(format!("identifiant de jeu invalide : {id:?}"));
    }
    let path = fixtures.join("datasets").join(format!("{id}.json"));
    let text =
        std::fs::read(&path).map_err(|e| format!("jeu {} illisible : {e}", path.display()))?;
    serde_json::from_slice(&text).map_err(|e| format!("jeu {} mal formé : {e}", path.display()))
}

/// `[a-z]+(-[a-z0-9]+)*-v[0-9]+`.
fn dataset_id(id: &str) -> bool {
    let Some((name, version)) = id.rsplit_once("-v") else {
        return false;
    };
    let mut parts = name.split('-');
    let first = parts.next().unwrap_or("");
    !first.is_empty()
        && first.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
        && !version.is_empty()
        && version.bytes().all(|b| b.is_ascii_digit())
}

/// Opérations du cas pour `engine`, ou la raison pour laquelle le programme ne sait
/// pas l'exécuter.
pub fn plan(case: &Case, engine: Engine) -> Result<Vec<Op>, String> {
    if case.layer != "dbal" {
        return Err(format!(
            "couche « {} » : ce programme n'exécute que les cas DBAL (cas ORM en R4.5)",
            case.layer
        ));
    }
    if !case.engines.iter().any(|e| e == engine.name()) {
        return Err(format!(
            "le cas {} n'est pas déclaré pour {}",
            case.id,
            engine.name()
        ));
    }
    if case.initial_state.is_some() {
        return Err(
            "initial_state propre au cas non pris en charge : seul celui du jeu est chargé"
                .to_owned(),
        );
    }
    let ops = case
        .operations
        .iter()
        .enumerate()
        .map(|(index, operation)| {
            plan_one(operation, engine).map_err(|reason| format!("étape {index} : {reason}"))
        })
        .collect::<Result<Vec<Op>, String>>()?;
    check_nesting(&ops)?;
    Ok(ops)
}

/// Imbrication que le DBAL typé sait exprimer, plus étroite que celle qu'accepte
/// `tools/fixtures/validate.py`. Une transaction (`None`) puis ses savepoints
/// (`Some(nom)`) forment la pile.
/// - `commit` valide la transaction seulement : l'API refuse de la valider par-dessus
///   un savepoint lâché, et le programme n'invente pas de `release_savepoint`.
/// - `rollback` annule la transaction entière, savepoints ouverts compris.
/// - `acquire` et `fault` dans une transaction ouverte sont refusés : le premier
///   lâcherait la transaction en silence, le second attendrait un verrou que la
///   transaction du bail garde.
fn check_nesting(ops: &[Op]) -> Result<(), String> {
    let mut open: Vec<Option<&str>> = Vec::new();
    for (step, op) in ops.iter().enumerate() {
        let refused = |reason: &str| Err(format!("étape {step} : {} {reason}", op.name()));
        match op {
            Op::Begin if !open.is_empty() => return refused("dans une transaction ouverte"),
            Op::Begin => open.push(None),
            Op::Savepoint(_) if open.is_empty() => return refused("hors transaction"),
            Op::Savepoint(name) => open.push(Some(name)),
            Op::ReleaseSavepoint(name) | Op::RollbackSavepoint(name) => {
                if open.last() != Some(&Some(name.as_str())) {
                    return refused("d'un savepoint qui n'est pas le dernier ouvert");
                }
                open.pop();
            }
            Op::Commit | Op::Rollback if open.is_empty() => {
                return refused("sans transaction ouverte")
            }
            Op::Commit if open.len() > 1 => {
                return refused("avec un savepoint ouvert, que l'API typée finalise d'abord")
            }
            Op::Commit | Op::Rollback | Op::Close => open.clear(),
            Op::Acquire | Op::CutNextCommit if !open.is_empty() => {
                return refused("dans une transaction ouverte")
            }
            _ => {}
        }
    }
    Ok(())
}

fn plan_one(operation: &RawOperation, engine: Engine) -> Result<Op, String> {
    let op = operation.op.as_str();
    if let Some(connection) = operation.connection.as_deref() {
        if connection != "main" {
            return Err(format!(
                "connexion logique « {connection} » non prise en charge (seule « main » l'est)"
            ));
        }
    }
    // Une valeur sans forme DBAL est refusée ici ; une référence n'a de valeur qu'à
    // l'exécution.
    let none = HashMap::new();
    for (index, param) in operation.params.iter().enumerate() {
        let reference = param.as_object().is_some_and(|o| o.contains_key("ref"));
        if !reference {
            canonical::decode(param, &none)
                .map_err(|error| format!("paramètre {index} : {error}"))?;
        }
    }
    let sql = || -> Result<String, String> {
        match &operation.sql {
            Some(Sql::Portable(text)) => Ok(placeholders::for_engine(engine.platform(), text)),
            Some(Sql::PerEngine(texts)) => texts
                .get(engine.name())
                .cloned()
                .ok_or_else(|| format!("{op} sans SQL pour {}", engine.name())),
            None => Err(format!("{op} sans SQL")),
        }
    };
    let name = || {
        operation
            .name
            .clone()
            .ok_or_else(|| format!("{op} sans nom de savepoint"))
    };
    Ok(match op {
        "exec" if operation.save_as.is_some() => {
            return Err("save_as sur exec non pris en charge (aucune ligne lue)".to_owned())
        }
        "exec" => Op::Exec {
            sql: sql()?,
            params: operation.params.clone(),
        },
        "query" => Op::Query {
            sql: sql()?,
            params: operation.params.clone(),
            read: operation.read,
            save_as: operation.save_as.clone(),
        },
        "begin" => Op::Begin,
        "commit" => Op::Commit,
        "rollback" => Op::Rollback,
        "savepoint" => Op::Savepoint(name()?),
        "release_savepoint" => Op::ReleaseSavepoint(name()?),
        "rollback_savepoint" => Op::RollbackSavepoint(name()?),
        "acquire" => Op::Acquire,
        "close" => Op::Close,
        "state" => Op::State,
        "fault" => match operation.kind.as_deref() {
            Some("connection_lost_on_next_commit") => Op::CutNextCommit,
            other => return Err(format!("panne {other:?} non prise en charge")),
        },
        other => return Err(format!("opération « {other} » non prise en charge")),
    })
}

impl Op {
    /// Nom de l'opération dans le corpus.
    pub fn name(&self) -> &'static str {
        match self {
            Op::Exec { .. } => "exec",
            Op::Query { .. } => "query",
            Op::Begin => "begin",
            Op::Commit => "commit",
            Op::Rollback => "rollback",
            Op::Savepoint(_) => "savepoint",
            Op::ReleaseSavepoint(_) => "release_savepoint",
            Op::RollbackSavepoint(_) => "rollback_savepoint",
            Op::Acquire => "acquire",
            Op::Close => "close",
            Op::State => "state",
            Op::CutNextCommit => "fault",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLLBACK_CHILD: &str =
        include_str!("../../../contracts/fixtures/dbal/savepoint.rollback-child.json");
    const DEFERRED: &str =
        include_str!("../../../contracts/fixtures/dbal/commit.deferred-foreign-key-refused.json");
    const COMMERCE: &str = include_str!("../../../contracts/fixtures/datasets/commerce-v1.json");

    fn case(text: &str) -> Case {
        serde_json::from_str(text).expect("cas")
    }

    /// Cas minimal à une opération, pour les refus.
    fn single(operation: &str) -> Case {
        case(&format!(
            r#"{{"id": "dbal.forged.single", "layer": "dbal", "fixture": "ledger-v1",
                "engines": ["sqlite", "postgres"], "requires": [], "operations": [{operation}]}}"#
        ))
    }

    #[test]
    fn a_case_is_planned_for_postgres_with_numbered_markers() {
        let ops = plan(&case(ROLLBACK_CHILD), Engine::Postgres).expect("plan");
        assert_eq!(ops.len(), 9);
        assert_eq!(ops[0], Op::Begin);
        assert_eq!(
            ops[1],
            Op::Exec {
                sql: "INSERT INTO ledger_entry (id, label) VALUES ($1, $2)".to_owned(),
                params: vec![serde_json::json!(10), serde_json::json!("parent")],
            }
        );
        assert_eq!(ops[2], Op::Savepoint("child".to_owned()));
        assert_eq!(ops[5], Op::RollbackSavepoint("child".to_owned()));
        assert_eq!(
            ops[6],
            Op::Query {
                sql: "SELECT id FROM ledger_entry ORDER BY id".to_owned(),
                params: vec![],
                read: None,
                save_as: None,
            }
        );
        assert_eq!(ops[7], Op::Rollback);
        assert_eq!(ops[8], Op::State);
    }

    #[test]
    fn a_text_per_engine_is_taken_verbatim() {
        let sqlite = plan(&case(DEFERRED), Engine::Sqlite).expect("plan");
        let postgres = plan(&case(DEFERRED), Engine::Postgres).expect("plan");
        assert_eq!(
            sqlite[1],
            Op::Exec {
                sql: "PRAGMA defer_foreign_keys = ON".to_owned(),
                params: vec![]
            }
        );
        assert_eq!(
            postgres[1],
            Op::Exec {
                sql: "SET CONSTRAINTS ALL DEFERRED".to_owned(),
                params: vec![]
            }
        );
        assert_eq!(
            sqlite[2],
            Op::Exec {
                sql: "INSERT INTO order_line (id, order_id, sku, quantity) VALUES (?, ?, ?, ?)"
                    .to_owned(),
                params: vec![
                    serde_json::json!(200),
                    serde_json::json!(9999),
                    serde_json::json!("SKU-X"),
                    serde_json::json!(1)
                ],
            }
        );
    }

    #[test]
    fn the_fault_and_the_reads_are_planned() {
        let ops = plan(
            &single(r#"{"op": "fault", "kind": "connection_lost_on_next_commit"}"#),
            Engine::Postgres,
        )
        .expect("plan");
        assert_eq!(ops, [Op::CutNextCommit]);
        let ops = plan(
            &single(r#"{"op": "query", "sql": "SELECT 1", "read": 1, "save_as": "k"}"#),
            Engine::Sqlite,
        )
        .expect("plan");
        assert_eq!(
            ops,
            [Op::Query {
                sql: "SELECT 1".to_owned(),
                params: vec![],
                read: Some(1),
                save_as: Some("k".to_owned()),
            }]
        );
    }

    #[test]
    fn what_the_program_cannot_run_is_refused() {
        for operation in [
            r#"{"op": "find", "entity": "Customer", "id": 1}"#,
            r#"{"op": "exec", "sql": "DELETE FROM t", "connection": "other"}"#,
            r#"{"op": "exec", "sql": "INSERT INTO t VALUES (1)", "save_as": "k"}"#,
            r#"{"op": "fault", "kind": "disk_full"}"#,
            r#"{"op": "exec", "sql": {"postgres": "SELECT 1"}}"#,
            r#"{"op": "exec"}"#,
            r#"{"op": "savepoint"}"#,
        ] {
            assert!(
                plan(&single(operation), Engine::Sqlite).is_err(),
                "refus attendu : {operation}"
            );
        }
    }

    /// Le validateur du corpus accepte ces imbrications ; le DBAL typé ne sait pas les
    /// exprimer : refus avant tout événement plutôt qu'un arrêt en cours de cas.
    #[test]
    fn an_unexpressible_nesting_is_refused_before_running() {
        for operations in [
            r#"{"op": "commit"}"#,
            r#"{"op": "rollback"}"#,
            r#"{"op": "begin"}, {"op": "begin"}"#,
            r#"{"op": "savepoint", "name": "a"}"#,
            r#"{"op": "begin"}, {"op": "savepoint", "name": "a"}, {"op": "commit"}"#,
            r#"{"op": "begin"}, {"op": "savepoint", "name": "a"}, {"op": "release_savepoint", "name": "b"}"#,
            r#"{"op": "begin"}, {"op": "rollback_savepoint", "name": "a"}"#,
            r#"{"op": "begin"}, {"op": "acquire"}"#,
            r#"{"op": "begin"}, {"op": "fault", "kind": "connection_lost_on_next_commit"}"#,
        ] {
            assert!(
                plan(&single(operations), Engine::Postgres).is_err(),
                "refus attendu : {operations}"
            );
        }
        for operations in [
            r#"{"op": "begin"}, {"op": "savepoint", "name": "a"}, {"op": "rollback"}"#,
            r#"{"op": "begin"}, {"op": "savepoint", "name": "a"}, {"op": "rollback_savepoint", "name": "a"}, {"op": "commit"}"#,
            r#"{"op": "begin"}, {"op": "close"}, {"op": "acquire"}, {"op": "begin"}, {"op": "commit"}"#,
            r#"{"op": "fault", "kind": "connection_lost_on_next_commit"}, {"op": "begin"}, {"op": "commit"}, {"op": "acquire"}"#,
        ] {
            assert!(
                plan(&single(operations), Engine::Postgres).is_ok(),
                "accepté attendu : {operations}"
            );
        }
    }

    #[test]
    fn a_value_without_dbal_form_is_refused_but_a_reference_waits_for_the_run() {
        let dated = r#"{"op": "exec", "sql": "INSERT INTO t VALUES (?)", "params": [{"date": "2026-01-01"}]}"#;
        assert!(plan(&single(dated), Engine::Sqlite).is_err());
        let referenced =
            r#"{"op": "exec", "sql": "INSERT INTO t VALUES (?)", "params": [{"ref": "absent"}]}"#;
        assert!(plan(&single(referenced), Engine::Sqlite).is_ok());
    }

    #[test]
    fn a_case_level_initial_state_is_refused() {
        let text = r#"{"id": "dbal.forged.seeded", "layer": "dbal", "fixture": "ledger-v1",
            "engines": ["sqlite"], "requires": [], "operations": [{"op": "state"}],
            "initial_state": {"ledger_entry": {"columns": ["id", "label"], "values": [[5, "cinq"]]}}}"#;
        assert!(plan(&case(text), Engine::Sqlite).is_err());
    }

    #[test]
    fn a_case_for_another_engine_or_layer_is_refused() {
        let mut only_postgres = single(r#"{"op": "state"}"#);
        only_postgres.engines = vec!["postgres".to_owned()];
        assert!(plan(&only_postgres, Engine::Sqlite).is_err());
        let mut orm = single(r#"{"op": "state"}"#);
        orm.layer = "orm".to_owned();
        assert!(plan(&orm, Engine::Sqlite).is_err());
    }

    #[test]
    fn tables_columns_and_initial_state_keep_the_file_order() {
        let dataset: Dataset = serde_json::from_str(COMMERCE).expect("jeu");
        let tables: Vec<&str> = dataset.tables.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(tables, ["customer", "sales_order", "order_line"]);
        let (_, order_line) = &dataset.tables[2];
        let columns: Vec<&str> = order_line.columns.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(columns, ["id", "order_id", "sku", "quantity"]);
        let initial: Vec<&str> = dataset
            .initial_state
            .iter()
            .map(|(t, _)| t.as_str())
            .collect();
        assert_eq!(initial, ["customer", "sales_order", "order_line"]);
        assert_eq!(dataset.generate[0].count, 200);
        assert_eq!(
            dataset
                .dialect(Engine::Sqlite)
                .expect("sqlite")
                .connection_setup,
            ["PRAGMA foreign_keys = ON"]
        );
    }

    #[test]
    fn a_dataset_id_never_leaves_the_datasets_folder() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures");
        assert!(read_dataset(&fixtures, "ledger-v1").is_ok());
        for id in ["../ledger-v1", "ledger-v1/..", "", "Ledger-v1", "ledger v1"] {
            assert!(read_dataset(&fixtures, id).is_err(), "{id:?}");
        }
    }
}
