# Doctrust

Projet Rust expérimental qui prend Doctrine ORM et DBAL comme références. Les sources PHP sont dans le dossier voisin `../doctrine-php`. `sources.json` indique les dépôts, versions et commits qui servent de point de départ. Chaque source PHP est un dépôt Git distinct avec son propre historique et sa licence.

## Carte d’identité

`IdentityMap<K, V>` conserve l’instance associée à une clé pendant une session de persistance. Une seconde insertion pour la même clé renvoie la valeur rejetée. `clear()` libère les valeurs détenues par la carte et son allocation interne. Le type et les champs qui composent la clé sont définis par l’appelant.

```rust
use doctrine_rust::IdentityMap;

let mut users = IdentityMap::new();
users.insert(42, String::from("Alice")).unwrap();
assert_eq!(users.get(&42).map(String::as_str), Some("Alice"));
users.clear();
assert!(users.is_empty());
```

Exécuter les tests avec `cargo test --locked`. Ils vérifient la conservation de l’instance après un doublon et la libération d’une valeur dont la carte détient la dernière référence forte. Le projet est actuellement une bibliothèque Rust centrée sur cette carte d’identité.

## Base de comparaison

L’ORM PHP fournit les contrats de mapping, d’hydratation et de persistance. DBAL fournit les contrats de paramètres SQL, de résultats, de dialectes et de transactions. On peut comparer les futurs composants Rust aux comportements des deux dépôts PHP en réutilisant leurs cas de test. Pour la mémoire, distinguer la libération des objets détenus par le moteur de la mémoire résidente mesurée sur un traitement complet.


## Plan d’ingénierie Doctrust

Le plan détaillé et ses documents sont intégrés dans `docs/` :

- `docs/README.md` : index et repères pour ce checkout WSL.
- `docs/plan.md` : plan maître et séquencement des étapes.
- `docs/compatibilite-php.md`, `docs/moteur-rust.md` : portage, façades et moteur.
- `docs/reference-php-et-memoire.md`, `docs/livraison-et-exploitation.md` : mesures, clients et distribution.
- `docs/taches.json` : index des tâches et dépendances.
- `Doctrust-plan.zip` : archive autonome des documents.
- `AGENTS.md` : guide de reprise des agents.

Dans cet environnement, le checkout local est `/home/ludo/docker/doctrine-rust` et `origin` pointe sur `git@github.com:LudovicPrelot/doctrust.git`. Le chemin relatif `../doctrine-php` de `sources.json` pointe toujours vers les sources Doctrine voisines.
