//! Outils communs des tests d'intégration : lancement du binaire, contrôle de la forme
//! des traces (format v1 de `tools/bench/README.md`, plus `measure`), état attendu
//! recalculé sans le code du programme, et dossiers jetables.

// Chaque cible de test n'en emploie qu'une partie.
#![allow(dead_code)]

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_doctrust-load");
pub const WRITES_CASE: &str = "load.writes";
pub const READS_CASE: &str = "load.reads";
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
    /// PID du programme lancé.
    pub pid: u32,
}

/// Lance le programme avec `args`, dossier temporaire `tmp`. `env` ajoute (`Some`) ou
/// retire (`None`) des variables d'environnement.
pub fn run(args: &[&str], tmp: &Path, env: &[(&str, Option<&str>)]) -> Run {
    let mut command = Command::new(BIN);
    command
        .args(args)
        .env("TMPDIR", tmp)
        .env("TMP", tmp)
        .env("TEMP", tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let child = command.spawn().expect("lancement du programme");
    let pid = child.id();
    let output = child.wait_with_output().expect("fin du programme");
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
        pid,
    }
}

/// Événements qu'ajoute `--observe`, absents sinon.
pub const OBSERVED: [&str; 2] = ["engine", "sample"];

/// Champs d'un échantillon, recopiés de `crates/load/README.md`.
const SAMPLE_FIELDS: [&str; 5] = ["at_us", "rss_bytes", "peak_bytes", "in_flight", "leased"];

/// `args` sous observation (`--observe`).
pub fn observed(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    args.push("--observe".to_owned());
    args
}

/// La trace sans ce qu'ajoute `--observe`.
pub fn without_observation(events: &[Json]) -> Vec<Json> {
    events
        .iter()
        .filter(|e| !OBSERVED.contains(&e["event"].as_str().unwrap_or("")))
        .cloned()
        .collect()
}

