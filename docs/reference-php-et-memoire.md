# Conformité, endurance et comparaison PHP facultative

Les attentes du moteur sont définies dans `contracts/fixtures/`. La suite Rust s’exécute avec SQLite et PostgreSQL. `K1` ajoute les comparaisons PHP obligatoires pour les profils de bascule déclarés. `P1` décrit séparément un comparateur PHP facultatif pour les mesures et la reproduction historique de défauts.

## Point de comparaison observé

Dans l’expérience PHP antérieure, 100 000 insertions SQLite en mémoire sous Windows, PHP 8.4.28, Doctrine ORM 3.8.0 et DBAL 4.6.0, ont été effectuées par lots de 500. Le pic du tas PHP était de 113,51 Mio avec `flush()` seul, de 6,34 Mio avec `flush() + clear()` et de 14,31 Mio avec un gestionnaire neuf par lot. Les deux parcours nettoyés ramenaient le nombre d’entités gérées à zéro. Cette série porte sur le tas PHP, avec des versions publiées précises et sans intervalle de confiance.

Sur les copies PHP locales, ORM `516e5385a867e6267b2add72e605b3b7d60e8902` et DBAL `4d4b832fb6ce8afb18c90dc83aa36072e5570611`, le test ciblé combinait une violation de clé au `flush()` et un listener `onClear` en erreur. Sur SQLite, le niveau de transaction est resté à 2 au `catch`, puis à 1 après le rollback unique de l’appelant. C’est un cas de nettoyage transactionnel reproduit. Le projet en tire un scénario de test générique, avec un contrat défini dans `R2.3`.

## P1 Comparaison PHP externe facultative

### P1.1 Créer un environnement de comparaison isolé

1. Utiliser un répertoire externe jetable, hors du Git du produit et hors des deux dépôts PHP existants. Si l’ancien prototype `doctrine-batch.zip` est disponible, en extraire une copie et utiliser son `composer.lock`. Autrement, préparer un manifeste de référence dans le répertoire externe, sélectionner les versions Doctrine nécessaires, résoudre les dépendances Composer et conserver le lockfile avec le run.
2. Enregistrer version et architecture de PHP CLI, `php --ini`, `php -m`, versions de SQLite via `SELECT sqlite_version()` et du serveur PostgreSQL via `SHOW server_version`, état du GC, de l’OPcache CLI, du profiling, des logs SQL et des tampons configurables. Utiliser une base dédiée avec les mêmes fixtures que le côté Rust. Les mesures d’une release publiée et celles d’un checkout local portent des identifiants distincts.
3. Pour un checkout local, sélectionner ses révisions explicitement dans la copie d’essai, appliquer ses consignes Composer et vérifier l’autoload réel par `ReflectionClass` sur `Doctrine\ORM\EntityManager` et `Doctrine\DBAL\Connection`. Un essai ne représente les commits annoncés que si son autoload les charge effectivement.

```sh
php --version
php --ini
php --modules
composer install --no-interaction --prefer-dist
php tests/run.php
php benchmark/run.php 20000 500 --gc-every=20
```

