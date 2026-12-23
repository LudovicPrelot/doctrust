//! Événements JSONL, format v1 de `tools/bench/README.md`, plus l'événement `measure`
//! des charges (`crates/load/README.md`).
//!
//! Une ligne JSON par événement, terminée par `\n` et vidée aussitôt : le lanceur lit
//! le flux au fil de l'eau. L'enveloppe porte `v`, `case`, `phase`, `event`, `data`
//! et, en phase `run` seulement, `step` (indice du paquet). Même enveloppe que
//! `crates/conformance/src/events.rs`, dupliquée parce que ce crate n'a pas de
//! bibliothèque.

use serde_json::{json, Map, Value as Json};
use std::io::{self, Write};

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

/// Écrit les événements d'une charge sur `out`.
pub struct Emitter<W: Write> {
    case: &'static str,
    out: W,
}

impl<W: Write> Emitter<W> {
    pub fn new(case: &'static str, out: W) -> Self {
        Self { case, out }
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
}
