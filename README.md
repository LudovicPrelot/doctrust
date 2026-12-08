# Doctrust

Projet Rust expérimental qui prend Doctrine ORM et DBAL comme références. Les sources PHP sont dans le dossier voisin `../doctrine-php`. `sources.json` indique les dépôts, versions et commits qui servent de point de départ. Chaque source PHP est un dépôt Git distinct avec son propre historique et sa licence.

## Carte d’identité

`IdentityMap<K, V>` conserve l’instance associée à une clé pendant une session de persistance. Une seconde insertion pour la même clé renvoie la valeur rejetée. `clear()` libère les valeurs détenues par la carte et son allocation interne. Le type et les champs qui composent la clé sont définis par l’appelant.

```rust
use doctrust::IdentityMap;

let mut users = IdentityMap::new();
users.insert(42, String::from("Alice")).unwrap();
assert_eq!(users.get(&42).map(String::as_str), Some("Alice"));
users.clear();
assert!(users.is_empty());
```

Exécuter les tests avec `cargo test --locked`. Ils vérifient la conservation de l’instance après un doublon et la libération d’une valeur dont la carte détient la dernière référence forte. Le projet est actuellement une bibliothèque Rust centrée sur cette carte d’identité.

## Chaîne Rust de référence

`rust-toolchain.toml` épingle rustc 1.99.1 avec `rustfmt` et `clippy` (docs/plan.md § E0.3). `rustup` l’applique au poste local, à la CI et aux preuves. L’image Docker correspondante est `rust:1.99.1-bookworm`. Elle ne contient pas les deux composants : chaque conteneur lancé avec `docker run --rm` les télécharge à nouveau par `rustup`, ce qui demande un accès réseau. Ses tests : `sh tools/ci/tests/toolchain_test.sh` (nécessite `docker`).

`tools/ci/check.sh` lance les contrôles de qualité minimale : `fmt` (`cargo fmt --all -- --check`), `clippy` (`cargo clippy --locked --workspace --all-targets -- -D warnings`) et `test` (`cargo test --locked --workspace`). Sans argument, il les lance tous ; on peut aussi en nommer un ou plusieurs. Il affiche `check <contrôle>: ok|ECHEC` pour chacun et passe au suivant même après un échec. Il rend 1 si au moins un contrôle échoue, 2 si un contrôle est inconnu, et dans ce cas rien n’est lancé. `clippy` et `test` ne réécrivent jamais `Cargo.lock` ; `fmt` ne le lit pas. Depuis l’hôte, avec la preuve :

```sh
tools/evidence/run.sh --task E0.3 --toolchain "rust:1.99.1-bookworm" -- \
  docker run --rm -e CARGO_TARGET_DIR=/tmp/target -v "$PWD:/w" -w /w rust:1.99.1-bookworm sh tools/ci/check.sh
```

Ses tests, sur des copies jetables du socle : `sh tools/ci/tests/check_test.sh`.

La CI GitHub (`.github/workflows/ci.yml`) tourne sur chaque push et chaque pull request. Elle exécute `sh tools/ci/check.sh <contrôle>` dans la même image `rust:1.99.1-bookworm`, avec un job et un statut par contrôle : `check (fmt)`, `check (clippy)` et `check (test)`. Elle ne demande aucun secret et n’a que le droit `contents: read`. Les actions sont épinglées par SHA. Un nouveau push annule le run en cours sur la même branche, sauf sur `main`, où chaque commit garde son statut. Comme en local, chaque job télécharge `rustfmt` et `clippy`. Si le canal de `rust-toolchain.toml` change, l’image du workflow doit suivre. `sh tools/ci/tests/workflow_test.sh` le vérifie en local et dans le job `fmt`. Chaque contrôle passe par `tools/evidence/run.sh --task ci`. Son dossier de preuves (`run.json`, sorties, `reprise.md` en cas d’échec) est publié comme artefact `preuves-<contrôle>`, même quand le contrôle échoue, et conservé 30 jours.

Ce qui est testé aujourd’hui : le formatage, le lint et les tests unitaires de la bibliothèque `doctrust` (carte d’identité). Il n’existe encore aucune suite d’intégration. Les tests SQLite et PostgreSQL arriveront avec le premier pilote (docs/plan.md § E0.3, points 2 et 3).

## Preuves d’exécution

`tools/evidence/run.sh` enregistre une commande et ses résultats dans `artifacts/<tâche>/<run-id>/`, hors Git (docs/plan.md § E0.2). Le `run-id` combine la date UTC et le commit abrégé ; un suffixe `-2`, `-3`… évite les collisions. Par défaut, la racine est `artifacts/` du checkout principal, même depuis un worktree, pour que les preuves survivent à sa suppression ; `DOCTRUST_ARTIFACTS` la remplace.

