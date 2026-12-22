//! Outils communs des tests d'intégration : lancement du binaire, contrôle de la forme
//! des traces (format v1 de `tools/bench/README.md`, plus `measure`), état attendu
//! recalculé sans le code du programme, et dossiers jetables.

// Chaque cible de test n'en emploie qu'une partie.
#![allow(dead_code)]

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_doctrust-load");
pub const CASE: &str = "load.writes";
pub const POSTGRES_URL: &str = "ORM_TEST_POSTGRES_URL";

const ENVELOPE: [&str; 6] = ["v", "case", "phase", "step", "event", "data"];
const PHASES: [&str; 3] = ["setup", "run", "cleanup"];

/// Dossier jetable, supprimé à la fin du test : sert de dossier temporaire au
/// programme, pour vérifier qu'il n'y laisse aucune base.
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "doctrust-load-test-{label}-{}-{}",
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

/// Lance le programme avec `args`, dossier temporaire `tmp`. `env` ajoute (`Some`) ou
/// retire (`None`) des variables d'environnement.
pub fn run(args: &[&str], tmp: &Path, env: &[(&str, Option<&str>)]) -> Run {
    let mut command = Command::new(BIN);
    command
        .args(args)
        .env("TMPDIR", tmp)
        .env("TMP", tmp)
        .env("TEMP", tmp);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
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

/// Arguments du scénario `writes`.
pub fn writes_args(engine: &str, rows: u64, batch: u64, incomplete: Option<u64>) -> Vec<String> {
    let mut args = vec![
        "--engine".to_owned(),
        engine.to_owned(),
        "--scenario".to_owned(),
        "writes".to_owned(),
        "--rows".to_owned(),
        rows.to_string(),
        "--batch-size".to_owned(),
        batch.to_string(),
    ];
    if let Some(index) = incomplete {
        args.push("--incomplete-batch".to_owned());
        args.push(index.to_string());
    }
    args
}

/// Lance le scénario `writes` et vérifie : code 0, trace bien formée, base supprimée ;
/// sous SQLite, son chemin est annoncé sur stderr, dans le dossier temporaire reçu.
pub fn writes_ok(
    engine: &str,
    rows: u64,
    batch: u64,
    incomplete: Option<u64>,
    env: &[(&str, Option<&str>)],
) -> Run {
    let tmp = Scratch::new("writes");
    let args = writes_args(engine, rows, batch, incomplete);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let run = run(&args, tmp.path(), env);
    assert_eq!(run.code, Some(0), "code {:?}\n{}", run.code, run.stderr);
    check_trace(&run.events);
    assert!(tmp.entries().is_empty(), "base laissée {:?}", tmp.entries());
    if engine == "sqlite" {
        let announced = run
            .stderr
            .lines()
            .find_map(|line| line.strip_prefix("doctrust-load: base SQLite "))
            .expect("base SQLite annoncée sur stderr");
        assert!(Path::new(announced).starts_with(tmp.path()), "{announced}");
    }
    run
}

/// Contrôle la forme d'une trace : enveloppe, ordre des phases et des étapes,
/// `lifecycle` aux deux bouts.
pub fn check_trace(events: &[Json]) {
    assert!(events.len() >= 2, "trace trop courte {events:?}");
    let mut phase = 0;
    let mut step = 0;
    for event in events {
        let object = event.as_object().expect("événement objet");
        for key in object.keys() {
            assert!(ENVELOPE.contains(&key.as_str()), "champ {key} : {event}");
        }
        assert_eq!(event["v"], json!(1), "{event}");
        assert_eq!(event["case"], json!(CASE), "{event}");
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
            assert!(event.get("step").is_none(), "step hors run : {event}");
        }
        phase = current;
        assert!(event["data"].is_object(), "{event}");
    }
    assert_eq!(events[0]["event"], json!("lifecycle"));
    assert_eq!(events[0]["data"], json!({"status": "start"}));
    let last = events.last().expect("trace");
    assert_eq!(last["event"], json!("lifecycle"));
    assert_eq!(last["data"], json!({"status": "end"}));
}

