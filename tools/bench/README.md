# Lanceur de conformité

`tools/bench/run.py` exécute les cas de `contracts/fixtures/` contre un programme sous test, conserve ses traces et les compare à l'attente versionnée de chaque cas (docs/reference-php-et-memoire.md § X1.2). Il n'utilise que la bibliothèque standard de Python.

```sh
python -I tools/bench/run.py contract --engine sqlite --layer dbal \
  --fixtures contracts/fixtures --out artifacts/X1.2/sqlite-dbal --program <exécutable>
sh tools/bench/tests/run_test.sh        # tests du lanceur et du comparateur, en conteneur
```

Pour la couche DBAL, le programme sous test est `doctrust-conformance` (crate `crates/conformance/`, X1.2.b) : `--program target/debug/doctrust-conformance` après `cargo build --locked -p doctrust-conformance`. Il crée une base fraîche par cas et exécute les opérations par l'API publique de `doctrust-dbal`. Son README décrit les événements qu'il émet, ses codes de sortie et ses écarts.

`endurance` et `compare` sont réservées à X1.4 et rendent 4.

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

Les valeurs suivent la canonicalisation de `contracts/fixtures/README.md`. Le lanceur contrôle la forme des événements, puis compare leur contenu à l'attente du cas.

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

Les cas retenus sont les fichiers `<fixtures>/<layer>/*.json` dont `engines` contient le moteur, triés par ID. Comme dans `tools/fixtures/validate.py`, l'ID fixe le chemin : `dbal.savepoint.rollback-child` est rangé dans `dbal/savepoint.rollback-child.json`. Un écart rend le code 3 et exclut les doublons. Le code 3 sanctionne aussi, avant tout lancement :
- un cas sans liste `operations` d'objets ;
- un `expect` sans la forme que lit le comparateur, à savoir un objet dont :
  - `rows` et les tables de `state` portent `order`, `columns` et `values` ;
  - `state` et chaque état de `state_one_of` (une liste) nomment au moins une table ;
  - `sql_state` n'est indexé que par `postgres`, et `engine_code` que par `sqlite`, chacun vers un texte.

La validation complète du corpus reste celle de `tools/fixtures/validate.sh`.

## Comparaison à l'attente

Chaque trace, même anormale, est comparée aux `expect` des opérations du cas, selon `contracts/fixtures/README.md` § Comparaison. Ce qu'elle n'a pas atteint compte comme non observé.

- **L'attente fait foi.** Seuls les champs attendus sont comparés ; `message`, un code moteur non attendu ou une table en plus dans l'état sont ignorés.
- **Une attente non observée est un écart (`missing`), jamais un succès.** Cela vaut aussi pour `columns` d'un résultat vide, que le DBAL n'expose pas (écart connu de `doctrust-conformance`).
- **Les événements d'une opération portent son indice (`step`).** Dans une étape, la dernière profondeur et le dernier état font foi, et la première erreur est retenue. Un champ observé deux fois rend l'observation ambiguë : c'est un écart.
- **Les variantes moteur sont explicites.** `sql_state.postgres` et `engine_code.sqlite` sont vérifiés dans leur moteur, contre `sql_state` et `engine_code` de la trace. La variante d'un autre moteur est listée `not_applicable`.

| Attente | Observation | Comparaison |
| --- | --- | --- |
| `affected`, `key`, `connection`, `commit_outcome` | champ de `result` | égalité canonique stricte : `1`, `1.0` et `true` diffèrent, l'échelle d'un `decimal` compte |
| `depth` | `tx_state` | égalité |
| `rows` | `result.rows` | `columns` dans l'ordre, puis `values` : `sequence` compare la séquence, `multiset` ignore l'ordre et garde les doublons |
| `state` | `db_state` | chaque table attendue, comparée comme `rows` |
| `state_one_of` | `db_state` | l'un des états admis, en entier |
| `error` | `error` | `category`, `phase`, `constraint` et `transient` s'ils sont attendus, puis les variantes du moteur |
| attentes ORM (`entity`, `managed`…) | aucun événement v1 | `missing` jusqu'à R4.5 |