Les deux dernières commandes correspondent au prototype déjà archivé. Dans une nouvelle référence, l’exécuteur choisi doit fournir les observations du même scénario. Les preuves sont placées dans `artifacts/P1.1/<run-id>/`, avec le hash du lockfile. [Commandes PHPUnit](https://docs.phpunit.de/en/11.5/textui.html)

### P1.2 Reproduire et annoter le cas de rollback

1. Sur une seule connexion, créer `probe_records(id INTEGER PRIMARY KEY, label TEXT NOT NULL)` dans SQLite. Pour PostgreSQL utiliser un schéma de test. Créer le mapping de l’entité et installer un listener `onClear` qui lève un marqueur pendant le nettoyage. Ouvrir la transaction de l’appelant, insérer `id = 41` en DBAL et demander à l’ORM d’insérer le même identifiant lors de `flush()`.
2. Relever le niveau avant le lot, dans le `catch`, puis après un rollback externe. Examiner les classes de la chaîne d’erreurs, le statut du gestionnaire et l’état réellement visible sur la connexion. Sous PostgreSQL, relever le niveau avant toute requête de diagnostic qui pourrait échouer dans la sous-transaction avortée.
3. Jouer séparément doublon seul, listener seul après flush réussi et combinaison des deux. Ajouter les niveaux initiaux 0, 1 et 2 lorsque les savepoints sont disponibles. Comparer les lignes avant et après rollback réel. Marquer explicitement une erreur de nettoyage qui arrive après une validation effective. Une opération validée et une opération annulée se rejouent selon des règles différentes.

**Preuve.** Un JSONL par version et moteur donne `case_id`, `phase`, `tx_level`, `manager_open`, `error_chain`, `row_state` et `exit_code`. La capture identifie la catégorie DBAL et le SQLSTATE lorsqu’il est disponible.

### P1.3 Fixer les comparateurs externes

1. Exécuter Doctrine standard et le meilleur parcours PHP à garanties équivalentes. Tester l’adaptateur de lots déjà archivé comme expérience distincte si disponible. Réserver tout changement de Doctrine à un chantier séparé dans une copie de travail PHP. Le produit Rust utilise les scénarios réécrits dans ses propres fixtures.
2. Si le test de nettoyage réussit via un adaptateur externe, conserver le test rouge du chemin de référence et le test vert du chemin adapté avec la provenance de chacun. Pour le défaut combiné, vérifier que les deux causes restent accessibles et qu’un seul rollback du propriétaire consomme le niveau externe restant.
3. Vérifier la réutilisation au lot suivant, la taille du `UnitOfWork` après succès et après échec, et la libération via `WeakReference` après collecte explicite dans un contrôle isolé. Dans une variante témoin, conserver volontairement une référence forte pour vérifier la sensibilité de l’assertion. Conserver la politique de GC ordinaire dans les essais principaux.

**Preuve.** Manifeste de comparateurs avec contrat, commit ou lockfile, commandes, plateformes, scénarios écarts et raisons. Les contrôles X1 du produit fonctionnent aussi en l’absence de ce manifeste.

## X1 Conformité fonctionnelle et mesures du produit

### X1.1 Versionner le corpus, le schéma et l’oracle

1. Créer `contracts/fixtures/case.schema.json` et les dossiers `dbal/` et `orm/`. Une fixture comprend version de schéma, ID stable, couche, capacités requises, moteurs, graine, schéma SQL par dialecte, état initial, opérations et attentes à chaque point d’observation. Ne placer que des données synthétiques dans Git. Faire valider les fixtures avant leur exécution. Le scénario fixe la sémantique du produit et le résultat attendu.
2. Préparer les jeux `ledger-v1` et `commerce-v1`. `ledger-v1` possède `ledger_entry(id, label)` avec clé primaire explicite. `commerce-v1` possède `customer(id, name)`, `sales_order(id, customer_id, amount_minor)` et `order_line(id, order_id, sku, quantity)`, clés étrangères actives et index sur les colonnes de relation. Inclure un client sans commande, une commande sans ligne, un client à cardinalité élevée et deux commandes de montant égal. `amount_minor` est un entier signé en unités mineures, avec les cas décimaux testés à part.
3. **DBAL.** Couvrir requêtes préparées, paramètres nuls typés, types et valeurs aux limites, résultat vide, colonnes de noms identiques, encodage, requête interrompue, contrainte, clé générée, lignes affectées, transaction simple, savepoints imbriqués et erreur au commit. Relever la phase, l’état SQL et la disponibilité de la connexion suivante.
4. **ORM.** Couvrir identité, clé étrangère facultative, parent sans enfant, collections, ordre déterministe, taille de page, déduplication d’une jointure, valeurs modifiées, insertion parent-enfants, suppression explicite, vidage et durée de vie. Une erreur de flush doit être injectée après au moins une écriture du lot pour détecter les validations partielles. Observer l’état à l’extérieur de la transaction.
5. Définir la canonicalisation avant le premier résultat. Distinguer une valeur nulle, un champ absent et un champ non chargé. Encoder entiers hors précision JSON et décimaux en chaînes typées, octets en Base64, dates selon le format du contrat. Pour `ORDER BY`, comparer une séquence. En l’absence d’ordre contractuel, comparer un multiensemble en conservant les doublons. L’identité d’objet s’observe par la réutilisation de la même instance ou du même handle dans une session.

Exemple de scénario minimal à intégrer au schéma qui sera versionné en `X1.1`.

```json
{
  "schema_version": 1,
  "id": "dbal.savepoint.rollback-child",
  "fixture": "ledger-v1",
  "engines": ["sqlite", "postgres"],
  "requires": ["transactions", "savepoints"],
  "operations": [
    {"op": "begin", "observe_depth": 1},
    {"op": "insert_entry", "id": 10, "label": "parent"},
    {"op": "savepoint", "name": "child", "observe_depth": 2},
    {"op": "insert_entry", "id": 11, "label": "child"},
    {"op": "insert_entry", "id": 10, "label": "duplicate", "expect_error": "unique_violation"},
    {"op": "rollback_savepoint", "name": "child", "observe_depth": 1},
    {"op": "list_ids", "expect": [10]},
    {"op": "rollback", "observe_depth": 0},
    {"op": "list_ids_fresh_connection", "expect": []}
  ]
}
```

Pour ce scénario qui exige une deuxième connexion SQLite, utiliser un fichier temporaire ouvert sur les deux connexions. Le contrat `rollback_savepoint` doit rétablir le niveau 1 après rollback et libération du savepoint en SQL, compte tenu des règles du pilote. Un niveau d’imbrication instrumenté est une observation du moteur, tandis que les écritures visibles après rollback constituent l’oracle SQL.

Livré par DOCT-19 dans `contracts/fixtures/`. Les règles de canonicalisation, de comparaison et d’exécution sont dans son `README.md`. `case.schema.json` et `dataset.schema.json` décrivent un cas et un jeu. Les jeux sont `datasets/ledger-v1.json` et `datasets/commerce-v1.json` :
- `ledger-v1` est vide au départ ;
- `commerce-v1` contient un client sans commande, une commande sans ligne, une commande sans client (clé étrangère facultative), deux commandes de montant égal et un client de 200 commandes générées sans hasard. Ses clés étrangères sont différables à la demande et les lignes de commande ont une clé générée.

Le corpus compte 14 cas DBAL et 11 cas ORM. Ensemble, ils couvrent les 27 thèmes de `coverage.json`, qui reprennent les points 3 et 4. L’exemple ci-dessus est versionné sous `dbal/savepoint.rollback-child.json` dans le vocabulaire générique (`exec`, `query`, `state`, `depth`).

`tools/fixtures/validate.py`, en Python standard, valide le corpus avant toute exécution. Il contrôle les schémas, les valeurs canoniques, la cohérence des cas, la couverture et les données synthétiques, et charge les jeux dans SQLite. Depuis DOCT-139, il contrôle aussi les configurations du mapping (`mappings/`, `docs/moteur-rust.md` § R4.1). Il tourne via `sh tools/fixtures/validate.sh`. Ses tests sont dans `tools/fixtures/tests/` et la CI les rejoue sous Linux et Windows.

Les cas DBAL ont été rejoués sur SQLite 3.46.1 par un script jetable. Les 13 cas exécutables sans injection de panne y sont conformes. Un constat en ressort : après un `COMMIT` refusé par une clé étrangère différée, SQLite laisse la transaction ouverte. L’adaptateur de R3 doit alors la clore par `ROLLBACK` pour tenir l’issue « annulée avec certitude » de R2.3. Corrigé par DOCT-116 : après un `COMMIT` refusé, `Transaction::commit` remet la session en état (`Recover::reset`), ce qui lit l’état au moteur et envoie `ROLLBACK` si la transaction est restée ouverte.

Écart volontaire avec la référence, relevé à la revue de DOCT-116 et corrigé par DOCT-119. Sous PostgreSQL, un `COMMIT` envoyé sur une transaction avortée par une instruction en échec est annulé par le serveur, qui répond par l’étiquette `ROLLBACK` sans erreur. Le pilote natif PgSQL de Doctrine (`commit()` = `exec('COMMIT')`, `dbal/src/Driver/PgSQL/Connection.php`) rend alors un succès. Doctrust refuse ce `COMMIT` (`TransactionState`, issue `RolledBack`), parce que son contrat fait de `Ok` une validation par le serveur (`docs/moteur-rust.md` § R2.3 et R3.1). Depuis DOCT-121, la même vérification couvre les formes longues envoyées par `Lease::exec` (`COMMIT WORK`, `END TRANSACTION`…), que Doctrine transmet aussi telles quelles. Le comportement de PDO pgsql n’est pas vérifié : l’image `php:8.4-cli` de la comparaison n’embarque pas `pdo_pgsql`.

Autre écart volontaire, relevé à la revue de DOCT-119 et corrigé par DOCT-120. Doctrine transmet tel quel au pilote le SQL de `executeStatement` (`dbal/src/Connection.php`), y compris un `COMMIT` ou un `ROLLBACK` envoyé dans une transaction ouverte par `beginTransaction`. Son compteur d’imbrication ne voit pas ces instructions et ne reflète plus l’état réel de la session. Doctrust refuse avant tout envoi une instruction de contrôle passée à `Transaction::exec` ou `Transaction::query` (`TransactionState`, cause `QueryError::TransactionControl`). La transaction reste ouverte et l’issue de son `commit` reste garantie (`docs/moteur-rust.md` § R2.3). Aucune fixture du corpus n’envoie d’instruction de contrôle par `exec` : le rejeu X1.2 n’est pas concerné.

### X1.2 Construire le lanceur de conformité

1. Créer le runner `tools/bench/run.py` en Python standard, avec commandes `contract`, `endurance` et `compare`. Les programmes sous test prennent une fixture et un moteur, puis produisent JSONL sur `stdout`. Les diagnostics vont sur `stderr`. Conserver les événements `result`, `db_state`, `tx_state`, `lifecycle` et `error`, avec phase et ID du cas. Tester le découpage de lignes, le JSON invalide, le processus tué, le dépassement de délai et les sorties partielles. Lire les flux progressivement.
2. Une exécution par implémentation part d’une base fraîche. Comparer au résultat versionné. Autoriser des variantes moteur explicites pour les informations propres à SQLite ou PostgreSQL, comme le code moteur natif. Quand l’API annonce le SQLSTATE, le vérifier dans son moteur. Comparer catégorie, phase et état final. Conserver le premier diff utile et la liste complète des cas contrôlés. Un code de sortie non nul signale une divergence, un échec d’environnement obligatoire ou un rapport incomplet.
3. Si `P1` est prêt, accepter un adaptateur externe en argument. Comparer au produit sur des scénarios équivalents, avec clones de données initiales et schéma compatible. Annoter la divergence du comparateur indépendant. Pour la conformité produit, l’attente dans la fixture reste la référence.

Interface à implémenter et tester.

```sh
python tools/bench/run.py contract --engine sqlite --layer dbal --fixtures contracts/fixtures --out artifacts/X1.2/sqlite-dbal
python tools/bench/run.py contract --engine postgres --layer dbal --fixtures contracts/fixtures --out artifacts/X1.2/postgres-dbal
```

La couche ORM est rejouée à partir de R4.5. D'ici là, `--layer orm` rend 4 sans rien lancer.

Livré par DOCT-24 (sous-tâches DOCT-111 à DOCT-115 et DOCT-117). L'usage, le format des événements, les règles de comparaison et les codes de sortie sont décrits dans `tools/bench/README.md`.

- **Lanceur.** `tools/bench/run.py contract`, en Python standard (3.11 ou plus), lit au fil de l'eau le JSONL typé du programme sous test (format v1). Il classe chaque trace : complète, invalide, tronquée, trop longue, hors délai, tuée, en échec ou partielle. Il la compare ensuite aux attentes du cas et garde le premier écart utile, avec des extraits bornés et dont les secrets sont masqués.
- **Programme sous test.** `doctrust-conformance` (`crates/conformance/`) exécute un cas DBAL sur une base fraîche, par l'API publique de `doctrust-dbal`. Sous PostgreSQL, le cas de coupure au `COMMIT` passe par l'injection de panne de R3.3. Sous SQLite, le lanceur l'ignore et en donne la raison.
- **Rapport.** `report.json` donne :
  - le statut de chaque cas : conforme, divergent, anormal ou ignoré ;
  - l'environnement, dont l'empreinte du programme, l'URL PostgreSQL n'étant jamais recopiée ;
  - la sélection.

  Il ne fait foi que s'il couvre tout le corpus du moteur.
- **Résultat.** Sur les 14 cas DBAL :
  - SQLite : 11 conformes, 2 divergents et 1 ignoré ;
  - PostgreSQL 18.3 : 12 conformes et 2 divergents.

  Les quatre écarts ont une seule cause, déclarée dans `tools/bench/known-gaps.json` : le DBAL n'expose pas les colonnes d'un résultat vide, sur les deux moteurs. C'est aussi la cause de l'écart sur le `COMMIT` refusé. Sous SQLite, la lecture qui suit ce refus voyait encore la ligne refusée, la transaction restant ouverte ; DOCT-116 l'a corrigé.

  Avec `--known-gaps`, le lanceur rend 0 tant que ces écarts sont observés tels quels : chacun est l'unique écart de son cas, avec le chemin, le statut et la valeur observée déclarés. Il rend 1 sur un écart nouveau, sur une autre valeur au même endroit, ou sur un écart corrigé resté dans la liste.
- **CI.**
  - Le job `paths` exécute les tests du lanceur sous Linux et sous Windows.
  - Le job `conformance (sqlite)` rejoue le corpus sur SQLite.
  - Le job `postgres (serveur réel)` le rejoue sur son service PostgreSQL, même si les tests du pilote échouent, mais pas si le programme sous test ne compile pas.
  - Les rapports sont conservés en artefacts, dans `preuves-conformance-sqlite` et `preuves-postgres`. `tools/ci/tests/workflow_test.sh` contrôle ces étapes.
- **Hors périmètre.** Le point 3 (adaptateur externe) attend que P1 soit prêt. Les cas ORM sont ajoutés en R4.5.

### X1.3 Construire les charges et les comparateurs de performance

1. **Écritures par lots.** Charger 20 000 puis 100 000 entrées déterministes par paquets de 500. L’identifiant va de 1 à N, le libellé est `record-<id>`. Vérifier le nombre de lignes, les identifiants, le contenu et l’état après un lot incomplet. Pour un dossier impliquant des suppressions ou une transaction globale, fixer le contrat de commit avant la comparaison. Générer les entrées en flux et séparer l’initialisation des données de la durée mesurée.
2. **Lectures.** Tester une page de 100 racines, un export incrémental et deux collections sœurs déclarées. Utiliser des données à faible et à fort fan-out. Comparer un SQL et des projections identiques entre moteur et témoin, puis une stratégie de chargement propre à chaque implémentation au même résultat. Relever SQL émis, allers-retours, lignes et octets consommés. Un fournisseur qui garde un résultat complet en mémoire est un témoin diagnostique identifié.
3. **Worker durable.** Émettre 2 000 demandes au débit fixé et jusqu’à quatre opérations simultanées dans un seul processus. Réutiliser un ensemble borné de clés ou un corpus de lecture stable. Injecter une violation de contrainte tous les vingt lots, un abandon de lecture tous les vingt-cinq lots et un consumer lent sur un scénario séparé. Effectuer un nouvel emprunt après chaque échec et vérifier le retour du pool et du suivi des entités. Tester une insertion à volume de stockage croissant séparément, afin de mesurer aussi les caches de pages SQLite.
4. **Témoins.** Utiliser le pilote Rust direct avec les mêmes résultats, paramètres et frontières de transaction comme référence de coût. Comparer aussi au dernier binaire produit validé lorsqu’il existe. La comparaison PHP optimisée est une série distincte. Comparer le service HTTP de bout en bout avec le même client et les mêmes DTO. Distinguer les tests de latence pure du moteur du coût du transport et de la conversion.

Interface livrée.

```sh
python tools/bench/run.py load --engine sqlite --scenario writes --rows 100000 --batch-size 500 --incomplete-batch 7 --out artifacts/X1.3/sqlite-writes
python tools/bench/run.py witness --engine postgres --scenario worker --requests 2000 --concurrency 4 --rate 500 --keys 64 --corpus 1000 --out artifacts/X1.3/postgres-witness-worker
```

Livré par DOCT-25 au niveau DBAL (sous-tâches DOCT-122 à DOCT-126). Le propriétaire a décidé le 2026-12-21 de ne pas attendre l'ORM (contexte de DOCT-126). Le programme de charge et ses scénarios sont décrits dans `crates/load/README.md`. Les options, les contrôles, les rapports et les codes de sortie sont décrits dans `tools/bench/README.md`, aux § Charges et Témoin pilote direct.

- **Programme de charge.** `doctrust-load` (`crates/load/`) exécute un scénario par l'API publique de `doctrust-dbal`. La base est fraîche, préparée et supprimée hors de la durée mesurée. La trace JSONL v1 ajoute des événements `measure`, et ne contient ni valeur liée ni message d'erreur. `tools/bench/run.py load` calcule l'attente sans le programme, compare la trace chemin par chemin et écrit `report.json`. `witness` rejoue la même charge sur doctrust, puis sur le témoin.
- **Point 1, écritures par lots** (DOCT-122). `writes` produit les entrées `record-<id>` en flux et ouvre une transaction par paquet. La clé primaire refuse le paquet incomplet, qui est annulé en entier, et la charge continue. Une connexion neuve relit le nombre de lignes, les identifiants extrêmes et l'empreinte du contenu.
- **Point 2, lectures** (DOCT-123). `reads` lit une page de 100 racines en keyset, puis exporte toutes les racines par paquets, chacun repris après la dernière clé lue. Il joint enfin la page à ses enfants, avec un fan-out faible (2) ou fort (50). Chaque lecture relève son SQL sans valeur, ses allers-retours, ses lignes, ses octets et l'empreinte de ses lignes. `--mode buffered` est le témoin diagnostique qui garde les résultats complets en mémoire ; l'événement et le rapport le nomment comme tel.
- **Point 3, worker durable** (DOCT-124). `worker` traite 2 000 lots au débit demandé, quatre au plus en même temps dans un seul processus, sur 64 clés et un corpus stable. Une violation de contrainte survient tous les 20 lots, un abandon de lecture tous les 25. Après chaque échec, un nouvel emprunt doit travailler. Le pool doit retrouver toutes ses sessions sans en remplacer aucune. `slow-consumer` est le scénario séparé du consommateur lent, sans faute. `growth` insère avec une charge utile croissante : 1, 8 et 64 Kio.
- **Point 4, témoin pilote direct** (DOCT-125). Les unités mesurées sont écrites une seule fois, sur les traits de `crates/load/src/access.rs`. `--driver sqlx` les exécute sur un pool SQLx seul, réglé comme les pilotes de doctrust : mêmes instructions, mêmes paramètres, mêmes frontières de transaction. `witness` déclare la paire `comparable` seulement si les deux runs sont conformes et leurs traces identiques, données, erreurs, SQL et état final compris. Il ne reporte qu'alors les coûts des deux runs, sans calculer d'écart.
- **Résultat** (DOCT-126, build debug de 6d930f8, programme d'empreinte `0865a4376aa4…`, la même dans les 40 runs). Les 20 paires témoin sont `comparable` sur SQLite et sur PostgreSQL 18.3, sans aucun écart. Chaque run est conforme et ne laisse aucune base. Les rapports sont dans `artifacts/X1.3/witness-<moteur>-<charge>-20261223T094636Z/report.json`, et les runs sont listés dans `docs/taches.json`.

  | Charge | Paramètres | Événements comparés | Sortie vérifiée, identique sur les deux moteurs |
  | --- | --- | --- | --- |
  | `writes` | 20 000 entrées par 500, paquet 7 incomplet | 85 | 19 500 lignes, `fnv1a64:5168f465dfdf69a3` |
  | `writes` | 100 000 entrées par 500, paquet 7 incomplet | 405 | 99 500 lignes, `fnv1a64:7704b67d32daccc1` |
  | `reads` en flux | 1 000 racines, fan-out 2, paquets de 250 | 9 | jointure : 200 lignes, 6 701 octets |
  | `reads` en flux et en mémoire | 1 000 racines, fan-out 50, paquets de 250 | 9 chacune | jointure : 5 000 lignes, 175 000 octets |
  | `worker` | 2 000 lots, 4 à la fois, 500 par seconde demandés | 6 104 | 100 violations, 80 abandons, 180 reprises ; 3 800 comptes, `fnv1a64:160a52cbe3fda8ef` ; pool de 4 sessions, aucune remplacée |
  | `slow-consumer` | 200 lots, 4 à la fois, 100 par seconde, 500 µs par ligne | 604 | 400 comptes, `fnv1a64:8f8393ab33ee35c3` ; pool de 4 sessions |
  | `growth` | 1 000 entrées par 100, à 1, 8 et 64 Kio | 24 chacune | 1 000 lignes, une empreinte par taille |

  Dans les trois charges `reads`, la page rend 100 lignes en 1 aller-retour, et l'export 1 000 lignes en 5 allers-retours, soit 15 893 octets.

  Chaque rapport contient les coûts des deux pilotes. Relevés en build debug sur un seul essai, ils ne sont pas jugés : c'est le rôle de X1.4. Le débit demandé au worker n'a pas été tenu en build debug. Pour 4 s prévues, doctrust a pris 6,5 s sous SQLite et 5,1 s sous PostgreSQL, avec un retard médian au départ des lots de 1,6 s et 0,5 s. Le témoin a pris 5,5 s et 4,0 s, avec un retard médian de 0,9 s et de moins d'une milliseconde. X1.4 reprend ce relevé en build release.
- **CI.**
  - Le job `conformance (sqlite)` rejoue des charges courtes sur SQLite et vérifie leurs sorties, sans en faire une mesure : `writes` 20 000, `reads` en flux et en mémoire, `worker` 2 000 × 4, `slow-consumer` 40 × 4, `growth` 300 entrées de 2 Kio et `witness` sur le worker 400 × 4.
  - Le job `postgres (serveur réel)` passe les tests du programme de charge sur PostgreSQL, témoin compris, par `sh tools/ci/check.sh postgres`.
  - `tools/ci/tests/workflow_test.sh` contrôle ces étapes.

**Reporté.** Chaque partie nomme la tâche qui la reprend.

- **Collections sœurs et stratégie de chargement propre à chaque implémentation** (point 2). R4.3 implémente le chargement des relations : par jointure ou par lot de clés pour `to-one`, par paquets de clés pour `to-many`. R4.5 le vérifie sur ses fixtures, puis X1.4 le mesure. Le DBAL n'a ni relation déclarée ni stratégie de chargement.
- **Suivi des entités après un échec** (point 3). R4.5 vérifie l'état de la session après `clear` ou rollback. X1.4 relève les sessions gérées, et X1.5 exige le retour des compteurs d'entités après la clôture du lot. Le retour du pool, lui, est vérifié.
- **Suppressions et transaction globale** (point 1). R4.4 fixe le contrat de commit du flush : suppressions explicites, issue de commit inconnue qui invalide la session, savepoint dans une transaction extérieure. R4.5 le vérifie sur ses fixtures, à son point 2, avant toute comparaison en X1.4. Les charges actuelles n'insèrent que par paquets.
- **Dernier binaire produit validé** (point 4) → X1.4 : `compare --baseline` le prend pour référence dès qu'il existe. X1.5 documente la ligne de base du premier binaire.
- **Service HTTP de bout en bout, avec le même client et les mêmes DTO** (point 4) → D5. D5.1 crée le service `orm-service` et son contrat. D5.2 porte les lectures bornées, l'export NDJSON et l'essai X1 sur un flux long. Cet essai reprend la comparaison de bout en bout et sépare la latence pure du moteur du coût du transport et de la conversion. X1.4 ne requiert pas D5 : la reprise est donc inscrite dans la note de D5.2.
- **Comparaison PHP optimisée** (point 4) → P1.3, en série distincte : manifeste des comparateurs et parcours PHP à garanties équivalentes.
- **Mesure proprement dite** → X1.4 : build `--release --locked`, répétitions appariées, préchauffage, RSS et p95, écarts de coût entre doctrust et le témoin, retard du worker. Les caches de pages SQLite sous `growth` n'y sont vus qu'à travers le RSS du processus, SQLite embarqué compris (X1.4, point 2). Les durées relevées ici ne sont pas jugées.

Les reprises sont aussi inscrites dans les notes de R4.5, X1.4 et D5.2 de `docs/taches.json`.

### X1.4 Mesurer les ressources et l’endurance

1. Compiler en `--release --locked` pour les mesures. Consigner build, moteurs, ordre des essais, réglages, schéma, index, taille de lot, concurrence, débit, paramètres du transport et choix de pooling. Exécuter dix répétitions indépendantes appariées pour les comparaisons de décision. Alterner l’ordre des variantes avec une graine déterminée. Préchauffer chaque worker avec 100 demandes ou 10 % du nombre demandé si le scénario est plus court. Conserver le démarrage à froid comme mesure séparée.
2. Échantillonner le RSS au minimum chaque seconde et après chaque fin de lot. Sur Linux, relever `/proc/<pid>/status` ou `memory.current` et `memory.peak` d’un groupe de contrôle dédié. Sur Windows, relever `WorkingSet64` et `PeakWorkingSet64` du PID exact. Sur macOS, collecter la mesure résidente avec l’outil système et sa version. Un compteur du tas dans le runtime ou une statistique du pool complètent la mesure du processus. Identifier les processus inclus, notamment le client, le moteur et SQLite embarqué.
3. Enregistrer temps jusqu’à première ligne, p50, p95, débit, pic RSS, trames ou lots en vol, connexions prêtées, sessions gérées, annulations, erreurs et transactions. Pour l’endurance, comparer la médiane des points après nettoyage dans la première fenêtre stable à celle de la dernière fenêtre. Exclure les fenêtres de préchauffage indiquées dans le manifeste. Publier l’évolution sur au moins dix fenêtres régulières.
4. Vérifier que la taille des résultats et l’état SQL attendu sont identiques avant de calculer des écarts. Conserver les résultats bruts de chaque répétition. Pour les ratios de pic RSS et de p95, produire une médiane des ratios appariés et un intervalle de confiance bootstrap à 95 % avec graine déclarée. Si les données sont insuffisantes pour conclure, relever l’incertitude et augmenter les répétitions ou la stabilité de la machine.

Le profil nommé fixe tous les paramètres de la charge. Il est versionné dans `tools/bench/profiles.json`, et aucune option ne le surcharge (tools/bench/README.md § Endurance).

`compare` confronte deux séries de même profil, moteur, graine et nombre de répétitions, dont celle de référence. Deux séries du même binaire donnent le bruit de la machine, à relever avant d’interpréter un écart entre deux binaires (tools/bench/README.md § Comparaison de séries).

```sh
python tools/bench/run.py endurance --profile worker-long --engine sqlite --runs 10 --out artifacts/X1.4/sqlite
python tools/bench/run.py compare --baseline artifacts/X1.4/baseline --candidate artifacts/X1.4/sqlite --out artifacts/X1.5/sqlite
```

Livré par DOCT-31 au niveau DBAL (sous-tâches DOCT-129 à DOCT-133). La story a été limitée au DBAL le 2026-12-24 : les mesures de l'ORM reviennent à X1.4.f (DOCT-134). Les options, les rapports et les codes de sortie sont décrits dans `tools/bench/README.md`, aux § Observation mémoire, Endurance, Comparaison de séries et Campagne.

- **Point 1, build et répétitions** (DOCT-129). `endurance` refuse un build debug. Il rejoue un profil en répétitions appariées, doctrust et le témoin SQLx, dans un ordre équilibré tiré de la graine. `manifest.json` consigne le build, le schéma, les réglages, le transport et le pooling avant le premier run. Le démarrage à froid et le préchauffage sont relevés à part.
- **Point 2, ressources** (DOCT-130). Le lanceur relève la mémoire du processus toutes les 250 ms, et le programme relève la sienne après chaque lot. SQLite, embarqué, est compris dans la mesure ; le serveur PostgreSQL ne l'est pas. Linux et Windows sont couverts.
- **Point 3, indicateurs et endurance** (DOCT-131). Chaque run publie, selon sa charge, son temps jusqu'à la première ligne, ses p50 et p95, son débit, le retard de ses lots, son pic RSS, ses lots en vol, ses connexions prêtées, ses annulations, ses erreurs et ses transactions. Les charges d'au moins dix unités donnent aussi l'évolution du RSS après nettoyage, sur dix fenêtres régulières, préchauffage exclu.
- **Point 4, ratios et comparaison** (DOCT-132). Un ratio n'est calculé que sur une paire aux sorties identiques. Chaque série publie la médiane de ses ratios et son intervalle bootstrap à 95 %. `compare` confronte deux séries.
- **Résultat** (DOCT-133, build release de 046b193, programme d'empreinte `dc9d9d382b73…`, le même dans toutes les séries). Six profils ont été relevés sur SQLite et sur PostgreSQL 18.3, chacun en deux séries de dix répétitions, de graine 1. Les 240 paires publiées sont comparables. Les rapports sont dans `artifacts/X1.4/campagne-133/<moteur>-<profil>-<a, b ou compare>/report.json`, et les runs sont listés dans `docs/taches.json`. Rien n'est jugé ici : les seuils relèvent de X1.5.

  Pic RSS du processus. Les valeurs de doctrust et de SQLx sont les médianes de la série a. Chaque ratio est suivi de son intervalle à 95 % ; sous 1, doctrust consomme moins. La colonne A/A compare doctrust à lui-même et donne le bruit de la machine.

  | Moteur | Profil | doctrust | SQLx | doctrust / SQLx, série a | doctrust / SQLx, série b | A/A doctrust, b / a |
  | --- | --- | --- | --- | --- | --- | --- |
  | SQLite | `worker-long` | 13,0 Mio | 13,3 Mio | 0,991 [0,963 ; 1,000] | 1,005 [0,986 ; 1,019] | 1,005 [0,981 ; 1,024] |
  | SQLite | `slow-consumer` | 7,4 Mio | 7,7 Mio | 0,952 [0,936 ; 0,983] | 0,959 [0,929 ; 0,992] | 0,992 [0,967 ; 1,034] |
  | SQLite | `writes-100k` | 9,6 Mio | 8,5 Mio | 1,143 [0,985 ; 1,185] | 1,180 [1,030 ; 1,212] | 0,994 [0,908 ; 1,152] |
  | SQLite | `reads-fanout-2` | 6,6 Mio | 7,0 Mio | 0,938 [0,886 ; 0,982] | 0,927 [0,895 ; 0,964] | 0,982 [0,944 ; 1,020] |
  | SQLite | `reads-fanout-50` | 8,9 Mio | 9,4 Mio | 0,941 [0,922 ; 0,961] | 0,932 [0,906 ; 0,953] | 0,986 [0,959 ; 1,014] |
  | SQLite | `growth-64k` | 11,1 Mio | 9,3 Mio | 1,179 [1,130 ; 1,207] | 1,157 [1,150 ; 1,208] | 0,995 [0,967 ; 1,045] |
  | PostgreSQL | `worker-long` | 11,2 Mio | 11,4 Mio | 0,989 [0,973 ; 1,000] | 0,978 [0,957 ; 1,000] | 1,000 [0,978 ; 1,011] |
  | PostgreSQL | `slow-consumer` | 5,8 Mio | 5,9 Mio | 0,969 [0,948 ; 1,000] | 1,000 [0,959 ; 1,022] | 1,011 [0,978 ; 1,022] |
  | PostgreSQL | `writes-100k` | 5,1 Mio | 5,1 Mio | 1,000 [0,965 ; 1,024] | 1,000 [0,952 ; 1,012] | 1,000 [0,976 ; 1,012] |
  | PostgreSQL | `reads-fanout-2` | 5,2 Mio | 5,4 Mio | 0,977 [0,953 ; 1,012] | 1,000 [0,977 ; 1,024] | 1,000 [0,976 ; 1,024] |
  | PostgreSQL | `reads-fanout-50` | 5,2 Mio | 5,3 Mio | 0,955 [0,953 ; 1,012] | 0,989 [0,976 ; 1,024] | 1,024 [0,989 ; 1,048] |
  | PostgreSQL | `growth-64k` | 5,6 Mio | 5,4 Mio | 1,047 [1,000 ; 1,057] | 1,012 [0,978 ; 1,048] | 1,011 [0,978 ; 1,023] |

  p95 de la durée d'une unité, lot ou paquet, avec la même lecture. Le retard d'un lot à son départ n'y est pas compté. Les profils `reads`, de trois lectures, n'ont pas de p95.

  | Moteur | Profil | doctrust | SQLx | doctrust / SQLx, série a | doctrust / SQLx, série b | A/A doctrust, b / a |
  | --- | --- | --- | --- | --- | --- | --- |
  | SQLite | `worker-long` | 5,5 ms | 9,4 ms | 0,553 [0,487 ; 0,660] | 0,527 [0,510 ; 0,605] | 0,973 [0,919 ; 1,123] |
  | SQLite | `slow-consumer` | 36,8 ms | 36,8 ms | 1,000 [0,999 ; 1,004] | 1,002 [0,996 ; 1,004] | 1,001 [0,994 ; 1,005] |
  | SQLite | `writes-100k` | 35,7 ms | 36,0 ms | 0,977 [0,917 ; 1,111] | 1,021 [0,924 ; 1,104] | 0,984 [0,894 ; 1,102] |
  | SQLite | `growth-64k` | 75,3 ms | 65,1 ms | 1,216 [0,893 ; 1,269] | 1,140 [0,980 ; 1,292] | 0,936 [0,818 ; 1,112] |
  | PostgreSQL | `worker-long` | 1,6 ms | 1,3 ms | 1,192 [1,159 ; 1,211] | 1,234 [1,165 ; 1,311] | 1,078 [0,986 ; 1,153] |
  | PostgreSQL | `slow-consumer` | 34,7 ms | 34,8 ms | 0,996 [0,995 ; 0,997] | 0,997 [0,996 ; 0,998] | 1,000 [1,000 ; 1,001] |
  | PostgreSQL | `writes-100k` | 68,9 ms | 66,9 ms | 1,034 [1,011 ; 1,080] | 1,023 [0,990 ; 1,059] | 0,993 [0,950 ; 1,031] |
  | PostgreSQL | `growth-64k` | 69,6 ms | 69,8 ms | 0,979 [0,943 ; 1,066] | 0,988 [0,979 ; 1,020] | 1,038 [0,985 ; 1,070] |

  Pour ces deux mesures, un écart n'est retenu que si les intervalles des deux séries excluent 1 du même côté :
  - p95 de `worker-long` : sous SQLite, 45 à 47 % de moins que SQLx ; sous PostgreSQL, 19 à 23 % de plus, soit 0,25 à 0,35 ms, à p50 égal ;
  - pic RSS de `growth-64k` sous SQLite : 16 à 18 % de plus, soit 1,6 à 1,7 Mio ;
  - pic RSS de `slow-consumer`, `reads-fanout-2` et `reads-fanout-50` sous SQLite : 4 à 7 % de moins, soit moins de 1 Mio ;
  - p95 de `slow-consumer` sous PostgreSQL : 0,3 à 0,4 % de moins, sans portée pratique.

  Les autres écarts de ces deux mesures ne sont pas établis. Certains penchent pourtant contre doctrust, de plus de 1 %, dans les deux séries :
  - sous SQLite, le pic RSS de `writes-100k` (1,143 et 1,180) et le p95 de `growth-64k` (1,216 et 1,140) ;
  - sous PostgreSQL, le pic RSS de `growth-64k` (1,047 et 1,012) et le p95 de `writes-100k` (1,034 et 1,023).

  Le p50, le débit et la première ligne ne font pas partie de la statistique annoncée par le manifeste. Lus avec la même règle, ils montrent aussi un coût de doctrust :
  - `growth-64k` sous SQLite : p50 plus haut de 18 à 19 %, débit plus bas de 11 à 14 % ;
  - `writes-100k` : sous SQLite, p50 plus haut de 5 % et débit plus bas de 2 à 4 % ; sous PostgreSQL, environ 2,5 % pour chacun ;
  - `reads-fanout-50` sous SQLite : débit plus bas de 11 à 13 %.

  Et des écarts en sa faveur :
  - `reads-fanout-2` sous PostgreSQL : débit plus haut de 38 à 47 % ;
  - `worker-long` sous SQLite : p50 plus bas de 2 à 3 % ;
  - première ligne : plus tôt de 5 à 69 %, partout où un écart est retenu.

  Débit et retard de `worker-long`, pour 500 lots par seconde demandés pendant 60 s : médiane des dix répétitions, puis minimum et maximum.

  | Moteur | Pilote | Lots par seconde, série a | Lots par seconde, série b | Retard médian en ms, série a | Retard médian en ms, série b |
  | --- | --- | --- | --- | --- | --- |
  | SQLite | doctrust | 495,9 [439,9 ; 499,8] | 499,1 [476,7 ; 499,7] | 225,2 [7,5 ; 4 516,6] | 41,6 [19,0 ; 3 368,5] |
  | SQLite | SQLx | 487,1 [405,9 ; 497,9] | 489,9 [486,1 ; 493,0] | 1 070,6 [582,6 ; 8 617,1] | 996,2 [747,8 ; 1 314,5] |
  | PostgreSQL | doctrust | 499,9 [499,9 ; 499,9] | 499,9 [499,9 ; 499,9] | 0,8 [0,6 ; 1,2] | 0,9 [0,5 ; 1,5] |
  | PostgreSQL | SQLx | 500,0 [499,9 ; 500,0] | 500,0 [499,9 ; 500,0] | 1,0 [0,5 ; 1,4] | 1,2 [0,7 ; 1,5] |

  X1.3 avait relevé ce débit en build debug, où doctrust ne le tenait sur aucun des deux moteurs. En release, il le tient sous PostgreSQL. Sous SQLite, il le tient presque, mais des répétitions prennent plusieurs secondes de retard, avec les deux pilotes.

  RSS après nettoyage de `worker-long`, en Mio, sur les dix fenêtres de la série a (médiane des répétitions).

  | Moteur | Pilote | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
  | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
  | SQLite | doctrust | 12,7 | 12,8 | 12,8 | 12,9 | 12,9 | 12,9 | 12,9 | 13,0 | 13,0 | 13,0 |
  | SQLite | SQLx | 13,2 | 13,2 | 13,2 | 13,2 | 13,2 | 13,2 | 13,3 | 13,3 | 13,3 | 13,3 |
  | PostgreSQL | doctrust | 11,1 | 11,1 | 11,1 | 11,1 | 11,1 | 11,1 | 11,1 | 11,2 | 11,2 | 11,2 |
  | PostgreSQL | SQLx | 11,2 | 11,3 | 11,3 | 11,4 | 11,4 | 11,4 | 11,4 | 11,4 | 11,4 | 11,4 |

  Entre la première fenêtre et la dernière, sur les 20 répétitions des deux séries :
  - sous SQLite, doctrust monte à chaque fois, de 0,12 à 0,63 Mio ; SQLx monte 10 fois, de 0,38 Mio au plus ;
  - sous PostgreSQL, doctrust monte 14 fois et SQLx 13 fois, de 0,50 Mio au plus.

  Une minute d'essai ne dit pas si cette hausse se stabilise.

- **Limites.**
  - La campagne a tourné sur un poste de développement (WSL2, AMD Ryzen 7 5800H), pas sur une machine réservée. Une autre session de travail y a construit des images et lancé des conteneurs et des scripts pendant au moins cinq séries publiées. Les durées ne valent que pour ce poste.
  - La graine 1 tire un ordre en deux blocs : cinq répétitions commencent par SQLx, puis cinq par doctrust. L'équilibre est respecté, mais un effet d'ordre ne s'y distingue pas d'une dérive de la machine. Les écarts retenus vont dans le même sens dans les deux blocs.
  - Le p95 d'un lot ne compte pas son retard au départ. Retard compris, aucun des deux écarts de p95 de `worker-long` n'est retenu : 0,576 [0,217 ; 1,229] et 0,512 [0,373 ; 1,064] sous SQLite, 1,085 [1,044 ; 1,184] et 1,046 [0,958 ; 1,196] sous PostgreSQL.
  - `growth-64k` n'a que neuf paquets après le démarrage à froid : son p95 est le plus lent des neuf.
  - Une répétition de `worker-long` sous PostgreSQL a été écartée : le lanceur est resté 2,6 s sans relever la mémoire, pour une limite d'une seconde. Le programme mesuré, lui, n'a pas été suspendu. Des calculs de contrôle tournaient à ce moment sur la machine, sans que le lien soit établi. La série a est donc la série rejouée, `postgres-worker-long-a-rejouee`.
  - Des commandes de contrôle ont aussi tourné pendant quatre séries SQLite. Leurs trois profils (`reads-fanout-50`, `growth-64k`, `writes-100k`) ont été rejoués en entier. Le critère était l'horaire de ces commandes, mais la décision a été prise après une première lecture des résultats, et la machine n'était pas plus calme pendant la reprise. Une seule conclusion a changé : le p95 de `growth-64k`, retenu dans les séries remplacées (1,170 et 1,162), ne l'est plus. Ses médianes restent du même ordre ; ce sont ses intervalles qui se sont élargis. Les séries remplacées sont gardées sous les noms `*-perturbee`.
- **CI.** Le job `conformance (sqlite)` construit le programme de charge en release et rejoue un essai court, `endurance --profile smoke --runs 2`, par l'enregistreur de preuves. Il contrôle la commande, sans en faire une mesure. `tools/ci/tests/workflow_test.sh` contrôle ces étapes.

**Reporté.** Chaque partie nomme la tâche qui la reprend.

- **Lectures relationnelles, sessions gérées, suppressions et transaction globale** (points 1 et 3) → X1.4.f (DOCT-134), une fois R4.5 livrée. Le DBAL n'a ni relation déclarée, ni session.
- **Seuils, budget p95 et ligne de base** → X1.5, sur une machine réservée. À prévoir :
  - une graine à l'ordre mieux alterné, donc une référence rejouée, car `compare` exige la même graine ;
  - plus de répétitions pour les écarts non établis ;
  - le choix du p95 d'un lot, avec ou sans son retard au départ ;
  - un essai plus long, pour savoir si la hausse du RSS sous SQLite se stabilise.
- **Trames en vol** (point 3) → D5.2, dont l'essai X1 sur un flux long relève les octets en vol et le pic mémoire du service HTTP. Le DBAL n'a que des lots en vol.
- **Comparaison PHP optimisée** → P1.3, comme en X1.3.
- **macOS et campagne sous Windows** (point 2) → D6.2. Le relevé mémoire reste à écrire pour macOS, où `load --observe` rend 3. Sous Windows, la CI teste le relevé, mais aucune série n'y a été jouée.

Les reprises sont aussi inscrites dans les notes de X1.5 et D6.2 de `docs/taches.json`.

### X1.5 Figer les seuils et publier la décision

1. **Fonctionnel.** Aucun cas obligatoire ignoré sur les moteurs annoncés, aucune divergence par rapport aux attentes, aucune modification persistée après un rollback exigé. Après clôture du lot, les compteurs d’entités et de curseurs concernés reviennent au niveau attendu. Après une erreur, la connexion est saine ou écartée, et une nouvelle connexion peut travailler.
2. **Bornes initiales proposées.** Débit et charge fixes, quatre opérations simultanées, file applicative initiale d’au plus deux lots en cours par flux, taille maximale initiale de 1 Mio sérialisé par lot. Pour la recette de service locale sans base externe dans le même processus, commencer par un plafond RSS total de 128 Mio en scénario worker long. Pour SQLite en mémoire, suivre séparément le volume vivant de la base. Pour les scénarios à taille de stockage stable, proposer une hausse de RSS après clôture entre fenêtres au plus égale au plus grand de 8 Mio et 5 % de la médiane de référence.
3. **Non-régression.** Pour une version ultérieure et une référence produit équivalente, proposer une borne supérieure de l’intervalle à 95 % du ratio de pic RSS au plus égale à 1,10. Fixer un budget p95 séparé pour éviter de masquer une dégradation de latence. Pour annoncer un gain mémoire d’au moins 20 %, cette borne doit être au plus égale à 0,80 dans le scénario nommé. Avec le premier binaire, documenter la ligne de base et ses bornes. Un témoin PHP facultatif aide à quantifier un écart sur un parcours strictement équivalent.
4. Lancer les contrôles rapides dans les changements ordinaires. Exécuter les essais longs sur machines réservées avant une livraison ou une décision de performance. Un dépassement devient une tâche avec scénario, preuve brute, part mesurée du transport, du pilote ou de l’ORM et action vérifiable. Inclure les scénarios d’annulation et les résultats des deux moteurs dans le rapport de décision.

**Livrables X1.** Fixtures et attentes versionnées, lanceur, rapports machine, lectures SQL et événements, mesures brutes de ressources, version des seuils, limites interprétables et décision par scénario. [Manuel PostgreSQL sur l’isolation](https://www.postgresql.org/docs/18/transaction-iso.html) · [Transactions SQLite](https://www.sqlite.org/lang_transaction.html)
