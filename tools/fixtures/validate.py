#!/usr/bin/env python3
"""Valide le corpus de conformité Doctrust (docs/reference-php-et-memoire.md § X1.1).

    python -I tools/fixtures/validate.py [--root <arbre>]

Contrôle contracts/fixtures/ de l'arbre (défaut : racine du dépôt) avant toute
exécution par le lanceur X1.2 :

- chaque jeu (datasets/*.json) et chaque cas (dbal/*.json, orm/*.json) contre
  dataset.schema.json et case.schema.json, avec le sous-ensemble de JSON Schema
  utilisé par ces schémas (« integer » : entier JSON écrit sans partie fractionnaire) ;
- chaque configuration du mapping (mappings/, § R4.1) contre mapping.schema.json :
  mappings/invalid/config.*.json s'en écarte, toutes les autres le suivent ;
- aucune clé en double dans un objet JSON ;
- les valeurs canoniques : entier hors de la précision JSON en chaîne typée, et
  seulement lui ; dates, octets Base64 et décimaux bien formés ;
- la cohérence d'un cas : chemin dérivé de l'id, couche, jeu, moteurs, SQL par
  moteur, tables et colonnes observées, capacités, imbrication des transactions et
  profondeurs attendues, références définies avant usage, entités et champs ORM,
  au moins un point d'observation ;
- la couverture des thèmes exigés par coverage.json ;
- des données synthétiques seulement (ni adresse électronique, ni identifiant dans
  une URL, ni mot de passe) ;
- le chargement réel de chaque jeu dans SQLite en mémoire (schéma, état initial,
  lignes générées, clés étrangères).

Code retour : 0 conforme, 1 écart (un message par écart sur stderr), 2 usage invalide.
Python standard uniquement.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import datetime
import json
import math
import pathlib
import re
import sqlite3
import sys
from dataclasses import dataclass, field
from typing import Any

SAFE_INTEGER = 2**53 - 1
I64_MIN, I64_MAX = -(2**63), 2**63 - 1
MAX_DECIMAL_DIGITS = 38
MAPPING_PATH = re.compile(r"mappings/(valid/[^/]+|invalid/(mapping|config)\.[^/]+)\.json")

NON_SYNTHETIC = [
    (re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}"), "adresse électronique"),
    (re.compile(r"://[^/\s:@]+:[^/\s@]*@"), "identifiant dans une URL"),
    (re.compile(r"(?i)\b(password|passwd|pwd)\s*="), "mot de passe"),
]

TRANSACTION_OPS = {"begin", "commit", "rollback"}
SAVEPOINT_OPS = {"savepoint", "release_savepoint", "rollback_savepoint"}
ORM_OPS = {"find", "persist", "modify", "remove", "flush", "clear", "access", "load_collection", "list", "join"}


# --- Sous-ensemble de JSON Schema ------------------------------------------------


def is_type(instance: Any, name: str) -> bool:
    """Type JSON ; « integer » exclut les nombres écrits avec une partie fractionnaire."""
    if name == "object":
        return isinstance(instance, dict)
    if name == "array":
        return isinstance(instance, list)
    if name == "string":
        return isinstance(instance, str)
    if name == "boolean":
        return isinstance(instance, bool)
    if name == "null":
        return instance is None
    if name == "integer":
        return isinstance(instance, int) and not isinstance(instance, bool)
    if name == "number":
        return isinstance(instance, (int, float)) and not isinstance(instance, bool)
    raise ValueError(f"type de schéma non pris en charge : {name}")


def json_equal(left: Any, right: Any) -> bool:
    if isinstance(left, bool) or isinstance(right, bool):
        return type(left) is type(right) and left == right
    return left == right


@dataclass
class Schemas:
    """Schémas de contracts/fixtures/, résolus par nom de fichier et pointeur JSON."""

    directory: pathlib.Path
    documents: dict[str, Any] = field(default_factory=dict)

    def load(self, name: str) -> Any:
        if name not in self.documents:
            text = (self.directory / name).read_text("utf-8")
            self.documents[name] = json.loads(text, object_pairs_hook=unique_keys)
        return self.documents[name]

    def resolve(self, ref: str, base: str) -> tuple[Any, str, str]:
        name, _, pointer = ref.partition("#")
        name = name or base
        node = self.load(name)
        for part in [p for p in pointer.split("/") if p]:
            node = node[part]
        return node, name, pointer


@dataclass
class Checker:
    """Applique un schéma et rassemble les écarts « pointeur : message »."""

    schemas: Schemas
    errors: list[str] = field(default_factory=list)
    #: Contrôles de canonicalisation ; coupés pendant les sondes de oneOf, if et not.
    canonical: bool = True

    def check(self, schema: Any, instance: Any, path: str, base: str) -> bool:
        before = len(self.errors)
        self._check(schema, instance, path, base)
        return len(self.errors) == before

    def _fail(self, path: str, message: str) -> None:
        self.errors.append(f"{path or '/'}: {message}")

    def _quiet(self, schema: Any, instance: Any, base: str) -> bool:
        probe = Checker(self.schemas, canonical=False)
        return probe.check(schema, instance, "", base)

    def _check(self, schema: Any, instance: Any, path: str, base: str) -> None:
        if "$ref" in schema:
            target, name, pointer = self.schemas.resolve(schema["$ref"], base)
            if self.check(target, instance, path, name) and self.canonical and pointer == "/$defs/value" and name == "case.schema.json":
                for message in value_problems(instance):
                    self._fail(path, message)
            return
        if "type" in schema and not is_type(instance, schema["type"]):
            self._fail(path, f"type attendu {schema['type']}")
            return
        if "const" in schema and not json_equal(instance, schema["const"]):
            self._fail(path, f"valeur attendue {json.dumps(schema['const'])}")
        if "enum" in schema and not any(json_equal(instance, v) for v in schema["enum"]):
            self._fail(path, f"valeur « {instance} » hors de {schema['enum']}")
        if isinstance(instance, str):
            if len(instance) < schema.get("minLength", 0):
                self._fail(path, f"texte plus court que {schema['minLength']}")
            if "pattern" in schema and not re.search(schema["pattern"], instance):
                self._fail(path, f"« {instance} » ne suit pas le motif {schema['pattern']}")
        if is_type(instance, "number"):
            if "minimum" in schema and instance < schema["minimum"]:
                self._fail(path, f"inférieur à {schema['minimum']}")
            if "maximum" in schema and instance > schema["maximum"]:
                self._fail(path, f"supérieur à {schema['maximum']}")
        if isinstance(instance, list):
            if len(instance) < schema.get("minItems", 0):
                self._fail(path, f"au moins {schema['minItems']} éléments attendus")
            if schema.get("uniqueItems"):
                seen = [json.dumps(item, sort_keys=True) for item in instance]
                if len(seen) != len(set(seen)):
                    self._fail(path, "éléments en double")
            if "items" in schema:
                for index, item in enumerate(instance):
                    self._check(schema["items"], item, f"{path}/{index}", base)
        if isinstance(instance, dict):
            self._check_object(schema, instance, path, base)
        if "not" in schema and self._quiet(schema["not"], instance, base):
            self._fail(path, "forme exclue par le schéma")
        if "oneOf" in schema:
            matches = [s for s in schema["oneOf"] if self._quiet(s, instance, base)]
            if len(matches) != 1:
                self._fail(path, "aucune forme admise" if not matches else "plusieurs formes admises")
            else:
                self._check(matches[0], instance, path, base)
        for sub in schema.get("allOf", []):
            if "if" in sub:
                if self._quiet(sub["if"], instance, base):
                    self._check(sub["then"], instance, path, base)
            else:
                self._check(sub, instance, path, base)

    def _check_object(self, schema: Any, instance: dict, path: str, base: str) -> None:
        for key in schema.get("required", []):
            if key not in instance:
                self._fail(path, f"propriété requise « {key} » absente")
        if len(instance) < schema.get("minProperties", 0):
            self._fail(path, f"au moins {schema['minProperties']} propriétés attendues")
        properties = schema.get("properties", {})
        extra = schema.get("additionalProperties", True)
        for key, value in instance.items():
            if "propertyNames" in schema:
                self._check(schema["propertyNames"], key, f"{path}/{key}", base)
            if key in properties:
                self._check(properties[key], value, f"{path}/{key}", base)
            elif extra is False:
                self._fail(path, f"propriété inattendue « {key} »")
            elif isinstance(extra, dict):
                self._check(extra, value, f"{path}/{key}", base)


# --- Valeurs canoniques ------------------------------------------------------------


def value_problems(value: Any) -> list[str]:
    """Écarts de canonicalisation d'une valeur déjà conforme au schéma."""
    if not isinstance(value, dict):
        return []
    kind, text = next(iter(value.items()))
    if kind == "integer":
        number = int(text)
        if -SAFE_INTEGER <= number <= SAFE_INTEGER:
            return [f"forme non canonique : {number} s'écrit en nombre JSON"]
        if not I64_MIN <= number <= I64_MAX:
            return [f"{number} hors des entiers signés de 64 bits"]
    elif kind == "date":
        try:
            datetime.date.fromisoformat(text)
        except ValueError:
            return [f"date invalide « {text} »"]
    elif kind == "bytes":
        try:
            base64.b64decode(text, validate=True)
        except binascii.Error:
            return [f"Base64 invalide « {text} »"]
    elif kind == "decimal":
        digits = len(text.lstrip("-").replace(".", "").lstrip("0") or "0")
        if digits > MAX_DECIMAL_DIGITS:
            return [f"décimal de plus de {MAX_DECIMAL_DIGITS} chiffres"]
    return []


