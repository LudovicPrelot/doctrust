# Corpus de conformité

Ce corpus est la référence de conformité du produit (docs/reference-php-et-memoire.md § X1.1). Un cas fixe la sémantique attendue et son résultat. Les implémentations s’y comparent, et le corpus ne s’ajuste jamais à elles. Il ne contient que des données synthétiques.

| Chemin | Contenu |
| --- | --- |
| `case.schema.json` | Schéma d’un cas : jeu, moteurs, capacités, graine, opérations et attentes. |
| `dataset.schema.json` | Schéma d’un jeu : SQL par dialecte, état initial, lignes générées et entités. |
| `datasets/<id>.json` | Jeux `ledger-v1` et `commerce-v1`. |
| `dbal/<suite de l’id>.json`, `orm/…` | Un cas par fichier : l’id `dbal.savepoint.rollback-child` est rangé dans `dbal/savepoint.rollback-child.json`. |
| `coverage.json` | Thèmes exigés par couche. Chaque thème doit être couvert par au moins un cas. |
| `mapping.schema.json` | Schéma d’une configuration du mapping (docs/moteur-rust.md § R4.1). |
| `mappings/valid/<nom>.json` | Configurations acceptées : `commerce-v1` décrit le jeu du même nom, `every-key` emploie chaque clé du schéma. |
| `mappings/invalid/mapping.<cas>.json` | Configurations conformes au schéma, dont le mapping est refusé par l’erreur `orm.mapping.<cas>`. |
| `mappings/invalid/config.<cas>.<détail>.json` | Configurations contraires au schéma, refusées par l’erreur `orm.config.<cas>`. |

## Validation

La validation précède toute exécution. Elle s’appuie uniquement sur la bibliothèque standard de Python, dans un conteneur sans réseau :

```sh
sh tools/fixtures/validate.sh          # 0 conforme, 1 écart, 2 usage invalide
sh tools/fixtures/tests/validate_test.sh
```

Le validateur vérifie les schémas, l’absence de clé en double et la forme canonique des valeurs. Il contrôle ensuite la cohérence de chaque cas :
- le chemin, la couche, le jeu et les moteurs ;
- le SQL fourni pour chaque moteur ;
- les tables et colonnes observées ;
- les capacités déclarées ;
- l’imbrication des transactions et les profondeurs attendues ;
- les références définies avant leur usage ;
- les entités et champs ORM.

Il vérifie aussi la couverture des thèmes et l’absence de donnée non synthétique. Enfin, il charge réellement chaque jeu dans SQLite.

## Canonicalisation des valeurs

| Valeur | Forme |
| --- | --- |
| Booléen, texte | `true`, `"texte"` |
| Entier dans ±(2^53 − 1) | Nombre JSON sans partie fractionnaire : `42` |
| Entier hors de cette plage, dans les 64 bits signés | `{"integer": "9223372036854775807"}`, réservé à ce cas |
| Flottant | Nombre JSON avec partie fractionnaire : `1.5`, `2.0`. `{"float": "NaN"}`, `"Infinity"`, `"-Infinity"`, `"-0"` |
| Décimal exact | `{"decimal": "-12.50"}` : l’échelle écrite fait partie de la valeur, 38 chiffres au plus |
| Octets | `{"bytes": "<Base64 standard>"}` |
| Date | `{"date": "AAAA-MM-JJ"}` (ISO 8601, date calendaire valide) |
| `NULL` | Toujours typé : `{"null": "text"}`. Le `null` JSON n’encode jamais une colonne |

Dans une observation d’entité, on distingue trois situations :
- une valeur nulle s’écrit `{"null": "<type>"}` ;
- un lien absent s’écrit `null`, et un lien présent `{"id": …}` ;
- un champ non chargé s’écrit `{"unloaded": "relation" | "collection"}`.

Un champ omis dans l’observation n’est pas observé. Ce n’est pas une affirmation d’absence.

## Comparaison

- `rows.order` vaut `sequence` quand l’ordre est contractuel (`ORDER BY`), et la comparaison porte alors sur la séquence. Sinon il vaut `multiset` : la comparaison ignore l’ordre et garde les doublons.
- `state` est lu depuis une connexion neuve, hors de toute transaction. `state_one_of` admet plusieurs états quand l’issue n’est pas établie, par exemple pour un commit d’issue inconnue.
- Une erreur est comparée par sa catégorie portable (noms de `DbErrorKind` en `snake_case`), son type de contrainte et sa phase. L’état SQL (`sql_state.postgres`) et le code moteur (`engine_code.sqlite`) sont vérifiés dans leur moteur.
- `depth` est le niveau d’imbrication après l’opération : 1 pour la transaction, plus 1 par savepoint. `rollback_savepoint` annule puis libère le savepoint (R2.3) et ramène au niveau d’avant.
- L’identité ORM s’observe par `same_as` / `not_same_as` : le handle doit être le même, ou non, que celui retenu par `save_as`.

## Conventions d’exécution

- Le SQL portable utilise des marqueurs positionnels `?`, que le lanceur traduit en `$n` pour PostgreSQL. Un objet `{"sqlite": …, "postgres": …}` fournit un texte par moteur et doit couvrir chaque moteur du cas.
- `connection` désigne une connexion logique : `main` par défaut, et tout autre nom ouvre une connexion distincte. Pour SQLite, plusieurs connexions partagent un fichier temporaire.
- Les ordres `close` puis `acquire` rendent la connexion au pool, d’une seule connexion, puis l’empruntent à nouveau. `connection: "available"` signifie que la session a été remise en état. `"replaced"` signifie qu’une nouvelle connexion physique a été ouverte.
- `save_as` sur `exec` ou `query` retient la première valeur de la première ligne, par exemple une clé générée. Sur `find` ou `persist`, il retient le handle. `{"ref": …}` réutilise la valeur retenue.
- `read: n` lit `n` lignes puis abandonne le flux.
- Un jeu est chargé ainsi : `connection_setup` sur chaque connexion, puis `schema`, l’état initial, les lignes générées et enfin `after_initial_state`.
