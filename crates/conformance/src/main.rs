//! Programme sous test du lanceur de conformité (docs/reference-php-et-memoire.md
//! § X1.2, `tools/bench/README.md`).
//!
//! ```text
//! doctrust-conformance --engine <sqlite|postgres> --fixtures <racine du corpus> --case <cas.json>
//! ```
//!
//! Il crée une base fraîche, y charge le jeu du cas, exécute ses opérations par l'API
//! publique de `doctrust-dbal` et écrit sur stdout un événement JSONL par observation.
//! Il rapporte ce qu'il observe et ne compare rien à l'attente du cas. Diagnostics sur
//! stderr. Codes de sortie : voir [`runner::Failure`] et `crates/conformance/README.md`.

mod canonical;
mod database;
mod events;
mod fixture;
mod observe;
mod placeholders;
mod runner;

use database::Engine;
use runner::Failure;
use std::ffi::OsString;
use std::path::PathBuf;

const USAGE: &str =
    "usage : doctrust-conformance --engine <sqlite|postgres> --fixtures <racine> --case <cas.json>";

/// Arguments de la ligne de commande.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    engine: Engine,
    fixtures: PathBuf,
    case: PathBuf,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, Failure> {
    let usage = |reason: String| Failure::Usage(format!("{reason}\n{USAGE}"));
    let (mut engine, mut fixtures, mut case) = (None, None, None);
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let slot = match flag.to_str() {
            Some("--engine") => &mut engine,
            Some("--fixtures") => &mut fixtures,
            Some("--case") => &mut case,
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
    let engine = engine.ok_or_else(|| missing("--engine"))?;
    let engine = engine
        .to_str()
        .and_then(Engine::parse)
        .ok_or_else(|| usage(format!("moteur inconnu : {}", engine.to_string_lossy())))?;
    Ok(Args {
        engine,
        fixtures: fixtures.ok_or_else(|| missing("--fixtures"))?.into(),
        case: case.ok_or_else(|| missing("--case"))?.into(),
    })
}

fn main() {
    let outcome = parse_args(std::env::args_os().skip(1)).and_then(|args| {
        runner::run_case(
            args.engine,
            &args.fixtures,
            &args.case,
            std::io::stdout().lock(),
        )
    });
    if let Err(failure) = outcome {
        eprintln!("doctrust-conformance: {failure}");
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
    fn the_three_arguments_are_read() {
        assert_eq!(
            args(&[
                "--engine",
                "postgres",
                "--fixtures",
                "contracts/fixtures",
                "--case",
                "c.json"
            ]),
            Ok(Args {
                engine: Engine::Postgres,
                fixtures: PathBuf::from("contracts/fixtures"),
                case: PathBuf::from("c.json"),
            })
        );
    }

    #[test]
    fn a_bad_command_line_is_a_usage_failure() {
        for list in [
            &[][..],
            &["--engine", "sqlite", "--fixtures", "f"][..],
            &["--engine", "mysql", "--fixtures", "f", "--case", "c"][..],
            &["--engine", "sqlite", "--fixtures", "f", "--case"][..],
            &[
                "--engine",
                "sqlite",
                "--fixtures",
                "f",
                "--case",
                "c",
                "--seed",
                "1",
            ][..],
            &[
                "--engine",
                "sqlite",
                "--engine",
                "sqlite",
                "--fixtures",
                "f",
                "--case",
                "c",
            ][..],
        ] {
            match args(list) {
                Err(failure) => assert_eq!(failure.code(), 2, "{list:?}"),
                Ok(parsed) => panic!("refus attendu pour {list:?}, lu {parsed:?}"),
            }
        }
    }
}
