#!/usr/bin/env python3
"""Faux programme sous test pour tools/bench/tests/test_run.py (docs/reference-php-et-memoire.md § X1.2).

    python tools/bench/tests/fake_program.py <scénario> [arguments…] --engine <e> --fixtures <dossier> --case <chemin>

Respecte le protocole d'appel du lanceur (tools/bench/README.md) et rejoue, selon le
scénario, une trace conforme ou une anomalie précise : ligne découpée, JSON ou UTF-8
invalide, événement inconnu, sortie partielle, processus tué, blocage, petit-enfant
qui garde les tubes, secret de l'environnement recopié, flot sur stderr, ou trace
complète mais divergente. Le corps complet concorde avec OPERATIONS de test_run.py.
Python standard uniquement.
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import time

OUT = sys.stdout.buffer
ERR = sys.stderr.buffer


def diag(text: str) -> None:
    """Diagnostic sur stderr en UTF-8, comme le vrai programme, quelle que soit la page de code (cp1252 sous Windows)."""
    ERR.write(text.encode("utf-8"))
    ERR.flush()


def case_id(argv: list[str]) -> str:
    path = argv[argv.index("--case") + 1]
    with open(path, encoding="utf-8") as handle:
        return str(json.load(handle)["id"])


def line(case: str, phase: str, event: str, data: dict, step: int | None = None) -> bytes:
    envelope: dict = {"v": 1, "case": case, "phase": phase}
    if step is not None:
        envelope["step"] = step
    envelope["event"] = event
    envelope["data"] = data
    return json.dumps(envelope, ensure_ascii=False).encode("utf-8")


def emit(raw: bytes, end: bytes = b"\n") -> None:
    OUT.write(raw + end)
    OUT.flush()


def start(case: str) -> bytes:
    return line(case, "setup", "lifecycle", {"status": "start"})


def finish(case: str) -> bytes:
    return line(case, "cleanup", "lifecycle", {"status": "end"})


def body(case: str, affected: int = 1) -> list[bytes]:
    return [
        line(case, "run", "tx_state", {"depth": 1}, 0),
        line(case, "run", "result", {"affected": affected}, 1),
        line(case, "run", "error", {"category": "constraint_violation", "phase": "commit",
                                    "constraint": "foreign_key", "sql_state": "23503",
                                    "transient": False}, 2),
        line(case, "run", "result", {"commit_outcome": "rolled_back"}, 2),
        line(case, "run", "db_state", {"state": {"ledger_entry": {"columns": ["id", "label"],
                                                                  "values": [[1, "é"]]}}}, 3),
    ]


def complete(case: str, end: bytes = b"\n", affected: int = 1) -> None:
    for raw in [start(case), *body(case, affected), finish(case)]:
        emit(raw, end)


def main(argv: list[str]) -> int:
    scenario = argv[1]
    case = case_id(argv)
    if scenario == "complete":
        complete(case)
    elif scenario == "crlf":
        complete(case, b"\r\n")
    elif scenario == "divergent":
        complete(case, affected=2)
    elif scenario == "split":
        emit(start(case))
        first, *rest = body(case)
        raw = first + b"\n"
        for piece in (raw[:7], raw[7:20], raw[20:]):
            OUT.write(piece)
            OUT.flush()
            time.sleep(0.1)
        for raw in [*rest, finish(case)]:
            emit(raw)
    elif scenario == "bad-json":
        emit(start(case))
        emit(b'{"v": 1, "case": ')
        emit(finish(case))
    elif scenario == "bad-utf8":
        emit(start(case))
        emit(b'{"v": 1, "case": "\xff\xfe"}')
        emit(finish(case))
    elif scenario == "unknown-event":
        emit(start(case))
        emit(line(case, "run", "telemetry", {"x": 1}, 0))
        emit(finish(case))
    elif scenario == "missing-data":
        emit(start(case))
        emit(line(case, "run", "error", {"phase": "commit"}, 0))
        emit(finish(case))
    elif scenario == "foreign-case":
        emit(start(case))
        emit(line("dbal.autre.cas", "run", "tx_state", {"depth": 0}, 0))
        emit(finish(case))
    elif scenario == "run-without-step":
        emit(start(case))
        emit(line(case, "run", "tx_state", {"depth": 0}))
        emit(finish(case))
    elif scenario == "after-end":
        emit(start(case))
        emit(finish(case))
        emit(line(case, "run", "tx_state", {"depth": 0}, 0))
    elif scenario == "truncated":
        emit(start(case))
        emit(body(case)[0], b"")
    elif scenario == "oversized":
        emit(start(case))
        emit(line(case, "run", "result", {"key": "x" * 4096}, 0))
        emit(finish(case))
    elif scenario == "partial":
        emit(start(case))
        emit(body(case)[0])
    elif scenario == "failed":
        complete(case)
        return 3
    elif scenario == "killed":
        emit(start(case))
        os.kill(os.getpid(), signal.SIGKILL)
    elif scenario == "hang":
        pid_file = os.environ.get("FAKE_PID_FILE")
        if pid_file:
            with open(pid_file, "w", encoding="utf-8") as handle:
                handle.write(str(os.getpid()))
        emit(start(case))
        time.sleep(60)
        emit(finish(case))
    elif scenario == "stderr-flood":
        diag("diagnostic " * 200_000)
        complete(case)
    elif scenario == "echo-args":
        # Les arguments reçus vont sur stderr : la trace reste celle qu'attend le cas.
        diag(json.dumps(argv[2:], ensure_ascii=False) + "\n")
        complete(case)
    elif scenario == "emit":
        # Émet tels quels les arguments placés avant le protocole, {case} remplacé ;
        # @deep, @huge : lignes trop grandes pour passer par l'argv sous Windows.
        for raw in argv[2:argv.index("--engine")]:
            if raw == "@deep":
                emit(b"[" * 100_000)
            elif raw == "@huge":
                emit(f'{{"v": 1, "case": "{case}", "phase": "run", "step": 0, "event": "result", '
                     f'"data": {{"affected": 1{"0" * 5000}}}}}'.encode("utf-8"))
            else:
                emit(raw.replace("{case}", case).encode("utf-8"))
    elif scenario == "slow":
        emit(start(case))
        time.sleep(2.5)
        for raw in [*body(case), finish(case)]:
            emit(raw)
    elif scenario == "hang-mid-line":
        emit(start(case))
        emit(body(case)[0][:20], b"")
        time.sleep(60)
    elif scenario == "close-stdout":
        complete(case)
        sys.stdout.close()
        os.close(1)
        time.sleep(60)
    elif scenario == "grandchild":
        # Le petit-enfant hérite des tubes ; le programme sort aussitôt.
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
        pid_file = os.environ.get("FAKE_PID_FILE")
        if pid_file:
            with open(pid_file, "w", encoding="utf-8") as handle:
                handle.write(str(child.pid))
        emit(start(case))
    elif scenario == "echo-env":
        dsn = os.environ.get("ORM_TEST_POSTGRES_URL", "")
        diag(f"connexion refusée : {dsn}\n")
        emit(start(case))
        emit(line(case, "run", "error", {"category": "connection_lost", "phase": "connect",
                                         "message": f"échec sur {dsn}"}, 0))
        emit(finish(case))
    else:
        diag(f"scénario inconnu : {scenario}\n")
        return 64
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
