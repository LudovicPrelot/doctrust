#!/usr/bin/env python3
"""Faux programme de charge pour tools/bench/tests/test_load.py (docs/reference-php-et-memoire.md § X1.3).

    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario writes
        --rows <n> --batch-size <n> [--incomplete-batch <indice>]
    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario reads
        --roots <n> --fanout <n> --chunk <n> --mode <stream|buffered>
    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario worker
        --requests <n> --concurrency <n> --rate <n> --keys <n> --corpus <n>
    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario slow-consumer
        <options de worker> --consumer-delay-us <n>
    python tools/bench/tests/fake_load.py <variante> --engine <e> --scenario growth
        --rows <n> --batch-size <n> --payload <n>

Respecte le protocole de doctrust-load (crates/load/README.md) et rejoue la trace du
scénario, calculée ici sans le code du lanceur, ou une variante fautive :

- ok : trace conforme ;
- bad-digest : empreinte fausse (writes, growth, worker : état final ; reads : export) ;
- committed-incomplete (writes) : le paquet incomplet est annoncé validé, sans erreur ;
- no-state : writes, growth et worker, l'état final manque ; reads, la jointure manque ;
- bad-lot (worker) : le lot 25, abandonné, est annoncé lu en entier ;
- leased (worker) : le pool garde une session empruntée après la charge ;
- replaced (worker) : le pilote a ouvert une session de plus que le pool n'en garde ;
- malformed-lot, malformed-pool (worker) : un lot à l'issue inconnue, un pool sans peak ;
- extra-error : une erreur à la première étape, qui reste réussie ;
- late-step : un événement après l'étape finale ;
- bad-measure : une mesure de durée négative ;
- setup-measure : une mesure de lecture émise en setup, hors de toute étape ;
- literal-sql (reads) : une valeur écrite en clair dans le SQL relevé ;
- exit-1 : trace conforme, mais code de sortie 1 ;
- env-failure : aucune trace, code de sortie 3 (base impossible à créer) ;
- leak : la valeur de ORM_TEST_POSTGRES_URL recopiée sur stderr ;
- extra-events : des événements hors des types admis à leur étape (db_state en setup et à
  la première étape, result à l'étape finale, error en cleanup) ;
- hang : la base créée, le programme se bloque après lifecycle start ;
- swapped (worker) : au premier lot en faute, le lot est émis avant son erreur (trace
  conforme, ordre différent) ;
- sqlx-<variante> : <variante> sous --driver sqlx, ok sous doctrust (run.py witness) ;
- missing-sample (sous --observe) : l'unité de l'étape 1 n'a pas d'échantillon ;
- foreign-pid (sous --observe) : engine annonce un autre PID que le sien ;
- late-engine (sous --observe) : engine émis en setup, mais après une mesure de setup ;
- run-engine (sous --observe) : engine émis juste après lifecycle start, mais en phase run ;
- observed-always : engine et sample émis même sans --observe ;
- linger : trace conforme, puis 1,2 s d'attente avant lifecycle end ;
- heavy : trace conforme, 128 Mio écrits avant lifecycle start et gardés, puis 0,6 s
  d'attente avant lifecycle end (HEAVY_BYTES) ;
- high-peak (sous --observe) : le sample de l'étape 0 annonce un pic de 1 Tio (HIGH_PEAK),
  bien au-delà de celui que relève le lanceur ;
- list-outcome (writes) : le premier paquet annonce son issue dans une liste ;
- duplicate-measure, missing-measure, slow-first-row (worker) : le lot 51 mesuré deux fois,
  le lot 2 sans mesure, le lot 4 dont la première ligne arrive après la fin du lot.

Sous --observe (drapeau sans valeur, X1.4), il émet comme doctrust-load l'événement engine
après lifecycle start, avec son PID, puis un sample juste après la mesure qui clôt chaque
unité (paquet, lecture, ou retard d'un lot). Le sample de l'étape i vaut (sample_data) :
at_us 1 000 × (i + 1), rss_bytes 1 000 000 + 1 000 × i, peak_bytes 2 000 000 + 1 000 × i ;
pour un worker, in_flight i mod 3 et leased un de moins (au moins 0), pour les autres
scénarios, qui avancent une unité à la fois, 0 et 0. Sous --driver sqlx, ses RSS valent 7
octets de plus.

Comme doctrust-load (X1.4.c), une lecture émet avant sa durée le temps jusqu'à sa première
ligne (measure first_row) : 50 + i µs pour la lecture i de reads, 40 + i µs pour le lot i
du worker, après son événement lot.

    python tools/bench/tests/fake_load.py <variante> --version

répond comme doctrust-load --version (run.py endurance, X1.4) : « doctrust-load 0.0.0
(release) », ou « (debug) » sous la variante debug-build ; la variante no-version refuse
l'option comme un programme qui ne la connaît pas (code 2).

Sous --driver sqlx, ses durées valent 80 % de celles de doctrust : le témoin est le plus
rapide, et ses mesures diffèrent toujours de celles de doctrust.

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
CASE = {"writes": "load.writes", "reads": "load.reads", "worker": "load.worker",
        "slow-consumer": "load.slow-consumer", "growth": "load.growth"}
OFFSET = 0xCBF29CE484222325
HEAVY_BYTES = 128 << 20  # variante heavy : bien au-delà du RSS du lanceur
HIGH_PEAK = 1 << 40  # variante high-peak : pic annoncé par le dernier sample
case = ""
witness = False  # --driver sqlx : durées à 80 %
observed = False  # --observe, ou la variante observed-always
skipped_sample = None  # étape sans échantillon (missing-sample)
high_peak_step = None  # étape dont le sample annonce HIGH_PEAK (high-peak)
workers = False  # worker ou slow-consumer : des lots en vol et des connexions prêtées


def emit(phase: str, event: str, data: dict, step: int | None = None) -> None:
    envelope: dict = {"v": 1, "case": case, "phase": phase}
    if step is not None:
        envelope["step"] = step
    envelope["event"] = event
    if witness and event == "measure" and data["elapsed_us"] > 0:
        data = {**data, "elapsed_us": data["elapsed_us"] * 4 // 5}
    envelope["data"] = data
    OUT.write(json.dumps(envelope).encode("utf-8") + b"\n")
    OUT.flush()


def sample_data(step: int, sqlx: bool = False, worker: bool = False) -> dict:
    """Échantillon de fin d'unité de l'étape step, sous doctrust ou sous le témoin (sqlx), d'un worker ou non."""
    in_flight = step % 3 if worker else 0
    return {"at_us": 1000 * (step + 1), "rss_bytes": 1_000_000 + 1000 * step + (7 if sqlx else 0),
            "peak_bytes": 2_000_000 + 1000 * step, "in_flight": in_flight, "leased": max(in_flight - 1, 0)}