def sql_value(value: Any) -> Any:
    """Valeur canonique convertie pour sqlite3."""
    if isinstance(value, bool):
        return int(value)
    if not isinstance(value, dict):
        return value
    kind, text = next(iter(value.items()))
    if kind == "null":
        return None
    if kind == "integer":
        return int(text)
    if kind == "bytes":
        return base64.b64decode(text)
    if kind == "float":
        return {"NaN": math.nan, "Infinity": math.inf, "-Infinity": -math.inf, "-0": -0.0}[text]
    return text


def strings(node: Any) -> list[str]:
    if isinstance(node, str):
        return [node]
    if isinstance(node, list):
        return [s for item in node for s in strings(item)]
    if isinstance(node, dict):
        return [s for key, item in node.items() for s in [key, *strings(item)]]
    return []


def synthetic_problems(document: Any) -> list[str]:
    problems = []
    for text in strings(document):
        for pattern, label in NON_SYNTHETIC:
            if pattern.search(text):
                problems.append(f"donnée non synthétique ({label}) : « {text} »")
    return problems


# --- Jeux de données ---------------------------------------------------------------


def dataset_rows(dataset: dict) -> dict[str, tuple[list[str], list[list[Any]]]]:
    """État initial complet par table : lignes explicites puis lignes générées."""
    rows: dict[str, tuple[list[str], list[list[Any]]]] = {}
    for table, block in dataset.get("initial_state", {}).items():
        rows[table] = (list(block["columns"]), [list(r) for r in block["values"]])
    for generator in dataset.get("generate", []):
        table, columns = generator["table"], generator["columns"]
        names, values = rows.setdefault(table, (list(columns), []))
        if set(names) != set(columns):
            raise ValueError(f"générateur de {table} : colonnes {sorted(columns)} au lieu de {sorted(names)}")
        for index in range(generator["count"]):
            values.append([generated(columns[name], index) for name in names])
    return rows


