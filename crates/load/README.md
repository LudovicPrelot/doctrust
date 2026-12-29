# Programme de charge

`doctrust-load` exécute une charge déterministe par l'API publique de `doctrust-dbal` sur une base fraîche, puis vérifie ce qu'elle a observé : l'état final des écritures, les compteurs des lectures, la reprise du worker après ses fautes (docs/reference-php-et-memoire.md § X1.3). Il écrit une trace JSONL au format v1 de `tools/bench/README.md`, complété par les événements `measure`, `read`, `lot` et `pool`, et, sous `--observe`, `engine` et `sample`. C'est le programme que lance `tools/bench/run.py load`. Sous `--driver sqlx`, la section mesurée passe directement par SQLx, sans doctrust : c'est le témoin de coût (§ Témoin pilote direct). Sous `--observe`, il relève sa propre mémoire après chaque unité (§ Observation mémoire).

```sh
cargo build --locked -p doctrust-load
target/debug/doctrust-load --engine sqlite --scenario writes --rows 20000 --batch-size 500 --incomplete-batch 7
target/debug/doctrust-load --engine sqlite --scenario reads --roots 1000 --fanout 50 --chunk 250
target/debug/doctrust-load --engine sqlite --scenario worker --requests 2000 --concurrency 4 --rate 500 --keys 64 --corpus 1000
target/debug/doctrust-load --engine sqlite --scenario slow-consumer --requests 200 --concurrency 4 --rate 100 --keys 64 --corpus 1000 --consumer-delay-us 500
target/debug/doctrust-load --engine sqlite --scenario growth --rows 2000 --batch-size 100 --payload 65536
target/debug/doctrust-load --engine sqlite --scenario writes --rows 20000 --batch-size 500 --driver sqlx
target/debug/doctrust-load --engine sqlite --scenario worker --requests 2000 --concurrency 4 --rate 500 --keys 64 --corpus 1000 --observe
cargo test --locked -p doctrust-load                           # unitaires et SQLite
cargo test --locked -p doctrust-load --features test-postgres  # + PostgreSQL réel
cargo build --release --locked -p doctrust-load
target/release/doctrust-load --version                        # doctrust-load 0.1.0 (release)
```

`--version`, seul argument, affiche `doctrust-load <version du crate> (<release|debug>)` et sort en 0. Le profil se lit à la compilation (`debug_assertions`). `tools/bench/run.py endurance` (X1.4) le lit avant tout run et refuse un build debug : les mesures exigent `cargo build --release --locked`. Accompagné d'un autre argument, `--version` est un argument inconnu (code 2). Les résultats de la campagne release sont dans docs/reference-php-et-memoire.md § X1.4.

Les tests PostgreSQL demandent `ORM_TEST_POSTGRES_URL` (`sh tools/db/postgres-test.sh up`, puis `--env-file`). Sans la feature, ils sont compilés mais ignorés. En CI, `sh tools/ci/check.sh postgres` les lance avec ceux du pilote PostgreSQL.

Ce crate n'est pas un fichier miroir de Doctrine. Il ne figure pas dans `contracts/compat/php/file-map.json`, qui ne déclare que les fichiers propres aux crates du manifeste ; `crates/conformance` suit la même règle.

Chaque scénario implémente `harness::Load` : initialisation hors section mesurée, section mesurée, vérification. Le cadre commun (`harness.rs`) lit le DSN, crée la base fraîche, borne la trace de `lifecycle start` à `lifecycle end` et supprime la base dans tous les cas. Les options d'un scénario sont refusées dans les autres, et le refus nomme l'option et le scénario.

## Scénario `writes` (X1.3 point 1)

```
doctrust-load --engine <sqlite|postgres> --scenario writes --rows <n> --batch-size <n> [--incomplete-batch <indice>]
```

