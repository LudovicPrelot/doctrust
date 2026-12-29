# Lanceur de conformité

`tools/bench/run.py` exécute les cas de `contracts/fixtures/` contre un programme sous test, conserve ses traces et les compare à l'attente versionnée de chaque cas (docs/reference-php-et-memoire.md § X1.2). Sa sous-commande `load` exécute les charges de X1.3 et vérifie leur état final (§ Charges). `witness` rejoue une charge sur doctrust et sur le témoin SQLx, et n'admet la comparaison que si leurs sorties sont identiques (§ Témoin pilote direct). `endurance` rejoue un profil versionné en répétitions appariées sur un build release (§ Endurance), en observant la mémoire de chaque run (§ Observation mémoire). `compare` confronte deux séries d'endurance sans rejouer aucune charge (§ Comparaison de séries). Le lanceur n'utilise que la bibliothèque standard de Python.

```sh
cargo build --locked -p doctrust-conformance   # programme par défaut : target/debug/doctrust-conformance
python -I tools/bench/run.py contract --engine sqlite --layer dbal \
  --fixtures contracts/fixtures --known-gaps tools/bench/known-gaps.json --out artifacts/X1.2/sqlite-dbal
sh tools/bench/tests/run_test.sh               # tests du lanceur et du comparateur, en conteneur
```

Sans `--known-gaps`, tout écart rend le code 1. Avec la liste versionnée, seuls les écarts nouveaux, ou les écarts connus qui ne sont plus observés tels quels, rendent 1 (§ Écarts connus). La CI rejoue ces deux commandes, SQLite et PostgreSQL, avec la liste.

Sous PostgreSQL, l'URL vient de l'instance de test jetable, par `--env-file`, jamais par l'argv :

```sh
sh tools/db/postgres-test.sh up
docker run --rm --network doctrust-test --env-file "$(sh tools/db/postgres-test.sh env)" \
  -v doctrust-target:/t:ro -v "$PWD":/w -w /w python:3.13-slim \
  python -I tools/bench/run.py contract --engine postgres --layer dbal \
  --fixtures contracts/fixtures --known-gaps tools/bench/known-gaps.json \
  --out artifacts/X1.2/postgres-dbal --program /t/debug/doctrust-conformance
sh tools/db/postgres-test.sh down
```

Le programme sous test est `doctrust-conformance` (crate `crates/conformance/`, X1.2.b), pris par défaut à `target/debug/doctrust-conformance` ; `--program` en désigne un autre. Il crée une base fraîche par cas et exécute les opérations par l'API publique de `doctrust-dbal`. Son README décrit les événements qu'il émet, ses codes de sortie et ses écarts.

`--layer orm` rend 4 sans rien écrire : aucun programme ne rejoue les cas ORM avant R4.5.

## Protocole d'appel

Le lanceur démarre le programme une fois par cas, sans shell, avec une base fraîche à chaque fois :

```
<programme> [--program-arg…] --engine <sqlite|postgres> --fixtures <racine du corpus> --case <chemin du cas>
```

- Le programme est cherché par `shutil.which`, puis lancé à partir du chemin résolu. Sous Windows, un `.bat` ou un `.cmd` est refusé (code 2), parce que cmd.exe réinterpréterait les arguments.
- Il hérite de l'environnement du lanceur. Le DSN PostgreSQL passe par `ORM_TEST_POSTGRES_URL`, jamais par l'argv. `--engine postgres` sans cette variable, ou avec une valeur vide ou faite d'espaces, rend 3 avant tout lancement.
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
  - `sql_state` n'est indexé que par `postgres`, et `engine_code` que par `sqlite`, chacun vers un texte ;
- un `requires` qui n'est pas une liste de textes.

La validation complète du corpus reste celle de `tools/fixtures/validate.sh`.

## Cas ignorés

Un cas déclare dans `requires` les capacités dont il dépend. Le lanceur tient la table des capacités qu'un moteur n'offre pas (`UNSUPPORTED` dans `run.py`) : le programme sous test ne peut pas se dispenser d'un cas.

| Moteur | Capacité absente | Raison | Cas concerné |
| --- | --- | --- | --- |
| `sqlite` | `fault-injection` | SQLite embarqué : pas de lien à perdre pendant COMMIT (écart documenté de R3.3, `tests/contracts/dbal.rs`) | `dbal.commit.connection-lost` |

Un cas ignoré n'est pas lancé : il n'a ni trace ni `stderr`. Son entrée du rapport se réduit à `id`, `file`, `status: "ignored"`, `requires` (les capacités manquantes) et `reason`. Il ne compte jamais comme conforme, et il ne rend pas non plus le code non nul.

## Sélection et complétude

Sans `--case`, la sélection couvre tout le corpus du moteur (`selection.mode` vaut `full`). Un `--case` qui ne nomme pas tout ce corpus la rend partielle (`partial`) : les cas choisis sont lancés et comparés, mais le rapport ne fait pas foi, et le code vaut 1 avec le message « rapport incomplet ». La sélection est jugée sur son contenu : des `--case` qui nomment chaque cas du moteur forment une sélection complète.

Une fois écrit, `report.json` est relu. Il est incomplet, code 1, si :
- un cas sélectionné est absent ou figure plusieurs fois, ou un cas hors sélection y figure ;
- un cas n'a pas de statut connu, ou un cas ignoré n'a pas de raison ;
- un cas lancé n'a contrôlé aucune attente (`comparison.checked` < 1) ;
- tous les cas sélectionnés sont ignorés.

## Écarts connus

`--known-gaps <fichier>` admet des divergences déjà connues du produit, déclarées dans une liste versionnée : `tools/bench/known-gaps.json`. Ainsi, la CI rejoue le corpus sans être rouge en permanence, et elle échoue sur tout écart nouveau.

```json
{"schema_version": 1, "gaps": [
  {"engine": "sqlite", "layer": "dbal", "case": "dbal.commit.deferred-foreign-key-refused",
   "path": "/operations/4/expect/rows/columns", "status": "missing", "observed": null,
   "reason": "…", "ticket": null}
]}
```

Chaque entrée porte exactement les clés suivantes :
- `engine`, `layer` et `case` ;
- `path` : l'attente, sous `/operations/`, qui doit exister dans le cas ;
- `status` : `mismatch`, `missing` ou `unexpected`, comme dans `first_diff` ;
- `observed` : l'extrait observé de `first_diff`, ou `null` ;
- `reason` : un texte non vide ;
- `ticket` : `CLE-123` ou `null`.

Un cas est un écart connu s'il remplit trois conditions :
- il est `divergent`, donc avec une trace complète ;
- il a un seul écart (`comparison.diverging` vaut 1) ;
- son premier écart a le même chemin, le même statut et le même extrait observé que l'entrée.

Une régression au même endroit, par exemple une autre valeur lue, n'est donc pas couverte.

Le rapport le laisse `divergent` et y ajoute `known_gap` (`path`, `status`, `observed`, `reason`, `ticket`). Seuls les cas sélectionnés sont confrontés à la liste.

Une entrée du moteur lancé qui n'est pas retrouvée telle quelle rend 1, avec le message « écart connu non retrouvé ». Trois situations y mènent :
- le cas est devenu conforme : l'écart est résolu, et l'entrée doit être retirée ;
- la trace est anormale ;
- le cas montre un autre écart, ou plusieurs.

La liste suit donc le produit dans les deux sens.