def sample(step: int) -> None:
    """Échantillon de fin d'unité, sous observation ; aucun à l'étape skipped_sample."""
    if observed and step != skipped_sample:
        data = sample_data(step, witness, workers)
        if step == high_peak_step:
            data["peak_bytes"] = HIGH_PEAK
        emit("run", "sample", data, step)


def fnv1a(value: int, data: bytes) -> int:
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return value


def writes(variant: str, engine: str, options: dict) -> int:
    """Étapes du scénario writes, ou growth avec --payload ; rend l'indice de l'étape finale."""
    rows, batch = int(options["--rows"]), int(options["--batch-size"])
    incomplete = int(options["--incomplete-batch"]) if "--incomplete-batch" in options else None
    payload = int(options["--payload"]) if "--payload" in options else None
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
            outcome = ["committed"] if index == 0 and variant == "list-outcome" else "committed"
            emit("run", "result", {"affected": last - first + 1, "commit_outcome": outcome}, index)
            kept.extend(range(first, last + 1))
        elapsed = -1 if variant == "bad-measure" else 100 + index
        emit("run", "measure", {"scope": "batch", "elapsed_us": elapsed}, index)
        sample(index)
    emit("run", "measure", {"scope": "run", "elapsed_us": 1000}, batches)
    digest = OFFSET
    for key in kept:
        # growth : record-<id>; répété jusqu'à payload caractères.
        label = f"record-{key}" if payload is None else "".join(
            f"record-{key};"[i % len(f"record-{key};")] for i in range(payload))
        digest = fnv1a(digest, f"{key}\t{label}\n".encode("utf-8"))
    if variant == "bad-digest":
        digest ^= 1
    if variant != "no-state":
        state = {"rows": len(kept), "min_id": kept[0] if kept else None, "max_id": kept[-1] if kept else None,
                 "digest": f"fnv1a64:{digest:016x}"}
        emit("run", "db_state", {"state": {"record" if payload is None else "growth": state}}, batches)
    return batches


