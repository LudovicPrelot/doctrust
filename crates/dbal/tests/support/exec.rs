//! Exécuteur minimal des tests du contrat DBAL : sans dépendance ni minuteur, il
//! sonde le futur jusqu'à son achèvement. Un futur `Pending` est sondé à nouveau
//! (le faux pilote simule ainsi une lecture lente).

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// Sonde le futur jusqu'à `Ready` ; échoue au-delà de `MAX_POLLS` sondages.
pub fn block_on<F: Future>(future: F) -> F::Output {
    const MAX_POLLS: usize = 10_000;
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..MAX_POLLS {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
    panic!("futur toujours en attente après {MAX_POLLS} sondages");
}