```sh
tools/evidence/run.sh --task E0.2 --toolchain "rust:1.99.1-bookworm" -- \
  docker run --rm -v "$PWD:/w" -w /w rust:1.99.1-bookworm cargo test --locked
```

Chaque run contient `commands.txt`, `stdout.log`, `stderr.log` et `run.json` : IDs, révision, état Git, hôte, toolchain, serveur et pilotes déclarés, commande, paramètres, graine, horaires UTC, code retour, compteurs `passed`/`failed`/`skipped` lus sur `cargo test`, cas ignorés avec leur motif et empreintes SHA-256 des fichiers. Un échec ajoute `reprise.md` : code, symptôme, scope (`--scope`), corrections essayées (`--tried`), prochaine action (`--next`) et commande de relance. Les mots de passe de DSN, jetons `Bearer`/`Basic`, affectations `*PASSWORD*=`/`*TOKEN*=`/`*SECRET*=` (ou `:`), options `--password` et valeurs des variables d’environnement de ce type sont masqués par `***`. L’enregistreur rend le code retour de la commande. Interrompu par HUP, INT ou TERM, il envoie TERM au processus lancé, finalise le run et rend 128 + signal. Il s’exécute sur l’hôte avec `sh`, `git`, `jq`, `perl` et `sha256sum`. Ses tests : `sh tools/evidence/tests/run_test.sh`.

## Base de comparaison

L’ORM PHP fournit les contrats de mapping, d’hydratation et de persistance. DBAL fournit les contrats de paramètres SQL, de résultats, de dialectes et de transactions. On peut comparer les futurs composants Rust aux comportements des deux dépôts PHP en réutilisant leurs cas de test. Pour la mémoire, distinguer la libération des objets détenus par le moteur de la mémoire résidente mesurée sur un traitement complet.

### Combinaison PHP de référence

La première combinaison (docs/compatibilite-php.md § K1.1 point 1, décidée le 2026-12-08) repose sur les tags publiés `doctrine/orm` 3.8.0 et `doctrine/dbal` 4.6.0, avec PHP 8.4, DoctrineBundle 3.4.2 et Symfony 8. Le premier profil d’application est Caracal. Ses contraintes actuelles (`doctrine/orm ^3.6.7`, `doctrine-bundle ^3.2.4`) admettent cette combinaison, mais sa contrainte Symfony `8.0.*` n’a plus de version installable sans avis de sécurité Packagist ; la combinaison retient donc Symfony 8.2.

`tools/compat/reference/composer.json` déclare la combinaison et `composer.lock` la verrouille. `sources.json` suit ce lock : chaque paquet `doctrine/*` du lock y figure avec sa version et sa révision, et `reference_combination.php` fixe la version mineure de PHP. `doctrine/migrations` et `doctrine/orm-plugin-second-level-cache`, hors lock, portent leur motif dans `outside_combination`. Les checkouts de `../doctrine-php` sont détachés sur ces tags. Le cas R2.3 de `docs/reference-php-et-memoire.md` reste cité avec ses commits de branche d’origine.

`tools/compat/reference.sh` valide d’abord que le lock est à jour de `composer.json`. Il l’installe ensuite dans un dossier jetable (image `composer:2.11.3`), puis lance `tools/compat/reference/probe.php` sans réseau dans `php:8.4-cli`. `ReflectionClass` y charge `Doctrine\ORM\EntityManager`, `Doctrine\DBAL\Connection` et `DoctrineBundle`. Le probe compare la version de PHP et chaque version et révision installées à `sources.json`. Le script écrit un rapport JSON avec les empreintes des images. Il rend 0 si tout concorde, 1 en cas d’écart (nommé sur stderr), 2 si le lock est périmé ou si l’installation échoue. Les images sont désignées par leur tag ; leur épinglage par empreinte relève de D6. Aucun PHP n’est requis sur l’hôte : `sh`, `git`, `jq` et `docker` suffisent. Avec la preuve :

```sh
tools/evidence/run.sh --task K1.1 --toolchain "php:8.4-cli" -- sh tools/compat/reference.sh
```

Ses tests : `sh tools/compat/tests/reference_test.sh`. Ils vérifient aussi que `../doctrine-php` est aux révisions de `sources.json` et ignorent ce cas, avec son motif, quand le dossier est absent. `DOCTRUST_COMPAT_STATIC=1` ne garde que les cas statiques.

