"""Tests de tools/bench/run.py (docs/reference-php-et-memoire.md § X1.2, points 1 et 2).

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur).
Chaque test construit un corpus synthétique minimal dans un dossier temporaire,
lance le lanceur en processus avec tools/bench/tests/fake_program.py comme
programme sous test, puis lit le code retour, report.json et les traces. Le
comparateur lui-même est testé en mémoire par test_compare.py.
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import pathlib
import shutil
import sys
import tempfile
import threading
import time
import unittest
from typing import Any
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
FAKE = HERE / "fake_program.py"
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402

# Attentes que remplit le corps complet de fake_program.py (body).
OPERATIONS = [
    {"op": "begin", "expect": {"depth": 1}},
    {"op": "exec", "sql": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)", "params": [1, "é"],
     "expect": {"affected": 1}},
    {"op": "commit", "expect": {"commit_outcome": "rolled_back",
                                "error": {"category": "constraint_violation", "constraint": "foreign_key",
                                          "phase": "commit", "sql_state": {"postgres": "23503"},
                                          "transient": False}}},
    {"op": "state", "expect": {"state": {"ledger_entry": {"order": "sequence", "columns": ["id", "label"],
                                                          "values": [[1, "é"]]}}}},
]


def fixture_case(case_id: str, *engines: str) -> dict:
    return {"id": case_id, "layer": case_id.partition(".")[0], "engines": list(engines), "operations": OPERATIONS}


# Corpus par défaut : un seul cas DBAL par moteur, que launch() rejoue en sélection complète.
CASES = {
    "dbal/t.both.json": fixture_case("dbal.t.both", "sqlite", "postgres"),
    "orm/t.orm.json": fixture_case("orm.t.orm", "sqlite", "postgres"),
}
# Cas en plus, écrits par les tests de sélection.
SELECTION_CASES = {
    "dbal/t.pg-only.json": fixture_case("dbal.t.pg-only", "postgres"),
    "dbal/a.first.json": fixture_case("dbal.a.first", "sqlite"),
    # « x-y.json » précède « x.json » dans l'ordre des fichiers, « dbal.x » précède « dbal.x-y ».
    "dbal/x-y.json": fixture_case("dbal.x-y", "sqlite"),
    "dbal/x.json": fixture_case("dbal.x", "sqlite"),
}
# Écart connu que produit le scénario divergent (affected observé à 2, attendu à 1).
GAP = {"engine": "sqlite", "layer": "dbal", "case": "dbal.t.both", "path": "/operations/1/expect/affected",
       "status": "mismatch", "observed": "2", "reason": "écart synthétique", "ticket": "DOCT-1"}
SECRET_DSN = "postgres://doctrust:motdepasse-synthetique@db:5432/test"
PG_URL = "postgres://doctrust@db:5432/test"  # URL synthétique, sans serveur derrière
DSN = run.DSN_ENV[0]


def ev(phase: str, event: str, data: Any, step: int | None = None, **extra: Any) -> str:
    """Ligne d'événement pour le scénario emit ; {case} est remplacé par le faux programme."""
    envelope: dict = {"v": 1, "case": "{case}", "phase": phase}
    if step is not None:
        envelope["step"] = step
    envelope.update(event=event, data=data)
    envelope.update(extra)
    return json.dumps(envelope)


START = ev("setup", "lifecycle", {"status": "start"})
END = ev("cleanup", "lifecycle", {"status": "end"})
TX0 = ev("run", "tx_state", {"depth": 0}, 0)


def alive(pid: int) -> bool:
    """Vrai si le processus tourne encore ; un zombie (Linux) compte comme arrêté."""
    stat = pathlib.Path(f"/proc/{pid}/stat")
    if stat.exists():
        try:
            return stat.read_text().rsplit(")", 1)[1].split()[0] != "Z"
        except OSError:
            return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


class LauncherTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        self.fixtures = self.tmp / "fixtures"
        for rel, case in CASES.items():
            self.write_case(rel, case)
        self.out = self.tmp / "out"
        hermetic.scrub_secrets(self)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write_case(self, rel: str, case: dict) -> None:
        path = self.fixtures / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(case), encoding="utf-8")

    def write_selection_corpus(self) -> None:
        for rel, case in SELECTION_CASES.items():
            self.write_case(rel, case)

    def launch(self, scenario: str | None, *extra: str, cases: tuple[str, ...] = (),
               engine: str = "sqlite", layer: str = "dbal", program: str | None = None,
               program_args: tuple[str, ...] | None = None, out: pathlib.Path | None = None,
               pg_url: str | None = PG_URL) -> tuple[int, str]:
        """Lance run.py en processus ; sous postgres, pg_url fixe ORM_TEST_POSTGRES_URL (None la retire)."""
        argv = ["contract", "--engine", engine, "--layer", layer,
                "--fixtures", str(self.fixtures), "--out", str(out or self.out),
                "--program", program or sys.executable]
        if program_args is None:
            program_args = (str(FAKE),) if scenario is None else (str(FAKE), scenario)
        for arg in program_args:
            argv.append(f"--program-arg={arg}")
        for case in cases:
            argv += ["--case", case]
        argv += list(extra)
        err = io.StringIO()
        with mock.patch.dict(os.environ), contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            if engine == "postgres" and pg_url is None:
                os.environ.pop(DSN, None)
            elif engine == "postgres":
                os.environ[DSN] = pg_url
            code = run.main(argv)
        return code, err.getvalue()

    def report(self, out: pathlib.Path | None = None) -> dict:
        return json.loads(((out or self.out) / "report.json").read_text(encoding="utf-8"))

    def only_case(self, out: pathlib.Path | None = None) -> dict:
        cases = self.report(out)["cases"]
        self.assertEqual(len(cases), 1, cases)
        return cases[0]

    def assert_trace(self, scenario: str, expected: str, code: int = 1, *extra: str) -> dict:
        got, err = self.launch(scenario, *extra)
        self.assertEqual(got, code, err)
        case = self.only_case()
        self.assertEqual(case["trace"], expected, case)
        return case

    def trace_lines(self, case_id: str = "dbal.t.both") -> list[str]:
        return (self.out / "traces" / f"{case_id}.jsonl").read_text(encoding="utf-8").splitlines()

    # --- trace conforme ------------------------------------------------------

    def test_complete_trace_is_kept_and_exit_zero(self) -> None:
        case = self.assert_trace("complete", "complete", 0)
        self.assertEqual(case["events"], 7)
        self.assertIsNone(case["problem"])
        self.assertEqual(case["exit_code"], 0)
        lines = self.trace_lines()
        self.assertEqual(len(lines), 7)
        self.assertEqual(json.loads(lines[0])["data"], {"status": "start"})
        self.assertIn("é", lines[5])
        report = self.report()
        self.assertIsNone(report["aborted"])
        self.assertEqual(report["summary"], {"cases": 1, "complete": 1, "abnormal": 0, "compared": True,
                                             "conforming": 1, "divergent": 0, "ignored": 0, "known": 0})
        self.assertEqual(case["status"], "conforming")
        self.assertEqual(case["comparison"]["verdict"], "conforming")
        self.assertIsNone(case["comparison"]["first_diff"])

    def test_line_written_in_pieces_is_reassembled(self) -> None:
        self.assertEqual(self.assert_trace("split", "complete", 0)["events"], 7)

    def test_crlf_line_endings_are_accepted(self) -> None:
        self.assertEqual(self.assert_trace("crlf", "complete", 0)["events"], 7)

    def test_events_are_read_while_the_program_runs(self) -> None:
        seen = threading.Event()
        original = run.TraceChecker.check

        def spy(checker: run.TraceChecker, raw: bytes) -> None:
            original(checker, raw)
            seen.set()

        outcome: dict = {}
        with mock.patch.object(run.TraceChecker, "check", spy):
            worker = threading.Thread(target=lambda: outcome.update(code=self.launch("slow")[0]))
            worker.start()
            self.assertTrue(seen.wait(1.5), "lifecycle start n'est pas validé pendant l'exécution")
            self.assertTrue(worker.is_alive(), "le programme (2,5 s) tourne encore")
            worker.join(15)
        self.assertEqual(outcome.get("code"), 0)

    # --- comparaison à l'attente ---------------------------------------------

    def test_complete_but_divergent_trace_fails_with_its_first_difference(self) -> None:
        case = self.assert_trace("divergent", "complete", 1)
        comparison = case["comparison"]
        self.assertEqual(comparison["verdict"], "divergent")
        first = comparison["first_diff"]
        self.assertEqual((first["path"], first["status"], first["step"]), ("/operations/1/expect/affected", "mismatch", 1))
        self.assertEqual((first["expected"], first["observed"]), ("1", "2"))
        self.assertEqual(case["status"], "divergent")
        self.assertEqual(self.report()["summary"], {"cases": 1, "complete": 1, "abnormal": 0, "compared": True,
                                                    "conforming": 0, "divergent": 1, "ignored": 0, "known": 0})

    def test_every_controlled_expectation_is_listed(self) -> None:
        statuses = {item["path"]: item["status"]
                    for item in self.assert_trace("complete", "complete", 0)["comparison"]["expectations"]}
        self.assertEqual(statuses["/operations/2/expect/error/sql_state/postgres"], "not_applicable")
        self.assertEqual(statuses["/operations/3/expect/state/ledger_entry"], "match")

    def test_sql_state_is_checked_under_postgres(self) -> None:
        code, err = self.launch("complete", engine="postgres")
        self.assertEqual(code, 0, err)
        statuses = {item["path"]: item["status"] for item in self.only_case()["comparison"]["expectations"]}
        self.assertEqual(statuses["/operations/2/expect/error/sql_state/postgres"], "match")

    def test_abnormal_trace_is_compared_on_its_valid_lines(self) -> None:
        case = self.assert_trace("partial", "partial")
        self.assertEqual(case["status"], "abnormal")
        comparison = case["comparison"]
        self.assertEqual(comparison["verdict"], "divergent")
        self.assertEqual(comparison["first_diff"]["path"], "/operations/1/expect/affected")
        self.assertEqual(comparison["first_diff"]["status"], "missing")
        statuses = {item["path"]: item["status"] for item in comparison["expectations"]}
        self.assertEqual(statuses["/operations/0/expect/depth"], "match")

    def test_case_without_operations_is_an_environment_error(self) -> None:
        self.write_case("dbal/t.both.json", {"id": "dbal.t.both", "layer": "dbal", "engines": ["sqlite"]})
        code, err = self.launch("complete")
        self.assertEqual(code, 3)
        self.assertIn("operations", err)

    def test_expectation_out_of_shape_is_an_environment_error(self) -> None:
        shapes = {
            "expect non objet": [1],
            "rows sans order": {"rows": {"columns": ["id"], "values": []}},
            "état non tabulaire": {"state": {"ledger_entry": [[1]]}},
            "state_one_of non liste": {"state_one_of": {"ledger_entry": {}}},
            "variante non indexée": {"error": {"category": "driver", "phase": "execute", "sql_state": "23505"}},
            "variante d'un moteur inconnu": {"error": {"category": "driver", "phase": "execute",
                                                       "sql_state": {"Postgres": "23505"}}},
            "variante au mauvais moteur": {"error": {"category": "driver", "phase": "execute",
                                                     "engine_code": {"postgres": "SQLITE_BUSY"}}},
            "variante vide": {"error": {"category": "driver", "phase": "execute", "sql_state": {}}},
            "variante non textuelle": {"error": {"category": "driver", "phase": "execute",
                                                 "sql_state": {"postgres": 23505}}},
            "état vide": {"state": {}},
            "alternative vide": {"state_one_of": [{}, {"ledger_entry": {"order": "sequence", "columns": ["id"],
                                                                         "values": []}}]},
        }
        for index, (name, expect) in enumerate(shapes.items()):
            with self.subTest(name):
                self.write_case("dbal/t.both.json", {"id": "dbal.t.both", "layer": "dbal", "engines": ["sqlite"],
                                                     "operations": [{"op": "x", "expect": expect}]})
                out = self.tmp / f"out-{index}"
                code, err = self.launch("complete", out=out)
                self.assertEqual(code, 3, err)
                self.assertIn("/operations/0/expect", err)
                self.assertFalse(out.exists(), "rien n'est lancé avant que le corpus soit lisible")

    # --- lignes invalides ----------------------------------------------------

    def assert_invalid(self, scenario: str, line: int, reason: str) -> None:
        case = self.assert_trace(scenario, "invalid")
        self.assertEqual(case["problem"]["line"], line, case)
        self.assertIn(reason, case["problem"]["reason"])
        self.assertEqual(case["events"], line - 1)

    def test_invalid_json_is_reported_with_its_line(self) -> None:
        self.assert_invalid("bad-json", 2, "JSON")

    def test_invalid_utf8_is_reported(self) -> None:
        self.assert_invalid("bad-utf8", 2, "UTF-8")

    def test_unknown_event_is_reported(self) -> None:
        self.assert_invalid("unknown-event", 2, "telemetry")

    def test_incomplete_error_data_is_reported(self) -> None:
        self.assert_invalid("missing-data", 2, "category")

    def test_foreign_case_id_is_reported(self) -> None:
        self.assert_invalid("foreign-case", 2, "dbal.autre.cas")

    def test_run_event_without_step_is_reported(self) -> None:
        self.assert_invalid("run-without-step", 2, "step")

    def test_event_after_end_is_reported(self) -> None:
        self.assert_invalid("after-end", 3, "end")

    def test_valid_lines_before_the_anomaly_are_kept(self) -> None:
        self.launch("bad-json")
        self.assertEqual(len(self.trace_lines()), 1)

    def test_each_envelope_and_data_rule_is_enforced(self) -> None:
        v_true = json.dumps({"v": True, "case": "{case}", "phase": "run", "step": 0,
                             "event": "tx_state", "data": {"depth": 0}})
        v_two = v_true.replace("true", "2")
        rules = [
            ("premier événement autre que start", [TX0], 1, "premier événement"),
            ("start hors setup", [ev("run", "lifecycle", {"status": "start"}, 0)], 1, "lifecycle start"),
            ("second start", [START, START], 2, "lifecycle start"),
            ("retour de phase", [START, TX0, ev("setup", "tx_state", {"depth": 0})], 3, "phase setup après run"),
            ("step décroissant", [START, ev("run", "tx_state", {"depth": 0}, 2), ev("run", "tx_state", {"depth": 0}, 1)],
             3, "step 1 après 2"),
            ("step hors run", [START, ev("setup", "tx_state", {"depth": 0}, 0)], 2, "step réservé"),
            ("end hors cleanup", [START, ev("run", "lifecycle", {"status": "end"}, 0)], 2, "lifecycle end"),
            ("champ d'enveloppe inconnu", [START, ev("run", "tx_state", {"depth": 0}, 0, extra=1)], 2,
             "champ d'enveloppe inconnu"),
            ("v booléen", [START, v_true], 2, "v vaut"),
            ("v à 2", [START, v_two], 2, "v vaut"),
            ("data non objet", [START, ev("run", "result", [1], 0)], 2, "data est un objet"),
            ("status inconnu", [START, ev("run", "lifecycle", {"status": "pause"}, 0)], 2, "status inconnu"),
            ("depth négatif", [START, ev("run", "tx_state", {"depth": -1}, 0)], 2, "depth"),
            ("depth booléen", [START, ev("run", "tx_state", {"depth": True}, 0)], 2, "depth"),
            ("result vide", [START, ev("run", "result", {}, 0)], 2, "result"),
            ("result inconnu", [START, ev("run", "result", {"rowz": []}, 0)], 2, "inconnu : rowz"),
            ("transient non booléen", [START, ev("run", "error", {"category": "x", "phase": "commit",
                                                                   "transient": "non"}, 0)], 2, "transient"),
            ("NaN", [START, ev("run", "result", {"affected": 1}, 0).replace("1}", "NaN}")], 2, "NaN"),
            ("clé en double", [START, '{"v": 1, "case": "autre.cas", "case": "{case}", "phase": "run", '
                                      '"step": 0, "event": "tx_state", "data": {"depth": 0}}'], 2, "clé en double"),
            ("entier géant", [START, "@huge"], 2, "JSON invalide"),
            ("imbrication profonde", [START, "@deep"], 2, "JSON invalide"),
        ]
        for index, (name, lines, line, reason) in enumerate(rules):
            with self.subTest(name):
                out = self.tmp / f"out-{index}"
                code, err = self.launch(None, program_args=(str(FAKE), "emit", *lines, END), out=out)
                self.assertEqual(code, 1, err)
                case = self.only_case(out)
                self.assertEqual(case["trace"], "invalid", case)
                self.assertEqual(case["problem"]["line"], line, case)
                self.assertIn(reason, case["problem"]["reason"])

    # --- sorties anormales ---------------------------------------------------

    def test_last_line_without_newline_is_truncated(self) -> None:
        case = self.assert_trace("truncated", "truncated")
        self.assertEqual(case["problem"]["line"], 2)

    def test_line_over_the_limit_is_oversized(self) -> None:
        case = self.assert_trace("oversized", "oversized", 1, "--max-line-bytes", "1024")
        self.assertEqual(case["problem"]["line"], 2)

    def test_exit_without_end_is_partial(self) -> None:
        case = self.assert_trace("partial", "partial")
        self.assertEqual(case["events"], 2)

    def test_non_zero_exit_is_failed_even_with_a_full_trace(self) -> None:
        case = self.assert_trace("failed", "failed")
        self.assertEqual(case["exit_code"], 3)

    @unittest.skipIf(os.name == "nt", "signal POSIX")
    def test_killed_process_is_reported(self) -> None:
        case = self.assert_trace("killed", "killed")
        self.assertEqual(case["signal"], 9)
        self.assertEqual(case["events"], 1)

    def timed(self, scenario: str, *extra: str) -> tuple[dict, float]:
        began = time.monotonic()
        case = self.assert_trace(scenario, "timeout", 1, "--timeout", "1", *extra)
        return case, time.monotonic() - began

    def test_timeout_is_reported_within_bounds(self) -> None:
        case, elapsed = self.timed("hang")
        self.assertLess(elapsed, 5)
        self.assertTrue(case["timed_out"])
        self.assertEqual(case["events"], 1)

    @unittest.skipIf(os.name == "nt", "contrôle du PID, POSIX")
    def test_timeout_reaps_the_process(self) -> None:
        pid_file = self.tmp / "pid"
        with mock.patch.dict(os.environ, {"FAKE_PID_FILE": str(pid_file)}):
            self.timed("hang")
        self.assertFalse(alive(int(pid_file.read_text(encoding="utf-8"))))

    def test_timeout_kills_descendants_holding_the_pipes(self) -> None:
        pid_file = self.tmp / "pid"
        with mock.patch.dict(os.environ, {"FAKE_PID_FILE": str(pid_file)}):
            case, elapsed = self.timed("grandchild")
        self.assertLess(elapsed, 5)
        self.assertEqual(case["events"], 1)
        if os.name != "nt":
            self.assertFalse(alive(int(pid_file.read_text(encoding="utf-8"))), "petit-enfant encore vivant")

    def test_timeout_in_the_middle_of_a_line_is_timeout(self) -> None:
        case, _ = self.timed("hang-mid-line")
        self.assertEqual(case["problem"]["line"], 2)
        self.assertIn("coupée", case["problem"]["reason"])

    def test_program_closing_stdout_then_hanging_is_a_timeout(self) -> None:
        case, elapsed = self.timed("close-stdout")
        self.assertLess(elapsed, 5)
        self.assertEqual(case["events"], 7)

    def test_stderr_flood_does_not_block_and_stays_out_of_the_trace(self) -> None:
        case = self.assert_trace("stderr-flood", "complete", 0, "--timeout", "20")
        self.assertGreater(case["stderr_bytes"], 1_000_000)
        log = (self.out / "stderr" / "dbal.t.both.log").read_text(encoding="utf-8")
        self.assertTrue(log.startswith("diagnostic "))
        self.assertNotIn("diagnostic", "\n".join(self.trace_lines()))

    # --- protocole d'appel ---------------------------------------------------

    def test_arguments_are_passed_literally_without_shell(self) -> None:
        tricky = "a b; echo pwned $HOME"
        code, err = self.launch(None, program_args=(str(FAKE), "echo-args", tricky))
        self.assertEqual(code, 0, err)
        log = (self.out / "stderr" / "dbal.t.both.log").read_text(encoding="utf-8")
        args = json.loads(log.splitlines()[0])
        self.assertEqual(args[0], tricky)
        self.assertEqual(pathlib.Path(args[args.index("--case") + 1]).name, "t.both.json")
        self.assertEqual(args[args.index("--engine") + 1], "sqlite")
        self.assertEqual(pathlib.Path(args[args.index("--fixtures") + 1]), self.fixtures)

    def test_cases_are_selected_by_layer_and_engine_sorted_by_id(self) -> None:
        self.write_selection_corpus()
        code, err = self.launch("complete")
        self.assertEqual(code, 0, err)
        self.assertEqual([c["id"] for c in self.report()["cases"]],
                         ["dbal.a.first", "dbal.t.both", "dbal.x", "dbal.x-y"])

    def test_postgres_selection_includes_engine_specific_cases(self) -> None:
        self.write_selection_corpus()
        code, err = self.launch("complete", engine="postgres")
        self.assertEqual(code, 0, err)
        self.assertEqual([c["id"] for c in self.report()["cases"]], ["dbal.t.both", "dbal.t.pg-only"])

    def test_orm_layer_is_refused_until_r45(self) -> None:
        code, err = self.launch("complete", layer="orm")
        self.assertEqual(code, 4, err)
        self.assertIn("R4.5", err)
        self.assertFalse(self.out.exists(), "aucun cas ORM n'est lancé")

    def test_postgres_without_its_url_is_an_environment_error(self) -> None:
        for index, url in enumerate((None, "", "  ")):
            with self.subTest(url=url):
                out = self.tmp / f"out-{index}"
                code, err = self.launch("complete", engine="postgres", pg_url=url, out=out)
                self.assertEqual(code, 3, err)
                self.assertIn(DSN, err)
                self.assertFalse(out.exists(), "rien n'est lancé sans base PostgreSQL")

    def test_case_needing_an_unsupported_capability_is_ignored(self) -> None:
        fault = dict(fixture_case("dbal.t.fault", "sqlite", "postgres"), requires=["transactions", "fault-injection"])
        self.write_case("dbal/t.fault.json", fault)
        code, err = self.launch("complete")
        self.assertEqual(code, 0, err)
        report = self.report()
        ignored = [case for case in report["cases"] if case["id"] == "dbal.t.fault"]
        self.assertEqual(len(ignored), 1, report["cases"])
        self.assertEqual(ignored[0]["status"], "ignored")
        self.assertEqual(ignored[0]["requires"], ["fault-injection"])
        self.assertIn("COMMIT", ignored[0]["reason"])
        self.assertFalse((self.out / "traces" / "dbal.t.fault.jsonl").exists(), "un cas ignoré n'est pas lancé")
        self.assertEqual((report["summary"]["cases"], report["summary"]["conforming"], report["summary"]["ignored"]),
                         (2, 1, 1), "un cas ignoré n'est jamais compté réussi")
        # Sous PostgreSQL, la capacité existe : le cas est lancé.
        out = self.tmp / "out-pg"
        code, err = self.launch("complete", engine="postgres", out=out)
        self.assertEqual(code, 0, err)
        self.assertEqual({case["id"]: case["status"] for case in self.report(out)["cases"]},
                         {"dbal.t.both": "conforming", "dbal.t.fault": "conforming"})

    def test_partial_selection_is_an_incomplete_report(self) -> None:
        self.write_selection_corpus()
        code, err = self.launch("complete", cases=("dbal.t.both",))
        self.assertEqual(code, 1, err)
        self.assertIn("rapport incomplet", err)
        report = self.report()
        self.assertEqual(report["selection"], {"mode": "partial", "cases": ["dbal.t.both"]})
        self.assertEqual(self.only_case()["status"], "conforming")

    def test_case_naming_the_whole_corpus_is_a_full_selection(self) -> None:
        # La sélection est jugée sur son contenu : nommer chaque cas du moteur couvre tout le corpus.
        code, err = self.launch("complete", cases=("dbal.t.both",))
        self.assertEqual(code, 0, err)
        self.assertEqual(self.report()["selection"], {"mode": "full", "cases": ["dbal.t.both"]})

    def test_all_ignored_cases_are_an_incomplete_report(self) -> None:
        self.write_case("dbal/t.both.json", dict(CASES["dbal/t.both.json"], requires=["fault-injection"]))
        code, err = self.launch("complete")
        self.assertEqual(code, 1, err)
        self.assertIn("rapport incomplet", err)
        self.assertIn("aucun cas contrôlé", err)
        self.assertEqual(self.only_case()["status"], "ignored")

    def test_summary_counts_follow_case_status(self) -> None:
        # « failed » : trace entière et attentes concordantes, puis code 3 ; « partial » : trace coupée et divergente.
        for scenario in ("failed", "partial"):
            with self.subTest(scenario):
                out = self.tmp / f"out-{scenario}"
                code, err = self.launch(scenario, out=out)
                self.assertEqual(code, 1, err)
                report = self.report(out)
                self.assertEqual(report["cases"][0]["status"], "abnormal")
                summary = report["summary"]
                self.assertEqual((summary["conforming"], summary["divergent"], summary["abnormal"]), (0, 0, 1),
                                 "un cas anormal n'est compté ni conforme ni divergent")
                self.assertEqual(summary["conforming"] + summary["divergent"] + summary["abnormal"]
                                 + summary["ignored"], summary["cases"])

    def test_report_states_the_selection_and_the_environment(self) -> None:
        with mock.patch.dict(os.environ, {DSN: SECRET_DSN}):
            code, err = self.launch("complete")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual(report["schema_version"], 3)
        self.assertEqual(report["selection"], {"mode": "full", "cases": ["dbal.t.both"]})
        self.assertIsNone(report["known_gaps"], "sans --known-gaps, aucun écart n'est connu")
        environment = report["environment"]
        self.assertEqual(set(environment), {"os", "os_release", "machine", "python", "program_sha256", "postgres_url"})
        program = pathlib.Path(shutil.which(sys.executable) or sys.executable)
        self.assertEqual(environment["program_sha256"], hashlib.sha256(program.read_bytes()).hexdigest())
        self.assertEqual(environment["postgres_url"], "fournie")
        self.assertNotIn("motdepasse", (self.out / "report.json").read_text(encoding="utf-8"))

    def test_report_problem_detects_missing_duplicate_foreign_or_empty_cases(self) -> None:
        launched = {"id": "dbal.a", "status": "conforming", "comparison": {"checked": 3}}
        ignored = {"id": "dbal.b", "status": "ignored", "reason": "capacité absente"}
        self.assertIsNone(run.report_problem({"cases": [launched, ignored]}, ["dbal.a", "dbal.b"]))
        problems = {
            "cas absent": ([launched], "dbal.b"),
            "cas en double": ([launched, launched, ignored], "dbal.a"),
            "cas intrus": ([launched, ignored, dict(launched, id="dbal.z")], "dbal.z"),
            "rien de contrôlé": ([dict(launched, comparison={"checked": 0}), ignored], "dbal.a"),
            "sans comparaison": ([dict(launched, comparison=None), ignored], "dbal.a"),
            "sans statut": ([{key: value for key, value in launched.items() if key != "status"}, ignored], "dbal.a"),
            "statut inconnu": ([dict(launched, status="ok"), ignored], "dbal.a"),
            "ignoré sans raison": ([launched, dict(ignored, reason="")], "dbal.b"),
            "tous ignorés": ([dict(ignored, id="dbal.a"), ignored], "ignorés"),
        }
        for name, (cases, culprit) in problems.items():
            with self.subTest(name):
                problem = run.report_problem({"cases": cases}, ["dbal.a", "dbal.b"])
                self.assertIsNotNone(problem)
                self.assertIn(culprit, problem)
        for report in ({"cases": "x"}, {"cases": ["x"]}, {}, []):
            with self.subTest(report=report):
                self.assertIsNotNone(run.report_problem(report, ["dbal.a"]))

    # --- écarts connus (--known-gaps) ----------------------------------------

    def known_gaps(self, *entries: dict, document: Any = None) -> pathlib.Path:
        """Écrit un fichier d'écarts connus ; document (objet ou texte brut) remplace son contenu entier."""
        path = self.tmp / "known-gaps.json"
        content = {"schema_version": 1, "gaps": list(entries)} if document is None else document
        path.write_text(content if isinstance(content, str) else json.dumps(content), encoding="utf-8")
        return path

    def test_declared_known_gap_stays_divergent_and_exits_zero(self) -> None:
        gaps = self.known_gaps(GAP)
        code, err = self.launch("divergent", "--known-gaps", str(gaps))
        self.assertEqual(code, 0, err)
        case = self.only_case()
        self.assertEqual(case["status"], "divergent", "un écart connu reste un écart")
        self.assertEqual(case["known_gap"], {"path": GAP["path"], "status": "mismatch", "observed": "2",
                                             "reason": GAP["reason"], "ticket": "DOCT-1"})
        report = self.report()
        self.assertEqual((report["summary"]["divergent"], report["summary"]["known"]), (1, 1))
        self.assertEqual(report["known_gaps"], {"file": str(gaps), "sha256": hashlib.sha256(gaps.read_bytes()).hexdigest(),
                                                "matched": ["dbal.t.both"], "unmatched": []})

    def test_resolved_known_gap_fails_until_it_is_removed(self) -> None:
        gaps = self.known_gaps(GAP)
        code, err = self.launch("complete", "--known-gaps", str(gaps))
        self.assertEqual(code, 1, err)
        self.assertIn("écart connu non retrouvé", err)
        self.assertIn(str(gaps), err)
        self.assertEqual(self.only_case()["status"], "conforming")
        unmatched = self.report()["known_gaps"]["unmatched"]
        self.assertEqual([entry["id"] for entry in unmatched], ["dbal.t.both"])
        self.assertIn("résolu", unmatched[0]["reason"])

    def test_known_gap_does_not_cover_another_difference(self) -> None:
        # Même chemin, mais autre statut ou autre valeur observée : une régression au même endroit n'est pas admise.
        scenarios = {
            "autre chemin": ("divergent", dict(GAP, path="/operations/3/expect/state"), "écart différent"),
            "autre statut": ("divergent", dict(GAP, status="missing", observed=None), "écart différent"),
            "autre valeur observée": ("divergent", dict(GAP, observed="3"), "écart différent"),
            "trace anormale": ("partial", GAP, "anormale"),
        }
        for index, (name, (scenario, gap, reason)) in enumerate(scenarios.items()):
            with self.subTest(name):
                out = self.tmp / f"out-{index}"
                code, err = self.launch(scenario, "--known-gaps", str(self.known_gaps(gap)), out=out)
                self.assertEqual(code, 1, err)
                self.assertNotIn("known_gap", self.only_case(out))
                unmatched = self.report(out)["known_gaps"]["unmatched"]
                self.assertEqual(len(unmatched), 1, unmatched)
                self.assertIn(reason, unmatched[0]["reason"])

    def test_known_gap_covers_a_single_difference_only(self) -> None:
        # Le premier écart est bien celui déclaré, mais l'état final diverge aussi : deux écarts.
        operations = [*OPERATIONS[:3], {"op": "state", "expect": {"state": {"ledger_entry": {
            "order": "sequence", "columns": ["id", "label"], "values": [[1, "x"]]}}}}]
        self.write_case("dbal/t.both.json", dict(CASES["dbal/t.both.json"], operations=operations))
        code, err = self.launch("divergent", "--known-gaps", str(self.known_gaps(GAP)))
        self.assertEqual(code, 1, err)
        case = self.only_case()
        self.assertEqual((case["comparison"]["first_diff"]["path"], case["comparison"]["diverging"]), (GAP["path"], 2))
        self.assertNotIn("known_gap", case)
        self.assertIn("2 écarts", self.report()["known_gaps"]["unmatched"][0]["reason"])

    def test_known_gap_of_another_engine_does_not_apply(self) -> None:
        code, err = self.launch("divergent", "--known-gaps", str(self.known_gaps(dict(GAP, engine="postgres"))))
        self.assertEqual(code, 1, err)
        self.assertNotIn("known_gap", self.only_case())
        self.assertEqual({key: self.report()["known_gaps"][key] for key in ("matched", "unmatched")},
                         {"matched": [], "unmatched": []})

    def test_known_gap_of_an_unselected_case_is_not_evaluated(self) -> None:
        self.write_selection_corpus()
        gaps = self.known_gaps(GAP, dict(GAP, case="dbal.a.first"))
        code, err = self.launch("divergent", "--known-gaps", str(gaps), cases=("dbal.t.both",))
        self.assertEqual(code, 1, err)
        self.assertIn("rapport incomplet", err)
        self.assertEqual({key: self.report()["known_gaps"][key] for key in ("matched", "unmatched")},
                         {"matched": ["dbal.t.both"], "unmatched": []})

    def test_known_gaps_file_is_checked_before_any_launch(self) -> None:
        self.write_case("dbal/t.fault.json", dict(fixture_case("dbal.t.fault", "sqlite", "postgres"),
                                                  requires=["fault-injection"]))
        self.write_case("dbal/t.pg-only.json", fixture_case("dbal.t.pg-only", "postgres"))
        without_ticket = {key: value for key, value in GAP.items() if key != "ticket"}
        defects: dict[str, Any] = {
            "fichier absent": None,
            "JSON invalide": "{",
            "constante non standard": '{"schema_version": 1, "gaps": [], "x": NaN}',
            "clé JSON en double": '{"schema_version": 1, "schema_version": 1, "gaps": []}',
            "pas un objet": [],
            "mauvaise version": {"schema_version": 2, "gaps": []},
            "clé de document inconnue": {"schema_version": 1, "gaps": [], "extra": 1},
            "gaps non liste": {"schema_version": 1, "gaps": {}},
            "entrée non objet": {"schema_version": 1, "gaps": ["x"]},
            "clé d'entrée inconnue": {"schema_version": 1, "gaps": [dict(GAP, extra=1)]},
            "clé d'entrée manquante": {"schema_version": 1, "gaps": [without_ticket]},
            "moteur inconnu": {"schema_version": 1, "gaps": [dict(GAP, engine="mysql")]},
            "couche inconnue": {"schema_version": 1, "gaps": [dict(GAP, layer="http")]},
            "raison vide": {"schema_version": 1, "gaps": [dict(GAP, reason=" ")]},
            "ticket mal formé": {"schema_version": 1, "gaps": [dict(GAP, ticket="doct-1")]},
            "ticket suivi d'un saut de ligne": {"schema_version": 1, "gaps": [dict(GAP, ticket="DOCT-1\n")]},
            "statut inconnu": {"schema_version": 1, "gaps": [dict(GAP, status="match")]},
            "observé non textuel": {"schema_version": 1, "gaps": [dict(GAP, observed=2)]},
            "chemin hors des opérations": {"schema_version": 1, "gaps": [dict(GAP, path="/fixture")]},
            "opération absente du cas": {"schema_version": 1, "gaps": [dict(GAP, path="/operations/9/expect/affected")]},
            "attente absente du cas": {"schema_version": 1, "gaps": [dict(GAP, path="/operations/1/expect/rowz")]},
            "imbrication trop profonde": '{"schema_version": 1, "gaps": ' + "[" * 100_000 + "]" * 100_000 + "}",
            "doublon": {"schema_version": 1, "gaps": [GAP, dict(GAP, reason="autre")]},
            "cas absent du corpus": {"schema_version": 1, "gaps": [dict(GAP, case="dbal.t.absent")]},
            "cas d'un autre moteur": {"schema_version": 1, "gaps": [dict(GAP, case="dbal.t.pg-only")]},
            "cas ignoré par le moteur": {"schema_version": 1, "gaps": [dict(GAP, case="dbal.t.fault")]},
        }
        for index, (name, document) in enumerate(defects.items()):
            with self.subTest(name):
                path = self.tmp / "absent.json" if document is None else self.known_gaps(document=document)
                out = self.tmp / f"out-{index}"
                code, err = self.launch("divergent", "--known-gaps", str(path), out=out)
                self.assertEqual(code, 3, err)
                self.assertIn("--known-gaps", err)
                self.assertFalse(out.exists(), "rien n'est lancé sur une liste d'écarts invalide")

    def test_versioned_known_gaps_match_the_corpus(self) -> None:
        # La liste versionnée se charge contre le vrai corpus : un cas renommé ou ignoré la rend invalide.
        root = HERE.parents[2]
        for engine in run.ENGINES:
            with self.subTest(engine=engine):
                cases = run.select_cases(root / "contracts" / "fixtures", "dbal", engine)
                gaps = run.load_known_gaps(root / "tools" / "bench" / "known-gaps.json", engine, "dbal", cases)
                self.assertTrue(all(gap["reason"] for gap in gaps.values()), gaps)

    def test_default_program_is_the_conformance_binary(self) -> None:
        argv = ["contract", "--engine", "sqlite", "--layer", "dbal", "--fixtures", str(self.fixtures),
                "--out", str(self.out)]
        err = io.StringIO()
        # Depuis un dossier vide : le binaire par défaut se cherche relativement au dossier courant.
        with contextlib.chdir(self.tmp), contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            code = run.main(argv)
        self.assertEqual(code, 3, err.getvalue())
        self.assertIn("target/debug/doctrust-conformance", err.getvalue())

    def test_report_records_the_program_as_given(self) -> None:
        code, err = self.launch("complete")
        self.assertEqual(code, 0, err)
        report = self.report()
        self.assertEqual(report["program"], [sys.executable, str(FAKE), "complete"])
        self.assertEqual((report["engine"], report["layer"]), ("sqlite", "dbal"))

    # --- secrets -------------------------------------------------------------

    def test_secrets_from_the_environment_never_reach_the_outputs(self) -> None:
        # PYTHONIOENCODING impose au faux programme la page de code de Windows, même sous Linux :
        # son diagnostic doit rester en UTF-8, comme celui du vrai programme.
        with mock.patch.dict(os.environ, {"ORM_TEST_POSTGRES_URL": SECRET_DSN, "PYTHONIOENCODING": "cp1252"}):
            code, err = self.launch("echo-env")
        self.assertEqual(code, 1, err)
        case = self.only_case()
        self.assertEqual(case["trace"], "invalid")
        self.assertEqual(case["problem"]["line"], 2)
        self.assertIn("secret", case["problem"]["reason"])
        log = (self.out / "stderr" / "dbal.t.both.log").read_text(encoding="utf-8")
        self.assertIn("connexion refusée : ***", log)
        for path in self.out.rglob("*"):
            if path.is_file():
                self.assertNotIn(b"motdepasse", path.read_bytes(), path)
        self.assertNotIn("motdepasse", err)

    def test_secrets_in_program_arguments_are_refused(self) -> None:
        forms = ["postgres://u:p@h/db", "postgresql://u@h/db?password=s3cret", "host=h user=u password=s3cret",
                 "--db-password=s3cret", "Authorization: Bearer abc.def"]
        for index, form in enumerate(forms):
            with self.subTest(form):
                code, err = self.launch(None, program_args=(str(FAKE), "complete", form),
                                        out=self.tmp / f"out-{index}")
                self.assertEqual(code, 2)
                self.assertIn("environnement", err)
                self.assertNotIn("s3cret", err)
                self.assertFalse((self.tmp / f"out-{index}").exists())

    def test_value_of_a_secret_variable_is_refused_in_arguments(self) -> None:
        with mock.patch.dict(os.environ, {"DOCTRUST_DB_PASSWORD": "valeur-secrete"}):
            code, err = self.launch(None, program_args=(str(FAKE), "complete", "x=valeur-secrete"))
        self.assertEqual(code, 2)
        self.assertNotIn("valeur-secrete", err)

    # --- codes retour --------------------------------------------------------

    def test_case_requires_must_be_a_list_of_capabilities(self) -> None:
        self.write_case("dbal/t.both.json", dict(fixture_case("dbal.t.both", "sqlite"), requires="fault-injection"))
        code, err = self.launch("complete")
        self.assertEqual(code, 3, err)
        self.assertIn("requires", err)

    def test_unknown_case_is_a_usage_error(self) -> None:
        code, err = self.launch("complete", cases=("dbal.absent",))
        self.assertEqual(code, 2)
        self.assertIn("dbal.absent", err)

    def test_non_empty_out_is_a_usage_error(self) -> None:
        self.out.mkdir()
        (self.out / "ancien.txt").write_text("run précédent", encoding="utf-8")
        code, err = self.launch("complete")
        self.assertEqual(code, 2)
        self.assertIn("vide", err)

    def test_non_finite_timeout_is_a_usage_error(self) -> None:
        for value in ("nan", "inf", "0"):
            with self.subTest(value):
                code, _ = self.launch("complete", "--timeout", value)
                self.assertEqual(code, 2)

    def test_missing_program_is_an_environment_error(self) -> None:
        code, err = self.launch("complete", program=str(self.tmp / "absent"))
        self.assertEqual(code, 3)
        self.assertIn("programme", err)

    @unittest.skipIf(os.name == "nt", "format exécutable POSIX")
    def test_launch_failure_is_an_environment_error_with_a_report(self) -> None:
        broken = self.tmp / "broken"
        broken.write_bytes(b"\x00\x01 pas un executable\n")
        broken.chmod(0o755)
        gaps = self.known_gaps(GAP)
        code, err = self.launch(None, "--known-gaps", str(gaps), program=str(broken), program_args=())
        self.assertEqual(code, 3, err)
        report = self.report()
        self.assertIn("non lançable", report["aborted"])
        self.assertEqual(report["known_gaps"]["file"], str(gaps), "le rapport partiel situe aussi la liste")

    @unittest.skipUnless(os.name == "nt", "cmd.exe n'existe que sous Windows")
    def test_batch_program_is_refused_on_windows(self) -> None:
        script = self.tmp / "programme.cmd"
        script.write_text("@echo off\n", encoding="utf-8")
        code, err = self.launch(None, program=str(script), program_args=())
        self.assertEqual(code, 2)
        self.assertIn("cmd.exe", err)

    def test_missing_fixtures_is_an_environment_error(self) -> None:
        self.fixtures = self.tmp / "nulle-part"
        code, err = self.launch("complete")
        self.assertEqual(code, 3)
        self.assertIn("fixtures", err)

    def test_case_id_must_match_its_path(self) -> None:
        self.write_case("dbal/copie.json", {"id": "dbal.t.both", "layer": "dbal", "engines": ["sqlite"]})
        code, err = self.launch("complete")
        self.assertEqual(code, 3)
        self.assertIn("dbal/t.both.json", err)

    def test_endurance_and_compare_are_not_available_yet(self) -> None:
        for command in ("endurance", "compare"):
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                code = run.main([command, "--out", str(self.out)])
            self.assertEqual(code, 4, command)
            self.assertIn("X1.4", err.getvalue())

    def test_missing_command_is_a_usage_error(self) -> None:
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(run.main([]), 2)

    def test_internal_error_has_its_own_exit_code(self) -> None:
        with mock.patch.object(run, "run_case", side_effect=RuntimeError("panne simulée")):
            code, err = self.launch("complete")
        self.assertEqual(code, 70)
        self.assertIn("panne simulée", err)


if __name__ == "__main__":
    unittest.main()
