#!/usr/bin/env python3
"""Lanceur de conformité Doctrust (docs/reference-php-et-memoire.md § X1.2).

    python -I tools/bench/run.py contract --engine <sqlite|postgres> --layer <dbal|orm>
        --fixtures <dossier> --out <dossier> --program <exécutable> [--program-arg=<arg>]...
        [--case <id>]... [--timeout <secondes>] [--max-line-bytes <octets>]
    python -I tools/bench/run.py endurance|compare ...   (X1.4 : pas encore disponibles)

`contract` lance le programme sous test une fois par cas de <fixtures>/<layer>/ prévu
pour le moteur, sans shell, dans son propre groupe de processus :

    <programme> [args…] --engine <moteur> --fixtures <dossier> --case <chemin du cas>

Il lit le JSONL de stdout ligne à ligne pendant l'exécution, valide chaque événement
(format v1, tools/bench/README.md) et met stderr de côté, secrets masqués. Une trace
n'est complète que si toutes ses lignes sont valides, si elle se termine par
`lifecycle end` et si le code de sortie vaut 0. Sinon, la première anomalie la classe :
invalid, truncated, oversized, timeout, killed, failed ou partial. Au délai, l'arbre
du programme est tué puis attendu.

Sorties dans --out (absent ou vide) : traces/<id>.jsonl (lignes valides),
stderr/<id>.log et report.json. La comparaison à l'attente du cas relève de X1.2.c :
le rapport porte "compared": false.

Code retour : 0 toutes les traces sont complètes, 1 au moins une trace anormale,
2 usage invalide, 3 environnement absent (programme ou fixtures), 4 commande non
disponible, 70 erreur interne du lanceur. Python standard uniquement.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import queue
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
from typing import IO, Any, Mapping
from urllib.parse import urlsplit

EXIT_OK = 0
EXIT_ABNORMAL = 1
EXIT_USAGE = 2
EXIT_ENVIRONMENT = 3
EXIT_UNAVAILABLE = 4
EXIT_INTERNAL = 70

FORMAT_VERSION = 1
REPORT_VERSION = 1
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
UNAVAILABLE = {
    "endurance": "endurance relève de X1.4 (mesures de ressources et d'endurance) : pas encore disponible",
    "compare": "compare relève de X1.4 (comparaison de séries) : pas encore disponible",
}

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


def is_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def environment_secrets(env: Mapping[str, str]) -> list[str]:
    """Valeurs à ne jamais recopier : variables au nom de secret, DSN et son mot de passe."""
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
    return sorted((value for value in values if len(value) >= 4), key=len, reverse=True)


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

    def __init__(self, case_id: str, secrets: list[str]) -> None:
        self.case_id = case_id
        self.secrets = secrets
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
        checker = DATA_CHECKS.get(kind) if isinstance(kind, str) else None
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


def spawn(argv: list[str]) -> subprocess.Popen:
    # Groupe ou session propre : l'arrêt forcé atteint aussi les descendants.
    isolation: dict[str, Any] = (
        {"start_new_session": True} if POSIX
        else {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}  # type: ignore[attr-defined]
    )
    try:
        return subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, **isolation)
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
    limit = args.max_line_bytes
    checker = TraceChecker(case_id, secrets)
    status: str | None = None
    problem: dict | None = None
    timed_out = False
    pipes_held = False
    line_no = 0
    stderr_bytes = [0]
    stderr_path = out / "stderr" / f"{case_id}.log"
    began = time.monotonic()
    proc = spawn(argv)
    readers: list[threading.Thread] = []
    try:
        with open(out / "traces" / f"{case_id}.jsonl", "wb") as trace, open(stderr_path, "wb") as err_log:
            items: queue.Queue = queue.Queue(maxsize=QUEUE_LINES)
            readers = [
                threading.Thread(target=pump_stdout, args=(proc.stdout, items, limit), daemon=True),
                threading.Thread(target=pump_stderr, args=(proc.stderr, err_log, stderr_bytes), daemon=True),
            ]
            for reader in readers:
                reader.start()
            deadline = began + args.timeout
            eof = False
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    if timed_out:
                        break  # un descendant hors d'atteinte garde stdout ouvert
                    timed_out = True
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
            status, problem = "timeout", {"line": cut, "reason": f"délai de {args.timeout:g} s dépassé : "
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
        "id": case_id,
        "file": rel,
        "trace": status,
        "events": checker.count,
        "exit_code": returncode if signal_no is None else None,
        "signal": signal_no,
        "timed_out": timed_out,
        "duration_ms": int((time.monotonic() - began) * 1000),
        "stderr_bytes": stderr_bytes[0],
        "problem": problem,
    }


def select_cases(fixtures: pathlib.Path, layer: str, engine: str) -> list[tuple[str, pathlib.Path, str]]:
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
        if engine in engines:
            selected.append((case_id, path, rel))
    return sorted(selected)


def fail(message: str, code: int) -> int:
    print(f"run.py: {message}", file=sys.stderr)
    return code


def write_report(out: pathlib.Path, args: argparse.Namespace, results: list[dict],
                 aborted: str | None) -> int:
    complete = sum(1 for result in results if result["trace"] == "complete")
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
        "aborted": aborted,
        "cases": results,
        "summary": {"cases": len(results), "complete": complete,
                    "abnormal": len(results) - complete, "compared": False},
    }
    (out / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n",
                                     encoding="utf-8")
    return complete


def contract(args: argparse.Namespace) -> int:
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
    if args.case:
        known = {case_id for case_id, _, _ in cases}
        missing = sorted(set(args.case) - known)
        if missing:
            return fail(f"cas absent de {args.layer}/ ou non prévu pour {args.engine} : {', '.join(missing)}",
                        EXIT_USAGE)
        cases = [entry for entry in cases if entry[0] in set(args.case)]
    if not cases:
        return fail(f"aucun cas {args.layer} prévu pour {args.engine}", EXIT_USAGE)

    (out / "traces").mkdir(parents=True, exist_ok=True)
    (out / "stderr").mkdir(exist_ok=True)
    results: list[dict] = []
    for case_id, path, rel in cases:
        try:
            result = run_case(case_id, path, rel, args, program, out, secrets)
        except LaunchError as exc:
            write_report(out, args, results, str(exc))
            return fail(str(exc), EXIT_ENVIRONMENT)
        results.append(result)
        print(f"{result['trace']:<10} {case_id} ({result['events']} événements)")
    complete = write_report(out, args, results, None)
    print(f"{complete}/{len(results)} traces complètes ; rapport : {out / 'report.json'}")
    return EXIT_OK if complete == len(results) else EXIT_ABNORMAL


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="run.py", description="Lanceur de conformité Doctrust (X1.2).")
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("contract", help="exécute les cas d'une couche sur un moteur")
    run.add_argument("--engine", required=True, choices=ENGINES)
    run.add_argument("--layer", required=True, choices=LAYERS)
    run.add_argument("--fixtures", required=True, type=pathlib.Path, help="racine du corpus (contracts/fixtures)")
    run.add_argument("--out", required=True, help="dossier de sortie, absent ou vide")
    run.add_argument("--program", required=True, help="exécutable du programme sous test")
    run.add_argument("--program-arg", action="append", default=[],
                     help="argument fixe placé avant le protocole (répétable ; --program-arg=-x)")
    run.add_argument("--case", action="append", default=[], help="ID d'un cas à exécuter (répétable)")
    run.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT_S, help="délai par cas, en secondes")
    run.add_argument("--max-line-bytes", type=int, default=DEFAULT_MAX_LINE_BYTES,
                     help="taille maximale d'une ligne d'événement")
    run.set_defaults(handler=contract)
    for name, message in UNAVAILABLE.items():
        commands.add_parser(name, help=message, add_help=False)
    return parser


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv and argv[0] in UNAVAILABLE:
        return fail(UNAVAILABLE[argv[0]], EXIT_UNAVAILABLE)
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
