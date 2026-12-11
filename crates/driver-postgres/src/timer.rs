//! Minuteur Tokio des délais du pool (docs/moteur-rust.md § R2.2 et R3.1). Fichier
//! propre au projet, sans source Doctrine.

use doctrust_dbal::pool::Timer;
use std::future::Future;
use std::time::Duration;

/// Minuteur qui s'appuie sur l'horloge de l'environnement Tokio courant.
#[derive(Debug, Default, Clone, Copy)]
pub struct TokioTimer;

impl Timer for TokioTimer {
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(duration)
    }
}