La liste est lue avant tout lancement, et rend 3 si elle est :
- illisible ;
- mal formée (version, clé inconnue ou manquante, valeur hors forme) ;
- en doublon (même moteur, couche et cas) ;
- contraire au corpus : pour le moteur et la couche lancés, un cas absent du corpus du moteur, ou ignoré par lui.

Les tests du lanceur chargent la liste versionnée contre le vrai corpus, sur les deux moteurs.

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
- `report.json`, au format `schema_version: 3` :
  - le moteur, la couche et l'argv du programme tel qu'il a été donné, sans l'environnement ;
  - `environment` : `os`, `os_release`, `machine`, `python`, `program_sha256` (empreinte du programme résolu, `null` s'il est illisible) et `postgres_url`, qui vaut `"fournie"` ou `null`, jamais l'URL ;
  - `selection` : `mode` (`full` ou `partial`) et `cases`, les IDs sélectionnés ;
  - `known_gaps` : `null` sans `--known-gaps`, sinon `file`, `sha256` (empreinte de la liste lue), `matched` (IDs des écarts connus retrouvés) et `unmatched` (`id` et `reason` de chaque entrée non retrouvée) ;
  - `aborted`, la raison d'un arrêt avant le dernier cas, sinon `null` ;
  - pour chaque cas lancé : `status` (`conforming`, `divergent` si la trace est complète, `abnormal` sinon), `trace`, `events`, `exit_code` ou `signal`, `timed_out`, `duration_ms`, `stderr_bytes`, `problem` (`line` et `reason`), `comparison` et, pour un écart connu retrouvé, `known_gap`. Un cas ignoré a la forme décrite au § Cas ignorés ;
  - `comparison` contient `verdict` (`conforming` ou `divergent`), `checked`, `diverging`, `first_diff` (`path`, `step`, `status`, `expected`, `observed`, `reason`) et `expectations`. Ce dernier liste chaque attente contrôlée : `path`, `step`, `status`, plus `reason` en cas d'écart ;
  - `summary` : `cases`, le nombre de cas rapportés (moins que `selection.cases` si `aborted` est renseigné) ; `conforming`, `divergent`, `abnormal` et `ignored`, qui comptent les statuts et dont la somme vaut `cases` ; `complete`, les cas lancés dont la trace est complète ; `known`, les cas divergents d'un écart connu retrouvé (comptés aussi dans `divergent`) ; `compared: true`. Un cas anormal dont les attentes concordent n'est compté ni conforme ni divergent.

| Code | Sens |
| --- | --- |
| 0 | sélection complète, rapport complet, chaque cas lancé a une trace complète et conforme ou montre un écart connu, et chaque écart connu du moteur est retrouvé (les cas ignorés n'y font pas obstacle) |
| 1 | au moins une trace anormale ou divergente hors écart connu, un écart connu non retrouvé, ou un rapport incomplet, dont un `--case` qui ne couvre pas tout le corpus du moteur |
| 2 | usage invalide : argument, délai non fini, cas inconnu, `--out` non vide, secret dans l'argv, `.bat` ou `.cmd` sous Windows |
| 3 | environnement absent : programme introuvable ou non lançable (rapport partiel écrit), `ORM_TEST_POSTGRES_URL` absente sous PostgreSQL, fixtures absentes, illisibles ou mal rangées, cas sans `operations`, `requires` mal formé, `expect` sans la forme lue par le comparateur (voir § Trace et rapport), ou liste `--known-gaps` illisible, mal formée ou contraire au corpus (§ Écarts connus) |
| 4 | couche non disponible : `--layer orm` (R4.5) |
| 70 | erreur interne du lanceur, distincte d'une trace anormale |

## Écarts attendus sur le corpus

Le rapport les montre tant qu'ils ne sont pas corrigés ; ils ne sont pas masqués. Rejeu du corpus DBAL (14 cas) : SQLite donne 11 conformes, 2 divergents et 1 ignoré ; PostgreSQL donne 12 conformes et 2 divergents. Sans `--known-gaps`, le code vaut donc 1 sur les deux moteurs. Ces quatre écarts ont la même cause et sont déclarés dans `tools/bench/known-gaps.json` : avec la liste, le code vaut 0 tant qu'ils sont observés tels quels. Une correction impose de mettre la liste à jour dans le même changement.

| Cas | Moteur | Premier écart | Cause |
| --- | --- | --- | --- |
| `dbal.results.empty-vs-null-row` | tous | `/operations/1/expect/rows/columns` | le DBAL n'expose pas les colonnes d'un résultat vide (écart connu de `doctrust-conformance`) |
| `dbal.commit.deferred-foreign-key-refused` | tous | `/operations/4/expect/rows/columns` | même cause : la lecture après le COMMIT refusé est vide. Sous SQLite, elle voyait encore la ligne refusée jusqu'à DOCT-116, qui clôt la transaction restée ouverte |

## Charges

`load` lance une fois le programme de charge (`crates/load/`, `target/debug/doctrust-load` par défaut) et vérifie sa trace (docs/reference-php-et-memoire.md § X1.3). Cinq scénarios existent :

- `writes` : écritures par lots, une transaction par paquet, et un paquet incomplet facultatif, annulé en entier ;
- `reads` : une page de 100 racines, l'export incrémental de toutes les racines par clé, et la jointure de la page à ses enfants, avec le SQL émis, les allers-retours, les lignes et les octets de chaque lecture. `--mode buffered` en fait un témoin diagnostique à résultats complets en mémoire ;
- `worker` : un worker durable traite des lots (une écriture, une lecture) à débit fixé, jusqu'à quatre en même temps dans un seul processus. Une violation de contrainte tous les 20 lots et un abandon de lecture tous les 25 ; après chaque échec, un nouvel emprunt doit travailler, et le pool doit retrouver toutes ses sessions ;
- `slow-consumer` : le même worker, sans faute, dont le lecteur prend ses 64 lignes au rythme de `--consumer-delay-us` par ligne, à échéances absolues, pendant que les écritures des autres lots continuent ;
- `growth` : `writes` sans faute, à charge utile de `--payload` octets par entrée, pour l'insertion à volume croissant.

**Périmètre.** Les charges n'exercent que le DBAL. Elles vérifient des sorties et relèvent des durées, sans les juger. Principales parties reportées :

- R4.3, R4.4 et R4.5 apportent les lectures relationnelles de l'ORM (collections sœurs, stratégie de chargement), le contrat de commit du flush et le suivi des entités ;
- D5 apporte le service HTTP. L'essai X1 de D5.2 sépare la latence du moteur du coût du transport ;
- X1.4 apporte la mesure (build release, répétitions, écarts, ressources) et la comparaison au dernier binaire validé ;
- P1.3 apporte la comparaison PHP optimisée.

La liste complète, avec la tâche qui reprend chaque partie, est au § X1.3 de docs/reference-php-et-memoire.md, sous Reporté.

**Variables au nom de secret.** Le lanceur refuse, sans la recopier, toute ligne de trace qui contient la valeur d'une variable au nom de secret ou d'`ORM_TEST_POSTGRES_URL`, dès 4 caractères : la trace devient invalide à cette ligne. Sur les runners Windows de GitHub, `PGPASSWORD` vaut `root`, et le SQL des lectures nomme la table `root` : toute charge `reads` y donne une trace invalide. Lancer le banc (`contract`, `load`, `witness`) sans variable au nom de secret dont la valeur peut figurer dans une trace ; sous PostgreSQL, l'URL reste fournie par `ORM_TEST_POSTGRES_URL`. Les tests du banc retirent ces variables de leur environnement (tools/bench/tests/hermetic.py).

```sh
cargo build --locked -p doctrust-load
python -I tools/bench/run.py load --engine sqlite --scenario writes --rows 100000 --batch-size 500 \
  --incomplete-batch 7 --out artifacts/X1.3/sqlite-writes
python -I tools/bench/run.py load --engine sqlite --scenario reads --roots 1000 --fanout 50 --chunk 250 \
  --out artifacts/X1.3/sqlite-reads
python -I tools/bench/run.py load --engine sqlite --scenario worker --requests 2000 --concurrency 4 --rate 500 \
  --keys 64 --corpus 1000 --out artifacts/X1.3/sqlite-worker
python -I tools/bench/run.py load --engine sqlite --scenario slow-consumer --requests 200 --concurrency 4 \
  --rate 100 --keys 64 --corpus 1000 --consumer-delay-us 500 --out artifacts/X1.3/sqlite-slow-consumer
python -I tools/bench/run.py load --engine sqlite --scenario growth --rows 2000 --batch-size 100 --payload 4096 \
  --out artifacts/X1.3/sqlite-growth
```

Sous PostgreSQL, l'URL passe par `--env-file`, comme pour `contract`.

- **Protocole d'appel.** `<programme> [--program-arg…] --engine <moteur> --scenario <scénario>`, puis `--driver sqlx` sous `load --driver sqlx` seulement, suivi des options du scénario dans cet ordre :
  - `writes` : `--rows <n> --batch-size <n> [--incomplete-batch <indice>]` ;
  - `reads` : `--roots <n> --fanout <n> --chunk <n> --mode <stream|buffered>` (le lanceur passe toujours le mode, `stream` par défaut) ;
  - `worker` : `--requests <n> --concurrency <1-4> --rate <lots/s> --keys <n> --corpus <n>` ;
  - `slow-consumer` : celles de `worker`, puis `--consumer-delay-us <µs>` ;
  - `growth` : `--rows <n> --batch-size <n> --payload <octets>`.

  Les options d'un scénario sont refusées dans les autres. Le lancement, le délai (`--timeout`, 600 s par défaut), l'arrêt forcé, la lecture au fil de l'eau et le masquage des secrets sont ceux de `contract`.
- **Base laissée.** Le programme reçoit un dossier temporaire à lui (`TMPDIR`, `TMP` et `TEMP`), créé par le lanceur et supprimé après la charge : la base SQLite d'un programme tué part avec lui. Un schéma PostgreSQL ne se supprime pas ainsi. Si la trace n'est pas complète, le lanceur reporte donc dans `leftover` le dernier schéma `x13_*` annoncé sur stderr, avec la commande `DROP SCHEMA IF EXISTS … CASCADE` à lancer, et l'écrit aussi sur sa propre sortie d'erreur.
- **Événements.** Format v1, plus quatre types admis dans une trace de charge seulement, qu'une trace de cas refuse :
  - `measure` : `{"scope": "batch" | "query" | "first_row" | "lot" | "lag" | "run", "elapsed_us": <entier ≥ 0>}`, ni autre champ ni autre valeur ;
  - `lot` : `{"write": "committed" | "rolled_back" | "unknown", "read": "complete" | "abandoned" | "failed", "rows", "recovered": <entiers ≥ 0>, "digest": "fnv1a64:<16 hex>"}`, ni autre champ ;
  - `pool` : `{"size", "open", "idle", "peak", "opened": <entiers ≥ 0>}`, ni autre champ ;
  - `read` : `{"query": "page" | "export" | "join", "mode": "stream" | "buffered", "sql": [<textes non vides>], "round_trips", "rows", "bytes": <entiers ≥ 0>, "digest": "fnv1a64:<16 hex>"}`, ni autre champ. Le SQL ne porte que des marqueurs : une apostrophe ou un chiffre hors marqueur `$n` rend la trace invalide, et le message ne recopie pas le SQL.

  Sous `--observe` seulement, deux types de plus : `engine` et `sample` (§ Observation mémoire). Sans `--observe`, ce sont des types inconnus, et la trace est invalide. Le README du programme décrit les événements de chaque étape et la source des compteurs.
- **Attente.** Le lanceur la calcule lui-même, sans le programme.
  - `writes` :
    - pour chaque paquet, `result` : `{"affected": <taille>, "commit_outcome": "committed"}`, ou `{"commit_outcome": "rolled_back"}` pour le paquet incomplet ;
    - `error` : aucune, sauf sur le paquet incomplet, où elle vaut `constraint_violation`, phase `execute`, `constraint: unique`, `transient: false`, avec `sql_state: 23505` sous PostgreSQL ou `engine_code: 1555` sous SQLite ;
    - l'état final, à l'étape qui suit le dernier paquet : nombre de lignes, identifiants extrêmes et empreinte FNV-1a 64 bits des lignes `"<id>\trecord-<id>\n"` des paquets validés, dans l'ordre des identifiants.
  - `growth` : comme `writes`, sans paquet incomplet, sur la table `growth`. Le libellé de l'entrée `id` est `record-<id>;` répété puis tronqué à `--payload` octets.
  - `reads` : pour chaque lecture, aucune `error` et l'événement `read` exact : SQL du moteur (`?` sous SQLite, `$1`, `$2` sous PostgreSQL), un aller-retour pour la page et la jointure, `roots // chunk + 1` pour l'export, lignes, octets (8 par entier, longueur UTF-8 d'un texte) et empreinte des lignes `"<v1>\t<v2>…\n"`. Les deux moteurs ont donc la même attente au marqueur près.
  - `worker` et `slow-consumer` (règles de `crates/load/README.md`) :
    - pour chaque lot `n`, `lot` exact : écriture `rolled_back` tous les 20 lots (`worker`), `committed` sinon ; lecture `abandoned` après 5 lignes tous les 25 lots (`worker`), `complete` sur 64 lignes sinon ; empreinte des lignes `"<id>\titem-<id>\n"` lues ; `recovered`, un par échec ;
    - `error` : aucune, sauf l'erreur de clé primaire de `writes` sur un lot de violation ;
    - l'état final de `slot` : nombre de clés, somme des compteurs et empreinte des lignes `"<id>\t<hits>\n"` ; chaque lot validé compte ses deux clés ;
    - le pool, jugé par une règle et non par égalité, car `open` et `peak` varient d'un lancement à l'autre : `size` égale à `--concurrency`, `idle` égal à `open` (toutes les sessions rendues), `opened` égal à `open` (aucune session remplacée), `open` et `peak` de 1 à `--concurrency`.
  - Le calcul précède le lancement et n'entre pas dans `--timeout`. Sa durée croît avec la charge : celle de l'export et de la jointure avec `--roots` et `--roots × --fanout`, celle de `writes` avec `--rows`, celle de `growth` avec `--rows × --payload`, celle du worker avec `--requests` et `--keys`. Aux bornes (2^63 − 1 identifiants), il ne finirait pas ; les charges de X1.3 restent sous le million de lignes.
- **Comparaison.** Chaque contrôle porte un chemin : `/batches/<i>/error`, `/batches/<i>/result` et `/state` pour `writes` et `growth` ; `/queries/<lecture>/error` et `/queries/<lecture>/read` pour `reads` ; `/lots/<i>/error`, `/lots/<i>/lot` (le lot `i+1`), `/state` et `/pool` pour `worker` et `slow-consumer`. Son statut d'écart vaut `missing`, `mismatch` (valeur différente, règle non tenue, ou valeur observée deux fois) ou `unexpected`. Chaque étape n'admet que ses types d'événements :
  - `writes` et `growth` : `error`, `result` et `measure` pour un paquet, `measure` et `db_state` pour l'état final ;
  - `reads` : `error`, `read` et `measure` pour une lecture, `measure` seul à l'étape finale ;
  - `worker` et `slow-consumer` : `error`, `lot` et `measure` pour un lot, `measure`, `pool` et `db_state` à l'étape finale ;
  - `lifecycle` seul en `setup` et en `cleanup`.

  Tout autre est inattendu, relevé une fois par étape et par type sous `/setup/<type>`, `/batches/<i>/<type>`, `/state/<type>`, `/queries/<lecture>/<type>`, `/lots/<i>/<type>`, `/run/<type>` ou `/cleanup/<type>`, comme toute étape au-delà de l'étape finale (`/steps/<n>`). Les écarts suivent l'ordre de la trace : le premier est celui du `setup` s'il y en a un, ceux du `cleanup` viennent en dernier. Les durées ne sont pas jugées ; la forme des mesures l'est, à part, par `indicators.problem`.
- **Sorties dans `--out`** (absent ou vide) : `traces/load.<scénario>.jsonl`, `stderr/load.<scénario>.log` et `report.json` (`schema_version: 1`), qui contient :
  - `command: load`, `engine`, `scenario`, `driver` (`doctrust` par défaut, ou `sqlx`), `observe` (`--observe` donné ou non), `parameters` (les options du scénario, sous leur nom à tiret bas : `incomplete_batch` vaut `null` s'il est absent, `mode` vaut `stream` par défaut), `program`, `environment` (comme `contract`) ;
  - `diagnostic` : `true` pour `reads` en mode `buffered`, témoin diagnostique à résultats complets en mémoire, `false` sinon ;
  - `expected_state` (tous les scénarios sauf `reads`) ou `expected_reads` (`reads`) ; pour `worker` et `slow-consumer`, `expected_faults` : `violations`, `abandons` et `recovered` attendus ;
  - `status` : `conforming`, `divergent` si la trace est complète, `abnormal` sinon, ou si l'observation a un problème, ou si une charge conforme par ailleurs a des mesures non sûres (`indicators.problem`) ;
  - `run` : `trace`, `events`, `exit_code` ou `signal`, `timed_out`, `duration_ms`, `stderr_bytes`, `problem`, et, sous `--observe` seulement, `memory`, la série du lanceur (§ Observation mémoire) ;
  - `comparison` : `verdict`, `checked`, `diverging`, `first_diff`, `differences` (20 au plus) et `observed_state` (l'état final unique de la trace, `null` pour `reads`). Elle ne voit ni `engine` ni `sample` ;
  - `observation` : `null` sans `--observe`, sinon `pid` et `engine` annoncés par le programme, `samples` (nombre d'échantillons) et `problem` (`null`, ou le premier problème, suivi du nombre des autres) ;
  - `measures` : `run_us`, puis `batches` et `batch_us` (`min`, `median` basse, `max`) pour `writes` et `growth`, `queries_us` (durée par lecture) pour `reads`, ou `lots`, `lot_us` et `lag_us` (même résumé des durées et des retards des lots) et `pool` (dernier état observé) pour `worker` et `slow-consumer`. Ce sont les durées brutes de X1.3, sur toutes les unités ;
  - `indicators` (X1.4.c, docs/reference-php-et-memoire.md § X1.4 point 3), ou `null` si le programme n'a pas pu être lancé. Ils sont tirés de la seule phase `run` de la trace masquée et, sous `--observe`, de la série du lanceur : jamais d'une donnée lue en base. Les percentiles se prennent au rang le plus proche (la ⌈q·n⌉-ième plus petite valeur, toujours une valeur observée ; le p50 est la médiane basse), sur les unités dont l'étape suit les `excluded` premières :
    - `unit`, `units` (unités mesurées) et `excluded` : le démarrage à froid et le préchauffage, soit le plus grand de 1 et du préchauffage d'`endurance` (100 lots, ou 10 % d'un worker de moins de 1 000 demandes ; aucun ailleurs). `reads` n'exclut rien ;
    - `unit_us` : `count`, `p50` et `p95` des durées des unités, ou `null` pour `reads`, dont les trois lectures sont de nature différente ;
    - `first_row_us` : le temps jusqu'à la première ligne (`measure first_row`, `crates/load/README.md`). Pour `worker` et `slow-consumer`, ses percentiles. Pour `reads`, sa valeur par lecture (`page`, `export`, `join`). `null` pour `writes` et `growth`, qui ne lisent pas ;
    - `lag_us` : les percentiles du retard des lots (`worker`, `slow-consumer`), ou `null` ;
    - `throughput` : `units_per_s`, les unités de la charge, préchauffage compris, divisées par sa durée (`measure run`) ; `null` sans durée ;
    - `peak_rss_bytes` : sous `--observe`, le plus haut du pic relevé par le lanceur et des `peak_bytes` des `sample` ; `null` sinon ;
    - `in_flight_max` : les lots simultanés au plus (`peak` du pool) pour `worker` et `slow-consumer` ; `null` ailleurs, où les unités se suivent une à une ;
    - `leased_max` : sous `--observe`, pour `worker` et `slow-consumer`, le plus haut `leased` des `sample` : les connexions que tiennent encore les autres lots quand l'un finit, le sien rendu. `null` sans `--observe`, et pour `writes`, `growth` et `reads`, où il vaut 0 par construction ;
    - `cancellations` : les lectures de lot abandonnées (`read: abandoned`), 0 ailleurs ;
    - `errors` : `total` et `categories`, le nombre d'événements `error` de la phase `run` par catégorie ;
    - `transactions` : `committed`, `rolled_back` et `unknown`, l'issue de l'écriture de chaque lot ou de chaque paquet (`commit_outcome`), ou `null` pour `reads` ;
    - `problem` : `null`, ou pourquoi les mesures ne portent pas des indicateurs sûrs. Chaque unité, aux étapes 0 à n − 1, doit avoir exactement une mesure de son unité et, pour un worker, une de son retard ; un temps jusqu'à la première ligne n'est relevé que pour une unité, jamais plus long qu'elle ; aucune autre portée, et une seule mesure `run`. Un problème rend `abnormal` une charge `conforming` ; une charge `divergent` le reste ;
  - `leftover` : `null`, ou la base que la charge a pu laisser : `schema` et `drop` (voir « Base laissée »), `directory` si le dossier temporaire résiste à la suppression.
- **Bilan.** Une ligne sur stdout : statut, charge, moteur, nombre d'événements, puis, s'il y a lieu, « témoin sqlx », « témoin diagnostique », l'état de la trace et sa raison, le problème des mesures, le problème d'observation et le premier écart.
- **Codes.**
  - 0 : trace complète et conforme, et, sous `--observe`, observation sans problème ;
  - 1 : trace anormale ou divergente, mesures non sûres, ou observation en défaut ;
  - 2 : usage invalide : option d'un autre scénario ou option requise absente, pilote inconnu ; `--rows` hors de 1 à 2⁶³−1 (identifiants `BIGINT`), `--batch-size` hors de 1 à 2⁶⁴−1, `--incomplete-batch` hors des paquets, `--payload` hors de 1 à 2²⁰ ; `--roots`, `--fanout` ou `--chunk` nul, `--roots × --fanout` ou `--chunk` au-delà de 2⁶³−1, mode inconnu ; `--requests` ou `--rate` hors de 1 à 10⁶, `--concurrency` hors de 1 à 4, `--keys` hors de 2 à 10⁶, `--corpus` hors de 64 à 10⁶, `--consumer-delay-us` hors de 1 à 10⁶ ; `--out` non vide, secret dans l'argv, `.bat` ou `.cmd` sous Windows ;
  - 3 : programme introuvable ou non lançable, `ORM_TEST_POSTGRES_URL` absente sous PostgreSQL, ou `--observe` sur un système autre que Linux et Windows (refus avant tout écrit) ;
  - 70 : erreur interne.

## Observation mémoire

`load --observe` et `witness --observe` suivent la mémoire du programme de charge pendant la charge (docs/reference-php-et-memoire.md § X1.4, point 2). La mémoire est relevée deux fois, de deux points de vue qui se contrôlent l'un l'autre.

```sh
python -I tools/bench/run.py load --engine sqlite --scenario worker --requests 2000 --concurrency 4 --rate 500 \
  --keys 64 --corpus 1000 --observe --out artifacts/X1.4/sqlite-worker-observe
```

- **Série du lanceur.** Dès le lancement, un fil relève le RSS et son pic sur le PID exact du processus lancé, toutes les 250 ms. La série court jusqu'à la fin du flux, ou jusqu'à la fin du processus si elle vient avant :
  - sous Linux, `VmRSS` et `VmHWM` de `/proc/<pid>/status` ;
  - sous Windows, `WorkingSetSize` et `PeakWorkingSetSize` par `K32GetProcessMemoryInfo`, sur un handle ouvert juste après le lancement.

  La série s'arrête avant que le processus soit tué ou attendu. Tant qu'elle court, son PID ne peut donc désigner aucun autre processus. Elle est datée depuis le lancement, l'instant où le processus existe.

  Seule une preuve de fin arrête la série d'elle-même : sous Linux, `/proc/<pid>/status` absent ou sans `VmRSS` (le noyau ne l'écrit que tant que le processus a sa mémoire) ; sous Windows, le handle signalé. Tout autre échec du relevé est un relevé impossible : fichier illisible, compteurs mal formés, handle refusé, attente ou `K32GetProcessMemoryInfo` en échec, avec son code d'erreur.

  Elle est en défaut sur un relevé impossible, sans aucun relevé, ou si plus de 1 000 ms séparent le lancement du premier relevé, deux relevés, ou le dernier relevé de la fin.
- **Échantillons du programme.** Lancé avec `--observe`, le programme émet `engine` juste après `lifecycle start`, puis un `sample` après chaque fin d'unité (`crates/load/README.md` § Observation mémoire) :
  - `engine` : `{"pid": <entier > 0>, "engine": "sqlite" | "postgres", "embedded": <booléen>, "source": "/proc/self/status" | "K32GetProcessMemoryInfo"}`, ni autre champ ;
  - `sample` : `{"at_us", "rss_bytes", "peak_bytes", "in_flight", "leased"}`, entiers ≥ 0, `peak_bytes` au moins `rss_bytes`, ni autre champ.
- **Contrôle** (`observation`). Il porte sur les lignes valides de la trace, et sur la série :
  - un seul `engine`, deuxième événement de la trace, en `setup` (ni après une autre ligne, ni en `run`), dont le `pid` est celui que le lanceur échantillonne : c'est le PID exact ;
  - son `engine`, son `embedded` (`true` sous SQLite seulement) et sa `source` (celle du système) conformes ;
  - exactement un `sample` par unité, juste après la mesure qui la clôt, à son étape : `batch` pour `writes` et `growth`, `query` pour `reads`, `lag` pour `worker` et `slow-consumer` ; aucun ailleurs ;
  - une série du lanceur sans défaut.

  Un problème rend la charge `abnormal` (code 1), même si sa comparaison est conforme. Le problème cite l'étape, le PID ou la série en cause.
- **`run.memory`** : `pid`, `source`, `interval_ms`, `samples` (`t_ms` depuis le lancement, `rss_bytes`, `peak_bytes`), `peak_bytes` (le plus haut pic relevé), `max_gap_ms` et `problem`.
- **Ce que l'observation ne change pas.** L'attente ne porte que sur la charge : `compare_load` ne voit ni `engine` ni `sample`. Le relevé du programme n'entre pas dans la durée de l'unité qu'il suit ; il entre dans celle de la charge (`run`) et, pour le worker, dans le retard des lots suivants (`lag`) (`crates/load/README.md` § Observation mémoire). `witness` laisse les deux types hors de l'identité des traces, comme le pool, car le PID et la mémoire diffèrent toujours d'un run à l'autre. Sans `--observe`, rien n'est relevé, et la trace reste celle de X1.3.
- **Systèmes.** Linux et Windows seulement. Ailleurs, macOS compris (choix de périmètre), `--observe` rend 3 avant tout écrit.

## Témoin pilote direct

`witness` rejoue une charge sur doctrust, puis sur le témoin SQLx (`load --driver sqlx`, `crates/load/README.md` § Témoin pilote direct), et garde les deux traces (docs/reference-php-et-memoire.md § X1.3, point 4). Il prend les options de `load`, sauf `--driver`.

```sh
python -I tools/bench/run.py witness --engine sqlite --scenario worker --requests 2000 --concurrency 4 \
  --rate 500 --keys 64 --corpus 1000 --out artifacts/X1.3/sqlite-witness-worker
```

- **Deux runs.** Chacun est un `load` complet, avec ses vérifications, son rapport et sa trace, dans `<out>/doctrust` puis `<out>/sqlx`. Les deux runs ont les mêmes options : seul `--driver sqlx` s'ajoute à l'argv du témoin. Un refus avant la charge (usage, environnement) arrête `witness` avec le code de `load`, sans `report.json` à la racine de `--out`.
- **Identité des sorties.** Les deux traces sont comparées rang par rang, au fil de la lecture, sans leur pool (`pool`) ni leur observation (`engine`, `sample`) : ils sont propres à chaque run, et déjà jugés dans chaque run. Une mesure (`measure`) n'y entre que par sa portée (`scope`) : nombre, étape et portée des mesures doivent coïncider, pas leurs durées, qui sont le coût comparé. Phase, étape, type et données doivent coïncider : résultats et erreurs de chaque unité, lignes, octets et empreintes lues, état SQL final. Un ordre différent est un écart, même si chaque run reste conforme.
  - Un écart vaut `missing` (un événement doctrust sans pendant chez le témoin), `unexpected` (un événement du témoin en plus) ou `mismatch`.
  - Il porte son rang (dès 0, pool et observation exclus), la phase, l'étape et le type de l'événement doctrust (ou du témoin, s'il manque), et les deux événements en extraits bornés, secrets masqués. Seuls les 20 premiers écarts sont gardés.
  - Après un événement en plus ou en moins, les rangs suivants sont décalés : seul le premier écart localise la cause.
- **Comparable.** La paire est `comparable` seulement si les deux runs sont `conforming` et leurs traces identiques. Sinon, elle est `not_comparable`, avec sa raison : un run non conforme, ou des sorties différentes.
- **Aucun écart sur des sorties différentes.** Seule une paire comparable reporte ses coûts (`costs`). Une paire non comparable n'en reporte aucun. Les ratios de durée et de mémoire sont calculés sur des répétitions, par `endurance` (§ Endurance).
- **Sorties dans `--out`** (absent ou vide) : `doctrust/` et `sqlx/`, ceux de `load`, puis `report.json` (`schema_version: 1`), qui contient :
  - `command: witness`, `event_format`, `engine`, `scenario`, `parameters` (ceux de `load`) ;
  - `status` : `comparable` ou `not_comparable`, et `reason` (`null` si comparable) ;
  - `runs` : par pilote, `status` et `exit_code` de son `load`, et les chemins de son `report` et de sa `trace`, relatifs à `--out` ;
  - `identity` : `identical`, `checked` (événements comparés), `diverging`, `first_diff`, `differences` (20 au plus) ;
  - `costs` : par pilote, les `measures` de son rapport, ou `null` si la paire n'est pas comparable.
- **Bilan.** Les deux lignes des runs, puis une ligne : statut, charge, moteur, raison s'il y a lieu, chemin du rapport.
- **Codes.**
  - 0 : paire comparable ;
  - 1 : paire non comparable ;
  - 2, 3 : refus de `load` avant la charge, ou `--out` non vide ; 3 aussi si un run n'a pu être lancé (son rapport est alors `abnormal`) ;
  - 70 : erreur interne.

## Endurance

`endurance` rejoue un profil de charge versionné en répétitions appariées : doctrust et le témoin SQLx, sur un build release, sous un manifeste. Chaque run est observé (docs/reference-php-et-memoire.md § X1.4, points 1, 2 et 4).

```sh
docker run --rm -e CARGO_TARGET_DIR=/target -v doctrust-target:/target -v doctrust-cargo:/usr/local/cargo/registry \
  -v "$PWD":/w -w /w rust:1.99.1-bookworm sh -c 'cargo build --release --locked -p doctrust-load && \
  python3 -I tools/bench/run.py endurance --profile worker-long --engine sqlite --runs 10 \
  --program /target/release/doctrust-load --out artifacts/X1.4/sqlite'
```

- **Options.** `--profile` et `--engine` sont obligatoires, avec `--out` (absent ou vide). `--runs` compte les répétitions appariées, de 2 à 100 (10 par défaut). `--seed` fixe l'ordre (1 par défaut). `--profiles` désigne le fichier de profils (`tools/bench/profiles.json` par défaut). `--program` vaut `target/release/doctrust-load` par défaut ; `--program-arg`, `--timeout` (par run) et `--max-line-bytes` sont ceux de `load`. Aucune option de charge (`--requests`, `--rows`…) n'est admise : le profil les fixe toutes.
- **Profils.** `tools/bench/profiles.json` porte une `version` entière et une table `profiles`. Chaque profil a un `scenario`, ses `parameters` et une `description`. Ses paramètres sont ceux de son seul scénario, entiers (sauf `mode`), et vérifiés comme ceux de `load`. Un profil modifié incrémente `version`.

  | Profil | Scénario | Charge |
  | --- | --- | --- |
  | `worker-long` | worker | 30 000 lots, 4 à la fois, 500 par seconde, 64 clés, corpus de 1 000 lignes : environ 60 s |
  | `slow-consumer` | slow-consumer | 2 000 lots, 4 à la fois, 100 par seconde, 500 µs par ligne lue |
  | `writes-100k` | writes | 100 000 entrées par paquets de 500, paquet 7 incomplet |
  | `reads-fanout-2`, `reads-fanout-50` | reads | 1 000 racines de 2 ou 50 enfants, export par paquets de 250, en flux |
  | `growth-64k` | growth | 1 000 entrées de 64 Kio par paquets de 100 |
  | `smoke` | worker | 400 lots, 4 à la fois, 500 par seconde : l'essai court de la CI |

- **Build release.** Avant tout run, le lanceur lit `<programme> [--program-arg…] --version` (`crates/load/README.md`). La ligne doit valoir `doctrust-load <version> (release)`. Un build `debug`, ou une ligne illisible, rend 3 sans rien lancer.
- **Ordre.** ⌈n/2⌉ répétitions commencent par doctrust et ⌊n/2⌋ par le témoin. Leur suite est mélangée par `random.Random(--seed)` : même graine, même ordre.
- **Répétitions.** Chaque run est un `load --observe` complet (§ Observation mémoire), dans `runs/<ii>-<pilote>/`, avec son rapport, sa trace, son stderr et sa série mémoire. Un run dont l'observation est en défaut n'est pas `conforming`. Une paire est `comparable` seulement si ses deux runs sont `conforming` et leurs traces identiques, au sens de `witness` (§ Témoin pilote direct). Sinon elle est `not_comparable` avec sa raison, et rien n'est calculé sur elle. Une série est interrompue (`aborted`) par un run refusé par `load` (code 2 ou 3) ou sans rapport, par un programme sorti en 2 ou 3 (charge refusée, base ou URL perdue : la suite ne vaudrait pas mieux), ou par un binaire dont l'empreinte n'est plus celle du manifeste (reconstruit pendant la série). La paire interrompue reste dans le rapport avec ses runs déjà faits.
- **Unités, préchauffage et démarrage à froid.** L'unité est le lot (`worker`, `slow-consumer`), le paquet (`writes`, `growth`) ou la lecture (`reads`), relevée par les mesures de sa portée (`lot`, `batch`, `query`). Le préchauffage compte 100 lots, ou 10 % des demandes d'un worker qui en compte moins de 1 000, et au moins un lot ; aucun ailleurs. Pour chaque pilote d'une paire comparable :
  - `cold_start.first_us` : la première unité ;
  - `warmup` : min, médiane basse et max des unités de préchauffage, ou `null` ;
  - `steady` : ceux des unités suivantes, la première exceptée, ou `null`. Les trois lectures de `reads` sont de nature différente : leur `steady` reste `null`.

  Le préchauffage reste dans la trace et dans sa vérification.
- **Indicateurs et fenêtres d'endurance** (§ X1.4 point 3), pour chaque pilote d'une paire comparable :
  - `indicators` : ceux du rapport de son run (§ Charges) ;
  - `windows` : la fenêtre `préchauffage`, puis dix fenêtres régulières. Chaque unité y entre avec sa durée et son `sample`, point après nettoyage : l'unité est finie et son bail rendu. Le `préchauffage` tient les unités exclues des percentiles (démarrage à froid et préchauffage) : il est publié, mais n'entre pas dans la dérive. Les unités suivantes, S en tout, forment les fenêtres 1 à 10, de même nombre d'unités à une près : coupes à ⌊k·S/10⌋, la fenêtre 10 finit sur la dernière unité. Chaque fenêtre donne `index`, `units` (première et dernière, numérotées dès 1), `span_us` (de la fin la plus tardive des unités qui la précèdent à celle des siennes ; `null` pour le préchauffage, et si les unités qui la précèdent finissent après les siennes) et `units_per_s`, `unit_us` (percentiles), `rss_bytes` (`median` basse et `max` de ses points après nettoyage), `peak_bytes` et `leased_max` (`null` hors worker, comme l'indicateur) ;
  - `drift` : `from: 1`, `to: 10`, les médianes des fenêtres 1 (la première stable) et 10, leur différence `delta_bytes` et leur rapport `ratio`. La dérive est publiée sans être jugée : les seuils relèvent de X1.5 ;
  - avec moins de 10 unités hors préchauffage, ni fenêtres ni dérive : `windows` et `drift` valent `null`, et `reason` dit pourquoi. C'est le cas de `growth-64k` (9 paquets) et des profils `reads` (3 lectures). `worker-long` a 10 fenêtres de 2 990 lots, `smoke` de 36, `slow-consumer` de 190, `writes-100k` de 19 ou 20 paquets.
- **Ratios appariés** (§ X1.4 point 4). Chaque paire comparable donne deux ratios doctrust / SQLx, tirés des `indicators` de ses deux runs : `peak_rss` (`peak_rss_bytes`) et `p95` (`unit_us.p95`). Sous 1, doctrust consomme moins ou va plus vite. La série les résume, mesure par mesure :
  - `median` : la médiane des ratios. Pour un nombre pair de paires, c'est le milieu des deux ratios centraux, et non la médiane basse des indicateurs, qui garderait toujours le plus favorable ;
  - `low` et `high` : l'intervalle de confiance à 95 %, par bootstrap. Les paires sont tirées avec remise 9 999 fois, et les bornes sont la 250e plus petite et la 250e plus grande des médianes obtenues. Le tirage part de `--seed` : même graine, même intervalle. Avec moins de deux paires, les bornes valent `null` ;
  - `pairs` : le nombre de ratios utilisés. `missing` : les répétitions comparables sans ratio, parce qu'une des deux valeurs manque ou est nulle. Les profils `reads`, de trois lectures, n'ont pas de p95 ;
  - `uncertain` : `true` sous dix ratios, avec sa `reason`. Le code de sortie n'en dépend pas.

  Sur dix paires, l'intervalle est approché : dans la simulation de `test_series.py`, il contient le vrai ratio dans environ 93 % des cas. Un intervalle qui contient 1 ne permet pas de conclure à un écart.
- **`manifest.json`**, écrit avant le premier run :
  - `profile` : nom, fichier, `version`, scénario, paramètres, description, et `sha256` du profil sérialisé de façon canonique ;
  - `engine`, `seed`, `runs` et `order`, l'ordre des pilotes de chaque répétition ;
  - `build` : argv du programme, `sha256` du binaire, `version` et `profile` lus par `--version` ;
  - `warmup` : unité et nombre ;
  - `schema` : le DDL que crée le programme pour ce scénario ;
  - `transport` : pour SQLite, un fichier du dossier temporaire privé de chaque run ; pour PostgreSQL, `host`, `port` et `sslmode` d'`ORM_TEST_POSTGRES_URL`, sans utilisateur ni mot de passe. Une URL qui ne se découpe pas sans risque rend 3 avant tout écrit : un « / », « ? » ou « # » non encodé dans l'utilisateur ou le mot de passe couperait l'autorité avant le « @ », et l'hôte lu serait l'utilisateur ;
  - `settings` : les réglages des pilotes, repris par le témoin. Sous SQLite : journal WAL, clés étrangères actives, file de 32 lignes, et `busy_timeout` de 60 s, que la charge fixe pour ses deux pilotes au lieu des 5 s du pilote (`crates/load/README.md` § Témoin pilote direct). Sous PostgreSQL : nom d'application et `search_path` du schéma frais de chaque run ;
  - `pool` : taille (1, ou `concurrency` d'un worker), emprunt borné à 5 s, et ce que font les deux pools : sessions ouvertes à la demande, aucune à l'avance. La première connexion de chaque pilote tombe donc dans son démarrage à froid ;
  - `process` : le processus mesuré, `doctrust-load` seul (`program`). `pid` dit comment il est désigné : par le PID du processus lancé, vérifié par l'événement `engine` de chaque run. `includes` liste ce qu'il contient : `client`, `doctrust-dbal`, `pilote`, et `SQLite embarqué` sous SQLite. `excludes` liste ce qui n'est pas compté : `serveur PostgreSQL` sous PostgreSQL, rien sous SQLite ;
  - `memory` : les deux relevés. `launcher` donne `source`, `interval_s` et `max_gap_ms` de la série du lanceur. `program` donne l'événement (`sample`), la mesure qu'il suit (`after` : `batch`, `query` ou `lag`) et la `source` que le programme doit annoncer sur ce système ;
  - `windows` : les fenêtres d'endurance, calculées sur le profil avant le premier run. `unit` et `regular` (10). `excluded` nomme la fenêtre exclue de la dérive : `name` (`préchauffage`), `units` (son nombre d'unités) et `covers` (démarrage à froid et préchauffage, ou « aucune unité » pour `reads`). `bounds` donne les bornes des dix fenêtres, ou `null` avec sa `reason`. `points`, `drift` et `percentiles` disent les règles appliquées ;
  - `statistics` : la statistique des ratios, annoncée avant toute mesure : sens du ratio, mesures, estimation, méthode de l'intervalle, confiance, nombre de rééchantillons, graine et nombre de paires d'une décision ;
  - `environment`, `timeout_s`, `max_line_bytes`.
- **`report.json`** (`schema_version: 1`) : `command: endurance`, `event_format`, `profile`, `engine`, `seed`, `runs`, `manifest`, puis :
  - `status` : `complete` (toutes les paires comparables), `incomplete` ou `aborted`, et `aborted`, la répétition, le pilote et la cause de l'interruption ;
  - `comparable_pairs` ;
  - `ratios` : par mesure (`peak_rss`, `p95`), le résumé des ratios appariés ;
  - `pairs` : pour chaque répétition, `index`, `order`, `status`, `reason`, `runs` (par pilote, `status`, `exit_code` et les chemins de son `report` et de sa `trace`, relatifs à `--out`), `identity` (`identical`, `diverging`, `first_diff`, et `digest`, le SHA-256 des sorties communes aux deux pilotes, `null` si elles diffèrent), puis `units`, `indicators`, `ratios` et `windows`, ou `null` si la paire n'est pas comparable. La paire interrompue vaut `status: aborted`, avec `reason`, ses seuls runs faits, `identity`, `units`, `indicators`, `ratios` et `windows` à `null` ; un chemin manquant vaut `null`.
- **Bilan.** Les lignes des runs, une ligne de ratios (médiane et intervalle, et la raison d'un résultat incertain), puis une ligne : statut, profil, moteur, paires comparables, interruption s'il y a lieu, chemin du rapport.
- **Codes.**
  - 0 : toutes les paires sont comparables ;
  - 1 : au moins une paire non comparable ;
  - 2 : usage invalide : option inconnue, dont une option de charge, `--runs` hors de 2 à 100, `--timeout` non fini ou nul, `--max-line-bytes` nul, profil inconnu ou invalide, `--out` non vide, secret dans l'argv, `.bat` ou `.cmd` sous Windows ; ou un run refusé en usage, par `load` ou par le programme ;
  - 3 : système sans relevé mémoire (autre que Linux et Windows), refusé avant le manifeste ; fichier de profils illisible, sans `version` entière ou sans table `profiles`, `ORM_TEST_POSTGRES_URL` absente ou qui ne se décrit pas sans risque sous PostgreSQL, programme introuvable, `--version` illisible, build debug ; ou une série interrompue par l'environnement : programme non lançable, run sans rapport, base ou URL perdue (programme sorti en 3), binaire reconstruit ;
  - 70 : erreur interne.

X1.4.b relève la mémoire de chaque run (§ Observation mémoire) et X1.4.c en tire les indicateurs et les fenêtres, sans rien juger. X1.4.d y ajoute les ratios appariés et leurs intervalles. Les seuils relèvent de X1.5.

## Comparaison de séries

`compare` confronte deux séries d'`endurance` déjà enregistrées, par exemple celles de deux binaires (docs/reference-php-et-memoire.md § X1.4, point 4). Il ne lance aucun programme.

```sh
python -I tools/bench/run.py compare --baseline artifacts/X1.4/baseline --candidate artifacts/X1.4/sqlite \
  --out artifacts/X1.5/sqlite
```

- **Options.** Toutes obligatoires : `--baseline` et `--candidate`, les dossiers `--out` de deux séries distinctes, et `--out`, absent ou vide. Rien ne règle la statistique : la graine est celle des deux séries.
- **Entrées.** Seuls le `manifest.json` et le `report.json` de chaque série sont lus ; le dossier `runs/` peut manquer. Une série enregistrée avant X1.4.d n'a pas d'empreinte de ses sorties (`identity.digest`) : elle est refusée et doit être rejouée.
- **Séries compatibles.** Doivent coïncider : le nom, le scénario et les paramètres du profil, le moteur, la graine, le nombre de répétitions, l'ordre des pilotes, le préchauffage et le schéma SQL. Sinon les séries sont refusées, et chaque champ en cause est cité avec ses deux valeurs. Les autres différences des manifestes (réglages, système, délais…) n'empêchent pas la comparaison : `differences` les liste, et c'est au lecteur de juger si elles expliquent un écart.
- **Répétitions.** La répétition i de la candidate est appariée à la répétition i de la référence. Elle est écartée (`discarded`), avec sa raison, si elle manque ou n'est pas comparable dans l'une des séries, ou si ses sorties n'ont pas la même empreinte dans les deux. Les sorties d'une lecture comprennent son texte SQL : si un binaire l'a changé, toutes les répétitions d'un profil `reads` sont écartées.
- **Ratios.** Pour chaque pilote, candidate / référence, avec la statistique d'`endurance` (§ Endurance, Ratios appariés). Le ratio de `doctrust` est le résultat. Celui de `sqlx`, qui ne passe pas par doctrust, sert de contrôle : s'il s'écarte de 1, la machine, SQLx ou le programme de charge ont changé.
- **Même binaire (A/A).** Si les deux séries viennent du même binaire (`same_build`), l'écart mesuré est le bruit de la machine : un écart de cet ordre entre deux binaires ne prouve rien.
- **`report.json`** (`schema_version: 1`) : `command: compare`, `event_format`, `profile`, `engine`, `seed`, `runs`, puis :
  - `baseline` et `candidate` : `path`, `build` (`version`, `sha256`) et `comparable_pairs` ;
  - `same_build` ;
  - `differences` : `path`, le chemin pointé du champ, et ses deux valeurs en JSON, `null` si le champ est absent. Le binaire n'y figure pas ;
  - `statistics`, comme dans le manifeste d'`endurance` ;
  - `status` : `complete` (toutes les répétitions utilisées) ou `incomplete`, et `used_pairs` ;
  - `ratios` : par pilote puis par mesure, le résumé ;
  - `pairs` : `index`, `order`, `status` (`used` ou `discarded`), `reason`, et `ratios` par pilote, ou `null` si elle est écartée.

  Les textes repris des séries sont bornés, secrets masqués. La valeur d'un champ dont le chemin porte un nom de secret (`password`, `token`…) vaut `***`.
- **Bilan.** Une ligne de ratios par pilote, puis une ligne : statut, profil, moteur, répétitions utilisées, mention A/A s'il y a lieu, chemin du rapport.
- **Codes.** Un refus (2 ou 3) n'écrit rien.
  - 0 : toutes les répétitions sont utilisées ;
  - 1 : au moins une répétition écartée ;
  - 2 : usage invalide, `--out` non vide, deux fois la même série, ou séries incompatibles ;
  - 3 : série absente, illisible, mal formée ou sans empreintes ;
  - 70 : erreur interne.

Aucun résultat n'est jugé : les seuils relèvent de X1.5.

## Campagne

Une campagne relève, pour chaque moteur et chaque profil hors `smoke`, deux séries de dix répétitions du même binaire, puis leur `compare`. La série a donne les ratios doctrust / SQLx, la série b dit s'ils se reproduisent, et le `compare` A/A donne le bruit de la machine. Les résultats de la première campagne sont dans docs/reference-php-et-memoire.md § X1.4.

```sh
# Script sh, lancé depuis un worktree propre au commit à mesurer. SERIES : dossier absolu, hors de ce worktree.
IMAGE=rust:1.99.1-bookworm
SERVEUR=
mkdir -p "$SERIES" || exit 1
preuve() {
  sh tools/evidence/run.sh --task X1.4 --seed 1 --toolchain "$IMAGE" ${SERVEUR:+--server "$SERVEUR"} -- "$@"
}
banc() {
  preuve docker run --rm --user "$(id -u):$(id -g)" $RESEAU -v doctrust-target-campagne:/target:ro -v "$PWD":/w:ro \
    -v "$SERIES":/series -w /w "$IMAGE" python3 -I tools/bench/run.py "$@"
}
preuve docker run --rm -e CARGO_TARGET_DIR=/target -v doctrust-target-campagne:/target \
  -v doctrust-cargo:/usr/local/cargo/registry -v "$PWD":/w:ro -w /w "$IMAGE" \
  cargo build --release --locked -p doctrust-load || exit 1
sleep 20  # la machine se calme après la compilation
for moteur in sqlite postgres; do
  RESEAU="--network none"
  if [ "$moteur" = postgres ]; then
    sh tools/db/postgres-test.sh up || exit 1
    RESEAU="--network doctrust-test --env-file $(sh tools/db/postgres-test.sh env)"
    SERVEUR="PostgreSQL 18.3"
  fi
  for profil in reads-fanout-2 reads-fanout-50 growth-64k writes-100k slow-consumer worker-long; do
    for serie in a b; do
      banc endurance --profile "$profil" --engine "$moteur" --runs 10 \
        --program /target/release/doctrust-load --out "/series/$moteur-$profil-$serie"
    done
    banc compare --baseline "/series/$moteur-$profil-a" --candidate "/series/$moteur-$profil-b" \
      --out "/series/$moteur-$profil-compare"
  done
done
sh tools/db/postgres-test.sh down
```

- **Durée.** Environ 2 h 25 pour les 24 séries : 24 min par série de `worker-long`, 7 min pour `slow-consumer`, 2 à 4 min pour `writes-100k`, moins de 2 min pour les autres. Une série de `worker-long` occupe environ 400 Mio.
- **Machine.** Une seule charge à la fois, sans build, test, calcul ni autre session de travail à côté. Un lanceur resté plus d'une seconde sans relever la mémoire fait écarter la répétition, et un `compare` A/A éloigné de 1 signale une machine instable.
- **Binaire.** Le volume cargo est propre à la campagne. Un binaire reconstruit pendant une série l'interrompt (code 3).
- **Preuves.** Chaque commande passe par `tools/evidence/run.sh`, qui note le commit et l'état du worktree, d'où un worktree propre.
- **Série à rejouer.** Une série incomplète (code 1), ou pendant laquelle autre chose a tourné, est rejouée, puis son `compare` est refait. Toutes les séries sont gardées, et le résultat le dit. Une série n'est jamais choisie pour ses chiffres.
- **CI.** Le job `conformance (sqlite)` construit le binaire release et rejoue `endurance --profile smoke --engine sqlite --runs 2`. Il contrôle la commande et ne mesure rien : à deux répétitions, les ratios sont marqués incertains.