`THIRD_PARTY_NOTICES.md` conserve, pour chaque dépôt de `sources.json`, son origine, sa version, son commit, sa licence SPDX et le texte de licence lu à ce commit. Il se régénère par `sh tools/compat/notices.sh > THIRD_PARTY_NOTICES.md.tmp && mv THIRD_PARTY_NOTICES.md.tmp THIRD_PARTY_NOTICES.md` (le script rend 1 et nomme le paquet si une révision, une licence ou sa déclaration manque), qui lit les blobs Git de `../doctrine-php` et non l’arbre de travail. `sh tools/compat/tests/notices_test.sh` vérifie que chaque entrée a sa notice et que le fichier est à jour.

`contracts/compat/php/file-map.json` inventorie chaque fichier PHP de `src/` d’ORM et de DBAL à la révision de la combinaison : paquet, commit, chemin, SHA-256, cible Rust miroir (`crates/<orm|dbal>/src/X.rs`, chemin, casse et nom de base conservés), façade PHP, symboles déclarés (classes, interfaces, traits, enums, fonctions), statut et tests. Les symboles sont relevés par `PhpToken`, sans charger aucune classe Doctrine. Un symbole déclaré dans les deux branches d’un `if` de compatibilité figure deux fois, comme dans la source (4 traits). Le statut vaut `pending` tant que rien n’est porté ; `ported` puis `parity` demandent une cible présente, puis des tests nommés. Régénération, sans écraser le contrat en cas d’échec : `sh tools/compat/signatures.sh files > file-map.tmp && mv file-map.tmp contracts/compat/php/file-map.json` (mêmes images et même isolation que `reference.sh`, fonctions communes dans `tools/compat/lib.sh`). `sh tools/compat/tests/file_map_test.sh` vérifie les champs, la règle de miroir, l’absence de collision de casse, l’invariant PSR-4 (un fichier, un symbole), l’extraction sur des fixtures de cas limites, la couverture exacte de `src/`, les empreintes des blobs Git et la régénération à l’identique.

`contracts/compat/php/surface.json` décrit l’API publique et protégée de chaque classe, interface, trait et enum de `file-map.json` : FQCN, nature, fichier, parent, interfaces, traits, `final`, `abstract`, `readonly`, constructeur (visibilité comprise, même privé), type d’enum et cas avec leur valeur, constantes, propriétés et méthodes. Pour chaque méthode, il donne la visibilité, `static`, `abstract`, `final`, le retour par référence et le type de retour, tentatif compris. Pour chaque paramètre : position, nom, type, caractère facultatif, défaut résolu écrit comme une expression PHP (et nom de la constante s’il en vient une), référence, variadique et promotion. Les membres hérités figurent chez leur classe déclarante. Chaque symbole est chargé par `ReflectionClass` dans son propre processus PHP, avec l’autoload de référence : un symbole qui ne se charge pas va dans `unloadable` avec son erreur au lieu d’interrompre l’inventaire, `resolved_files` et `loaded_symbols` listent les fichiers et symboles effectivement chargés, dépendances comprises. La génération échoue si `file-map.json` ne correspond pas aux révisions de `sources.json`, ou si un processus enfant écrit un message inattendu. Régénération (≈35 s) : `sh tools/compat/signatures.sh surface > surface.tmp && mv surface.tmp contracts/compat/php/surface.json`. `sh tools/compat/tests/surface_test.sh` vérifie les révisions, la couverture de `file-map.json`, des formes et signatures connues (`EntityManager::find`, `Connection::executeQuery`, constructeur privé de `DriverManager`, valeurs d’enum, défaut constant résolu), le passage d’un symbole fictif dans `unloadable` et la régénération à l’identique.


## Plan d’ingénierie Doctrust

Le plan détaillé et ses documents sont intégrés dans `docs/` :

- `docs/README.md` : index et repères pour ce checkout WSL.
- `docs/plan.md` : plan maître et séquencement des étapes.
- `docs/compatibilite-php.md`, `docs/moteur-rust.md` : portage, façades et moteur.
- `docs/reference-php-et-memoire.md`, `docs/livraison-et-exploitation.md` : mesures, clients et distribution.
- `docs/taches.json` : index des tâches et dépendances.
- `Doctrust-plan.zip` : archive autonome des documents.
- `AGENTS.md` : guide de reprise des agents.

Dans cet environnement, le checkout local est `/home/ludo/docker/doctrust` et `origin` pointe sur `git@github.com:LudovicPrelot/doctrust.git`. Le chemin relatif `../doctrine-php` de `sources.json` pointe toujours vers les sources Doctrine voisines.