def generated(rule: dict, index: int) -> Any:
    if "value" in rule:
        return rule["value"]
    if "from" in rule:
        return rule["from"] + index * rule.get("step", 1)
    if "cycle" in rule:
        return rule["cycle"][index % len(rule["cycle"])]
    return rule["format"].replace("{i}", str(index))


def load_sqlite(dataset: dict) -> list[str]:
    """Charge le jeu dans SQLite en mémoire ; rend les écarts constatés."""
    dialect = dataset["dialects"]["sqlite"]
    connection = sqlite3.connect(":memory:")
    try:
        for statement in [*dialect.get("connection_setup", []), *dialect["schema"]]:
            connection.execute(statement)
        for table, (columns, values) in dataset_rows(dataset).items():
            markers = ", ".join("?" for _ in columns)
            sql = f"INSERT INTO {table} ({', '.join(columns)}) VALUES ({markers})"
            connection.executemany(sql, [[sql_value(v) for v in row] for row in values])
        for statement in dialect.get("after_initial_state", []):
            connection.execute(statement)
        dangling = connection.execute("PRAGMA foreign_key_check").fetchall()
        if dangling:
            return [f"chargement SQLite : clés étrangères orphelines {dangling[:3]}"]
        return []
    except (sqlite3.Error, ValueError) as error:
        return [f"chargement SQLite : {error}"]
    finally:
        connection.close()


