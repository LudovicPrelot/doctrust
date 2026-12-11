# Plan d’ingénierie de Doctrust

Construire un moteur de persistance et d’accès SQL Rust dans **le dépôt Git indépendant `LudovicPrelot/doctrust`**. Le port conserve les noms des méthodes et les chemins Doctrine. Le premier profil de substitution se vérifie en exécutant le même code PHP avec la façade Doctrust et avec Doctrine. La première livraison couvre SQLite et PostgreSQL, les traitements à mémoire maîtrisée et une API HTTP pour PHP et Python. Les tests exercent les transactions, la libération des ressources et les cas d’erreur.

## Frontière du projet

- **Un dépôt autonome déjà créé.** Le dépôt public est `https://github.com/LudovicPrelot/doctrust`. Le checkout local vérifié pour ce travail est `/home/ludo/docker/doctrust`; son `origin` pointe sur `git@github.com:LudovicPrelot/doctrust.git`. Le dossier frère `../doctrine-php` contient les sources PHP de référence et `sources.json` décrit leurs révisions. Le paquet Cargo racine s’appelle `doctrust`, comme le dépôt. Les documents du plan sont installés sous `docs/` à la racine du dépôt. `orm-service` désigne le paquet technique proposé pour le service HTTP. Le projet porte ses propres versions, sa configuration de build et sa matrice de compatibilité.
- **Un port traçable.** Les chemins des sources reproduisent Doctrine à l’extension près pour les fichiers Rust. Les espaces de noms et fichiers `.php` sont conservés dans la façade Composer. `K1` fige l’inventaire par révision, indique les portions transposées et conserve les notices des sources adaptées. La comparaison Doctrine s’exécute sur des installations isolées.
- **Deux couches du moteur.** DBAL couvre les valeurs, le passage des paramètres, les erreurs, les résultats itérables et les transactions. L’ORM couvre le mapping, l’identité et les changements, les relations et le chargement à mémoire bornée. L’API distante utilise le moteur via ces contrats.
- **Deux niveaux de lecture.** Les projections fournissent des données détachées en flux. Les lectures gérées gardent l’identité et l’état requis dans une session bornée. Une connexion, une transaction, un curseur et une unité de travail ont chacun un propriétaire et un cycle de fermeture défini.
- **Accès au moteur.** L’extension PHP embarquée sert les applications existantes. Deux clients PHP et Python valident le protocole HTTP versionné. La couverture des moteurs supplémentaires relève de `C7`. Les vues fédérées sont un périmètre distinct.

## Point de reprise

- Le cahier de conception commence à `E0.1`. Les tâches du produit sont à faire. La bibliothèque `IdentityMap` testée lors de l’exploration précédente a illustré une clé par instance et la libération de la dernière référence forte au vidage. Elle sert de précédent conceptuel. Le test et le contrat du nouveau moteur seront implémentés dans son propre historique.
- La série PHP précédente a montré l’effet de `flush() + clear()` avec le DBAL et l’ORM Doctrine. Le jeu et les chiffres exacts, ainsi que le défaut reproduit pendant un rollback, sont dans [le chapitre mesures](reference-php-et-memoire.md). C’est une expérience externe, avec ses propres versions et ses limites.
- Les valeurs de charge, les cibles de CI, le premier jeu de fonctionnalités et les seuils chiffrés proposés dans ces documents sont des décisions d’ingénierie à figer avec leur version au moment de la tâche qui les introduit. Un résultat n’est annoncé qu’en présence de sa preuve.

## Navigation et ordre d’exécution

- [Index JSON des tâches](taches.json) pour les prérequis, les preuves et les états de reprise.
- [Portage et compatibilité PHP](compatibilite-php.md) pour `K1`.
- [Moteur Rust](moteur-rust.md) pour `R2` à `R4`.
- [Validation, mesures et comparaison PHP facultative](reference-php-et-memoire.md) pour `X1` et `P1`.
- [Livraison, clients et exploitation](livraison-et-exploitation.md) pour `D5` et `D6`.

