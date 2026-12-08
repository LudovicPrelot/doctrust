//! Façade Doctrust : réexporte les miroirs `orm` et `dbal` (docs/compatibilite-php.md § K1.2).

pub use doctrust_dbal as dbal;
pub use doctrust_orm as orm;

use std::collections::{hash_map::Entry, HashMap};
use std::hash::Hash;

/// Keeps one entity per key for the lifetime of a persistence session.
/// A session with multiple entity types can include the type in its key.
#[derive(Debug)]
pub struct IdentityMap<K, V> {
    entities: HashMap<K, V>,
}

impl<K, V> Default for IdentityMap<K, V> {
    fn default() -> Self {
        Self {
            entities: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash, V> IdentityMap<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an entity or returns the supplied entity if its key already exists.
    pub fn insert(&mut self, key: K, entity: V) -> Result<(), V> {
        match self.entities.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(entity);
                Ok(())
            }
            Entry::Occupied(_) => Err(entity),
        }
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.entities.get(key)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Drops the entries and releases the map's backing allocation.
    pub fn clear(&mut self) {
        self.entities = HashMap::new();
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::IdentityMap;

    #[test]
    fn duplicate_key_preserves_the_registered_instance() {
        let mut map = IdentityMap::new();
        let original = Rc::new(String::from("original"));
        let duplicate = Rc::new(String::from("duplicate"));

        map.insert(7, Rc::clone(&original)).unwrap();
        let rejected = map.insert(7, Rc::clone(&duplicate)).unwrap_err();

        assert!(Rc::ptr_eq(&rejected, &duplicate));
        assert!(Rc::ptr_eq(map.get(&7).unwrap(), &original));
        assert_eq!(map.len(), 1);
    }

    #[test]
    fn clear_releases_the_entities_owned_by_the_map() {
        let mut map = IdentityMap::new();
        let entity = Rc::new(String::from("entity"));
        let weak = Rc::downgrade(&entity);

        map.insert(7, entity).unwrap();
        assert!(weak.upgrade().is_some());

        map.clear();

        assert!(map.is_empty());
        assert!(map.get(&7).is_none());
        assert!(weak.upgrade().is_none());
        assert_eq!(map.entities.capacity(), 0);
    }

    #[test]
    fn clear_keeps_alive_an_entity_still_held_by_the_caller() {
        let mut map = IdentityMap::new();
        let entity = Rc::new(String::from("entity"));
        let weak = Rc::downgrade(&entity);

        map.insert(7, Rc::clone(&entity)).unwrap();
        assert_eq!(Rc::strong_count(&entity), 2);

        map.clear();

        assert!(map.get(&7).is_none());
        assert_eq!(Rc::strong_count(&entity), 1);
        assert!(Rc::ptr_eq(&weak.upgrade().unwrap(), &entity));
    }

    #[test]
    fn repeated_clear_on_an_empty_map_leaves_it_empty_and_reusable() {
        let mut map: IdentityMap<u32, Rc<String>> = IdentityMap::new();

        map.clear();
        map.clear();
        assert!(map.is_empty());
        assert_eq!(map.entities.capacity(), 0);

        map.insert(7, Rc::new(String::from("entity"))).unwrap();
        map.clear();
        map.clear();
        assert!(map.is_empty());
        assert_eq!(map.entities.capacity(), 0);

        map.insert(7, Rc::new(String::from("again"))).unwrap();
        assert_eq!(map.get(&7).map(|entity| entity.as_str()), Some("again"));
    }
}