def dataset_problems(dataset: dict) -> list[str]:
    problems = []
    tables = dataset["tables"]
    for table, spec in tables.items():
        for key in spec["primary_key"] + [c for index in spec.get("indexes", []) for c in index]:
            if key not in spec["columns"]:
                problems.append(f"{table} : colonne de clé ou d'index inconnue « {key} »")
        for name, column in spec["columns"].items():
            target = column.get("references")
            if target:
                other, _, other_column = target.partition(".")
                if other_column not in tables.get(other, {}).get("columns", {}):
                    problems.append(f"{table}.{name} : référence inconnue « {target} »")
    try:
        rows = dataset_rows(dataset)
    except ValueError as error:
        return problems + [str(error)]
    for table, (columns, values) in rows.items():
        problems += rows_problems(f"état initial de {table}", table, columns, values, tables)
    for entity, spec in dataset.get("entities", {}).items():
        table = tables.get(spec["table"])
        if table is None:
            problems.append(f"entité {entity} : table inconnue « {spec['table']} »")
            continue
        for column in [spec["id"], *spec["fields"].values(), *(r["column"] for r in spec.get("to_one", {}).values())]:
            if column not in table["columns"]:
                problems.append(f"entité {entity} : colonne inconnue « {column} »")
        for name, relation in {**spec.get("to_one", {}), **spec.get("to_many", {})}.items():
            if relation["entity"] not in dataset["entities"]:
                problems.append(f"entité {entity}.{name} : entité inconnue « {relation['entity']} »")
    if "sqlite" in dataset["dialects"] and not problems:
        problems += load_sqlite(dataset)
    return problems


def rows_problems(label: str, table: str, columns: list[str], values: list[list[Any]], tables: dict) -> list[str]:
    if table not in tables:
        return [f"{label} : table inconnue « {table} »"]
    problems = [f"{label} : colonne inconnue « {c} »" for c in columns if c not in tables[table]["columns"]]
    for index, row in enumerate(values):
        if len(row) != len(columns):
            problems.append(f"{label}, ligne {index} : {len(row)} valeurs pour {len(columns)} colonnes")
    return problems


# --- Cas -----------------------------------------------------------------------------


@dataclass
class CaseContext:
    case: dict
    dataset: dict
    problems: list[str] = field(default_factory=list)
    stacks: dict[str, list[str] | None] = field(default_factory=dict)
    refs: dict[str, str | None] = field(default_factory=dict)

    def fail(self, where: str, message: str) -> None:
        self.problems.append(f"{where}: {message}")

    def need(self, where: str, capability: str) -> None:
        if capability not in self.case["requires"]:
            self.fail(where, f"capacité « {capability} » non déclarée dans requires")


def case_problems(case: dict, relative: str, datasets: dict[str, dict], themes: dict[str, set[str]]) -> list[str]:
    prefix, _, rest = case["id"].partition(".")
    problems = []
    expected = f"{prefix}/{rest}.json"
    if relative != expected:
        problems.append(f"chemin attendu {expected} pour l'id {case['id']}")
    if case["layer"] != prefix:
        problems.append(f"couche « {case['layer']} » différente du préfixe « {prefix} » de l'id")
    for tag in case["covers"]:
        if tag not in themes.get(case["layer"], set()):
            problems.append(f"thème inconnu « {tag} » pour la couche {case['layer']}")
    dataset = datasets.get(case["fixture"])
    if dataset is None:
        return problems + [f"jeu inconnu « {case['fixture']} »"]
    for engine in case["engines"]:
        if engine not in dataset["dialects"]:
            problems.append(f"moteur « {engine} » absent du jeu {dataset['id']}")
    for table, block in case.get("initial_state", {}).items():
        problems += rows_problems("initial_state", table, block["columns"], block["values"], dataset["tables"])
    context = CaseContext(case, dataset)
    for index, operation in enumerate(case["operations"]):
        operation_problems(context, f"operations/{index}", operation)
    for connection, stack in context.stacks.items():
        if stack:
            context.fail("operations", f"transaction encore ouverte sur « {connection} » à la fin du cas")
    if not any("expect" in operation for operation in case["operations"]):
        context.fail("operations", "aucun point d'observation (expect)")
    return problems + context.problems


