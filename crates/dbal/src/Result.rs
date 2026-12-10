//! Miroir de `src/Result.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `pending` dans `contracts/compat/php/file-map.json` : `fetchNumeric`,
//! `fetchAllNumeric` et `free` gardent les noms Doctrine ; les autres méthodes restent
//! à porter. Aucune parité n'est revendiquée.
//!
//! Flux de résultat (docs/moteur-rust.md § R2.2) :
//! - le consommateur déclenche chaque lecture par `fetchNumeric().await` ; la file
//!   intermédiaire de l'adaptateur est bornée (`buffer_capacity`) ;
//! - un flux peut produire des lignes puis échouer ; l'erreur est terminale : le
//!   résultat ne produit plus rien ensuite ;
//! - la lecture complète `fetchAllNumeric` exige une borne fixée par l'appelant et ne
//!   livre ses lignes qu'une fois le flux terminé avec succès. Au-delà de la borne, elle
//!   échoue sans lire davantage et abandonne le flux ;
//! - le résultat emprunte la connexion jusqu'à sa libération (`free` ou destruction) ;
//!   un résultat libéré avant sa fin laisse la session à remettre en état.

use crate::error::{DbError, DbErrorKind, Operation};
use crate::row::Row;
use crate::Driver::Result::Result as DriverResult;

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Result.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Résultat Doctrine sur le flux d'un pilote.
#[derive(Debug)]
pub struct Result<R: DriverResult> {
    inner: R,
    failed: bool,
}

impl<R: DriverResult> Result<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            failed: false,
        }
    }

    /// Ligne suivante, `None` à la fin ou après une erreur.
    pub async fn fetchNumeric(&mut self) -> std::result::Result<Option<Row>, DbError> {
        if self.failed {
            return Ok(None);
        }
        match self.inner.fetchNumeric().await {
            None => Ok(None),
            Some(Ok(row)) => Ok(Some(row)),
            Some(Err(error)) => {
                self.failed = true;
                Err(error)
            }
        }
    }

    /// Toutes les lignes, au plus `bound` ; livrées seulement si le flux se termine
    /// avec succès.
    pub async fn fetchAllNumeric(mut self, bound: usize) -> std::result::Result<Vec<Row>, DbError> {
        let mut rows = Vec::new();
        while let Some(row) = self.fetchNumeric().await? {
            if rows.len() == bound {
                return Err(DbError::new(Operation::Fetch, DbErrorKind::BoundExceeded));
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// Libère le résultat et rend la connexion.
    pub fn free(self) {}

    /// Vrai une fois qu'une erreur a terminé le flux.
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// Nombre de lignes que la file intermédiaire de l'adaptateur peut retenir.
    pub fn buffer_capacity(&self) -> usize {
        self.inner.buffer_capacity()
    }
}
