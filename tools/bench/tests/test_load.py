"""Tests de la sous-commande load de tools/bench/run.py (docs/reference-php-et-memoire.md § X1.3).

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur).
Chaque test lance le lanceur en processus avec tools/bench/tests/fake_load.py comme
programme de charge, puis lit le code retour, report.json, la trace et stderr.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
FAKE = HERE / "fake_load.py"
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402

PG_URL = "postgres://doctrust@db:5432/test"  # URL synthétique, sans serveur derrière
SECRET_DSN = "postgres://doctrust:motdepasse-synthetique@db:5432/test"
DSN = run.DSN_ENV[0]


class LoadTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        self.out = self.tmp / "out"
        self.outs = 0
        hermetic.scrub_secrets(self)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fresh_out(self) -> None:
        """Donne au sous-test qui commence un --out neuf. Un sous-test en échec s'arrête avant sa fin : il ne
        doit pas laisser son --out rempli au suivant, qui serait refusé (code 2) sans rapport avec sa variante."""
        self.outs += 1
        self.out = self.tmp / f"out-{self.outs}"

    def launch(self, variant: str, *extra: str, engine: str = "sqlite", rows: int = 1203, batch: int = 500,
               incomplete: int | None = 1, pg_url: str | None = PG_URL,
               program: str | None = None, command: str = "load") -> tuple[int, str]:
        """Lance run.py load (ou command) en processus ; sous postgres, pg_url fixe ORM_TEST_POSTGRES_URL (None la
        retire)."""
        argv = [command, "--engine", engine, "--scenario", "writes", "--rows", str(rows),
                "--batch-size", str(batch), "--out", str(self.out), "--program", program or sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}"]
        if incomplete is not None:
            argv += ["--incomplete-batch", str(incomplete)]
        return self.invoke(argv + list(extra), pg_url)

    def launch_reads(self, variant: str, *extra: str, engine: str = "sqlite", roots: int = 250, fanout: int = 3,
                     chunk: int = 100, mode: str | None = None, pg_url: str | None = PG_URL,
                     command: str = "load") -> tuple[int, str]:
        """Lance run.py load --scenario reads en processus, comme launch."""
        argv = [command, "--engine", engine, "--scenario", "reads", "--roots", str(roots), "--fanout", str(fanout),
                "--chunk", str(chunk), "--out", str(self.out), "--program", sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}"]
        if mode is not None:
            argv += ["--mode", mode]
        return self.invoke(argv + list(extra), pg_url)

    def launch_worker(self, variant: str, *extra: str, scenario: str = "worker", engine: str = "sqlite",
                      requests: int = 100, concurrency: int = 4, rate: int = 1000, keys: int = 16, corpus: int = 200,
                      delay: int | None = None, pg_url: str | None = PG_URL,
                      command: str = "load") -> tuple[int, str]:
        """Lance run.py load --scenario worker (ou slow-consumer, avec delay) en processus, comme launch."""
        argv = [command, "--engine", engine, "--scenario", scenario, "--requests", str(requests),
                "--concurrency", str(concurrency), "--rate", str(rate), "--keys", str(keys), "--corpus", str(corpus),
                "--out", str(self.out), "--program", sys.executable, f"--program-arg={FAKE}",
                f"--program-arg={variant}"]
        if delay is not None:
            argv += ["--consumer-delay-us", str(delay)]
        return self.invoke(argv + list(extra), pg_url)

    def launch_growth(self, variant: str, *extra: str, rows: int = 30, batch: int = 7,
                      payload: int = 40, command: str = "load") -> tuple[int, str]:
        """Lance run.py load --scenario growth sous sqlite en processus, comme launch."""
        argv = [command, "--engine", "sqlite", "--scenario", "growth", "--rows", str(rows), "--batch-size", str(batch),
                "--payload", str(payload), "--out", str(self.out), "--program", sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}"]
        return self.invoke(argv + list(extra), PG_URL)

    def invoke(self, argv: list[str], pg_url: str | None) -> tuple[int, str]:
        err, out = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ), contextlib.redirect_stderr(err), contextlib.redirect_stdout(out):
            if pg_url is None:
                os.environ.pop(DSN, None)
            else:
                os.environ[DSN] = pg_url
            code = run.main(argv)
        self.stdout = out.getvalue()
        return code, err.getvalue()

    def report(self) -> dict:
        return json.loads((self.out / "report.json").read_text(encoding="utf-8"))

    def program_stderr(self, case: str = "load.writes") -> list[str]:
        return (self.out / "stderr" / f"{case}.log").read_text(encoding="utf-8").splitlines()

    def program_temp(self) -> pathlib.Path:
        """Dossier temporaire reçu par le programme : TMPDIR, TMP et TEMP le désignent tous trois."""
        names = json.loads(self.program_stderr()[1])
        self.assertEqual(len(set(names.values())), 1, names)
        return pathlib.Path(names["TMPDIR"])

    def first_diff(self) -> dict:
        return self.report()["comparison"]["first_diff"]

    # --- charge conforme -----------------------------------------------------

    def test_conforming_load_exits_zero_with_its_report_and_trace(self) -> None:
        code, err = self.launch("ok")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual(report["command"], "load")
        self.assertEqual(report["status"], "conforming")
        self.assertEqual((report["engine"], report["scenario"]), ("sqlite", "writes"))
        self.assertEqual(report["parameters"], {"rows": 1203, "batch_size": 500, "incomplete_batch": 1})
        self.assertEqual(report["run"]["trace"], "complete")
        comparison = report["comparison"]
        self.assertEqual(comparison["verdict"], "conforming")
        # Trois paquets (résultat et erreur), puis l'état final.
        self.assertEqual((comparison["checked"], comparison["diverging"]), (7, 0))
        self.assertIsNone(comparison["first_diff"])
        self.assertEqual(report["expected_state"], {"record": {
            "rows": 703, "min_id": 1, "max_id": 1203, "digest": comparison["observed_state"]["record"]["digest"]}})
        self.assertEqual(report["measures"], {"run_us": 1000, "batches": 3,
                                              "batch_us": {"min": 100, "median": 101, "max": 102}})
        lines = (self.out / "traces" / "load.writes.jsonl").read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), report["run"]["events"])

    def test_the_program_receives_the_load_protocol(self) -> None:
        code, err = self.launch("ok", rows=20, batch=5, incomplete=None)
        self.assertEqual(code, 0, err)
        argv = json.loads((self.out / "stderr" / "load.writes.log").read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual(argv, ["--engine", "sqlite", "--scenario", "writes", "--rows", "20", "--batch-size", "5"])
        self.assertEqual(self.report()["parameters"]["incomplete_batch"], None)
        self.assertEqual(self.report()["driver"], "doctrust")
        self.assertNotIn("témoin", self.stdout)

    def test_postgres_expects_its_sql_state(self) -> None:
        code, err = self.launch("ok", engine="postgres")
        self.assertEqual(code, 0, err)
        self.assertEqual(self.report()["environment"]["postgres_url"], "fournie")
        # Schéma annoncé, mais trace complète : la charge l'a supprimé.
        self.assertIsNone(self.report()["leftover"])

    def test_the_program_gets_a_private_temporary_directory_removed_afterwards(self) -> None:
        code, err = self.launch("ok")
        self.assertEqual(code, 0, err)
        temp = self.program_temp()
        self.assertTrue(temp.name.startswith("doctrust-load-"), temp)
        self.assertNotEqual(temp, pathlib.Path(tempfile.gettempdir()))
        self.assertFalse(temp.exists())
        self.assertIsNone(self.report()["leftover"])
        self.assertTrue(self.stdout.startswith("conforming"), self.stdout)

    # --- écarts --------------------------------------------------------------

    def test_wrong_digest_is_divergent(self) -> None:
        code, err = self.launch("bad-digest")
        self.assertEqual(code, 1, err)
        self.assertEqual(self.report()["status"], "divergent")
        first = self.first_diff()
        self.assertEqual((first["path"], first["status"]), ("/state", "mismatch"))
        self.assertIn("fnv1a64:", first["observed"])

    def test_committed_incomplete_batch_is_divergent(self) -> None:
        code, err = self.launch("committed-incomplete")
        self.assertEqual(code, 1, err)
        differences = {(d["path"], d["status"]) for d in self.report()["comparison"]["differences"]}
        self.assertIn(("/batches/1/error", "missing"), differences)
        self.assertIn(("/batches/1/result", "mismatch"), differences)
        self.assertIn(("/state", "mismatch"), differences)
        self.assertEqual(self.first_diff()["path"], "/batches/1/error")

    def test_missing_state_is_divergent(self) -> None:
        code, err = self.launch("no-state")
        self.assertEqual(code, 1, err)
        self.assertEqual(self.report()["run"]["trace"], "complete")
        self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), ("/state", "missing"))

    def test_unexpected_error_is_divergent(self) -> None:
        code, err = self.launch("extra-error")
        self.assertEqual(code, 1, err)
        self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), ("/batches/0/error", "unexpected"))

    def test_event_after_the_final_state_is_divergent(self) -> None:
        code, err = self.launch("late-step")
        self.assertEqual(code, 1, err)
        self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), ("/steps/4", "unexpected"))

    def test_events_outside_their_step_are_divergent_in_trace_order(self) -> None:
        code, err = self.launch("extra-events")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("divergent", "complete"))
        differences = [(d["path"], d["status"]) for d in report["comparison"]["differences"]]
        self.assertEqual(differences, [("/setup/db_state", "unexpected"), ("/batches/0/db_state", "unexpected"),
                                       ("/state/result", "unexpected"), ("/cleanup/error", "unexpected")])
        # Les contrôles attendus, eux, passent : seuls les événements en trop divergent.
        self.assertEqual(report["comparison"]["checked"], 7)

    def test_a_hung_load_is_killed_and_its_schema_reported(self) -> None:
        code, err = self.launch("hang", "--timeout", "1", engine="postgres")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "timeout"))
        leftover = report["leftover"]
        self.assertRegex(leftover["schema"], r"^x13_[0-9]+_1$")
        self.assertEqual(leftover["drop"], f'DROP SCHEMA IF EXISTS "{leftover["schema"]}" CASCADE')
        self.assertNotIn("directory", leftover)
        self.assertIn(leftover["drop"], err)
        self.assertFalse(self.program_temp().exists())
        # Le bilan nomme la trace anormale et sa raison.
        self.assertTrue(self.stdout.startswith("abnormal"), self.stdout)
        self.assertIn("trace timeout : délai de 1 s dépassé", self.stdout)

    def test_a_hung_sqlite_load_leaves_no_file(self) -> None:
        code, err = self.launch("hang", "--timeout", "1")
        self.assertEqual(code, 1, err)
        base = pathlib.Path(self.program_stderr()[2].removeprefix("doctrust-load: base SQLite "))
        self.assertEqual(base.parent, self.program_temp())
        self.assertFalse(base.exists())
        self.assertFalse(self.program_temp().exists())
        self.assertIsNone(self.report()["leftover"])

    def test_non_zero_exit_is_abnormal(self) -> None:
        code, err = self.launch("exit-1")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"], report["run"]["exit_code"]),
                         ("abnormal", "failed", 1))

    def test_malformed_measure_is_an_invalid_trace(self) -> None:
        code, err = self.launch("bad-measure")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "invalid"))
        self.assertIn("elapsed_us", report["run"]["problem"]["reason"])

    def test_contract_traces_still_refuse_measures_and_reads(self) -> None:
        checker = run.TraceChecker("dbal.a.b", [])
        checker.check(b'{"v": 1, "case": "dbal.a.b", "phase": "setup", "event": "lifecycle", '
                      b'"data": {"status": "start"}}')
        with self.assertRaises(run.TraceError):
            checker.check(b'{"v": 1, "case": "dbal.a.b", "phase": "run", "step": 0, "event": "measure", '
                          b'"data": {"scope": "batch", "elapsed_us": 1}}')
        read = run.reads_expectation(1, 1, 1, "stream", "sqlite")[0]
        line = json.dumps({"v": 1, "case": "dbal.a.b", "phase": "run", "step": 0, "event": "read", "data": read})
        with self.assertRaises(run.TraceError):
            checker.check(line.encode("utf-8"))

    # --- scénario reads ------------------------------------------------------

    def test_conforming_reads_exit_zero_with_their_report(self) -> None:
        code, err = self.launch_reads("ok")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual((report["status"], report["scenario"]), ("conforming", "reads"))
        self.assertEqual(report["parameters"], {"roots": 250, "fanout": 3, "chunk": 100, "mode": "stream"})
        self.assertIs(report["diagnostic"], False)
        self.assertNotIn("expected_state", report)
        self.assertEqual([read["query"] for read in report["expected_reads"]], ["page", "export", "join"])
        comparison = report["comparison"]
        # Trois lectures (lecture et absence d'erreur), rien à l'étape finale.
        self.assertEqual((comparison["checked"], comparison["diverging"]), (6, 0))
        self.assertIsNone(comparison["observed_state"])
        self.assertEqual(report["measures"], {"run_us": 1000, "queries_us": {"page": 100, "export": 101, "join": 102}})
        argv = json.loads(self.program_stderr("load.reads")[0])
        self.assertEqual(argv, ["--engine", "sqlite", "--scenario", "reads", "--roots", "250", "--fanout", "3",
                                "--chunk", "100", "--mode", "stream"])
        self.assertTrue(self.stdout.startswith("conforming load.reads sqlite"), self.stdout)
        self.assertNotIn("témoin", self.stdout)

    def test_buffered_reads_are_reported_as_a_diagnostic_witness(self) -> None:
        code, err = self.launch_reads("ok", mode="buffered", engine="postgres")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertIs(report["diagnostic"], True)
        self.assertEqual(report["parameters"]["mode"], "buffered")
        self.assertEqual({read["mode"] for read in report["expected_reads"]}, {"buffered"})
        self.assertIn("témoin diagnostique", self.stdout)

    def test_reads_expectation_counts_rows_bytes_and_round_trips(self) -> None:
        page, export, join = run.reads_expectation(250, 3, 100, "stream", "postgres")
        digest, size = run.FNV_OFFSET, 0
        for key in range(76, 176):
            digest = run.fnv1a(digest, f"{key}\troot-{key}\n".encode())
            size += 8 + len(f"root-{key}")
        self.assertEqual(page, {"query": "page", "mode": "stream",
                                "sql": ["SELECT id, label FROM root WHERE id > $1 ORDER BY id LIMIT $2"],
                                "round_trips": 1, "rows": 100, "bytes": size, "digest": f"fnv1a64:{digest:016x}"})
        self.assertEqual((export["rows"], export["round_trips"]), (250, 3))
        self.assertEqual((join["rows"], join["round_trips"]), (300, 1))
        self.assertEqual(join["sql"], ["SELECT r.id, r.label, c.id, c.label FROM root r JOIN child c "
                                       "ON c.root_id = r.id WHERE r.id > $1 AND r.id <= $2 ORDER BY r.id, c.id"])
        # Paquets pleins : un dernier paquet, vide, clôt l'export ; moins de racines qu'une page.
        self.assertEqual(run.reads_expectation(200, 1, 100, "stream", "sqlite")[1]["round_trips"], 3)
        page, export, join = run.reads_expectation(42, 50, 500, "buffered", "sqlite")
        self.assertEqual((page["rows"], export["round_trips"], join["rows"]), (42, 1, 2100))
        self.assertEqual(page["sql"], ["SELECT id, label FROM root WHERE id > ? ORDER BY id LIMIT ?"])

    def test_reads_divergences_are_located_by_query(self) -> None:
        for variant, path, status in (("bad-digest", "/queries/export/read", "mismatch"),
                                      ("no-state", "/queries/join/read", "missing"),
                                      ("extra-error", "/queries/page/error", "unexpected"),
                                      ("late-step", "/steps/4", "unexpected")):
            with self.subTest(variant):
                self.fresh_out()
                code, err = self.launch_reads(variant)
                self.assertEqual(code, 1, err)
                self.assertEqual(self.report()["status"], "divergent")
                self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), (path, status))

    def test_reads_events_outside_their_step_are_divergent_in_trace_order(self) -> None:
        code, err = self.launch_reads("extra-events")
        self.assertEqual(code, 1, err)
        report = self.report()
        differences = [(d["path"], d["status"]) for d in report["comparison"]["differences"]]
        self.assertEqual(differences, [("/setup/db_state", "unexpected"), ("/queries/page/db_state", "unexpected"),
                                       ("/run/result", "unexpected"), ("/cleanup/error", "unexpected")])
        self.assertEqual(report["comparison"]["checked"], 6)

    def test_a_measure_outside_the_run_is_divergent_and_left_out_of_the_measures(self) -> None:
        code, err = self.launch_reads("setup-measure")
        self.assertEqual(code, 1, err)
        report = self.report()
        differences = [(d["path"], d["status"]) for d in report["comparison"]["differences"]]
        self.assertEqual(differences, [("/setup/measure", "unexpected")])
        self.assertEqual(report["measures"], {"run_us": 1000, "queries_us": {"page": 100, "export": 101, "join": 102}})

    def test_a_state_in_the_reads_is_divergent_and_never_reported_as_observed(self) -> None:
        reads = run.reads_expectation(10, 1, 5, "stream", "sqlite")
        events = [{"phase": "run", "step": index, "event": "read", "data": read} for index, read in enumerate(reads)]
        events.append({"phase": "run", "step": len(reads), "event": "db_state", "data": {"state": {"root": {}}}})
        comparison = run.compare_load(run.LoadExpectation.reads(reads), events, [])
        differences = [(d["path"], d["status"]) for d in comparison["differences"]]
        self.assertEqual(differences, [("/run/db_state", "unexpected")])
        self.assertIsNone(comparison["observed_state"])

    def test_a_value_in_the_recorded_sql_is_an_invalid_trace(self) -> None:
        code, err = self.launch_reads("literal-sql")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "invalid"))
        reason = report["run"]["problem"]["reason"]
        self.assertIn("marqueurs", reason)
        self.assertNotIn("LIMIT", reason)

    def test_a_secret_value_found_in_the_recorded_sql_is_refused_without_being_copied(self) -> None:
        # La valeur d'une variable au nom de secret n'est jamais recopiée, même quand c'est un mot du SQL.
        with mock.patch.dict(os.environ, {"PGPASSWORD": "root"}):
            code, err = self.launch_reads("ok")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "invalid"))
        self.assertIn("secret", report["run"]["problem"]["reason"])
        self.assertNotIn("root", (self.out / "traces" / "load.reads.jsonl").read_text(encoding="utf-8"))
        self.assertNotIn("root", json.dumps(report["run"]["problem"]))

    def test_malformed_reads_are_refused(self) -> None:
        good = run.reads_expectation(10, 1, 5, "stream", "postgres")[0]
        run.check_read("read", good)
        for change in ({"query": "scan"}, {"mode": "memory"}, {"sql": []}, {"sql": [""]}, {"sql": "SELECT 1"},
                       {"sql": ["SELECT id FROM root WHERE label = 'x'"]}, {"sql": ["SELECT 1"]},
                       {"round_trips": -1}, {"rows": 1.5}, {"bytes": True}, {"digest": "fnv1a64:12"},
                       {"digest": "FNV1A64:0123456789abcdef"}):
            with self.subTest(change):
                with self.assertRaises(run.TraceError):
                    run.check_read("read", {**good, **change})
        with self.assertRaises(run.TraceError):
            run.check_read("read", {key: value for key, value in good.items() if key != "bytes"})

    def test_bad_reads_parameters_are_usage_errors(self) -> None:
        for roots, fanout, chunk in ((0, 1, 1), (10, 0, 1), (10, 1, 0), (-1, 1, 1), (2**62, 2, 1), (10, 1, 2**63)):
            with self.subTest((roots, fanout, chunk)):
                self.fresh_out()
                code, err = self.launch_reads("ok", roots=roots, fanout=fanout, chunk=chunk)
                self.assertEqual(code, 2, err)
                self.assertFalse(self.out.exists())
        for extra in (("--rows", "10"), ("--batch-size", "5"), ("--incomplete-batch", "0"), ("--mode", "all")):
            with self.subTest(extra):
                self.fresh_out()
                code, err = self.launch_reads("ok", *extra)
                self.assertEqual(code, 2, err)
                self.assertFalse(self.out.exists())
        for extra in (("--roots", "10"), ("--fanout", "2"), ("--chunk", "5"), ("--mode", "stream")):
            with self.subTest(extra):
                code, err = self.launch("ok", *extra)
                self.assertEqual(code, 2, err)
                self.assertIn("n'appartient pas au scénario writes", err)
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = run.main(["load", "--engine", "sqlite", "--scenario", "reads", "--roots", "10", "--fanout", "2",
                             "--out", str(self.out)])
        self.assertEqual(code, 2)
        self.assertIn("--chunk", err.getvalue())

    # --- scénarios worker, slow-consumer et growth ----------------------------

    def test_conforming_worker_exits_zero_with_its_faults_pool_and_state(self) -> None:
        for engine in ("sqlite", "postgres"):
            with self.subTest(engine):
                self.fresh_out()
                code, err = self.launch_worker("ok", engine=engine)
                self.assertEqual(code, 0, err)
                report = self.report()
                self.assertEqual((report["status"], report["scenario"]), ("conforming", "worker"))
                self.assertEqual(report["parameters"], {"requests": 100, "concurrency": 4, "rate": 1000, "keys": 16,
                                                        "corpus": 200})
                # Cinq violations (lots 20 à 100) et quatre abandons (lots 25 à 100) : neuf nouveaux emprunts.
                self.assertEqual(report["expected_faults"], {"violations": 5, "abandons": 4, "recovered": 9})
                comparison = report["comparison"]
                # Cent lots (erreur et issue), puis l'état de slot et le pool.
                self.assertEqual((comparison["checked"], comparison["diverging"]), (202, 0))
                self.assertEqual(report["expected_state"]["slot"]["hits"], 190)
                self.assertEqual(comparison["observed_state"], report["expected_state"])
                self.assertEqual(report["measures"], {
                    "run_us": 1000, "lots": 100, "lot_us": {"min": 100, "median": 149, "max": 199},
                    "lag_us": {"min": 0, "median": 1, "max": 2}, "pool": {"size": 4, "open": 4, "idle": 4, "peak": 4, "opened": 4}})
                argv = json.loads(self.program_stderr("load.worker")[0])
                self.assertEqual(argv, ["--engine", engine, "--scenario", "worker", "--requests", "100",
                                        "--concurrency", "4", "--rate", "1000", "--keys", "16", "--corpus", "200"])
                self.assertTrue(self.stdout.startswith(f"conforming load.worker {engine}"), self.stdout)

    def test_slow_consumer_and_growth_conform(self) -> None:
        code, err = self.launch_worker("ok", scenario="slow-consumer", delay=50)
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual(report["status"], "conforming")
        self.assertEqual(report["parameters"]["consumer_delay_us"], 50)
        self.assertEqual(report["expected_faults"], {"violations": 0, "abandons": 0, "recovered": 0})
        self.assertEqual(report["expected_state"]["slot"]["hits"], 200)
        self.assertEqual(json.loads(self.program_stderr("load.slow-consumer")[0])[-2:], ["--consumer-delay-us", "50"])
        self.fresh_out()
        code, err = self.launch_growth("ok")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual((report["status"], report["scenario"]), ("conforming", "growth"))
        self.assertEqual(report["parameters"], {"rows": 30, "batch_size": 7, "payload": 40})
        self.assertEqual(list(report["expected_state"]), ["growth"])
        self.assertEqual(report["comparison"]["observed_state"], report["expected_state"])
        self.assertEqual(report["measures"]["batches"], 5)

    def test_worker_divergences_are_located_by_lot(self) -> None:
        for variant, path, status in (("bad-lot", "/lots/24/lot", "mismatch"),
                                      ("leased", "/pool", "mismatch"),
                                      ("replaced", "/pool", "mismatch"),
                                      ("bad-digest", "/state", "mismatch"),
                                      ("no-state", "/state", "missing"),
                                      ("extra-error", "/lots/0/error", "unexpected"),
                                      ("late-step", "/steps/101", "unexpected")):
            with self.subTest(variant):
                self.fresh_out()
                code, err = self.launch_worker(variant)
                self.assertEqual(code, 1, err)
                self.assertEqual(self.report()["status"], "divergent")
                self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), (path, status))
                if variant == "leased":
                    self.assertIn("idle = open", self.first_diff()["expected"])
                    self.assertIn('"idle": 3', self.first_diff()["observed"])
                if variant == "replaced":
                    self.assertIn("= opened", self.first_diff()["expected"])
                    self.assertIn('"opened": 5', self.first_diff()["observed"])

    def test_growth_with_a_wrong_payload_is_divergent(self) -> None:
        code, err = self.launch_growth("bad-digest")
        self.assertEqual(code, 1, err)
        self.assertEqual((self.first_diff()["path"], self.first_diff()["status"]), ("/state", "mismatch"))

    def test_worker_events_outside_their_step_are_divergent_in_trace_order(self) -> None:
        code, err = self.launch_worker("extra-events")
        self.assertEqual(code, 1, err)
        report = self.report()
        differences = [(d["path"], d["status"]) for d in report["comparison"]["differences"]]
        self.assertEqual(differences, [("/setup/db_state", "unexpected"), ("/lots/0/db_state", "unexpected"),
                                       ("/run/result", "unexpected"), ("/cleanup/error", "unexpected")])
        self.assertEqual(report["comparison"]["checked"], 202)

    def test_malformed_lots_and_pools_are_invalid_traces(self) -> None:
        for variant, reason in (("malformed-lot", "lot : write"), ("malformed-pool", "pool : data porte")):
            with self.subTest(variant):
                self.fresh_out()
                code, err = self.launch_worker(variant)
                self.assertEqual(code, 1, err)
                report = self.report()
                self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "invalid"))
                self.assertIn(reason, report["run"]["problem"]["reason"])
        lot = run.worker_expectation(1, 2, 64, True, "sqlite")[0][0]["lot"]
        run.check_lot("lot", lot)
        for change in ({"write": "done"}, {"read": "partial"}, {"rows": -1}, {"recovered": 1.5},
                       {"digest": "fnv1a64:12"}):
            with self.subTest(change):
                with self.assertRaises(run.TraceError):
                    run.check_lot("lot", {**lot, **change})
        pool = {"size": 4, "open": 2, "idle": 2, "peak": 3, "opened": 2}
        run.check_pool("pool", pool)
        for change in ({"size": -1}, {"idle": True}, {"peak": "3"}, {"opened": -1}):
            with self.subTest(change):
                with self.assertRaises(run.TraceError):
                    run.check_pool("pool", {**pool, **change})
        with self.assertRaises(run.TraceError):
            run.check_pool("pool", {**pool, "busy": 0})

    def test_the_pool_rule_wants_every_session_back_within_its_size(self) -> None:
        rule = run.pool_rule(4)
        good = {"size": 4, "open": 2, "idle": 2, "peak": 3, "opened": 2}
        self.assertTrue(rule.holds(good))
        for change in ({"idle": 1}, {"open": 5, "idle": 5, "opened": 5}, {"peak": 0}, {"peak": 5}, {"size": 3},
                       {"open": 0, "idle": 0, "opened": 0}, {"opened": 3}, {"opened": 1}):
            with self.subTest(change):
                self.assertFalse(rule.holds({**good, **change}))
        for pool in ({key: good[key] for key in good if key != "opened"}, [4, 2, 2, 3, 2]):
            with self.subTest(pool):
                self.assertFalse(rule.holds(pool))

    def test_worker_expectation_counts_faults_hits_and_slices(self) -> None:
        steps, state = run.worker_expectation(100, 16, 200, True, "postgres")
        self.assertEqual([index for index, step in enumerate(steps) if step["error"]], [19, 39, 59, 79, 99])
        self.assertEqual(steps[19]["error"], {**run.DUPLICATE_ERROR, "sql_state": "23505"})
        self.assertEqual({key: steps[24]["lot"][key] for key in ("write", "read", "rows", "recovered")},
                         {"write": "committed", "read": "abandoned", "rows": 5, "recovered": 1})
        self.assertEqual((steps[99]["lot"]["write"], steps[99]["lot"]["read"], steps[99]["lot"]["recovered"]),
                         ("rolled_back", "abandoned", 2))
        # Lot 1 : clés 1 et 4, tranche des identifiants 1 à 64.
        self.assertEqual(run.worker_lot(1, 16, 200, True), ((1, 4), False, 0, False))
        digest = run.FNV_OFFSET
        for key in range(1, 65):
            digest = run.fnv1a(digest, f"{key}\titem-{key}\n".encode())
        self.assertEqual(steps[0]["lot"], {"write": "committed", "read": "complete", "rows": 64,
                                           "digest": f"fnv1a64:{digest:016x}", "recovered": 0})
        # Lot 2 : tranche décalée de 37 ; deux clés confondues se séparent.
        self.assertEqual(run.worker_lot(2, 16, 200, True)[2], 37)
        self.assertEqual(run.worker_lot(1, 3, 64, True), ((1, 2), False, 0, False))
        self.assertEqual(state["slot"]["rows"], 16)
        self.assertEqual(state["slot"]["hits"], 190)
        steps, state = run.worker_expectation(100, 16, 200, False, "sqlite")
        self.assertEqual([step["error"] for step in steps], [None] * 100)
        self.assertEqual({step["lot"]["read"] for step in steps}, {"complete"})
        self.assertEqual(state["slot"]["hits"], 200)

    def test_growth_expectation_repeats_its_label_to_the_payload(self) -> None:
        self.assertEqual(run.growth_label(7, 20), "record-7;record-7;re")
        self.assertEqual(run.growth_label(12, 3), "rec")
        steps, state = run.writes_expectation(3, 2, None, "sqlite", payload=12)
        self.assertEqual([step["result"]["affected"] for step in steps], [2, 1])
        digest = run.FNV_OFFSET
        for key in range(1, 4):
            digest = run.fnv1a(digest, f"{key}\t{run.growth_label(key, 12)}\n".encode())
        self.assertEqual(state, {"growth": {"rows": 3, "min_id": 1, "max_id": 3, "digest": f"fnv1a64:{digest:016x}"}})

    def test_bad_worker_and_growth_parameters_are_usage_errors(self) -> None:
        for change, message in (({"concurrency": 5}, "--concurrency : entre 1 et 4, lu 5"),
                                ({"concurrency": 0}, "--concurrency : entre 1 et 4"),
                                ({"keys": 1}, "--keys : entre 2"),
                                ({"corpus": 63}, "--corpus : entre 64"),
                                ({"rate": 0}, "--rate : entre 1"),
                                ({"requests": 1_000_001}, "--requests : entre 1 et 1000000")):
            with self.subTest(change):
                self.fresh_out()
                code, err = self.launch_worker("ok", **change)
                self.assertEqual(code, 2, err)
                self.assertIn(message, err)
                self.assertFalse(self.out.exists())
        for scenario, extra, message in (("worker", ("--consumer-delay-us", "5"), "--consumer-delay-us n'appartient "
                                          "pas au scénario worker"),
                                         ("worker", ("--payload", "5"), "--payload n'appartient pas au scénario worker"),
                                         ("worker", ("--rows", "5"), "--rows n'appartient pas au scénario worker"),
                                         ("slow-consumer", (), "le scénario slow-consumer exige --requests, "
                                          "--concurrency, --rate, --keys, --corpus et --consumer-delay-us")):
            with self.subTest((scenario, extra)):
                self.fresh_out()
                code, err = self.launch_worker("ok", *extra, scenario=scenario)
                self.assertEqual(code, 2, err)
                self.assertIn(message, err)
        code, err = self.launch_worker("ok", scenario="slow-consumer", delay=1_000_001)
        self.assertEqual(code, 2, err)
        self.assertIn("--consumer-delay-us : entre 1 et 1000000", err)
        for payload in (0, run.PAYLOAD_MAX + 1):
            with self.subTest(payload):
                self.fresh_out()
                code, err = self.launch_growth("ok", payload=payload)
                self.assertEqual(code, 2, err)
                self.assertIn("--payload va de 1", err)
        code, err = self.launch_growth("ok", "--incomplete-batch", "0")
        self.assertEqual(code, 2, err)
        self.assertIn("--incomplete-batch n'appartient pas au scénario growth", err)
        code, err = self.launch("ok", "--requests", "10")
        self.assertEqual(code, 2, err)
        self.assertIn("--requests n'appartient pas au scénario writes", err)
        code, err = self.invoke(["load", "--engine", "sqlite", "--scenario", "worker", "--requests", "10",
                                 "--concurrency", "2", "--rate", "10", "--keys", "4", "--out", str(self.out)], PG_URL)
        self.assertEqual(code, 2, err)
        self.assertIn("--corpus", err)

    # --- attente -------------------------------------------------------------

    def test_digest_is_fnv1a_64(self) -> None:
        self.assertEqual(run.fnv1a(run.FNV_OFFSET, b""), 0xCBF29CE484222325)
        self.assertEqual(run.fnv1a(run.FNV_OFFSET, b"a"), 0xAF63DC4C8601EC8C)
        self.assertEqual(run.fnv1a(run.FNV_OFFSET, b"foobar"), 0x85944171F73967E8)

    def test_expectation_skips_the_incomplete_batch_only(self) -> None:
        steps, state = run.writes_expectation(1203, 500, 2, "sqlite")
        self.assertEqual([step["result"] for step in steps],
                         [{"affected": 500, "commit_outcome": "committed"},
                          {"affected": 500, "commit_outcome": "committed"},
                          {"commit_outcome": "rolled_back"}])
        self.assertEqual(steps[2]["error"]["engine_code"], "1555")
        digest = run.FNV_OFFSET
        for key in range(1, 1001):
            digest = run.fnv1a(digest, f"{key}\trecord-{key}\n".encode())
        self.assertEqual(state, {"record": {"rows": 1000, "min_id": 1, "max_id": 1000,
                                            "digest": f"fnv1a64:{digest:016x}"}})
        steps, _ = run.writes_expectation(10, 5, None, "postgres")
        self.assertEqual([step["error"] for step in steps], [None, None])

    # --- témoin SQLx ----------------------------------------------------------

    def run_report(self, driver: str) -> dict:
        return json.loads((self.out / driver / "report.json").read_text(encoding="utf-8"))

    def program_argv(self, driver: str, case: str) -> list[str]:
        return json.loads((self.out / driver / "stderr" / f"{case}.log").read_text(encoding="utf-8").splitlines()[0])

    def kept_events(self, driver: str, case: str) -> int:
        lines = (self.out / driver / "traces" / f"{case}.jsonl").read_text(encoding="utf-8").splitlines()
        return sum(json.loads(line)["event"] != "pool" for line in lines)

    def test_load_passes_the_witness_driver_only_when_asked(self) -> None:
        code, err = self.launch("ok", "--driver", "sqlx", rows=20, batch=5, incomplete=None)
        self.assertEqual(code, 0, err)
        self.assertEqual(self.report()["driver"], "sqlx")
        self.assertEqual(json.loads(self.program_stderr()[0]),
                         ["--engine", "sqlite", "--scenario", "writes", "--driver", "sqlx", "--rows", "20",
                          "--batch-size", "5"])
        self.assertIn("témoin sqlx", self.stdout)
        with contextlib.redirect_stderr(io.StringIO()):
            code = run.main(["load", "--engine", "sqlite", "--scenario", "writes", "--rows", "10",
                             "--batch-size", "5", "--driver", "pdo", "--out", str(self.tmp / "other")])
        self.assertEqual(code, 2)

    def test_a_witness_with_identical_outputs_is_comparable_and_keeps_both_runs(self) -> None:
        code, err = self.launch("ok", command="witness")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual((report["schema_version"], report["command"], report["status"], report["reason"]),
                         (run.WITNESS_REPORT_VERSION, "witness", "comparable", None))
        self.assertEqual((report["engine"], report["scenario"]), ("sqlite", "writes"))
        self.assertEqual(report["parameters"], {"rows": 1203, "batch_size": 500, "incomplete_batch": 1})
        for driver in run.LOAD_DRIVERS:
            sub = self.run_report(driver)
            self.assertEqual((sub["driver"], sub["status"]), (driver, "conforming"))
            self.assertEqual(report["runs"][driver], {
                "status": "conforming", "exit_code": 0, "report": f"{driver}/report.json",
                "trace": f"{driver}/traces/load.writes.jsonl"})
            # Les coûts de chaque run sont reportés tels quels : le faux témoin est plus rapide.
            self.assertEqual(report["costs"][driver], sub["measures"])
        self.assertEqual((report["costs"]["doctrust"]["run_us"], report["costs"]["sqlx"]["run_us"]), (1000, 800))
        self.assertNotIn("--driver", self.program_argv("doctrust", "load.writes"))
        self.assertEqual(self.program_argv("sqlx", "load.writes")[4:6], ["--driver", "sqlx"])
        identity = report["identity"]
        self.assertEqual((identity["identical"], identity["diverging"], identity["first_diff"]), (True, 0, None))
        self.assertEqual(identity["checked"], self.kept_events("doctrust", "load.writes"))
        self.assertIn("comparable", self.stdout.splitlines()[-1])

    def test_every_scenario_has_a_comparable_witness(self) -> None:
        launches = {"reads": lambda: self.launch_reads("ok", command="witness"),
                    "buffered": lambda: self.launch_reads("ok", mode="buffered", command="witness"),
                    "worker": lambda: self.launch_worker("ok", command="witness"),
                    "slow-consumer": lambda: self.launch_worker("ok", scenario="slow-consumer", requests=20,
                                                                delay=200, command="witness"),
                    "growth": lambda: self.launch_growth("ok", command="witness"),
                    "postgres": lambda: self.launch_worker("ok", engine="postgres", command="witness")}
        for name, launch in launches.items():
            with self.subTest(name):
                self.fresh_out()
                code, err = launch()
                self.assertEqual(code, 0, err)
                self.assertEqual(self.report()["status"], "comparable")
                self.assertTrue(self.report()["identity"]["identical"])

    def test_a_divergent_witness_run_is_not_comparable_and_computes_no_cost(self) -> None:
        code, err = self.launch("sqlx-bad-digest", command="witness")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual(report["status"], "not_comparable")
        self.assertEqual({driver: run_["status"] for driver, run_ in report["runs"].items()},
                         {"doctrust": "conforming", "sqlx": "divergent"})
        self.assertIn("sqlx divergent", report["reason"])
        self.assertIsNone(report["costs"])
        first = report["identity"]["first_diff"]
        self.assertEqual((first["status"], first["phase"], first["event"]), ("mismatch", "run", "db_state"))
        self.assertIn("not_comparable", self.stdout.splitlines()[-1])

    def test_identical_but_divergent_runs_are_not_comparable(self) -> None:
        # Les deux runs ont la même empreinte fausse : traces identiques, mais aucun run conforme.
        code, err = self.launch("bad-digest", command="witness")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual({driver: run_["status"] for driver, run_ in report["runs"].items()},
                         {"doctrust": "divergent", "sqlx": "divergent"})
        self.assertTrue(report["identity"]["identical"])
        self.assertEqual(report["status"], "not_comparable")
        self.assertIn("doctrust divergent, sqlx divergent", report["reason"])
        self.assertIsNone(report["costs"])

    def test_conforming_runs_with_different_outputs_are_not_comparable(self) -> None:
        # Le témoin émet le lot avant son erreur : chaque run reste conforme, mais leurs sorties diffèrent.
        code, err = self.launch_worker("sqlx-swapped", command="witness")
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual({driver: run_["status"] for driver, run_ in report["runs"].items()},
                         {"doctrust": "conforming", "sqlx": "conforming"})
        self.assertEqual(report["status"], "not_comparable")
        self.assertIn("sorties différentes", report["reason"])
        self.assertIsNone(report["costs"])
        first = report["identity"]["first_diff"]
        self.assertEqual((first["status"], first["step"], first["event"]), ("mismatch", 19, "error"))

    def test_witness_identity_ignores_durations_and_pool_and_locates_the_first_difference(self) -> None:
        def event(phase: str, kind: str, data: dict, step: int | None = None) -> dict:
            envelope = {"v": 1, "case": "load.worker", "phase": phase, "event": kind, "data": data}
            return envelope if step is None else {**envelope, "step": step}

        base = [event("setup", "lifecycle", {"status": "start"}), event("run", "lot", {"rows": 64}, 0),
                event("run", "measure", {"scope": "lot", "elapsed_us": 10}, 0),
                event("run", "pool", {"size": 2, "peak": 2}, 1),
                event("run", "db_state", {"state": {"slot": {"rows": 2}}}, 1),
                event("cleanup", "lifecycle", {"status": "end"})]
        costlier = [*base[:2], event("run", "measure", {"scope": "lot", "elapsed_us": 99}, 0),
                    event("run", "pool", {"size": 2, "peak": 1}, 1), *base[4:]]
        same = run.witness_identity(iter(base), iter(costlier), [])  # lues au fil de l'eau
        self.assertEqual((same["identical"], same["checked"], same["diverging"], same["first_diff"]),
                         (True, 5, 0, None))
        # Une mesure compte par sa portée : une autre portée, ou une mesure absente, est un écart.
        lag = event("run", "measure", {"scope": "lag", "elapsed_us": 10}, 0)
        scoped = run.witness_identity(base, [*base[:2], lag, *base[3:]], [])["first_diff"]
        self.assertEqual((scoped["index"], scoped["status"], scoped["event"]), (2, "mismatch", "measure"))
        self.assertIn('"scope": "lag"', scoped["sqlx"])
        self.assertNotIn("elapsed_us", scoped["sqlx"])
        unmeasured = run.witness_identity(base, [*base[:2], *base[3:]], [])["first_diff"]
        self.assertEqual((unmeasured["index"], unmeasured["status"]), (2, "mismatch"))
        state = event("run", "db_state", {"state": {"slot": {"rows": 3}}}, 1)
        changed = run.witness_identity(base, [*base[:4], state, base[5]], [])
        self.assertFalse(changed["identical"])
        first = changed["first_diff"]
        self.assertEqual((first["index"], first["status"], first["step"], first["event"]),
                         (3, "mismatch", 1, "db_state"))  # rang compté hors pool
        self.assertIn('"rows": 3', first["sqlx"])
        self.assertIn('"rows": 2', first["doctrust"])
        moved = run.witness_identity(base, [base[0], {**base[1], "step": 1}, *base[2:]], [])
        self.assertEqual((moved["first_diff"]["index"], moved["first_diff"]["status"]), (1, "mismatch"))
        missing = run.witness_identity(base, base[:-1], [])
        self.assertEqual((missing["checked"], missing["first_diff"]["status"], missing["first_diff"]["sqlx"]),
                         (5, "missing", None))
        extra = run.witness_identity(base[:-1], base, [])
        self.assertEqual((extra["first_diff"]["status"], extra["first_diff"]["doctrust"]), ("unexpected", None))
        leak = event("run", "error", {"category": "driver", "phase": "execute", "message": "mdp-synthetique"}, 0)
        hidden = run.witness_identity([leak], [], ["mdp-synthetique"])
        self.assertNotIn("mdp-synthetique", json.dumps(hidden))
        self.assertIn("***", hidden["first_diff"]["doctrust"])
        many = [event("run", "lot", {"rows": n}, n) for n in range(run.LOAD_DIFFERENCES + 5)]
        bounded = run.witness_identity(many, [], [])
        self.assertEqual((bounded["diverging"], len(bounded["differences"])),
                         (run.LOAD_DIFFERENCES + 5, run.LOAD_DIFFERENCES))

    def test_witness_refusals_run_nothing(self) -> None:
        self.out.mkdir()
        (self.out / "x").write_text("x", encoding="utf-8")
        code, err = self.launch("ok", command="witness")
        self.assertEqual(code, 2, err)
        self.assertFalse((self.out / "doctrust").exists())
        self.out = self.tmp / "usage"
        code, err = self.launch("ok", rows=0, command="witness")
        self.assertEqual(code, 2, err)
        self.assertFalse(self.out.exists())
        self.out = self.tmp / "environment"
        code, err = self.launch("ok", engine="postgres", pg_url=None, command="witness")
        self.assertEqual(code, 3, err)
        self.assertFalse(self.out.exists())
        self.out = self.tmp / "program"
        code, err = self.launch("ok", program=str(self.tmp / "absent"), command="witness")
        self.assertEqual(code, 3, err)
        self.assertFalse((self.out / "report.json").exists())
        self.out = self.tmp / "driver"
        with contextlib.redirect_stderr(io.StringIO()):
            code, _ = self.launch("ok", "--driver", "sqlx", command="witness")
        self.assertEqual(code, 2)
        self.assertFalse(self.out.exists())
        self.out = self.tmp / "secret"
        code, err = self.launch("ok", f"--program-arg={SECRET_DSN}", command="witness")
        self.assertEqual(code, 2, err)
        self.assertFalse(self.out.exists())

    def test_secrets_never_reach_the_witness_outputs(self) -> None:
        code, err = self.launch("leak", engine="postgres", pg_url=SECRET_DSN, command="witness")
        self.assertEqual(code, 0, err)
        files = [path for path in self.out.rglob("*") if path.is_file()]
        self.assertGreaterEqual(len(files), 7)
        for path in files:
            self.assertNotIn("motdepasse-synthetique", path.read_text(encoding="utf-8"), path)
        self.assertNotIn("motdepasse-synthetique", self.stdout + err)

    # --- refus ---------------------------------------------------------------

    def test_bad_parameters_are_usage_errors(self) -> None:
        for rows, batch, incomplete in ((0, 5, None), (10, 0, None), (-1, 5, None), (10, 5, 2), (10, 5, -1),
                                        (2**63, 2**63, None), (10, 2**64, None)):
            code, err = self.launch("ok", rows=rows, batch=batch, incomplete=incomplete)
            self.assertEqual(code, 2, (rows, batch, incomplete, err))
            self.assertFalse(self.out.exists(), (rows, batch, incomplete))

    def test_non_empty_out_is_a_usage_error(self) -> None:
        self.out.mkdir()
        (self.out / "x").write_text("x", encoding="utf-8")
        code, err = self.launch("ok")
        self.assertEqual(code, 2, err)

    def test_postgres_without_its_url_is_an_environment_error(self) -> None:
        code, err = self.launch("ok", engine="postgres", pg_url=None)
        self.assertEqual(code, 3, err)
        self.assertIn(DSN, err)

    def test_missing_program_is_an_environment_error(self) -> None:
        code, err = self.launch("ok", program=str(self.tmp / "absent"))
        self.assertEqual(code, 3, err)

    def test_default_program_is_the_load_binary(self) -> None:
        argv = ["load", "--engine", "sqlite", "--scenario", "writes", "--rows", "10", "--batch-size", "5",
                "--out", str(self.out)]
        err = io.StringIO()
        with contextlib.chdir(self.tmp), contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            code = run.main(argv)
        self.assertEqual(code, 3, err.getvalue())
        self.assertIn("target/debug/doctrust-load", err.getvalue())

    def test_unknown_scenario_is_a_usage_error(self) -> None:
        with contextlib.redirect_stderr(io.StringIO()):
            code = run.main(["load", "--engine", "sqlite", "--scenario", "export", "--rows", "10",
                             "--batch-size", "5", "--out", str(self.out)])
        self.assertEqual(code, 2)
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = run.main(["load", "--engine", "sqlite", "--scenario", "writes", "--rows", "10",
                             "--out", str(self.out)])
        self.assertEqual(code, 2)
        self.assertIn("--batch-size", err.getvalue())

    # --- secrets -------------------------------------------------------------

    def test_secrets_never_reach_the_outputs(self) -> None:
        code, err = self.launch("leak", engine="postgres", pg_url=SECRET_DSN)
        self.assertEqual(code, 0, err)
        for path in self.out.rglob("*"):
            if path.is_file():
                text = path.read_text(encoding="utf-8")
                self.assertNotIn("motdepasse-synthetique", text, path)
        self.assertIn("***", (self.out / "stderr" / "load.writes.log").read_text(encoding="utf-8"))

    def test_secrets_in_program_arguments_are_refused(self) -> None:
        code, err = self.launch("ok", f"--program-arg={SECRET_DSN}")
        self.assertEqual(code, 2, err)
        self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