def worker(variant: str, engine: str, options: dict, faults: bool) -> int:
    """Étapes des scénarios worker (faults) et slow-consumer ; rend l'indice de l'étape finale."""
    requests, concurrency = int(options["--requests"]), int(options["--concurrency"])
    keys, corpus = int(options["--keys"]), int(options["--corpus"])
    hits = [0] * keys
    for n in range(1, requests + 1):
        index = n - 1
        first = index % keys + 1
        second = (index * 7 + 3) % keys + 1
        if second == first:
            second = first % keys + 1
        violation, abandon = faults and n % 20 == 0, faults and n % 25 == 0
        start = (index * 37) % (corpus - 63)
        rows = 5 if abandon else 64
        digest = OFFSET
        for key in range(start + 1, start + rows + 1):
            digest = fnv1a(digest, f"{key}\titem-{key}\n".encode("utf-8"))
        if index == 0 and variant == "extra-events":
            emit("run", "db_state", {"state": {}}, index)
        if index == 0 and variant == "extra-error":
            emit("run", "error", {"category": "timeout", "phase": "execute"}, index)
        error = None
        if violation:
            field, code = CODES[engine]
            error = {"category": "constraint_violation", "phase": "execute", "transient": False, field: code,
                     "constraint": "unique"}
        else:
            hits[first - 1] += 1
            hits[second - 1] += 1
        lot = {"write": "rolled_back" if violation else "committed",
               "read": "abandoned" if abandon else "complete", "rows": rows,
               "digest": f"fnv1a64:{digest:016x}", "recovered": int(violation) + int(abandon)}
        if n == 25 and variant == "bad-lot":
            lot["read"] = "complete"
        swapped = variant == "swapped" and n == 20
        if error is not None and not swapped:
            emit("run", "error", error, index)
        if index == 0 and variant == "malformed-lot":
            lot["write"] = "maybe"
        emit("run", "lot", lot, index)
        if error is not None and swapped:
            emit("run", "error", error, index)
        first_row = 10_000 if variant == "slow-first-row" and index == 3 else 40 + index
        emit("run", "measure", {"scope": "first_row", "elapsed_us": first_row}, index)
        elapsed = -1 if variant == "bad-measure" else 100 + index
        for _ in range({"duplicate-measure": 2 if index == 50 else 1, "missing-measure": 0 if index == 1 else 1}
                       .get(variant, 1)):
            emit("run", "measure", {"scope": "lot", "elapsed_us": elapsed}, index)
        emit("run", "measure", {"scope": "lag", "elapsed_us": index % 3}, index)
        sample(index)
    emit("run", "measure", {"scope": "run", "elapsed_us": 1000}, requests)
    pool = {"size": concurrency, "open": concurrency, "idle": concurrency, "peak": concurrency, "opened": concurrency}
    if variant == "leased":
        pool["idle"] -= 1
    if variant == "replaced":
        pool["opened"] += 1
    if variant == "malformed-pool":
        del pool["peak"]
    emit("run", "pool", pool, requests)
    digest = OFFSET
    for key, count in enumerate(hits, start=1):
        digest = fnv1a(digest, f"{key}\t{count}\n".encode("utf-8"))
    if variant == "bad-digest":
        digest ^= 1
    if variant != "no-state":
        state = {"rows": keys, "hits": sum(hits), "digest": f"fnv1a64:{digest:016x}"}
        emit("run", "db_state", {"state": {"slot": state}}, requests)
    return requests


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
        emit("run", "measure", {"scope": "first_row", "elapsed_us": 50 + index}, index)
        elapsed = -1 if variant == "bad-measure" else 100 + index
        emit("run", "measure", {"scope": "query", "elapsed_us": elapsed}, index)
        sample(index)
    emit("run", "measure", {"scope": "run", "elapsed_us": 1000}, len(steps))
    return len(steps)


