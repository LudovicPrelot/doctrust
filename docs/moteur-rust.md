# Développement du moteur Rust

Le checkout WSL contient déjà le paquet Cargo racine `doctrust` et `IdentityMap` dans `src/lib.rs`; ces fichiers locaux sont à préserver. Le paquet racine porte le nom du dépôt, `doctrust` ; cette décision (DOCT-55) remplace le nom provisoire `orm-core`. L’inventaire et les règles de chemins de [K1](compatibilite-php.md) s’appliquent aux composants portés. R2 ouvre le workspace selon cette décision. R2, R3 et R4 ajoutent `crates/dbal`, `crates/driver-sqlite`, `crates/driver-postgres` et `crates/orm`. `crates/orm` consomme l’API publique du paquet qui porte l’identité. Les pilotes dépendent du DBAL. Conserver un `Cargo.lock` à la racine. Pour chaque lot, relever les fichiers portés, les fonctionnalités couvertes, la version du moteur SQL et la commande de vérification.

L’ordre d’implémentation est **R2 → R3 → R4**. R2 fige le contrat utilisé par les adaptateurs de R3. R4 s’appuie sur les deux adaptateurs et leurs tests. **X1 démarre en parallèle de R2** avec les fixtures et les attentes définies par le produit. Il enregistre les résultats Rust au fil des étapes. `P1` peut fournir une comparaison externe pour les scénarios compatibles. SQLite et PostgreSQL constituent la matrice du premier livrable. La fédération et les autres pilotes ont leurs propres périmètres.

## R2 — Contrats de la couche d’accès aux données

### R2.1 — Figer le modèle des valeurs

Créer `crates/dbal/src/lib.rs`, `value.rs`, `row.rs` et `error.rs` dans `orm-dbal`. Exporter les types publics depuis `lib.rs`. Définir les valeurs de départ pour booléens, entiers signés de 64 bits, flottants, texte UTF-8 et octets. Représenter la nullité explicitement et porter le type attendu par chaque paramètre, y compris pour un `NULL` que PostgreSQL ne peut inférer. Structurer une ligne par position avec ses métadonnées de colonnes pour éviter d’écraser deux alias identiques. Une lecture par nom ambigu produit une erreur. La projection ORM fournit ses propres alias uniques.

Définir une matrice de conversions par pilote. Les booléens SQLite utilisent les entiers `0` et `1` selon le type attendu par le mapping. Les conversions rejetées distinguent incompatibilité de type, dépassement et valeur mal formée. Introduire les décimaux exacts, dates et UUID lorsque leur représentation et leur aller-retour sont spécifiés par pilote. Prévoir des tests d’exactitude avant toute prise en charge d’un montant monétaire. La précision, l’échelle et le fuseau font partie du contrat du type concerné.

Le contrat d’une valeur exacte porte sur le décodage et la comparaison. Pour les décimaux, choisir et tester une représentation décimale textuelle explicite sur SQLite et un `NUMERIC` borné par la précision et l’échelle sur PostgreSQL. Vérifier des montants négatifs, l’échelle, les limites et un cas de dépassement. La représentation choisie sur SQLite a besoin de règles de tri et d’agrégation testées avant d’exposer ces opérations. Un type absent de la matrice des capacités produit une erreur structurée avant exécution. Pour les flottants, fixer le traitement de `NaN`, de l’infini et de `-0` avant l’intégration JSON.

`value.rs`, `row.rs` et `error.rs` ne sont le miroir d’aucune source Doctrine. Livré par DOCT-79 : chacun est déclaré dans la section `project_files` de `contracts/compat/php/file-map.json`, avec sa raison. `tools/compat/check-map.py` n’admet que les fichiers ainsi déclarés, présents à la casse près, en snake_case sous `crates/<paquet>/src/` et sans collision de casse avec une cible miroir.

Livré par DOCT-80 à DOCT-84 dans `crates/dbal` : `value.rs` (`Value`, `ValueType`, `NULL` typé), `row.rs` (lecture par position, nom ambigu en erreur), `error.rs` (catégories `TypeMismatch`, `Overflow`, `Malformed`, `Unsupported`), `conversion.rs` (`bind`, `decode`, `supports`, `natively_ordered`) et `decimal.rs` (décimal exact `i128`, précision ≤ 38). La matrice des conversions est versionnée dans `contracts/dbal/conversions.json` et recalculée depuis le code par `crates/dbal/tests/conversion_matrix.rs`. Sur SQLite, un booléen est stocké en `0`/`1`, `NaN` est refusé, `-0` devient `+0` et un décimal est un texte à échelle fixe dont le tri n’est pas exposé. Dates et UUID restent hors matrice et sont rejetés avant exécution.

