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

`tools/fixtures/validate.py`, en Python standard, valide le corpus avant toute exécution. Il contrôle les schémas, les valeurs canoniques, la cohérence des cas, la couverture et les données synthétiques, et charge les jeux dans SQLite. Il tourne via `sh tools/fixtures/validate.sh`. Ses tests sont dans `tools/fixtures/tests/` et la CI les rejoue sous Linux et Windows.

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

- **Lanceur.** `tools/bench/run.py contract`, en Python standard (3.11 ou plus), lit au fil de l'eau le JSONL typé du programme sous test (format v1). Il classe chaque trace : complète, invalide, tronquée, trop longue, hors délai, tuée, en échec ou partielle. Il la compare ensuite aux attentes du cas et garde le premier écart utile, avec des extraits bornés et dont les secrets sont masqués. `endurance` et `compare` rendent 4 jusqu'à X1.4.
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

### X1.4 Mesurer les ressources et l’endurance

1. Compiler en `--release --locked` pour les mesures. Consigner build, moteurs, ordre des essais, réglages, schéma, index, taille de lot, concurrence, débit, paramètres du transport et choix de pooling. Exécuter dix répétitions indépendantes appariées pour les comparaisons de décision. Alterner l’ordre des variantes avec une graine déterminée. Préchauffer chaque worker avec 100 demandes ou 10 % du nombre demandé si le scénario est plus court. Conserver le démarrage à froid comme mesure séparée.
2. Échantillonner le RSS au minimum chaque seconde et après chaque fin de lot. Sur Linux, relever `/proc/<pid>/status` ou `memory.current` et `memory.peak` d’un groupe de contrôle dédié. Sur Windows, relever `WorkingSet64` et `PeakWorkingSet64` du PID exact. Sur macOS, collecter la mesure résidente avec l’outil système et sa version. Un compteur du tas dans le runtime ou une statistique du pool complètent la mesure du processus. Identifier les processus inclus, notamment le client, le moteur et SQLite embarqué.
3. Enregistrer temps jusqu’à première ligne, p50, p95, débit, pic RSS, trames ou lots en vol, connexions prêtées, sessions gérées, annulations, erreurs et transactions. Pour l’endurance, comparer la médiane des points après nettoyage dans la première fenêtre stable à celle de la dernière fenêtre. Exclure les fenêtres de préchauffage indiquées dans le manifeste. Publier l’évolution sur au moins dix fenêtres régulières.
4. Vérifier que la taille des résultats et l’état SQL attendu sont identiques avant de calculer des écarts. Conserver les résultats bruts de chaque répétition. Pour les ratios de pic RSS et de p95, produire une médiane des ratios appariés et un intervalle de confiance bootstrap à 95 % avec graine déclarée. Si les données sont insuffisantes pour conclure, relever l’incertitude et augmenter les répétitions ou la stabilité de la machine.

```sh
python tools/bench/run.py endurance --profile worker-long --engine sqlite --rows 100000 --batch-size 500 --runs 10 --out artifacts/X1.4/sqlite
python tools/bench/run.py compare --baseline artifacts/X1.4/baseline --candidate artifacts/X1.4/sqlite --out artifacts/X1.5/sqlite
```

### X1.5 Figer les seuils et publier la décision

1. **Fonctionnel.** Aucun cas obligatoire ignoré sur les moteurs annoncés, aucune divergence par rapport aux attentes, aucune modification persistée après un rollback exigé. Après clôture du lot, les compteurs d’entités et de curseurs concernés reviennent au niveau attendu. Après une erreur, la connexion est saine ou écartée, et une nouvelle connexion peut travailler.
2. **Bornes initiales proposées.** Débit et charge fixes, quatre opérations simultanées, file applicative initiale d’au plus deux lots en cours par flux, taille maximale initiale de 1 Mio sérialisé par lot. Pour la recette de service locale sans base externe dans le même processus, commencer par un plafond RSS total de 128 Mio en scénario worker long. Pour SQLite en mémoire, suivre séparément le volume vivant de la base. Pour les scénarios à taille de stockage stable, proposer une hausse de RSS après clôture entre fenêtres au plus égale au plus grand de 8 Mio et 5 % de la médiane de référence.
3. **Non-régression.** Pour une version ultérieure et une référence produit équivalente, proposer une borne supérieure de l’intervalle à 95 % du ratio de pic RSS au plus égale à 1,10. Fixer un budget p95 séparé pour éviter de masquer une dégradation de latence. Pour annoncer un gain mémoire d’au moins 20 %, cette borne doit être au plus égale à 0,80 dans le scénario nommé. Avec le premier binaire, documenter la ligne de base et ses bornes. Un témoin PHP facultatif aide à quantifier un écart sur un parcours strictement équivalent.
4. Lancer les contrôles rapides dans les changements ordinaires. Exécuter les essais longs sur machines réservées avant une livraison ou une décision de performance. Un dépassement devient une tâche avec scénario, preuve brute, part mesurée du transport, du pilote ou de l’ORM et action vérifiable. Inclure les scénarios d’annulation et les résultats des deux moteurs dans le rapport de décision.

**Livrables X1.** Fixtures et attentes versionnées, lanceur, rapports machine, lectures SQL et événements, mesures brutes de ressources, version des seuils, limites interprétables et décision par scénario. [Manuel PostgreSQL sur l’isolation](https://www.postgresql.org/docs/18/transaction-iso.html) · [Transactions SQLite](https://www.sqlite.org/lang_transaction.html)
