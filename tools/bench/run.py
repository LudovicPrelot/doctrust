#!/usr/bin/env python3
"""Lanceur de conformité et de charges Doctrust (docs/reference-php-et-memoire.md § X1.2 et X1.3).

    python -I tools/bench/run.py contract --engine <sqlite|postgres> --layer dbal
        --fixtures <dossier> --out <dossier> [--program <exécutable>] [--program-arg=<arg>]...
        [--case <id>]... [--known-gaps <fichier>] [--timeout <secondes>] [--max-line-bytes <octets>]
    python -I tools/bench/run.py load --engine <sqlite|postgres> --scenario writes --rows <n>
        --batch-size <n> [--incomplete-batch <indice>] --out <dossier> [--program <exécutable>]
        [--program-arg=<arg>]... [--timeout <secondes>] [--max-line-bytes <octets>] [--observe]
    python -I tools/bench/run.py load --engine <sqlite|postgres> --scenario reads --roots <n>
        --fanout <n> --chunk <n> [--mode <stream|buffered>] --out <dossier> [...]
    python -I tools/bench/run.py load --engine <sqlite|postgres> --scenario worker --requests <n>
        --concurrency <1-4> --rate <lots/s> --keys <n> --corpus <n> --out <dossier> [...]
    python -I tools/bench/run.py load ... --scenario slow-consumer <options de worker>
        --consumer-delay-us <µs> --out <dossier> [...]
    python -I tools/bench/run.py load ... --scenario growth --rows <n> --batch-size <n>
        --payload <octets> --out <dossier> [...]
    python -I tools/bench/run.py load ... --driver sqlx ...   (le témoin pilote direct, X1.3.d)
    python -I tools/bench/run.py witness <options de load, sans --driver>
    python -I tools/bench/run.py endurance --profile <nom> --engine <sqlite|postgres> --out <dossier>
        [--runs <2-100>] [--seed <n>] [--profiles <fichier>] [--program <exécutable>]
        [--program-arg=<arg>]... [--timeout <secondes>] [--max-line-bytes <octets>]
    python -I tools/bench/run.py compare --baseline <série> --candidate <série> --out <dossier>

`load` (X1.3) lance une fois le programme de charge (target/debug/doctrust-load par
défaut), lit sa trace comme `contract`, puis la compare à l'attente qu'il calcule
lui-même : pour writes et growth, résultat et erreur de chaque paquet, état final
(lignes, identifiants extrêmes, empreinte FNV-1a 64 bits) ; pour reads, SQL,
allers-retours, lignes, octets et empreinte de chaque lecture ; pour worker et
slow-consumer, erreur et issue de chaque lot, état final de slot et pool rendu
(toutes ses sessions inactives, jamais plus que sa taille). Il rend 0 seulement pour une trace
complète et conforme ; ses mesures de durée sont reportées sans être jugées
(tools/bench/README.md § Charges).

Le rapport de `load` porte aussi les indicateurs du run (X1.4.c, § X1.4 point 3), tirés
de sa seule trace masquée et de la série du lanceur : percentiles p50 et p95 au rang le
plus proche des unités, du temps jusqu'à la première ligne et du retard, hors démarrage à
froid et préchauffage ; débit ; pic RSS ; lots en vol ; connexions prêtées ; annulations ;
erreurs par catégorie ; transactions.

`witness` (X1.3.d) rejoue la même charge sur doctrust puis sur le témoin SQLx
(`load --driver sqlx`), chacun dans <out>/<pilote>, et ne déclare la paire comparable
que si les deux runs sont conformes et leurs traces identiques, durées et pool exceptés.
Seule une paire comparable reporte les coûts des deux runs ; aucun écart n'est calculé
sur des sorties différentes. Il rend 0 pour une paire comparable, 1 sinon
(tools/bench/README.md § Témoin pilote direct).

`load --observe` et `witness --observe` (X1.4.b) suivent la mémoire du programme de charge.
Le lanceur relève le RSS et son pic sur le PID exact du processus lancé, au moins chaque
seconde, du lancement à la fin du flux (/proc/<pid>/status sous Linux,
K32GetProcessMemoryInfo sous Windows). Le programme, lancé avec --observe, désigne son PID
par l'événement engine, puis émet un sample après chaque fin d'unité (paquet, lecture ou
lot). Le rapport garde la série (run.memory) et son contrôle (observation) : un PID
étranger, une unité sans échantillon ou une série trouée de plus d'une seconde rendent la
charge anormale, comme un relevé impossible. Hors Linux et Windows, --observe rend 3 sans
rien lancer. Le relevé du programme n'entre pas dans la durée de l'unité qu'il suit ; il
entre dans celle de la charge (run) et, pour le worker, dans le retard des lots suivants (lag).

`endurance` (X1.4) rejoue un profil de tools/bench/profiles.json en --runs répétitions
appariées doctrust et témoin SQLx, dans un ordre équilibré tiré de --seed, sur le build
release (target/release/doctrust-load par défaut ; un build debug rend 3). Chaque run
passe par `load --observe` dans <out>/runs/<ii>-<pilote> et garde ses bruts. Une paire n'est
comparable que si ses deux runs sont conformes et leurs traces identiques ; seule une
paire comparable reporte le démarrage à froid, le préchauffage et le régime établi de ses
unités, les indicateurs de ses deux runs et leurs fenêtres d'endurance : le préchauffage,
puis dix fenêtres régulières et la dérive de la médiane des points après nettoyage, de la
première à la dernière. manifest.json consigne la série (profil, build, graine, ordre,
schéma, transport, réglages, pool, processus mesuré, relevés mémoire, fenêtres,
statistique) avant le premier run ; report.json, ses paires, puis la médiane de leurs
ratios doctrust / SQLx de pic RSS et de p95, avec son intervalle bootstrap à 95 %, marquée
incertaine sous dix paires. Il rend
0 si toutes les paires sont comparables, 1 sinon, 3 si l'environnement interrompt la
série (tools/bench/README.md § Endurance).

`compare` (X1.4.d) confronte deux séries d'endurance sans rejouer aucune charge : pour
chaque pilote, les ratios candidate / référence de pic RSS et de p95, répétition par
répétition, avec la même statistique. Il ne lit que leur manifest.json et leur report.json.
Deux séries de charge, de graine ou d'ordre différents sont refusées (2) ; une répétition
dont les sorties diffèrent, ou non comparable dans l'une des séries, est écartée. Il rend
0 si toutes les répétitions sont utilisées, 1 sinon, 3 si une série est illisible
(tools/bench/README.md § Comparaison de séries).

`contract` lance le programme sous test une fois par cas de <fixtures>/<layer>/ prévu
pour le moteur, sans shell, dans son propre groupe de processus :

    <programme> [args…] --engine <moteur> --fixtures <dossier> --case <chemin du cas>

Il lit le JSONL de stdout ligne à ligne pendant l'exécution, valide chaque événement
(format v1, tools/bench/README.md) et met stderr de côté, secrets masqués. Une trace
n'est complète que si toutes ses lignes sont valides, si elle se termine par
`lifecycle end` et si le code de sortie vaut 0. Sinon, la première anomalie la classe :
invalid, truncated, oversized, timeout, killed, failed ou partial. Au délai, l'arbre
du programme est tué puis attendu.

Chaque trace, même anormale, est ensuite comparée aux `expect` des opérations du cas
(contracts/fixtures/README.md § Comparaison) : l'attente fait foi, une attente non
observée est un écart, et seule une variante déclarée pour le moteur lancé est
vérifiée. Le rapport garde l'état de chaque attente et le premier écart utile, avec
le chemin de l'attente dans le cas.

Le programme par défaut est target/debug/doctrust-conformance. Un cas qui requiert une
capacité absente du moteur (table UNSUPPORTED) n'est pas lancé : il est ignoré avec sa
raison et ne compte jamais comme réussi. --engine postgres exige ORM_TEST_POSTGRES_URL ;
--layer orm est refusé jusqu'à R4.5.

--known-gaps lit une liste versionnée d'écarts connus (tools/bench/known-gaps.json). Un
cas qui montre exactement l'écart déclaré (un seul écart, au chemin déclaré) reste
divergent dans le rapport, mais ne rend pas le code non nul. Un écart déclaré qui n'est
pas retrouvé tel quel (cas conforme, trace anormale, autre écart) rend 1 : la liste
doit suivre le produit. Une liste illisible ou contraire au corpus rend 3.

Sorties dans --out (absent ou vide) : traces/<id>.jsonl (lignes valides),
stderr/<id>.log et report.json (cas, statut, premier écart, sélection, environnement,
écarts connus).

Code retour : 0 tous les cas lancés sont complets et conformes, ou divergents d'un écart
connu, chaque écart connu du moteur est retrouvé et le rapport couvre tout le corpus du
moteur ; 1 au moins une trace anormale ou divergente hors écart connu, un écart connu
non retrouvé, ou un rapport incomplet (dont un --case qui ne couvre pas tout le corpus du
moteur) ; 2 usage invalide ; 3 environnement absent (programme, fixtures, URL PostgreSQL,
liste d'écarts connus, relevé mémoire de --observe hors Linux et Windows) ; 4 couche non disponible ; 70 erreur interne du
lanceur. Python standard uniquement.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import itertools
import json
import math
import os
import pathlib
import platform
import queue
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from typing import IO, Any, Callable, Iterable, Iterator, Mapping
from urllib.parse import parse_qsl, urlsplit

EXIT_OK = 0
EXIT_ABNORMAL = 1
EXIT_USAGE = 2
EXIT_ENVIRONMENT = 3
EXIT_UNAVAILABLE = 4
EXIT_INTERNAL = 70

FORMAT_VERSION = 1
REPORT_VERSION = 3
DEFAULT_PROGRAM = "target/debug/doctrust-conformance"  # cargo build --locked -p doctrust-conformance
DEFAULT_TIMEOUT_S = 60.0
DEFAULT_MAX_LINE_BYTES = 8 * 1024 * 1024
# Après l'arrêt forcé, délai laissé aux lignes déjà émises pour être lues.
KILL_GRACE_S = 2.0
# Attente des fils de lecture une fois le flux clos ou abandonné.
READER_JOIN_S = 0.5
# Lignes lues d'avance : borne la mémoire si la validation est plus lente que l'émission.
QUEUE_LINES = 64
POSIX = os.name != "nt"

ENGINES = ("sqlite", "postgres")
LAYERS = ("dbal", "orm")
PHASES = ("setup", "run", "cleanup")
ENVELOPE_KEYS = {"v", "case", "phase", "step", "event", "data"}
RESULT_KEYS = {"affected", "rows", "key", "connection", "commit_outcome"}
ERROR_REQUIRED = ("category", "phase")
ERROR_OPTIONAL = {"constraint", "sql_state", "engine_code", "transient", "message"}
CASE_ID = re.compile(r"^[a-z0-9][a-z0-9._-]*$")
ORM_UNAVAILABLE = "couche orm indisponible jusqu'à R4.5 : aucun cas ORM n'est rejoué"
# Capacités (requires des cas) qu'un moteur n'offre pas. Un cas qui en dépend n'est pas lancé :
# il est ignoré avec cette raison et ne compte jamais comme réussi. La table appartient au
# lanceur : le programme sous test ne peut pas se dispenser d'un cas.
UNSUPPORTED = {
    "sqlite": {"fault-injection": "SQLite embarqué : pas de lien à perdre pendant COMMIT "
                                  "(écart documenté de R3.3, tests/contracts/dbal.rs)"},
}
STATUSES = ("conforming", "divergent", "abnormal", "ignored")
# Écarts connus (--known-gaps, tools/bench/README.md § Écarts connus) : liste versionnée des
# divergences admises. Chacune fige l'unique écart d'un cas sur un moteur : son chemin, son
# statut et l'extrait observé, pour qu'une régression au même endroit ne passe pas pour lui.
KNOWN_GAPS_VERSION = 1
KNOWN_GAP_KEYS = ("engine", "layer", "case", "path", "status", "observed", "reason", "ticket")
TICKET = re.compile(r"[A-Z][A-Z0-9]*-[0-9]+")  # toujours avec fullmatch
POINTER_INDEX = re.compile(r"0|[1-9][0-9]*")

# Secrets : mêmes formes que redact() de tools/evidence/run.sh.
DSN_ENV = ("ORM_TEST_POSTGRES_URL",)
SECRET_NAMES = r"PASSWORD|PASSWD|SECRET|TOKEN|API_?KEY|CREDENTIAL"
SECRET_NAME = re.compile(SECRET_NAMES, re.IGNORECASE)
SECRET_VALUE = r"(?:'[^']*'|\"(?:[^\"\\]|\\.)*\"|[^\s,;&]+)"
URL_PASSWORD = re.compile(r"(\b[a-z][a-z0-9+.-]*://[^\s:/@]*:)[^\s@]+@", re.IGNORECASE)
SECRET_OPTION = re.compile(rf"(--[A-Za-z0-9_-]*(?:{SECRET_NAMES})[A-Za-z0-9_-]*)(=|\s+|$){SECRET_VALUE}?",
                           re.IGNORECASE)
SECRET_ASSIGN = re.compile(rf"(\b[A-Za-z0-9_]*(?:{SECRET_NAMES})[A-Za-z0-9_]*\"?)(\s*[:=]\s*){SECRET_VALUE}",
                           re.IGNORECASE)
AUTH_TOKEN = re.compile(r"\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+")


class TraceError(Exception):
    """Ligne de trace non conforme au format v1."""


class FixtureError(Exception):
    """Cas illisible ou mal identifié."""


class LaunchError(Exception):
    """Programme sous test impossible à lancer."""


class KnownGapsError(Exception):
    """Liste d'écarts connus illisible, mal formée ou contraire au corpus."""


def is_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def environment_secrets(env: Mapping[str, str]) -> list[str]:
    """Valeurs à ne jamais recopier : variables au nom de secret, DSN et son mot de passe.

    Chacune figure aussi sous ses formes échappées en JSON (« " », « \\ », contrôles, non-ASCII) :
    recopiée dans un texte JSON, elle n'apparaît plus en clair dans la ligne ni dans l'extrait.
    """
    values = set()
    for name, value in env.items():
        if name in DSN_ENV or SECRET_NAME.search(name):
            values.add(value)
        if name in DSN_ENV:
            try:
                password = urlsplit(value).password
            except ValueError:
                password = None
            if password:
                values.add(password)
    plain = {value for value in values if len(value) >= 4}
    escaped = {json.dumps(value, ensure_ascii=ascii_only)[1:-1] for value in plain for ascii_only in (False, True)}
    return sorted(plain | escaped, key=len, reverse=True)


def contains_secret(text: str, secrets: list[str]) -> bool:
    return (any(secret in text for secret in secrets) or bool(URL_PASSWORD.search(text))
            or bool(SECRET_ASSIGN.search(text)) or bool(SECRET_OPTION.search(text))
            or bool(AUTH_TOKEN.search(text)))


def redact(text: str, secrets: list[str]) -> str:
    for secret in secrets:
        text = text.replace(secret, "***")
    text = URL_PASSWORD.sub(r"\1***@", text)
    text = SECRET_OPTION.sub(lambda m: f"{m.group(1)}{m.group(2)}***", text)
    text = SECRET_ASSIGN.sub(r"\1\2***", text)
    return AUTH_TOKEN.sub(r"\1 ***", text)


def redact_file(path: pathlib.Path, secrets: list[str]) -> None:
    """Masque le fichier entier d'un coup, pour ne jamais couper un secret en deux."""
    raw = path.read_bytes()
    # latin-1 est bijectif : les octets non UTF-8 du programme sont conservés tels quels.
    text = raw.decode("latin-1")
    masked = redact(text, [secret.encode("utf-8").decode("latin-1") for secret in secrets])
    if masked != text:
        path.write_bytes(masked.encode("latin-1"))


def reject_constant(name: str) -> Any:
    raise TraceError(f"constante JSON non admise : {name}")


def reject_duplicates(pairs: list[tuple[str, Any]]) -> dict:
    result: dict = {}
    for key, value in pairs:
        if key in result:
            raise TraceError(f"clé en double : {key}")
        result[key] = value
    return result


class TraceChecker:
    """Valide les événements d'un cas dans l'ordre d'arrivée."""

    def __init__(self, case_id: str, secrets: list[str], checks: Mapping[str, Any] | None = None) -> None:
        self.case_id = case_id
        self.secrets = secrets
        # Types d'événements admis : ceux des cas par défaut, LOAD_CHECKS pour une charge, LOAD_OBSERVED_CHECKS
        # pour une charge observée.
        self.checks = DATA_CHECKS if checks is None else checks
        self.count = 0
        self.phase = 0
        self.step = 0
        self.ended = False

    def check(self, raw: bytes) -> None:
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise TraceError(f"UTF-8 invalide à l'octet {exc.start}") from None
        if contains_secret(text, self.secrets):
            raise TraceError("la ligne contient un secret (DSN, mot de passe ou jeton) : non recopiée")
        try:
            event = json.loads(text, parse_constant=reject_constant, object_pairs_hook=reject_duplicates)
        except json.JSONDecodeError as exc:
            raise TraceError(f"JSON invalide : {exc.msg} (colonne {exc.colno})") from None
        except RecursionError:
            raise TraceError("JSON invalide : imbrication trop profonde") from None
        except ValueError as exc:
            raise TraceError(f"JSON invalide : {exc}") from None
        if not isinstance(event, dict):
            raise TraceError("un événement est un objet JSON")
        if self.ended:
            raise TraceError("événement après lifecycle end")
        unknown = sorted(set(event) - ENVELOPE_KEYS)
        if unknown:
            raise TraceError(f"champ d'enveloppe inconnu : {', '.join(unknown)}")
        if not is_int(event.get("v")) or event["v"] != FORMAT_VERSION:
            raise TraceError(f"v vaut {FORMAT_VERSION}")
        if event.get("case") != self.case_id:
            raise TraceError(f"cas {event.get('case')!r} au lieu de {self.case_id!r}")
        phase = event.get("phase")
        if phase not in PHASES:
            raise TraceError(f"phase inconnue : {phase!r}")
        index = PHASES.index(phase)
        if index < self.phase:
            raise TraceError(f"phase {phase} après {PHASES[self.phase]}")
        if phase == "run":
            step = event.get("step")
            if not is_int(step) or step < 0:
                raise TraceError("step obligatoire en phase run : entier positif ou nul")
            if self.phase == index and step < self.step:
                raise TraceError(f"step {step} après {self.step}")
        elif "step" in event:
            raise TraceError("step réservé à la phase run")
        kind = event.get("event")
        checker = self.checks.get(kind) if isinstance(kind, str) else None
        if checker is None:
            raise TraceError(f"événement inconnu : {kind!r}")
        data = event.get("data")
        if not isinstance(data, dict):
            raise TraceError(f"{kind} : data est un objet")
        checker(kind, data)
        status = data.get("status") if kind == "lifecycle" else None
        if self.count == 0 and status != "start":
            raise TraceError("le premier événement est lifecycle start")
        if status == "start" and (self.count > 0 or phase != "setup"):
            raise TraceError("lifecycle start ouvre la trace, en phase setup")
        if status == "end" and phase != "cleanup":
            raise TraceError("lifecycle end ferme la trace, en phase cleanup")
        self.phase = index
        if phase == "run":
            self.step = event["step"]
        self.ended = status == "end"
        self.count += 1


def exact_keys(kind: str, data: dict, keys: set[str]) -> None:
    if set(data) != keys:
        raise TraceError(f"{kind} : data porte exactement {', '.join(sorted(keys))}")


def check_lifecycle(kind: str, data: dict) -> None:
    exact_keys(kind, data, {"status"})
    if data["status"] not in ("start", "end"):
        raise TraceError(f"lifecycle : status inconnu {data['status']!r}")


def check_tx_state(kind: str, data: dict) -> None:
    exact_keys(kind, data, {"depth"})
    if not is_int(data["depth"]) or data["depth"] < 0:
        raise TraceError("tx_state : depth est un entier positif ou nul")


def check_db_state(kind: str, data: dict) -> None:
    exact_keys(kind, data, {"state"})
    if not isinstance(data["state"], dict):
        raise TraceError("db_state : state est un objet")


def check_result(kind: str, data: dict) -> None:
    unknown = sorted(set(data) - RESULT_KEYS)
    if not data or unknown:
        raise TraceError(f"result : data porte au moins un champ parmi {', '.join(sorted(RESULT_KEYS))}"
                         + (f" (inconnu : {', '.join(unknown)})" if unknown else ""))


def check_error(kind: str, data: dict) -> None:
    for key in ERROR_REQUIRED:
        if not isinstance(data.get(key), str) or not data[key]:
            raise TraceError(f"error : champ {key} manquant ou vide")
    unknown = sorted(set(data) - set(ERROR_REQUIRED) - ERROR_OPTIONAL)
    if unknown:
        raise TraceError(f"error : champ inconnu {', '.join(unknown)}")
    if "transient" in data and not isinstance(data["transient"], bool):
        raise TraceError("error : transient est un booléen")


DATA_CHECKS = {
    "lifecycle": check_lifecycle,
    "result": check_result,
    "db_state": check_db_state,
    "tx_state": check_tx_state,
    "error": check_error,
}


# --- comparaison à l'attente du cas (contracts/fixtures/README.md § Comparaison) ---

# Taille maximale d'un extrait de valeur dans le rapport : jamais un tableau entier.
EXCERPT_CHARS = 512
DIVERGING = ("mismatch", "missing", "unexpected")
CHECKED = ("match", "mismatch", "missing")
# Ordre de contrôle dans une étape : l'erreur vient d'abord, car elle explique ce qui manque ensuite.
EXPECT_ORDER = ("commit_outcome", "affected", "key", "connection", "rows", "depth", "state", "state_one_of")
RESULT_EXPECTS = ("commit_outcome", "affected", "key", "connection")
ERROR_FIELDS = ("category", "phase", "constraint", "transient")
# Variantes moteur : objets indexés par moteur dans l'attente, chaînes simples dans la trace.
ERROR_VARIANTS = {"sql_state": "postgres", "engine_code": "sqlite"}  # variante → seul moteur qui l'annonce
MISSING: Any = object()  # valeur non observée, distincte de toute valeur JSON (null compris)


def bound(text: str, secrets: list[str]) -> str:
    """Extrait d'au plus EXCERPT_CHARS caractères, masqué avant d'être coupé : un secret n'est jamais
    coupé en deux."""
    text = redact(text, secrets)
    return text if len(text) <= EXCERPT_CHARS else text[:EXCERPT_CHARS - 1] + "…"