```mermaid
flowchart LR
  E0["E0 Dépôt et reproductibilité"] --> K1["K1 Inventaire et miroir"]
  K1 --> R2["R2 Contrats DBAL"]
  R2 --> R3["R3 Pilotes SQLite et PostgreSQL"]
  R3 --> R4["R4 ORM et cycle de vie"]
  R2 --> X1["X1 Contrats et mesures"]
  R4 --> X1
  R4 --> D5["D5 API et clients"]
  R4 --> PHP["K1 Bascule PHP validée"]
  D5 --> D6["D6 Distribution vérifiée"]
  PHP --> D6
  X1 --> D6
  D6 --> C7["C7 Extension du moteur"]
  E0 -. facultatif .-> P1["P1 Comparaison PHP externe"]
  P1 -. facultatif .-> X1
```

Le diagramme montre les dépendances entre lots. `taches.json` donne l’ordre exact par tâche. Le corpus de `X1` est conçu parallèlement aux premiers pilotes. Écrire le contrat HTTP avant les SDK. Les chemins et commandes annoncés par un lot futur sont des livrables de ce lot. Les chemins sont relatifs à la racine du nouveau dépôt sauf indication contraire.

### Arborescence à introduire par tranche

```text
<nouveau-depot>/
  AGENTS.md
  README.md
  Cargo.toml                     # paquet racine doctrust; workspace cible à décider
  Cargo.lock
  rust-toolchain.toml
  src/lib.rs                     # contrat d’identité utilisé par l’ORM
  crates/
    dbal/                        # valeurs, erreurs, capacités et flux
    driver-sqlite/               # adaptateur SQLite
    driver-postgres/             # adaptateur PostgreSQL
    orm/                         # mapping, hydratation et UnitOfWork
    service/                     # exécutable HTTP
  contracts/
    fixtures/                   # scénarios versionnés et attentes
    openapi/v1.yaml
  tests/contract-suite/         # tests ORM partagés entre les pilotes
  clients/php/
  clients/python/
  compat/php/                    # façade sous les FQCN et chemins Doctrine
    orm/
    dbal/
  contracts/compat/php/           # inventaire et correspondance des sources
  tools/
    bench/                      # exécution des cas et mesures
    reference-php/              # optionnel, protocole d’adaptation externe
  artifacts/                    # traces de tests et mesures générées, hors Git
  docs/
```

