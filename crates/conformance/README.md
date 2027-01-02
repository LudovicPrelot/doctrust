# Programme sous test DBAL

`doctrust-conformance` exécute un cas DBAL de `contracts/fixtures/dbal/` par l'API publique de `doctrust-dbal`. Il écrit une trace JSONL au format v1 de `tools/bench/README.md` (docs/reference-php-et-memoire.md § X1.2.b). C'est le programme que `tools/bench/run.py` lance pour la couche DBAL.

Le programme rapporte ce qu'il observe. Il ne lit pas les `expect` du cas et ne compare rien : la comparaison relève de X1.2.c.

```sh
cargo build --locked -p doctrust-conformance
target/debug/doctrust-conformance --engine sqlite --fixtures contracts/fixtures \
  --case contracts/fixtures/dbal/savepoint.rollback-child.json
cargo test --locked -p doctrust-conformance                           # unitaires et SQLite
cargo test --locked -p doctrust-conformance --features test-postgres  # + PostgreSQL réel
```

Les tests PostgreSQL demandent `ORM_TEST_POSTGRES_URL` (`sh tools/db/postgres-test.sh up`, puis `--env-file`). Sans la feature, ils sont compilés mais ignorés.

`tests/mapping.rs` ne concerne pas le programme : il compare le mapping `commerce-v1` de l'ORM au jeu du même nom et en relit les colonnes sur les deux moteurs (docs/moteur-rust.md § R4.1).

## Base fraîche

Chaque lancement crée sa base, y charge le jeu du cas, joue les opérations, puis supprime la base. La suppression a lieu même si le cas s'arrête en route.

| Moteur | Base | Suppression |
| --- | --- | --- |
| `sqlite` | fichier `doctrust-conformance-<pid>-<ns>.sqlite`, neuf, dans le dossier temporaire (`TMPDIR`, `TMP`, `TEMP`), en WAL | le fichier, son `-wal`, son `-shm` et son `-journal` |
| `postgres` | schéma `x12_<pid>_<ns>` de la base désignée par `ORM_TEST_POSTGRES_URL` ; son nom est écrit sur stderr | `DROP SCHEMA … CASCADE` |

- Le DSN est lu dans l'environnement seulement. Il n'apparaît ni dans les événements ni dans les diagnostics, car les erreurs du DBAL sont expurgées.
- Le jeu est chargé dans cet ordre :
  1. `connection_setup` ;
  2. `schema` ;
  3. `initial_state`, dans l'ordre du fichier ;
  4. les lignes `generate` : `value`, `from + i × step`, `cycle[i mod n]` ;
  5. `after_initial_state`.
- Les étapes 3 à 5 tiennent dans une transaction, avec des paramètres liés. `connection_setup` est rejoué sur chaque connexion ouverte, y compris quand le pool en remplace une.

## Opérations et événements

La connexion logique `main` est servie par un pool d'une connexion. Le bail est emprunté à la première opération qui en a besoin. Les unités de transaction du DBAL sont typées : le programme les tient par récursion, et la profondeur émise est le nombre d'unités vivantes.

| Opération | Événements de l'étape |
| --- | --- |
| `exec` | `result {affected}`, ou `error` |
| `query` | `result {rows: {columns, values}}` (plus `key` avec `save_as` : la 1re valeur de la 1re ligne), ou `error`. `read: n` lâche le flux après n lignes. Une erreur en cours de flux donne les lignes lues, puis `error` |
| `begin`, `savepoint`, `release_savepoint`, `rollback_savepoint` | `tx_state {depth}`, précédé d'`error` en cas d'échec |
| `rollback` | `tx_state {depth: 0}`, précédé d'`error` en cas d'échec. Il annule toute la transaction, savepoints ouverts compris : ceux-ci sont lâchés, puis la transaction exécute `ROLLBACK` |
| `commit` | `result {commit_outcome: committed}`, ou `error` suivi, si un `COMMIT` a été envoyé, de `result {commit_outcome: rolled_back \| unknown}` ; puis `tx_state` |
| `close` | aucun : le bail revient au pool, et les unités encore ouvertes sont lâchées |
| `acquire` | `result {connection: available \| replaced}` : `replaced` si le pool a dû ouvrir une nouvelle connexion ; ou `error` |
| `state` | `db_state {state}`, lu par une nouvelle session hors pool : toutes les tables du jeu, colonnes déclarées, `ORDER BY` clé primaire |
| `fault` `connection_lost_on_next_commit` | aucun : un trigger de contrainte différé coupe la session au prochain `COMMIT` qui écrit dans une table du jeu (PostgreSQL) |