def operation_problems(context: CaseContext, where: str, operation: dict) -> None:
    op = operation["op"]
    case, dataset = context.case, context.dataset
    connection = operation.get("connection", "main")
    if op in ORM_OPS:
        context.need(where, "orm")
        if case["layer"] != "orm":
            context.fail(where, f"opération ORM « {op} » dans un cas {case['layer']}")
    if op == "fault":
        context.need(where, "fault-injection")
    if "sql" in operation:
        sql_problems(context, where, operation["sql"])
    transaction_problems(context, where, op, operation, connection)
    for name in referenced(operation):
        if name not in context.refs:
            context.fail(where, f"référence « {name} » non définie avant usage")
    entity_problems(context, where, operation)
    expect = operation.get("expect", {})
    for label, rows in [("rows", expect.get("rows"))] + state_blocks(expect):
        if rows is None:
            continue
        table = label.partition(":")[2]
        if table:
            context.problems += [f"{where}/expect: {p}" for p in rows_problems(f"état {table}", table, rows["columns"], rows["values"], dataset["tables"])]
        else:
            for row_index, row in enumerate(rows["values"]):
                if len(row) != len(rows["columns"]):
                    context.fail(f"{where}/expect/rows", f"ligne {row_index} : {len(row)} valeurs pour {len(rows['columns'])} colonnes")
    if "save_as" in operation:
        context.refs[operation["save_as"]] = operation.get("entity")


def state_blocks(expect: dict) -> list[tuple[str, dict]]:
    states = ([expect["state"]] if "state" in expect else []) + expect.get("state_one_of", [])
    return [(f"state:{table}", rows) for state in states for table, rows in state.items()]


def sql_problems(context: CaseContext, where: str, sql: Any) -> None:
    texts = [sql] if isinstance(sql, str) else list(sql.values())
    if isinstance(sql, dict):
        for engine in context.case["engines"]:
            if engine not in sql:
                context.fail(f"{where}/sql", f"SQL sans texte pour {engine}")
        for engine in sql:
            if engine not in context.case["engines"]:
                context.fail(f"{where}/sql", f"SQL pour le moteur {engine} hors du cas")
    if any(re.search(r"(?i)\breturning\b", text) for text in texts):
        context.need(where, "returning")


def transaction_problems(context: CaseContext, where: str, op: str, operation: dict, connection: str) -> None:
    stack = context.stacks.get(connection)
    if op in TRANSACTION_OPS:
        context.need(where, "transactions")
    if op == "begin":
        if stack:
            context.fail(where, f"begin dans une transaction ouverte sur « {connection} »")
        stack = [""]
    elif op in {"commit", "rollback"}:
        if not stack:
            context.fail(where, f"{op} hors transaction sur « {connection} »")
        stack = None
    elif op == "close":
        stack = None
    elif op in SAVEPOINT_OPS:
        context.need(where, "savepoints")
        name = operation["name"]
        if not stack:
            context.fail(where, f"savepoint hors transaction sur « {connection} »")
            stack = None
        elif op == "savepoint":
            if name in stack:
                context.fail(where, f"savepoint « {name} » déjà ouvert")
            stack = [*stack, name]
        elif stack[-1] != name or len(stack) == 1:
            context.fail(where, f"savepoint « {name} » n'est pas le plus interne")
        else:
            stack = stack[:-1]
    context.stacks[connection] = stack
    depth = len(stack or [])
    expected = operation.get("expect", {}).get("depth")
    if expected is not None and expected != depth:
        context.fail(where, f"profondeur attendue {expected}, imbrication {depth}")