### R2.2 — Définir les opérations et le flux de résultats

Créer `crates/dbal/src/Connection.rs`, `Statement.rs` et `Result.rs` pour leurs pendants Doctrine. Choisir une API asynchrone unique pour l’acquisition des connexions, l’exécution et la lecture. Elle permet au client PostgreSQL de céder la main pendant les entrées-sorties et donne aux deux pilotes le même contrat de durée de vie. Le moteur SQLite reste soumis à sa concurrence propre. L’adaptateur PHP synchrone de K1 contrôle son environnement d’exécution et suit les signatures PHP.

- `connect` ou `acquire` livre une session logique exclusive. Chaque session expose `execute` pour obtenir les lignes affectées et `query` pour obtenir un flux. Le trait du pilote n’expose aucun type SQLx. Les adaptateurs concrétisent les opérations au moment de la compilation. L’effacement de type peut se limiter à la frontière du flux si les lifetimes le demandent.
- Une requête transporte un SQL de dialecte connu, des paramètres ordonnés typés et, quand nécessaire, un schéma attendu. Chaque adaptateur lie les paramètres via son pilote. Le générateur ORM de R4 traite les identifiants séparément via ses métadonnées et le dialecte. Un `DEFAULT` d’insertion passe par une syntaxe SQL autorisée ou l’omission de la colonne. Lier `NULL` demande une valeur nulle explicite.
- Le flux emprunte la session mutable jusqu’à sa libération. Le consommateur déclenche la lecture par `next().await`. L’adaptateur fixe une limite à son éventuelle file intermédiaire et réagit à l’abandon du consommateur. Documenter la taille effectivement contrôlée par le moteur ainsi que les tampons propres au pilote. La lecture complète exige une opération explicite dont l’appelant fixe la borne.
- Un flux peut produire des lignes puis échouer. Un résultat intégral ne devient exploitable qu’une fois le flux terminé avec succès. L’appelant qui traite les lignes progressivement définit la reprise de son traitement en aval. Une erreur de flux est terminale pour ce flux.
- Prévoir dès ce stade un délai d’acquisition et une limite de durée d’exécution compatibles avec l’annulation du pilote. Après abandon ou dépassement du délai, la session est remise en état ou la connexion est écartée. Tester l’effet sur le prochain emprunteur du pool.

Livré par DOCT-85 à DOCT-88 dans `crates/dbal`. Les miroirs `Query.rs`, `Statement.rs`, `Connection.rs`, `Result.rs`, `Driver/Connection.rs` et `Driver/Result.rs` gardent les noms Doctrine (`executeStatement`, `executeQuery`, `fetchNumeric`, `fetchAllNumeric`). L’API est asynchrone, sans dépendance ni type tiers, et le flux emprunte la session (doctest `compile_fail`). Le dialecte s’appelle `Platform`. `fetchAllNumeric` exige une borne et ne livre les lignes qu’après la fin réussie du flux. `pool.rs` (fichier propre) borne le pool et applique le délai d’acquisition et la limite d’exécution de la `Query` par une course avec un minuteur injecté. Une opération abandonnée ou un flux non terminé impose une remise en état (`Recover::reset`) avant le prochain emprunt ; si elle échoue, la connexion est écartée et remplacée. La limite couvre l’ouverture d’un flux, pas chaque lecture : l’abandon d’un flux lent passe par la remise en état.

### R2.3 — Fixer le propriétaire des transactions et la remontée des erreurs

