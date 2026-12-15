//! Outils communs des tests d'intégration : lancement du binaire, contrôle de la forme
//! des traces (format v1 de `tools/bench/README.md`) et dossiers jetables.

// Chaque cible de test n'en emploie qu'une partie.
#![allow(dead_code)]

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_doctrust-conformance");

const ENVELOPE: [&str; 6] = ["v", "case", "phase", "step", "event", "data"];
const PHASES: [&str; 3] = ["setup", "run", "cleanup"];
const RESULT: [&str; 5] = ["affected", "rows", "key", "connection", "commit_outcome"];
const ERROR: [&str; 7] = [
    "category",
    "phase",
    "constraint",
    "sql_state",
    "engine_code",
    "transient",
    "message",
];

/// Racine du corpus versionné.
pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
}

/// Fichier du cas DBAL `id` (`dbal.a.b` → `dbal/a.b.json`).
pub fn case_path(id: &str) -> PathBuf {
    let rest = id.strip_prefix("dbal.").expect("cas DBAL");
    fixtures().join("dbal").join(format!("{rest}.json"))
}

/// Cas DBAL du corpus déclarés pour `engine` : identifiant et capacités, triés.
pub fn dbal_cases(engine: &str) -> Vec<(String, Vec<String>)> {
    let mut cases = Vec::new();
    for entry in fs::read_dir(fixtures().join("dbal")).expect("dossier dbal/") {
        let text = fs::read_to_string(entry.expect("entrée").path()).expect("cas lisible");
        let case: Json = serde_json::from_str(&text).expect("cas JSON");
        let listed = |key: &str| -> Vec<String> {
            case[key]
                .as_array()
                .expect(key)
                .iter()
                .map(|item| item.as_str().expect(key).to_owned())
                .collect()
        };
        if listed("engines").iter().any(|e| e == engine) {
            cases.push((
                case["id"].as_str().expect("id").to_owned(),
                listed("requires"),
            ));
        }
    }
    cases.sort();
    cases
}

/// Dossier jetable, supprimé à la fin du test.
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "doctrust-conformance-test-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dossier jetable");
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Noms des entrées du dossier.
    pub fn entries(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .expect("dossier jetable")
            .map(|entry| {
                entry
                    .expect("entrée")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Sortie d'un lancement du programme.
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub events: Vec<Json>,
}

/// Lance le programme ; son dossier temporaire est `tmp`. `env` ajoute (`Some`) ou
/// retire (`None`) des variables d'environnement.
pub fn run(
    engine: &str,
    fixtures: &Path,
    case: &Path,
    tmp: &Path,
    env: &[(&str, Option<&str>)],
) -> Run {
    let mut command = Command::new(BIN);
    command
        .arg("--engine")
        .arg(engine)
        .arg("--fixtures")
        .arg(fixtures)
        .arg("--case")
        .arg(case)
        .env("TMPDIR", tmp)
        .env("TMP", tmp)
        .env("TEMP", tmp);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    run_command(command)
}

/// Lance le programme avec des arguments bruts.
pub fn run_args(args: &[&str]) -> Run {
    let mut command = Command::new(BIN);
    command.args(args);
    run_command(command)
}

fn run_command(mut command: Command) -> Run {
    let output = command.output().expect("lancement du programme");
    let stdout = String::from_utf8(output.stdout).expect("stdout en UTF-8");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let events = stdout
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("ligne non JSON ({e}) : {line}"))
        })
        .collect();
    Run {
        code: output.status.code(),
        stdout,
        stderr,
        events,
    }
}

/// Lance un cas du corpus et vérifie : code 0, trace bien formée, base supprimée.
pub fn run_ok(engine: &str, id: &str) -> Run {
    let tmp = Scratch::new("ok");
    let run = run(engine, &fixtures(), &case_path(id), tmp.path(), &[]);
    assert_eq!(
        run.code,
        Some(0),
        "{id} : code {:?}\n{}",
        run.code,
        run.stderr
    );
    check_trace(id, &run.events);
    assert!(
        tmp.entries().is_empty(),
        "{id} : base laissée {:?}",
        tmp.entries()
    );
    run
}

