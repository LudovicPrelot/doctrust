//! Programme de charge de X1.3 (docs/reference-php-et-memoire.md § X1.3,
//! `crates/load/README.md`).
//!
//! ```text
//! doctrust-load --engine <sqlite|postgres> --scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>]
//! doctrust-load --engine <sqlite|postgres> --scenario reads --roots <n> --fanout <n> --chunk <n> [--mode <stream|buffered>]
//! doctrust-load --engine <sqlite|postgres> --scenario worker --requests <n> --concurrency <n> --rate <n> --keys <n> --corpus <n>
//! doctrust-load --engine <sqlite|postgres> --scenario slow-consumer --requests <n> --concurrency <n> --rate <n> --keys <n> --corpus <n> --consumer-delay-us <n>
//! doctrust-load --engine <sqlite|postgres> --scenario growth --rows <n> --batch-size <n> --payload <octets>
//! doctrust-load --version
//! ```
//!
//! `--version`, seul, affiche `doctrust-load <version> (<release|debug>)` : `run.py endurance`
//! (X1.4) ne mesure qu'un build release.
//!
//! `--observe`, sans valeur, ajoute à la trace ce qu'en relève le programme lui-même
//! (docs/reference-php-et-memoire.md § X1.4, point 2) : l'événement `engine` après
//! `lifecycle start`, puis un `sample` après chaque fin de lot, de paquet ou de lecture
//! ([`memory`]). Sans lui, la trace est celle de X1.3. Sur un système dont la mémoire ne
//! se relève pas (ni Linux ni Windows), il est refusé avant le premier événement (code 3).
//!
//! `--driver sqlx` (défaut `doctrust`) exécute la section mesurée directement par SQLx :
//! c'est le témoin de coût ([`direct`]), mêmes instructions, mêmes paramètres et mêmes
//! transactions ; initialisation et vérification restent celles de doctrust.
//!
//! Il crée une base fraîche, y exécute la charge par l'API publique de `doctrust-dbal`,
//! vérifie ce qu'elle a observé et écrit sur stdout un événement JSONL par observation
//! (format v1 de `tools/bench/README.md`, plus les événements `measure`, `read`, `lot`,
//! `pool` et, sous `--observe`, `engine` et `sample`). Diagnostics sur stderr. Codes de
//! sortie : voir [`Failure`].

mod access;
mod direct;
mod entries;
mod events;
mod fresh;
mod harness;
mod memory;
mod observe;
mod reads;
mod worker;
mod writes;

use access::Driver;
use entries::Plan;
use events::Observer;
use fresh::Engine;
use reads::{Mode, Shape};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::time::Duration;
use worker::{Profile, Worker};
use writes::Writes;

const USAGE: &str = "usage : doctrust-load --engine <sqlite|postgres> [--driver <doctrust|sqlx>] \
                     (--scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>] \
                     | --scenario reads --roots <n> --fanout <n> --chunk <n> [--mode <stream|buffered>] \
                     | --scenario worker --requests <n> --concurrency <n> --rate <n> --keys <n> --corpus <n> \
                     | --scenario slow-consumer --requests <n> --concurrency <n> --rate <n> --keys <n> \
                     --corpus <n> --consumer-delay-us <n> \
                     | --scenario growth --rows <n> --batch-size <n> --payload <octets>) \
                     [--observe]\n\
                     ou : doctrust-load --version";

/// Raison d'un arrêt, et code de sortie du programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Charge arrêtée, résultat ou état final faux, base non supprimée : code 1.
    Stopped(String),
    /// Usage invalide : code 2.
    Usage(String),
    /// Environnement absent (DSN, base, relevé mémoire) : code 3.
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
    /// Écritures par lots (§ X1.3 point 1) ; insertion à volume croissant (`growth`,
    /// § X1.3 point 3).
    Writes(Writes),
    /// Lectures paginées, export incrémental et jointure (§ X1.3 point 2).
    Reads(Shape),
    /// Worker durable, avec ses fautes ou son consommateur lent (§ X1.3 point 3).
    Worker(Worker),
}

/// Arguments de la ligne de commande.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    engine: Engine,
    driver: Driver,
    scenario: Scenario,
    /// `--observe` : relevé du programme par lui-même (X1.4, point 2).
    observe: bool,
}

/// Drapeau sans valeur de l'observation.
const OBSERVE: &str = "--observe";

