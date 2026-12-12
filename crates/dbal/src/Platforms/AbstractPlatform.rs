//! Miroir de `src/Platforms/AbstractPlatform.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour la frontière du
//! dialecte seulement (docs/moteur-rust.md § R3.2) : `quoteIdentifier`,
//! `quoteSingleIdentifier`, `modifyLimitQuery`, `doModifyLimitQuery` et les capacités
//! `supports*` effectivement testées gardent les noms et les rendus Doctrine. Le reste
//! de la plateforme (DDL, types, schéma) n'est pas porté.
//!
//! Écarts assumés :
//! - `modifyLimitQuery` prend des entiers non signés : l'offset négatif que Doctrine
//!   refuse par `InvalidArgumentException` n'est pas représentable.
//! - `quoteIdentifier` est déprécié en amont (doctrine/dbal#6590) ; il reste ici pour
//!   la parité de nom, la génération propre passant par `Identifier`.
//!
//! Ajouts propres au projet, en snake_case : `placeholder` (Doctrine n'émet que `?` et
//! laisse le pilote PDO convertir), `supports_returning` et `returning_clause`
//! (Doctrine lit les clés générées par `lastInsertId` uniquement).

use crate::identifier::Identifier;

/// Dialecte SQL d'un moteur : rendu des fragments que le DBAL génère.
pub trait AbstractPlatform: Send + Sync {
    /// Marqueur du paramètre positionnel `n` (à partir de 1). Propre au projet.
    fn placeholder(&self, n: usize) -> String;

    /// Échappe un identifiant éventuellement qualifié (`schéma.table`) partie par partie.
    fn quoteIdentifier(&self, identifier: &str) -> String {
        identifier
            .split('.')
            .map(|part| self.quoteSingleIdentifier(part))
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Échappe un identifiant unique : guillemets doubles, guillemet interne doublé.
    fn quoteSingleIdentifier(&self, str: &str) -> String {
        format!("\"{}\"", str.replace('"', "\"\""))
    }

    /// Ajoute la pagination à une requête.
    fn modifyLimitQuery(&self, query: &str, limit: Option<u64>, offset: u64) -> String {
        self.doModifyLimitQuery(query, limit, offset)
    }

    /// Rendu par défaut de Doctrine : ` LIMIT n` puis ` OFFSET n` si non nul.
    fn doModifyLimitQuery(&self, query: &str, limit: Option<u64>, offset: u64) -> String {
        let mut sql = query.to_owned();
        if let Some(limit) = limit {
            sql.push_str(&format!(" LIMIT {limit}"));
        }
        if offset > 0 {
            sql.push_str(&format!(" OFFSET {offset}"));
        }
        sql
    }

    /// `INSERT|UPDATE|DELETE … RETURNING` rendu par le moteur. Propre au projet.
    fn supports_returning(&self) -> bool;

    /// Clause ` RETURNING "a", "b"` sur des identifiants validés ; `None` sans colonne, une
    /// clause vide n'étant pas du SQL valide. Propre au projet.
    fn returning_clause(&self, columns: &[Identifier]) -> Option<String> {
        if columns.is_empty() {
            return None;
        }
        let columns: Vec<String> = columns
            .iter()
            .map(|c| self.quoteSingleIdentifier(c.as_str()))
            .collect();
        Some(format!(" RETURNING {}", columns.join(", ")))
    }

    fn supportsSequences(&self) -> bool {
        false
    }

    fn supportsIdentityColumns(&self) -> bool {
        false
    }

    fn supportsSavepoints(&self) -> bool {
        true
    }

    fn supportsReleaseSavepoints(&self) -> bool {
        self.supportsSavepoints()
    }

    fn supportsSchemas(&self) -> bool {
        false
    }
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Platforms/AbstractPlatform.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
