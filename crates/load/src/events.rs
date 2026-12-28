//! Événements JSONL, format v1 de `tools/bench/README.md`, plus l'événement `measure`
//! des charges et, sous `--observe`, les événements `engine` et `sample`
//! (`crates/load/README.md`).
//!
//! Une ligne JSON par événement, terminée par `\n` et vidée aussitôt : le lanceur lit
//! le flux au fil de l'eau. L'enveloppe porte `v`, `case`, `phase`, `event`, `data`
//! et, en phase `run` seulement, `step` (indice du paquet). Même enveloppe que
//! `crates/conformance/src/events.rs`, dupliquée parce que ce crate n'a pas de
//! bibliothèque.

use crate::harness::micros;
use crate::memory::{self, Memory};
use crate::Failure;
use serde_json::{json, Map, Value as Json};
use std::io::{self, Write};
use std::time::Instant;

/// Version du format d'événements.
pub const FORMAT_VERSION: u64 = 1;

/// Phase de la trace ; `Run` porte l'indice de l'étape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Setup,
    Run(u64),
    Cleanup,
}

/// Enveloppe d'un événement de la charge `case`.
pub fn envelope(case: &str, phase: Phase, event: &str, data: Json) -> Json {
    let mut object = Map::new();
    object.insert("v".to_owned(), json!(FORMAT_VERSION));
    object.insert("case".to_owned(), json!(case));
    let name = match phase {
        Phase::Setup => "setup",
        Phase::Run(step) => {
            object.insert("step".to_owned(), json!(step));
            "run"
        }
        Phase::Cleanup => "cleanup",
    };
    object.insert("phase".to_owned(), json!(name));
    object.insert("event".to_owned(), json!(event));
    object.insert("data".to_owned(), data);
    Json::Object(object)
}

/// Observation sous `--observe` (docs/reference-php-et-memoire.md § X1.4, point 2) : un
/// échantillon après chaque fin d'unité (lot, paquet ou lecture).
#[derive(Debug, Clone, Copy)]
pub struct Observer {
    started: Instant,
}

impl Observer {
    /// Observation qui date ses échantillons à partir de maintenant.
    pub fn start() -> Self {
        Self {
            started: Instant::now(),
        }
    }

    /// Échantillon : mémoire du processus, unités encore en vol après celle qui vient de
    /// finir, sessions prêtées.
    pub fn sample(&self, in_flight: usize, leased: usize) -> Result<Reading, String> {
        let Memory { rss, peak } = memory::read()?;
        Ok(Reading {
            at_us: micros(self.started.elapsed()),
            rss,
            peak,
            in_flight,
            leased,
        })
    }
}

/// Relevé d'un échantillon. Rien que des entiers, sans allocation : le worker garde celui
/// de chaque lot jusqu'à son émission, et l'observation ne doit pas faire croître la
/// mémoire qu'elle mesure. Le JSON n'est construit qu'à l'émission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    at_us: u64,
    rss: u64,
    peak: u64,
    in_flight: usize,
    leased: usize,
}

impl Reading {
    /// Données de l'événement `sample` : ni valeur liée ni message d'erreur.
    fn to_json(self) -> Json {
        json!({
            "at_us": self.at_us,
            "rss_bytes": self.rss,
            "peak_bytes": self.peak,
            "in_flight": self.in_flight,
            "leased": self.leased,
        })
    }
}

/// Échantillon pris à la fin d'une unité ; `None` sans observation.
pub type Sample = Option<Result<Reading, String>>;

/// Écrit les événements d'une charge sur `out`.
pub struct Emitter<W: Write> {
    case: &'static str,
    out: W,
    observer: Option<Observer>,
}

impl<W: Write> Emitter<W> {
    pub fn new(case: &'static str, out: W) -> Self {
        Self {
            case,
            out,
            observer: None,
        }
    }

    /// Le même, sous l'observation `observer`.
    pub fn observed_by(self, observer: Option<Observer>) -> Self {
        Self { observer, ..self }
    }

    pub fn observer(&self) -> Option<Observer> {
        self.observer
    }

    /// Échantillon de fin d'unité, s'il y a observation.
    pub fn sample(&self, in_flight: usize, leased: usize) -> Sample {
        self.observer
            .map(|observer| observer.sample(in_flight, leased))
    }

    /// Écrit l'échantillon `sample` à l'étape `phase` ; un relevé en échec arrête la charge
    /// (code 3). Sans observation, rien n'est écrit.
    pub fn emit_sample(&mut self, phase: Phase, sample: Sample) -> Result<(), Failure> {
        match sample {
            None => Ok(()),
            Some(Ok(reading)) => Ok(self.emit(phase, "sample", reading.to_json())?),
            Some(Err(reason)) => Err(Failure::Environment(format!("relevé mémoire : {reason}"))),
        }
    }