Écarts sans attente (`unexpected`) :
- une `error` sur une opération dont l'attente ne prévoit pas d'erreur (chemin `/operations/<i>`) ;
- une `error` en phase `setup`, pendant le chargement du jeu (chemin `/fixture`) ;
- une `error` en phase `cleanup`, pendant la suppression de la base (chemin `""`, la racine du cas), rapportée après les opérations ;
- un événement d'une étape au-delà des opérations du cas. Une seule entrée est créée, pour la première de ces étapes, et son motif donne leur total.

Les erreurs de `setup` et de `cleanup` sont bornées de la même façon : une seule entrée par phase, pour la première erreur, dont le motif donne leur total.

Chaque attente contrôlée est repérée par un JSON Pointer depuis la racine du cas, par exemple `/operations/2/expect/error/category`. Son statut vaut `match`, `mismatch`, `missing`, `unexpected` ou `not_applicable`.

Le premier écart utile est le premier dans l'ordre des opérations. Une erreur en `setup` passe devant tout, une erreur en `cleanup` passe après tout. Dans une opération, l'ordre est le suivant :
1. l'erreur ;
2. les champs observés deux fois ;
3. `commit_outcome`, `affected`, `key`, `connection`, `rows`, `depth`, `state`, `state_one_of` ;
4. les attentes sans événement v1 (ORM).

Une erreur inattendue vient en tête parce qu'elle explique ce qui manque ensuite.

Le premier écart porte :
- le chemin précis, par exemple `/operations/0/expect/rows/values/1`. Une ligne observée en trop désigne le tableau (`…/rows/values`), et son indice figure dans le motif ;
- l'étape, le statut et le motif ;
- des extraits JSON de l'attendu et de l'observé. Quand une ligne diffère, l'extrait est cette ligne ; quand c'est un bloc entier qui manque (`rows`, `state`), l'extrait est l'attente complète. Pour `state_one_of`, l'attendu est la liste des états admis, et l'observé est l'état restreint aux tables qu'ils nomment. Les extraits sont bornés à 512 caractères et leurs secrets sont masqués.

## Sorties

`--out` doit être absent ou vide. Il reçoit :
- `traces/<id>.jsonl` : les lignes valides lues avant la première anomalie ;
- `stderr/<id>.log`, secrets masqués ;
- `report.json` :
  - le moteur, la couche et l'argv du programme tel qu'il a été donné, sans l'environnement ;
  - `aborted`, la raison d'un arrêt avant le dernier cas, sinon `null` ;
  - pour chaque cas : `trace`, `events`, `exit_code` ou `signal`, `timed_out`, `duration_ms`, `stderr_bytes`, `problem` (`line` et `reason`), et `comparison` ;
  - `comparison` contient `verdict` (`conforming` ou `divergent`), `checked`, `diverging`, `first_diff` (`path`, `step`, `status`, `expected`, `observed`, `reason`) et `expectations`. Ce dernier liste chaque attente contrôlée : `path`, `step`, `status`, plus `reason` en cas d'écart ;
  - `summary` : `cases`, `complete`, `abnormal`, `compared: true`, `conforming`, `divergent`.

| Code | Sens |
| --- | --- |
| 0 | toutes les traces sont complètes et conformes à l'attente |
| 1 | au moins une trace anormale ou divergente |
| 2 | usage invalide : argument, délai non fini, cas inconnu, `--out` non vide, secret dans l'argv, `.bat` ou `.cmd` sous Windows |
| 3 | environnement absent : programme introuvable ou non lançable (rapport partiel écrit), fixtures absentes, illisibles ou mal rangées, cas sans `operations` ou dont un `expect` n'a pas la forme lue par le comparateur (voir § Trace et rapport) |
| 4 | commande non disponible (`endurance`, `compare` : X1.4) |
| 70 | erreur interne du lanceur, distincte d'une trace anormale |
