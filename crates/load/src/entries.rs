//! Entrées déterministes de la charge d'écriture, découpage en paquets et état final
//! attendu.
//!
//! L'entrée `id`, de 1 à N, porte le libellé `record-<id>`. Les entrées sont produites
//! en flux, paquet par paquet : aucune liste de N entrées n'est construite. Contrat de
//! commit : une transaction par paquet ; le paquet incomplet est annulé en entier et la
//! charge continue. L'état final attendu ne contient donc que les paquets validés.
//!
//! L'état se résume par le nombre de lignes, les identifiants extrêmes et une empreinte
//! FNV-1a 64 bits des lignes `"<id>\t<libellé>\n"` lues dans l'ordre des identifiants.
//! `tools/bench/run.py load` la recalcule de son côté.

use serde_json::{json, Value as Json};
use std::ops::RangeInclusive;

/// Base et multiplicateur de FNV-1a 64 bits.
pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Libellé de l'entrée `id`.
pub fn label(id: u64) -> String {
    format!("record-{id}")
}

/// Charge utile de l'entrée `id` du scénario `growth` : `record-<id>;` répété jusqu'à
/// `size` octets ASCII, le dernier motif tronqué.
pub fn payload(id: u64, size: usize) -> String {
    let unit = format!("record-{id};");
    unit.repeat(size.div_ceil(unit.len()))[..size].to_owned()
}

/// Ajoute `bytes` à l'empreinte FNV-1a 64 bits `hash`.
pub fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Charge d'écriture : `rows` entrées par paquets de `batch_size`, et l'indice du
/// paquet rendu incomplet par une faute injectée, s'il y en a un.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    rows: u64,
    batch_size: u64,
    incomplete: Option<u64>,
}

impl Plan {
    /// Refuse une charge vide, un identifiant hors des entiers signés de 64 bits, un
    /// paquet vide et un paquet incomplet hors de la charge.
    pub fn new(rows: u64, batch_size: u64, incomplete: Option<u64>) -> Result<Self, String> {
        let max = i64::MAX.unsigned_abs();
        if rows == 0 || rows > max {
            return Err(format!("--rows : entre 1 et {max}, lu {rows}"));
        }
        if batch_size == 0 {
            return Err("--batch-size : au moins 1".to_owned());
        }
        let plan = Self {
            rows,
            batch_size,
            incomplete,
        };
        if let Some(index) = incomplete {
            if index >= plan.batches() {
                return Err(format!(
                    "--incomplete-batch : indice de paquet de 0 à {}, lu {index}",
                    plan.batches() - 1
                ));
            }
        }
        Ok(plan)
    }

    pub fn incomplete(&self) -> Option<u64> {
        self.incomplete
    }

    /// Nombre de paquets ; le dernier peut être plus court.
    pub fn batches(&self) -> u64 {
        self.rows.div_ceil(self.batch_size)
    }

    /// Identifiants du paquet `index`.
    pub fn batch(&self, index: u64) -> RangeInclusive<u64> {
        let first = index * self.batch_size + 1;
        first..=first.saturating_add(self.batch_size - 1).min(self.rows)
    }

    /// Identifiants attendus après la charge, dans l'ordre : tous, sauf ceux du paquet
    /// incomplet.
    pub fn kept(&self) -> impl Iterator<Item = u64> + '_ {
        let skipped = self.incomplete.map(|index| self.batch(index));
        (1..=self.rows).filter(move |id| !skipped.as_ref().is_some_and(|ids| ids.contains(id)))
    }

    /// État final attendu, libellés `record-<id>`.
    #[cfg(test)]
    pub fn expected(&self) -> State {
        self.expected_by(label)
    }

    /// État final attendu, chaque entrée portant le libellé `label(id)`.
    pub fn expected_by(&self, label: impl Fn(u64) -> String) -> State {
        let mut state = State::default();
        for id in self.kept() {
            state.push(id, &label(id));
        }
        state
    }
}

/// Résumé d'un état de la table : lignes, identifiants extrêmes, empreinte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    rows: u64,
    min_id: Option<u64>,
    max_id: Option<u64>,
    digest: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            rows: 0,
            min_id: None,
            max_id: None,
            digest: FNV_OFFSET,
        }
    }
}

