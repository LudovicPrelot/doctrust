//! Programme de charge de X1.3 (docs/reference-php-et-memoire.md § X1.3,
//! `crates/load/README.md`).
//!
//! ```text
//! doctrust-load --engine <sqlite|postgres> --scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>]
//! doctrust-load --engine <sqlite|postgres> --scenario reads --roots <n> --fanout <n> --chunk <n> [--mode <stream|buffered>]
//! ```
//!
//! Il crée une base fraîche, y exécute la charge par l'API publique de `doctrust-dbal`,
//! vérifie ce qu'elle a observé et écrit sur stdout un événement JSONL par observation
//! (format v1 de `tools/bench/README.md`, plus les événements `measure` et `read`).
//! Diagnostics sur stderr. Codes de sortie : voir [`Failure`].

mod entries;
mod events;
mod fresh;
mod harness;
mod observe;
mod reads;
mod writes;

use entries::Plan;
use fresh::Engine;
use reads::{Mode, Shape};
use std::ffi::OsString;
use std::fmt;
use std::io;

const USAGE: &str = "usage : doctrust-load --engine <sqlite|postgres> \
                     (--scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>] \
                     | --scenario reads --roots <n> --fanout <n> --chunk <n> [--mode <stream|buffered>])";

/// Raison d'un arrêt, et code de sortie du programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Charge arrêtée, résultat ou état final faux, base non supprimée : code 1.
    Stopped(String),
    /// Usage invalide : code 2.
    Usage(String),
    /// Environnement absent (DSN, base) : code 3.
    Environment(String),
}

impl Failure {
    pub fn code(&self) -> i32 {
        match self {
            Failure::Stopped(_) => 1,
            Failure::Usage(_) => 2,
            Failure::Environment(_) => 3,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Stopped(reason) | Failure::Usage(reason) | Failure::Environment(reason) => {
                f.write_str(reason)
            }
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Stopped(format!("sortie standard : {error}"))
    }
}

/// Charge à exécuter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    /// Écritures par lots (§ X1.3 point 1).
    Writes(Plan),
    /// Lectures paginées, export incrémental et jointure (§ X1.3 point 2).
    Reads(Shape),
}

/// Arguments de la ligne de commande.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    engine: Engine,
    scenario: Scenario,
}

/// Drapeaux propres à un scénario.
const WRITES_FLAGS: [&str; 3] = ["--rows", "--batch-size", "--incomplete-batch"];
const READS_FLAGS: [&str; 4] = ["--roots", "--fanout", "--chunk", "--mode"];

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, Failure> {
    let usage = |reason: String| Failure::Usage(format!("{reason}\n{USAGE}"));
    let names: Vec<&str> = ["--engine", "--scenario"]
        .into_iter()
        .chain(WRITES_FLAGS)
        .chain(READS_FLAGS)
        .collect();
    let mut values: Vec<Option<OsString>> = vec![None; names.len()];
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let Some(index) = flag
            .to_str()
            .and_then(|text| names.iter().position(|name| *name == text))
        else {
            return Err(usage(format!(
                "argument inconnu : {}",
                flag.to_string_lossy()
            )));
        };
        let value = args
            .next()
            .ok_or_else(|| usage(format!("{} sans valeur", flag.to_string_lossy())))?;
        if values[index].replace(value).is_some() {
            return Err(usage(format!("{} répété", flag.to_string_lossy())));
        }
    }
    let mut take = |name: &str| {
        let index = names
            .iter()
            .position(|known| *known == name)
            .expect("drapeau connu");
        values[index].take()
    };
    let missing = |name: &str| usage(format!("{name} manquant"));
    let number = |name: &str, value: OsString| -> Result<u64, Failure> {
        value
            .to_str()
            .and_then(|text| text.parse::<u64>().ok())
            .ok_or_else(|| {
                usage(format!(
                    "{name} : entier positif attendu, lu {}",
                    value.to_string_lossy()
                ))
            })
    };
    let engine = take("--engine").ok_or_else(|| missing("--engine"))?;
    let engine = engine
        .to_str()
        .and_then(Engine::parse)
        .ok_or_else(|| usage(format!("moteur inconnu : {}", engine.to_string_lossy())))?;
    let scenario = take("--scenario").ok_or_else(|| missing("--scenario"))?;
    let (name, foreign) = match scenario.to_str() {
        Some("writes") => ("writes", READS_FLAGS.as_slice()),
        Some("reads") => ("reads", WRITES_FLAGS.as_slice()),
        _ => {
            return Err(usage(format!(
                "scénario inconnu : {}",
                scenario.to_string_lossy()
            )))
        }
    };
    for &flag in foreign {
        if take(flag).is_some() {
            return Err(usage(format!("{flag} hors du scénario {name}")));
        }
    }
    let mut required = |name: &str| -> Result<u64, Failure> {
        number(name, take(name).ok_or_else(|| missing(name))?)
    };
    let scenario = if name == "writes" {
        let rows = required("--rows")?;
        let batch_size = required("--batch-size")?;
        let incomplete = take("--incomplete-batch")
            .map(|value| number("--incomplete-batch", value))
            .transpose()?;
        Scenario::Writes(Plan::new(rows, batch_size, incomplete).map_err(usage)?)
    } else {
        let roots = required("--roots")?;
        let fanout = required("--fanout")?;
        let chunk = required("--chunk")?;
        let mode = match take("--mode") {
            None => Mode::Stream,
            Some(value) => value
                .to_str()
                .and_then(Mode::parse)
                .ok_or_else(|| usage(format!("mode inconnu : {}", value.to_string_lossy())))?,
        };
        Scenario::Reads(Shape::new(roots, fanout, chunk, mode).map_err(usage)?)
    };
    Ok(Args { engine, scenario })
}