def row_key(row: Any) -> str:
    """Forme textuelle d'une valeur canonique : json.dumps distingue 1, 1.0, true et -0.0."""
    return json.dumps(row, sort_keys=True, ensure_ascii=False)


def canonical_equal(left: Any, right: Any) -> bool:
    """Égalité de deux valeurs canoniques, par la même règle que le décompte des multisets."""
    return row_key(left) == row_key(right)


def pointer(*parts: Any) -> str:
    """Fragment de JSON Pointer (RFC 6901) : /operations/2/expect/rows."""
    return "".join("/" + str(part).replace("~", "~0").replace("/", "~1") for part in parts)


def rows_shape(rows: Any) -> bool:
    return (isinstance(rows, dict) and rows.get("order") in ("sequence", "multiset")
            and isinstance(rows.get("columns"), list) and isinstance(rows.get("values"), list))


def expect_problem(expect: Any) -> str | None:
    """Forme minimale que lit le comparateur ; le schéma complet relève de tools/fixtures/validate.py."""
    if not isinstance(expect, dict):
        return "expect n'est pas un objet"
    if "rows" in expect and not rows_shape(expect["rows"]):
        return "rows sans order, columns ou values"
    alternatives = expect.get("state_one_of", [])
    if not isinstance(alternatives, list):
        return "state_one_of n'est pas une liste"
    for state in ([expect["state"]] if "state" in expect else []) + alternatives:
        # Un état vide ne contrôlerait rien : l'attente disparaîtrait en succès silencieux.
        if not isinstance(state, dict) or not state or not all(rows_shape(rows) for rows in state.values()):
            return "état vide ou sans tables de lignes (order, columns, values)"
    error = expect.get("error", {})
    if not isinstance(error, dict):
        return "error n'est pas un objet"
    for field, engine in ERROR_VARIANTS.items():
        # Une clé hors schéma (« Postgres ») ne serait vérifiée sur aucun moteur.
        variants = error.get(field)
        if field in error and (not isinstance(variants, dict) or set(variants) != {engine}
                               or not isinstance(variants[engine], str)):
            return f"error.{field} n'est pas un objet indexé par le seul moteur {engine}"
    return None


def public_error(data: dict) -> dict:
    """Erreur observée sans son message, qui n'est ni comparé ni recopié."""
    return {key: value for key, value in data.items() if key != "message"}


Difference = tuple[str, str, Any, Any, str]  # (suffixe du chemin, statut, attendu, observé, motif)


def rows_difference(expected: dict, observed: Any) -> Difference | None:
    """Premier écart entre des lignes attendues et observées ; None si elles concordent."""
    if observed is MISSING:
        return "", "missing", expected, MISSING, "aucune ligne observée"
    if not isinstance(observed, dict):
        return "", "mismatch", expected, observed, "lignes observées sans la forme {columns, values}"
    columns = observed.get("columns", MISSING)
    if columns is MISSING:
        return "/columns", "missing", expected["columns"], MISSING, "colonnes non observées"
    if not canonical_equal(expected["columns"], columns):
        return "/columns", "mismatch", expected["columns"], columns, "colonnes différentes"
    wanted, values = expected["values"], observed.get("values", MISSING)
    if not isinstance(values, list):
        status = "missing" if values is MISSING else "mismatch"
        return "/values", status, wanted, values, "valeurs des lignes non observées"
    if expected["order"] == "multiset":
        return multiset_difference(wanted, values)
    for index, (want, got) in enumerate(zip(wanted, values)):
        if not canonical_equal(want, got):
            return pointer("values", index), "mismatch", want, got, f"ligne {index} différente"
    if len(values) < len(wanted):
        seen = len(values)
        return (pointer("values", seen), "missing", wanted[seen], MISSING,
                f"{len(wanted)} lignes attendues, {seen} observées")
    if len(values) > len(wanted):
        # Aucune ligne attendue à désigner : le chemin s'arrête au tableau, l'indice observé va au motif.
        return ("/values", "mismatch", MISSING, values[len(wanted)],
                f"ligne observée {len(wanted)} en trop : {len(wanted)} attendues, {len(values)} observées")
    return None


def multiset_difference(wanted: list, values: list) -> Difference | None:
    """Comparaison sans ordre, doublons compris."""
    remaining = collections.Counter(row_key(row) for row in values)
    for index, row in enumerate(wanted):
        key = row_key(row)
        if remaining[key] == 0:
            return pointer("values", index), "missing", row, MISSING, "ligne attendue absente (doublons compris)"
        remaining[key] -= 1
    for row in values:
        if remaining[row_key(row)] > 0:
            return ("/values", "mismatch", MISSING, row,
                    f"ligne observée en trop : {len(wanted)} attendues, {len(values)} observées")
    return None


def state_difference(expected: dict, observed: dict) -> str | None:
    """Premier écart d'un état admis, en une phrase ; None s'il concorde."""
    for table, want in expected.items():
        if table not in observed:
            return f"{pointer(table)} : table absente"
        difference = rows_difference(want, observed[table])
        if difference is not None:
            return f"{pointer(table)}{difference[0]} : {difference[4]}"
    return None


class StepObservation:
    """Ce que la trace a observé pour une opération (événements d'un même step)."""

    def __init__(self, step: int) -> None:
        self.step = step
        self.result: dict = {}
        self.error: dict | None = None
        self.depth: Any = MISSING
        self.state: Any = MISSING
        self.duplicates: list[str] = []

    def duplicate(self, name: str) -> None:
        if name not in self.duplicates:
            self.duplicates.append(name)

    def add(self, kind: str, data: dict) -> None:
        # La dernière valeur fait foi (niveau et état après l'opération) ; la première erreur, cause
        # des suivantes, est gardée. Toute répétition est un écart : l'observation est ambiguë.
        if kind == "result":
            for key, value in data.items():
                if key in self.result:
                    self.duplicate(f"result.{key}")
                self.result[key] = value
        elif kind == "error":
            if self.error is not None:
                self.duplicate("error")
            else:
                self.error = data
        elif kind == "tx_state":
            if self.depth is not MISSING:
                self.duplicate("tx_state")
            self.depth = data["depth"]
        elif kind == "db_state":
            if self.state is not MISSING:
                self.duplicate("db_state")
            self.state = data["state"]


class Comparison:
    """État de chaque attente d'un cas, dans l'ordre de contrôle, et premier écart utile."""

    def __init__(self, engine: str, secrets: list[str]) -> None:
        self.engine = engine
        self.secrets = secrets
        self.expectations: list[dict] = []
        self.first: dict | None = None
        self.first_entry: dict | None = None

    def bound(self, text: str) -> str:
        return bound(text, self.secrets)

    def excerpt(self, value: Any) -> str | None:
        return None if value is MISSING else self.bound(json.dumps(value, ensure_ascii=False))

    def record(self, path: str, step: int | None, status: str, *, at: str | None = None,
               expected: Any = MISSING, observed: Any = MISSING, reason: str = "") -> dict:
        entry: dict = {"path": path, "step": step, "status": status}
        if status in DIVERGING:
            entry["reason"] = self.bound(reason)
            if self.first is None:
                self.first_entry = entry
                self.first = {"path": path if at is None else at, "step": step, "status": status,
                              "expected": self.excerpt(expected), "observed": self.excerpt(observed),
                              "reason": entry["reason"]}
        self.expectations.append(entry)
        return entry

    def amend(self, entry: dict, reason: str) -> None:
        """Complète le motif d'un écart déjà rapporté, premier écart compris."""
        entry["reason"] = self.bound(reason)
        if self.first is not None and self.first_entry is entry:
            self.first["reason"] = entry["reason"]

    def value(self, path: str, step: int, expected: Any, observed: Any) -> None:
        if observed is MISSING:
            self.record(path, step, "missing", expected=expected, reason="non observé")
        elif canonical_equal(expected, observed):
            self.record(path, step, "match")
        else:
            self.record(path, step, "mismatch", expected=expected, observed=observed, reason="valeur différente")

    def rows(self, path: str, step: int, expected: dict, observed: Any) -> None:
        difference = rows_difference(expected, observed)
        if difference is None:
            self.record(path, step, "match")
            return
        suffix, status, want, got, reason = difference
        self.record(path, step, status, at=path + suffix, expected=want, observed=got, reason=reason)

    def state(self, path: str, step: int, expected: dict, observed: Any) -> None:
        if observed is MISSING:
            self.record(path, step, "missing", expected=expected, reason="aucun db_state observé")
            return
        for table, want in expected.items():
            if table in observed:
                self.rows(path + pointer(table), step, want, observed[table])
            else:
                self.record(path + pointer(table), step, "missing", expected=want,
                            reason="table absente de l'état observé")

    def state_one_of(self, path: str, step: int, alternatives: list, observed: Any) -> None:
        if observed is MISSING:
            self.record(path, step, "missing", expected=alternatives, reason="aucun db_state observé")
            return
        reasons = []
        for index, alternative in enumerate(alternatives):
            difference = state_difference(alternative, observed)
            if difference is None:
                self.record(path, step, "match")
                return
            reasons.append(f"état {index} {difference}")
        # L'observé est restreint aux tables que nomment les états admis : une table en plus est ignorée.
        named = {table: observed[table] for alternative in alternatives for table in alternative if table in observed}
        self.record(path, step, "mismatch", expected=alternatives, observed=named,
                    reason=f"aucun des {len(alternatives)} états admis ne correspond ({' ; '.join(reasons)})")

    def error(self, path: str, step: int, expected: dict, observed: dict | None) -> None:
        if observed is None:
            self.record(path, step, "missing", expected=expected, reason="aucune erreur observée")
            return
        for field in ERROR_FIELDS:
            if field in expected:
                self.value(path + pointer(field), step, expected[field], observed.get(field, MISSING))
        for field in ERROR_VARIANTS:
            variants = expected.get(field)
            for engine, want in (variants.items() if isinstance(variants, dict) else ()):
                if engine == self.engine:
                    self.value(path + pointer(field, engine), step, want, observed.get(field, MISSING))
                else:
                    self.record(path + pointer(field, engine), step, "not_applicable")

    def operation(self, index: int, operation: dict, observation: StepObservation) -> None:
        expect = operation.get("expect") or {}
        base = pointer("operations", index)
        if "error" in expect:
            self.error(base + pointer("expect", "error"), index, expect["error"], observation.error)
        elif observation.error is not None:
            self.record(base, index, "unexpected", observed=public_error(observation.error),
                        reason="erreur non attendue")
        for name in observation.duplicates:
            self.record(base, index, "unexpected", reason=f"{name} observé plusieurs fois dans l'étape")
        keys = [key for key in EXPECT_ORDER if key in expect]
        keys += [key for key in expect if key not in EXPECT_ORDER and key != "error"]
        for key in keys:
            path, want = base + pointer("expect", key), expect[key]
            if key in RESULT_EXPECTS:
                self.value(path, index, want, observation.result.get(key, MISSING))
            elif key == "depth":
                self.value(path, index, want, observation.depth)
            elif key == "rows":
                self.rows(path, index, want, observation.result.get("rows", MISSING))
            elif key == "state":
                self.state(path, index, want, observation.state)
            elif key == "state_one_of":
                self.state_one_of(path, index, want, observation.state)
            else:
                self.record(path, index, "missing", expected=want,
                            reason=f"aucun événement v1 ne porte « {key} » (ORM, R4.5)")

    def report(self) -> dict:
        diverging = sum(1 for entry in self.expectations if entry["status"] in DIVERGING)
        return {
            "verdict": "divergent" if diverging else "conforming",
            "checked": sum(1 for entry in self.expectations if entry["status"] in CHECKED),
            "diverging": diverging,
            "first_diff": self.first,
            "expectations": self.expectations,
        }


def compare_case(case: dict, engine: str, events: Iterable[dict], secrets: list[str]) -> dict:
    """Compare une trace (événements v1 déjà validés, dans l'ordre) aux expect du cas.

    Les événements d'une opération partagent son indice (step). Une étape est comparée
    dès que la suivante commence, puis libérée : un seul db_state est gardé à la fois.
    Une opération sans événement est comparée à une observation vide (écarts missing).
    """
    operations = case["operations"]
    comparison = Comparison(engine, secrets)
    compared = 0  # opérations déjà comparées
    current: StepObservation | None = None
    # Étapes au-delà des opérations : un seul écart, complété du total, pour borner le rapport.
    beyond: dict | None = None
    beyond_steps = 0
    # Erreurs hors étape (setup, cleanup) : de même, une entrée par phase, complétée du total.
    outside: dict[str, list] = {}  # phase → [entrée, nombre d'erreurs]

    def flush(observation: StepObservation) -> None:
        nonlocal compared, beyond, beyond_steps
        for index in range(compared, min(observation.step, len(operations))):
            comparison.operation(index, operations[index], StepObservation(index))
        if observation.step < len(operations):
            comparison.operation(observation.step, operations[observation.step], observation)
        else:
            beyond_steps += 1
            if beyond is None:
                beyond = comparison.record(
                    pointer("operations"), observation.step, "unexpected",
                    reason=f"étape {observation.step} au-delà des {len(operations)} opérations du cas")
        compared = max(compared, observation.step + 1)

    def finish_run() -> None:
        nonlocal current, compared
        if current is not None:
            flush(current)
            current = None
        for index in range(compared, len(operations)):
            comparison.operation(index, operations[index], StepObservation(index))
        compared = max(compared, len(operations))

    for event in events:
        kind, phase = event["event"], event["phase"]
        if phase != "run":
            if phase == "cleanup":
                finish_run()  # plus d'opération après run : ce qui manque est constaté avant le nettoyage
            if kind == "error" and phase in outside:
                outside[phase][1] += 1
            elif kind == "error":
                # setup charge le jeu du cas (/fixture) ; cleanup supprime la base : racine du cas ("").
                entry = comparison.record(pointer("fixture") if phase == "setup" else "", None, "unexpected",
                                          observed=public_error(event["data"]), reason=f"erreur en phase {phase}")
                outside[phase] = [entry, 1]
            continue
        if current is not None and current.step != event["step"]:
            flush(current)
            current = None
        if current is None:
            current = StepObservation(event["step"])
        current.add(kind, event["data"])
    finish_run()
    if beyond is not None and beyond_steps > 1:
        comparison.amend(beyond, f"{beyond['reason']} ; {beyond_steps} étapes en trop au total")
    for phase, (entry, total) in outside.items():
        if total > 1:
            comparison.amend(entry, f"{entry['reason']} ; {total} erreurs en phase {phase} au total")
    return comparison.report()


def read_trace(path: pathlib.Path) -> Iterator[dict]:
    """Relit en flux les lignes valides conservées par run_case."""
    with open(path, "rb") as handle:
        for raw in handle:
            yield json.loads(raw)


def pump_stdout(stream: IO[bytes], items: queue.Queue, limit: int) -> None:
    """Découpe stdout en lignes ; une lecture ne garde jamais plus de limit + 2 octets."""
    try:
        while True:
            chunk = stream.readline(limit + 2)
            if not chunk:
                break
            if chunk.endswith(b"\n"):
                content = chunk[:-1]
                if content.endswith(b"\r"):
                    content = content[:-1]
                items.put(("oversized", None) if len(content) > limit else ("line", content))
            elif len(chunk) < limit + 2:
                items.put(("truncated", None))  # readline ne rend une ligne sans \n qu'en fin de flux
            else:
                items.put(("oversized", None))
                while chunk and not chunk.endswith(b"\n"):
                    chunk = stream.readline(limit + 2)
    except (OSError, ValueError):
        pass
    finally:
        items.put(("eof", None))


def pump_stderr(stream: IO[bytes], log: IO[bytes], counter: list[int]) -> None:
    try:
        while True:
            chunk = stream.read1(65536)  # rend ce qui est disponible, sans attendre 64 Kio
            if not chunk:
                break
            log.write(chunk)
            log.flush()
            counter[0] += len(chunk)
    except (OSError, ValueError):
        pass


# Relevé mémoire de --observe (X1.4.b) : celui du lanceur sur le PID exact du fils, et celui que le programme de
# charge annonce sur lui-même (crates/load/src/memory.rs), par système.
LAUNCHER_SOURCES = {"linux": "/proc/<pid>/status", "win32": "K32GetProcessMemoryInfo"}
PROGRAM_SOURCES = {"linux": "/proc/self/status", "win32": "K32GetProcessMemoryInfo"}
SAMPLE_INTERVAL_S = 0.25  # période de la série du lanceur, lue à chaque lancement
MAX_SAMPLE_GAP_MS = 1000  # § X1.4 point 2 : un relevé au moins chaque seconde, du lancement à la fin du flux


def memory_source() -> str | None:
    """Ce que la série du lanceur lit sur ce système ; None hors Linux et Windows."""
    return LAUNCHER_SOURCES.get(sys.platform)


def program_source() -> str | None:
    """Ce que le programme de charge lit sur lui-même sur ce système, annoncé par son événement engine."""
    return PROGRAM_SOURCES.get(sys.platform)


class MemoryReadError(Exception):
    """Relevé impossible sur un processus qui n'est pas prouvé fini : la série est en défaut, pas terminée."""


def parse_proc_status(text: str) -> tuple[int, int] | None:
    """RSS (VmRSS) et pic (VmHWM) d'un /proc/<pid>/status, en octets. None sans VmRSS : le noyau n'écrit ces lignes
    que tant que le processus a sa mémoire, qu'il rend en se terminant (zombie compris). Lève MemoryReadError sur
    un texte sans ligne State, qui n'est pas un status, ou sur des compteurs présents mais illisibles."""
    if re.search(r"^State:", text, re.MULTILINE) is None:
        raise MemoryReadError("/proc/<pid>/status sans ligne State")
    if re.search(r"^VmRSS:", text, re.MULTILINE) is None:
        return None
    values = []
    for key in ("VmRSS", "VmHWM"):
        match = re.search(rf"^{key}:[ \t]+([0-9]+) kB$", text, re.MULTILINE)
        if match is None:
            raise MemoryReadError(f"{key} illisible dans /proc/<pid>/status")
        values.append(int(match.group(1)) * 1024)
    return values[0], values[1]


class ProcStatusReader:
    """Relevé Linux : /proc/<pid>/status, relu à chaque relevé. Le fils n'est attendu qu'après la série : tant
    qu'elle court, son PID ne peut désigner aucun autre processus. Le fichier absent (ENOENT) ou le processus
    disparu pendant la lecture (ESRCH) prouvent sa fin ; toute autre erreur lève MemoryReadError."""

    def __init__(self, pid: int) -> None:
        self.path = f"/proc/{pid}/status"

    def read(self) -> tuple[int, int] | None:
        try:
            with open(self.path, encoding="utf-8", errors="replace") as handle:
                text = handle.read()
        except (FileNotFoundError, ProcessLookupError):
            return None
        except OSError as exc:
            raise MemoryReadError(f"{self.path} illisible : {exc.strerror or exc}") from None
        return parse_proc_status(text)

    def close(self) -> None:
        pass


class WindowsMemoryReader:
    """Relevé Windows : K32GetProcessMemoryInfo sur un handle ouvert juste après le lancement, qui désigne le
    même processus tant qu'il n'est pas fermé. WorkingSetSize et PeakWorkingSetSize sont le RSS et son pic. Seul
    le handle signalé (WAIT_OBJECT_0) prouve la fin du processus ; un handle refusé, une attente en échec ou un
    relevé refusé sur un processus vivant lèvent MemoryReadError, avec le code de GetLastError."""

    ACCESS = 0x1000 | 0x0010 | 0x0010_0000  # PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, SYNCHRONIZE
    WAIT_OBJECT_0, WAIT_TIMEOUT = 0, 0x102

    def __init__(self, pid: int) -> None:
        import ctypes
        from ctypes import wintypes

        class Counters(ctypes.Structure):  # PROCESS_MEMORY_COUNTERS (psapi.h)
            _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                        *((name, ctypes.c_size_t) for name in (
                            "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage",
                            "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage",
                            "PeakPagefileUsage"))]

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)  # type: ignore[attr-defined]
        kernel32.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        kernel32.OpenProcess.restype = wintypes.HANDLE
        kernel32.K32GetProcessMemoryInfo.argtypes = (wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD)
        kernel32.K32GetProcessMemoryInfo.restype = wintypes.BOOL
        kernel32.WaitForSingleObject.argtypes = (wintypes.HANDLE, wintypes.DWORD)
        kernel32.WaitForSingleObject.restype = wintypes.DWORD
        kernel32.CloseHandle.argtypes = (wintypes.HANDLE,)
        kernel32.CloseHandle.restype = wintypes.BOOL
        self.ctypes, self.kernel32, self.counters = ctypes, kernel32, Counters
        self.handle = kernel32.OpenProcess(self.ACCESS, False, pid) or None
        # Refusé : la série le dira au premier relevé, sans arrêter le lancement.
        self.refused = None if self.handle else f"OpenProcess refusé (erreur {ctypes.get_last_error()})"

    def ended(self) -> bool:
        state = self.kernel32.WaitForSingleObject(self.handle, 0)
        if state == self.WAIT_OBJECT_0:
            return True
        if state == self.WAIT_TIMEOUT:
            return False
        raise MemoryReadError(f"WaitForSingleObject rend {state:#x} (erreur {self.ctypes.get_last_error()})")

    def read(self) -> tuple[int, int] | None:
        if self.handle is None:
            raise MemoryReadError(self.refused or "handle du processus déjà fermé")
        if self.ended():
            return None  # un processus fini garde son handle, plus sa mémoire : la série s'arrête là
        counters = self.counters()
        counters.cb = self.ctypes.sizeof(counters)
        if not self.kernel32.K32GetProcessMemoryInfo(self.handle, self.ctypes.byref(counters), counters.cb):
            error = self.ctypes.get_last_error()
            if self.ended():
                return None  # fini entre l'attente et le relevé
            raise MemoryReadError(f"K32GetProcessMemoryInfo refusé (erreur {error})")
        return counters.WorkingSetSize, counters.PeakWorkingSetSize

    def close(self) -> None:
        if self.handle is not None:
            self.kernel32.CloseHandle(self.handle)
            self.handle = None


def open_memory_reader(pid: int) -> ProcStatusReader | WindowsMemoryReader | None:
    """Lecteur mémoire du processus pid sur ce système ; None hors Linux et Windows."""
    if sys.platform == "linux":
        return ProcStatusReader(pid)
    if sys.platform == "win32":
        return WindowsMemoryReader(pid)
    return None