- **Entrées.** L'entrée `id`, de 1 à `--rows`, porte le libellé `record-<id>`. Elles sont produites en flux, paquet par paquet : aucune liste de `n` entrées n'est construite. Deux lancements aux mêmes arguments écrivent les mêmes entrées dans le même ordre.
- **Contrat de commit.**
  - Une transaction par paquet de `--batch-size` entrées ; le dernier paquet peut être plus court. Chaque paquet emprunte une session au pool, ouvre sa transaction, insère une ligne par entrée, valide, puis rend la session.
  - Le paquet `--incomplete-batch` (indice à partir de 0) reçoit, après sa première moitié, sa première entrée une seconde fois. La clé primaire la refuse, le paquet est annulé en entier (`rollback_after`) et la charge continue.
  - L'état final ne contient donc que les paquets validés.
- **Section mesurée.** Elle ne couvre que les paquets, chacun de l'emprunt de la session à son retour au pool. La création de la base et de la table `record (id BIGINT PRIMARY KEY, label TEXT NOT NULL)` la précède. La relecture de l'état la suit.
- **Vérification.** Une connexion neuve, hors du pool de la charge, relit la table en flux, dans l'ordre des identifiants. Elle la résume par le nombre de lignes, les identifiants extrêmes et une empreinte FNV-1a 64 bits des lignes `"<id>\t<libellé>\n"`. Un résumé différent de l'état attendu arrête le programme (code 1). `run.py load` recalcule cette attente de son côté.

## Scénario `reads` (X1.3 point 2)

```
doctrust-load --engine <sqlite|postgres> --scenario reads --roots <n> --fanout <n> --chunk <n> [--mode <stream|buffered>]
```

- **Données**, écrites hors section mesurée par instructions de 100 lignes, 1 000 lignes par transaction :
  - `root (id BIGINT PRIMARY KEY, label TEXT NOT NULL)` : la racine `r`, de 1 à `--roots`, porte `root-<r>` ;
  - `child (id BIGINT PRIMARY KEY, root_id BIGINT NOT NULL REFERENCES root (id), label TEXT NOT NULL)` et l'index `child_root (root_id)` : la racine `r` a `--fanout` enfants, d'identifiants `(r−1)×fanout+1` à `r×fanout`, libellés `child-<id>`. Un fan-out de 2 et un de 50 donnent la jointure à faible et à fort fan-out.
