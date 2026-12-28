//! Relevé mémoire du processus courant, sous `--observe` (docs/reference-php-et-memoire.md
//! § X1.4, point 2) : RSS et pic RSS, en octets, de `doctrust-load` lui-même, qui contient
//! le client, `doctrust-dbal`, le pilote et SQLite embarqué.
//!
//! - Linux : `VmRSS` et `VmHWM` de `/proc/self/status`.
//! - Windows : `WorkingSetSize` et `PeakWorkingSetSize` de `K32GetProcessMemoryInfo`, par
//!   FFI sur `kernel32`, sans dépendance. Ce sont les `WorkingSet64` et `PeakWorkingSet64`
//!   de .NET.
//! - Ailleurs, macOS compris : non pris en charge, erreur d'environnement.

/// Mémoire du processus, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    /// Mémoire résidente.
    pub rss: u64,
    /// Pic de la mémoire résidente depuis le démarrage du processus.
    pub peak: u64,
}

/// Source du relevé, nommée dans l'événement `engine`.
#[cfg(target_os = "linux")]
pub const SOURCE: &str = "/proc/self/status";
#[cfg(windows)]
pub const SOURCE: &str = "K32GetProcessMemoryInfo";
#[cfg(not(any(target_os = "linux", windows)))]
pub const SOURCE: &str = "aucune";

/// Relève la mémoire du processus courant.
#[cfg(target_os = "linux")]
pub fn read() -> Result<Memory, String> {
    let status = std::fs::read_to_string(SOURCE).map_err(|e| format!("{SOURCE} : {e}"))?;
    parse_status(&status)
}

/// Relève la mémoire du processus courant.
#[cfg(windows)]
pub fn read() -> Result<Memory, String> {
    use kernel32::{GetCurrentProcess, K32GetProcessMemoryInfo, ProcessMemoryCounters};
    let cb = u32::try_from(std::mem::size_of::<ProcessMemoryCounters>())
        .expect("structure de quelques dizaines d'octets");
    let mut counters = ProcessMemoryCounters {
        cb,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    // SAFETY: lecture seule des compteurs du processus courant. `GetCurrentProcess` rend un
    // pseudo-handle toujours valide, qui ne se ferme pas. `counters` est une structure
    // `#[repr(C)]` conforme à `PROCESS_MEMORY_COUNTERS`, possédée ici et vivante pendant
    // l'appel, dont `cb` donne la taille exacte.
    let done = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, cb) };
    if done == 0 {
        return Err(format!("{SOURCE} : {}", std::io::Error::last_os_error()));
    }
    let bytes = |size: usize| u64::try_from(size).unwrap_or(u64::MAX);
    Ok(Memory {
        rss: bytes(counters.working_set_size),
        peak: bytes(counters.peak_working_set_size),
    })
}

/// Relève la mémoire du processus courant : système non pris en charge.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn read() -> Result<Memory, String> {
    Err(format!(
        "relevé mémoire non pris en charge sur {}",
        std::env::consts::OS
    ))
}

/// `VmRSS` et `VmHWM` d'un `/proc/<pid>/status`, en kB (Kio), convertis en octets.
#[cfg(any(target_os = "linux", test))]
fn parse_status(status: &str) -> Result<Memory, String> {
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|value| value.trim().strip_suffix("kB"))
            .and_then(|value| value.trim().parse::<u64>().ok())
            .and_then(|kib| kib.checked_mul(1_024))
            .ok_or_else(|| format!("{name} absent ou illisible"))
    };
    Ok(Memory {
        rss: field("VmRSS")?,
        peak: field("VmHWM")?,
    })
}

/// Les deux fonctions de `kernel32` qu'il faut, et rien d'autre (DOCT-130, SDD).
#[cfg(windows)]
mod kernel32 {
    use std::ffi::c_void;

    /// `PROCESS_MEMORY_COUNTERS` de `psapi.h`, remplie par Windows : seuls deux champs en
    /// sont lus.
    #[repr(C)]
    #[allow(dead_code)]
    pub struct ProcessMemoryCounters {
        pub cb: u32,
        pub page_fault_count: u32,
        pub peak_working_set_size: usize,
        pub working_set_size: usize,
        pub quota_peak_paged_pool_usage: usize,
        pub quota_paged_pool_usage: usize,
        pub quota_peak_non_paged_pool_usage: usize,
        pub quota_non_paged_pool_usage: usize,
        pub pagefile_usage: usize,
        pub peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        /// Pseudo-handle du processus courant.
        pub fn GetCurrentProcess() -> *mut c_void;
        /// Compteurs mémoire du processus ; 0 en échec.
        pub fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_gives_the_resident_set_and_its_peak_in_bytes() {
        let status = "Name:\tdoctrust-load\nVmPeak:\t   20480 kB\nVmHWM:\t    9000 kB\n\
                      VmRSS:\t    8192 kB\nThreads:\t1\n";
        assert_eq!(
            parse_status(status),
            Ok(Memory {
                rss: 8_192 * 1_024,
                peak: 9_000 * 1_024
            })
        );
    }

    #[test]
    fn a_status_without_its_counters_is_refused() {
        for status in [
            "VmRSS:\t8192 kB\n",
            "VmHWM:\t9000 kB\n",
            "VmRSS:\t8192 kB\nVmHWM:\tbeaucoup kB\n",
            "VmRSS:\t8192\nVmHWM:\t9000 kB\n",
            "VmRSSx:\t8192 kB\nVmHWM:\t9000 kB\n",
            "",
        ] {
            assert!(parse_status(status).is_err(), "{status:?}");
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn the_current_process_is_read() {
        let Memory { rss, peak } = read().expect("relevé");
        assert!(rss > 0 && peak >= rss, "rss {rss}, pic {peak}");
        assert!(!SOURCE.is_empty());
    }
}