fn main() {
    let outcome = parse_args(std::env::args_os().skip(1)).and_then(|args| {
        let out = std::io::stdout().lock();
        match args.scenario {
            Scenario::Writes(plan) => harness::run(args.engine, &writes::Writes(plan), out),
            Scenario::Reads(shape) => harness::run(args.engine, &reads::Reads(shape), out),
        }
    });
    if let Err(failure) = outcome {
        eprintln!("doctrust-load: {failure}");
        std::process::exit(failure.code());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, Failure> {
        parse_args(list.iter().map(OsString::from))
    }

    #[test]
    fn the_arguments_are_read() {
        assert_eq!(
            args(&[
                "--engine",
                "postgres",
                "--scenario",
                "writes",
                "--rows",
                "20000",
                "--batch-size",
                "500",
                "--incomplete-batch",
                "3",
            ]),
            Ok(Args {
                engine: Engine::Postgres,
                scenario: Scenario::Writes(Plan::new(20_000, 500, Some(3)).expect("plan")),
            })
        );
        assert_eq!(
            args(&[
                "--batch-size",
                "500",
                "--rows",
                "100000",
                "--scenario",
                "writes",
                "--engine",
                "sqlite",
            ])
            .map(|parsed| parsed.scenario),
            Ok(Scenario::Writes(
                Plan::new(100_000, 500, None).expect("plan")
            ))
        );
        assert_eq!(
            args(&[
                "--engine",
                "sqlite",
                "--scenario",
                "reads",
                "--roots",
                "1000",
                "--fanout",
                "50",
                "--chunk",
                "250",
            ]),
            Ok(Args {
                engine: Engine::Sqlite,
                scenario: Scenario::Reads(Shape::new(1_000, 50, 250, Mode::Stream).expect("forme")),
            })
        );
        assert_eq!(
            args(&[
                "--mode",
                "buffered",
                "--chunk",
                "7",
                "--fanout",
                "2",
                "--roots",
                "10",
                "--scenario",
                "reads",
                "--engine",
                "postgres",
            ])
            .map(|parsed| parsed.scenario),
            Ok(Scenario::Reads(
                Shape::new(10, 2, 7, Mode::Buffered).expect("forme")
            ))
        );
    }

    #[test]
    fn a_bad_command_line_is_a_usage_failure() {
        let full = [
            "--engine",
            "sqlite",
            "--scenario",
            "writes",
            "--rows",
            "10",
            "--batch-size",
            "5",
        ];
        let reads = [
            "--engine",
            "sqlite",
            "--scenario",
            "reads",
            "--roots",
            "10",
            "--fanout",
            "2",
            "--chunk",
            "5",
        ];
        let with = |base: &[&'static str], extra: &[&'static str]| -> Vec<&'static str> {
            base.iter().chain(extra.iter()).copied().collect()
        };
        for list in [
            vec![],
            full[..6].to_vec(),
            with(&full, &["--incomplete-batch"]),
            with(&full, &["--incomplete-batch", "2"]),
            with(&full, &["--incomplete-batch", "-1"]),
            with(&full, &["--seed", "1"]),
            with(&full, &["--engine", "sqlite"]),
            with(&full, &["--roots", "10"]),
            with(&full, &["--mode", "stream"]),
            reads[..8].to_vec(),
            with(&reads, &["--rows", "10"]),
            with(&reads, &["--batch-size", "5"]),
            with(&reads, &["--incomplete-batch", "0"]),
            with(&reads, &["--mode", "memory"]),
            with(&reads, &["--mode", "stream", "--mode", "buffered"]),
            with(
                &reads[..4],
                &["--roots", "0", "--fanout", "2", "--chunk", "5"],
            ),
            with(
                &reads[..4],
                &["--roots", "10", "--fanout", "0", "--chunk", "5"],
            ),
            with(
                &reads[..4],
                &["--roots", "10", "--fanout", "2", "--chunk", "0"],
            ),
            with(
                &reads[..4],
                &[
                    "--roots",
                    "4611686018427387904",
                    "--fanout",
                    "2",
                    "--chunk",
                    "5",
                ],
            ),
            vec![
                "--engine",
                "sqlite",
                "--scenario",
                "writes",
                "--rows",
                "0",
                "--batch-size",
                "5",
            ],
            vec![
                "--engine",
                "sqlite",
                "--scenario",
                "writes",
                "--rows",
                "10",
                "--batch-size",
                "5.0",
            ],
            vec![
                "--engine",
                "sqlite",
                "--scenario",
                "reads",
                "--rows",
                "10",
                "--batch-size",
                "5",
            ],
            vec![
                "--engine",
                "sqlite",
                "--scenario",
                "export",
                "--roots",
                "10",
            ],
        ] {
            match args(&list) {
                Err(failure) => {
                    assert_eq!(failure.code(), 2, "{list:?}");
                    assert!(failure.to_string().contains(USAGE), "{list:?}");
                }
                Ok(parsed) => panic!("refus attendu pour {list:?}, lu {parsed:?}"),
            }
        }
    }
}