/// Événements `kind` de l'étape `step`.
pub fn at(events: &[Json], step: u64, kind: &str) -> Vec<Json> {
    events
        .iter()
        .filter(|e| e["step"] == json!(step) && e["event"] == json!(kind))
        .map(|e| e["data"].clone())
        .collect()
}

/// La trace sans ses mesures de durée, seule partie qui varie d'un lancement à l'autre.
pub fn without_measures(events: &[Json]) -> Vec<Json> {
    events
        .iter()
        .filter(|e| e["event"] != json!("measure"))
        .cloned()
        .collect()
}

/// État final attendu, recalculé ici sans le code du programme : identifiants de 1 à
/// `rows` hors paquet incomplet, libellé `record-<id>`, empreinte FNV-1a 64 bits des
/// lignes `"<id>\t<libellé>\n"` dans l'ordre des identifiants.
pub fn expected_state(rows: u64, batch: u64, incomplete: Option<u64>) -> Json {
    let skipped = incomplete.map(|index| (index * batch + 1, ((index + 1) * batch).min(rows)));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let (mut count, mut min, mut max) = (0u64, None, None);
    for id in 1..=rows {
        if skipped.is_some_and(|(first, last)| (first..=last).contains(&id)) {
            continue;
        }
        for byte in format!("{id}\trecord-{id}\n").bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        count += 1;
        min = min.or(Some(id));
        max = Some(id);
    }
    json!({"record": {
        "rows": count,
        "min_id": min,
        "max_id": max,
        "digest": format!("fnv1a64:{hash:016x}"),
    }})
}

/// Vérifie la trace d'un scénario `writes` réussi : un `result` et un `measure` par
/// paquet, l'erreur attendue sur le paquet incomplet, puis la durée de la charge et
/// l'état final à l'étape qui suit le dernier paquet.
pub fn check_writes(
    events: &[Json],
    rows: u64,
    batch: u64,
    incomplete: Option<u64>,
    code: (&str, &str),
) {
    let batches = rows.div_ceil(batch);
    for index in 0..batches {
        let size = ((index + 1) * batch).min(rows) - index * batch;
        let results = at(events, index, "result");
        let errors = at(events, index, "error");
        if incomplete == Some(index) {
            assert_eq!(
                results,
                vec![json!({"commit_outcome": "rolled_back"})],
                "paquet {index}"
            );
            assert_eq!(
                errors,
                vec![json!({
                    "category": "constraint_violation",
                    "phase": "execute",
                    "constraint": "unique",
                    "transient": false,
                    code.0: code.1,
                })],
                "paquet {index}"
            );
        } else {
            assert_eq!(
                results,
                vec![json!({"affected": size, "commit_outcome": "committed"})],
                "paquet {index}"
            );
            assert!(errors.is_empty(), "paquet {index} : {errors:?}");
        }
        let measures = at(events, index, "measure");
        assert_eq!(measures.len(), 1, "paquet {index} : {measures:?}");
        assert_eq!(measures[0]["scope"], json!("batch"));
        assert!(measures[0]["elapsed_us"].is_u64(), "{measures:?}");
    }
    let measures = at(events, batches, "measure");
    assert_eq!(measures.len(), 1, "{measures:?}");
    assert_eq!(measures[0]["scope"], json!("run"));
    assert!(measures[0]["elapsed_us"].is_u64(), "{measures:?}");
    assert_eq!(
        at(events, batches, "db_state"),
        vec![json!({"state": expected_state(rows, batch, incomplete)})]
    );
    let last_step = events.iter().filter_map(|e| e["step"].as_u64()).max();
    assert_eq!(last_step, Some(batches), "aucune étape après l'état final");
}
