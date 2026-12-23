#!/usr/bin/env python3
"""Faux programme de charge pour tools/bench/tests/test_load.py (docs/reference-php-et-memoire.md § X1.3).

    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario writes
        --rows <n> --batch-size <n> [--incomplete-batch <indice>]

Respecte le protocole de doctrust-load (crates/load/README.md) et rejoue la trace du
scénario writes, calculée ici sans le code du lanceur, ou une variante fautive :

- ok : trace conforme ;
- bad-digest : empreinte de l'état final fausse ;
- committed-incomplete : le paquet incomplet est annoncé validé, sans erreur ;
- no-state : l'état final manque ;
- extra-error : une erreur sur le premier paquet, qui reste validé ;
- late-step : un événement après l'état final ;
- bad-measure : une mesure de durée négative ;
- exit-1 : trace conforme, mais code de sortie 1 ;
- leak : la valeur de ORM_TEST_POSTGRES_URL recopiée sur stderr ;
- extra-events : des événements hors des types admis à leur étape (db_state en setup et au
  premier paquet, result à l'étape finale, error en cleanup) ;
- hang : la base créée, le programme se bloque après lifecycle start.

Comme doctrust-load, il crée sa base : sous sqlite, un fichier du dossier temporaire, et
sous postgres, l'annonce d'un schéma x13_<pid>_1 sur stderr. Il écrit aussi sur stderr,
en JSON, l'argv reçu (première ligne) puis TMPDIR, TMP et TEMP (deuxième ligne). Python
standard uniquement.
"""

from __future__ import annotations

import json
import os
import pathlib
import sys
import tempfile
import time

OUT = sys.stdout.buffer
ERR = sys.stderr.buffer
CODES = {"postgres": ("sql_state", "23505"), "sqlite": ("engine_code", "1555")}


def emit(phase: str, event: str, data: dict, step: int | None = None) -> None:
    envelope: dict = {"v": 1, "case": "load.writes", "phase": phase}
    if step is not None:
        envelope["step"] = step
    envelope["event"] = event
    envelope["data"] = data
    OUT.write(json.dumps(envelope).encode("utf-8") + b"\n")
    OUT.flush()


def fnv1a(value: int, data: bytes) -> int:
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return value


def main() -> int:
    variant, argv = sys.argv[1], sys.argv[2:]
    ERR.write(json.dumps(argv).encode("utf-8") + b"\n")
    ERR.write(json.dumps({name: os.environ.get(name) for name in ("TMPDIR", "TMP", "TEMP")}).encode("utf-8") + b"\n")
    ERR.flush()
    if variant == "leak":
        ERR.write(f"connexion {os.environ.get('ORM_TEST_POSTGRES_URL', '')}\n".encode("utf-8"))
        ERR.flush()
    options = dict(zip(argv[::2], argv[1::2]))
    engine = options["--engine"]
    rows, batch = int(options["--rows"]), int(options["--batch-size"])
    incomplete = int(options["--incomplete-batch"]) if "--incomplete-batch" in options else None
    batches = -(-rows // batch)

    base = pathlib.Path(tempfile.gettempdir()) / f"doctrust-load-{os.getpid()}-1.sqlite"
    if engine == "sqlite":
        base.write_bytes(b"")
        ERR.write(f"doctrust-load: base SQLite {base}\n".encode("utf-8"))
    else:
        ERR.write(f"doctrust-load: schéma PostgreSQL x13_{os.getpid()}_1\n".encode("utf-8"))
    ERR.flush()
    emit("setup", "lifecycle", {"status": "start"})
    if variant == "hang":
        time.sleep(60)
    if variant == "extra-events":
        emit("setup", "db_state", {"state": {}})
    kept = []
    for index in range(batches):
        first, last = index * batch + 1, min((index + 1) * batch, rows)
        if index == 0 and variant == "extra-events":
            emit("run", "db_state", {"state": {}}, index)
        if index == incomplete and variant != "committed-incomplete":
            field, code = CODES[engine]
            emit("run", "error", {"category": "constraint_violation", "phase": "execute",
                                  "transient": False, field: code, "constraint": "unique"}, index)
            emit("run", "result", {"commit_outcome": "rolled_back"}, index)
        else:
            if index == 0 and variant == "extra-error":
                emit("run", "error", {"category": "timeout", "phase": "execute"}, index)
            emit("run", "result", {"affected": last - first + 1, "commit_outcome": "committed"}, index)
            kept.extend(range(first, last + 1))
        elapsed = -1 if variant == "bad-measure" else 100 + index
        emit("run", "measure", {"scope": "batch", "elapsed_us": elapsed}, index)
    emit("run", "measure", {"scope": "run", "elapsed_us": 1000}, batches)
    digest = 0xCBF29CE484222325
    for key in kept:
        digest = fnv1a(digest, f"{key}\trecord-{key}\n".encode("utf-8"))
    if variant == "bad-digest":
        digest ^= 1
    if variant != "no-state":
        state = {"rows": len(kept), "min_id": kept[0] if kept else None, "max_id": kept[-1] if kept else None,
                 "digest": f"fnv1a64:{digest:016x}"}
        emit("run", "db_state", {"state": {"record": state}}, batches)
    if variant == "extra-events":
        emit("run", "result", {"commit_outcome": "committed"}, batches)
    if variant == "late-step":
        emit("run", "measure", {"scope": "run", "elapsed_us": 1}, batches + 1)
    if variant == "extra-events":
        emit("cleanup", "error", {"category": "driver", "phase": "execute", "transient": False})
    if engine == "sqlite":
        base.unlink()
    emit("cleanup", "lifecycle", {"status": "end"})
    return 1 if variant == "exit-1" else 0


if __name__ == "__main__":
    sys.exit(main())
