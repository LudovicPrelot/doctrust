//! Programme de charge de X1.3 (docs/reference-php-et-memoire.md § X1.3,
//! `crates/load/README.md`).
//!
//! ```text
//! doctrust-load --engine <sqlite|postgres> --scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>]
//! ```
//!
//! Il crée une base fraîche, y exécute la charge par l'API publique de `doctrust-dbal`,
//! relit l'état final et écrit sur stdout un événement JSONL par observation (format v1
//! de `tools/bench/README.md`, plus l'événement `measure`). Diagnostics sur stderr.
//! Codes de sortie : voir [`Failure`].

mod entries;
mod events;
mod fresh;
mod observe;
mod writes;

use entries::Plan;
use fresh::Engine;
use std::ffi::OsString;
use std::fmt;
use std::io;

const USAGE: &str = "usage : doctrust-load --engine <sqlite|postgres> --scenario writes \
                     --rows <n> --batch-size <n> [--incomplete-batch <indice>]";

/// Raison d'un arrêt, et code de sortie du programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Charge arrêtée, état final faux ou base non supprimée : code 1.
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
    Writes,
}

/// Arguments de la ligne de commande.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    engine: Engine,
    scenario: Scenario,
    plan: Plan,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, Failure> {
    let usage = |reason: String| Failure::Usage(format!("{reason}\n{USAGE}"));
    let (mut engine, mut scenario, mut rows, mut batch_size, mut incomplete) =
        (None, None, None, None, None);
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let slot = match flag.to_str() {
            Some("--engine") => &mut engine,
            Some("--scenario") => &mut scenario,
            Some("--rows") => &mut rows,
            Some("--batch-size") => &mut batch_size,
            Some("--incomplete-batch") => &mut incomplete,
            _ => {
                return Err(usage(format!(
                    "argument inconnu : {}",
                    flag.to_string_lossy()
                )))
            }
        };
        let value = args
            .next()
            .ok_or_else(|| usage(format!("{} sans valeur", flag.to_string_lossy())))?;
        if slot.replace(value).is_some() {
            return Err(usage(format!("{} répété", flag.to_string_lossy())));
        }
    }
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
    let engine = engine.ok_or_else(|| missing("--engine"))?;
    let engine = engine
        .to_str()
        .and_then(Engine::parse)
        .ok_or_else(|| usage(format!("moteur inconnu : {}", engine.to_string_lossy())))?;
    let scenario = scenario.ok_or_else(|| missing("--scenario"))?;
    let scenario = match scenario.to_str() {
        Some("writes") => Scenario::Writes,
        _ => {
            return Err(usage(format!(
                "scénario inconnu : {}",
                scenario.to_string_lossy()
            )))
        }
    };
    let rows = number("--rows", rows.ok_or_else(|| missing("--rows"))?)?;
    let batch_size = number(
        "--batch-size",
        batch_size.ok_or_else(|| missing("--batch-size"))?,
    )?;
    let incomplete = incomplete
        .map(|value| number("--incomplete-batch", value))
        .transpose()?;
    let plan = Plan::new(rows, batch_size, incomplete).map_err(usage)?;
    Ok(Args {
        engine,
        scenario,
        plan,
    })
}

fn main() {
    let outcome = parse_args(std::env::args_os().skip(1)).and_then(|args| match args.scenario {
        Scenario::Writes => writes::run(args.engine, &args.plan, std::io::stdout().lock()),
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
                scenario: Scenario::Writes,
                plan: Plan::new(20_000, 500, Some(3)).expect("plan"),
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
            .map(|parsed| parsed.plan),
            Plan::new(100_000, 500, None).map_err(Failure::Usage)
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
        let with = |extra: &[&'static str]| -> Vec<&'static str> {
            full.iter().chain(extra.iter()).copied().collect()
        };
        for list in [
            vec![],
            full[..6].to_vec(),
            with(&["--incomplete-batch"]),
            with(&["--incomplete-batch", "2"]),
            with(&["--incomplete-batch", "-1"]),
            with(&["--seed", "1"]),
            with(&["--engine", "sqlite"]),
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
