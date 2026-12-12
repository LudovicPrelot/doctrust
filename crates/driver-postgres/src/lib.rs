//! Adaptateur PostgreSQL du DBAL Doctrust (docs/moteur-rust.md § R3.1).
//!
//! Les fichiers calqués gardent le chemin des pilotes Doctrine (`src/Driver/PgSQL/…`)
//! et sont déclarés par `#[path]` ; leur crate est fixée par `driver_crates` dans
//! `contracts/compat/php/file-map.json`. Les auxiliaires de liaison, de lecture,
//! d'erreur et de minuteur sont propres au projet. Les types de SQLx ne sortent pas de
//! cette crate : elle concrétise les traits de `doctrust-dbal` (`Driver::Connection`,
//! `Driver::Result`, `pool::{Connector, Recover, Timer}`).
//!
//! Ce `lib.rs` est de l'infrastructure de build.

#[allow(non_snake_case)]
pub mod Driver {
    pub mod PgSQL {
        #[path = "Connection.rs"]
        pub mod Connection;
        #[path = "Driver.rs"]
        pub mod Driver;
        #[path = "Result.rs"]
        pub mod Result;
    }
}

mod bind;
mod decode;
pub mod error;
mod numeric;
pub mod timer;

pub use timer::TokioTimer;