    /// Écrit une ligne et la vide.
    pub fn emit(&mut self, phase: Phase, event: &str, data: Json) -> io::Result<()> {
        let line = envelope(self.case, phase, event, data);
        serde_json::to_writer(&mut self.out, &line)?;
        self.out.write_all(b"\n")?;
        self.out.flush()
    }

    #[cfg(test)]
    pub fn into_inner(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_carries_the_step_only_in_run() {
        assert_eq!(
            envelope(
                "load.writes",
                Phase::Setup,
                "lifecycle",
                json!({"status": "start"})
            ),
            json!({"v": 1, "case": "load.writes", "phase": "setup", "event": "lifecycle", "data": {"status": "start"}})
        );
        assert_eq!(
            envelope(
                "load.writes",
                Phase::Run(3),
                "measure",
                json!({"scope": "batch", "elapsed_us": 12})
            ),
            json!({"v": 1, "case": "load.writes", "phase": "run", "step": 3, "event": "measure",
                   "data": {"scope": "batch", "elapsed_us": 12}})
        );
    }

    #[test]
    fn each_event_is_one_line() {
        let mut emitter = Emitter::new("load.writes", Vec::new());
        emitter
            .emit(Phase::Setup, "lifecycle", json!({"status": "start"}))
            .expect("écriture");
        emitter
            .emit(
                Phase::Run(0),
                "result",
                json!({"affected": 500, "commit_outcome": "committed"}),
            )
            .expect("écriture");
        let text = String::from_utf8(emitter.into_inner()).expect("UTF-8");
        let lines: Vec<&str> = text.split_terminator('\n').collect();
        assert_eq!(lines.len(), 2, "{text:?}");
        assert!(text.ends_with('\n'));
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn a_sample_holds_the_memory_the_units_in_flight_and_the_leased_sessions() {
        let observer = Observer::start();
        let sample = observer.sample(3, 2).expect("relevé").to_json();
        let mut keys: Vec<&str> = sample
            .as_object()
            .expect("objet")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["at_us", "in_flight", "leased", "peak_bytes", "rss_bytes"]
        );
        assert_eq!(
            (&sample["in_flight"], &sample["leased"]),
            (&json!(3), &json!(2))
        );
        let (rss, peak) = (sample["rss_bytes"].as_u64(), sample["peak_bytes"].as_u64());
        assert!(rss > Some(0) && peak >= rss, "{sample}");
        assert!(sample["at_us"].is_u64(), "{sample}");
    }

    #[test]
    fn a_kept_reading_holds_no_heap() {
        // Gardé avec chaque lot du worker jusqu'à son émission : aucune allocation, donc
        // rien qui croisse avec le nombre de lots.
        fn copy<T: Copy>() {}
        copy::<Reading>();
        assert!(!std::mem::needs_drop::<Reading>());
    }

    #[test]
    fn without_observer_nothing_is_sampled_nor_written() {
        let mut emitter = Emitter::new("load.writes", Vec::new());
        assert!(emitter.observer().is_none());
        let sample = emitter.sample(0, 0);
        assert!(sample.is_none());
        emitter
            .emit_sample(Phase::Run(0), sample)
            .expect("rien à écrire");
        assert!(emitter.into_inner().is_empty());
    }

    #[test]
    fn a_sample_is_written_at_its_step_and_a_failed_reading_stops_the_load() {
        let mut emitter =
            Emitter::new("load.writes", Vec::new()).observed_by(Some(Observer::start()));
        assert!(emitter.observer().is_some());
        let reading = Reading {
            at_us: 1,
            rss: 8,
            peak: 9,
            in_flight: 0,
            leased: 0,
        };
        let data =
            json!({"at_us": 1, "rss_bytes": 8, "peak_bytes": 9, "in_flight": 0, "leased": 0});
        emitter
            .emit_sample(Phase::Run(4), Some(Ok(reading)))
            .expect("écriture");
        let failed = emitter.emit_sample(Phase::Run(5), Some(Err("refusé".to_owned())));
        assert!(
            matches!(&failed, Err(Failure::Environment(reason)) if reason == "relevé mémoire : refusé"),
            "{failed:?}"
        );
        let text = String::from_utf8(emitter.into_inner()).expect("UTF-8");
        let lines: Vec<Json> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect();
        assert_eq!(
            lines,
            [envelope("load.writes", Phase::Run(4), "sample", data)]
        );
    }
}