- **Section mesurée.** Une lecture par étape, chacune sur une session empruntée au pool. Le SQL est le même sur les deux moteurs ; seuls les marqueurs diffèrent (`?` sous SQLite, `$1`, `$2` sous PostgreSQL).

  | Étape | Lecture | SQL | Paramètres |
  | --- | --- | --- | --- |
  | 0 | `page` | `SELECT id, label FROM root WHERE id > ? ORDER BY id LIMIT ?` | 100 racines après la racine `(roots−100)/2` (0 s'il y en a 100 ou moins) |
  | 1 | `export` | le même, une instruction par paquet | `--chunk` racines après la dernière clé lue, jusqu'au premier paquet incomplet, éventuellement vide : `roots/chunk + 1` instructions |
  | 2 | `join` | `SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id WHERE r.id > ? AND r.id <= ? ORDER BY r.id, c.id` | les racines de la page |

- **Mode.** `stream`, par défaut, consomme chaque ligne par `fetchNumeric` et n'en garde aucune. `buffered` garde chaque résultat complet par `fetchAllNumeric`, borné aux lignes attendues. C'est un **témoin diagnostique** : il sert à comparer la mémoire et la durée d'un résultat complet à celles du flux, jamais à présenter un résultat complet comme un flux. L'événement `read` porte son mode, et `run.py load` marque le rapport `diagnostic: true`.
- **Première ligne.** Chaque lecture relève aussi le temps écoulé de son début, emprunt compris, à sa première ligne consommée (`measure first_row`, X1.4 point 3). C'est la même origine que sa durée : la première ligne vient donc au plus à la fin de la lecture. En `buffered`, la première ligne n'est rendue qu'une fois le résultat complet gardé : son temps comprend toute la lecture du résultat. L'export compte la première ligne de son premier paquet. Une lecture qui n'a consommé aucune ligne n'en émet pas.
- **Vérification.** Chaque lecture est comparée à son attente, calculée sans base. Une lecture différente arrête le programme (code 1). `run.py load` recalcule cette attente de son côté.

### Source des compteurs

Les pilotes n'exposent aucun compteur, et le ticket exclut de changer le contrat public pour en ajouter. Le programme les relève donc au niveau de l'API publique, autour de ses propres appels :

| Compteur | Relevé |
| --- | --- |
| `sql` | textes distincts envoyés par `Lease::query`, dans l'ordre du premier envoi. Ils ne portent que des marqueurs : toute valeur passe en paramètre, et `run.py` refuse une trace dont le SQL porte une apostrophe ou un chiffre hors marqueur `$n` |
| `round_trips` | une instruction envoyée par l'API, soit un appel à `query` |
| `rows` | lignes consommées par `fetchNumeric` ou rendues par `fetchAllNumeric` |
| `bytes` | octets des valeurs consommées : 8 par entier, longueur UTF-8 d'un texte |
| `digest` | FNV-1a 64 bits des lignes `"<v1>\t<v2>…\n"`, dans l'ordre de lecture |

Ce que ces compteurs ne voient pas : les échanges du protocole que le pilote fait de lui-même (préparation et description d'une instruction par SQLx, messages `Parse`, `Bind`, `Execute` et `Sync` de PostgreSQL, cache d'instructions de SQLite), les octets du réseau et l'encodage des lignes sur le fil, les tampons internes du pilote. Les mesurer demanderait une instrumentation des pilotes, donc un changement de contrat.

## Scénarios `worker` et `slow-consumer` (X1.3 point 3)

```
doctrust-load --engine <sqlite|postgres> --scenario worker --requests <n> --concurrency <1-4> --rate <lots/s> --keys <n> --corpus <n>
doctrust-load --engine <sqlite|postgres> --scenario slow-consumer <mêmes options> --consumer-delay-us <µs>
```

Un worker durable traite `--requests` lots dans ce seul processus, sur un pool de `--concurrency` sessions. Le lot d'indice `i` (dès 0) part à `i / --rate` secondes du début de la section mesurée, sans dérive cumulée. Au plus `--concurrency` lots (quatre au plus) sont en cours en même temps. Un lot en retard part dès qu'un lot en cours se termine ; tant qu'il n'est pas parti, il n'occupe aucune session.

- **Données**, écrites hors section mesurée :
  - `slot (id BIGINT PRIMARY KEY, hits BIGINT NOT NULL)` : `--keys` clés (au moins 2), à zéro ;
  - `corpus (id BIGINT PRIMARY KEY, label TEXT NOT NULL)` : `--corpus` lignes (au moins 64), libellés `item-<id>`. Ce corpus ne change jamais : chaque lecture a une attente fixe.
- **Lot `n`**, de 1 à `--requests`. Une écriture, puis une lecture, chacune sur son propre emprunt :
  - **Écriture.** Une transaction incrémente `hits` de deux clés distinctes, `(n−1) mod keys + 1` et `((n−1)×7+3) mod keys + 1` (la suivante si elles se confondent). Elle les prend dans l'ordre croissant, ce qui évite les interblocages sous PostgreSQL. Tous les 20 lots (`worker`), elle insère ensuite une clé existante : la clé primaire la refuse et `rollback_after` annule le lot entier.
  - **Lecture.** Soixante-quatre lignes du corpus en keyset (`SELECT id, label FROM corpus WHERE id > ? ORDER BY id LIMIT ?`), après l'identifiant `((n−1)×37) mod (corpus−63)`. Tous les 25 lots (`worker`), elle s'arrête après 5 lignes et lâche son flux. Le pilote doit alors signaler la session à remettre en état (`needs_reset`), sans quoi le lot échoue.
  - **Reprise.** Après chaque échec (écriture non validée, lecture incomplète), un nouvel emprunt travaille : il ne doit pas demander de remise en état, et compte le corpus (`SELECT COUNT(*) FROM corpus`). Le pool rend ses sessions par une pile : sans `await` entre le retour et l'emprunt, c'est la session fautive qui revient, remise en état par le pool. Elle ne doit pas être remplacée : à la fin de la charge, le pilote n'a pas ouvert plus de connexions que le pool n'en garde. Le lot compte ces nouveaux emprunts (`recovered`).
  - `slow-consumer` n'injecte aucune faute. Le lecteur prend ses lignes au rythme de `--consumer-delay-us` microsecondes par ligne (1 à 10⁶), à échéances absolues : la k-ième ligne lue, il attend k × délai depuis l'envoi de la requête, sans que l'arrondi de l'horloge ne s'accumule. Ses 64 lignes dépassent la file de 32 lignes du pilote SQLite : le moteur attend le lecteur, et l'instruction reste ouverte pendant toute la lecture. Les écritures des autres lots continuent pendant ce temps (sous SQLite, la base est en WAL), et aucune ne doit échouer.
- **Section mesurée.** Du départ du premier lot à la fin du dernier. Chaque lot mesure son propre temps, de son départ à sa fin, attentes du pool comprises, et son retard : l'écart entre l'instant où il devait partir et son départ réel. Sa lecture mesure aussi son temps jusqu'à la première ligne : du début de la lecture, emprunt compris, à la première ligne poussée, avant l'attente du consommateur lent (`measure first_row`, X1.4 point 3). Une lecture abandonnée a lu 5 lignes : elle a sa première ligne. Une lecture en échec avant toute ligne n'en a pas.
- **Vérification**, hors section mesurée :
  - chaque lot est comparé à son attente : issue de l'écriture et de la lecture, lignes lues, empreinte FNV-1a 64 bits des lignes `"<id>\t<libellé>\n"`, nouveaux emprunts ; une erreur exactement, `constraint_violation`, sur un lot de violation, aucune ailleurs ;
  - le pool doit avoir toutes ses sessions rendues (`idle` = `open`), au moins une, sans en avoir ouvert plus que sa taille, et aucune remplacée (`opened` = `open`) ;
  - une connexion neuve relit `slot` : lignes, somme des `hits` et empreinte des lignes `"<id>\t<hits>\n"`. Chaque lot validé compte ses deux clés.

Les lots se terminent dans un ordre variable. Leurs événements sont gardés, puis émis dans l'ordre des lots : deux lancements aux mêmes arguments donnent la même trace, hors durées et hors état du pool (`open`, `peak`, `opened`). Sous `--observe`, l'échantillon d'un lot est pris à sa fin, puis gardé et émis avec lui (§ Observation mémoire).

## Scénario `growth` (X1.3 point 3)

```
doctrust-load --engine <sqlite|postgres> --scenario growth --rows <n> --batch-size <n> --payload <octets>
```

Le scénario `writes`, sans faute injectée, sur la table `growth (id BIGINT PRIMARY KEY, label TEXT NOT NULL)`. L'entrée `id` porte une charge utile de `--payload` octets (1 à 2²⁰) : `record-<id>;` répété, puis tronqué. Le stockage croît donc d'environ `rows × payload` octets. Des lancements à charge utile croissante donnent l'insertion à volume croissant, que X1.4 exploite pour les caches de pages SQLite. La vérification et les événements sont ceux de `writes`, sous `growth` dans `db_state`. `--incomplete-batch` y est refusé.

## Témoin pilote direct (X1.3 point 4)

```
doctrust-load --engine <sqlite|postgres> --scenario <scénario> <ses options> [--driver <doctrust|sqlx>]
```

`--driver sqlx` rejoue le scénario sur SQLx seul, comme le ferait une application sans doctrust. C'est la référence de coût que X1.4 compare à doctrust. Par défaut, `--driver doctrust`.

- **Ce qui est commun aux deux pilotes.** La base fraîche, l'initialisation, la vérification et les événements. Les unités mesurées (paquet, lecture, lot) sont écrites une seule fois, sur les traits de `access.rs`. Les deux pilotes envoient donc les mêmes instructions avec les mêmes paramètres, ouvrent et valident les mêmes transactions, et lisent en flux ou en mémoire de la même façon. L'initialisation et la vérification passent toujours par doctrust : les deux bases sont relues par le même code.
- **Ce qui change.** Seule la section mesurée change de pilote. Elle passe par `direct.rs`, un `sqlx::Pool` ouvert pour elle seule, puis fermé.
- **Réglages repris de doctrust**, pour une comparaison à réglages égaux :
  - SQLite : WAL, clés étrangères actives et file de 32 lignes, les constantes du pilote SQLite de doctrust. L'attente d'un écrivain concurrent (`busy_timeout`) est celle que la charge fixe pour ses deux pilotes, 60 s comme le délai par défaut de PDO SQLite, et non les 5 s du pilote. Un `COMMIT` tient le verrou d'écriture pendant son `fsync` ; sur un disque chargé (runner de CI, longue endurance), ce `fsync` peut se bloquer plusieurs secondes. Les autres écrivains épuiseraient alors 5 s et la charge s'arrêterait ; avec 60 s, le gel se voit dans les mesures (durée et retard des lots) ;
  - PostgreSQL : DSN de `ORM_TEST_POSTGRES_URL`, `application_name` du pilote, `search_path` du schéma frais ;
  - aucune instruction ni requête lente dans les journaux de SQLx.
- **Pool.** Le pool SQLx a la taille de celui de doctrust : 1 session pour `writes`, `growth` et `reads`, `--concurrency` pour `worker` et `slow-consumer`. Il garde le même délai d'emprunt (5 s), sans test à l'emprunt ni fermeture des connexions inactives, et compte ses connexions ouvertes (`opened`). Le pool de doctrust sort de l'initialisation avec une session ouverte et inactive : avant la mesure, le témoin ouvre donc lui aussi une connexion, et attend son retour. Aucune des deux mesures ne compte l'ouverture de la première connexion. Une session ne revient pas au pool tout de suite : SQLx la rend par une tâche qui la teste d'abord (`ping`). Ce coût fait partie de la référence. Avant l'événement `pool`, le témoin attend donc, au plus le délai d'emprunt, que toutes ses sessions soient rendues.
- **Remise en état.** SQLx ne signale aucune session à remettre en état : un flux lâché est clos par SQLx lui-même avant que la connexion ne serve à nouveau. Le worker n'exige `needs_reset` que de doctrust. Sous SQLx, la reprise est jugée par son seul résultat : nouvel emprunt, compte du corpus, lot conforme.
- **Valeurs.** Les paramètres sont liés comme doctrust les lie, en entiers et en textes. Les valeurs lues sont décodées par leur type déclaré, et les textes sont empruntés à la ligne, sans copie.
- **Erreurs.** Elles sont rangées dans les catégories de doctrust par les tables `classify` de ses pilotes, d'après le code du moteur (code étendu SQLite, SQLSTATE PostgreSQL), avec ce code ; les erreurs de SQLx sans code suivent la règle des pilotes (entrée-sortie, protocole et fil de travail arrêté : connexion perdue ; pool épuisé : délai). Elles portent l'opération sous laquelle doctrust les rapporte : `fetch` pour la lecture d'un flux, exécution comprise. Un `COMMIT` en échec a une issue inconnue. Une annulation en échec est reportée dans l'erreur, comme le fait `rollback_after`. En mode `buffered`, un résultat qui dépasse ses lignes attendues est refusé (`bound_exceeded`, sous `fetch`). Jamais de DSN ni de valeur liée dans un message.

Les traces des deux pilotes sont identiques, hors durées (`measure`), état du pool (`pool`) et observation (`engine`, `sample`). Le test `the_sqlx_witness_replays_every_load_with_the_same_trace` le vérifie sur chaque scénario, sous SQLite et sous PostgreSQL, et `run.py witness` le vérifie de l'extérieur avant tout rapport comparable (`tools/bench/README.md`).

## Observation mémoire (X1.4 point 2)

```
doctrust-load --engine <sqlite|postgres> --scenario <scénario> <ses options> [--driver <doctrust|sqlx>] --observe
```

`--observe` est un drapeau sans valeur, admis à toute position, une seule fois. Il ajoute à la trace deux événements, et rien d'autre : sans lui, la trace reste celle de X1.3.

- **Processus mesuré.** Juste après `lifecycle start`, l'événement `engine` désigne le processus qui se relève : `{"pid", "engine", "embedded", "source"}`. Son PID est celui de `doctrust-load` lui-même, qui contient le client, `doctrust-dbal` et le pilote. `embedded` vaut `true` sous SQLite, embarqué dans le processus, et `false` sous PostgreSQL, dont le serveur est hors mesure. `source` nomme le relevé. `run.py` vérifie que ce PID est bien celui qu'il échantillonne de l'extérieur (`tools/bench/README.md` § Observation mémoire).
- **Échantillon de fin d'unité.** Après chaque paquet, lecture ou lot, à son étape et juste après la mesure qui le clôt, l'événement `sample` porte `{"at_us", "rss_bytes", "peak_bytes", "in_flight", "leased"}` :
  - `at_us`, l'instant du relevé en microsecondes depuis le démarrage du programme ;
  - `rss_bytes` et `peak_bytes`, la mémoire résidente du processus et son pic depuis le démarrage, en octets ;
  - `in_flight`, les lots encore en vol après celui qui vient de finir (toujours 0 pour `writes`, `growth` et `reads`, qui avancent une unité à la fois) ;
  - `leased`, les connexions prêtées à la charge à cet instant : les baux pris par un lot et pas encore rendus, comptés de la même façon sous les deux pilotes (`Access::leased`), sans lire l'état interne du pool. Le lot qui vient de finir a rendu le sien avant le relevé : `leased` ne dépasse jamais `in_flight`, et vaut 0 pour `writes`, `growth` et `reads`. Une connexion que le pool reprend encore en arrière-plan, comme sous SQLx, n'est plus comptée.
- **Où le relevé est pris.**

  | Scénario | Relevé | Émis |
  | --- | --- | --- |
  | `writes`, `growth` | après la durée du paquet, hors d'elle | après `measure batch` |
  | `reads` | après la durée de la lecture, hors d'elle | après `measure query` |
  | `worker`, `slow-consumer` | dans la boucle des lots, dès qu'un lot finit | avec le lot, après `measure lag` |

  Un relevé coûte quelques microsecondes (lecture d'un fichier de `/proc`, ou un appel système). Il n'entre pas dans la durée de l'unité qu'il suit (`measure batch`, `query` ou `lot`). Il entre dans la durée de la charge (`run`) et, pour le worker, dans le retard des lots suivants (`lag`) et, de quelques microsecondes, dans la durée des autres lots en vol, qui avancent pendant qu'il est pris. Les deux pilotes le paient de la même façon.
- **Échec.** Le relevé est tenté une fois avant la charge : s'il échoue, le programme sort en code 3 sans rien écrire sur stdout. Un relevé qui échoue en cours de charge arrête aussi le programme en code 3.

Relevé par système (`src/memory.rs`), sans dépendance ajoutée :

- Linux : `VmRSS` et `VmHWM` de `/proc/self/status`, en kB convertis en octets ;
- Windows : `WorkingSetSize` et `PeakWorkingSetSize` de `K32GetProcessMemoryInfo`, les `WorkingSet64` et `PeakWorkingSet64` de .NET ;
- ailleurs, macOS compris : non pris en charge (choix de périmètre), code 3.

Sous Windows, le relevé passe par FFI. Le périmètre de cette FFI est délibérément étroit (SDD) :

- deux fonctions de `kernel32` déclarées à la main (`GetCurrentProcess`, `K32GetProcessMemoryInfo`), sans crate de liaison ;
- un seul bloc `unsafe`, commenté `// SAFETY:` ;
- une lecture seule des compteurs du processus courant, par son pseudo-handle, qui ne se ferme pas ;
- une structure `#[repr(C)]` dont la taille est passée à l'appel, et un échec rendu en erreur, jamais une valeur supposée.

Le module se compile pour `x86_64-pc-windows-gnu`, et la CI l'exécute sous `windows-latest`.

## Base fraîche

| Moteur | Base | Suppression |
| --- | --- | --- |
| `sqlite` | fichier `doctrust-load-<pid>-<ns>.sqlite`, neuf, dans le dossier temporaire (`TMPDIR`, `TMP`, `TEMP`) ; son chemin est écrit sur stderr | le fichier, son `-wal`, son `-shm` et son `-journal` |
| `postgres` | schéma `x13_<pid>_<ns>` de la base désignée par `ORM_TEST_POSTGRES_URL` ; son nom est écrit sur stderr | `DROP SCHEMA … CASCADE` |

- La base est supprimée même si la charge s'arrête en route. La garde `Drop` couvre une panique, mais un programme tué (`SIGKILL`) laisse sa base. `run.py load` couvre ce cas : il donne au programme un dossier temporaire à lui, supprimé après la charge, et reporte dans `report.json` le schéma PostgreSQL annoncé sur stderr quand la trace n'est pas complète (`leftover`, voir `tools/bench/README.md`).
- Le DSN est lu dans l'environnement seulement. Il n'apparaît ni dans les événements ni dans les diagnostics, car les erreurs du DBAL sont expurgées.

## Événements

L'identifiant de la trace (`case`) vaut `load.<scénario>` : `load.writes`, `load.reads`, `load.worker`, `load.slow-consumer` ou `load.growth`. L'étape (`step`) est l'indice du paquet, de la lecture ou du lot (le lot `n` à l'étape `n−1`). L'étape qui suit la dernière porte la durée de la charge et, sauf pour `reads`, l'état final.

| Phase, étape | Événement | `data` |
| --- | --- | --- |
| `setup` | `lifecycle` | `{"status": "start"}` |
| `setup`, juste après `lifecycle start`, sous `--observe` | `engine` | `{"pid": <PID du programme>, "engine": "sqlite" \| "postgres", "embedded": <SQLite embarqué>, "source": "/proc/self/status" \| "K32GetProcessMemoryInfo"}` |
| `setup` | `error` | échec du DBAL à la création du schéma PostgreSQL, à la connexion ou à l'écriture des données initiales, puis arrêt (code 3). Un fichier SQLite impossible à créer arrête aussi le programme en code 3, mais sans événement `error` : c'est une erreur d'entrée-sortie, pas du DBAL, et seul stderr la décrit |
| `run`, paquet `i` validé (`writes`) | `result` | `{"affected": <lignes du paquet>, "commit_outcome": "committed"}` |
| `run`, paquet `i` refusé (`writes`) | `error`, puis `result` | l'erreur (ci-dessous), puis `{"commit_outcome": "rolled_back"}`, ou `"unknown"` si l'issue n'est pas établie |
| `run`, chaque paquet (`writes`) | `measure` | `{"scope": "batch", "elapsed_us": <durée du paquet>}` |
| `run`, lecture `i` (`reads`) | `read` | `{"query": "page" \| "export" \| "join", "mode": "stream" \| "buffered", "sql": [<textes>], "round_trips", "rows", "bytes", "digest": "fnv1a64:<16 hex>"}` |
| `run`, lecture `i` en échec (`reads`) | `error` | l'erreur (ci-dessous), puis arrêt après la mesure (code 1) |
| `run`, lecture `i` qui a consommé une ligne (`reads`) | `measure` | `{"scope": "first_row", "elapsed_us": <du début de la lecture, emprunt compris, à sa première ligne consommée>}`, émis avant la durée de la lecture. En `buffered`, la première ligne n'arrive qu'avec le résultat complet |
| `run`, chaque lecture (`reads`) | `measure` | `{"scope": "query", "elapsed_us": <durée de la lecture, emprunt compris>}`. Elle comprend aussi le relevé des compteurs, fait ligne à ligne pendant la lecture (octets, empreinte) : c'est la durée de lecture d'un consommateur qui touche chaque valeur, pas celle du pilote seul |
| `run`, lot `i` de violation (`worker`) | `error` | l'erreur de clé primaire (ci-dessous) |
| `run`, lot `i` (`worker`, `slow-consumer`) | `lot` | `{"write": "committed" \| "rolled_back" \| "unknown", "read": "complete" \| "abandoned" \| "failed", "rows", "digest": "fnv1a64:<16 hex>", "recovered"}` |
| `run`, lot `i` dont la lecture a lu une ligne (`worker`, `slow-consumer`) | `measure` | `{"scope": "first_row", "elapsed_us": <du début de la lecture du lot, emprunt compris, à sa première ligne>}`, émis après `lot` et avant la durée du lot |
| `run`, chaque lot (`worker`, `slow-consumer`) | `measure` | `{"scope": "lot", "elapsed_us": <durée du lot, de son départ à sa fin, attentes du pool comprises>}` |
| `run`, chaque lot (`worker`, `slow-consumer`) | `measure` | `{"scope": "lag", "elapsed_us": <retard du départ du lot sur l'instant prévu par le débit>}`, émis après la durée du lot |
| `run`, chaque unité, sous `--observe` | `sample` | `{"at_us", "rss_bytes", "peak_bytes", "in_flight", "leased"}`, juste après `measure batch`, `measure query` ou `measure lag` (§ Observation mémoire) |
| `run`, après la dernière étape | `measure` | `{"scope": "run", "elapsed_us": <durée>}` : pour `writes`, `growth` et `reads`, somme des durées des étapes ; pour `worker` et `slow-consumer`, durée écoulée de la section mesurée, lots simultanés compris. L'émission des événements, que ralentit un lecteur lent, n'y entre pas |
| `run`, après le dernier lot (`worker`, `slow-consumer`) | `pool` | `{"size", "open", "idle", "peak", "opened"}` : taille du pool, sessions ouvertes et inactives après la charge, lots simultanés au plus, connexions ouvertes par le pilote depuis le début |
| `run`, après le dernier paquet (`writes`, `growth`) | `db_state` | `{"state": {"record" \| "growth": {"rows", "min_id", "max_id", "digest": "fnv1a64:<16 hex>"}}}` |
| `run`, après le pool (`worker`, `slow-consumer`) | `db_state` | `{"state": {"slot": {"rows", "hits", "digest": "fnv1a64:<16 hex>"}}}` |
| `cleanup` | `lifecycle` | `{"status": "end"}` |

L'événement `error` porte `category`, `phase` et `transient`. Il porte aussi `sql_state` sous PostgreSQL ou `engine_code` sous SQLite, avec le code étendu numérique, par exemple `1555` pour `SQLITE_CONSTRAINT_PRIMARYKEY`. Il porte enfin `constraint`, dérivé du code. Il ne porte pas de `message` : la trace d'une charge se compare telle quelle à celle du témoin (X1.3.d), et ne contient aucune valeur liée. Seules les durées (`measure`), pour le worker l'état du pool (`pool`), et sous `--observe` le processus et ses échantillons (`engine`, `sample`) varient d'un lancement à l'autre.

## Codes de sortie

| Code | Sens |
| --- | --- |
| 0 | charge terminée, état final ou lectures conformes, base supprimée ; ou `--version` seul |
| 1 | charge arrêtée : un paquet autre que l'incomplet refusé, le paquet incomplet validé ou refusé pour une autre raison, état final faux, relecture impossible, lecture en échec ou différente de son attente ; un lot différent de son attente, une erreur inattendue, un abandon non signalé, un nouvel emprunt à remettre en état ou au compte faux, un pool qui garde une session ou dépasse sa taille ; ou base non supprimée. La trace s'arrête au premier lot faux, après ses événements |
| 2 | usage invalide : argument inconnu, manquant ou répété (`--observe` compris), scénario, moteur ou pilote inconnu, option d'un autre scénario ; `writes` et `growth` : `--rows` hors de 1 à 2⁶³−1, `--batch-size` nul, `--incomplete-batch` hors des paquets ; `growth` : `--payload` hors de 1 à 2²⁰ ; `reads` : `--roots`, `--fanout` ou `--chunk` nul, `--roots × --fanout` ou `--chunk` au-delà de 2⁶³−1, mode inconnu ; `worker` et `slow-consumer` : `--requests`, `--rate` hors de 1 à 10⁶, `--concurrency` hors de 1 à 4, `--keys` hors de 2 à 10⁶, `--corpus` hors de 64 à 10⁶, `--consumer-delay-us` hors de 1 à 10⁶. stdout reste vide |
| 3 | environnement absent : `ORM_TEST_POSTGRES_URL` absente ou vide sous PostgreSQL (stdout reste vide), base, table ou données initiales impossibles à créer ; sous `--observe`, relevé mémoire impossible, avant la charge (système autre que Linux et Windows ; stdout reste vide) ou pendant |