def referenced(operation: dict) -> list[str]:
    names = [operation["ref"]] if isinstance(operation.get("ref"), str) else []
    expect = operation.get("expect", {})
    names += [expect[k] for k in ("same_as", "not_same_as") if k in expect]

    def walk(node: Any) -> None:
        if isinstance(node, dict):
            if set(node) == {"ref"} and isinstance(node["ref"], str):
                names.append(node["ref"])
            for value in node.values():
                walk(value)
        elif isinstance(node, list):
            for item in node:
                walk(item)

    walk({k: v for k, v in operation.items() if k in ("params", "relations", "expect")})
    return names


def entity_problems(context: CaseContext, where: str, operation: dict) -> None:
    entities = context.dataset.get("entities", {})

    def known(entity: str) -> dict | None:
        if entity not in entities:
            context.fail(where, f"entité inconnue « {entity} »")
            return None
        return entities[entity]

    def members(spec: dict) -> set[str]:
        return {spec["id"], *spec["fields"], *spec.get("to_one", {}), *spec.get("to_many", {})}

    entity = operation.get("entity")
    spec = known(entity) if entity else None
    if spec is not None:
        for name in [*operation.get("values", {}), *operation.get("where", {})]:
            if name not in members(spec):
                context.fail(where, f"champ inconnu « {name} » de {entity}")
        for name in operation.get("relations", {}):
            if name not in spec.get("to_one", {}):
                context.fail(where, f"relation inconnue « {name} » de {entity}")
        for key in operation.get("order_by", []):
            if key.removesuffix(" desc") not in members(spec):
                context.fail(where, f"champ de tri inconnu « {key} » de {entity}")
        fetch = operation.get("fetch")
        if fetch and fetch not in {*spec.get("to_one", {}), *spec.get("to_many", {})}:
            context.fail(where, f"relation à charger inconnue « {fetch} » de {entity}")
    if operation["op"] in {"modify", "load_collection"} and operation.get("ref") in context.refs:
        owner = context.refs[operation["ref"]]
        owner_spec = entities.get(owner) if owner else None
        if operation["op"] == "load_collection" and owner_spec is not None:
            if operation["field"] not in owner_spec.get("to_many", {}):
                context.fail(where, f"collection inconnue « {operation['field']} » de {owner}")
        if operation["op"] == "modify" and owner_spec is not None:
            for name in operation["values"]:
                if name not in owner_spec["fields"]:
                    context.fail(where, f"champ inconnu « {name} » de {owner}")
    observed = operation.get("expect", {}).get("entity")
    if observed:
        observed_spec = known(observed["type"])
        if observed_spec is not None:
            for name in observed["fields"]:
                if name not in members(observed_spec):
                    context.fail(where, f"champ inconnu « {name} » de {observed['type']}")


# --- Mappings ------------------------------------------------------------------------------


def mapping_problems(path: pathlib.Path, relative: str, schemas: Schemas) -> list[str]:
    if not MAPPING_PATH.fullmatch(relative):
        return [f"{relative}: chemin attendu mappings/valid/<nom>.json ou mappings/invalid/(mapping|config).<cas>.json"]
    shape: list[str] = []
    document = read_json(path, relative, shape)
    if document is not None:
        checker = Checker(schemas)
        checker.check(schemas.load("mapping.schema.json"), document, "", "mapping.schema.json")
        shape += [f"{relative}: {e}" for e in checker.errors]
    if relative.startswith("mappings/invalid/config."):
        shape = [] if shape else [f"{relative}: forme conforme au schéma, contrairement à son nom"]
    if document is None:
        # Une configuration refusée n'a pas toujours de document : son texte en tient lieu.
        document = path.read_text("utf-8", errors="replace").splitlines()
    return shape + [f"{relative}: {p}" for p in synthetic_problems(document)]


# --- Corpus ------------------------------------------------------------------------------


def unique_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    """Objet JSON sans clé en double : json n'en garderait que la dernière valeur."""
    document: dict[str, Any] = {}
    for key, value in pairs:
        if key in document:
            raise ValueError(f"clé en double « {key} »")
        document[key] = value
    return document


