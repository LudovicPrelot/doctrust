# Programme de charge

`doctrust-load` exécute une charge déterministe par l'API publique de `doctrust-dbal` sur une base fraîche, puis vérifie ce qu'elle a observé : l'état final des écritures, les compteurs des lectures (docs/reference-php-et-memoire.md § X1.3). Il écrit une trace JSONL au format v1 de `tools/bench/README.md`, complété par les événements `measure` et `read`. C'est le programme que lance `tools/bench/run.py load`.

```sh
cargo build --locked -p doctrust-load
target/debug/doctrust-load --engine sqlite --scenario writes --rows 20000 --batch-size 500 --incomplete-batch 7
target/debug/doctrust-load --engine sqlite --scenario reads --roots 1000 --fanout 50 --chunk 250
cargo test --locked -p doctrust-load                           # unitaires et SQLite
cargo test --locked -p doctrust-load --features test-postgres  # + PostgreSQL réel
```

Les tests PostgreSQL demandent `ORM_TEST_POSTGRES_URL` (`sh tools/db/postgres-test.sh up`, puis `--env-file`). Sans la feature, ils sont compilés mais ignorés. En CI, `sh tools/ci/check.sh postgres` les lance avec ceux du pilote PostgreSQL.

Ce crate n'est pas un fichier miroir de Doctrine. Il ne figure pas dans `contracts/compat/php/file-map.json`, qui ne déclare que les fichiers propres aux crates du manifeste ; `crates/conformance` suit la même règle.

Chaque scénario implémente `harness::Load` : initialisation hors section mesurée, section mesurée, vérification. Le cadre commun (`harness.rs`) lit le DSN, crée la base fraîche, borne la trace de `lifecycle start` à `lifecycle end` et supprime la base dans tous les cas. Les options d'un scénario sont refusées dans l'autre.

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

## Base fraîche

| Moteur | Base | Suppression |
| --- | --- | --- |
| `sqlite` | fichier `doctrust-load-<pid>-<ns>.sqlite`, neuf, dans le dossier temporaire (`TMPDIR`, `TMP`, `TEMP`) ; son chemin est écrit sur stderr | le fichier, son `-wal`, son `-shm` et son `-journal` |
| `postgres` | schéma `x13_<pid>_<ns>` de la base désignée par `ORM_TEST_POSTGRES_URL` ; son nom est écrit sur stderr | `DROP SCHEMA … CASCADE` |

- La base est supprimée même si la charge s'arrête en route. La garde `Drop` couvre une panique, mais un programme tué (`SIGKILL`) laisse sa base. `run.py load` couvre ce cas : il donne au programme un dossier temporaire à lui, supprimé après la charge, et reporte dans `report.json` le schéma PostgreSQL annoncé sur stderr quand la trace n'est pas complète (`leftover`, voir `tools/bench/README.md`).
- Le DSN est lu dans l'environnement seulement. Il n'apparaît ni dans les événements ni dans les diagnostics, car les erreurs du DBAL sont expurgées.

## Événements

L'identifiant de la trace (`case`) vaut `load.writes` ou `load.reads`. L'étape (`step`) est l'indice du paquet ou de la lecture ; l'étape qui suit la dernière porte la durée de la charge, et pour `writes` l'état final.

| Phase, étape | Événement | `data` |
| --- | --- | --- |
| `setup` | `lifecycle` | `{"status": "start"}` |
| `setup` | `error` | échec du DBAL à la création du schéma PostgreSQL, à la connexion ou à l'écriture des données initiales, puis arrêt (code 3). Un fichier SQLite impossible à créer arrête aussi le programme en code 3, mais sans événement `error` : c'est une erreur d'entrée-sortie, pas du DBAL, et seul stderr la décrit |
| `run`, paquet `i` validé (`writes`) | `result` | `{"affected": <lignes du paquet>, "commit_outcome": "committed"}` |
| `run`, paquet `i` refusé (`writes`) | `error`, puis `result` | l'erreur (ci-dessous), puis `{"commit_outcome": "rolled_back"}`, ou `"unknown"` si l'issue n'est pas établie |
| `run`, chaque paquet (`writes`) | `measure` | `{"scope": "batch", "elapsed_us": <durée du paquet>}` |
| `run`, lecture `i` (`reads`) | `read` | `{"query": "page" \| "export" \| "join", "mode": "stream" \| "buffered", "sql": [<textes>], "round_trips", "rows", "bytes", "digest": "fnv1a64:<16 hex>"}` |
| `run`, lecture `i` en échec (`reads`) | `error` | l'erreur (ci-dessous), puis arrêt après la mesure (code 1) |
| `run`, chaque lecture (`reads`) | `measure` | `{"scope": "query", "elapsed_us": <durée de la lecture, emprunt compris>}`. Elle comprend aussi le relevé des compteurs, fait ligne à ligne pendant la lecture (octets, empreinte) : c'est la durée de lecture d'un consommateur qui touche chaque valeur, pas celle du pilote seul |
| `run`, après la dernière étape | `measure` | `{"scope": "run", "elapsed_us": <somme des durées des étapes>}` : l'émission des événements, que ralentit un lecteur lent, n'y entre pas |
| `run`, après le dernier paquet (`writes`) | `db_state` | `{"state": {"record": {"rows", "min_id", "max_id", "digest": "fnv1a64:<16 hex>"}}}` |
| `cleanup` | `lifecycle` | `{"status": "end"}` |

L'événement `error` porte `category`, `phase` et `transient`. Il porte aussi `sql_state` sous PostgreSQL ou `engine_code` sous SQLite, avec le code étendu numérique, par exemple `1555` pour `SQLITE_CONSTRAINT_PRIMARYKEY`. Il porte enfin `constraint`, dérivé du code. Il ne porte pas de `message` : la trace d'une charge se compare telle quelle à celle du témoin (X1.3.d), et ne contient aucune valeur liée. Seules les durées (`measure`) varient d'un lancement à l'autre.

## Codes de sortie

| Code | Sens |
| --- | --- |
| 0 | charge terminée, état final ou lectures conformes, base supprimée |
| 1 | charge arrêtée : un paquet autre que l'incomplet refusé, le paquet incomplet validé ou refusé pour une autre raison, état final faux, relecture impossible, lecture en échec ou différente de son attente, ou base non supprimée |
| 2 | usage invalide : argument inconnu, manquant ou répété, scénario ou moteur inconnu, option d'un autre scénario ; `writes` : `--rows` hors de 1 à 2⁶³−1, `--batch-size` nul, `--incomplete-batch` hors des paquets ; `reads` : `--roots`, `--fanout` ou `--chunk` nul, `--roots × --fanout` ou `--chunk` au-delà de 2⁶³−1, mode inconnu. stdout reste vide |
| 3 | environnement absent : `ORM_TEST_POSTGRES_URL` absente ou vide sous PostgreSQL (stdout reste vide), base, table ou données initiales impossibles à créer |
