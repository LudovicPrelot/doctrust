# Lanceur de conformité

`tools/bench/run.py` exécute les cas de `contracts/fixtures/` contre un programme sous test et conserve ses traces (docs/reference-php-et-memoire.md § X1.2). Il n'utilise que la bibliothèque standard de Python.

```sh
python -I tools/bench/run.py contract --engine sqlite --layer dbal \
  --fixtures contracts/fixtures --out artifacts/X1.2/sqlite-dbal --program <exécutable>
sh tools/bench/tests/run_test.sh        # tests du lanceur, en conteneur
```

Pour la couche DBAL, le programme sous test est `doctrust-conformance` (crate `crates/conformance/`, X1.2.b) : `--program target/debug/doctrust-conformance` après `cargo build --locked -p doctrust-conformance`. Il crée une base fraîche par cas et exécute les opérations par l'API publique de `doctrust-dbal`. Son README décrit les événements qu'il émet, ses codes de sortie et ses écarts.

`endurance` et `compare` sont réservées à X1.4 et rendent 4. La comparaison des traces à l'attente du cas arrive en X1.2.c. Jusque-là, le rapport porte `"compared": false`.

## Protocole d'appel

Le lanceur démarre le programme une fois par cas, sans shell, avec une base fraîche à chaque fois :

```
<programme> [--program-arg…] --engine <sqlite|postgres> --fixtures <racine du corpus> --case <chemin du cas>
```

- Le programme est cherché par `shutil.which`, puis lancé à partir du chemin résolu. Sous Windows, un `.bat` ou un `.cmd` est refusé (code 2), parce que cmd.exe réinterpréterait les arguments.
- Il hérite de l'environnement du lanceur. Le DSN PostgreSQL passe par `ORM_TEST_POSTGRES_URL`, jamais par l'argv.
  - Un argument qui porte un secret est refusé (code 2). Les formes reconnues sont celles que masque `tools/evidence/run.sh` : mot de passe d'URL, `password=…`, `--…password…`, jeton `Bearer` ou `Basic`, et valeur d'une variable au nom de secret ou d'`ORM_TEST_POSTGRES_URL`.
  - Ces secrets sont masqués (`***`) dans `stderr/<id>.log`, le fichier entier d'un coup.
  - Une ligne de trace qui en contient un est classée `invalid` et n'est pas recopiée.
- stdout ne porte que des événements. Les diagnostics vont sur stderr, lu au fil de l'eau et conservé dans `stderr/<id>.log`.
- Un délai borne chaque cas : `--timeout`, fini et positif, 60 s par défaut. Le programme tourne dans son propre groupe de processus. Au délai, l'arbre entier est tué puis attendu :
  - sous POSIX, `killpg`, qui atteint aussi un petit-enfant gardant les tubes ;
  - sous Windows, `taskkill /T`.
- Sous Windows, un descendant dont le parent direct est déjà sorti n'est plus rattaché à l'arbre. Le lanceur rend quand même la main en quelques secondes après le délai, avec la raison « un descendant garde la sortie ouverte », mais ce processus peut survivre.

## Événements, format v1

Chaque événement tient sur une ligne JSON en UTF-8, terminée par `\n` (`\r\n` est toléré). Une ligne ne dépasse pas `--max-line-bytes`, 8 Mio par défaut. Le JSON est strict : `NaN` et `Infinity` sont refusés (la forme canonique est `{"float": "NaN"}`), de même que les clés en double, les entiers de plus de 4 300 chiffres et l'imbrication excessive.

```json
{"v": 1, "case": "dbal.commit.deferred-foreign-key-refused", "phase": "run", "step": 3, "event": "error",
 "data": {"category": "constraint_violation", "phase": "commit", "constraint": "foreign_key", "sql_state": "23503", "transient": false}}
```

| Champ | Règle |
| --- | --- |
| `v` | `1` |
| `case` | l'ID du cas lancé |
| `phase` | `setup`, puis `run`, puis `cleanup`, sans retour en arrière |
| `step` | indice de l'opération du cas (entier ≥ 0, non décroissant). Obligatoire en `run`, interdit ailleurs |
| `event` | l'un des cinq types ci-dessous |
| `data` | objet propre au type ; aucun autre champ n'est admis |

| `event` | `data` |
| --- | --- |
| `lifecycle` | `{"status": "start"}` ouvre la trace en `setup` ; `{"status": "end"}` la ferme en `cleanup`, et rien ne suit |
| `tx_state` | `{"depth": n}` : niveau d'imbrication observé après l'opération |
| `db_state` | `{"state": {<table>: {...}}}` : état lu par une connexion neuve |
| `result` | au moins un champ parmi `affected`, `rows`, `key`, `connection`, `commit_outcome` |
| `error` | `category` et `phase` (phase de l'erreur : `commit`, `execute`…), et facultativement `constraint`, `sql_state`, `engine_code`, `transient` (booléen), `message` |

Les valeurs suivent la canonicalisation de `contracts/fixtures/README.md`. Le lanceur contrôle la forme des événements ; leur contenu est comparé à l'attente en X1.2.c.

## Trace et rapport

Une trace est `complete` seulement si toutes ses lignes sont valides, si `lifecycle end` a été reçu et si le code de sortie vaut 0. Sinon, la première anomalie rencontrée la classe :

| `trace` | Cause |
| --- | --- |
| `invalid` | JSON ou UTF-8 invalide, type ou champ inconnu, `data` incomplet, cas étranger, ordre des phases ou des étapes violé, secret recopié |
| `truncated` | dernière ligne sans fin de ligne, le programme ayant terminé normalement |
| `oversized` | ligne plus longue que la limite, jamais chargée en entier |
| `timeout` | délai dépassé, y compris stdout fermé sans fin du processus : l'arbre est tué. Une ligne coupée par l'arrêt est citée dans `problem` |
| `killed` | programme tué par un signal (POSIX) ; une ligne coupée est citée de même |
| `failed` | code de sortie non nul |
| `partial` | flux terminé sans `lifecycle end` |

Les cas retenus sont les fichiers `<fixtures>/<layer>/*.json` dont `engines` contient le moteur, triés par ID. Comme dans `tools/fixtures/validate.py`, l'ID fixe le chemin : `dbal.savepoint.rollback-child` est rangé dans `dbal/savepoint.rollback-child.json`. Un écart rend le code 3 et exclut les doublons.

`--out` doit être absent ou vide. Il reçoit :
- `traces/<id>.jsonl` : les lignes valides lues avant la première anomalie ;
- `stderr/<id>.log`, secrets masqués ;
- `report.json` :
  - le moteur, la couche et l'argv du programme tel qu'il a été donné, sans l'environnement ;
  - `aborted`, la raison d'un arrêt avant le dernier cas, sinon `null` ;
  - pour chaque cas : `trace`, `events`, `exit_code` ou `signal`, `timed_out`, `duration_ms`, `stderr_bytes` et `problem` (`line` et `reason`).

| Code | Sens |
| --- | --- |
| 0 | toutes les traces sont complètes |
| 1 | au moins une trace anormale |
| 2 | usage invalide : argument, délai non fini, cas inconnu, `--out` non vide, secret dans l'argv, `.bat` ou `.cmd` sous Windows |
| 3 | environnement absent : programme introuvable ou non lançable (rapport partiel écrit), fixtures absentes, illisibles ou mal rangées |
| 4 | commande non disponible (`endurance`, `compare` : X1.4) |
| 70 | erreur interne du lanceur, distincte d'une trace anormale |
