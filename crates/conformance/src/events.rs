//! Événements JSONL, format v1 de `tools/bench/README.md`.
//!
//! Une ligne JSON par événement, terminée par `\n` et vidée aussitôt : le lanceur lit
//! le flux au fil de l'eau. L'enveloppe porte `v`, `case`, `phase`, `event`, `data`
//! et, en phase `run` seulement, `step` (indice de l'opération du cas).

use serde_json::{json, Map, Value as Json};
use std::io::{self, Write};

/// Version du format d'événements.
pub const FORMAT_VERSION: u64 = 1;

/// Phase de la trace ; `Run` porte l'indice de l'opération.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Setup,
    Run(usize),
    Cleanup,
}

/// Enveloppe d'un événement du cas `case`.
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

/// Écrit les événements d'un cas sur `out`.
pub struct Emitter<W: Write> {
    case: String,
    out: W,
}

impl<W: Write> Emitter<W> {
    pub fn new(case: &str, out: W) -> Self {
        Self {
            case: case.to_owned(),
            out,
        }
    }

    /// Écrit une ligne et la vide.
    pub fn emit(&mut self, phase: Phase, event: &str, data: Json) -> io::Result<()> {
        let line = envelope(&self.case, phase, event, data);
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
    use serde_json::json;

    #[test]
    fn the_envelope_carries_the_step_only_in_run() {
        assert_eq!(
            envelope(
                "dbal.a.b",
                Phase::Setup,
                "lifecycle",
                json!({"status": "start"})
            ),
            json!({"v": 1, "case": "dbal.a.b", "phase": "setup", "event": "lifecycle", "data": {"status": "start"}})
        );
        assert_eq!(
            envelope("dbal.a.b", Phase::Run(3), "tx_state", json!({"depth": 1})),
            json!({"v": 1, "case": "dbal.a.b", "phase": "run", "step": 3, "event": "tx_state", "data": {"depth": 1}})
        );
        assert_eq!(
            envelope(
                "dbal.a.b",
                Phase::Cleanup,
                "lifecycle",
                json!({"status": "end"})
            ),
            json!({"v": 1, "case": "dbal.a.b", "phase": "cleanup", "event": "lifecycle", "data": {"status": "end"}})
        );
    }

    #[test]
    fn each_event_is_one_line() {
        let mut emitter = Emitter::new("dbal.a.b", Vec::new());
        emitter
            .emit(Phase::Setup, "lifecycle", json!({"status": "start"}))
            .expect("écriture");
        emitter
            .emit(
                Phase::Run(0),
                "result",
                json!({"rows": {"values": [["a\nb"]]}}),
            )
            .expect("écriture");
        let text = String::from_utf8(emitter.into_inner()).expect("UTF-8");
        let lines: Vec<&str> = text.split_terminator('\n').collect();
        assert_eq!(lines.len(), 2, "{text:?}");
        assert!(text.ends_with('\n'));
        let second: Json = serde_json::from_str(lines[1]).expect("JSON");
        assert_eq!(second["data"]["rows"]["values"][0][0], json!("a\nb"));
    }
}
