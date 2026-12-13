//! Allocateur de comptage des mesures de flux (docs/moteur-rust.md § R3.3, DOCT-108).
//! Fichier de test propre au projet, inclus par `#[path]` dans les binaires
//! `tests/stream_memory.rs` des pilotes : il y installe le `#[global_allocator]`, unique
//! par binaire.
//!
//! Le compteur voit tout le tas Rust du processus, fils de SQLx compris, mais pas ce
//! qu'une bibliothèque C alloue par son propre `malloc` (SQLite). Il est global : chaque
//! test d'un binaire qui l'inclut prend [`exclusive`] avant de mesurer, pour qu'aucun
//! test parallèle ne fausse le pic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Allocateur du système, avec les octets alloués en cours et leur pic.
pub struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static EXCLUSIVE: Mutex<()> = Mutex::new(());

fn grow(size: usize) {
    let now = CURRENT.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

fn shrink(size: usize) {
    CURRENT.fetch_sub(size, Ordering::Relaxed);
}

// SAFETY : chaque méthode relaie ses arguments tels quels à `System`, qui respecte le
// contrat de `GlobalAlloc` ; les compteurs ne lisent ni n'écrivent la mémoire allouée.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY : contrat de `GlobalAlloc::alloc` relayé tel quel.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY : contrat de `GlobalAlloc::alloc_zeroed` relayé tel quel.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY : `ptr` vient de cet allocateur, donc de `System`, avec `layout`.
        unsafe { System.dealloc(ptr, layout) };
        shrink(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY : contrat de `GlobalAlloc::realloc` relayé tel quel.
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            // L'ancien et le nouveau bloc peuvent coexister pendant la copie : le pic
            // compte les deux, par prudence.
            grow(new_size);
            shrink(layout.size());
        }
        new
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Verrou des mesures : un seul test mesure à la fois dans le binaire.
pub fn exclusive() -> MutexGuard<'static, ()> {
    EXCLUSIVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Ramène le pic au niveau courant et rend ce niveau.
pub fn reset_peak() -> usize {
    let now = CURRENT.load(Ordering::Relaxed);
    PEAK.store(now, Ordering::Relaxed);
    // Une allocation d'un autre fil entre la lecture et l'écriture reste comptée.
    PEAK.fetch_max(CURRENT.load(Ordering::Relaxed), Ordering::Relaxed);
    now
}

/// Pic atteint depuis `base`, en octets.
pub fn peak_since(base: usize) -> usize {
    PEAK.load(Ordering::Relaxed).saturating_sub(base)
}

/// `VmRSS` (courant) et `VmHWM` (maximum du processus depuis son démarrage) en Kio,
/// sous Linux, à titre informatif.
pub fn rss_kib() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))?
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()
    };
    Some((field("VmRSS:")?, field("VmHWM:")?))
}