def max_gap_ms(began: float, times: list[float], ended: float) -> int | None:
    """Plus long intervalle sans relevé, en millisecondes : du lancement au premier relevé, entre deux relevés,
    du dernier à la fin. None sans aucun relevé."""
    if not times:
        return None
    bounds = [began, *times, ended]
    return round(max(later - earlier for earlier, later in zip(bounds, bounds[1:])) * 1000)


class MemoryWatch:
    """Série du lanceur : un fil relève par reader le RSS et son pic toutes les interval secondes
    (SAMPLE_INTERVAL_S, lu à la création, par défaut), jusqu'à stop(), à la première lecture vide (processus
    prouvé fini) ou au premier relevé impossible (failure, une série en défaut), puis ferme reader. clock date
    chaque relevé ; began est l'instant où le processus est lancé, juste après spawn."""

    def __init__(self, reader: Any, began: float, interval: float | None = None,
                 clock: Callable[[], float] = time.monotonic) -> None:
        self.reader, self.began, self.clock = reader, began, clock
        self.interval = SAMPLE_INTERVAL_S if interval is None else interval
        self.samples: list[tuple[float, int, int]] = []
        self.ended: float | None = None
        self.failure: str | None = None
        self.stopping = threading.Event()
        self.thread = threading.Thread(target=self.watch, daemon=True)

    def start(self) -> MemoryWatch:
        self.thread.start()
        return self

    def watch(self) -> None:
        try:
            while True:
                try:
                    value = self.reader.read()
                except Exception as exc:  # MemoryReadError, ou défaut imprévu du lecteur : la série n'est plus sûre
                    self.failure = str(exc) if isinstance(exc, MemoryReadError) else f"{type(exc).__name__} : {exc}"
                    self.ended = self.clock()
                    return
                now = self.clock()
                if value is None:
                    self.ended = now
                    return
                self.samples.append((now, *value))
                if self.stopping.wait(self.interval):
                    return
        finally:
            self.reader.close()

    def join(self) -> None:
        self.thread.join()

    def stop(self) -> None:
        """Arrête la série ; l'instant de l'arrêt la clôt si le processus ne l'a pas déjà fait."""
        self.stopping.set()
        self.thread.join()
        if self.ended is None:
            self.ended = self.clock()

    def report(self, pid: int) -> dict:
        """La série relevée sur pid, en millisecondes depuis le lancement (t_ms), et son défaut : un relevé
        impossible, aucun relevé, ou un intervalle sans relevé de plus de MAX_SAMPLE_GAP_MS."""
        if self.ended is None:
            self.stop()
        gap = max_gap_ms(self.began, [at for at, _, _ in self.samples], self.ended)
        problem = (f"relevé impossible : {self.failure}" if self.failure is not None
                   else "aucun relevé du processus" if gap is None
                   else f"{gap} ms sans relevé, au-delà de {MAX_SAMPLE_GAP_MS} ms" if gap > MAX_SAMPLE_GAP_MS
                   else None)
        return {"pid": pid, "source": memory_source(), "interval_ms": round(self.interval * 1000),
                "samples": [{"t_ms": round((at - self.began) * 1000), "rss_bytes": rss, "peak_bytes": peak}
                            for at, rss, peak in self.samples],
                "peak_bytes": max((peak for _, _, peak in self.samples), default=None),
                "max_gap_ms": gap, "problem": problem}


def spawn(argv: list[str], env: Mapping[str, str] | None = None) -> subprocess.Popen:
    # Groupe ou session propre : l'arrêt forcé atteint aussi les descendants.
    isolation: dict[str, Any] = (
        {"start_new_session": True} if POSIX
        else {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}  # type: ignore[attr-defined]
    )
    try:
        return subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, env=env, **isolation)
    except OSError as exc:
        raise LaunchError(f"programme sous test non lançable : {argv[0]} ({exc.strerror})") from None


def kill_tree(proc: subprocess.Popen) -> None:
    if POSIX:
        try:
            os.killpg(proc.pid, signal.SIGKILL)  # type: ignore[attr-defined]
        except OSError:
            pass
    elif proc.poll() is None:
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(proc.pid)], stdin=subprocess.DEVNULL,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
    try:
        proc.kill()
    except OSError:
        pass


def run_case(case_id: str, case_path: pathlib.Path, rel: str, args: argparse.Namespace,
             program: str, out: pathlib.Path, secrets: list[str]) -> dict:
    argv = [program, *args.program_arg, "--engine", args.engine,
            "--fixtures", str(args.fixtures), "--case", str(case_path)]
    result = run_program(argv, TraceChecker(case_id, secrets), out, args.timeout, args.max_line_bytes, secrets)
    return {"id": case_id, "file": rel, **result}


def run_program(argv: list[str], checker: TraceChecker, out: pathlib.Path, timeout: float, limit: int,
                secrets: list[str], env: Mapping[str, str] | None = None,
                memory: Callable[[int], Any] | None = None) -> dict:
    """Lance argv et valide son JSONL au fil de l'eau : traces/<cas>.jsonl, stderr/<cas>.log. env remplace
    l'environnement hérité. memory (open_memory_reader, sous --observe) ouvre le lecteur mémoire du PID lancé :
    la série (MemoryWatch) court du lancement à la fin du flux et s'arrête avant que le processus soit tué ou
    attendu, donc tant que son PID ne peut désigner aucun autre processus ; le résultat la reporte sous memory,
    datée depuis le retour de spawn, quand le processus existe."""
    case_id = checker.case_id
    status: str | None = None
    problem: dict | None = None
    timed_out = False
    pipes_held = False
    line_no = 0
    stderr_bytes = [0]
    stderr_path = out / "stderr" / f"{case_id}.log"
    began = time.monotonic()
    proc = spawn(argv, env)
    launched = time.monotonic()
    readers: list[threading.Thread] = []
    watch: MemoryWatch | None = None
    try:
        if memory is not None:
            watch = MemoryWatch(memory(proc.pid), launched).start()
        with open(out / "traces" / f"{case_id}.jsonl", "wb") as trace, open(stderr_path, "wb") as err_log:
            items: queue.Queue = queue.Queue(maxsize=QUEUE_LINES)
            readers = [
                threading.Thread(target=pump_stdout, args=(proc.stdout, items, limit), daemon=True),
                threading.Thread(target=pump_stderr, args=(proc.stderr, err_log, stderr_bytes), daemon=True),
            ]
            for reader in readers:
                reader.start()
            deadline = began + timeout
            eof = False
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    if timed_out:
                        break  # un descendant hors d'atteinte garde stdout ouvert
                    timed_out = True
                    if watch is not None:
                        watch.stop()  # avant kill_tree, qui peut récolter le processus et libérer son PID
                    kill_tree(proc)
                    deadline = time.monotonic() + KILL_GRACE_S
                    continue
                try:
                    kind, payload = items.get(timeout=remaining)
                except queue.Empty:
                    continue
                if kind == "eof":
                    eof = True
                    break
                line_no += 1
                if status is not None:
                    continue  # première anomalie retenue ; le flux est seulement vidé
                if kind == "line":
                    try:
                        checker.check(payload)
                    except TraceError as exc:
                        status, problem = "invalid", {"line": line_no, "reason": str(exc)}
                        continue
                    trace.write(payload + b"\n")
                elif kind == "oversized":
                    status, problem = "oversized", {"line": line_no, "reason": f"ligne de plus de {limit} octets"}
                else:
                    status, problem = "truncated", {"line": line_no, "reason": "dernière ligne sans fin de ligne"}
            if watch is not None:
                watch.stop()  # fin du flux : la série s'arrête avant que le processus soit attendu
            if eof and not timed_out:
                try:
                    proc.wait(timeout=max(deadline - time.monotonic(), 0))
                except subprocess.TimeoutExpired:
                    timed_out = True  # stdout fermé, mais le programme ne se termine pas
                    kill_tree(proc)
            for reader in readers:
                reader.join(timeout=READER_JOIN_S)
            pipes_held = any(reader.is_alive() for reader in readers)
    finally:
        if watch is not None:
            watch.stop()
        # Jamais d'orphelin, même sur exception : l'arbre restant est tué puis attendu.
        if POSIX or proc.poll() is None:
            kill_tree(proc)
        returncode = proc.wait()
        if not any(reader.is_alive() for reader in readers):
            for stream in (proc.stdout, proc.stderr):
                if stream is not None:
                    stream.close()
    if secrets or stderr_bytes[0]:
        redact_file(stderr_path, secrets)
    signal_no = -returncode if POSIX and returncode < 0 else None
    cut = None
    if status == "truncated" and (timed_out or signal_no is not None):
        cut, status = problem["line"], None  # la ligne coupée est la conséquence, pas la cause
    if status is None:
        details = []
        if pipes_held:
            details.append("un descendant garde la sortie ouverte")
        if cut is not None:
            details.append(f"ligne {cut} coupée")
        suffix = "".join(f" ; {detail}" for detail in details)
        if timed_out:
            status, problem = "timeout", {"line": cut, "reason": f"délai de {timeout:g} s dépassé : "
                                                                  f"processus tué{suffix}"}
        elif signal_no is not None:
            status, problem = "killed", {"line": cut, "reason": f"processus tué par le signal {signal_no}{suffix}"}
        elif returncode != 0:
            status, problem = "failed", {"line": None, "reason": f"code de sortie {returncode}"}
        elif not checker.ended:
            status, problem = "partial", {"line": None, "reason": "fin du flux sans lifecycle end"}
        else:
            status = "complete"
    return {
        "trace": status,
        "events": checker.count,
        "exit_code": returncode if signal_no is None else None,
        "signal": signal_no,
        "timed_out": timed_out,
        "duration_ms": int((time.monotonic() - began) * 1000),
        "stderr_bytes": stderr_bytes[0],
        "problem": problem,
        **({"memory": watch.report(proc.pid)} if watch is not None else {}),
    }


def select_cases(fixtures: pathlib.Path, layer: str,
                 engine: str) -> list[tuple[str, pathlib.Path, str, dict]]:
    selected = []
    for path in (fixtures / layer).glob("*.json"):
        rel = path.relative_to(fixtures).as_posix()
        try:
            case = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, ValueError) as exc:
            raise FixtureError(f"cas illisible : {rel} ({exc})") from None
        case_id = case.get("id") if isinstance(case, dict) else None
        engines = case.get("engines") if isinstance(case, dict) else None
        if not isinstance(case_id, str) or not CASE_ID.match(case_id) or not isinstance(engines, list):
            raise FixtureError(f"cas sans id valide ni liste engines : {rel}")
        prefix, _, rest = case_id.partition(".")
        if prefix != layer or rel != f"{prefix}/{rest}.json":
            # Même règle que tools/fixtures/validate.py : un id, un chemin, donc pas de doublon.
            raise FixtureError(f"chemin attendu {prefix}/{rest}.json pour l'id {case_id}, trouvé {rel}")
        operations = case.get("operations")
        if not isinstance(operations, list) or not all(isinstance(op, dict) for op in operations):
            raise FixtureError(f"cas sans liste operations d'objets : {rel}")
        for index, op in enumerate(operations):
            problem = expect_problem(op["expect"]) if "expect" in op else None
            if problem:
                raise FixtureError(f"attente hors forme dans {rel}, {pointer('operations', index, 'expect')} : "
                                   f"{problem} (tools/fixtures/validate.sh)")
        requires = case.get("requires", [])
        if not isinstance(requires, list) or not all(isinstance(item, str) for item in requires):
            raise FixtureError(f"requires n'est pas une liste de capacités : {rel}")
        if engine in engines:
            selected.append((case_id, path, rel, case))
    return sorted(selected, key=lambda entry: entry[0])


def fail(message: str, code: int) -> int:
    print(f"run.py: {message}", file=sys.stderr)
    return code


def passed(result: dict) -> bool:
    return result["trace"] == "complete" and result["comparison"]["verdict"] == "conforming"


def case_status(result: dict) -> str:
    """Statut d'un cas lancé : conforme, divergent (trace complète) ou anormal (trace incomplète)."""
    if passed(result):
        return "conforming"
    return "divergent" if result["trace"] == "complete" else "abnormal"


def ignored_reason(case: dict, engine: str) -> tuple[list[str], str] | None:
    """Capacités requises que le moteur n'offre pas, et la raison qui fait ignorer le cas."""
    gaps = [capability for capability in case.get("requires", []) if capability in UNSUPPORTED.get(engine, {})]
    if not gaps:
        return None
    return gaps, " ; ".join(UNSUPPORTED[engine][capability] for capability in gaps)


def load_known_gaps(path: pathlib.Path, engine: str, layer: str,
                    cases: list[tuple[str, pathlib.Path, str, dict]]) -> dict[str, dict]:
    """Écarts connus du moteur et de la couche lancés, par ID de cas.

    Tout le fichier est validé ; seules les entrées du moteur et de la couche lancés sont
    confrontées au corpus du moteur (cases) : le cas doit y figurer sans y être ignoré.
    """
    try:
        document = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=reject_duplicates,
                              parse_constant=reject_constant)
    except RecursionError:
        raise KnownGapsError("illisible (imbrication trop profonde)") from None
    except (OSError, UnicodeDecodeError, ValueError, TraceError) as exc:
        raise KnownGapsError(f"illisible ({exc})") from None
    if not isinstance(document, dict) or set(document) != {"schema_version", "gaps"}:
        raise KnownGapsError("objet attendu, avec exactement schema_version et gaps")
    if not is_int(document["schema_version"]) or document["schema_version"] != KNOWN_GAPS_VERSION:
        raise KnownGapsError(f"schema_version {KNOWN_GAPS_VERSION} attendu")
    if not isinstance(document["gaps"], list):
        raise KnownGapsError("gaps n'est pas une liste")
    corpus = {case_id: case for case_id, _, _, case in cases}
    declared: dict[str, dict] = {}
    seen: set[tuple[str, str, str]] = set()
    for index, entry in enumerate(document["gaps"]):
        where = f"gaps[{index}]"
        if not isinstance(entry, dict) or set(entry) != set(KNOWN_GAP_KEYS):
            raise KnownGapsError(f"{where} : objet attendu, avec exactement {', '.join(KNOWN_GAP_KEYS)}")
        if entry["engine"] not in ENGINES or entry["layer"] not in LAYERS:
            raise KnownGapsError(f"{where} : moteur ({'|'.join(ENGINES)}) ou couche ({'|'.join(LAYERS)}) inconnus")
        if not isinstance(entry["case"], str) or not CASE_ID.fullmatch(entry["case"]):
            raise KnownGapsError(f"{where} : case n'est pas un ID de cas")
        if not isinstance(entry["path"], str) or not entry["path"].startswith("/operations/"):
            raise KnownGapsError(f"{where} : path doit désigner une attente sous /operations/")
        if entry["status"] not in DIVERGING:
            raise KnownGapsError(f"{where} : status attendu parmi {', '.join(DIVERGING)}")
        if entry["observed"] is not None and not isinstance(entry["observed"], str):
            raise KnownGapsError(f"{where} : observed est l'extrait observé du premier écart (texte), ou null")
        if not isinstance(entry["reason"], str) or not entry["reason"].strip():
            raise KnownGapsError(f"{where} : reason vide")
        ticket = entry["ticket"]
        if ticket is not None and (not isinstance(ticket, str) or not TICKET.fullmatch(ticket)):
            raise KnownGapsError(f"{where} : ticket attendu sous la forme CLE-123, ou null")
        key = (entry["engine"], entry["layer"], entry["case"])
        if key in seen:
            raise KnownGapsError(f"{where} : {entry['case']} déclaré deux fois pour {entry['engine']}")
        seen.add(key)
        if entry["engine"] != engine or entry["layer"] != layer:
            continue
        case = corpus.get(entry["case"])
        if case is None:
            raise KnownGapsError(f"{where} : {entry['case']} absent du corpus {layer} de {engine}")
        if ignored_reason(case, engine) is not None:
            raise KnownGapsError(f"{where} : {entry['case']} est ignoré sous {engine}, il ne peut pas diverger")
        if not pointer_resolves(case, entry["path"]):
            raise KnownGapsError(f"{where} : {entry['path']} ne désigne rien dans {entry['case']}")
        declared[entry["case"]] = {key: entry[key] for key in ("path", "status", "observed", "reason", "ticket")}
    return declared


def pointer_resolves(document: Any, path: str) -> bool:
    """Vrai si le JSON Pointer (RFC 6901, échappé comme pointer()) désigne une valeur du document."""
    node = document
    for raw in path.split("/")[1:]:
        part = raw.replace("~1", "/").replace("~0", "~")
        if isinstance(node, dict) and part in node:
            node = node[part]
        elif isinstance(node, list) and POINTER_INDEX.fullmatch(part) and int(part) < len(node):
            node = node[int(part)]
        else:
            return False
    return True


def known_gap_mismatch(result: dict, gap: dict) -> str | None:
    """None si le cas montre exactement l'écart déclaré : divergent, un seul écart, de même chemin,
    même statut et même extrait observé."""
    if result["status"] == "conforming":
        return "cas conforme : écart résolu, à retirer de la liste"
    if result["status"] != "divergent":
        return f"trace anormale ({result['trace']}) : un écart connu ne couvre qu'une trace complète"
    comparison = result["comparison"]
    first = comparison["first_diff"] or {}
    seen = (first.get("path"), first.get("status"), first.get("observed"))
    declared = (gap["path"], gap["status"], gap["observed"])
    diverging = comparison["diverging"]
    if diverging == 1 and seen == declared:
        return None
    plural = "s" if diverging > 1 else ""
    return (f"écart différent : {diverging} écart{plural}, premier écart {seen[0]} ({seen[1]}, observé {seen[2]}) ; "
            f"déclaré {declared[0]} ({declared[1]}, observé {declared[2]})")


def file_sha256(path: str) -> str | None:
    digest = hashlib.sha256()
    try:
        with open(path, "rb") as handle:
            for chunk in iter(lambda: handle.read(1 << 20), b""):
                digest.update(chunk)
    except OSError:
        return None
    return digest.hexdigest()


def describe_environment(program: str) -> dict:
    """Ce qui situe le run. Aucune valeur d'environnement : l'URL PostgreSQL n'est que signalée."""
    return {
        "os": platform.system(),
        "os_release": platform.release(),
        "machine": platform.machine(),
        "python": platform.python_version(),
        "program_sha256": file_sha256(program),
        "postgres_url": "fournie" if os.environ.get(DSN_ENV[0], "").strip() else None,
    }


def report_problem(report: Any, selected: list[str]) -> str | None:
    """Premier défaut qui rend le rapport incomplet ; None s'il couvre chaque cas sélectionné."""
    cases = report.get("cases") if isinstance(report, dict) else None
    if not isinstance(cases, list) or not all(isinstance(case, dict) for case in cases):
        return "liste des cas absente ou mal formée"
    seen = collections.Counter(case.get("id") for case in cases)
    for case_id in selected:
        if seen[case_id] == 0:
            return f"cas sélectionné absent : {case_id}"
        if seen[case_id] > 1:
            return f"cas présent plusieurs fois : {case_id}"
    foreign = sorted(str(case_id) for case_id in seen if case_id not in set(selected))
    if foreign:
        return f"cas hors sélection : {', '.join(foreign)}"
    for case in cases:
        if case.get("status") not in STATUSES:
            return f"statut absent ou inconnu : {case['id']}"
        if case.get("status") == "ignored":
            if not case.get("reason"):
                return f"cas ignoré sans raison : {case['id']}"
            continue
        comparison = case.get("comparison")
        if not isinstance(comparison, dict) or not is_int(comparison.get("checked")) or comparison["checked"] < 1:
            return f"aucune attente contrôlée : {case['id']}"
    if cases and all(case.get("status") == "ignored" for case in cases):
        return "aucun cas contrôlé : tous les cas sélectionnés sont ignorés"
    return None


def write_report(out: pathlib.Path, args: argparse.Namespace, results: list[dict], aborted: str | None,
                 selection: dict, environment: dict, known_gaps: dict | None) -> None:
    # Les compteurs suivent le statut de chaque cas : un cas anormal dont les attentes concordent n'est pas conforme.
    counts = collections.Counter(result["status"] for result in results)
    complete = sum(1 for result in results if result["status"] != "ignored" and result["trace"] == "complete")
    report = {
        "schema_version": REPORT_VERSION,
        "command": "contract",
        "event_format": FORMAT_VERSION,
        "engine": args.engine,
        "layer": args.layer,
        "fixtures": str(args.fixtures),
        "program": [args.program, *args.program_arg],
        "timeout_s": args.timeout,
        "max_line_bytes": args.max_line_bytes,
        "environment": environment,
        "selection": selection,
        "known_gaps": known_gaps,
        "aborted": aborted,
        "cases": results,
        "summary": {"cases": len(results), "complete": complete, "abnormal": counts["abnormal"],
                    "compared": True, "conforming": counts["conforming"], "divergent": counts["divergent"],
                    "ignored": counts["ignored"], "known": sum(1 for result in results if "known_gap" in result)},
    }
    (out / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n",
                                     encoding="utf-8")