def main() -> int:
    global case, witness, observed, skipped_sample, high_peak_step, workers
    variant, argv = sys.argv[1], sys.argv[2:]
    if argv == ["--version"]:
        if variant == "no-version":
            ERR.write(b"doctrust-load: argument inconnu : --version\n")
            return 2
        OUT.write(f"doctrust-load 0.0.0 ({'debug' if variant == 'debug-build' else 'release'})\n".encode("utf-8"))
        return 0
    ERR.write(json.dumps(argv).encode("utf-8") + b"\n")
    ERR.write(json.dumps({name: os.environ.get(name) for name in ("TMPDIR", "TMP", "TEMP")}).encode("utf-8") + b"\n")
    ERR.flush()
    if variant == "env-failure":
        ERR.write("doctrust-load: base impossible à créer\n".encode("utf-8"))
        return 3
    if variant == "leak":
        ERR.write(f"connexion {os.environ.get('ORM_TEST_POSTGRES_URL', '')}\n".encode("utf-8"))
        ERR.flush()
    observed = "--observe" in argv or variant == "observed-always"
    argv = [arg for arg in argv if arg != "--observe"]
    skipped_sample = 1 if variant == "missing-sample" else None
    high_peak_step = 0 if variant == "high-peak" else None
    options = dict(zip(argv[::2], argv[1::2]))
    engine, scenario = options["--engine"], options["--scenario"]
    witness = options.get("--driver", "doctrust") == "sqlx"
    if variant.startswith("sqlx-"):
        variant = variant[len("sqlx-"):] if witness else "ok"
    case = CASE[scenario]
    workers = scenario in ("worker", "slow-consumer")

    base = pathlib.Path(tempfile.gettempdir()) / f"doctrust-load-{os.getpid()}-1.sqlite"
    if engine == "sqlite":
        base.write_bytes(b"")
        ERR.write(f"doctrust-load: base SQLite {base}\n".encode("utf-8"))
    else:
        ERR.write(f"doctrust-load: schéma PostgreSQL x13_{os.getpid()}_1\n".encode("utf-8"))
    ERR.flush()
    # Écrits octet par octet, donc résidents, et gardés jusqu'à la fin.
    ballast = b"x" * HEAVY_BYTES if variant == "heavy" else b""
    emit("setup", "lifecycle", {"status": "start"})
    if observed:
        pid = os.getpid() + (1 if variant == "foreign-pid" else 0)
        source = "K32GetProcessMemoryInfo" if sys.platform == "win32" else "/proc/self/status"  # memory.rs
        if variant == "late-engine":
            emit("setup", "measure", {"scope": "query", "elapsed_us": 7})
        announce = {"pid": pid, "engine": engine, "embedded": engine == "sqlite", "source": source}
        if variant == "run-engine":
            emit("run", "engine", announce, 0)
        else:
            emit("setup", "engine", announce)
    if variant == "hang":
        time.sleep(60)
    if variant == "extra-events":
        emit("setup", "db_state", {"state": {}})
    if variant == "setup-measure":
        emit("setup", "measure", {"scope": "query", "elapsed_us": 7})
    if scenario in ("writes", "growth"):
        final = writes(variant, engine, options)
    elif scenario == "reads":
        final = reads(variant, engine, options)
    else:
        final = worker(variant, engine, options, scenario == "worker")
    if variant == "extra-events":
        emit("run", "result", {"commit_outcome": "committed"}, final)
    if variant == "late-step":
        emit("run", "measure", {"scope": "run", "elapsed_us": 1}, final + 1)
    if variant == "extra-events":
        emit("cleanup", "error", {"category": "driver", "phase": "execute", "transient": False})
    if engine == "sqlite":
        base.unlink()
    if variant == "linger":
        time.sleep(1.2)
    if variant == "heavy":
        time.sleep(0.6)
    emit("cleanup", "lifecycle", {"status": "end"})
    del ballast
    return 1 if variant == "exit-1" else 0


if __name__ == "__main__":
    sys.exit(main())
