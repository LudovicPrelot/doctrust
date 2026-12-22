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
sys.path.insert(0, str(HERE.parent))

import run  # noqa: E402

PG_URL = "postgres://doctrust@db:5432/test"  # URL synthétique, sans serveur derrière
SECRET_DSN = "postgres://doctrust:motdepasse-synthetique@db:5432/test"
DSN = run.DSN_ENV[0]


class LoadTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        self.out = self.tmp / "out"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def launch(self, variant: str, *extra: str, engine: str = "sqlite", rows: int = 1203, batch: int = 500,
               incomplete: int | None = 1, pg_url: str | None = PG_URL,
               program: str | None = None) -> tuple[int, str]:
        """Lance run.py load en processus ; sous postgres, pg_url fixe ORM_TEST_POSTGRES_URL (None la retire)."""
        argv = ["load", "--engine", engine, "--scenario", "writes", "--rows", str(rows),
                "--batch-size", str(batch), "--out", str(self.out), "--program", program or sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}"]
        if incomplete is not None:
            argv += ["--incomplete-batch", str(incomplete)]
        argv += list(extra)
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

    def program_stderr(self) -> list[str]:
        return (self.out / "stderr" / "load.writes.log").read_text(encoding="utf-8").splitlines()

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

    def test_contract_traces_still_refuse_measures(self) -> None:
        checker = run.TraceChecker("dbal.a.b", [])
        checker.check(b'{"v": 1, "case": "dbal.a.b", "phase": "setup", "event": "lifecycle", '
                      b'"data": {"status": "start"}}')
        with self.assertRaises(run.TraceError):
            checker.check(b'{"v": 1, "case": "dbal.a.b", "phase": "run", "step": 0, "event": "measure", '
                          b'"data": {"scope": "batch", "elapsed_us": 1}}')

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
            code = run.main(["load", "--engine", "sqlite", "--scenario", "reads", "--rows", "10",
                             "--batch-size", "5", "--out", str(self.out)])
        self.assertEqual(code, 2)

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
