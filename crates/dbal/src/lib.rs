//! Miroir Rust de doctrine/dbal (docs/compatibilite-php.md § K1.2).
//!
//! Chaque module calqué garde le chemin relatif, la casse et le nom de base de sa
//! source PHP et il est déclaré par `#[path]`. `#[allow(non_snake_case)]` est posé sur
//! le module calqué et s’hérite de tout son contenu : quand de vrais symboles y
//! seront portés, il sera ramené à eux (§ K1.2 point 2). Ce `lib.rs` est de
//! l’infrastructure de build.

#[allow(non_snake_case)]
#[path = "Connection.rs"]
pub mod Connection;

#[allow(non_snake_case)]
#[path = "Query.rs"]
pub mod Query;

#[allow(non_snake_case)]
#[path = "Result.rs"]
pub mod Result;

#[allow(non_snake_case)]
pub mod Driver {
    // lib.rs est un fichier mod-rs : les chemins se résolvent dans src/Driver/.
    #[path = "Connection.rs"]
    pub mod Connection;
    #[path = "Result.rs"]
    pub mod Result;
}

#[allow(non_snake_case)]
pub mod Platforms {
    // lib.rs est un fichier mod-rs : les chemins se résolvent dans src/Platforms/.
    #[path = "AbstractPlatform.rs"]
    pub mod AbstractPlatform;
    #[path = "PostgreSQLPlatform.rs"]
    pub mod PostgreSQLPlatform;
    #[path = "SQLitePlatform.rs"]
    pub mod SQLitePlatform;
}

#[allow(non_snake_case)]
pub mod SQL {
    // lib.rs est un fichier mod-rs : les chemins se résolvent dans src/SQL/.
    #[path = "Parser.rs"]
    pub mod Parser;
}

#[allow(non_snake_case)]
#[path = "Statement.rs"]
pub mod Statement;

pub mod control;
pub mod conversion;
pub mod decimal;
pub mod error;
pub mod identifier;
pub mod message;
pub mod pool;
pub mod row;
pub mod transaction;
pub mod value;

pub use decimal::Decimal;
pub use error::{
    ColumnError, CommitOutcome, ConversionError, ConversionErrorKind, DbError, DbErrorKind,
    EngineFault, Operation, QueryError,
};
pub use identifier::Identifier;
pub use message::{Description, ErrorMessage, Param};
pub use row::{Column, Row};
pub use value::{Platform, Typed, Value, ValueType};