/// Vérifie ce qu'ajoute `--observe` à la trace de `run` sur `engine` : l'événement
/// `engine` juste après `lifecycle start`, au PID du programme lancé, puis un `sample`
/// juste après chaque mesure de portée `after` (fin d'unité), à la même étape, et nulle
/// part ailleurs. Rend les échantillons, dans l'ordre de la trace.
pub fn check_observation(run: &Run, engine: &str, after: &str) -> Vec<Json> {
    let events = &run.events;
    let source = if cfg!(windows) {
        "K32GetProcessMemoryInfo"
    } else {
        "/proc/self/status"
    };
    let engines: Vec<&Json> = events.iter().filter(|e| e["event"] == "engine").collect();
    assert_eq!(engines.len(), 1, "{engines:?}");
    assert_eq!(events[1]["event"], json!("engine"), "{}", events[1]);
    assert_eq!(events[1]["phase"], json!("setup"), "{}", events[1]);
    assert_eq!(
        events[1]["data"],
        json!({"pid": run.pid, "engine": engine, "embedded": engine == "sqlite", "source": source})
    );
    let closes = |event: &Json| event["event"] == "measure" && event["data"]["scope"] == after;
    let mut samples = Vec::new();
    for (index, event) in events.iter().enumerate() {
        if closes(event) {
            let next = &events[index + 1];
            assert_eq!(next["event"], json!("sample"), "sans échantillon : {event}");
            assert_eq!(next["step"], event["step"], "{next}");
        }
        if event["event"] != "sample" {
            continue;
        }
        assert!(closes(&events[index - 1]), "échantillon isolé : {event}");
        let data = event["data"].as_object().expect("objet");
        let mut keys: Vec<&str> = data.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = SAMPLE_FIELDS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{event}");
        assert!(data.values().all(Json::is_u64), "{event}");
        let (rss, peak) = (data["rss_bytes"].as_u64(), data["peak_bytes"].as_u64());
        assert!(rss > Some(0) && peak >= rss, "{event}");
        samples.push(event["data"].clone());
    }
    samples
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

/// Arguments du scénario `reads` ; `mode` absent : celui par défaut.
pub fn reads_args(
    engine: &str,
    roots: u64,
    fanout: u64,
    chunk: u64,
    mode: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "--engine".to_owned(),
        engine.to_owned(),
        "--scenario".to_owned(),
        "reads".to_owned(),
        "--roots".to_owned(),
        roots.to_string(),
        "--fanout".to_owned(),
        fanout.to_string(),
        "--chunk".to_owned(),
        chunk.to_string(),
    ];
    if let Some(mode) = mode {
        args.push("--mode".to_owned());
        args.push(mode.to_owned());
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
    let args = writes_args(engine, rows, batch, incomplete);
    load_ok(engine, &args, WRITES_CASE, env)
}

/// Lance le scénario `reads`, avec les mêmes contrôles que [`writes_ok`].
pub fn reads_ok(
    engine: &str,
    roots: u64,
    fanout: u64,
    chunk: u64,
    mode: Option<&str>,
    env: &[(&str, Option<&str>)],
) -> Run {
    let args = reads_args(engine, roots, fanout, chunk, mode);
    load_ok(engine, &args, READS_CASE, env)
}

pub fn load_ok(engine: &str, args: &[String], case: &str, env: &[(&str, Option<&str>)]) -> Run {
    let tmp = Scratch::new("load");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let run = run(&args, tmp.path(), env);
    assert_eq!(run.code, Some(0), "code {:?}\n{}", run.code, run.stderr);
    check_trace(&run.events, case);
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
/// `lifecycle` aux deux bouts, `case` de la charge.
pub fn check_trace(events: &[Json], case: &str) {
    assert!(events.len() >= 2, "trace trop courte {events:?}");
    let mut phase = 0;
    let mut step = 0;
    for event in events {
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

/// Suite des événements de l'étape `step`, hors observation : leur type, et leur portée
/// pour une mesure (`measure:<portée>`).
pub fn sequence_at(events: &[Json], step: u64) -> Vec<String> {
    events
        .iter()
        .filter(|e| e["phase"] == "run" && e["step"] == json!(step))
        .filter(|e| !OBSERVED.contains(&e["event"].as_str().unwrap_or("")))
        .map(|e| match e["event"].as_str().expect("type") {
            "measure" => format!("measure:{}", e["data"]["scope"].as_str().expect("portée")),
            kind => kind.to_owned(),
        })
        .collect()
}

/// Durée en µs de la seule mesure `scope` de l'étape `step`.
pub fn elapsed_at(events: &[Json], step: u64, scope: &str) -> u64 {
    let found: Vec<u64> = at(events, step, "measure")
        .iter()
        .filter(|m| m["scope"] == scope)
        .map(|m| m["elapsed_us"].as_u64().expect("entier"))
        .collect();
    assert_eq!(found.len(), 1, "étape {step}, {scope} : {found:?}");
    found[0]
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

/// SQL du scénario `reads`, recopié ici : marqueurs `?` sous SQLite, `$n` sous PostgreSQL.
pub fn reads_sql(engine: &str) -> (String, String) {
    let (first, second) = if engine == "postgres" {
        ("$1", "$2")
    } else {
        ("?", "?")
    };
    (
        format!("SELECT id, label FROM root WHERE id > {first} ORDER BY id LIMIT {second}"),
        format!(
            "SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id \
             WHERE r.id > {first} AND r.id <= {second} ORDER BY r.id, c.id"
        ),
    )
}

/// Compteurs d'une lecture recalculés ici : lignes, octets (8 par entier, longueur
/// UTF-8 d'un texte), empreinte FNV-1a 64 bits des lignes `"<v1>\t<v2>…\n"`.
struct Count {
    rows: u64,
    bytes: u64,
    hash: u64,
}

impl Count {
    fn new() -> Self {
        Self {
            rows: 0,
            bytes: 0,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }

    /// Ligne `(entiers, textes)` en alternance entier, texte.
    fn row(&mut self, pairs: &[(u64, String)]) {
        let mut line = Vec::new();
        for (number, text) in pairs {
            self.bytes += 8 + text.len() as u64;
            line.push(format!("{number}\t{text}"));
        }
        for byte in format!("{}\n", line.join("\t")).bytes() {
            self.hash ^= u64::from(byte);
            self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.rows += 1;
    }

    fn read(self, query: &str, mode: &str, sql: &str, round_trips: u64) -> Json {
        json!({
            "query": query,
            "mode": mode,
            "sql": [sql],
            "round_trips": round_trips,
            "rows": self.rows,
            "bytes": self.bytes,
            "digest": format!("fnv1a64:{:016x}", self.hash),
        })
    }
}

/// Événements `read` attendus du scénario `reads`, dans l'ordre des étapes : page de 100
/// racines au milieu, export par paquets de `chunk` jusqu'au premier incomplet, jointure
/// de la page à ses enfants.
pub fn expected_reads(engine: &str, roots: u64, fanout: u64, chunk: u64, mode: &str) -> Vec<Json> {
    let (keyset, join) = reads_sql(engine);
    let after = roots.saturating_sub(100) / 2;
    let page = after + 1..=(after + 100).min(roots);
    let root = |id: u64| (id, format!("root-{id}"));
    let mut first = Count::new();
    for id in page.clone() {
        first.row(&[root(id)]);
    }
    let mut export = Count::new();
    for id in 1..=roots {
        export.row(&[root(id)]);
    }
    let mut joined = Count::new();
    for id in page {
        for child in (id - 1) * fanout + 1..=id * fanout {
            joined.row(&[root(id), (child, format!("child-{child}"))]);
        }
    }
    vec![
        first.read("page", mode, &keyset, 1),
        export.read("export", mode, &keyset, roots / chunk + 1),
        joined.read("join", mode, &join, 1),
    ]
}

/// Vérifie la trace d'un scénario `reads` réussi : à chaque étape, sa lecture attendue,
/// sans erreur, le temps jusqu'à sa première ligne puis sa durée, de même origine (le
/// premier au plus égal à la seconde) ; puis la durée de la charge, à l'étape qui suit.
pub fn check_reads(events: &[Json], engine: &str, roots: u64, fanout: u64, chunk: u64, mode: &str) {
    let expected = expected_reads(engine, roots, fanout, chunk, mode);
    for (index, read) in (0u64..).zip(&expected) {
        assert_eq!(
            at(events, index, "read"),
            vec![read.clone()],
            "étape {index}"
        );
        assert_eq!(
            sequence_at(events, index),
            ["read", "measure:first_row", "measure:query"],
            "étape {index}"
        );
        let first_row = elapsed_at(events, index, "first_row");
        let query = elapsed_at(events, index, "query");
        assert!(first_row <= query, "étape {index} : {first_row} > {query}");
    }
    let last = expected.len() as u64;
    let measures = at(events, last, "measure");
    assert_eq!(measures.len(), 1, "{measures:?}");
    assert_eq!(measures[0]["scope"], json!("run"));
    assert!(measures[0]["elapsed_us"].is_u64(), "{measures:?}");
    let run: Vec<&Json> = events
        .iter()
        .filter(|e| e["phase"] == "run" && !OBSERVED.contains(&e["event"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(run.len(), 3 * 3 + 1, "{run:?}");
    let kinds: Vec<&Json> = events.iter().map(|e| &e["event"]).collect();
    assert!(
        kinds
            .iter()
            .all(|kind| ["lifecycle", "read", "measure"].contains(&kind.as_str().unwrap_or(""))),
        "{kinds:?}"
    );
}

/// Lectures d'une trace, SQL ramené aux marqueurs `?` : comparables entre moteurs.
pub fn reads_with_neutral_markers(events: &[Json]) -> Vec<Json> {
    events
        .iter()
        .filter(|e| e["event"] == "read")
        .map(|e| {
            let mut data = e["data"].clone();
            for sql in data["sql"].as_array_mut().expect("sql") {
                let text = sql
                    .as_str()
                    .expect("texte")
                    .replace("$1", "?")
                    .replace("$2", "?");
                *sql = json!(text);
            }
            data
        })
        .collect()
}

pub const WORKER_CASE: &str = "load.worker";
pub const SLOW_CASE: &str = "load.slow-consumer";
pub const GROWTH_CASE: &str = "load.growth";
/// Lignes lues par un lot complet, recopiées de `crates/load/README.md` : plus que la
/// file de 32 lignes du pilote SQLite, pour que le lecteur lent retienne le moteur.
pub const SLICE: u64 = 64;

/// Charge d'un worker : lots, concurrence, débit, clés, corpus, et délai par ligne du
/// consommateur lent (`None` : scénario `worker`, avec ses fautes).
#[derive(Debug, Clone, Copy)]
pub struct WorkerLoad {
    pub requests: u64,
    pub concurrency: u64,
    pub rate: u64,
    pub keys: u64,
    pub corpus: u64,
    pub delay_us: Option<u64>,
}

impl WorkerLoad {
    pub fn case(&self) -> &'static str {
        if self.delay_us.is_some() {
            SLOW_CASE
        } else {
            WORKER_CASE
        }
    }

    pub fn args(&self, engine: &str) -> Vec<String> {
        let scenario = if self.delay_us.is_some() {
            "slow-consumer"
        } else {
            "worker"
        };
        let mut args: Vec<String> = [
            "--engine",
            engine,
            "--scenario",
            scenario,
            "--requests",
            &self.requests.to_string(),
            "--concurrency",
            &self.concurrency.to_string(),
            "--rate",
            &self.rate.to_string(),
            "--keys",
            &self.keys.to_string(),
            "--corpus",
            &self.corpus.to_string(),
        ]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
        if let Some(delay) = self.delay_us {
            args.push("--consumer-delay-us".to_owned());
            args.push(delay.to_string());
        }
        args
    }

    /// Clés du lot `n`, faute d'écriture, première ligne lue moins un, abandon : la règle
    /// de `crates/load/README.md`, recopiée ici.
    fn lot(&self, n: u64) -> ([u64; 2], bool, u64, bool) {
        let first = (n - 1) % self.keys + 1;
        let mut second = ((n - 1) * 7 + 3) % self.keys + 1;
        if second == first {
            second = first % self.keys + 1;
        }
        let faults = self.delay_us.is_none();
        (
            [first.min(second), first.max(second)],
            faults && n.is_multiple_of(20),
            ((n - 1) * 37) % (self.corpus - SLICE + 1),
            faults && n.is_multiple_of(25),
        )
    }

    /// Événement `lot` attendu du lot `n`.
    pub fn expected_lot(&self, n: u64) -> Json {
        let (_, violation, after, abandon) = self.lot(n);
        let rows = if abandon { 5 } else { SLICE };
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for id in after + 1..=after + rows {
            for byte in format!("{id}\titem-{id}\n").bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        json!({
            "write": if violation { "rolled_back" } else { "committed" },
            "read": if abandon { "abandoned" } else { "complete" },
            "rows": rows,
            "digest": format!("fnv1a64:{hash:016x}"),
            "recovered": u64::from(violation) + u64::from(abandon),
        })
    }

    /// État attendu de `slot` : chaque lot validé a compté ses deux clés.
    pub fn expected_slots(&self) -> Json {
        let mut hits = vec![0u64; self.keys as usize];
        for n in 1..=self.requests {
            let (keys, violation, _, _) = self.lot(n);
            if !violation {
                for key in keys {
                    hits[(key - 1) as usize] += 1;
                }
            }
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for (id, count) in (1u64..).zip(&hits) {
            for byte in format!("{id}\t{count}\n").bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        json!({"slot": {
            "rows": self.keys,
            "hits": hits.iter().sum::<u64>(),
            "digest": format!("fnv1a64:{hash:016x}"),
        }})
    }

    /// Lance la charge et vérifie code 0, trace bien formée, base supprimée.
    pub fn run_ok(&self, engine: &str, env: &[(&str, Option<&str>)]) -> Run {
        load_ok(engine, &self.args(engine), self.case(), env)
    }

    /// Vérifie la trace d'une charge réussie : par lot, l'erreur attendue sur l'écriture
    /// fautive, son événement `lot`, sa durée et son retard ; puis la durée de la charge,
    /// le pool (toutes ses sessions rendues, jamais plus que sa taille, aucune remplacée)
    /// et l'état de `slot`. Rend l'événement `pool`.
    pub fn check(&self, events: &[Json], code: (&str, &str)) -> Json {
        for n in 1..=self.requests {
            let step = n - 1;
            let (_, violation, _, _) = self.lot(n);
            let errors = at(events, step, "error");
            if violation {
                assert_eq!(
                    errors,
                    vec![json!({
                        "category": "constraint_violation",
                        "phase": "execute",
                        "constraint": "unique",
                        "transient": false,
                        code.0: code.1,
                    })],
                    "lot {n}"
                );
            } else {
                assert!(errors.is_empty(), "lot {n} : {errors:?}");
            }
            assert_eq!(
                at(events, step, "lot"),
                vec![self.expected_lot(n)],
                "lot {n}"
            );
            let mut sequence = vec!["error"; usize::from(violation)];
            sequence.extend(["lot", "measure:first_row", "measure:lot", "measure:lag"]);
            assert_eq!(sequence_at(events, step), sequence, "lot {n}");
            // Même lecture abandonnée, le lot a lu des lignes : la première est relevée,
            // depuis le début de sa lecture, donc dans la durée du lot.
            let first_row = elapsed_at(events, step, "first_row");
            let lot = elapsed_at(events, step, "lot");
            assert!(first_row <= lot, "lot {n} : {first_row} > {lot}");
            elapsed_at(events, step, "lag");
        }
        let last = self.requests;
        let measures = at(events, last, "measure");
        assert_eq!(measures.len(), 1, "{measures:?}");
        assert_eq!(measures[0]["scope"], json!("run"));
        let pools = at(events, last, "pool");
        assert_eq!(pools.len(), 1, "{pools:?}");
        let pool = pools[0].clone();
        let field = |name: &str| pool[name].as_u64().expect("entier");
        assert_eq!(field("size"), self.concurrency, "{pool}");
        assert_eq!(field("idle"), field("open"), "session non rendue : {pool}");
        assert!((1..=self.concurrency).contains(&field("open")), "{pool}");
        assert!((1..=self.concurrency).contains(&field("peak")), "{pool}");
        assert_eq!(field("opened"), field("open"), "session remplacée : {pool}");
        assert_eq!(
            at(events, last, "db_state"),
            vec![json!({"state": self.expected_slots()})]
        );
        let last_step = events.iter().filter_map(|e| e["step"].as_u64()).max();
        assert_eq!(last_step, Some(last), "aucune étape après l'état final");
        let kinds = ["lifecycle", "error", "lot", "measure", "pool", "db_state"];
        for event in events {
            assert!(
                kinds.contains(&event["event"].as_str().unwrap_or("")),
                "{event}"
            );
        }
        pool
    }
}

/// La trace sans ses mesures ni l'état du pool, qui varient d'un lancement à l'autre.
pub fn without_measures_and_pool(events: &[Json]) -> Vec<Json> {
    without_measures(events)
        .into_iter()
        .filter(|e| e["event"] != json!("pool"))
        .collect()
}

/// Arguments du scénario `growth`.
pub fn growth_args(engine: &str, rows: u64, batch: u64, payload: u64) -> Vec<String> {
    [
        "--engine",
        engine,
        "--scenario",
        "growth",
        "--rows",
        &rows.to_string(),
        "--batch-size",
        &batch.to_string(),
        "--payload",
        &payload.to_string(),
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect()
}

/// Lance le scénario `growth` avec les contrôles de [`writes_ok`].
pub fn growth_ok(
    engine: &str,
    rows: u64,
    batch: u64,
    payload: u64,
    env: &[(&str, Option<&str>)],
) -> Run {
    load_ok(
        engine,
        &growth_args(engine, rows, batch, payload),
        GROWTH_CASE,
        env,
    )
}

/// État final attendu de `growth` : chaque entrée porte `record-<id>;` répété sur
/// `payload` octets.
pub fn expected_growth(rows: u64, payload: u64) -> Json {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for id in 1..=rows {
        let unit = format!("record-{id};");
        let text: String = unit.chars().cycle().take(payload as usize).collect();
        for byte in format!("{id}\t{text}\n").bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    json!({"growth": {
        "rows": rows,
        "min_id": 1,
        "max_id": rows,
        "digest": format!("fnv1a64:{hash:016x}"),
    }})
}

/// Vérifie la trace d'un scénario `growth` : chaque paquet validé, puis l'état final.
pub fn check_growth(events: &[Json], rows: u64, batch: u64, payload: u64) {
    let batches = rows.div_ceil(batch);
    for index in 0..batches {
        let size = ((index + 1) * batch).min(rows) - index * batch;
        assert_eq!(
            at(events, index, "result"),
            vec![json!({"affected": size, "commit_outcome": "committed"})],
            "paquet {index}"
        );
        assert!(at(events, index, "error").is_empty(), "paquet {index}");
        assert_eq!(at(events, index, "measure").len(), 1, "paquet {index}");
    }
    assert_eq!(
        at(events, batches, "db_state"),
        vec![json!({"state": expected_growth(rows, payload)})]
    );
}

/// `args` sur le témoin SQLx (`--driver sqlx`).
pub fn witness(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    args.extend(["--driver".to_owned(), "sqlx".to_owned()]);
    args
}

/// Lance la charge `args` sur doctrust puis sur le témoin SQLx : deux runs réussis dont
/// les traces sont identiques hors mesures et état du pool. Rend le run du témoin.
pub fn same_as_witness(
    engine: &str,
    args: &[String],
    case: &str,
    env: &[(&str, Option<&str>)],
) -> Run {
    let doctrust = load_ok(engine, args, case, env);
    let sqlx = load_ok(engine, &witness(args), case, env);
    assert_eq!(
        without_measures_and_pool(&doctrust.events),
        without_measures_and_pool(&sqlx.events),
        "{case} : doctrust et le témoin SQLx divergent"
    );
    sqlx
}