def contract(args: argparse.Namespace) -> int:
    if args.layer == "orm":
        return fail(ORM_UNAVAILABLE, EXIT_UNAVAILABLE)
    secrets = environment_secrets(os.environ)
    if any(contains_secret(arg, secrets) for arg in [args.program, *args.program_arg]):
        return fail("un DSN, mot de passe ou jeton ne passe jamais par l'argv : le fournir par "
                    "l'environnement (ORM_TEST_POSTGRES_URL)", EXIT_USAGE)
    if not math.isfinite(args.timeout) or args.timeout <= 0 or args.max_line_bytes <= 0:
        return fail("--timeout (fini) et --max-line-bytes sont strictement positifs", EXIT_USAGE)
    out = pathlib.Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        return fail(f"--out doit être absent ou vide : {out}", EXIT_USAGE)
    fixtures = pathlib.Path(args.fixtures)
    if not (fixtures / args.layer).is_dir():
        return fail(f"dossier de fixtures introuvable : {fixtures / args.layer}", EXIT_ENVIRONMENT)
    if args.engine == "postgres" and not os.environ.get(DSN_ENV[0], "").strip():
        return fail(f"--engine postgres exige {DSN_ENV[0]} dans l'environnement "
                    "(sh tools/db/postgres-test.sh env, passé par --env-file)", EXIT_ENVIRONMENT)
    program = shutil.which(args.program)
    if program is None:
        return fail(f"programme sous test introuvable ou non exécutable : {args.program}", EXIT_ENVIRONMENT)
    if not POSIX and pathlib.Path(program).suffix.lower() in (".bat", ".cmd"):
        return fail("un script .bat ou .cmd passe par cmd.exe, qui réinterprète les arguments : "
                    "lancer l'exécutable directement", EXIT_USAGE)
    try:
        cases = select_cases(fixtures, args.layer, args.engine)
    except FixtureError as exc:
        return fail(str(exc), EXIT_ENVIRONMENT)
    corpus = [entry[0] for entry in cases]
    known: dict[str, dict] = {}
    gap_report: dict | None = None
    if args.known_gaps is not None:
        try:
            known = load_known_gaps(args.known_gaps, args.engine, args.layer, cases)
        except KnownGapsError as exc:
            return fail(f"--known-gaps {args.known_gaps} : {exc}", EXIT_ENVIRONMENT)
        gap_report = {"file": str(args.known_gaps), "sha256": file_sha256(str(args.known_gaps)),
                      "matched": [], "unmatched": []}
    if args.case:
        missing = sorted(set(args.case) - set(corpus))
        if missing:
            return fail(f"cas absent de {args.layer}/ ou non prévu pour {args.engine} : {', '.join(missing)}",
                        EXIT_USAGE)
        cases = [entry for entry in cases if entry[0] in set(args.case)]
    if not cases:
        return fail(f"aucun cas {args.layer} prévu pour {args.engine}", EXIT_USAGE)
    selected = [entry[0] for entry in cases]
    # La sélection est jugée sur son contenu : un --case qui nomme tout le corpus du moteur reste complet.
    selection = {"mode": "full" if selected == corpus else "partial", "cases": selected}
    environment = describe_environment(program)

    (out / "traces").mkdir(parents=True, exist_ok=True)
    (out / "stderr").mkdir(exist_ok=True)
    results: list[dict] = []
    for case_id, path, rel, case in cases:
        skip = ignored_reason(case, args.engine)
        if skip is not None:
            gaps, reason = skip
            results.append({"id": case_id, "file": rel, "status": "ignored", "requires": gaps, "reason": reason})
            print(f"{'ignoré':<21} {case_id} ({reason})")
            continue
        try:
            result = run_case(case_id, path, rel, args, program, out, secrets)
        except LaunchError as exc:
            write_report(out, args, results, str(exc), selection, environment, gap_report)
            return fail(str(exc), EXIT_ENVIRONMENT)
        # Même anormale, la trace est comparée : ce qu'elle n'a pas atteint est un écart missing.
        comparison = compare_case(case, args.engine, read_trace(out / "traces" / f"{case_id}.jsonl"), secrets)
        result["comparison"] = comparison
        result["status"] = case_status(result)
        results.append(result)
        first = comparison["first_diff"]
        where = f" ; premier écart : {first['path']} ({first['status']})" if first else ""
        gap = known.get(case_id)
        if gap is not None and gap_report is not None:
            # Un écart connu reste divergent : il est seulement admis s'il est exactement celui déclaré.
            mismatch = known_gap_mismatch(result, gap)
            if mismatch is None:
                result["known_gap"] = dict(gap)
                gap_report["matched"].append(case_id)
                ticket = f" ({gap['ticket']})" if gap["ticket"] else ""
                where += f" ; écart connu{ticket}"
            else:
                gap_report["unmatched"].append({"id": case_id, "reason": mismatch})
        print(f"{result['trace']:<10} {comparison['verdict']:<10} {case_id} ({result['events']} événements){where}")
    write_report(out, args, results, None, selection, environment, gap_report)

    # Le rapport fait foi seulement s'il couvre chaque cas du corpus du moteur : il est relu tel qu'écrit.
    report_path = out / "report.json"
    try:
        problem = report_problem(json.loads(report_path.read_text(encoding="utf-8")), selected)
    except (OSError, ValueError) as exc:
        problem = f"report.json illisible ({exc})"
    if problem is None and selection["mode"] == "partial":
        problem = f"sélection partielle par --case ({len(selected)} cas sur {len(corpus)}) : ce rapport ne fait pas foi"
    counts = collections.Counter(result["status"] for result in results)
    divergent = f"{counts['divergent']} divergents"
    if gap_report is not None:
        divergent += f" dont {len(gap_report['matched'])} connus"
    print(f"{counts['conforming']} conformes, {divergent}, {counts['abnormal']} anormaux, "
          f"{counts['ignored']} ignorés sur {len(results)} cas ; rapport : {report_path}")
    for entry in gap_report["unmatched"] if gap_report is not None else ():
        fail(f"écart connu non retrouvé : {entry['id']} ({entry['reason']}) ; mettre à jour {args.known_gaps}",
             EXIT_ABNORMAL)
    if problem is not None:
        return fail(f"rapport incomplet : {problem}", EXIT_ABNORMAL)
    if gap_report is not None and gap_report["unmatched"]:
        return EXIT_ABNORMAL
    accepted = all(result["status"] in ("conforming", "ignored") or "known_gap" in result for result in results)
    return EXIT_OK if accepted else EXIT_ABNORMAL


# --- charges (docs/reference-php-et-memoire.md § X1.3, crates/load/README.md) ---

LOAD_PROGRAM = "target/debug/doctrust-load"  # cargo build --locked -p doctrust-load
LOAD_RELEASE_PROGRAM = "target/release/doctrust-load"  # cargo build --release --locked -p doctrust-load
LOAD_TIMEOUT_S = 600.0
LOAD_REPORT_VERSION = 1
LOAD_DRIVERS = ("doctrust", "sqlx")  # sqlx : témoin pilote direct, référence de coût (crates/load/README.md)
WITNESS_REPORT_VERSION = 1
# Sous --observe (X1.4.b) : l'événement qui désigne le processus mesuré et les échantillons de fin d'unité.
OBSERVED_EVENTS = frozenset({"engine", "sample"})
# Propre à chaque pilote : le pool, jugé par chaque run (pool_rule), et l'observation, jugée par chaque run
# (check_observation) : PID et mémoire diffèrent toujours. Les mesures, elles, n'entrent dans l'identité que par
# leur portée (witness_identity) : leurs durées sont le coût comparé.
WITNESS_IGNORED = frozenset({"pool", *OBSERVED_EVENTS})
LOAD_CASES = {"growth": "load.growth", "reads": "load.reads", "slow-consumer": "load.slow-consumer",
              "worker": "load.worker", "writes": "load.writes"}
WORKER_OPTIONS = ("requests", "concurrency", "rate", "keys", "corpus")
WORKER_SCENARIOS = ("worker", "slow-consumer")
# Options propres à chaque scénario ; celles des autres sont refusées.
LOAD_OPTIONS = {"writes": ("rows", "batch_size", "incomplete_batch"), "reads": ("roots", "fanout", "chunk", "mode"),
                "worker": WORKER_OPTIONS, "slow-consumer": (*WORKER_OPTIONS, "consumer_delay_us"),
                "growth": ("rows", "batch_size", "payload")}
ALL_LOAD_OPTIONS = tuple(dict.fromkeys(name for names in LOAD_OPTIONS.values() for name in names))
MEASURE_SCOPES = ("batch", "query", "first_row", "lot", "lag", "run")
# Endurance (docs/reference-php-et-memoire.md § X1.4, points 1 et 4) : profils versionnés, répétitions appariées.
PROFILES_PATH = pathlib.Path(__file__).resolve().parent / "profiles.json"
ENDURANCE_REPORT_VERSION = 1
ENDURANCE_RUNS = (2, 100)  # répétitions appariées admises ; 10 par défaut
ENDURANCE_DEFAULT_RUNS = 10
VERSION_TIMEOUT_S = 10.0
VERSION_LINE = re.compile(r"(doctrust-load \S+) \((release|debug)\)")  # crates/load/src/main.rs, version()
WARMUP_MAX = 100  # lots de préchauffage d'un worker, ou 10 % de ses demandes s'il en compte moins de 1 000
ENDURANCE_WINDOWS = 10  # § X1.4 point 3 : l'évolution sur au moins dix fenêtres régulières
WARMUP_WINDOW = "préchauffage"  # fenêtre exclue de la dérive, nommée dans le manifeste
COMPARE_REPORT_VERSION = 1
RATIO_LABELS = {"peak_rss": "pic RSS", "p95": "p95"}  # § X1.4 point 4 : ratios appariés, et leur nom dans le bilan
BOOTSTRAP_CONFIDENCE = 95
BOOTSTRAP_RESAMPLES = 9_999  # bornes à 95 % : la 250e plus petite médiane et la 250e plus grande
DECISION_PAIRS = 10  # § X1.4 point 1 : dix répétitions appariées pour une comparaison de décision
SHA256 = re.compile(r"[0-9a-f]{64}")  # toujours avec fullmatch
# Champs du manifeste qui doivent coïncider entre deux séries comparées : la charge mesurée, et ce qui apparie leurs
# répétitions (même graine, même nombre, même ordre des pilotes). Les autres peuvent différer, et sont listés.
SERIES_FIELDS = {"profile.name": "profil", "profile.scenario": "scénario", "profile.parameters": "paramètres",
                 "engine": "moteur", "seed": "graine", "runs": "répétitions", "order": "ordre des pilotes",
                 "warmup": "préchauffage", "schema": "schéma SQL"}
# Unité d'une charge : celle dont le programme mesure chaque exemplaire (measure, portée).
UNIT_SCOPES = {"writes": "batch", "growth": "batch", "reads": "query", "worker": "lot", "slow-consumer": "lot"}
# Portées relevées par unité (crates/load/README.md) : celle de l'unité, le temps jusqu'à la première ligne d'une
# lecture ou d'un lot, le retard d'un lot ; toute autre est étrangère au scénario.
UNIT_MEASURES = {"writes": ("batch",), "growth": ("batch",), "reads": ("query", "first_row"),
                 "worker": ("lot", "first_row", "lag"), "slow-consumer": ("lot", "first_row", "lag")}
# Mesure qu'un sample suit immédiatement, à l'étape de son unité : la durée d'un paquet ou d'une lecture, le retard
# qui clôt un lot (crates/load/src/worker.rs).
OBSERVED_AFTER = {"writes": "batch", "growth": "batch", "reads": "query", "worker": "lag", "slow-consumer": "lag"}
SAMPLE_KEYS = {"at_us", "rss_bytes", "peak_bytes", "in_flight", "leased"}
ENGINE_KEYS = {"pid", "engine", "embedded", "source"}
ACQUIRE_TIMEOUT_S = 5  # crates/load/src/harness.rs, ACQUIRE_TIMEOUT
# Schéma et index que crates/load crée pour chaque scénario (writes.rs, reads.rs, worker.rs).
WORKER_SCHEMA = ["CREATE TABLE slot (id BIGINT PRIMARY KEY, hits BIGINT NOT NULL)",
                 "CREATE TABLE corpus (id BIGINT PRIMARY KEY, label TEXT NOT NULL)"]
LOAD_SCHEMAS = {
    "writes": ["CREATE TABLE record (id BIGINT PRIMARY KEY, label TEXT NOT NULL)"],
    "growth": ["CREATE TABLE growth (id BIGINT PRIMARY KEY, label TEXT NOT NULL)"],
    "reads": ["CREATE TABLE root (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
              "CREATE TABLE child (id BIGINT PRIMARY KEY, root_id BIGINT NOT NULL REFERENCES root (id), "
              "label TEXT NOT NULL)",
              "CREATE INDEX child_root ON child (root_id)"],
    "worker": WORKER_SCHEMA,
    "slow-consumer": WORKER_SCHEMA,
}
# Réglages des pilotes de doctrust, repris par le témoin (crates/driver-sqlite/src/Driver/SQLite3/Driver.rs,
# crates/driver-postgres/src/Driver/PgSQL/Driver.rs, crates/load/src/direct.rs) ; test_endurance les y retrouve.
# busy_timeout_s est l'attente que la charge fixe pour ses deux pilotes (crates/load/src/harness.rs, BUSY_TIMEOUT),
# plus longue que le défaut du pilote (5 s) : un fsync bloqué pendant un COMMIT n'arrête pas la charge.
ENGINE_SETTINGS = {
    "sqlite": {"journal_mode": "WAL", "foreign_keys": True, "busy_timeout_s": 60, "row_buffer": 32},
    "postgres": {"application_name": "doctrust", "search_path": "schéma frais propre à chaque run"},
}
POOL_DOCTRUST = ("Pool de doctrust-dbal : sessions ouvertes à la demande, aucune à l'avance ; une session dont une "
                 "opération a été abandonnée est remise en état avant le prochain emprunt, ou écartée")
POOL_WITNESS = ("Pool de SQLx de même taille et même délai d'emprunt : connexions ouvertes à la demande "
                "(connect_lazy_with, min_connections 0), sans test avant emprunt, ping au retour")
# Worker durable (crates/load/src/worker.rs) : rythme des fautes, tranche lue, bornes.
WORKER_VIOLATION_EVERY = 20
WORKER_ABANDON_EVERY = 25
WORKER_SLICE = 64  # plus que la file de 32 lignes du pilote SQLite
WORKER_ABANDON_AFTER = 5
WORKER_STRIDE = 37
WORKER_CONCURRENCY_MAX = 4
WORKER_COUNT_MAX = 1_000_000
WORKER_DELAY_MAX_US = 1_000_000
PAYLOAD_MAX = 1 << 20  # growth : charge utile par entrée, en octets
LOT_KEYS = {"write", "read", "rows", "digest", "recovered"}
LOT_WRITES = ("committed", "rolled_back", "unknown")
LOT_READS = ("complete", "abandoned", "failed")
POOL_KEYS = {"size", "open", "idle", "peak", "opened"}
READ_QUERIES = ("page", "export", "join")  # dans l'ordre des étapes
READ_MODES = ("stream", "buffered")  # buffered : témoin diagnostique, résultat complet en mémoire
READ_PAGE = 100  # racines par page
READ_KEYS = {"query", "mode", "sql", "round_trips", "rows", "bytes", "digest"}
DIGEST = re.compile(r"^fnv1a64:[0-9a-f]{16}$")
MARKER = re.compile(r"\$[0-9]+")
# Faute injectée dans le paquet incomplet : la première entrée réinsérée viole la clé primaire.
DUPLICATE_ERROR = {"category": "constraint_violation", "phase": "execute", "constraint": "unique", "transient": False}
DUPLICATE_CODE = {"postgres": ("sql_state", "23505"), "sqlite": ("engine_code", "1555")}
FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x100000001B3
LOAD_DIFFERENCES = 20  # écarts gardés dans le rapport, le premier compris
# Événements admis par étape de charge ; tout autre est un écart (crates/load/README.md § Événements).
LOAD_BATCH_EVENTS = frozenset({"error", "result", "measure"})
LOAD_FINAL_EVENTS = frozenset({"measure", "db_state"})
LOAD_QUERY_EVENTS = frozenset({"error", "read", "measure"})
LOAD_RUN_EVENTS = frozenset({"measure"})
LOAD_LOT_EVENTS = frozenset({"error", "lot", "measure"})
LOAD_WORKER_FINAL_EVENTS = frozenset({"measure", "pool", "db_state"})
LOAD_FRAME_EVENTS = frozenset({"lifecycle"})
ROWS_MAX = 2**63 - 1  # identifiants BIGINT
BATCH_SIZE_MAX = 2**64 - 1  # u64 du programme
# Base annoncée sur stderr par doctrust-load (crates/load/src/fresh.rs).
SCHEMA_ANNOUNCE = re.compile(r"^doctrust-load: schéma PostgreSQL (x13_[0-9]+_[0-9]+)\r?$", re.MULTILINE)


def check_measure(kind: str, data: dict) -> None:
    exact_keys(kind, data, {"scope", "elapsed_us"})
    if data["scope"] not in MEASURE_SCOPES:
        raise TraceError(f"measure : scope inconnu {data['scope']!r}")
    if not is_int(data["elapsed_us"]) or data["elapsed_us"] < 0:
        raise TraceError("measure : elapsed_us est un entier positif ou nul")


def check_read(kind: str, data: dict) -> None:
    """Lecture d'une charge reads. Le SQL relevé ne porte aucune valeur : ni apostrophe ni chiffre hors des
    marqueurs $n. Les messages ne recopient jamais le SQL."""
    exact_keys(kind, data, READ_KEYS)
    if data["query"] not in READ_QUERIES:
        raise TraceError(f"read : query parmi {', '.join(READ_QUERIES)}")
    if data["mode"] not in READ_MODES:
        raise TraceError(f"read : mode parmi {', '.join(READ_MODES)}")
    sql = data["sql"]
    if not isinstance(sql, list) or not sql or not all(isinstance(text, str) and text.strip() for text in sql):
        raise TraceError("read : sql est une liste non vide de textes")
    for text in sql:
        bare = MARKER.sub("", text)
        if "'" in bare or any(char.isdigit() for char in bare):
            raise TraceError("read : le SQL relevé porte une valeur ; seuls des marqueurs sont admis")
    for key in ("round_trips", "rows", "bytes"):
        if not is_int(data[key]) or data[key] < 0:
            raise TraceError(f"read : {key} est un entier positif ou nul")
    if not isinstance(data["digest"], str) or not DIGEST.match(data["digest"]):
        raise TraceError("read : digest est fnv1a64: suivi de 16 chiffres hexadécimaux")


def check_lot(kind: str, data: dict) -> None:
    """Lot d'un worker : issue de l'écriture et de la lecture, lignes lues, empreinte, nouveaux emprunts."""
    exact_keys(kind, data, LOT_KEYS)
    if data["write"] not in LOT_WRITES:
        raise TraceError(f"lot : write parmi {', '.join(LOT_WRITES)}")
    if data["read"] not in LOT_READS:
        raise TraceError(f"lot : read parmi {', '.join(LOT_READS)}")
    for key in ("rows", "recovered"):
        if not is_int(data[key]) or data[key] < 0:
            raise TraceError(f"lot : {key} est un entier positif ou nul")
    if not isinstance(data["digest"], str) or not DIGEST.match(data["digest"]):
        raise TraceError("lot : digest est fnv1a64: suivi de 16 chiffres hexadécimaux")


def check_pool(kind: str, data: dict) -> None:
    """État du pool d'un worker après la charge : taille, sessions ouvertes et inactives, lots simultanés,
    sessions ouvertes par le pilote."""
    exact_keys(kind, data, POOL_KEYS)
    for key in sorted(POOL_KEYS):
        if not is_int(data[key]) or data[key] < 0:
            raise TraceError(f"pool : {key} est un entier positif ou nul")


def check_sample(kind: str, data: dict) -> None:
    """Échantillon de fin d'unité (--observe) : instant depuis le début de la charge, RSS et pic du processus en
    octets, lots en vol et connexions prêtées ; des entiers seuls, jamais de valeur liée ni de message."""
    exact_keys(kind, data, SAMPLE_KEYS)
    for key in sorted(SAMPLE_KEYS):
        if not is_int(data[key]) or data[key] < 0:
            raise TraceError(f"sample : {key} est un entier positif ou nul")
    if data["peak_bytes"] < data["rss_bytes"]:
        raise TraceError("sample : peak_bytes est au moins rss_bytes")


def check_engine(kind: str, data: dict) -> None:
    """Processus mesuré (--observe) : son PID, le moteur, s'il l'embarque, et ce qu'il lit pour se relever."""
    exact_keys(kind, data, ENGINE_KEYS)
    if not is_int(data["pid"]) or data["pid"] <= 0:
        raise TraceError("engine : pid est un entier strictement positif")
    if data["engine"] not in ENGINES:
        raise TraceError(f"engine : engine parmi {', '.join(ENGINES)}")
    if not isinstance(data["embedded"], bool):
        raise TraceError("engine : embedded est un booléen")
    if data["source"] not in PROGRAM_SOURCES.values():
        raise TraceError(f"engine : source parmi {', '.join(sorted(set(PROGRAM_SOURCES.values())))}")


# Une charge émet aussi ses durées, ses lectures, ses lots et son pool ; une trace de cas les refuse toujours.
LOAD_CHECKS = {**DATA_CHECKS, "measure": check_measure, "read": check_read, "lot": check_lot, "pool": check_pool}
# Sous --observe seulement, le processus mesuré et ses échantillons ; sans, ce sont des événements inconnus.
LOAD_OBSERVED_CHECKS = {**LOAD_CHECKS, "sample": check_sample, "engine": check_engine}


def fnv1a(value: int, data: bytes) -> int:
    """Empreinte FNV-1a 64 bits de data, à partir de value."""
    for byte in data:
        value = ((value ^ byte) * FNV_PRIME) & 0xFFFFFFFFFFFFFFFF
    return value