Garder un lockfile Cargo à la racine. Déclarer les dépendances dans le paquet qui les consomme. Introduire chaque membre au moment de la tâche qui en a besoin. Le graphe doit rester orienté. Les pilotes dépendent du DBAL. L’ORM dépend du DBAL et de la carte d’identité. Le service dépend de l’ORM et des pilotes qu’il expose. La carte et le DBAL ignorent HTTP et les SDK. [Workspaces Cargo](https://doc.rust-lang.org/cargo/reference/workspaces.html)

# E0 Créer un socle indépendant et reproductible

### E0.1 Vérifier le dépôt initialisé et son socle

1. Dans l’environnement WSL actuel, travailler dans `/home/ludo/docker/doctrust`, dont `origin` doit être `git@github.com:LudovicPrelot/doctrust.git`. Ne pas re-cloner par-dessus ce checkout et ne pas déplacer les sources PHP voisines. Pour un autre poste, cloner le dépôt public `https://github.com/LudovicPrelot/doctrust.git`. Vérifier racine Git, remote, branche, commit de départ et état du worktree avant d’éditer; préserver les fichiers locaux non commités. La racine `../doctrine-php` est une référence de lecture, pas la racine produit.
2. À la racine, inspecter les fichiers et les outils installés. Si `Cargo.toml` est absent, initialiser le paquet racine selon le nom validé pour le projet, sans créer un autre dépôt Git et sans remplacer les fichiers du plan. Dans le checkout actuel, `Cargo.toml` déclare le paquet `doctrust` et `src/lib.rs` expose déjà `IdentityMap`; préserver ces fichiers. Le nom `doctrust` est retenu pour le paquet racine (DOCT-55) ; références Cargo, exemples et tests l’emploient ensemble. Ne pas initialiser de workspace ou de membres futurs avant les tâches qui les définissent.

Exemple PowerShell, exécuté depuis la racine du clone :

```powershell
if (-not (Test-Path Cargo.toml)) {
    cargo init --lib --vcs none --name doctrust .
}
if (-not (Test-Path Cargo.lock)) { cargo generate-lockfile }
git rev-parse --show-toplevel
git remote -v
git status --short --branch
cargo metadata --locked --format-version 1 --no-deps
cargo test --locked
rustc -Vv
cargo -V
git --version
```

Équivalent POSIX depuis la racine du clone :

```sh
if [ ! -f Cargo.toml ]; then
  cargo init --lib --vcs none --name doctrust .
fi
if [ ! -f Cargo.lock ]; then cargo generate-lockfile; fi
git rev-parse --show-toplevel
git remote -v
git status --short --branch
cargo metadata --locked --format-version 1 --no-deps
cargo test --locked
rustc -Vv
cargo -V
git --version
```

3. Inspecter le socle existant avant toute modification. Dans le checkout observé, `src/lib.rs` contient déjà `IdentityMap<K, V>` et des tests unitaires; les fichiers Cargo et ce code sont en cours de travail local. Les préserver et établir leur point de départ. Exécuter ou compléter les cas qui enregistrent une instance par clé, rejettent le doublon, et vérifient par référence faible que `clear()` libère les valeurs détenues par la carte et sa capacité. Tester aussi une valeur conservée par l’appelant et les purges répétées d’une carte vide. Une référence forte externe garde sa valeur en vie. Un test de carte d’identité ne prouve que le contrat de cette carte.
4. Relever OS, architecture, cible Rust, linker, `rustc -Vv`, `cargo -V` et `git --version`. Pour une branche sans commit, enregistrer `unborn_commit`; sinon, noter le commit de départ. Produire les empreintes SHA-256 de `Cargo.toml`, `Cargo.lock` et `src/lib.rs` lorsqu’ils existent. Vérifier `git status --short --branch`, le remote et les sorties des commandes. Ne jamais présenter l’absence d’erreur de compilation comme une preuve de parité ou de maîtrise mémoire.

**Fini.** Racine `LudovicPrelot/doctrust` identifiée, manifeste Cargo cohérent avec le dépôt, code retour 0 pour les commandes applicables et tests d’identité/libération exécutés. Archiver les versions, les sorties et le manifeste de l’environnement.

### E0.2 Définir la preuve de test et le journal de reprise

1. Ajouter `/artifacts/` à `.gitignore`. Dédier un dossier `artifacts/<task-id>/<run-id>/` par exécution. Le run utilise la date UTC, un commit abrégé ou un digest initial, et un suffixe en cas de collision. Conserver les preuves indispensables en artefacts CI ou dans un emplacement partagé avec l’équipe.
2. Produire `run.json`, `commands.txt`, `stdout.log`, `stderr.log` et les rapports utiles. `run.json` contient IDs de tâche et de run, révision ou empreinte, état Git, OS, architecture, toolchain, versions du serveur et des pilotes, commandes, paramètres non sensibles, graine, horaires UTC, codes retour, compteurs passed/failed/skipped et liste des fichiers produits. Un cas ignoré porte un motif. Les DSN avec secrets, jetons et données de production restent en dehors des preuves.
3. Tester le format sur un succès et un échec. La reprise d’un échec explique le code ou symptôme, le scope affecté, les corrections essayées et une prochaine action vérifiable. Reporter l’ID de run et le chemin ou lien de la preuve dans `taches.json`. Un run local doit rester accessible au prochain agent ou être exporté avant la passation.

**Fini.** Une tierce personne peut relancer un scénario donné à partir du constat et vérifier son résultat sans contexte de chat.

Livré par DOCT-12 : `tools/evidence/run.sh` produit ce dossier et ces fichiers, et ses tests sont dans `tools/evidence/tests/run_test.sh`. L’usage est décrit dans le README, section « Preuves d’exécution ». Par défaut, les preuves sont écrites dans `artifacts/` du checkout principal, même depuis un worktree.

### E0.3 Poser la qualité minimale et la CI de développement

1. Épingler le compilateur de référence dans `rust-toolchain.toml`. Installer `rustfmt` et `clippy` avec cette même chaîne. Ajouter un workflow qui vérifie le verrouillage, formate en contrôle et exécute les tests. Fixer la politique de version minimale lorsque les premiers pilotes font entrer un véritable choix de dépendances.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

2. À la création du premier membre Cargo, exécuter les contrôles avec `--workspace` lorsqu’ils sont compatibles. Tester SQLite seul, PostgreSQL seul et la combinaison livrée. Fixer les flags de features et les images des bases dès qu’ils entrent dans le parcours. La compilation et le test sur serveur réel ont chacun un statut visible.
3. Pour PostgreSQL, prévoir une base ou un schéma par run avec un rôle de test non privilégié. Fournir l’URL par environnement, garder les versions et readiness checks en CI et utiliser des données synthétiques. Utiliser un fichier SQLite par test qui simule plusieurs connexions. Les contrôles natifs des binaires et le packaging sont décrits dans `D6`.

**Fini.** Les commandes passent sur le socle réellement présent. Les rapports indiquent les fonctionnalités testées et les conditions dont dépendent les suites d’intégration. [Cargo Test](https://doc.rust-lang.org/cargo/commands/cargo-test.html)

Livré par DOCT-13 : `rust-toolchain.toml` épingle rustc 1.99.1 avec `rustfmt` et `clippy`, et ses tests sont dans `tools/ci/tests/toolchain_test.sh`. `tools/ci/check.sh [fmt|clippy|test]` est le point d’entrée commun au poste et à la CI. `clippy` et `test` y sont lancés avec `--locked --workspace`. Ses tests (`tools/ci/tests/check_test.sh`) sont des cas d’échec propres à chaque contrôle, exécutés sur des copies jetables. `.github/workflows/ci.yml` lance un job par contrôle dans `rust:1.99.1-bookworm`, enregistre chaque contrôle avec `tools/evidence/run.sh` et publie le dossier de preuves en artefact CI `preuves-<contrôle>`. `tools/ci/tests/workflow_test.sh` garde le workflow aligné sur la chaîne épinglée.

État des autres points :

- **Point 2, `--workspace`** : déjà en place, il n’y a rien à faire quand le premier membre arrivera.
- **Établi par le premier pilote** (DOCT-21, `docs/moteur-rust.md` § R3.1) :
  - **point 1** : la version minimale des crates de pilotes est `rust-version = "1.94"`, celle de SQLx 0.9.1, vérifiée sous rustc 1.94.1 ;
  - **point 3** : un schéma par test, le rôle non privilégié `doctrust_test`, l’URL fournie par l’environnement (`ORM_TEST_POSTGRES_URL` via `--env-file`), le readiness check `pg_isready`, des données synthétiques et un fichier SQLite par test (`tools/db/postgres-test.sh`, image `postgres:18.3-trixie`) ;
  - **test sur serveur réel** : son statut se distingue de la compilation par la feature `test-postgres`. Sans elle, l’absence d’URL est annoncée et ignorée. Avec elle, l’absence d’URL fait échouer le test.
- **Reporté à R3.3** : la matrice CI SQLite seul, PostgreSQL seul et combinaison livrée, avec un job sur serveur réel distinct des jobs de compilation (point 2).
- **Reporté à `D6`** : le digest de l’image `rust` et le cache des composants, que `rustup` télécharge aujourd’hui dans chaque conteneur.

## Pilotage par tâche et passation

1. Ouvrir `docs/taches.json` et sélectionner la première entrée `todo` du parcours produit dont les prérequis sont `done`, selon l’ordre ou la priorité du propriétaire. La piste `P1` est indépendante. Lancer une tâche facultative sur choix explicite du comparateur externe. Pour le travail parallèle, réserver un périmètre de fichiers et un dossier de preuves par run, et éviter les modifications simultanées d’un même lockfile.
2. Consigner le point de départ. Passer à `in_progress`. Exécuter le témoin avant d’éditer, réaliser le changement minimal, puis vérifier le chemin nominal, les erreurs et l’état après nettoyage. Pour les ressources, tester aussi la requête suivante du pool et l’absence de travail persistant inattendu.
3. Enregistrer les sorties brutes et les différences observées. Une différence voulue du contrat demande une règle stabilisée et son test. Une limite d’environnement donne `blocked` avec preuve et prochaine action. Tester une autre tâche prête quand elle n’a pas ce blocage.
4. Passer à `done` avec les preuves exigées par l’entrée et sa section. Les champs `evidence` et `note` sont renseignés. Laisser le prochain ID et la commande exacte de relance au prochain agent.

Une lecture minimale de l’index peut être automatisée ainsi depuis la racine du dossier, avec Python standard. Une tâche précédemment entamée ou bloquée se traite d’abord selon les indications du propriétaire.

```python
import json
from pathlib import Path

tasks = json.loads(Path("docs/taches.json").read_text(encoding="utf-8"))["tasks"]
done = {task["id"] for task in tasks if task["status"] == "done"}
for task in tasks:
    if task["track"] == "produit" and task["status"] == "todo" and set(task["requires"]) <= done:
        print(task["id"], task["document"], task["section_id"], task["completion"])
        break
else:
    print("Aucune tâche produit disponible dans cet état.")
```

```text
Tâche et état
R3.1 in_progress

Point de départ
Commit et lockfile <...> · plateforme <...> · pilotes et moteurs <...>

Changements
<chemins, contrat, hypothèses et décisions prises>

Vérifications exécutées
<commande exacte> · <code retour> · <run-id et preuve>

Reste à établir
<scénario ou plateforme, cause, action suivante, ID>
```

## Jalons vérifiables

- **M0 Socle indépendant.** `E0` fixe un dépôt avec ses preuves propres. L’objectif, la racine, les versions et les commandes de démarrage sont lisibles.
- **M1 DBAL.** `R2` et `R3` valident valeurs, erreurs, paramètres, streaming, annulation et savepoints sur les deux moteurs, avec attentes indépendantes. `X1.2` exécute les cas DBAL correspondants et détecte toute modification d’un état final attendu.
- **M2 ORM et mémoire.** `R4` exécute mapping, relations, requêtes et écritures d’un lot atomique. `X1` confirme la conformité et mesure des workers longs en succès, erreur et annulation. Le rapport donne les seuils, les données brutes, la variance et les états après lot.
- **M3 Première distribution.** `K1.4` valide le premier profil de bascule avec le même code PHP. `D5` et `D6` livrent le service et deux clients testés depuis les artefacts sur les cibles annoncées. Checksums, dépendances, limites et procédure de retour en arrière ont été vérifiés.
- **M4 Parité étendue.** `K1.5` reprend les entrées restantes de l’inventaire. La revendication de substitution du couple ORM/DBAL dépend des tests de chaque combinaison et de la couverture annoncée.

## C7 Extension après la première livraison

### C7.1 Étendre les requêtes, les schémas et le mapping

1. Classer le besoin à partir d’applications témoins et de la matrice produit. Définir les contrats de clés composites, héritage, événements, types personnalisés, cascades et retraits d’orphelins suivant la priorité réelle. Un test nomme la fonctionnalité, les versions de moteurs, l’état SQL attendu et la politique mémoire.
2. Si une syntaxe textuelle de requêtes devient nécessaire, définir sa grammaire et son AST propres. Valider noms dans des métadonnées et paramètres dans des types explicites. Tester fonctions autorisées, alias ambigus, chaîne Unicode, expressions imbriquées, paramètres dupliqués, et erreurs avec position. Un adaptateur de syntaxe externe suit ses propres scénarios de compatibilité.
3. Développer introspection et comparaison de schéma dialecte par dialecte. Tester création, introspection et diff nul, puis renommage explicite, séquences, colonnes générées, index partiels et contraintes dépendantes. Documenter les DDL transactionnels et tester rollback, arrêt forcé et migration concurrente sur des bases jetables.

### C7.2 Ajouter des pilotes par famille de moteur

1. Évaluer MySQL et MariaDB, puis SQL Server, Oracle et IBM DB2 selon les applications visées. Pour chaque famille, déterminer pilotes maintenus, systèmes et architectures vérifiables, dépendances natives, licences, certificats et conditions de redistribution.
2. Exécuter le contrat commun avec un serveur réel. Ajouter conversions, erreurs, isolation, savepoints, annulation et schéma propres au dialecte. Publier la matrice des moteurs et versions effectivement démontrés. L’ajout d’un pilote signifie aussi maintenance des tests, de la distribution et de la politique de mises à jour.

### C7.3 Ajouter l’intégration native et des adaptateurs applicatifs

1. Pour l’interface C, définir handles opaques, durée de validité, codes d’erreur et fonctions de libération des allocations. Tester avec un programme C et un client PHP ou Python, y compris erreurs de version, libération, abandon de résultat et concurrence documentée.
2. Pour une façade applicative, commencer par les opérations utilisées dans une application témoin. Garder les particularités du langage dans son adaptateur, par exemple la réflexion ou les événements de runtime. Exiger un test d’intégration par comportement promis. L’ORM Rust, ses données et sa distribution gardent leur propre cycle de vie.
