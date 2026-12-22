# Programme de charge

`doctrust-load` exécute une charge déterministe par l'API publique de `doctrust-dbal` sur une base fraîche, puis vérifie l'état final (docs/reference-php-et-memoire.md § X1.3). Il écrit une trace JSONL au format v1 de `tools/bench/README.md`, complété par l'événement `measure`. C'est le programme que lance `tools/bench/run.py load`.

```sh
cargo build --locked -p doctrust-load
target/debug/doctrust-load --engine sqlite --scenario writes --rows 20000 --batch-size 500 --incomplete-batch 7
cargo test --locked -p doctrust-load                           # unitaires et SQLite
cargo test --locked -p doctrust-load --features test-postgres  # + PostgreSQL réel
```

Les tests PostgreSQL demandent `ORM_TEST_POSTGRES_URL` (`sh tools/db/postgres-test.sh up`, puis `--env-file`). Sans la feature, ils sont compilés mais ignorés. En CI, `sh tools/ci/check.sh postgres` les lance avec ceux du pilote PostgreSQL.

Ce crate n'est pas un fichier miroir de Doctrine. Il ne figure pas dans `contracts/compat/php/file-map.json`, qui ne déclare que les fichiers propres aux crates du manifeste ; `crates/conformance` suit la même règle.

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

## Base fraîche

| Moteur | Base | Suppression |
| --- | --- | --- |
| `sqlite` | fichier `doctrust-load-<pid>-<ns>.sqlite`, neuf, dans le dossier temporaire (`TMPDIR`, `TMP`, `TEMP`) ; son chemin est écrit sur stderr | le fichier, son `-wal`, son `-shm` et son `-journal` |
| `postgres` | schéma `x13_<pid>_<ns>` de la base désignée par `ORM_TEST_POSTGRES_URL` ; son nom est écrit sur stderr | `DROP SCHEMA … CASCADE` |

- La base est supprimée même si la charge s'arrête en route. La garde `Drop` couvre une panique, mais un programme tué (`SIGKILL`) laisse sa base. `run.py load` couvre ce cas : il donne au programme un dossier temporaire à lui, supprimé après la charge, et reporte dans `report.json` le schéma PostgreSQL annoncé sur stderr quand la trace n'est pas complète (`leftover`, voir `tools/bench/README.md`).
- Le DSN est lu dans l'environnement seulement. Il n'apparaît ni dans les événements ni dans les diagnostics, car les erreurs du DBAL sont expurgées.

## Événements

L'identifiant de la trace (`case`) vaut `load.writes`. L'étape (`step`) est l'indice du paquet ; l'étape qui suit le dernier paquet porte la durée de la charge et l'état final.

| Phase, étape | Événement | `data` |
| --- | --- | --- |
| `setup` | `lifecycle` | `{"status": "start"}` |
| `setup` | `error` | échec du DBAL à la création du schéma PostgreSQL, à la connexion ou à la création de la table, puis arrêt (code 3). Un fichier SQLite impossible à créer arrête aussi le programme en code 3, mais sans événement `error` : c'est une erreur d'entrée-sortie, pas du DBAL, et seul stderr la décrit |
| `run`, paquet `i` validé | `result` | `{"affected": <lignes du paquet>, "commit_outcome": "committed"}` |
| `run`, paquet `i` refusé | `error`, puis `result` | l'erreur (ci-dessous), puis `{"commit_outcome": "rolled_back"}`, ou `"unknown"` si l'issue n'est pas établie |
| `run`, chaque paquet | `measure` | `{"scope": "batch", "elapsed_us": <durée du paquet>}` |
| `run`, après le dernier paquet | `measure` | `{"scope": "run", "elapsed_us": <somme des durées des paquets>}` : l'émission des événements, que ralentit un lecteur lent, n'y entre pas |
| `run`, après le dernier paquet | `db_state` | `{"state": {"record": {"rows", "min_id", "max_id", "digest": "fnv1a64:<16 hex>"}}}` |
| `cleanup` | `lifecycle` | `{"status": "end"}` |

L'événement `error` porte `category`, `phase` et `transient`. Il porte aussi `sql_state` sous PostgreSQL ou `engine_code` sous SQLite, avec le code étendu numérique, par exemple `1555` pour `SQLITE_CONSTRAINT_PRIMARYKEY`. Il porte enfin `constraint`, dérivé du code. Il ne porte pas de `message` : la trace d'une charge se compare telle quelle à celle du témoin (X1.3.d), et ne contient ni SQL ni valeur liée. Seules les durées (`measure`) varient d'un lancement à l'autre.

## Codes de sortie

| Code | Sens |
| --- | --- |
| 0 | charge terminée, état final conforme, base supprimée |
| 1 | charge arrêtée : un paquet autre que l'incomplet refusé, le paquet incomplet validé ou refusé pour une autre raison, état final faux, relecture impossible, ou base non supprimée |
| 2 | usage invalide : argument inconnu, manquant ou répété, scénario ou moteur inconnu, `--rows` hors de 1 à 2⁶³−1, `--batch-size` nul, `--incomplete-batch` hors des paquets. stdout reste vide |
| 3 | environnement absent : `ORM_TEST_POSTGRES_URL` absente ou vide sous PostgreSQL (stdout reste vide), base ou table impossible à créer |