def growth_label(key: int, payload: int) -> str:
    """Libellé d'une entrée de growth : record-<id>; répété puis tronqué à payload octets (ASCII)."""
    unit = f"record-{key};"
    return (unit * (payload // len(unit) + 1))[:payload]


def writes_expectation(rows: int, batch_size: int, incomplete: int | None, engine: str,
                       payload: int | None = None) -> tuple[list[dict], dict]:
    """Attente du scénario writes, calculée sans le programme : résultat et erreur de chaque paquet, état final.
    Avec payload (growth), chaque entrée porte growth_label sur la table growth, sans paquet incomplet.

    Contrat de commit : une transaction par paquet ; le paquet incomplet est annulé en entier.
    """
    steps = []
    for index in range(-(-rows // batch_size)):
        size = min((index + 1) * batch_size, rows) - index * batch_size
        if index == incomplete:
            field, code = DUPLICATE_CODE[engine]
            steps.append({"result": {"commit_outcome": "rolled_back"}, "error": {**DUPLICATE_ERROR, field: code}})
        else:
            steps.append({"result": {"affected": size, "commit_outcome": "committed"}, "error": None})
    skipped = (range(incomplete * batch_size + 1, min((incomplete + 1) * batch_size, rows) + 1)
               if incomplete is not None else range(0))
    digest, count, first, last = FNV_OFFSET, 0, None, None
    for key in range(1, rows + 1):
        if key in skipped:
            continue
        label = f"record-{key}" if payload is None else growth_label(key, payload)
        digest = fnv1a(digest, f"{key}\t{label}\n".encode("utf-8"))
        count, first, last = count + 1, first or key, key
    table = "record" if payload is None else "growth"
    state = {table: {"rows": count, "min_id": first, "max_id": last, "digest": f"fnv1a64:{digest:016x}"}}
    return steps, state


def worker_lot(n: int, keys: int, corpus: int, faults: bool) -> tuple[tuple[int, int], bool, int, bool]:
    """Plan du lot n (dès 1), comme Worker::lot : clés écrites (triées), violation, début de tranche, abandon."""
    first = (n - 1) % keys + 1
    second = ((n - 1) * 7 + 3) % keys + 1
    if second == first:
        second = first % keys + 1
    violation = faults and n % WORKER_VIOLATION_EVERY == 0
    after = ((n - 1) * WORKER_STRIDE) % (corpus - WORKER_SLICE + 1)
    abandon = faults and n % WORKER_ABANDON_EVERY == 0
    return (min(first, second), max(first, second)), violation, after, abandon


def worker_expectation(requests: int, keys: int, corpus: int, faults: bool,
                       engine: str) -> tuple[list[dict], dict]:
    """Attente des scénarios worker (faults) et slow-consumer, calculée sans le programme (crates/load/README.md).

    Lot n : écriture validée, ou annulée avec l'erreur de clé primaire tous les 20 lots ; lecture de 20 lignes
    item-<id> du corpus après ((n-1)×37) mod (corpus-19), arrêtée après 5 tous les 25 lots ; un nouvel emprunt par
    échec. État final : chaque clé de slot compte les lots validés qui l'ont écrite.
    """
    field, code = DUPLICATE_CODE[engine]
    hits = [0] * keys
    steps = []
    for n in range(1, requests + 1):
        pair, violation, after, abandon = worker_lot(n, keys, corpus, faults)
        if not violation:
            for key in pair:
                hits[key - 1] += 1
        digest, rows = FNV_OFFSET, WORKER_ABANDON_AFTER if abandon else WORKER_SLICE
        for key in range(after + 1, after + rows + 1):
            digest = fnv1a(digest, f"{key}\titem-{key}\n".encode("utf-8"))
        lot = {"write": "rolled_back" if violation else "committed", "read": "abandoned" if abandon else "complete",
               "rows": rows, "digest": f"fnv1a64:{digest:016x}", "recovered": int(violation) + int(abandon)}
        steps.append({"error": {**DUPLICATE_ERROR, field: code} if violation else None, "lot": lot})
    digest = FNV_OFFSET
    for key, count in enumerate(hits, start=1):
        digest = fnv1a(digest, f"{key}\t{count}\n".encode("utf-8"))
    state = {"slot": {"rows": keys, "hits": sum(hits), "digest": f"fnv1a64:{digest:016x}"}}
    return steps, state


def reads_expectation(roots: int, fanout: int, chunk: int, mode: str, engine: str) -> list[dict]:
    """Attente du scénario reads, calculée sans le programme : la lecture de chaque étape (crates/load/README.md).

    Racine r de 1 à roots, libellé root-<r> ; ses enfants (r-1)×fanout+1 à r×fanout, libellé child-<id>. La page
    prend 100 racines après (roots-100)/2 ; l'export lit toutes les racines par paquets de chunk jusqu'au premier
    incomplet (roots // chunk + 1 instructions) ; la jointure lit les enfants de la page. Octets : 8 par entier,
    longueur UTF-8 d'un texte ; empreinte FNV-1a 64 bits des lignes "<v1>\\t<v2>…\\n".
    """
    first, second = ("$1", "$2") if engine == "postgres" else ("?", "?")
    keyset = f"SELECT id, label FROM root WHERE id > {first} ORDER BY id LIMIT {second}"
    join = ("SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id "
            f"WHERE r.id > {first} AND r.id <= {second} ORDER BY r.id, c.id")
    after = max(roots - READ_PAGE, 0) // 2
    page = range(after + 1, min(after + READ_PAGE, roots) + 1)

    def root(key: int) -> tuple[int, str]:
        return key, f"root-{key}"

    def read(query: str, sql: str, round_trips: int, rows: Iterable[tuple]) -> dict:
        digest, count, size = FNV_OFFSET, 0, 0
        for values in rows:
            digest = fnv1a(digest, ("\t".join(str(value) for value in values) + "\n").encode("utf-8"))
            count += 1
            size += sum(8 if isinstance(value, int) else len(value.encode("utf-8")) for value in values)
        return {"query": query, "mode": mode, "sql": [sql], "round_trips": round_trips, "rows": count,
                "bytes": size, "digest": f"fnv1a64:{digest:016x}"}

    children = ((*root(key), child, f"child-{child}") for key in page
                for child in range((key - 1) * fanout + 1, key * fanout + 1))
    return [read("page", keyset, 1, (root(key) for key in page)),
            read("export", keyset, roots // chunk + 1, (root(key) for key in range(1, roots + 1))),
            read("join", join, 1, children)]


class Rule:
    """Attente jugée par un prédicat et non par égalité, pour une valeur qui varie d'un lancement à l'autre ;
    description tient lieu d'attendu dans les écarts."""

    def __init__(self, description: str, holds: Callable[[Any], bool]) -> None:
        self.description, self.holds = description, holds


def pool_rule(size: int) -> Rule:
    """Pool d'un worker après la charge : sa taille, toutes ses sessions rendues, ni sessions ni lots simultanés
    au-delà de sa taille, aucune session remplacée (le pilote n'en a pas ouvert plus que le pool n'en garde).
    open et peak varient d'un lancement à l'autre."""
    def holds(pool: Any) -> bool:
        return (isinstance(pool, dict) and all(is_int(pool.get(key)) for key in POOL_KEYS) and pool["size"] == size
                and pool["idle"] == pool["open"] == pool["opened"] and 1 <= pool["open"] <= size
                and 1 <= pool["peak"] <= size)
    return Rule(f"size {size}, idle = open = opened, open et peak de 1 à {size}", holds)


class LoadExpectation:
    """Attente d'une charge pour compare_load.

    steps : par étape, son libellé et ses contrôles (type, attendu, None pour « absent », ou Rule), sous
    <prefix>/<libellé>/<type> ; step_events : types admis à une étape. final_checks : contrôles (chemin, type,
    attendu) de l'étape qui suit la dernière ; final_events : types admis à cette étape, dont les inattendus
    sont relevés sous <final>/<type>.
    """

    def __init__(self, prefix: str, steps: list[tuple[str, list[tuple[str, Any]]]], step_events: frozenset[str],
                 final: str, final_checks: list[tuple[str, str, Any]], final_events: frozenset[str]) -> None:
        self.prefix, self.steps, self.step_events = prefix, steps, step_events
        self.final, self.final_checks, self.final_events = final, final_checks, final_events

    @classmethod
    def writes(cls, steps: list[dict], state: dict) -> LoadExpectation:
        """Paquets sous /batches/<i>, état final sous /state."""
        return cls("/batches", [(str(index), [("error", step["error"]), ("result", step["result"])])
                                for index, step in enumerate(steps)], LOAD_BATCH_EVENTS,
                   "/state", [("/state", "db_state", {"state": state})], LOAD_FINAL_EVENTS)

    @classmethod
    def reads(cls, reads: list[dict]) -> LoadExpectation:
        """Lectures sous /queries/<nom>, aucune erreur admise ; à l'étape finale, la seule durée de la charge."""
        return cls("/queries", [(read["query"], [("error", None), ("read", read)]) for read in reads],
                   LOAD_QUERY_EVENTS, "/run", [], LOAD_RUN_EVENTS)

    @classmethod
    def worker(cls, steps: list[dict], state: dict, size: int) -> LoadExpectation:
        """Lots sous /lots/<i> (lot i+1) ; à l'étape finale, l'état de slot sous /state et le pool sous /pool."""
        return cls("/lots", [(str(index), [("error", step["error"]), ("lot", step["lot"])])
                             for index, step in enumerate(steps)], LOAD_LOT_EVENTS,
                   "/run", [("/state", "db_state", {"state": state}), ("/pool", "pool", pool_rule(size))],
                   LOAD_WORKER_FINAL_EVENTS)


def compare_load(expectation: LoadExpectation, events: Iterable[dict], secrets: list[str]) -> dict:
    """Compare une trace de charge à son attente. Chaque contrôle porte un chemin : /batches/<i>/error,
    /batches/<i>/result, /state pour writes et growth ; /queries/<nom>/error, /queries/<nom>/read pour reads ;
    /lots/<i>/error, /lots/<i>/lot, /state, /pool pour worker et slow-consumer. Tout autre événement est
    inattendu : hors des types admis à son étape (LOAD_BATCH_EVENTS, LOAD_FINAL_EVENTS, LOAD_QUERY_EVENTS,
    LOAD_RUN_EVENTS, LOAD_LOT_EVENTS, LOAD_WORKER_FINAL_EVENTS, lifecycle seul en setup et cleanup), il est
    relevé une fois par étape et
    par type sous /setup/<type>, <étape>/<type> ou /cleanup/<type> ; une étape au-delà de l'étape finale l'est
    sous /steps/<n>. Les écarts suivent l'ordre de la trace : le setup en tête, le cleanup en fin. Les mesures
    ne sont pas jugées."""
    observed: dict[int, dict[str, list]] = collections.defaultdict(lambda: collections.defaultdict(list))
    frames: dict[str, dict[str, list]] = {"setup": {}, "cleanup": {}}
    for event in events:
        if event["phase"] == "run":
            observed[event["step"]][event["event"]].append(event["data"])
        elif event["event"] not in LOAD_FRAME_EVENTS:
            frames[event["phase"]].setdefault(event["event"], []).append(event["data"])

    def excerpt(value: Any) -> str | None:
        if isinstance(value, Rule):
            return bound(value.description, secrets)
        return None if value is None else bound(json.dumps(value, ensure_ascii=False), secrets)

    def holds(expected: Any, value: Any) -> bool:
        return expected.holds(value) if isinstance(expected, Rule) else canonical_equal(value, expected)

    checked, differences = 0, []

    def check(path: str, step: int, expected: Any, values: list) -> None:
        nonlocal checked
        checked += 1
        if expected is None and not values:
            return
        if expected is None:
            status, seen = "unexpected", values[0]
        elif not values:
            status, seen = "missing", None
        elif len(values) > 1 or not holds(expected, values[0]):
            status, seen = "mismatch", values if len(values) > 1 else values[0]
        else:
            return
        differences.append({"path": path, "step": step, "status": status,
                            "expected": excerpt(expected), "observed": excerpt(seen)})

    def strays(prefix: str, step: int | None, kinds: Mapping[str, list], admitted: frozenset[str]) -> None:
        for kind in sorted(kinds):
            if kind not in admitted and kinds[kind]:
                differences.append({"path": f"{prefix}/{kind}", "step": step, "status": "unexpected",
                                    "expected": None, "observed": excerpt(kinds[kind][0])})

    strays("/setup", None, frames["setup"], frozenset())
    for index, (label, checks) in enumerate(expectation.steps):
        for kind, expected in checks:
            check(f"{expectation.prefix}/{label}/{kind}", index, expected, observed[index][kind])
        strays(f"{expectation.prefix}/{label}", index, observed[index], expectation.step_events)
    after = len(expectation.steps)
    for path, kind, expected in expectation.final_checks:
        check(path, after, expected, observed[after][kind])
    strays(expectation.final, after, observed[after], expectation.final_events)
    late = sorted(step for step in observed if step > after)
    if late:
        differences.append({"path": f"/steps/{late[0]}", "step": late[0], "status": "unexpected", "expected": None,
                            "observed": f"{len(late)} étape(s) après l'étape finale"})
    strays("/cleanup", None, frames["cleanup"], frozenset())
    # L'état observé n'est reporté que si l'attente en contrôle un (writes) ; ailleurs, un db_state est un écart.
    reports_state = any(kind == "db_state" for _, kind, _ in expectation.final_checks)
    states = observed[after]["db_state"] if reports_state else []
    observed_state = states[0]["state"] if len(states) == 1 and isinstance(states[0].get("state"), dict) else None
    return {"verdict": "divergent" if differences else "conforming", "checked": checked,
            "diverging": len(differences), "first_diff": differences[0] if differences else None,
            "differences": differences[:LOAD_DIFFERENCES], "observed_state": observed_state}


def load_measures(events: Iterable[dict], scenario: str) -> dict:
    """Durées relevées par le programme, reportées sans jugement (X1.4 les exploite) : pour writes et growth, la
    charge et le résumé des paquets ; pour reads, la charge et chaque lecture, par nom ; pour worker et
    slow-consumer, la charge, le résumé des durées et des retards des lots, et le dernier état du pool. Une mesure hors de la phase run
    n'est pas reportée : compare_load la relève déjà comme inattendue."""
    batch, lots, lags, queries, run_us, pool = [], [], [], {}, None, None
    for event in events:
        if event["phase"] != "run":
            continue
        if event["event"] == "pool":
            pool = event["data"]
        if event["event"] != "measure":
            continue
        scope, elapsed = event["data"]["scope"], event["data"]["elapsed_us"]
        if scope == "run":
            run_us = elapsed
        elif scope == "batch":
            batch.append(elapsed)
        elif scope == "lot":
            lots.append(elapsed)
        elif scope == "lag":
            lags.append(elapsed)
        elif scope == "query":
            step = event["step"]
            queries[READ_QUERIES[step] if step < len(READ_QUERIES) else str(step)] = elapsed
    if scenario == "reads":
        return {"run_us": run_us, "queries_us": queries}
    if scenario in WORKER_SCENARIOS:
        return {"run_us": run_us, "lots": len(lots), "lot_us": summarize(lots), "lag_us": summarize(lags),
                "pool": pool}
    return {"run_us": run_us, "batches": len(batch), "batch_us": summarize(batch)}


def summarize(values: list[int]) -> dict | None:
    """Minimum, médiane basse (une valeur observée) et maximum ; rien sans valeur."""
    return {"min": min(values), "median": statistics.median_low(values), "max": max(values)} if values else None


def nearest_rank(ordered: list, per_mille: int) -> Any:
    """Valeur au rang le plus proche d'une liste triée : la ⌈q·n⌉-ième plus petite, q en millièmes, toujours une
    valeur observée. Rang calculé en entiers."""
    return ordered[-(-per_mille * len(ordered) // 1000) - 1]


def percentiles(values: list[int]) -> dict | None:
    """Nombre de valeurs, p50 et p95 au rang le plus proche (nearest_rank ; le p50 est la médiane basse) ; rien
    sans valeur."""
    if not values:
        return None
    ordered = sorted(values)
    return {"count": len(ordered), "p50": nearest_rank(ordered, 500), "p95": nearest_rank(ordered, 950)}


def excluded_units(scenario: str, warmup: int) -> int:
    """Premières unités tenues hors des percentiles et des fenêtres régulières : le démarrage à froid, mesure à
    part, et le préchauffage, soit max(warmup, 1) ; aucune pour reads, dont les trois lectures ne se résument
    pas."""
    return 0 if scenario == "reads" else max(warmup, 1)


def load_indicators(events: Iterable[dict], scenario: str, warmup: int, memory: dict | None, units: int) -> dict:
    """Indicateurs d'un run (§ X1.4 point 3), tirés de la seule phase run de sa trace masquée et, sous --observe,
    de la série du lanceur (memory) : jamais d'une donnée lue en base. Les percentiles (percentiles) portent sur
    les unités dont l'étape suit les excluded premières (excluded_units) : durée de l'unité, temps jusqu'à la
    première ligne et retard d'un worker. reads publie le temps jusqu'à la première ligne de chaque lecture, par
    nom, et aucun percentile. Le débit compte toutes les unités, préchauffage compris, sur la durée de la charge.
    Le pic RSS est le plus haut du lanceur et des sample ; les lots en vol, le pic du pool d'un worker ; les
    connexions prêtées, le plus haut leased des sample d'un worker, celles que tiennent encore les autres lots
    quand l'un finit (le sample suit le bail rendu : 0 par construction ailleurs, d'où null). Annulations :
    lectures de lot abandonnées ; erreurs : événements error, par catégorie ; transactions : issues des lots ou
    des paquets (aucune pour reads). problem dit pourquoi les mesures, que compare_load ne juge pas, ne portent
    pas des indicateurs sûrs pour une charge de units unités (measures_problem), ou vaut None."""
    unit = UNIT_SCOPES[scenario]
    durations: dict[str, dict[int, int]] = collections.defaultdict(dict)  # portée → étape → durée
    run_us, runs, pool, samples, odd = None, 0, None, [], None
    errors: collections.Counter[str] = collections.Counter()
    transactions = dict.fromkeys(LOT_WRITES, 0)
    cancellations = 0
    for event in events:
        if event["phase"] != "run":
            continue
        kind, data = event["event"], event["data"]
        if kind == "measure" and data["scope"] == "run":
            run_us, runs = data["elapsed_us"], runs + 1
        elif kind == "measure":
            scope, step = data["scope"], event["step"]
            if scope not in UNIT_MEASURES[scenario]:
                odd = odd or f"mesure {scope} étrangère au scénario {scenario}, à l'étape {step}"
            elif step in durations[scope]:
                odd = odd or f"deux mesures {scope} à l'étape {step}"
            else:
                durations[scope][step] = data["elapsed_us"]
        elif kind == "sample":
            samples.append(data)
        elif kind == "error":
            errors[data["category"]] += 1
        elif kind == "pool":
            pool = data
        elif kind == "lot":
            transactions[data["write"]] += 1
            cancellations += data["read"] == "abandoned"
        # Un tuple, et non le dict : une issue non hachable (liste, objet), que check_result admet, n'y est pas.
        elif kind == "result" and data.get("commit_outcome") in LOT_WRITES:
            transactions[data["commit_outcome"]] += 1
    steps = sorted(durations[unit])
    excluded = excluded_units(scenario, warmup)
    steady = [step for step in steps if step >= excluded]

    def summary(scope: str) -> dict | None:
        return percentiles([durations[scope][step] for step in steady if step in durations[scope]])

    workers = scenario in WORKER_SCENARIOS
    first_row: dict | None = None
    if scenario == "reads":
        first_row = {READ_QUERIES[step] if step < len(READ_QUERIES) else str(step): elapsed
                     for step, elapsed in sorted(durations["first_row"].items())}
    elif workers:
        first_row = summary("first_row")
    peaks = [sample["peak_bytes"] for sample in samples]
    if memory is not None and memory.get("peak_bytes") is not None:
        peaks.append(memory["peak_bytes"])
    return {
        "unit": unit,
        "units": len(steps),
        "excluded": excluded,
        "unit_us": None if scenario == "reads" else summary(unit),
        "first_row_us": first_row,
        "lag_us": summary("lag") if workers else None,
        "throughput": {"units_per_s": round(len(steps) * 1_000_000 / run_us, 3)} if run_us else None,
        "peak_rss_bytes": max(peaks) if memory is not None and peaks else None,
        "in_flight_max": pool["peak"] if workers and pool is not None else None,
        "leased_max": (max((sample["leased"] for sample in samples), default=None)
                       if workers and memory is not None else None),
        "cancellations": cancellations,
        "errors": {"total": sum(errors.values()), "categories": dict(sorted(errors.items()))},
        "transactions": None if scenario == "reads" else transactions,
        "problem": odd or measures_problem(durations, scenario, units, runs),
    }


def measures_problem(durations: Mapping[str, Mapping[int, int]], scenario: str, units: int, runs: int) -> str | None:
    """Pourquoi les mesures relevées d'une charge de units unités (portée → étape → durée, et runs mesures run) ne
    portent pas des indicateurs sûrs, ou None. Chaque unité, aux étapes 0 à units − 1, a exactement une mesure de
    son unité (UNIT_SCOPES) et, pour un worker, une de son retard ; un temps jusqu'à la première ligne n'est relevé
    que pour une unité, et jamais plus long qu'elle ; la charge a une seule mesure run."""
    unit, expected = UNIT_SCOPES[scenario], set(range(units))
    for scope in (unit, "lag") if scenario in WORKER_SCENARIOS else (unit,):
        wrong = sorted(set(durations.get(scope, {})) ^ expected)
        if wrong:
            where = "absente" if wrong[0] in expected else "hors des unités"
            return f"mesure {scope} {where} à l'étape {wrong[0]} ({units} unité(s), une mesure chacune)"
    for step, elapsed in sorted(durations.get("first_row", {}).items()):
        if step not in expected:
            return f"mesure first_row hors des unités, à l'étape {step}"
        if elapsed > durations[unit][step]:
            return f"first_row plus long que {unit} à l'étape {step}"
    if runs != 1:
        return f"{runs} mesure(s) run, une attendue"
    return None


def observation_problem() -> str:
    """Pourquoi --observe est refusé sur ce système."""
    return (f"--observe : relevé mémoire non pris en charge sur {sys.platform} (Linux par /proc, Windows par "
            "K32GetProcessMemoryInfo)")


def check_observation(events: Iterable[dict], scenario: str, engine: str, memory: dict) -> dict:
    """Contrôle d'une charge observée, sur les lignes valides de sa trace et la série du lanceur (memory) : un
    seul événement engine, juste après lifecycle start, qui désigne le processus échantillonné (même PID), le
    moteur lancé, ce qu'il embarque et le relevé de ce système ; exactement un sample par unité, juste après la
    mesure qui la clôt (OBSERVED_AFTER), et aucun ailleurs ; une série sans défaut. Rend le PID et l'engine
    annoncés, le nombre d'échantillons et le premier problème, suivi du nombre des autres (None sans problème)."""
    after = OBSERVED_AFTER[scenario]
    announced: dict | None = None
    identity: list[str] = []
    units: list[str] = []
    engines = samples = 0
    pending: int | None = None  # étape dont la mesure attend son échantillon
    for index, event in enumerate(events):
        kind = event["event"]
        if pending is not None and kind != "sample":
            units.append(f"étape {pending} : aucun échantillon après sa mesure {after}")
            pending = None
        if kind == "engine":
            engines += 1
            if engines > 1:
                identity.append("engine répété : un seul processus est mesuré")
                continue
            announced = event["data"]
            if index != 1 or event["phase"] != "setup":
                identity.append("engine suit directement lifecycle start, en setup")
        elif kind == "sample":
            samples += 1
            if pending is None or event["phase"] != "run" or event["step"] != pending:
                place = f"étape {event['step']}" if event["phase"] == "run" else event["phase"]
                units.append(f"{place} : échantillon hors de la fin d'une unité")
            pending = None
        elif kind == "measure" and event["phase"] == "run" and event["data"]["scope"] == after:
            pending = event["step"]
    if pending is not None:
        units.append(f"étape {pending} : aucun échantillon après sa mesure {after}")
    if announced is None:
        identity.insert(0, "aucun événement engine : le processus mesuré n'est pas désigné")
    else:
        if announced["pid"] != memory["pid"]:
            identity.insert(0, f"engine désigne le PID {announced['pid']}, qui n'est pas le processus échantillonné "
                               f"(PID {memory['pid']})")
        if announced["engine"] != engine:
            identity.append(f"engine annonce le moteur {announced['engine']} au lieu de {engine}")
        if announced["embedded"] != (engine == "sqlite"):
            identity.append(f"engine : embedded vaut {json.dumps(announced['embedded'])} sous {engine} (seul SQLite "
                            "est embarqué dans le processus)")
        if announced["source"] != program_source():
            identity.append(f"engine : relevé {announced['source']} au lieu de {program_source()} sur {sys.platform}")
    series = [f"série du lanceur : {memory['problem']}"] if memory["problem"] is not None else []
    problems = [*identity, *units, *series]
    problem = None
    if problems:
        problem = problems[0] + (f" (et {len(problems) - 1} autre(s) problème(s))" if len(problems) > 1 else "")
    return {"pid": announced["pid"] if announced else None, "engine": announced, "samples": samples,
            "problem": problem}


def load(args: argparse.Namespace) -> int:
    secrets = environment_secrets(os.environ)
    if any(contains_secret(arg, secrets) for arg in [args.program, *args.program_arg]):
        return fail("un DSN, mot de passe ou jeton ne passe jamais par l'argv : le fournir par "
                    "l'environnement (ORM_TEST_POSTGRES_URL)", EXIT_USAGE)
    if not math.isfinite(args.timeout) or args.timeout <= 0 or args.max_line_bytes <= 0:
        return fail("--timeout (fini) et --max-line-bytes sont strictement positifs", EXIT_USAGE)
    problem = load_parameters_problem(args)
    if problem is not None:
        return fail(problem, EXIT_USAGE)
    out = pathlib.Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        return fail(f"--out doit être absent ou vide : {out}", EXIT_USAGE)
    if args.observe and memory_source() is None:
        return fail(observation_problem(), EXIT_ENVIRONMENT)
    if args.engine == "postgres" and not os.environ.get(DSN_ENV[0], "").strip():
        return fail(f"--engine postgres exige {DSN_ENV[0]} dans l'environnement "
                    "(sh tools/db/postgres-test.sh env, passé par --env-file)", EXIT_ENVIRONMENT)
    program = shutil.which(args.program)
    if program is None:
        return fail(f"programme de charge introuvable ou non exécutable : {args.program}", EXIT_ENVIRONMENT)
    if not POSIX and pathlib.Path(program).suffix.lower() in (".bat", ".cmd"):
        return fail("un script .bat ou .cmd passe par cmd.exe, qui réinterprète les arguments : "
                    "lancer l'exécutable directement", EXIT_USAGE)

    case_id = LOAD_CASES[args.scenario]
    parameters = {name: getattr(args, name) for name in LOAD_OPTIONS[args.scenario]}
    if args.scenario == "reads":
        parameters["mode"] = parameters["mode"] or "stream"
    # Le pilote doctrust, par défaut, garde l'argv d'avant le témoin.
    driver = [] if args.driver == "doctrust" else ["--driver", args.driver]
    argv = [program, *args.program_arg, "--engine", args.engine, "--scenario", args.scenario, *driver,
            *(arg for name, value in parameters.items() if value is not None
              for arg in (f"--{name.replace('_', '-')}", str(value))),
            *(["--observe"] if args.observe else [])]
    expected: dict
    if args.scenario in ("writes", "growth"):
        steps, state = writes_expectation(args.rows, args.batch_size, args.incomplete_batch, args.engine,
                                          args.payload)
        expectation, expected = LoadExpectation.writes(steps, state), {"expected_state": state}
    elif args.scenario == "reads":
        reads = reads_expectation(args.roots, args.fanout, args.chunk, parameters["mode"], args.engine)
        expectation, expected = LoadExpectation.reads(reads), {"expected_reads": reads}
    else:
        faults = args.scenario == "worker"
        lots, state = worker_expectation(args.requests, args.keys, args.corpus, faults, args.engine)
        violations = sum(lot["lot"]["write"] == "rolled_back" for lot in lots)
        abandons = sum(lot["lot"]["read"] == "abandoned" for lot in lots)
        expectation = LoadExpectation.worker(lots, state, args.concurrency)
        expected = {"expected_state": state,
                    "expected_faults": {"violations": violations, "abandons": abandons,
                                        "recovered": violations + abandons}}
    # Résultat complet gardé en mémoire : témoin diagnostique, jamais présenté comme un flux.
    diagnostic = parameters.get("mode") == "buffered"
    report: dict = {
        "schema_version": LOAD_REPORT_VERSION,
        "command": "load",
        "event_format": FORMAT_VERSION,
        "engine": args.engine,
        "scenario": args.scenario,
        "driver": args.driver,
        "observe": args.observe,
        "parameters": parameters,
        "diagnostic": diagnostic,
        "program": [args.program, *args.program_arg],
        "timeout_s": args.timeout,
        "max_line_bytes": args.max_line_bytes,
        "environment": describe_environment(program),
        **expected,
    }
    (out / "traces").mkdir(parents=True, exist_ok=True)
    (out / "stderr").mkdir(exist_ok=True)
    report_path = out / "report.json"
    # Dossier temporaire à lui : une base SQLite laissée par un programme tué part avec lui.
    scratch = pathlib.Path(tempfile.mkdtemp(prefix="doctrust-load-"))
    env = {**os.environ, **{name: str(scratch) for name in ("TMPDIR", "TMP", "TEMP")}}
    checks = LOAD_OBSERVED_CHECKS if args.observe else LOAD_CHECKS
    try:
        result = run_program(argv, TraceChecker(case_id, secrets, checks), out, args.timeout,
                             args.max_line_bytes, secrets, env, open_memory_reader if args.observe else None)
    except LaunchError as exc:
        shutil.rmtree(scratch, ignore_errors=True)
        report.update(status="abnormal", aborted=str(exc), run=None, comparison=None, observation=None,
                      measures=None, indicators=None, leftover=None)
        report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        return fail(str(exc), EXIT_ENVIRONMENT)
    shutil.rmtree(scratch, ignore_errors=True)
    trace = out / "traces" / f"{case_id}.jsonl"
    # L'attente ne porte que sur la charge : l'observation est jugée à part, et la trace reste celle de X1.3.
    comparison = compare_load(expectation, (event for event in read_trace(trace)
                                            if event["event"] not in OBSERVED_EVENTS), secrets)
    observation = (check_observation(read_trace(trace), args.scenario, args.engine, result["memory"])
                   if args.observe else None)
    status = "abnormal" if result["trace"] != "complete" else comparison["verdict"]
    if observation is not None and observation["problem"] is not None:
        status = "abnormal"
    leftover = load_leftover(result, out / "stderr" / f"{case_id}.log", scratch)
    indicators = load_indicators(read_trace(trace), args.scenario, warmup_count(args.scenario, parameters),
                                 result.get("memory") if args.observe else None, unit_count(args.scenario, parameters))
    # Une charge conforme aux mesures non sûres n'a pas d'indicateurs sûrs ; une charge divergente le reste.
    if indicators["problem"] is not None and status == "conforming":
        status = "abnormal"
    report.update(status=status, aborted=None, run=result, comparison=comparison, observation=observation,
                  measures=load_measures(read_trace(trace), args.scenario), indicators=indicators,
                  leftover=leftover)
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    first = comparison["first_diff"]
    notes = [f"premier écart : {first['path']} ({first['status']})"] if first else []
    if observation is not None and observation["problem"] is not None:
        notes.insert(0, f"observation : {observation['problem']}")
    if indicators["problem"] is not None:
        notes.insert(0, f"mesures : {indicators['problem']}")
    if result["trace"] != "complete":
        notes.insert(0, f"trace {result['trace']} : {(result['problem'] or {}).get('reason')}")
    if diagnostic:
        notes.insert(0, "témoin diagnostique (résultats complets en mémoire)")
    if args.driver != "doctrust":
        notes.insert(0, f"témoin {args.driver}")
    print(f"{status:<10} {case_id} {args.engine} ({result['events']} événements)"
          + "".join(f" ; {note}" for note in notes) + f" ; rapport : {report_path}")
    if leftover is not None and "schema" in leftover:
        print(f"run.py: schéma PostgreSQL {leftover['schema']} peut-être laissé, à supprimer par : {leftover['drop']}",
              file=sys.stderr)
    if leftover is not None and "directory" in leftover:
        print(f"run.py: dossier temporaire non supprimé : {leftover['directory']}", file=sys.stderr)
    return EXIT_OK if status == "conforming" else EXIT_ABNORMAL


def load_parameters_problem(args: argparse.Namespace) -> str | None:
    """Options du scénario : celles des autres sont refusées, les siennes exigées (sauf --incomplete-batch et
    --mode) et bornées comme le programme les borne (identifiants BIGINT, paquets en u64, worker.rs)."""
    own = LOAD_OPTIONS[args.scenario]
    foreign = [name for name in ALL_LOAD_OPTIONS if name not in own and getattr(args, name) is not None]
    if foreign:
        return f"--{foreign[0].replace('_', '-')} n'appartient pas au scénario {args.scenario}"
    required = [name for name in own if name not in ("incomplete_batch", "mode")]
    if any(getattr(args, name) is None for name in required):
        flags = [f"--{name.replace('_', '-')}" for name in required]
        return f"le scénario {args.scenario} exige {', '.join(flags[:-1])} et {flags[-1]}"
    if args.scenario in ("writes", "growth"):
        if not 1 <= args.rows <= ROWS_MAX or not 1 <= args.batch_size <= BATCH_SIZE_MAX:
            return f"--rows va de 1 à {ROWS_MAX} (identifiants BIGINT), --batch-size de 1 à {BATCH_SIZE_MAX}"
        batches = -(-args.rows // args.batch_size)
        if args.incomplete_batch is not None and not 0 <= args.incomplete_batch < batches:
            return f"--incomplete-batch : indice de paquet de 0 à {batches - 1}"
        if args.payload is not None and not 1 <= args.payload <= PAYLOAD_MAX:
            return f"--payload va de 1 à {PAYLOAD_MAX} octets"
        return None
    if args.scenario == "reads":
        if (not 1 <= args.roots <= ROWS_MAX or args.fanout < 1 or args.roots * args.fanout > ROWS_MAX
                or not 1 <= args.chunk <= ROWS_MAX):
            return (f"--roots, --fanout et --chunk valent au moins 1 ; --roots × --fanout et --chunk au plus "
                    f"{ROWS_MAX} (identifiants BIGINT)")
        return None
    bounds = {"requests": (1, WORKER_COUNT_MAX), "concurrency": (1, WORKER_CONCURRENCY_MAX),
              "rate": (1, WORKER_COUNT_MAX), "keys": (2, WORKER_COUNT_MAX), "corpus": (WORKER_SLICE, WORKER_COUNT_MAX),
              "consumer_delay_us": (1, WORKER_DELAY_MAX_US)}
    for name in own:
        low, high = bounds[name]
        if not low <= getattr(args, name) <= high:
            return f"--{name.replace('_', '-')} : entre {low} et {high}, lu {getattr(args, name)}"
    return None


def load_leftover(result: dict, stderr_path: pathlib.Path, scratch: pathlib.Path) -> dict | None:
    """Base qu'une charge a pu laisser : le dossier temporaire s'il résiste à la suppression, et, si la
    trace n'est pas complète, le schéma PostgreSQL annoncé sur stderr avec la commande qui le supprime.
    Une trace complète finit en code 0, donc après la suppression de sa base."""
    leftover: dict = {}
    if scratch.exists():
        leftover["directory"] = str(scratch)
    if result["trace"] != "complete" and stderr_path.exists():
        schemas = SCHEMA_ANNOUNCE.findall(stderr_path.read_text(encoding="utf-8", errors="replace"))
        if schemas:
            leftover["schema"] = schemas[-1]
            leftover["drop"] = f'DROP SCHEMA IF EXISTS "{schemas[-1]}" CASCADE'
    return leftover or None


def witness_identity(reference: Iterable[dict], witness: Iterable[dict], secrets: list[str]) -> dict:
    """Compare, rang par rang et au fil de la lecture, la trace doctrust (reference) à celle du témoin, sans
    leur pool (WITNESS_IGNORED) : phase, étape, type et données doivent coïncider. Une mesure n'y entre que par
    sa portée (scope) : leur nombre, leur étape et leur portée doivent coïncider, pas leurs durées. Un
    événement doctrust sans pendant chez le témoin est missing, un événement du témoin en plus unexpected, deux
    événements différents mismatch. Chaque écart porte son rang (dès 0, pool exclu), la phase, l'étape et le
    type de l'événement doctrust (du témoin s'il manque), et les deux événements en extraits bornés, secrets
    masqués ; seuls les LOAD_DIFFERENCES premiers sont gardés. Passé le premier écart, un événement en plus ou
    en moins décale tous les rangs suivants. digest est l'empreinte SHA-256 de ces sorties, un événement par
    ligne sous sa forme canonique (row_key), ou None si elles diffèrent : deux paires de même empreinte ont lu et
    écrit la même chose, sans relire leurs traces (compare)."""
    def kept(events: Iterable[dict]) -> Iterator[tuple]:
        for event in events:
            if event["event"] in WITNESS_IGNORED:
                continue
            data = {"scope": event["data"].get("scope")} if event["event"] == "measure" else event["data"]
            yield event["phase"], event.get("step"), event["event"], data

    def excerpt(item: tuple | None) -> str | None:
        if item is None:
            return None
        phase, step, kind, data = item
        return bound(json.dumps({"phase": phase, "step": step, "event": kind, "data": data}, ensure_ascii=False),
                     secrets)

    checked, diverging, differences, digest = 0, 0, [], hashlib.sha256()
    for index, (ours, theirs) in enumerate(itertools.zip_longest(kept(reference), kept(witness))):
        checked += 1
        if ours is not None and theirs is not None and canonical_equal(list(ours), list(theirs)):
            # « \ud800 » est du JSON valide, que l'UTF-8 strict refuse.
            digest.update(row_key(list(ours)).encode("utf-8", "surrogatepass") + b"\n")
            continue
        diverging += 1
        if len(differences) < LOAD_DIFFERENCES:
            status = "missing" if theirs is None else "unexpected" if ours is None else "mismatch"
            phase, step, kind, _ = ours if ours is not None else theirs
            differences.append({"index": index, "phase": phase, "step": step, "event": kind, "status": status,
                                "doctrust": excerpt(ours), "sqlx": excerpt(theirs)})
    return {"identical": diverging == 0, "checked": checked, "diverging": diverging,
            "first_diff": differences[0] if differences else None, "differences": differences,
            "digest": digest.hexdigest() if diverging == 0 else None}


def pair_reason(reports: Mapping[str, dict], identity: dict) -> str | None:
    """Pourquoi une paire doctrust/témoin n'est pas comparable : un run non conforme, ou des sorties
    différentes (witness_identity) ; rien si elle l'est."""
    failing = [f"{driver} {reports[driver]['status']}" for driver in LOAD_DRIVERS
               if reports[driver]["status"] != "conforming"]
    if failing:
        return f"run non conforme : {', '.join(failing)}"
    if not identity["identical"]:
        first = identity["first_diff"]
        return (f"sorties différentes : {identity['diverging']} écart(s), le premier au rang {first['index']} "
                f"({first['phase']}, {first['event']}, {first['status']})")
    return None


def witness(args: argparse.Namespace) -> int:
    """Rejoue la charge sur doctrust puis sur le témoin SQLx, chacun dans <out>/<pilote> comme load, et ne
    déclare la paire comparable que si les deux runs sont conformes et leurs traces identiques, durées et
    pool exceptés. Seule une paire comparable reporte ses coûts : aucun écart n'est calculé sur des sorties différentes
    (le calcul relève de X1.4)."""
    out = pathlib.Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        return fail(f"--out doit être absent ou vide : {out}", EXIT_USAGE)
    case_id = LOAD_CASES[args.scenario]
    reports, codes = {}, {}
    for driver in LOAD_DRIVERS:
        code = load(argparse.Namespace(**{**vars(args), "driver": driver, "out": str(out / driver)}))
        path = out / driver / "report.json"
        if not path.exists():
            return code  # refus avant toute charge (usage, environnement) : rien à comparer
        reports[driver], codes[driver] = json.loads(path.read_text(encoding="utf-8")), code

    def events(driver: str) -> Iterable[dict]:
        trace = out / driver / "traces" / f"{case_id}.jsonl"
        return read_trace(trace) if trace.exists() else ()

    identity = witness_identity(events("doctrust"), events("sqlx"), environment_secrets(os.environ))
    reason = pair_reason(reports, identity)
    status = "comparable" if reason is None else "not_comparable"
    report = {
        "schema_version": WITNESS_REPORT_VERSION,
        "command": "witness",
        "event_format": FORMAT_VERSION,
        "engine": args.engine,
        "scenario": args.scenario,
        "parameters": reports["doctrust"]["parameters"],
        "status": status,
        "reason": reason,
        "runs": {driver: {"status": reports[driver]["status"], "exit_code": codes[driver],
                          "report": f"{driver}/report.json", "trace": f"{driver}/traces/{case_id}.jsonl"}
                 for driver in LOAD_DRIVERS},
        "identity": identity,
        "costs": {driver: reports[driver]["measures"] for driver in LOAD_DRIVERS} if reason is None else None,
    }
    report_path = out / "report.json"
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"{status:<14} {case_id} {args.engine} doctrust/sqlx" + (f" ; {reason}" if reason else "")
          + f" ; rapport : {report_path}")
    if EXIT_ENVIRONMENT in codes.values():
        return EXIT_ENVIRONMENT
    return EXIT_OK if status == "comparable" else EXIT_ABNORMAL


class ProfileError(Exception):
    """Fichier de profils illisible (code 3) ou profil invalide (code 2)."""

    def __init__(self, message: str, code: int) -> None:
        super().__init__(message)
        self.code = code


def profile_arguments(profile: dict) -> argparse.Namespace:
    """Options de charge d'un profil, sous la forme que load reçoit de la ligne de commande."""
    return argparse.Namespace(scenario=profile["scenario"],
                              **{name: profile["parameters"].get(name) for name in ALL_LOAD_OPTIONS})


def profile_problem(profile: Any) -> str | None:
    """Ce qui empêche un profil de fixer une charge : sa forme, son scénario, ses options (celles de son seul
    scénario, entières sauf mode) et leurs bornes, vérifiées comme load les vérifie."""
    if not isinstance(profile, dict) or set(profile) != {"scenario", "parameters", "description"}:
        return "attendu : scenario, parameters et description, sans autre clé"
    scenario, parameters = profile["scenario"], profile["parameters"]
    if not isinstance(scenario, str) or scenario not in LOAD_CASES:
        return f"scénario inconnu : {scenario!r}"
    if not isinstance(parameters, dict) or not isinstance(profile["description"], str):
        return "parameters est une table et description un texte"
    for name, value in parameters.items():
        if name not in LOAD_OPTIONS[scenario]:
            return f"{name} n'appartient pas au scénario {scenario}"
        if name == "mode" and value not in READ_MODES:
            return f"mode : {' ou '.join(READ_MODES)}, lu {value!r}"
        if name != "mode" and not is_int(value):
            return f"{name} : entier attendu, lu {value!r}"
    return load_parameters_problem(profile_arguments(profile))


def load_profiles(path: pathlib.Path) -> dict:
    """Fichier de profils versionné (tools/bench/profiles.json) : {version, profiles: {nom: profil}}. Illisible,
    ou sans version entière ni table de profils : ProfileError de code 3 ; un profil invalide, nommé : code 2.
    Un profil fixe tous les paramètres de sa charge : aucune option ne le surcharge."""
    try:
        document = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError) as exc:  # ValueError : UTF-8, JSON, entier de plus de 4 300 chiffres
        raise ProfileError(f"fichier de profils illisible : {path} ({type(exc).__name__}: {exc})",
                           EXIT_ENVIRONMENT) from exc
    if (not isinstance(document, dict) or not is_int(document.get("version"))
            or not isinstance(document.get("profiles"), dict)):
        raise ProfileError(f"fichier de profils sans version entière ni table profiles : {path}", EXIT_ENVIRONMENT)
    for name, profile in document["profiles"].items():
        problem = profile_problem(profile)
        if problem is not None:
            raise ProfileError(f"profil {name} ({path}) : {problem}", EXIT_USAGE)
    return document


def program_build(argv: list[str], secrets: list[str]) -> dict:
    """Version et profil du build, lus dans la ligne --version du programme de charge (crates/load/src/main.rs).
    Un programme qui ne la rend pas lève LaunchError."""
    try:
        done = subprocess.run([*argv, "--version"], stdin=subprocess.DEVNULL, capture_output=True,
                              timeout=VERSION_TIMEOUT_S, check=False)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise LaunchError(f"{argv[0]} --version : {exc}") from exc
    line = done.stdout.decode("utf-8", errors="replace").strip()
    found = VERSION_LINE.fullmatch(line)
    if done.returncode != 0 or found is None:
        raise LaunchError(f"{argv[0]} --version doit rendre « doctrust-load <version> (release|debug) » : code "
                          f"{done.returncode}, lu {bound(line, secrets) or 'rien'}")
    return {"version": found.group(1), "profile": found.group(2)}


def endurance_order(runs: int, seed: int) -> list[list[str]]:
    """Ordre des variantes de chaque répétition : autant de répétitions commencées par chaque pilote, à une
    près, dans un ordre tiré de la graine. Même graine, même ordre."""
    orders = ([list(LOAD_DRIVERS) for _ in range(runs - runs // 2)]
              + [list(reversed(LOAD_DRIVERS)) for _ in range(runs // 2)])
    random.Random(seed).shuffle(orders)
    return orders


def warmup_count(scenario: str, parameters: Mapping[str, Any]) -> int:
    """Lots de préchauffage d'un worker (§ X1.4, point 1) : 100, ou 10 % de ses demandes s'il en compte moins
    de 1 000 ; aucun pour les autres scénarios."""
    if scenario not in WORKER_SCENARIOS:
        return 0
    return min(WARMUP_MAX, max(1, parameters["requests"] // 10))


def describe_transport(engine: str, secrets: list[str]) -> dict | None:
    """Transport, sans secret : pour PostgreSQL, l'hôte, le port et le sslmode de ORM_TEST_POSTGRES_URL, jamais
    son utilisateur ni son mot de passe. None si l'URL ne se découpe pas sans risque : un « / », « ? » ou « # »
    non encodé avant le « @ » couperait l'autorité trop tôt, et l'hôte lu serait l'utilisateur ou un morceau du
    mot de passe."""
    if engine == "sqlite":
        return {"kind": "sqlite", "location": "fichier du dossier temporaire privé de chaque run (SQLite embarqué)"}
    raw = os.environ.get(DSN_ENV[0], "").strip()
    try:
        url = urlsplit(raw)
        host, port = url.hostname, url.port or 5432
        sslmode = dict(parse_qsl(url.query)).get("sslmode", "défaut du pilote")
    except ValueError:
        return None
    authority = raw.split("://", 1)[1] if "://" in raw else ""
    if not url.netloc or not authority.startswith(url.netloc) or "@" in authority[len(url.netloc):]:
        return None
    transport = {"kind": "postgres", "host": host, "port": port, "sslmode": sslmode}
    return None if contains_secret(json.dumps(transport, ensure_ascii=False), secrets) else transport


def run_entry(out: pathlib.Path, folder: pathlib.Path, case_id: str, report: dict | None, code: int) -> dict:
    """Un run d'une répétition : statut et code de son load, chemins de son rapport et de sa trace relatifs à
    --out (None s'ils manquent)."""
    trace = folder / "traces" / f"{case_id}.jsonl"
    return {"status": report["status"] if report else None, "exit_code": code,
            "report": (folder / "report.json").relative_to(out).as_posix() if report else None,
            "trace": trace.relative_to(out).as_posix() if trace.exists() else None}


def run_units(events: Iterable[dict], scenario: str, warmup: int) -> dict:
    """Durées des unités d'un run (lots, paquets ou lectures), dans leur ordre : la première est le démarrage à
    froid ; les warmup premières, le préchauffage ; les suivantes, le régime établi, sans la première. Les trois
    lectures de reads (page, export, jointure) sont de nature différente : aucun régime à résumer."""
    scope = UNIT_SCOPES[scenario]
    values = [event["data"]["elapsed_us"] for event in events
              if event["phase"] == "run" and event["event"] == "measure" and event["data"].get("scope") == scope]
    cold = {"first_us": values[0]} if values else None
    if scenario == "reads":
        return {"unit": scope, "cold_start": cold, "warmup": None, "steady": None}
    return {"unit": scope, "cold_start": cold, "warmup": summarize(values[:warmup]),
            "steady": summarize(values[max(warmup, 1):])}


def unit_count(scenario: str, parameters: Mapping[str, Any]) -> int:
    """Unités que compte la charge d'un profil : ses lots, ses paquets (⌈rows / batch_size⌉) ou ses trois
    lectures."""
    if scenario in WORKER_SCENARIOS:
        return parameters["requests"]
    if scenario == "reads":
        return len(READ_QUERIES)
    return -(-parameters["rows"] // parameters["batch_size"])


def window_bounds(units: int, excluded: int) -> list[list[int]] | None:
    """Bornes [première, dernière] (unités numérotées dès 1) des ENDURANCE_WINDOWS fenêtres régulières qui
    suivent les excluded premières unités : même nombre d'unités à une près, coupes à ⌊k·S/10⌋ des S unités
    restantes, la dernière fenêtre finit sur la dernière unité. None s'il reste moins d'une unité par fenêtre."""
    steady = units - excluded
    if steady < ENDURANCE_WINDOWS:
        return None
    cuts = [excluded + k * steady // ENDURANCE_WINDOWS for k in range(ENDURANCE_WINDOWS + 1)]
    return [[cuts[k] + 1, cuts[k + 1]] for k in range(ENDURANCE_WINDOWS)]


def windows_reason(units: int, excluded: int) -> str:
    """Pourquoi une charge n'a pas de fenêtres régulières."""
    return (f"{max(units - excluded, 0)} unité(s) hors préchauffage, moins que les {ENDURANCE_WINDOWS} fenêtres "
            "régulières")


def endurance_windows(events: Iterable[dict], scenario: str, warmup: int) -> dict:
    """Fenêtres d'endurance d'un run observé (§ X1.4 point 3), sur la phase run de sa trace : chaque unité, dans
    l'ordre des étapes, avec sa durée et son sample, point après nettoyage (unité finie, bail rendu). La fenêtre
    préchauffage (WARMUP_WINDOW) tient les excluded_units premières, publiées mais hors de la dérive ; les
    suivantes forment les fenêtres régulières (window_bounds). Chaque fenêtre donne ses unités, sa durée
    (span_us, de la fin la plus tardive des unités qui la précèdent à celle des siennes ; aucune pour le
    préchauffage, ni quand les unités qui la précèdent finissent après les siennes) et son débit, les percentiles
    de ses unités, la médiane basse et le maximum de ses points après nettoyage, son plus haut pic et, pour un
    worker, ses connexions prêtées au plus. drift compare la médiane de la
    dernière fenêtre à celle de la première fenêtre stable, sans la juger (X1.5). Moins d'unités que de
    fenêtres : ni fenêtre ni dérive, avec la raison."""
    unit, workers = UNIT_SCOPES[scenario], scenario in WORKER_SCENARIOS
    excluded = excluded_units(scenario, warmup)
    durations: dict[int, int] = {}
    points: dict[int, dict] = {}
    for event in events:
        if event["phase"] != "run":
            continue
        if event["event"] == "measure" and event["data"]["scope"] == unit:
            durations[event["step"]] = event["data"]["elapsed_us"]
        elif event["event"] == "sample":
            points[event["step"]] = event["data"]
    steps = sorted(durations)
    bounds = window_bounds(len(steps), excluded)
    if bounds is None:
        return {"unit": unit, "warmup": None, "windows": None, "drift": None,
                "reason": windows_reason(len(steps), excluded)}

    def ends(first: int, last: int) -> list[int]:
        return [points[step]["at_us"] for step in steps[first - 1:last] if step in points]

    def window(first: int, last: int, after: int | None) -> dict:
        chosen = steps[first - 1:last]
        found = [points[step] for step in chosen if step in points]
        rss = [point["rss_bytes"] for point in found]
        end = max(ends(first, last), default=None)
        span = end - after if end is not None and after is not None and end > after else None
        return {"units": [first, last], "span_us": span,
                "units_per_s": round((last - first + 1) * 1_000_000 / span, 3) if span else None,
                "unit_us": percentiles([durations[step] for step in chosen]),
                "rss_bytes": {"median": statistics.median_low(rss), "max": max(rss)} if rss else None,
                "peak_bytes": max((point["peak_bytes"] for point in found), default=None),
                "leased_max": max((point["leased"] for point in found), default=None) if workers else None}

    windows = [{"index": index, **window(first, last, max(ends(1, first - 1), default=None))}
               for index, (first, last) in enumerate(bounds, start=1)]
    low, high = (windows[0]["rss_bytes"] or {}).get("median"), (windows[-1]["rss_bytes"] or {}).get("median")
    drift = None
    if low is not None and high is not None:
        drift = {"from": 1, "to": ENDURANCE_WINDOWS, "from_median_bytes": low, "to_median_bytes": high,
                 "delta_bytes": high - low, "ratio": round(high / low, 6) if low else None}
    return {"unit": unit, "warmup": {"name": WARMUP_WINDOW, **window(1, excluded, None)}, "windows": windows,
            "drift": drift, "reason": None}


def manifest_windows(scenario: str, parameters: Mapping[str, Any], warmup: int) -> dict:
    """Fenêtres d'endurance annoncées par le manifeste, calculées sur le profil : unité, nombre de fenêtres
    régulières, unités exclues (préchauffage nommé), bornes ou raison de leur absence, et les règles des
    points, de la dérive et des percentiles."""
    total, excluded = unit_count(scenario, parameters), excluded_units(scenario, warmup)
    bounds = window_bounds(total, excluded)
    return {"unit": UNIT_SCOPES[scenario], "regular": ENDURANCE_WINDOWS,
            "excluded": {"name": WARMUP_WINDOW, "units": excluded,
                         "covers": "démarrage à froid et préchauffage" if excluded else "aucune unité"},
            "bounds": bounds, "reason": None if bounds is not None else windows_reason(total, excluded),
            "points": "sample de fin d'unité : point après nettoyage (unité finie, bail rendu)",
            "drift": "médiane basse des points après nettoyage, dernière fenêtre contre la première fenêtre stable "
                     "(fenêtre 1)",
            "percentiles": "rang le plus proche, hors démarrage à froid et préchauffage"}


def describe_statistics(ratio: str, seed: int) -> dict:
    """Statistique des ratios appariés (§ X1.4 point 4), annoncée avant toute mesure : ce que vaut un ratio, sa
    médiane, son intervalle, et la graine, celle de la série. Aucune option ne la règle : une graine choisie après
    coup serait un intervalle choisi."""
    return {
        "ratio": ratio,
        "metrics": {"peak_rss": "pic RSS du run (indicators.peak_rss_bytes)",
                    "p95": "p95 des unités, hors démarrage à froid et préchauffage (indicators.unit_us.p95)"},
        "estimate": "médiane des ratios ; pour un nombre pair de paires, milieu des deux ratios centraux",
        "interval": {"method": "bootstrap par percentiles : médiane de chaque rééchantillon des paires, bornes au "
                               "rang le plus proche",
                     "confidence": BOOTSTRAP_CONFIDENCE, "resamples": BOOTSTRAP_RESAMPLES, "seed": seed},
        "decision_pairs": DECISION_PAIRS,
    }


def indicator_ratios(numerator: Mapping[str, Any], denominator: Mapping[str, Any]) -> dict[str, float | None]:
    """Ratio de chaque mesure de RATIO_LABELS entre les indicateurs de deux runs (load_indicators). None si l'une
    des deux valeurs manque, est nulle ou n'est pas un entier de 64 bits : reads, par exemple, n'a pas de p95."""

    def values(indicators: Mapping[str, Any]) -> dict[str, Any]:
        unit = indicators.get("unit_us")
        return {"peak_rss": indicators.get("peak_rss_bytes"),
                "p95": unit.get("p95") if isinstance(unit, dict) else None}

    above, below = values(numerator), values(denominator)
    return {metric: above[metric] / below[metric]
            if all(is_int(side[metric]) and 0 < side[metric] < 2 ** 63 for side in (above, below)) else None
            for metric in RATIO_LABELS}


def published_ratio(value: float | None) -> float | None:
    """Ratio arrondi pour un rapport ; les calculs, eux, partent des valeurs entières des indicateurs."""
    return None if value is None else round(value, 6)


def ratio_summary(ratios: list[float], seed: int) -> dict:
    """Médiane de ratios appariés, dans l'ordre de leurs paires, et son intervalle bootstrap
    (describe_statistics). Médiane ordinaire, et non basse : sur dix paires, la basse garderait toujours le plus
    favorable des deux ratios centraux. Une seule paire ne dit rien de la dispersion : aucun intervalle. Sous
    DECISION_PAIRS paires, le résultat est incertain, avec sa raison."""
    count, low, high = len(ratios), None, None
    if count > 1:
        draw = random.Random(seed).random  # seule suite que Python garantit d'une version à l'autre
        medians = sorted(statistics.median([ratios[int(draw() * count)] for _ in range(count)])
                         for _ in range(BOOTSTRAP_RESAMPLES))
        tail = (100 - BOOTSTRAP_CONFIDENCE) * 5  # moitié du complément, en millièmes
        low, high = nearest_rank(medians, tail), nearest_rank(medians, 1000 - tail)
    uncertain = count < DECISION_PAIRS
    return {"pairs": count, "median": published_ratio(statistics.median(ratios) if ratios else None),
            "low": published_ratio(low), "high": published_ratio(high), "uncertain": uncertain,
            "reason": (f"{count} paire(s) valide(s), moins que les {DECISION_PAIRS} d'une comparaison de décision"
                       if uncertain else None)}


def summarize_ratios(pairs: Mapping[int, Mapping[str, float | None]], seed: int) -> dict:
    """Résumé (ratio_summary) de chaque mesure sur les paires qui en portent le ratio (rang → indicator_ratios) ;
    missing nomme les autres. Chaque mesure tire sa propre suite de la graine : en ajouter une ne change pas
    l'intervalle des autres."""
    return {metric: {**ratio_summary([ratios[metric] for ratios in pairs.values() if ratios[metric] is not None], seed),
                     "missing": [index for index, ratios in pairs.items() if ratios[metric] is None]}
            for metric in RATIO_LABELS}


def ratios_text(summaries: Mapping[str, dict]) -> str:
    """Ratios d'une série pour son bilan : médiane et intervalle de chaque mesure, puis celles dont le résultat est
    incertain, avec la raison."""
    parts, doubts = [], collections.defaultdict(list)
    for metric, label in RATIO_LABELS.items():
        summary = summaries[metric]
        text = f"{label} : aucun ratio" if summary["median"] is None else f"{label} {summary['median']:.3f}"
        parts.append(text if summary["low"] is None else f"{text} [{summary['low']:.3f} ; {summary['high']:.3f}]")
        if summary["uncertain"]:
            doubts[summary["reason"]].append(label)
    return ", ".join(parts) + "".join(f" ; {' et '.join(labels)}, résultat incertain : {reason}"
                                      for reason, labels in doubts.items())


def endurance_pair(out: pathlib.Path, index: int, order: list[str], reports: Mapping[str, dict],
                   entries: Mapping[str, dict], scenario: str, warmup: int) -> dict:
    """Une répétition : ses deux runs (run_entry), leur identité (witness_identity) et, si la paire est
    comparable seulement, les durées de leurs unités, leurs indicateurs (ceux de leur rapport), leurs ratios
    doctrust / SQLx (indicator_ratios) et leurs fenêtres d'endurance (endurance_windows)."""

    def events(driver: str) -> Iterable[dict]:
        trace = entries[driver]["trace"]
        return read_trace(out / trace) if trace is not None else ()

    identity = witness_identity(events("doctrust"), events("sqlx"), environment_secrets(os.environ))
    reason = pair_reason(reports, identity)
    return {
        "index": index,
        "order": order,
        "status": "comparable" if reason is None else "not_comparable",
        "reason": reason,
        "runs": {driver: entries[driver] for driver in LOAD_DRIVERS},
        "identity": {name: identity[name] for name in ("identical", "diverging", "first_diff", "digest")},
        "units": ({driver: run_units(events(driver), scenario, warmup) for driver in LOAD_DRIVERS}
                  if reason is None else None),
        "indicators": ({driver: reports[driver].get("indicators") for driver in LOAD_DRIVERS}
                       if reason is None else None),
        "ratios": ({metric: published_ratio(ratio) for metric, ratio in
                    indicator_ratios(reports["doctrust"]["indicators"], reports["sqlx"]["indicators"]).items()}
                   if reason is None else None),
        "windows": ({driver: endurance_windows(events(driver), scenario, warmup) for driver in LOAD_DRIVERS}
                    if reason is None else None),
    }


def measured_process(engine: str) -> dict:
    """Processus mesuré d'une série (§ X1.4 point 2) : doctrust-load seul, désigné par son PID ; SQLite y est
    embarqué, le serveur PostgreSQL non."""
    embedded = engine == "sqlite"
    return {"program": "doctrust-load",
            "pid": "celui du processus lancé, vérifié par l'événement engine de chaque run",
            "includes": ["client", "doctrust-dbal", "pilote", *(["SQLite embarqué"] if embedded else [])],
            "excludes": [] if embedded else ["serveur PostgreSQL"]}


def series_break(report: dict | None, code: int, program_sha256: str | None) -> tuple[str | None, int]:
    """Ce qui interrompt une série après un run, et le code rendu : un refus de load (2) ou un programme non
    lançable (3), un run sans rapport, un programme sorti en 2 ou 3 (charge refusée, base ou URL perdue : la
    suite ne vaudrait pas mieux), ou un binaire qui n'est plus celui du manifeste (reconstruit pendant la série).
    (None, 0) si la série continue."""
    if code in (EXIT_USAGE, EXIT_ENVIRONMENT):
        return f"load rend {code}", code
    if report is None:
        return "aucun rapport", EXIT_ENVIRONMENT
    program_code = (report.get("run") or {}).get("exit_code")
    if program_code in (EXIT_USAGE, EXIT_ENVIRONMENT):
        return f"le programme de charge sort en {program_code}", program_code
    if report.get("environment", {}).get("program_sha256") != program_sha256:
        return "le programme de charge n'est plus celui du manifeste (reconstruit pendant la série)", EXIT_ENVIRONMENT
    return None, EXIT_OK


def endurance(args: argparse.Namespace) -> int:
    """Rejoue un profil versionné en --runs répétitions appariées, doctrust et témoin SQLx dans l'ordre tiré de
    --seed, sur un build release (§ X1.4, points 1 et 4). Chaque run passe par load, dans runs/<ii>-<pilote>,
    et garde ses bruts. Une paire n'est comparable que si ses deux runs sont conformes et leurs traces
    identiques ; seule une paire comparable reporte les durées de ses unités, leurs indicateurs et leurs fenêtres
    d'endurance. Chaque run est observé (load
    --observe, § X1.4 point 2) : un système sans relevé mémoire rend 3 avant le manifeste. manifest.json consigne
    la série avant le premier run, fenêtres d'endurance (manifest_windows) et statistique (describe_statistics)
    comprises ; report.json, ses paires, puis les ratios doctrust / SQLx de celles qui sont comparables, résumés
    par leur médiane et son intervalle (summarize_ratios). Un résultat incertain est marqué, sans changer le code."""
    secrets = environment_secrets(os.environ)
    if any(contains_secret(arg, secrets) for arg in [args.program, *args.program_arg]):
        return fail("un DSN, mot de passe ou jeton ne passe jamais par l'argv : le fournir par "
                    "l'environnement (ORM_TEST_POSTGRES_URL)", EXIT_USAGE)
    low, high = ENDURANCE_RUNS
    if not low <= args.runs <= high:
        return fail(f"--runs : de {low} à {high} répétitions appariées, lu {args.runs}", EXIT_USAGE)
    if not math.isfinite(args.timeout) or args.timeout <= 0 or args.max_line_bytes <= 0:
        return fail("--timeout (fini) et --max-line-bytes sont strictement positifs", EXIT_USAGE)
    out = pathlib.Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        return fail(f"--out doit être absent ou vide : {out}", EXIT_USAGE)
    if memory_source() is None:
        return fail(observation_problem(), EXIT_ENVIRONMENT)
    try:
        profiles = load_profiles(args.profiles)
    except ProfileError as exc:
        return fail(str(exc), exc.code)
    if args.profile not in profiles["profiles"]:
        return fail(f"profil inconnu : {args.profile} ({args.profiles} : "
                    f"{', '.join(sorted(profiles['profiles']))})", EXIT_USAGE)
    if args.engine == "postgres" and not os.environ.get(DSN_ENV[0], "").strip():
        return fail(f"--engine postgres exige {DSN_ENV[0]} dans l'environnement "
                    "(sh tools/db/postgres-test.sh env, passé par --env-file)", EXIT_ENVIRONMENT)
    program = shutil.which(args.program)
    if program is None:
        return fail(f"programme de charge introuvable ou non exécutable : {args.program}", EXIT_ENVIRONMENT)
    if not POSIX and pathlib.Path(program).suffix.lower() in (".bat", ".cmd"):
        return fail("un script .bat ou .cmd passe par cmd.exe, qui réinterprète les arguments : "
                    "lancer l'exécutable directement", EXIT_USAGE)
    transport = describe_transport(args.engine, secrets)
    if transport is None:
        return fail(f"{DSN_ENV[0]} ne se décrit pas sans risque dans le manifeste : URL illisible, ou « / », « ? », "
                    "« # » non encodés dans l'utilisateur ou le mot de passe (les écrire en %2F, %3F, %23)",
                    EXIT_ENVIRONMENT)
    try:
        build = program_build([program, *args.program_arg], secrets)
    except LaunchError as exc:
        return fail(str(exc), EXIT_ENVIRONMENT)
    if build["profile"] != "release":
        return fail(f"les mesures exigent un build --release --locked : {args.program} est un build "
                    f"{build['profile']} (cargo build --release --locked -p doctrust-load)", EXIT_ENVIRONMENT)

    profile = profiles["profiles"][args.profile]
    scenario, parameters = profile["scenario"], profile["parameters"]
    warmup = warmup_count(scenario, parameters)
    order = endurance_order(args.runs, args.seed)
    environment = describe_environment(program)
    canonical = json.dumps(profile, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    manifest = {
        "schema_version": ENDURANCE_REPORT_VERSION,
        "command": "endurance",
        "event_format": FORMAT_VERSION,
        "profile": {"name": args.profile, "file": str(args.profiles), "version": profiles["version"],
                    "scenario": scenario, "parameters": parameters, "description": profile["description"],
                    "sha256": hashlib.sha256(canonical.encode("utf-8")).hexdigest()},
        "engine": args.engine,
        "build": {"program": [args.program, *args.program_arg], "sha256": environment["program_sha256"], **build},
        "seed": args.seed,
        "runs": args.runs,
        "order": order,
        "warmup": {"unit": UNIT_SCOPES[scenario], "count": warmup},
        "schema": LOAD_SCHEMAS[scenario],
        "transport": transport,
        "settings": ENGINE_SETTINGS[args.engine],
        "pool": {"size": parameters["concurrency"] if scenario in WORKER_SCENARIOS else 1,
                 "acquire_timeout_s": ACQUIRE_TIMEOUT_S, "doctrust": POOL_DOCTRUST, "witness": POOL_WITNESS},
        "process": measured_process(args.engine),
        "memory": {"launcher": {"source": memory_source(), "interval_s": SAMPLE_INTERVAL_S,
                                "max_gap_ms": MAX_SAMPLE_GAP_MS},
                   "program": {"event": "sample", "after": OBSERVED_AFTER[scenario], "source": program_source()}},
        "windows": manifest_windows(scenario, parameters, warmup),
        "statistics": describe_statistics("doctrust / sqlx, paire par paire", args.seed),
        "environment": environment,
        "timeout_s": args.timeout,
        "max_line_bytes": args.max_line_bytes,
    }
    out.mkdir(parents=True, exist_ok=True)
    (out / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    pairs: list[dict] = []
    aborted, abort_code = None, EXIT_OK
    case_id = LOAD_CASES[scenario]
    for index, drivers in enumerate(order, start=1):
        reports, entries = {}, {}
        for driver in drivers:
            folder = out / "runs" / f"{index:02d}-{driver}"
            code = load(argparse.Namespace(**vars(profile_arguments(profile)), engine=args.engine, driver=driver,
                                           out=str(folder), program=args.program, program_arg=args.program_arg,
                                           timeout=args.timeout, max_line_bytes=args.max_line_bytes,
                                           observe=True))
            path = folder / "report.json"
            report = json.loads(path.read_text(encoding="utf-8")) if path.exists() else None
            entries[driver] = run_entry(out, folder, case_id, report, code)
            aborted, abort_code = series_break(report, code, environment["program_sha256"])
            if aborted is not None:
                aborted = f"répétition {index}, {driver} : {aborted}"
                break
            reports[driver] = report
        if aborted is not None:
            # La paire interrompue garde ses runs déjà faits : leurs bruts restent dans runs/.
            pairs.append({"index": index, "order": drivers, "status": "aborted", "reason": aborted,
                          "runs": entries, "identity": None, "units": None, "indicators": None, "ratios": None,
                          "windows": None})
            break
        pairs.append(endurance_pair(out, index, drivers, reports, entries, scenario, warmup))

    comparable = sum(pair["status"] == "comparable" for pair in pairs)
    status = "aborted" if aborted is not None else "complete" if comparable == args.runs else "incomplete"
    ratios = summarize_ratios({pair["index"]: indicator_ratios(pair["indicators"]["doctrust"],
                                                               pair["indicators"]["sqlx"])
                               for pair in pairs if pair["status"] == "comparable"}, args.seed)
    report = {
        "schema_version": ENDURANCE_REPORT_VERSION,
        "command": "endurance",
        "event_format": FORMAT_VERSION,
        "profile": args.profile,
        "engine": args.engine,
        "seed": args.seed,
        "runs": args.runs,
        "manifest": "manifest.json",
        "status": status,
        "aborted": aborted,
        "comparable_pairs": comparable,
        "ratios": ratios,
        "pairs": pairs,
    }
    report_path = out / "report.json"
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"ratios     doctrust / sqlx : {ratios_text(ratios)}")
    print(f"{status:<10} endurance {args.profile} {args.engine} : {comparable}/{args.runs} paires comparables"
          + (f" ; interrompue : {aborted}" if aborted else "") + f" ; rapport : {report_path}")
    if aborted is not None:
        return abort_code
    return EXIT_OK if status == "complete" else EXIT_ABNORMAL


# --- comparaison de deux séries d'endurance (docs/reference-php-et-memoire.md § X1.4, point 4) ---

class SeriesError(Exception):
    """Série d'endurance absente, illisible ou mal formée (code 3)."""


def read_series(folder: pathlib.Path, secrets: list[str]) -> tuple[dict, dict]:
    """Manifeste et rapport d'une série d'endurance, en JSON strict et vérifiés (series_problem). Aucun autre
    fichier de la série n'est ouvert, aucun chemin qu'ils contiennent n'est suivi."""
    documents = []
    for name in ("manifest.json", "report.json"):
        path = folder / name
        try:
            document = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=reject_duplicates,
                                  parse_constant=reject_constant)
            # « \ud800 » est du JSON valide, que le rapport ne pourrait pas recopier en UTF-8 : UnicodeEncodeError.
            json.dumps(document, ensure_ascii=False).encode("utf-8")
            documents.append(document)
        except RecursionError:
            raise SeriesError(f"{path} illisible : imbrication trop profonde") from None
        except (OSError, ValueError, TraceError) as exc:  # ValueError : UTF-8, JSON, entier de plus de 4 300 chiffres
            raise SeriesError(f"{path} illisible : {bound(str(exc), secrets)}") from None
    problem = series_problem(*documents)
    if problem is not None:
        raise SeriesError(f"série {folder} : {bound(problem, secrets)}")
    return documents[0], documents[1]


def series_problem(manifest: Any, report: Any) -> str | None:
    """Premier défaut qui empêche de lire une série d'endurance, ou None : documents d'une autre commande, d'une
    autre version ou de deux séries différentes, champ mal formé, paire comparable sans indicateurs ou sans
    l'empreinte de ses sorties."""
    for name, document in (("manifest.json", manifest), ("report.json", report)):
        if not isinstance(document, dict) or document.get("command") != "endurance":
            return f"{name} n'est pas celui d'une série endurance"
        versions = document.get("schema_version"), document.get("event_format")
        if not all(map(is_int, versions)) or versions != (ENDURANCE_REPORT_VERSION, FORMAT_VERSION):
            return f"{name} : schema_version {ENDURANCE_REPORT_VERSION} et event_format {FORMAT_VERSION} attendus"
    profile, build = manifest.get("profile"), manifest.get("build")
    if not isinstance(profile, dict) or not isinstance(profile.get("name"), str):
        return "manifest.json : profile, un nom attendu"
    problem = profile_problem({"scenario": profile.get("scenario"), "parameters": profile.get("parameters"),
                               "description": ""})
    if problem is not None:
        return f"manifest.json : profile, {problem}"
    if manifest.get("engine") not in ENGINES:
        return f"manifest.json : engine, {' ou '.join(ENGINES)} attendu"
    seed, runs, order = manifest.get("seed"), manifest.get("runs"), manifest.get("order")
    low, high = ENDURANCE_RUNS
    if not is_int(seed) or not is_int(runs) or not low <= runs <= high:
        return f"manifest.json : seed, un entier, et runs, de {low} à {high}, attendus"
    turns = [list(LOAD_DRIVERS), list(reversed(LOAD_DRIVERS))]
    if not isinstance(order, list) or len(order) != runs or any(turn not in turns for turn in order):
        return "manifest.json : order, un passage des deux pilotes par répétition attendu"
    warmup, schema = manifest.get("warmup"), manifest.get("schema")
    if not isinstance(warmup, dict) or not warmup or not isinstance(schema, list) or not schema:
        return "manifest.json : warmup, une table, et schema, une liste, attendus"
    sha256 = build.get("sha256") if isinstance(build, dict) else ""
    if (not isinstance(build, dict) or not isinstance(build.get("version"), str)
            or sha256 is not None and not (isinstance(sha256, str) and SHA256.fullmatch(sha256))):
        return "manifest.json : build, version et sha256 attendus"
    if [report.get(name) for name in ("profile", "engine", "seed", "runs")] != [profile["name"], manifest["engine"],
                                                                               seed, runs]:
        return "manifest.json et report.json ne décrivent pas la même série"
    pairs = report.get("pairs")
    if (not isinstance(pairs, list) or not all(isinstance(pair, dict) for pair in pairs) or len(pairs) > runs
            or [pair.get("index") for pair in pairs] != list(range(1, len(pairs) + 1))):
        return "report.json : pairs, une paire par répétition, numérotées dès 1, attendue"
    for pair in pairs:
        where = f"report.json : pairs, répétition {pair['index']}"
        if pair.get("status") in ("not_comparable", "aborted") and isinstance(pair.get("reason"), str):
            continue
        if pair.get("status") != "comparable":
            return f"{where} : statut inconnu, ou sans raison"
        identity, indicators = pair.get("identity"), pair.get("indicators")
        if (not isinstance(indicators, dict)
                or not all(isinstance(indicators.get(driver), dict) for driver in LOAD_DRIVERS)):
            return f"{where} : indicateurs des deux pilotes attendus"
        digest = identity.get("digest") if isinstance(identity, dict) else None
        if not isinstance(digest, str) or not SHA256.fullmatch(digest):
            return f"{where} : aucune empreinte des sorties, série produite avant X1.4.d, à rejouer"
    return None


def manifest_leaves(node: Any, path: str = "") -> Iterator[tuple[str, Any]]:
    """Valeurs d'un manifeste, par chemin pointé (settings.busy_timeout_s). Une table se parcourt ; une liste, ou une
    table qu'un champ de SERIES_FIELDS compare en entier, est une seule valeur."""
    if isinstance(node, dict) and path not in SERIES_FIELDS:
        for name, value in node.items():
            yield from manifest_leaves(value, f"{path}.{name}" if path else name)
    else:
        yield path, node


def manifest_changes(baseline: dict, candidate: dict) -> dict[str, tuple[Any, Any]]:
    """Champs qui diffèrent entre deux manifestes, avec leurs deux valeurs, MISSING pour un champ absent."""
    left, right = dict(manifest_leaves(baseline)), dict(manifest_leaves(candidate))
    changes = {}
    for path in dict.fromkeys([*left, *right]):
        ours, theirs = left.get(path, MISSING), right.get(path, MISSING)
        if ours is MISSING or theirs is MISSING or not canonical_equal(ours, theirs):
            changes[path] = ours, theirs
    return changes


def discard_reason(baseline: dict | None, candidate: dict | None, secrets: list[str]) -> str | None:
    """Pourquoi une répétition n'entre pas dans la comparaison, ou None : absente ou non comparable dans l'une des
    séries, ou de sorties différentes d'une série à l'autre. Un ratio n'est calculé que sur des tailles de
    résultat et un état SQL identiques."""
    for role, pair in (("référence", baseline), ("candidate", candidate)):
        if pair is None:
            return f"{role} : répétition absente, série interrompue"
        if pair["status"] != "comparable":
            return f"{role} : {bound(pair['reason'], secrets)}"
    ours, theirs = baseline["identity"]["digest"], candidate["identity"]["digest"]
    if ours != theirs:
        return f"sorties différentes d'une série à l'autre : empreintes {ours[:12]} et {theirs[:12]}"
    return None


def compare(args: argparse.Namespace) -> int:
    """Confronte deux séries d'endurance (§ X1.4 point 4) : pour chaque pilote, les ratios candidate / référence de
    pic RSS et de p95, appariés par répétition, avec la statistique d'endurance (summarize_ratios) et la graine des
    deux séries. Le ratio de doctrust est le résultat ; celui du témoin, qui ne passe pas par doctrust, dit ce qui
    vient d'ailleurs (machine, SQLx, programme de charge). Deux séries dont un champ de SERIES_FIELDS diffère sont
    refusées (2) ; les autres différences de leurs manifestes sont listées. Une répétition que l'une des séries ne
    tient pas pour comparable, ou dont les sorties diffèrent (discard_reason), est écartée : le code vaut alors 1."""
    secrets = environment_secrets(os.environ)

    def refuse(message: str, code: int) -> int:
        return fail(redact(message, secrets), code)

    def excerpt(path: str, value: Any) -> str | None:
        """Valeur d'un champ de manifeste, None s'il est absent. Rien, dans la valeur seule, ne trahit le secret d'un
        champ comme settings.db_password : son chemin suffit à la masquer."""
        if value is MISSING:
            return None
        return "***" if SECRET_NAME.search(path) else bound(json.dumps(value, ensure_ascii=False), secrets)

    out = pathlib.Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        return refuse(f"--out doit être absent ou vide : {out}", EXIT_USAGE)
    if args.baseline.resolve() == args.candidate.resolve():
        return refuse(f"--baseline et --candidate désignent la même série : {args.baseline}", EXIT_USAGE)
    try:
        series = {role: read_series(getattr(args, role), secrets) for role in ("baseline", "candidate")}
        manifest = series["baseline"][0]
        changes = manifest_changes(manifest, series["candidate"][0])
    except SeriesError as exc:
        return refuse(str(exc), EXIT_ENVIRONMENT)
    except RecursionError:  # Python 3.13 lit des tables trop imbriquées pour que manifest_leaves les parcoure
        return refuse("manifest.json illisible dans l'une des séries : imbrication trop profonde", EXIT_ENVIRONMENT)

    refused = [f"{label} {excerpt(path, changes[path][0])} contre {excerpt(path, changes[path][1])}"
               for path, label in SERIES_FIELDS.items() if path in changes]
    if refused:
        return refuse(f"séries incompatibles (référence contre candidate) : {' ; '.join(refused)}", EXIT_USAGE)

    # Tout champ de SERIES_FIELDS vaut désormais pour les deux séries.
    runs, seed, name = manifest["runs"], manifest["seed"], bound(manifest["profile"]["name"], secrets)
    held = {role: {pair["index"]: pair for pair in report["pairs"]} for role, (_, report) in series.items()}
    pairs: list[dict] = []
    ratios: dict[str, dict[int, dict]] = {driver: {} for driver in LOAD_DRIVERS}
    for index in range(1, runs + 1):
        baseline, candidate = held["baseline"].get(index), held["candidate"].get(index)
        reason = discard_reason(baseline, candidate, secrets)
        if reason is None:
            for driver in LOAD_DRIVERS:
                ratios[driver][index] = indicator_ratios(candidate["indicators"][driver],
                                                         baseline["indicators"][driver])
        pairs.append({"index": index, "order": manifest["order"][index - 1],
                      "status": "used" if reason is None else "discarded", "reason": reason,
                      "ratios": ({driver: {metric: published_ratio(ratio)
                                           for metric, ratio in ratios[driver][index].items()}
                                  for driver in LOAD_DRIVERS} if reason is None else None)})
    used = sum(pair["status"] == "used" for pair in pairs)
    status = "complete" if used == runs else "incomplete"
    builds = [document["build"]["sha256"] for document, _ in series.values()]
    same_build = builds[0] is not None and builds[0] == builds[1]
    summaries = {driver: summarize_ratios(ratios[driver], seed) for driver in LOAD_DRIVERS}
    report = {
        "schema_version": COMPARE_REPORT_VERSION,
        "command": "compare",
        "event_format": FORMAT_VERSION,
        "profile": {"name": name, "scenario": manifest["profile"]["scenario"],
                    "parameters": manifest["profile"]["parameters"]},
        "engine": manifest["engine"],
        "seed": seed,
        "runs": runs,
        **{role: {"path": bound(str(getattr(args, role)), secrets),
                  "build": {"version": bound(document["build"]["version"], secrets),
                            "sha256": document["build"]["sha256"]},
                  "comparable_pairs": sum(pair["status"] == "comparable" for pair in held[role].values())}
           for role, (document, _) in series.items()},
        "same_build": same_build,
        # Le binaire est décrit ci-dessus.
        "differences": [{"path": bound(path, secrets), "baseline": excerpt(path, ours),
                         "candidate": excerpt(path, theirs)}
                        for path, (ours, theirs) in changes.items()
                        if not path.startswith("build.") and path != "environment.program_sha256"],
        "statistics": describe_statistics("candidate / référence, répétition par répétition, pour chaque pilote", seed),
        "status": status,
        "used_pairs": used,
        "ratios": summaries,
        "pairs": pairs,
    }
    out.mkdir(parents=True, exist_ok=True)
    report_path = out / "report.json"
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    for driver in LOAD_DRIVERS:
        print(f"{driver:<10} candidate / référence : {ratios_text(summaries[driver])}")
    print(f"{status:<10} compare {name} {manifest['engine']} : {used}/{runs} répétitions utilisées"
          + (" ; même binaire (A/A), l'écart mesure le bruit de la machine" if same_build else "")
          + f" ; rapport : {redact(str(report_path), secrets)}")
    return EXIT_OK if status == "complete" else EXIT_ABNORMAL


def add_load_arguments(charge: argparse.ArgumentParser) -> None:
    """Options d'une charge, communes à load et à witness."""
    charge.add_argument("--engine", required=True, choices=ENGINES)
    charge.add_argument("--scenario", required=True, choices=sorted(LOAD_CASES))
    charge.add_argument("--rows", type=int, help="writes, growth : nombre d'entrées (identifiants 1 à n)")
    charge.add_argument("--batch-size", type=int, help="writes, growth : entrées par paquet, une transaction chacun")
    charge.add_argument("--payload", type=int,
                        help=f"growth : octets de charge utile par entrée, de 1 à {PAYLOAD_MAX}")
    charge.add_argument("--incomplete-batch", type=int,
                        help="writes : indice (dès 0) du paquet qui reçoit la faute injectée et doit être annulé")
    charge.add_argument("--roots", type=int, help="reads : nombre de racines (identifiants 1 à n)")
    charge.add_argument("--fanout", type=int, help="reads : enfants par racine")
    charge.add_argument("--chunk", type=int, help="reads : racines par paquet de l'export incrémental")
    charge.add_argument("--mode", choices=READ_MODES,
                        help="reads : stream (défaut), ou buffered, témoin diagnostique à résultats complets")
    charge.add_argument("--requests", type=int, help="worker, slow-consumer : nombre de lots")
    charge.add_argument("--concurrency", type=int,
                        help=f"worker, slow-consumer : lots simultanés et taille du pool, au plus "
                             f"{WORKER_CONCURRENCY_MAX}")
    charge.add_argument("--rate", type=int, help="worker, slow-consumer : lots lancés par seconde (débit fixé)")
    charge.add_argument("--keys", type=int, help="worker, slow-consumer : clés de slot, au moins 2")
    charge.add_argument("--corpus", type=int,
                        help=f"worker, slow-consumer : lignes du corpus lu, au moins {WORKER_SLICE}")
    charge.add_argument("--consumer-delay-us", type=int,
                        help="slow-consumer : attente par ligne lue, en microsecondes")
    charge.add_argument("--out", required=True, help="dossier de sortie, absent ou vide")
    charge.add_argument("--program", default=LOAD_PROGRAM,
                        help=f"exécutable du programme de charge (défaut : {LOAD_PROGRAM})")
    charge.add_argument("--program-arg", action="append", default=[],
                        help="argument fixe placé avant le protocole (répétable ; --program-arg=-x)")
    charge.add_argument("--timeout", type=float, default=LOAD_TIMEOUT_S,
                        help="délai de la charge, en secondes (de chaque run sous witness)")
    charge.add_argument("--max-line-bytes", type=int, default=DEFAULT_MAX_LINE_BYTES,
                        help="taille maximale d'une ligne d'événement")
    charge.add_argument("--observe", action="store_true",
                        help="relève la mémoire du programme : série du lanceur sur son PID au moins chaque seconde, "
                             "et un échantillon du programme après chaque unité (Linux et Windows seulement)")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="run.py", description="Lanceur de conformité et de charges Doctrust "
                                                                "(X1.2, X1.3).")
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("contract", help="exécute les cas d'une couche sur un moteur")
    run.add_argument("--engine", required=True, choices=ENGINES)
    run.add_argument("--layer", required=True, choices=LAYERS)
    run.add_argument("--fixtures", required=True, type=pathlib.Path, help="racine du corpus (contracts/fixtures)")
    run.add_argument("--out", required=True, help="dossier de sortie, absent ou vide")
    run.add_argument("--program", default=DEFAULT_PROGRAM,
                     help=f"exécutable du programme sous test (défaut : {DEFAULT_PROGRAM})")
    run.add_argument("--program-arg", action="append", default=[],
                     help="argument fixe placé avant le protocole (répétable ; --program-arg=-x)")
    run.add_argument("--case", action="append", default=[], help="ID d'un cas à exécuter (répétable)")
    run.add_argument("--known-gaps", type=pathlib.Path,
                     help="liste versionnée des écarts connus admis (tools/bench/known-gaps.json)")
    run.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT_S, help="délai par cas, en secondes")
    run.add_argument("--max-line-bytes", type=int, default=DEFAULT_MAX_LINE_BYTES,
                     help="taille maximale d'une ligne d'événement")
    run.set_defaults(handler=contract)
    charge = commands.add_parser("load", help="exécute une charge et vérifie ce qu'elle observe (X1.3)")
    add_load_arguments(charge)
    charge.add_argument("--driver", choices=LOAD_DRIVERS, default=LOAD_DRIVERS[0],
                        help="doctrust (défaut), ou sqlx, le témoin pilote direct")
    charge.set_defaults(handler=load)
    pair = commands.add_parser("witness", help="exécute une charge sur doctrust puis sur le témoin SQLx, et ne la "
                                               "déclare comparable que si leurs sorties sont identiques (X1.3)")
    add_load_arguments(pair)
    pair.set_defaults(handler=witness)
    series = commands.add_parser("endurance", help="rejoue un profil versionné en répétitions appariées doctrust "
                                                   "et témoin SQLx, sur un build release (X1.4)")
    series.add_argument("--profile", required=True, help="nom du profil de charge (voir --profiles)")
    series.add_argument("--engine", required=True, choices=ENGINES)
    series.add_argument("--runs", type=int, default=ENDURANCE_DEFAULT_RUNS,
                        help=f"répétitions appariées, de {ENDURANCE_RUNS[0]} à {ENDURANCE_RUNS[1]} "
                             f"(défaut : {ENDURANCE_DEFAULT_RUNS})")
    series.add_argument("--seed", type=int, default=1, help="graine de l'ordre des pilotes (défaut : 1)")
    series.add_argument("--out", required=True, help="dossier de sortie, absent ou vide")
    series.add_argument("--profiles", type=pathlib.Path, default=PROFILES_PATH,
                        help="fichier de profils versionné (défaut : tools/bench/profiles.json)")
    series.add_argument("--program", default=LOAD_RELEASE_PROGRAM,
                        help=f"exécutable du programme de charge, build release (défaut : {LOAD_RELEASE_PROGRAM})")
    series.add_argument("--program-arg", action="append", default=[],
                        help="argument fixe placé avant le protocole (répétable ; --program-arg=-x)")
    series.add_argument("--timeout", type=float, default=LOAD_TIMEOUT_S, help="délai de chaque run, en secondes")
    series.add_argument("--max-line-bytes", type=int, default=DEFAULT_MAX_LINE_BYTES,
                        help="taille maximale d'une ligne d'événement")
    series.set_defaults(handler=endurance)
    duel = commands.add_parser("compare", help="confronte deux séries d'endurance compatibles : ratios candidate / "
                                               "référence, leur médiane et son intervalle bootstrap (X1.4)")
    duel.add_argument("--baseline", required=True, type=pathlib.Path, help="série de référence : le --out d'endurance")
    duel.add_argument("--candidate", required=True, type=pathlib.Path, help="série candidate : le --out d'endurance")
    duel.add_argument("--out", required=True, help="dossier de sortie, absent ou vide")
    duel.set_defaults(handler=compare)
    return parser


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    try:
        args = build_parser().parse_args(argv)
    except SystemExit as exc:
        return exc.code if isinstance(exc.code, int) else EXIT_USAGE
    try:
        return args.handler(args)
    except Exception as exc:  # noqa: BLE001 : un plantage ne doit pas se confondre avec le code 1
        return fail(f"erreur interne : {type(exc).__name__}: {exc}", EXIT_INTERNAL)


if __name__ == "__main__":
    sys.exit(main())
