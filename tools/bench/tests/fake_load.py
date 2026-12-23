#!/usr/bin/env python3
"""Faux programme de charge pour tools/bench/tests/test_load.py (docs/reference-php-et-memoire.md § X1.3).

    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario writes
        --rows <n> --batch-size <n> [--incomplete-batch <indice>]
    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario reads
        --roots <n> --fanout <n> --chunk <n> --mode <stream|buffered>

Respecte le protocole de doctrust-load (crates/load/README.md) et rejoue la trace du
scénario, calculée ici sans le code du lanceur, ou une variante fautive :

- ok : trace conforme ;
- bad-digest : empreinte fausse (writes : état final ; reads : export) ;
- committed-incomplete (writes) : le paquet incomplet est annoncé validé, sans erreur ;
- no-state : writes, l'état final manque ; reads, la jointure manque ;
- extra-error : une erreur à la première étape, qui reste réussie ;
- late-step : un événement après l'étape finale ;
- bad-measure : une mesure de durée négative ;
- setup-measure : une mesure de lecture émise en setup, hors de toute étape ;
- literal-sql (reads) : une valeur écrite en clair dans le SQL relevé ;
- exit-1 : trace conforme, mais code de sortie 1 ;
- leak : la valeur de ORM_TEST_POSTGRES_URL recopiée sur stderr ;
- extra-events : des événements hors des types admis à leur étape (db_state en setup et à
  la première étape, result à l'étape finale, error en cleanup) ;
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
CASE = {"writes": "load.writes", "reads": "load.reads"}
case = ""


def emit(phase: str, event: str, data: dict, step: int | None = None) -> None:
    envelope: dict = {"v": 1, "case": case, "phase": phase}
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


def writes(variant: str, engine: str, options: dict) -> int:
    """Étapes du scénario writes ; rend l'indice de l'étape finale."""
    rows, batch = int(options["--rows"]), int(options["--batch-size"])
    incomplete = int(options["--incomplete-batch"]) if "--incomplete-batch" in options else None
    batches = -(-rows // batch)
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
    return batches


def reads(variant: str, engine: str, options: dict) -> int:
    """Étapes du scénario reads ; rend l'indice de l'étape finale."""
    roots, fanout, chunk = int(options["--roots"]), int(options["--fanout"]), int(options["--chunk"])
    mode = options["--mode"]
    marks = ["$1", "$2"] if engine == "postgres" else ["?", "?"]
    if variant == "literal-sql":
        marks[1] = "100"
    keyset = f"SELECT id, label FROM root WHERE id > {marks[0]} ORDER BY id LIMIT {marks[1]}"
    join = ("SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c ON c.root_id = r.id "
            f"WHERE r.id > {marks[0]} AND r.id <= {marks[1]} ORDER BY r.id, c.id")
    start = max(roots - 100, 0) // 2 + 1
    page = list(range(start, min(start + 99, roots) + 1))
    # Export simulé paquet par paquet : il s'arrête au premier paquet incomplet.
    trips, done = 0, 0
    while True:
        trips += 1
        got = min(chunk, roots - done)
        done += got
        if got < chunk:
            break

    def summary(query: str, sql: str, round_trips: int, rows: list[tuple]) -> dict:
        digest, size = 0xCBF29CE484222325, 0
        for row in rows:
            digest = fnv1a(digest, ("\t".join(str(value) for value in row) + "\n").encode("utf-8"))
            size += sum(8 if isinstance(value, int) else len(value.encode("utf-8")) for value in row)
        if variant == "bad-digest" and query == "export":
            digest ^= 1
        return {"query": query, "mode": mode, "sql": [sql], "round_trips": round_trips, "rows": len(rows),
                "bytes": size, "digest": f"fnv1a64:{digest:016x}"}

    steps = [summary("page", keyset, 1, [(key, f"root-{key}") for key in page]),
             summary("export", keyset, trips, [(key, f"root-{key}") for key in range(1, roots + 1)]),
             summary("join", join, 1, [(key, f"root-{key}", child, f"child-{child}") for key in page
                                       for child in range((key - 1) * fanout + 1, key * fanout + 1)])]
    for index, read in enumerate(steps):
        if index == 0 and variant == "extra-events":
            emit("run", "db_state", {"state": {}}, index)
        if index == 0 and variant == "extra-error":
            emit("run", "error", {"category": "timeout", "phase": "fetch"}, index)
        if not (variant == "no-state" and read["query"] == "join"):
            emit("run", "read", read, index)
        elapsed = -1 if variant == "bad-measure" else 100 + index
        emit("run", "measure", {"scope": "query", "elapsed_us": elapsed}, index)
    emit("run", "measure", {"scope": "run", "elapsed_us": 1000}, len(steps))
    return len(steps)


def main() -> int:
    global case
    variant, argv = sys.argv[1], sys.argv[2:]
    ERR.write(json.dumps(argv).encode("utf-8") + b"\n")
    ERR.write(json.dumps({name: os.environ.get(name) for name in ("TMPDIR", "TMP", "TEMP")}).encode("utf-8") + b"\n")
    ERR.flush()
    if variant == "leak":
        ERR.write(f"connexion {os.environ.get('ORM_TEST_POSTGRES_URL', '')}\n".encode("utf-8"))
        ERR.flush()
    options = dict(zip(argv[::2], argv[1::2]))
    engine, scenario = options["--engine"], options["--scenario"]
    case = CASE[scenario]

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
    if variant == "setup-measure":
        emit("setup", "measure", {"scope": "query", "elapsed_us": 7})
    final = writes(variant, engine, options) if scenario == "writes" else reads(variant, engine, options)
    if variant == "extra-events":
        emit("run", "result", {"commit_outcome": "committed"}, final)
    if variant == "late-step":
        emit("run", "measure", {"scope": "run", "elapsed_us": 1}, final + 1)
    if variant == "extra-events":
        emit("cleanup", "error", {"category": "driver", "phase": "execute", "transient": False})
    if engine == "sqlite":
        base.unlink()
    emit("cleanup", "lifecycle", {"status": "end"})
    return 1 if variant == "exit-1" else 0


if __name__ == "__main__":
    sys.exit(main())