/// Contrôle la forme d'une trace : enveloppe, ordre des phases et des étapes,
/// `lifecycle` aux deux bouts, champs de chaque type d'événement.
pub fn check_trace(case: &str, events: &[Json]) {
    assert!(events.len() >= 2, "{case} : trace trop courte {events:?}");
    let mut phase = 0;
    let mut step = 0;
    for (index, event) in events.iter().enumerate() {
        let object = event.as_object().expect("événement objet");
        for key in object.keys() {
            assert!(ENVELOPE.contains(&key.as_str()), "champ {key} : {event}");
        }
        assert_eq!(event["v"], json!(1), "{event}");
        assert_eq!(event["case"], json!(case), "{event}");
        let current = PHASES
            .iter()
            .position(|p| event["phase"] == json!(p))
            .unwrap_or_else(|| panic!("phase inconnue : {event}"));
        assert!(current >= phase, "phase en arrière : {event}");
        if current == 1 {
            let at = event["step"].as_u64().expect("step en phase run");
            assert!(phase < 1 || at >= step, "step en arrière : {event}");
            step = at;
        } else {
            assert!(object.get("step").is_none(), "step hors run : {event}");
        }
        phase = current;
        let data = event["data"].as_object().expect("data objet");
        let keys: Vec<&str> = data.keys().map(String::as_str).collect();
        match event["event"].as_str().expect("event") {
            "lifecycle" => {
                assert_eq!(keys, ["status"], "{event}");
                let first = index == 0;
                let last = index + 1 == events.len();
                assert_eq!(data["status"] == json!("start"), first, "{event}");
                assert_eq!(data["status"] == json!("end"), last, "{event}");
                assert!(!first || current == 0, "start hors setup : {event}");
                assert!(!last || current == 2, "end hors cleanup : {event}");
            }
            "tx_state" => {
                assert_eq!(keys, ["depth"], "{event}");
                assert!(data["depth"].is_u64(), "{event}");
            }
            "db_state" => {
                assert_eq!(keys, ["state"], "{event}");
                assert!(data["state"].is_object(), "{event}");
            }
            "result" => {
                assert!(!keys.is_empty(), "{event}");
                for key in &keys {
                    assert!(RESULT.contains(key), "champ {key} : {event}");
                }
            }
            "error" => {
                for key in &keys {
                    assert!(ERROR.contains(key), "champ {key} : {event}");
                }
                for key in ["category", "phase"] {
                    let text = data[key].as_str().unwrap_or("");
                    assert!(!text.is_empty(), "{key} manquant : {event}");
                }
                if let Some(transient) = data.get("transient") {
                    assert!(transient.is_boolean(), "{event}");
                }
            }
            other => panic!("événement inconnu {other} : {event}"),
        }
    }
    assert_eq!(events[0]["data"]["status"], json!("start"));
    assert_eq!(events[events.len() - 1]["data"]["status"], json!("end"));
}

/// Données des événements `event` de l'étape `step`.
pub fn at<'a>(events: &'a [Json], step: u64, event: &str) -> Vec<&'a Json> {
    events
        .iter()
        .filter(|e| {
            e["phase"] == json!("run") && e["step"] == json!(step) && e["event"] == json!(event)
        })
        .map(|e| &e["data"])
        .collect()
}

/// Données de l'unique événement `event` de l'étape `step`.
pub fn one<'a>(events: &'a [Json], step: u64, event: &str) -> &'a Json {
    match at(events, step, event).as_slice() {
        [data] => data,
        other => panic!("un seul {event} attendu à l'étape {step}, reçu {other:?}"),
    }
}

/// Profondeurs `tx_state` dans l'ordre de la trace.
pub fn depths(events: &[Json]) -> Vec<u64> {
    events
        .iter()
        .filter(|e| e["event"] == json!("tx_state"))
        .map(|e| e["data"]["depth"].as_u64().expect("depth"))
        .collect()
}