Créer `crates/dbal/src/transaction.rs`. Une transaction possède son emprunt exclusif sur la même connexion physique depuis `begin` jusqu’à `commit` ou `rollback`. Imposer la fermeture du flux actif avant la finalisation et modéliser les unités imbriquées comme des savepoints de la transaction ouverte. Un savepoint terminé avec succès garde ses écritures sous le contrôle de la transaction extérieure. Son rollback annule ses propres écritures et préserve l’état antérieur de la transaction. Rejeter une finalisation hors ordre. [Contrat de transaction SQLx](https://docs.rs/sqlx/latest/sqlx/struct.Transaction.html) · [Transactions SQLite](https://www.sqlite.org/lang_transaction.html)

Les chemins d’erreur appellent explicitement `rollback` et attendent sa réponse. La garde de durée de vie couvre abandon de future ou fermeture anticipée. Le pool ne réutilise la connexion qu’une fois son état vérifié. Conserver dans `DbError` l’opération, une catégorie portable, le code moteur et la chaîne des causes. Garder les erreurs de requête et de nettoyage accessibles ensemble. Les identifiants d’accès et valeurs liées restent hors des logs courants.

Distinguer **annulé avec certitude**, **validé** et **issue inconnue** quand la connexion tombe pendant `commit`. Une issue inconnue invalide la session et permet à l’appelant de vérifier l’état dans une nouvelle connexion. Identifier les erreurs transitoires sans relance implicite d’une écriture. Un retry documenté porte sur une transaction entière dont l’échec est établi et dont les effets externes sont rejouables. PostgreSQL peut demander ce retry au niveau d’isolation `SERIALIZABLE`. [Isolation PostgreSQL](https://www.postgresql.org/docs/18/transaction-iso.html)

Livré par DOCT-89 à DOCT-93 dans `crates/dbal`. `transaction.rs` (fichier propre) emprunte la session de `BEGIN` à `COMMIT` ou `ROLLBACK`. Le flux ouvert emprunte la transaction et une unité imbriquée (`savepoint`, `SAVEPOINT spN`) emprunte l’unité englobante : finaliser avec un flux ou un savepoint ouvert ne compile pas (doctests `compile_fail`). Un savepoint lâché sans finalisation interdit le `commit` de l’unité englobante (`TransactionState`) mais pas son `rollback`. Une transaction lâchée signale sa session (`Recover::invalidate`) ; le pool l’annule par `Recover::reset` avant tout nouvel emprunt, ou l’écarte. `rollback_after` attend le rollback d’un chemin d’erreur et joint son échec à l’erreur d’origine. `DbError` porte l’opération, la catégorie portable, le code moteur, la chaîne des causes, l’erreur de nettoyage et l’issue d’un `COMMIT` en échec : `RolledBack` si le moteur l’a refusé, `Unknown` si la connexion est perdue (session invalidée, nouvelle connexion pour vérifier). Seuls `SerializationFailure` et `Deadlock` sont transitoires ; rien n’est relancé implicitement. Les instructions de transaction sont communes à SQLite et PostgreSQL.

**Catalogue des messages.** Livré par DOCT-99 dans `crates/dbal/src/message.rs` (fichier propre).

- **Le catalogue.** Tout texte d’erreur du DBAL et des pilotes vient de `ErrorMessage`, un enum à variantes sans données, équivalent d’un enum PHP adossé à une chaîne. Chaque cas déclare, en une ligne de la macro `catalogue!` :
  - une clé stable `dbal.<domaine>.<cas>`, destinée aussi à la façade PHP ;
  - un gabarit en français, à marqueurs `%s` remplacés dans l’ordre par les paramètres (`%%` produit un `%`) ;
  - son arité.

  Les tests vérifient l’unicité et le format des clés, et que le nombre de `%s` de chaque gabarit égale son arité.
- **Les paramètres.** Ce sont des identifiants : opération, catégorie, moteur, code, contrainte, position, nom de colonne ou de type. Jamais une valeur liée, un fragment de SQL ni un message du moteur.
- **Les libellés.** `Operation`, `DbErrorKind` et les catégories de conversion s’affichent par leur libellé français (« validation de la transaction », « connexion perdue »), jamais par leur nom Debug.
- **Le choix du message.** `DbError::message()` est la seule décision de wording. Elle retient le premier cas ciblé qui s’applique :
  1. issue du commit inconnue, avec sa catégorie réelle et l’action « vérifier l’état depuis une nouvelle connexion » ;
  2. catégorie transitoire (« la transaction entière peut être rejouée ») ;
  3. commit refusé par une contrainte nommée (contrainte différée), puis tout autre commit refusé ;
  4. base SQLite verrouillée, y compris à l’ouverture ;
  5. délai d’acquisition sans cause moteur (pool saturé ou connexion trop lente) ;
  6. contrainte nommée (un nom vide n’en est pas une).

  À défaut, elle retient le générique `%s : %s` (opération, catégorie). Le code moteur et l’échec du nettoyage s’ajoutent en suffixe. `DbError::describe()` rend le message avec ses paramètres ; un libellé y reste une clé (`Param::Label`), pour une traduction par la façade. Les fragments qui suivent un message principal (code, nettoyage, détail de la cause, type reçu) et leur ordre sont documentés dans `message.rs`.
- **La cause moteur.** Elle est une `EngineFault` commune au DBAL : moteur, famille, code (SQLSTATE ou code SQLite) et contrainte. Les pilotes la construisent et n’ont plus aucun texte propre.

### R2.4 — Écrire le contrat exécutable sans serveur

Créer `crates/dbal/tests/dbal_contract.rs` et `crates/dbal/tests/support/fake.rs`. Ranger les scénarios réutilisés par R3 dans `tests/contracts/dbal.rs` à la racine du workspace. Le faux pilote étroit permet de simuler successivement une lecture lente, une erreur après plusieurs lignes, une interruption de consommateur, un échec SQL suivi d’un rollback et un commit d’issue inconnue. Vérifier également l’accès à une colonne par index, les noms ambigus, les `NULL` typés, les entiers aux bornes et la différence entre résultat vide et ligne dont les champs sont nuls.

**Fini.** `cargo test --locked -p doctrust -p orm-dbal` valide la carte d’identité et le contrat R2 sans serveur SQL. Les tests précisent le propriétaire de la connexion, la fin de vie du flux et la chaîne d’erreurs lisible par l’appelant. Les types des deux pilotes sont confinés à leurs adaptateurs.

Livré par DOCT-20. Le paquet s’appelle `doctrust-dbal` (décision DOCT-55) : la commande devient `cargo test --locked -p doctrust -p doctrust-dbal`. `tests/contracts/dbal.rs` définit le trait `Engine` (connecteur sur une base isolée qui porte `ledger_entry(id, label)` du jeu `ledger-v1`, minuteur, exécuteur, flux de faute, coupure au `COMMIT`, compteur de connexions) et treize scénarios génériques, déclarés en tests par la macro `dbal_contract!`. Les placeholders suivent le dialecte (`?` pour SQLite, `$n` pour PostgreSQL). `crates/dbal/tests/dbal_contract.rs` les exécute sur le faux pilote pour les deux dialectes. Le faux pilote porte une table partagée par les connexions d’un connecteur, où seules les écritures validées entrent. Il interprète uniquement le SQL du contrat et vérifie l’unicité de la clé. Un test de mutation (`ROLLBACK` sans effet) fait échouer les scénarios de rollback. R3 fournit `Engine` pour SQLite et PostgreSQL et appelle la même macro. Le schéma de `ledger_entry` est celui du jeu `ledger-v1` versionné par X1.1 (`contracts/fixtures/datasets/ledger-v1.json`).

## R3 — Adaptateurs SQLite et PostgreSQL

### R3.1 — Brancher deux pilotes réels

Créer `crates/driver-sqlite` et `crates/driver-postgres`, nommées `orm-driver-sqlite` et `orm-driver-postgres`. Préserver les chemins des pilotes portés, par exemple `src/Driver/SQLite3/Driver.rs` et `src/Driver/PgSQL/Driver.rs`. Conserver `lib.rs` et les auxiliaires de conversion propres au projet selon les besoins. Réutiliser SQLx avec les seules fonctionnalités nécessaires à chaque adaptateur. Épingler la version retenue dans le verrou et vérifier `acquire → bind → stream → rollback` d’abord en SQLite puis en PostgreSQL. Vérifier la version Rust minimale, la configuration TLS et le chemin de compilation Windows. Les conversions passent par R2. [Exécution et lecture en flux SQLx](https://docs.rs/sqlx/latest/sqlx/trait.Executor.html)

Pour SQLite, démarrer avec une connexion en mémoire pour les tests élémentaires et un fichier temporaire pour les tests à plusieurs connexions. Activer les contraintes de clés étrangères par connexion. Tester explicitement l’attente liée à un écrivain concurrent. Pour PostgreSQL, utiliser une instance de test isolée avec DSN injecté et rôles de test, configurer les délais du pool et vérifier le comportement sous isolation par défaut. Les paramètres sensibles sont fournis par l’environnement de test. [Écrivains et transactions SQLite](https://www.sqlite.org/lang_transaction.html) · [Contraintes SQLite](https://www.sqlite.org/foreignkeys.html)

Livré par DOCT-21 (sous-tâches DOCT-94 à DOCT-97). Les paquets s’appellent `doctrust-driver-sqlite` et `doctrust-driver-postgres` (convention DOCT-55). Leurs miroirs `src/Driver/SQLite3/{Driver,Connection,Result}.rs` et `src/Driver/PgSQL/{Driver,Connection,Result}.rs` sont déclarés dans `contracts/compat/php/file-map.json` grâce à la clé `driver_crates`, qui étend K1.2. Les fichiers propres sont `bind.rs`, `decode.rs`, `error.rs` et `timer.rs` (`TokioTimer`). SQLx est épinglé en `=0.9.1`, sans ses fonctionnalités par défaut : seules `runtime-tokio` et `sqlite` ou `postgres` sont activées. Le verrou fige `libsqlite3-sys` 0.40.0, qui embarque SQLite 3.54.1, et Tokio 1.54.1.

- **Connexion.** `Driver` implémente `pool::Connector` : délai de connexion via `tokio::time::timeout`, compteur `opened()`.
- **Session.** `Connection` implémente `Driver::Connection` et `pool::Recover`. Elle suit l’état de transaction (`Closed`, `Open`, `Unknown`) d’après les instructions de contrôle envoyées par `transaction.rs`. L’état passe à `Unknown` dans trois cas :
  - pendant l’attente de toute instruction de contrôle, pour qu’un futur lâché (délai, `select!`) laisse la session à remettre en état ;
  - après l’échec d’un `COMMIT` ou d’un `ROLLBACK` ;
  - pour toute autre forme de contrôle : `START TRANSACTION`, `COMMIT AND CHAIN`, `ROLLBACK WORK TO`, plusieurs instructions, savepoint hors transaction.

  `reset` intervient dès que la session est sale ou que l’état suivi n’est pas `Closed`, et finit par `ping`. La journalisation du SQL par SQLx est coupée (`disable_statement_logging`).
  - **SQLite (DOCT-100).** L’état lu au moteur prime sur l’état suivi : `reset` lit `sqlite3_get_autocommit` sous `SqliteConnection::lock_handle()`. Le verrou passe par la file du worker, donc après les instructions déjà envoyées. En autocommit, aucun `ROLLBACK`. En transaction, `ROLLBACK` strict puis nouvelle lecture ; si la transaction survit, `reset` échoue (`TransactionState`) et le pool écarte la session. Cette garde n’est couverte par aucun test : la provoquer suppose un moteur fautif. Si l’état ne peut être lu, `reset` revient au `ROLLBACK` qui tolère `SQLITE_ERROR` (pas de transaction). En SQLx 0.9.1, ce cas ne survient que si le worker est arrêté : le `ROLLBACK` échoue alors aussi et la session est écartée.
  - **PostgreSQL.** `ROLLBACK` systématique, qu’un état hors transaction réduit à un avertissement. SQLx 0.9.1 n’expose pas l’état de transaction du message `ReadyForQuery` (`PgConnection::in_transaction` est `pub(crate)`), et `Connection::is_in_transaction` ne compte que les transactions ouvertes par SQLx. Une contribution en amont qui rendrait cet état public permettrait la même lecture qu’en SQLite ; le projet n’en dépend pas.
  - **Menaces (SDD).** Un seul bloc `unsafe`, dans `SQLite3/Connection.rs` : un appel FFI en lecture seule, verrou du handle tenu, commenté `SAFETY`. `libsqlite3-sys` est une dépendance directe épinglée en `=0.40.0`, la version liée par `sqlx-sqlite` 0.9.1 : le type `sqlite3` de `as_raw_handle` (hors semver chez SQLx) est le même et un seul SQLite est lié. Une montée de SQLx qui change cette version échoue à la résolution du verrou au lieu de lier deux SQLite.
- **Délais.** Le `time_limit` d’un bail n’abandonne que le futur côté client : la requête continue côté moteur (ni `sqlite3_interrupt`, ni `CancelRequest`, ni `statement_timeout`), garde ses verrous, et le `ping` de la remise en état l’attend. L’annulation côté serveur est reportée à R3.3.
- **Résultat.** `Result` emprunte la connexion pendant le flux SQLx et marque la session au drop si le flux n’est pas épuisé. Une erreur du flux est terminale. `buffer_capacity` vaut 32 lignes en SQLite (taille du canal du worker, fixée explicitement) et 1 en PostgreSQL (lecture ligne à ligne sur la socket).
- **Erreurs.** La cause d’une erreur moteur est l’`EngineFault` commune du DBAL (moteur, famille, code étendu SQLite ou SQLSTATE, contrainte en PostgreSQL ; DOCT-99), sans message ni détail du moteur : aucune valeur liée n’apparaît dans `Display` ni `Debug`.
- **SQLite.** Les clés étrangères sont actives à chaque connexion et `busy_timeout` vaut 5 s par défaut. `SQLITE_BUSY` donne `Timeout` ; `SQLITE_BUSY_SNAPSHOT` (instantané périmé, sans attente) donne `SerializationFailure`, transitoire (DOCT-99) ; `SQLITE_LOCKED`, conflit interne à la connexion qu’une attente ne lève pas, donne `Driver`. Un fichier passe en WAL ; `:memory:` sert une connexion seule.
- **PostgreSQL.** Les `NULL` sont liés typés. `Driver` masque le DSN dans `Debug` (hôte, port et base seulement). `NUMERIC` est refusé avant exécution (`Unsupported`) : le décimal PostgreSQL est reporté à R3.3.

Les tests `tests/round_trip.rs` des deux crates couvrent les points suivants :

- `acquire → begin → bind → stream → rollback`, avec une relecture depuis une nouvelle session ;
- un flux abandonné remis en état sur la même connexion ;
- un `BEGIN` lâché après un premier poll, annulé par le pool : l’emprunteur suivant écrit hors transaction ;
- une transaction lâchée, annulée par le pool ;
- une clé en double rendue en `ConstraintViolation` expurgée ;
- les requêtes non prises en charge, refusées avant exécution ;
- en SQLite seulement : les clés étrangères sur chaque connexion, et l’attente d’un écrivain concurrent (≥ 250 ms) puis `Timeout` ;
- en PostgreSQL seulement : l’isolation par défaut `read committed`, le délai d’acquisition du pool, et le rôle non privilégié.

Le schéma est celui de `ledger-v1`. Des tests de mutation font échouer les scénarios d’abandon et de remise en état : drop sans marquage, `reset` sans `ROLLBACK`, et état non pessimiste pendant un `BEGIN`.

L’instance PostgreSQL de test est fournie par `tools/db/postgres-test.sh` (et `.ps1`) : `up`, `env` et `down`. Elle tourne sur l’image `postgres:18.3-trixie`, sur un tmpfs et un réseau dédié, avec des mots de passe aléatoires. Le rôle `doctrust_test` n’a ni `SUPERUSER`, ni `CREATEDB`, ni `CREATEROLE`. L’URL est écrite dans un fichier d’environnement en mode 600, dans un dossier de l’utilisateur (`$XDG_RUNTIME_DIR`, sinon `~/.cache`). Ce fichier est créé exclusivement, jamais à travers un lien, et transmis par `--env-file`, jamais en argument. Le mot de passe administrateur passe par un `mktemp` supprimé à la sortie. Chaque test crée puis supprime son propre schéma. Sans `ORM_TEST_POSTGRES_URL`, les tests PostgreSQL s’annoncent ignorés. Avec la feature `test-postgres`, ils échouent en le disant.

- **TLS.** Désactivé par défaut. La feature opt-in `tls` active `sqlx/tls-rustls-ring` (rustls 0.23.48) ; `cargo check` passe avec elle.
- **MSRV.** `rust-version = "1.94"`, celle de SQLx 0.9.1, vérifiée par `cargo check` sous rustc 1.94.1 (`RUSTUP_TOOLCHAIN` force la chaîne de l’image malgré `rust-toolchain.toml`).
- **Windows.** La compilation croisée `x86_64-pc-windows-gnu` (mingw-w64) passe pour les deux crates. Le binaire `round_trip` SQLite a été exécuté sur un hôte Windows 11 (10.0.26300) : 7 tests passent. Le huitième lit la fixture `ledger-v1` par le `CARGO_MANIFEST_DIR` du conteneur de compilation, absent de l’hôte. C’est un artefact de la compilation croisée, pas un défaut du pilote. La compilation native MSVC et PostgreSQL sous Windows restent à établir en D6.

Commandes :

```sh
sh tools/ci/check.sh
sh tools/db/postgres-test.sh up
docker run --rm --network doctrust-test --env-file "$(sh tools/db/postgres-test.sh env)" \
  -e CARGO_TARGET_DIR=/target -v doctrust-target:/target -v doctrust-cargo:/usr/local/cargo/registry \
  -v "$PWD":/w -w /w rust:1.99.1-bookworm \
  cargo test --locked -p doctrust-driver-postgres --features test-postgres
sh tools/db/postgres-test.sh down
```

### R3.2 — Définir la frontière du dialecte

Le dialecte expose les placeholders, le quoting d’identifiants, les syntaxes de `RETURNING` et de pagination, ainsi que les capacités effectivement testées. Réserver le SQL généré à partir de métadonnées validées et de paramètres liés. Garder les cas de clés générées et de nombres de lignes affectées sur la connexion dont ils proviennent. Tester la clé retournée pour deux sessions concurrentes. Si un pilote requiert un repli pour une récupération d’identifiant, le repli doit respecter la même connexion et les mêmes garanties documentées.

### R3.3 — Exécuter le même contrat contre les deux moteurs

Créer `crates/driver-sqlite/tests/contract.rs` et `crates/driver-postgres/tests/contract.rs` et faire tourner `tests/contracts/dbal.rs` depuis ces deux points d’entrée. Réserver des tests propres au moteur pour la limite de paramètres, les erreurs de concurrence, les modes d’isolation et les représentations SQLite qui demandent un type attendu.

- Vérifier les conversions, la distinction `NULL` et valeur vide, la liaison de textes contenant quotes et UTF-8, le résultat vide, les noms de colonnes ambigus et les erreurs typées de contraintes.
- Vérifier commit, rollback, rollback de savepoint, maintien des écritures de l’appelant après un échec interne, et disponibilité de la connexion après abandon d’un flux. Déclencher une erreur d’intégrité après une première écriture dans le lot et relire depuis une deuxième connexion.
- Tester une lecture longue puis annulée, un consommateur ralenti et un pool à une connexion. La connexion doit redevenir disponible dans le délai du test une fois la remise en état confirmée. Pour PostgreSQL, injecter une coupure uniquement dans l’instance de test dédiée au scénario d’issue inconnue.
- Collecter le nombre de lignes émises, la taille du tampon que le moteur contrôle et le pic mémoire. Comparer plusieurs volumes avec la même capacité du tampon pour une projection consommée au fil de l’eau. La mesure RSS complète reste informative lorsque le pilote ou SQLite garde ses propres pages.

**Fini.** La matrice passe avec `cargo test --locked -p orm-driver-sqlite --test contract` et `cargo test --locked -p orm-driver-postgres --test contract` sur des bases isolées. La commande PostgreSQL exige `ORM_TEST_POSTGRES_URL` et échoue clairement si la configuration manque. En CI, distinguer la vérification de compilation du résultat obtenu sur un serveur réel. Les deux moteurs couvrent les mêmes invariants avec des écarts de capacités documentés.

## R4 — Mapping, hydratation et UnitOfWork

### R4.1 — Déclarer le mapping et valider sa structure

Créer `crates/orm`, nommée `orm-mapper`, avec `src/lib.rs`, `src/Mapping/ClassMetadata.rs` et les auxiliaires de clés nécessaires. Commencer par des métadonnées explicites pour une table par entité et une clé primaire scalaire. Le mapping déclare la table, la clé, la conversion, la nullité, les colonnes modifiables et la relation propriétaire. Valider à l’enregistrement les doublons de noms, les références de colonnes et la cohérence des cardinalités. Prévoir un registre de métadonnées immuables chargé depuis une configuration bornée. Sélectionner une fixture `Customer` / `Order` / `OrderLine` qui exerce une relation obligatoire et une collection vide.

### R4.2 — Réutiliser l’IdentityMap dans une session bornée

Conserver l’implémentation `IdentityMap` du socle et lui fournir une clé composée du type et de la clé primaire dans la session. Le gestionnaire appartient à une connexion logique de R2. Représenter les références d’entité par des handles propres à la session afin que les associations bidirectionnelles puissent former un graphe sans créer de cycles de possession. Rendre un handle périmé détectable après `clear`. Les entités nouvelles utilisent une identité temporaire reconnue du `UnitOfWork`. Une clé réelle retournée par la base ne devient canonique qu’au point de validation de la transaction concernée.

Créer `crates/orm/src/EntityManager.rs`. `find` résout d’abord l’identité dans la session et évite une requête supplémentaire par clé. Les requêtes relationnelles qui rencontrent le même identifiant réutilisent le même handle. Distinguer une entité absente, une collision d’identité et une association facultative absente. Exposer `close` et `clear` avec des règles vérifiées sur les modifications en attente. Documenter les particularités du contrat Rust et vérifier la sémantique du code PHP dans K1. Une lecture de projection peut sortir des données indépendantes de la session lorsque leur durée de vie doit être plus longue.

### R4.3 — Charger par projection ou hydrater les entités gérées

Créer `crates/orm/src/Query.rs`, `src/Internal/Hydration/ObjectHydrator.rs` et les auxiliaires de relation nécessaires. Introduire une API de requête paramétrée avec projection, filtres d’égalité et `IN`, ordre, limite et lecture par curseur. Exposer deux modes explicites. Le mode projection renvoie des données autonomes en flux et laisse la carte d’identité vide. Le mode géré hydrate ou retrouve les handles et maintient les valeurs nécessaires au suivi des modifications. Dédupliquer les lignes répétées par clé et convertir les champs d’une entité lorsque ses données doivent effectivement être lues.

Pour `to-one`, charger la relation par jointure ou par un lot de clés selon la requête. Pour `to-many`, paginer les racines puis charger chaque relation demandée par paquets de clés sous la limite du dialecte. Assembler le résultat en conservant l’ordre des racines et l’ordre déclaré des enfants. Une jointure externe sans identifiant enfant produit une collection vide ou une association absente selon la cardinalité. Choisir une clé secondaire unique pour la pagination. Les filtres et tris dépendant de relations sont évalués avant l’établissement de la page, ou rejetés si le sous-ensemble SQL de ce lot ne sait pas les représenter.

Une lecture multi-étapes qui exige un résultat stable tient la même connexion et une transaction dont l’isolation garantit un même instantané pour les lectures qui la composent. L’option peut être explicitement sélectionnée suivant le besoin de l’appelant. Tester un `to-many` concurrent et un changement entre deux requêtes sur PostgreSQL. [Isolation et visibilité des lectures PostgreSQL](https://www.postgresql.org/docs/18/transaction-iso.html)

### R4.4 — Appliquer le UnitOfWork et restaurer l’état au point de reprise

Créer `crates/orm/src/UnitOfWork.rs`. Suivre les états nouveau, géré, supprimé ou détaché. Comparer les valeurs mappées à leur snapshot ou utiliser le marquage explicite des modifications lorsque le modèle expose ce choix. Préparer un plan d’écriture déterministe, puis ouvrir la transaction du lot. Couvrir d’abord les insertions, mises à jour et suppressions explicites. Pour une relation déclarée, ordonner les insertions du parent avant les enfants, et les suppressions dans l’ordre inverse si les deux sont planifiées. Les cycles non résolubles produisent une erreur de planification avant la première écriture. Une clé générée peut servir aux enfants dans le plan de transaction via une résolution locale.

Sur un `flush` autonome réussi, appliquer les clés générées, synchroniser les snapshots et vider les opérations validées. Sur rollback confirmé, rétablir les clés et snapshots publiés avant le flush. Laisser les modifications locales disponibles pour correction et reprise suivant une règle documentée. Couvrir la réutilisation de la session après correction et la conservation des références en cas de rollback. Toute issue de commit inconnue invalide la session. La reconnexion permet alors de recalculer l’état visible.

Pour un `flush` dans une transaction extérieure, tester l’intégration avant de l’exposer à l’appelant. Le `UnitOfWork` établit un savepoint pour ses écritures. Il conserve les transitions et snapshots intermédiaires dans l’état propre à cette transaction jusqu’à sa validation. Un rollback extérieur invalide les handles de la session et demande un rechargement. Ce contrat initial évite de publier un état mémoire dont certaines clés ont été réattribuées entre deux flushs. Les identifiants retournés avant la validation extérieure sont associés à leur contexte transactionnel. Une exception de hook est testée au même titre qu’une exception SQL afin de vérifier le rollback et la remise à disposition de la connexion.

### R4.5 — Vérifier les scénarios ORM du produit

Créer `tests/contract-suite/` comme paquet non publiable `orm-contract-suite`, avec `tests/orm_contract.rs` et les données de `contracts/fixtures/orm/`. Dans ce paquet de test, répartir les dépendances facultatives vers les pilotes entre les fonctionnalités Cargo `test-sqlite` et `test-postgres`. Brancher X1 sur les mêmes fixtures et comparer les résultats normalisés, le contenu SQL observable après commit ou rollback, et les nombres d’allers-retours documentés. Donner à chaque cas une fixture et une attente explicites.

1. Retrouver la même identité avec `find` et avec une lecture relationnelle. Couvrir lecture vide, parent sans enfants, lignes dupliquées d’une jointure, clés étrangères absentes, ordre stable et plusieurs lots de clés.
2. Créer, modifier et supprimer dans une session. Faire échouer une écriture en milieu de flush et relire hors transaction. Vérifier les clés générées, l’ordre des écritures, l’état en mémoire, l’absence d’objets dans la carte sur la voie projection, et le comportement de la session après `clear` ou rollback.
3. Vérifier collision entre types distincts, clés étrangères manquantes, identifiant enfant absent et valeurs nulles selon la nullité déclarée. Pour chaque extension de clé composite ou de relation plusieurs-à-plusieurs en C7, définir le traitement de toutes les composantes et tester les correspondances partielles, les doublons et les collisions.
4. Les verrous optimistes, héritages, hooks publics et conversions personnalisées de C7 s’ajoutent avec leur propre entrée de contrat. Pour chaque événement, fixer son ordre, la visibilité de l’état et le comportement s’il échoue. Une éventuelle intégration applicative externe possède sa suite de conformité liée à une version précise.

**Fini pour la première tranche.** Sur SQLite et PostgreSQL, le même exemple lit une page relationnelle, utilise une identité stable dans une session, exécute un flush et prouve l’atomicité d’un lot en échec. La voie projection passe le test de volume avec carte d’identité vide et taille de tampon mesurée. `cargo test --locked -p orm-contract-suite --features test-sqlite --test orm_contract` et son équivalent avec `test-postgres` sont reproductibles. X1 compare la sortie métier aux attentes et mesure temps, mémoire et nombre de requêtes à résultat équivalent. Les résultats conservés distinguent preuve de conformité et gain observé.