- Une opération qui a besoin du bail et ne l'obtient pas émet seulement `error` (phase `acquire`).
- Les valeurs suivent la forme canonique de `contracts/fixtures/README.md`.
- Le SQL portable passe ses marqueurs `?` en `$n` sous PostgreSQL, par le parseur SQL du DBAL. Chaînes et commentaires restent intacts.
- Une `error` porte :
  - `category`, `phase`, `transient` et `message` (expurgé) ;
  - `sql_state` sous PostgreSQL ;
  - `engine_code` sous SQLite : nom du code étendu (`SQLITE_CONSTRAINT_PRIMARYKEY`), ou valeur décimale si le code est inconnu ;
  - `constraint` quand le code en désigne une.

## Codes de sortie

| Code | Sens | Trace |
| --- | --- | --- |
| 0 | cas exécuté jusqu'au bout, base supprimée. Une erreur d'opération est une observation, pas un échec | complète |
| 1 | cas arrêté : opération sans unité à finaliser après un échec observé (`begin` refusé par le moteur, puis `commit`), `ref` sans valeur, panne impossible à poser, ou base non supprimée | jusqu'à l'arrêt, puis `lifecycle end` |
| 2 | usage : argument, cas ou jeu illisible, moteur absent d'`engines`, cas ORM (R4.5), opération non prise en charge (`exec` avec `save_as`, connexion autre que `main`), imbrication que l'API typée n'exprime pas (voir les écarts), valeur sans forme DBAL (`date`…) dans le jeu ou un paramètre, `initial_state` propre au cas | vide |
| 3 | environnement : capacité absente du moteur, `ORM_TEST_POSTGRES_URL` absent | vide |
| 3 | base fraîche impossible à créer ou à charger | `error` en phase `setup` si le DBAL a observé l'échec (la création du fichier SQLite n'a que son diagnostic), puis `lifecycle end` |

La raison d'un code non nul est écrite sur stderr, préfixée par `doctrust-conformance:`.

## Écarts connus

- **Type de contrainte.** Le DBAL n'expose pas le type de contrainte. Le programme le dérive du code annoncé :
  - SQLSTATE 23505, 23503, 23502, 23514 ;
  - codes étendus SQLite PRIMARYKEY, UNIQUE, ROWID, FOREIGNKEY, NOTNULL, CHECK.
- **Résultat vide.** Sans ligne, `columns` est omis. Le DBAL n'expose les colonnes qu'avec une ligne.
- **`fault-injection` sous SQLite.** Une base embarquée n'a pas de lien à perdre pendant `COMMIT`. Le cas est refusé (code 3) avant tout événement, comme l'écart documenté en R3.3.
- **Arrêt brutal.** Un programme tué (`SIGKILL`, ou délai du lanceur) ne supprime pas sa base. Pour SQLite, le fichier reste dans le dossier temporaire ; pour PostgreSQL, le schéma reste, et son nom figure dans `stderr/<id>.log` du lanceur.
- **Noms de savepoint.** Le DBAL nomme ses savepoints `sp<n>`. Le nom écrit dans le cas sert seulement à vérifier l'imbrication.
- **Imbrication plus étroite que `tools/fixtures/validate.py`.** Le programme refuse (code 2, avant tout événement) ce que les unités typées du DBAL ne savent pas exprimer :
  - `commit` ou `rollback` sans transaction ouverte ;
  - `commit` au-dessus d'un savepoint ouvert : l'API refuse de valider une transaction dont un savepoint a été lâché, et le programme n'invente pas de `release_savepoint` ;
  - `release_savepoint` ou `rollback_savepoint` d'un savepoint qui n'est pas le dernier ouvert ;
  - `acquire` dans une transaction ouverte, qui la lâcherait en silence ;
  - `fault` dans une transaction ouverte : sa session d'administration attendrait un verrou que garde la transaction du bail, sur le même fil.
- **Verrous.** Sous PostgreSQL, les sessions hors pool (administration, lecture d'état) posent `lock_timeout = 5s` : un verrou gardé par le bail donne une erreur au lieu de bloquer le programme.
- **Lecture d'état typée.** Les colonnes sont typées par le jeu. Une colonne `decimal`, dont le jeu ne donne ni précision ni échelle, laisse toute sa table aux types inférés par le pilote.