def read_json(path: pathlib.Path, relative: str, problems: list[str]) -> Any:
    try:
        document = json.loads(path.read_text("utf-8"), object_pairs_hook=unique_keys)
    except (OSError, ValueError) as error:
        problems.append(f"{relative}: JSON invalide ({error})")
        return None
    if document is None:
        problems.append(f"{relative}: document nul")
    return document


def coverage_themes(document: Any, problems: list[str]) -> dict[str, set[str]]:
    layers = document.get("layers") if isinstance(document, dict) else None
    if document is None:
        return {}
    if document.get("schema_version") != 1 or not isinstance(layers, dict) or set(layers) - {"dbal", "orm"}:
        problems.append("coverage.json: attendu {\"schema_version\": 1, \"layers\": {\"dbal\": [...], \"orm\": [...]}}")
        return {}
    return {layer: set(tags) for layer, tags in layers.items()}


def validate(root: pathlib.Path) -> tuple[list[str], int, int, int]:
    directory = root / "contracts" / "fixtures"
    schemas = Schemas(directory)
    problems: list[str] = []
    themes = coverage_themes(read_json(directory / "coverage.json", "coverage.json", problems), problems)

    datasets: dict[str, dict] = {}
    for path in sorted((directory / "datasets").glob("*.json")):
        relative = path.relative_to(directory).as_posix()
        document = read_json(path, relative, problems)
        if document is None:
            continue
        checker = Checker(schemas)
        if not checker.check(schemas.load("dataset.schema.json"), document, "", "dataset.schema.json"):
            problems += [f"{relative}: {e}" for e in checker.errors]
            continue
        if relative != f"datasets/{document['id']}.json":
            problems.append(f"{relative}: chemin attendu datasets/{document['id']}.json")
        problems += [f"{relative}: {p}" for p in dataset_problems(document) + synthetic_problems(document)]
        datasets[document["id"]] = document

    covered: dict[str, set[str]] = {layer: set() for layer in themes}
    count = 0
    for path in sorted([*directory.glob("dbal/*.json"), *directory.glob("orm/*.json")]):
        relative = path.relative_to(directory).as_posix()
        count += 1
        document = read_json(path, relative, problems)
        if document is None:
            continue
        checker = Checker(schemas)
        if not checker.check(schemas.load("case.schema.json"), document, "", "case.schema.json"):
            problems += [f"{relative}: {e}" for e in checker.errors]
            continue
        problems += [f"{relative}: {p}" for p in case_problems(document, relative, datasets, themes)]
        problems += [f"{relative}: {p}" for p in synthetic_problems(document)]
        covered.setdefault(document["layer"], set()).update(document["covers"])

    for layer, tags in sorted(themes.items()):
        for tag in sorted(tags - covered.get(layer, set())):
            problems.append(f"coverage.json: thème {layer} non couvert : {tag}")

    mappings = sorted((directory / "mappings").rglob("*.json"))
    for path in mappings:
        problems += mapping_problems(path, path.relative_to(directory).as_posix(), schemas)
    return problems, count, len(datasets), len(mappings)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="validate", description="Valide contracts/fixtures/ (X1.1).")
    parser.add_argument("--root", default=str(pathlib.Path(__file__).resolve().parents[2]))
    try:
        arguments = parser.parse_args(argv)
    except SystemExit as exit_:
        return int(exit_.code or 0)
    root = pathlib.Path(arguments.root)
    if not (root / "contracts" / "fixtures").is_dir():
        print(f"validate: {root}/contracts/fixtures introuvable", file=sys.stderr)
        return 2
    problems, cases, datasets, mappings = validate(root)
    for problem in problems:
        print(f"validate: {problem}", file=sys.stderr)
    if problems:
        print(f"validate: ECHEC ({len(problems)} écarts)", file=sys.stderr)
        return 1
    print(f"validate: ok ({cases} cas, {datasets} jeux, {mappings} mappings)")
    return 0


if __name__ == "__main__":
    # Console Windows en cp1252 : un message hors de ce jeu ne doit pas faire échouer.
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(errors="backslashreplace")
    sys.exit(main())