impl State {
    /// Ajoute la ligne suivante, lue dans l'ordre des identifiants.
    pub fn push(&mut self, id: u64, label: &str) {
        self.rows += 1;
        self.min_id = Some(self.min_id.map_or(id, |min| min.min(id)));
        self.max_id = Some(self.max_id.map_or(id, |max| max.max(id)));
        self.digest = fnv1a(self.digest, format!("{id}\t{label}\n").as_bytes());
    }

    pub fn to_json(&self) -> Json {
        json!({
            "rows": self.rows,
            "min_id": self.min_id,
            "max_id": self.max_id,
            "digest": format!("fnv1a64:{:016x}", self.digest),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digest_is_fnv1a_64() {
        // Vecteurs de référence de FNV-1a 64 bits.
        assert_eq!(fnv1a(FNV_OFFSET, b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(FNV_OFFSET, b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(FNV_OFFSET, b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn the_state_summarises_the_rows_in_order() {
        let mut state = State::default();
        assert_eq!(
            state.to_json(),
            json!({"rows": 0, "min_id": null, "max_id": null, "digest": "fnv1a64:cbf29ce484222325"})
        );
        state.push(1, "record-1");
        state.push(2, "record-2");
        let digest = fnv1a(FNV_OFFSET, b"1\trecord-1\n2\trecord-2\n");
        assert_eq!(
            state.to_json(),
            json!({"rows": 2, "min_id": 1, "max_id": 2, "digest": format!("fnv1a64:{digest:016x}")})
        );
        let mut swapped = State::default();
        swapped.push(2, "record-2");
        swapped.push(1, "record-1");
        assert_ne!(swapped, state, "l'ordre compte");
        let mut relabelled = State::default();
        relabelled.push(1, "record-1");
        relabelled.push(2, "record-3");
        assert_ne!(relabelled, state, "le libellé compte");
    }

    #[test]
    fn batches_split_the_entries_and_the_last_one_may_be_short() {
        let plan = Plan::new(1_203, 500, None).expect("plan");
        assert_eq!(plan.batches(), 3);
        assert_eq!(plan.batch(0), 1..=500);
        assert_eq!(plan.batch(1), 501..=1_000);
        assert_eq!(plan.batch(2), 1_001..=1_203);
        let plan = Plan::new(3, 1, None).expect("plan");
        assert_eq!(plan.batches(), 3);
        assert_eq!(plan.batch(2), 3..=3);
        let plan = Plan::new(10, u64::MAX, Some(0)).expect("plan");
        assert_eq!(plan.batches(), 1);
        assert_eq!(plan.batch(0), 1..=10);
    }

    #[test]
    fn the_incomplete_batch_is_absent_from_the_expected_state() {
        let plan = Plan::new(2_000, 500, Some(2)).expect("plan");
        let kept: Vec<u64> = plan.kept().collect();
        assert_eq!(kept.len(), 1_500);
        assert_eq!(kept[999], 1_000);
        assert_eq!(kept[1_000], 1_501);
        let mut state = State::default();
        for id in (1..=1_000).chain(1_501..=2_000) {
            state.push(id, &format!("record-{id}"));
        }
        assert_eq!(plan.expected(), state);
        assert_eq!(
            Plan::new(2_000, 500, None).expect("plan").kept().count(),
            2_000
        );
    }

    #[test]
    fn a_payload_repeats_its_label_to_its_size() {
        assert_eq!(payload(7, 1), "r");
        assert_eq!(payload(7, 9), "record-7;");
        assert_eq!(payload(7, 20), "record-7;record-7;re");
        assert_eq!(payload(12, 1_024).len(), 1_024);
        let plan = Plan::new(3, 2, None).expect("plan");
        let mut state = State::default();
        for id in 1..=3 {
            state.push(id, &payload(id, 5));
        }
        assert_eq!(plan.expected_by(|id| payload(id, 5)), state);
        assert_ne!(plan.expected(), state);
    }

    #[test]
    fn a_plan_out_of_bounds_is_refused() {
        assert!(Plan::new(0, 1, None).is_err());
        assert!(Plan::new(1, 0, None).is_err());
        assert!(Plan::new(i64::MAX.unsigned_abs() + 1, 1, None).is_err());
        assert!(Plan::new(i64::MAX.unsigned_abs(), 1, None).is_ok());
        assert!(Plan::new(1_000, 500, Some(2)).is_err());
        assert!(Plan::new(1_001, 500, Some(2)).is_ok());
    }
}