/// Options de la charge du worker.
const WORKER_FLAGS: [&str; 5] = [
    "--requests",
    "--concurrency",
    "--rate",
    "--keys",
    "--corpus",
];

/// Scénarios et leurs options ; toute autre option de charge est refusée.
const SCENARIOS: [(&str, &[&str]); 5] = [
    ("writes", &["--rows", "--batch-size", "--incomplete-batch"]),
    ("reads", &["--roots", "--fanout", "--chunk", "--mode"]),
    ("worker", &WORKER_FLAGS),
    (
        "slow-consumer",
        &[
            "--requests",
            "--concurrency",
            "--rate",
            "--keys",
            "--corpus",
            "--consumer-delay-us",
        ],
    ),
    ("growth", &["--rows", "--batch-size", "--payload"]),
];

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, Failure> {
    let usage = |reason: String| Failure::Usage(format!("{reason}\n{USAGE}"));
    let mut names: Vec<&str> = vec!["--engine", "--driver", "--scenario"];
    for (_, flags) in SCENARIOS {
        for &flag in flags {
            if !names.contains(&flag) {
                names.push(flag);
            }
        }
    }
    let mut values: Vec<Option<OsString>> = vec![None; names.len()];
    let mut observe = false;
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        if flag == OBSERVE {
            if observe {
                return Err(usage(format!("{OBSERVE} répété")));
            }
            observe = true;
            continue;
        }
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
    let position = |name: &str| {
        names
            .iter()
            .position(|known| *known == name)
            .expect("drapeau connu")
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
    let engine = values[position("--engine")]
        .take()
        .ok_or_else(|| missing("--engine"))?;
    let engine = engine
        .to_str()
        .and_then(Engine::parse)
        .ok_or_else(|| usage(format!("moteur inconnu : {}", engine.to_string_lossy())))?;
    let driver = match values[position("--driver")].take() {
        None => Driver::Doctrust,
        Some(value) => value
            .to_str()
            .and_then(Driver::parse)
            .ok_or_else(|| usage(format!("pilote inconnu : {}", value.to_string_lossy())))?,
    };
    let scenario = values[position("--scenario")]
        .take()
        .ok_or_else(|| missing("--scenario"))?;
    let Some(&(name, own)) = SCENARIOS
        .iter()
        .find(|(name, _)| Some(*name) == scenario.to_str())
    else {
        return Err(usage(format!(
            "scénario inconnu : {}",
            scenario.to_string_lossy()
        )));
    };
    // Après --engine, --driver et --scenario, seules restent les options de charge.
    for (flag, value) in names.iter().zip(&values) {
        if value.is_some() && !own.contains(flag) {
            return Err(usage(format!("{flag} hors du scénario {name}")));
        }
    }
    let mut take = |flag: &str| values[position(flag)].take();
    let mut required = |flag: &str| -> Result<u64, Failure> {
        number(flag, take(flag).ok_or_else(|| missing(flag))?)
    };
    let scenario = match name {
        "writes" => {
            let rows = required("--rows")?;
            let batch_size = required("--batch-size")?;
            let incomplete = values[position("--incomplete-batch")]
                .take()
                .map(|value| number("--incomplete-batch", value))
                .transpose()?;
            Scenario::Writes(Writes::records(
                Plan::new(rows, batch_size, incomplete).map_err(usage)?,
            ))
        }
        "growth" => {
            let rows = required("--rows")?;
            let batch_size = required("--batch-size")?;
            let size = required("--payload")?;
            let plan = Plan::new(rows, batch_size, None).map_err(usage)?;
            Scenario::Writes(Writes::growth(plan, size).map_err(usage)?)
        }
        "reads" => {
            let roots = required("--roots")?;
            let fanout = required("--fanout")?;
            let chunk = required("--chunk")?;
            let mode = match values[position("--mode")].take() {
                None => Mode::Stream,
                Some(value) => value
                    .to_str()
                    .and_then(Mode::parse)
                    .ok_or_else(|| usage(format!("mode inconnu : {}", value.to_string_lossy())))?,
            };
            Scenario::Reads(Shape::new(roots, fanout, chunk, mode).map_err(usage)?)
        }
        _ => {
            let [requests, concurrency, rate, keys, corpus] = WORKER_FLAGS;
            let (requests, concurrency, rate, keys, corpus) = (
                required(requests)?,
                required(concurrency)?,
                required(rate)?,
                required(keys)?,
                required(corpus)?,
            );
            let profile = if name == "worker" {
                Profile::Faults
            } else {
                Profile::SlowConsumer(Duration::from_micros(required("--consumer-delay-us")?))
            };
            Scenario::Worker(
                Worker::new(requests, concurrency, rate, keys, corpus, profile).map_err(usage)?,
            )
        }
    };
    Ok(Args {
        engine,
        driver,
        scenario,
        observe,
    })
}

/// Ligne de `--version` : version du paquet et profil du build, d'après les assertions de
/// debug. `run.py endurance` la lit et refuse de mesurer un build debug
/// (docs/reference-php-et-memoire.md § X1.4, point 1).
fn version() -> String {
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    format!("doctrust-load {} ({profile})", env!("CARGO_PKG_VERSION"))
}

/// `--version` n'est reconnu que seul : avec une charge, c'est un argument inconnu.
fn asks_version(args: &[OsString]) -> bool {
    matches!(args, [only] if only == "--version")
}

/// Observation demandée par `--observe` : un premier relevé doit réussir, sinon le
/// système n'est pas pris en charge (code 3, stdout vide).
fn observer(observe: bool) -> Result<Option<Observer>, Failure> {
    if !observe {
        return Ok(None);
    }
    memory::read().map_err(|reason| Failure::Environment(format!("{OBSERVE} : {reason}")))?;
    Ok(Some(Observer::start()))
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if asks_version(&args) {
        println!("{}", version());
        return;
    }
    let outcome = parse_args(args).and_then(|args| {
        let observer = observer(args.observe)?;
        let out = std::io::stdout().lock();
        let (engine, driver) = (args.engine, args.driver);
        match args.scenario {
            Scenario::Writes(writes) => harness::run(engine, driver, &writes, out, observer),
            Scenario::Reads(shape) => {
                harness::run(engine, driver, &reads::Reads(shape), out, observer)
            }
            Scenario::Worker(worker) => harness::run(engine, driver, &worker, out, observer),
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

    const WORKER: [&str; 14] = [
        "--engine",
        "sqlite",
        "--scenario",
        "worker",
        "--requests",
        "2000",
        "--concurrency",
        "4",
        "--rate",
        "500",
        "--keys",
        "64",
        "--corpus",
        "1000",
    ];

    #[test]
    fn only_a_lone_version_flag_asks_for_the_version() {
        let list = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(asks_version(&list(&["--version"])));
        assert!(!asks_version(&list(&[])));
        assert!(!asks_version(&list(&["--version", "--engine"])));
        assert!(!asks_version(&list(&["--engine", "sqlite", "--version"])));
        // Avec une charge, --version reste un argument inconnu de parse_args.
        assert!(matches!(
            args(&["--engine", "sqlite", "--version", "x"]),
            Err(Failure::Usage(reason)) if reason.starts_with("argument inconnu : --version")
        ));
    }

    #[test]
    fn observing_is_a_flag_without_value_given_once() {
        let observe = |list: &[&str]| args(list).map(|parsed| parsed.observe);
        assert_eq!(observe(&WORKER), Ok(false));
        let first: Vec<&str> = ["--observe"].iter().chain(&WORKER).copied().collect();
        assert_eq!(observe(&first), Ok(true));
        let mut middle = WORKER.to_vec();
        middle.insert(4, "--observe");
        assert_eq!(observe(&middle), Ok(true));
        let mut last = WORKER.to_vec();
        last.push("--observe");
        assert_eq!(observe(&last), Ok(true));
        last.push("--observe");
        assert!(matches!(
            observe(&last),
            Err(Failure::Usage(reason)) if reason.starts_with("--observe répété")
        ));
        // Sans valeur : ce qui le suit est lu comme le drapeau suivant.
        let mut valued = WORKER.to_vec();
        valued.extend(["--observe", "yes"]);
        assert!(matches!(
            observe(&valued),
            Err(Failure::Usage(reason)) if reason.starts_with("argument inconnu : yes")
        ));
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
                driver: Driver::Doctrust,
                scenario: Scenario::Writes(Writes::records(
                    Plan::new(20_000, 500, Some(3)).expect("plan")
                )),
                observe: false,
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
            Ok(Scenario::Writes(Writes::records(
                Plan::new(100_000, 500, None).expect("plan")
            )))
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
                driver: Driver::Doctrust,
                scenario: Scenario::Reads(Shape::new(1_000, 50, 250, Mode::Stream).expect("forme")),
                observe: false,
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
        assert_eq!(
            args(&WORKER).map(|parsed| parsed.scenario),
            Ok(Scenario::Worker(
                Worker::new(2_000, 4, 500, 64, 1_000, Profile::Faults).expect("worker")
            ))
        );
        let mut slow: Vec<&str> = WORKER.to_vec();
        slow[3] = "slow-consumer";
        slow.extend(["--consumer-delay-us", "250"]);
        assert_eq!(
            args(&slow).map(|parsed| parsed.scenario),
            Ok(Scenario::Worker(
                Worker::new(
                    2_000,
                    4,
                    500,
                    64,
                    1_000,
                    Profile::SlowConsumer(Duration::from_micros(250))
                )
                .expect("worker")
            ))
        );
        assert_eq!(
            args(&[
                "--engine",
                "sqlite",
                "--scenario",
                "growth",
                "--rows",
                "1000",
                "--batch-size",
                "100",
                "--payload",
                "4096",
            ])
            .map(|parsed| parsed.scenario),
            Ok(Scenario::Writes(
                Writes::growth(Plan::new(1_000, 100, None).expect("plan"), 4_096).expect("growth")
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
        let growth = [
            "--engine",
            "sqlite",
            "--scenario",
            "growth",
            "--rows",
            "10",
            "--batch-size",
            "5",
            "--payload",
            "64",
        ];
        let with = |base: &[&'static str], extra: &[&'static str]| -> Vec<&'static str> {
            base.iter().chain(extra.iter()).copied().collect()
        };
        let mut slow = with(&WORKER, &["--consumer-delay-us", "10"]);
        slow[3] = "slow-consumer";
        let replaced = |base: &[&'static str], flag: &str, value: &'static str| {
            let mut list = base.to_vec();
            let at = list.iter().position(|item| *item == flag).expect("drapeau");
            list[at + 1] = value;
            list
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
            with(&full, &["--payload", "64"]),
            with(&full, &["--requests", "10"]),
            reads[..8].to_vec(),
            with(&reads, &["--rows", "10"]),
            with(&reads, &["--batch-size", "5"]),
            with(&reads, &["--incomplete-batch", "0"]),
            with(&reads, &["--mode", "memory"]),
            with(&reads, &["--mode", "stream", "--mode", "buffered"]),
            with(&reads, &["--keys", "4"]),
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
            WORKER[..12].to_vec(),
            with(&WORKER, &["--consumer-delay-us", "10"]),
            with(&WORKER, &["--rows", "10"]),
            replaced(&WORKER, "--concurrency", "5"),
            replaced(&WORKER, "--concurrency", "0"),
            replaced(&WORKER, "--rate", "0"),
            replaced(&WORKER, "--keys", "1"),
            replaced(&WORKER, "--corpus", "63"),
            replaced(&WORKER, "--requests", "0"),
            slow[..14].to_vec(),
            replaced(&slow, "--consumer-delay-us", "0"),
            with(&slow, &["--payload", "1"]),
            growth[..8].to_vec(),
            with(&growth, &["--incomplete-batch", "0"]),
            with(&growth, &["--keys", "2"]),
            replaced(&growth, "--payload", "0"),
            replaced(&growth, "--payload", "1048577"),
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

    #[test]
    fn the_driver_is_doctrust_unless_the_witness_is_asked() {
        let driver = |extra: &[&str]| {
            let mut list = WORKER.to_vec();
            list.extend_from_slice(extra);
            args(&list).map(|parsed| parsed.driver)
        };
        assert_eq!(driver(&[]), Ok(Driver::Doctrust));
        assert_eq!(driver(&["--driver", "doctrust"]), Ok(Driver::Doctrust));
        assert_eq!(driver(&["--driver", "sqlx"]), Ok(Driver::Sqlx));
        for extra in [
            &["--driver", "pdo"][..],
            &["--driver"],
            &["--driver", "sqlx", "--driver", "sqlx"],
        ] {
            assert!(matches!(driver(extra), Err(Failure::Usage(_))), "{extra:?}");
        }
    }

    #[test]
    fn an_option_of_another_scenario_is_named_in_the_refusal() {
        let refusal = args(&[
            "--engine",
            "sqlite",
            "--scenario",
            "worker",
            "--payload",
            "8",
        ])
        .expect_err("option de growth");
        assert!(
            refusal
                .to_string()
                .starts_with("--payload hors du scénario worker"),
            "{refusal}"
        );
    }
}
