"""Tests du comparateur de tools/bench/run.py (docs/reference-php-et-memoire.md § X1.2, point 2).

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur).
Les traces sont synthétiques et construites en mémoire : aucun programme ni moteur
n'est lancé. Chaque test appelle run.compare_case sur un cas minimal.
"""

from __future__ import annotations

import json
import pathlib
import sys
import unittest
from typing import Any

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import run  # noqa: E402

CASE_ID = "dbal.t.compare"
DSN = "postgres://doctrust:motdepasse-synthetique@db:5432/test"


def ev(step: int, event: str, data: Any, phase: str = "run") -> dict:
    envelope: dict = {"v": 1, "case": CASE_ID, "phase": phase}
    if phase == "run":
        envelope["step"] = step
    envelope.update(event=event, data=data)
    return envelope


def rows(values: list, columns: tuple[str, ...] = ("id", "label"), order: str = "sequence") -> dict:
    """Attente de lignes, au format de case.schema.json."""
    return {"order": order, "columns": list(columns), "values": values}


def seen(values: list, columns: tuple[str, ...] = ("id", "label")) -> dict:
    """Lignes observées, au format des événements v1 (sans order)."""
    return {"columns": list(columns), "values": values}


CONSTRAINT = {"category": "constraint_violation", "constraint": "unique", "phase": "execute"}


class CompareTest(unittest.TestCase):
    def compare(self, operations: list[dict], events: list[dict], engine: str = "sqlite",
                secrets: tuple[str, ...] = ()) -> dict:
        start = {"v": 1, "case": CASE_ID, "phase": "setup", "event": "lifecycle", "data": {"status": "start"}}
        end = {"v": 1, "case": CASE_ID, "phase": "cleanup", "event": "lifecycle", "data": {"status": "end"}}
        case = {"id": CASE_ID, "operations": operations}
        return run.compare_case(case, engine, [start, *events, end], list(secrets))

    def entry(self, comparison: dict, path: str) -> dict:
        found = [item for item in comparison["expectations"] if item["path"] == path]
        self.assertEqual(len(found), 1, (path, comparison["expectations"]))
        return found[0]

    def status(self, comparison: dict, path: str) -> str:
        return self.entry(comparison, path)["status"]

    def assert_first(self, comparison: dict, path: str, status: str) -> dict:
        first = comparison["first_diff"]
        self.assertIsNotNone(first, comparison)
        self.assertEqual((first["path"], first["status"]), (path, status), first)
        self.assertEqual(comparison["verdict"], "divergent")
        return first

    def assert_conforming(self, comparison: dict) -> None:
        self.assertEqual(comparison["verdict"], "conforming", comparison)
        self.assertIsNone(comparison["first_diff"])
        self.assertEqual(comparison["diverging"], 0)

    # --- trace conforme ------------------------------------------------------

    def test_conforming_trace_lists_every_checked_expectation(self) -> None:
        operations = [
            {"op": "begin", "expect": {"depth": 1}},
            {"op": "exec", "expect": {"affected": 1}},
            {"op": "query", "expect": {"rows": rows([[1, "un"]]), "key": 1}},
            {"op": "commit", "expect": {"depth": 0, "commit_outcome": "committed"}},
            {"op": "close"},
            {"op": "acquire", "expect": {"connection": "available"}},
            {"op": "state", "expect": {"state": {"ledger_entry": rows([[1, "un"]])}}},
        ]
        events = [
            ev(0, "tx_state", {"depth": 1}),
            ev(1, "result", {"affected": 1}),
            ev(2, "result", {"rows": seen([[1, "un"]]), "key": 1}),
            ev(3, "result", {"commit_outcome": "committed"}),
            ev(3, "tx_state", {"depth": 0}),
            ev(5, "result", {"connection": "available"}),
            ev(6, "db_state", {"state": {"ledger_entry": seen([[1, "un"]])}}),
        ]
        comparison = self.compare(operations, events)
        self.assert_conforming(comparison)
        self.assertEqual(comparison["checked"], 8)
        self.assertEqual({item["status"] for item in comparison["expectations"]}, {"match"})
        self.assertEqual([item["path"] for item in comparison["expectations"]], [
            "/operations/0/expect/depth",
            "/operations/1/expect/affected",
            "/operations/2/expect/key",
            "/operations/2/expect/rows",
            "/operations/3/expect/commit_outcome",
            "/operations/3/expect/depth",
            "/operations/5/expect/connection",
            "/operations/6/expect/state/ledger_entry",
        ])

    # --- lignes --------------------------------------------------------------

    def test_sequence_compares_the_order(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([[1, "un"], [2, "deux"]])}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[2, "deux"], [1, "un"]])})])
        first = self.assert_first(comparison, "/operations/0/expect/rows/values/0", "mismatch")
        self.assertEqual(first["expected"], '[1, "un"]')
        self.assertEqual(first["observed"], '[2, "deux"]')
        self.assertEqual(first["step"], 0)
        self.assertEqual(self.status(comparison, "/operations/0/expect/rows"), "mismatch")

    def test_sequence_reports_missing_and_extra_rows(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([[1, "un"], [2, "deux"]])}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[1, "un"]])})])
        self.assert_first(comparison, "/operations/0/expect/rows/values/1", "missing")
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[1, "un"], [2, "deux"], [3, "x"]])})])
        # Aucune ligne attendue à l'indice 2 : le chemin désigne le tableau, l'indice va au motif.
        first = self.assert_first(comparison, "/operations/0/expect/rows/values", "mismatch")
        self.assertIn("ligne observée 2 en trop", first["reason"])
        self.assertIsNone(first["expected"])
        self.assertEqual(first["observed"], '[3, "x"]')

    def test_multiset_ignores_the_order(self) -> None:
        expected = rows([[1, "un"], [1, "un"], [2, "deux"]], order="multiset")
        operations = [{"op": "query", "expect": {"rows": expected}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[2, "deux"], [1, "un"], [1, "un"]])})])
        self.assert_conforming(comparison)

    def test_multiset_keeps_duplicates(self) -> None:
        expected = rows([[1, "un"], [1, "un"], [2, "deux"]], order="multiset")
        operations = [{"op": "query", "expect": {"rows": expected}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[2, "deux"], [1, "un"], [2, "deux"]])})])
        self.assert_first(comparison, "/operations/0/expect/rows/values/1", "missing")
        operations = [{"op": "query", "expect": {"rows": rows([[1, "un"]], order="multiset")}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[1, "un"], [1, "un"]])})])
        first = self.assert_first(comparison, "/operations/0/expect/rows/values", "mismatch")
        self.assertIn("en trop", first["reason"])
        self.assertEqual(first["observed"], '[1, "un"]')

    def test_canonical_values_are_compared_strictly(self) -> None:
        different = [
            (1, 1.0), (True, 1), (1, True), (0, False), ("1", 1),
            ({"decimal": "1.50"}, {"decimal": "1.5"}),
            ({"null": "text"}, {"null": "integer"}),
            ({"null": "text"}, "text"),
            ({"float": "NaN"}, {"float": "-0"}),
            ([1], [1.0]),
            (0.0, -0.0),  # -0.0 nu n'est pas canonique : même règle qu'en multiset
        ]
        for expected, observed in different:
            with self.subTest(expected=expected, observed=observed):
                operations = [{"op": "query", "expect": {"rows": rows([[expected]], columns=("v",))}}]
                comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[observed]], columns=("v",))})])
                self.assert_first(comparison, "/operations/0/expect/rows/values/0", "mismatch")
        for value in (1, 1.5, True, "é", {"decimal": "1.50"}, {"null": "text"}, {"bytes": "AAE="}):
            with self.subTest(same=value):
                operations = [{"op": "query", "expect": {"rows": rows([[value]], columns=("v",)), "key": value}}]
                events = [ev(0, "result", {"rows": seen([[value]], columns=("v",)), "key": value})]
                self.assert_conforming(self.compare(operations, events))

    def test_multiset_keeps_canonical_types_apart(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([[1], [True]], columns=("v",), order="multiset")}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([[True], [1.0]], columns=("v",))})])
        self.assert_first(comparison, "/operations/0/expect/rows/values/0", "missing")

    def test_columns_omitted_on_an_empty_result_are_missing(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([], columns=("id",))}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": {"values": []}})])
        first = self.assert_first(comparison, "/operations/0/expect/rows/columns", "missing")
        self.assertEqual(first["expected"], '["id"]')
        self.assertIsNone(first["observed"])

    def test_columns_are_compared_in_order(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([])}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": seen([], columns=("label", "id"))})])
        self.assert_first(comparison, "/operations/0/expect/rows/columns", "mismatch")

    def test_rows_without_result_are_missing(self) -> None:
        operations = [{"op": "query", "expect": {"rows": rows([])}}]
        comparison = self.compare(operations, [ev(0, "result", {"affected": 0})])
        self.assert_first(comparison, "/operations/0/expect/rows", "missing")

    def test_rows_observed_out_of_shape(self) -> None:
        # check_result ne contrôle pas la forme de rows : le comparateur la constate.
        operations = [{"op": "query", "expect": {"rows": rows([[1, "un"]])}}]
        comparison = self.compare(operations, [ev(0, "result", {"rows": [[1, "un"]]})])
        first = self.assert_first(comparison, "/operations/0/expect/rows", "mismatch")
        self.assertIn("{columns, values}", first["reason"])
        comparison = self.compare(operations, [ev(0, "result", {"rows": {"columns": ["id", "label"]}})])
        self.assert_first(comparison, "/operations/0/expect/rows/values", "missing")
        # values observé mais hors forme : écart, et non « non observé ».
        comparison = self.compare(operations, [ev(0, "result", {"rows": {"columns": ["id", "label"], "values": {}}})])
        self.assert_first(comparison, "/operations/0/expect/rows/values", "mismatch")

    # --- état final ----------------------------------------------------------

    def test_state_compares_only_the_expected_tables(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"order_line": rows([[1, 10]], columns=("id", "order_id"))}}}]
        state = {"order_line": seen([[1, 10]], columns=("id", "order_id")),
                 "customer": seen([[7, "x"]])}
        self.assert_conforming(self.compare(operations, [ev(0, "db_state", {"state": state})]))

    def test_expected_table_absent_from_the_state_is_missing(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"ledger_entry": rows([])}}}]
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"customer": seen([])}})])
        self.assert_first(comparison, "/operations/0/expect/state/ledger_entry", "missing")

    def test_state_rows_differences_point_to_the_row(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"ledger_entry": rows([[1, "un"]])}}}]
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"ledger_entry": seen([[1, "deux"]])}})])
        self.assert_first(comparison, "/operations/0/expect/state/ledger_entry/values/0", "mismatch")

    def test_state_without_db_state_is_missing(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"ledger_entry": rows([])}}}]
        self.assert_first(self.compare(operations, []), "/operations/0/expect/state", "missing")

    def test_state_one_of_accepts_any_listed_state(self) -> None:
        alternatives = [{"ledger_entry": rows([])}, {"ledger_entry": rows([[1, "un"]])}]
        operations = [{"op": "state", "expect": {"state_one_of": alternatives}}]
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"ledger_entry": seen([[1, "un"]])}})])
        self.assert_conforming(comparison)
        self.assertEqual(self.status(comparison, "/operations/0/expect/state_one_of"), "match")
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"ledger_entry": seen([[2, "deux"]])}})])
        first = self.assert_first(comparison, "/operations/0/expect/state_one_of", "mismatch")
        self.assertIn("aucun des 2", first["reason"])

    def test_state_one_of_mismatch_carries_its_excerpts(self) -> None:
        alternatives = [{"ledger_entry": rows([])}, {"ledger_entry": rows([[1, "un"]])}]
        operations = [{"op": "state", "expect": {"state_one_of": alternatives}}]
        state = {"ledger_entry": seen([[2, "deux"]]), "customer": seen([[7, "table-en-plus"]])}
        first = self.assert_first(self.compare(operations, [ev(0, "db_state", {"state": state})]),
                                  "/operations/0/expect/state_one_of", "mismatch")
        self.assertEqual(json.loads(first["expected"]), alternatives)
        # L'observé est restreint aux tables que nomment les états admis : une table en plus est ignorée.
        self.assertEqual(json.loads(first["observed"]), {"ledger_entry": seen([[2, "deux"]])})

    def test_state_one_of_without_db_state_is_missing(self) -> None:
        alternatives = [{"ledger_entry": rows([])}, {"ledger_entry": rows([[1, "un"]])}]
        comparison = self.compare([{"op": "state", "expect": {"state_one_of": alternatives}}], [])
        first = self.assert_first(comparison, "/operations/0/expect/state_one_of", "missing")
        self.assertEqual(json.loads(first["expected"]), alternatives)
        self.assertIsNone(first["observed"])

    def test_state_one_of_reports_a_missing_table(self) -> None:
        alternatives = [{"ledger_entry": rows([])}, {"ledger_entry": rows([[1, "un"]])}]
        operations = [{"op": "state", "expect": {"state_one_of": alternatives}}]
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"customer": seen([])}})])
        first = self.assert_first(comparison, "/operations/0/expect/state_one_of", "mismatch")
        self.assertIn("/ledger_entry : table absente", first["reason"])
        self.assertEqual(json.loads(first["observed"]), {})

    # --- attentes scalaires --------------------------------------------------

    def test_scalar_expectations(self) -> None:
        cases = [
            ("affected", "result", 1, 2),
            ("key", "result", 103, "103"),
            ("connection", "result", "available", "replaced"),
            ("commit_outcome", "result", "committed", "unknown"),
            ("depth", "tx_state", 1, 2),
        ]
        for field, event, good, bad in cases:
            operations = [{"op": "x", "expect": {field: good}}]
            path = f"/operations/0/expect/{field}"
            with self.subTest(field=field, outcome="match"):
                self.assert_conforming(self.compare(operations, [ev(0, event, {field: good})]))
            with self.subTest(field=field, outcome="mismatch"):
                first = self.assert_first(self.compare(operations, [ev(0, event, {field: bad})]), path, "mismatch")
                self.assertEqual(first["expected"], json.dumps(good))
                self.assertEqual(first["observed"], json.dumps(bad))
            with self.subTest(field=field, outcome="missing"):
                first = self.assert_first(self.compare(operations, []), path, "missing")
                self.assertIsNone(first["observed"])

    def test_depth_is_the_last_observed_in_the_step(self) -> None:
        operations = [{"op": "rollback", "expect": {"depth": 0}}]
        comparison = self.compare(operations, [ev(0, "tx_state", {"depth": 1}), ev(0, "tx_state", {"depth": 0})])
        self.assertEqual(self.status(comparison, "/operations/0/expect/depth"), "match")
        self.assert_first(comparison, "/operations/0", "unexpected")

    # --- erreurs -------------------------------------------------------------

    def test_error_is_compared_field_by_field(self) -> None:
        operations = [{"op": "exec", "expect": {"error": {**CONSTRAINT, "transient": False}}}]
        observed = {**CONSTRAINT, "transient": False, "message": "doublon"}
        comparison = self.compare(operations, [ev(0, "error", observed)])
        self.assert_conforming(comparison)
        self.assertEqual([item["path"] for item in comparison["expectations"]], [
            "/operations/0/expect/error/category",
            "/operations/0/expect/error/phase",
            "/operations/0/expect/error/constraint",
            "/operations/0/expect/error/transient",
        ])
        for field, bad in (("category", "driver"), ("phase", "commit"), ("constraint", "foreign_key"),
                           ("transient", True)):
            with self.subTest(field=field):
                comparison = self.compare(operations, [ev(0, "error", {**observed, field: bad})])
                self.assert_first(comparison, f"/operations/0/expect/error/{field}", "mismatch")

    def test_unexpected_error_fields_are_not_compared(self) -> None:
        operations = [{"op": "exec", "expect": {"error": {"category": "connection_lost", "phase": "commit"}}}]
        observed = {"category": "connection_lost", "phase": "commit", "transient": True,
                    "constraint": "unique", "sql_state": "08006", "engine_code": "SQLITE_IOERR"}
        self.assert_conforming(self.compare(operations, [ev(0, "error", observed)]))

    def test_missing_error_is_one_missing_expectation(self) -> None:
        operations = [{"op": "exec", "expect": {"error": CONSTRAINT}}]
        comparison = self.compare(operations, [ev(0, "result", {"affected": 1})])
        self.assert_first(comparison, "/operations/0/expect/error", "missing")
        self.assertEqual(comparison["checked"], 1)

    def test_engine_variants_are_checked_in_their_engine_only(self) -> None:
        expected = {**CONSTRAINT, "sql_state": {"postgres": "23505"},
                    "engine_code": {"sqlite": "SQLITE_CONSTRAINT_PRIMARYKEY"}}
        operations = [{"op": "exec", "expect": {"error": expected}}]
        sql_state = "/operations/0/expect/error/sql_state/postgres"
        engine_code = "/operations/0/expect/error/engine_code/sqlite"

        sqlite = self.compare(operations, [ev(0, "error", {**CONSTRAINT, "engine_code": "SQLITE_CONSTRAINT_PRIMARYKEY"})])
        self.assert_conforming(sqlite)
        self.assertEqual(self.status(sqlite, sql_state), "not_applicable")
        self.assertEqual(self.status(sqlite, engine_code), "match")
        self.assertEqual(sqlite["checked"], 4)

        wrong = self.compare(operations, [ev(0, "error", {**CONSTRAINT, "engine_code": "SQLITE_CONSTRAINT_UNIQUE"})])
        self.assert_first(wrong, engine_code, "mismatch")

        postgres = self.compare(operations, [ev(0, "error", {**CONSTRAINT, "sql_state": "23505"})], engine="postgres")
        self.assert_conforming(postgres)
        self.assertEqual(self.status(postgres, engine_code), "not_applicable")
        self.assertEqual(self.status(postgres, sql_state), "match")

        unannounced = self.compare(operations, [ev(0, "error", CONSTRAINT)], engine="postgres")
        self.assert_first(unannounced, sql_state, "missing")

    def test_unexpected_error_is_the_first_difference(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}, {"op": "exec", "expect": {"affected": 1}}]
        error = {"category": "driver", "phase": "execute", "transient": False, "message": "panne"}
        comparison = self.compare(operations, [ev(0, "tx_state", {"depth": 1}), ev(1, "error", error)])
        first = self.assert_first(comparison, "/operations/1", "unexpected")
        self.assertEqual(first["step"], 1)
        self.assertIn('"driver"', first["observed"])
        self.assertNotIn("panne", first["observed"])
        self.assertEqual(self.status(comparison, "/operations/1/expect/affected"), "missing")
        self.assertEqual(comparison["diverging"], 2)

    def test_error_on_an_operation_without_expectation_is_unexpected(self) -> None:
        operations = [{"op": "exec", "sql": "PRAGMA defer_foreign_keys = ON"}]
        comparison = self.compare(operations, [ev(0, "error", {"category": "driver", "phase": "execute"})])
        self.assert_first(comparison, "/operations/0", "unexpected")
        self.assertEqual(comparison["checked"], 0)

    def test_setup_error_is_unexpected(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}]
        setup = ev(0, "error", {"category": "driver", "phase": "execute"}, phase="setup")
        comparison = self.compare(operations, [setup])
        first = self.assert_first(comparison, "/fixture", "unexpected")
        self.assertIsNone(first["step"])
        self.assertNotIn("au total", first["reason"])
        self.assertEqual(self.status(comparison, "/operations/0/expect/depth"), "missing")

    def test_cleanup_error_comes_after_the_operations(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}, {"op": "exec", "expect": {"affected": 1}}]
        cleanup = ev(0, "error", {"category": "driver", "phase": "execute"}, phase="cleanup")
        comparison = self.compare(operations, [ev(0, "tx_state", {"depth": 1}), cleanup])
        self.assert_first(comparison, "/operations/1/expect/affected", "missing")
        self.assertEqual([item["path"] for item in comparison["expectations"]],
                         ["/operations/0/expect/depth", "/operations/1/expect/affected", ""])
        self.assertEqual(self.status(comparison, ""), "unexpected")
        self.assertIn("cleanup", self.entry(comparison, "")["reason"])

    def test_errors_outside_the_steps_are_reported_once_per_phase(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}]
        failure = {"category": "driver", "phase": "execute"}
        events = ([ev(0, "error", failure, phase="setup")] * 1000 + [ev(0, "tx_state", {"depth": 1})]
                  + [ev(0, "error", failure, phase="cleanup")] * 1000)
        comparison = self.compare(operations, events)
        self.assertEqual([item["path"] for item in comparison["expectations"]],
                         ["/fixture", "/operations/0/expect/depth", ""], "une seule entrée par phase")
        first = self.assert_first(comparison, "/fixture", "unexpected")
        self.assertIn("1000 erreurs en phase setup au total", first["reason"])
        self.assertEqual(self.entry(comparison, "/fixture")["reason"], first["reason"])
        self.assertIn("1000 erreurs en phase cleanup au total", self.entry(comparison, "")["reason"])
        self.assertEqual(comparison["diverging"], 2)

    # --- trace incomplète ou débordante --------------------------------------

    def test_steps_not_reached_are_missing(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}, {"op": "exec", "expect": {"affected": 1}},
                      {"op": "commit", "expect": {"commit_outcome": "committed"}}]
        comparison = self.compare(operations, [ev(0, "tx_state", {"depth": 1})])
        first = self.assert_first(comparison, "/operations/1/expect/affected", "missing")
        self.assertEqual(first["step"], 1)
        self.assertEqual(self.status(comparison, "/operations/2/expect/commit_outcome"), "missing")
        self.assertEqual(comparison["diverging"], 2)

    def test_skipped_step_is_missing_even_if_later_steps_are_seen(self) -> None:
        operations = [{"op": "exec", "expect": {"affected": 1}}, {"op": "exec", "expect": {"affected": 1}}]
        comparison = self.compare(operations, [ev(1, "result", {"affected": 1})])
        self.assert_first(comparison, "/operations/0/expect/affected", "missing")
        self.assertEqual(self.status(comparison, "/operations/1/expect/affected"), "match")

    def test_event_beyond_the_operations_is_unexpected(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}]
        comparison = self.compare(operations, [ev(0, "tx_state", {"depth": 1}), ev(3, "result", {"affected": 1})])
        first = self.assert_first(comparison, "/operations", "unexpected")
        self.assertEqual(first["step"], 3)
        self.assertNotIn("au total", first["reason"])

    def test_steps_beyond_the_operations_are_reported_once(self) -> None:
        operations = [{"op": "begin", "expect": {"depth": 1}}]
        events = [ev(0, "tx_state", {"depth": 1})] + [ev(step, "result", {"affected": 1}) for step in range(1, 501)]
        comparison = self.compare(operations, events)
        self.assertEqual(len(comparison["expectations"]), 2, "une entrée par attente, une seule pour l'excès")
        first = self.assert_first(comparison, "/operations", "unexpected")
        self.assertEqual(first["step"], 1)
        self.assertIn("500 étapes en trop au total", first["reason"])
        self.assertEqual(self.entry(comparison, "/operations")["reason"], first["reason"])

    def test_orm_expectations_have_no_v1_observation(self) -> None:
        operations = [{"op": "find", "expect": {"entity": None, "managed": 1}}]
        comparison = self.compare(operations, [])
        first = self.assert_first(comparison, "/operations/0/expect/entity", "missing")
        self.assertIn("v1", first["reason"])
        self.assertEqual(self.status(comparison, "/operations/0/expect/managed"), "missing")

    def test_field_observed_twice_in_a_step_is_unexpected(self) -> None:
        operations = [{"op": "exec", "expect": {"affected": 1}}]
        comparison = self.compare(operations, [ev(0, "result", {"affected": 1}), ev(0, "result", {"affected": 1})])
        first = self.assert_first(comparison, "/operations/0", "unexpected")
        self.assertIn("affected", first["reason"])
        self.assertEqual(self.status(comparison, "/operations/0/expect/affected"), "match")

    def test_db_state_or_error_twice_in_a_step_is_unexpected(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"ledger_entry": rows([])}}}]
        state = ev(0, "db_state", {"state": {"ledger_entry": seen([])}})
        first = self.assert_first(self.compare(operations, [state, state]), "/operations/0", "unexpected")
        self.assertIn("db_state observé plusieurs fois", first["reason"])
        # Deux erreurs : la première, cause des suivantes, est celle qui est comparée.
        operations = [{"op": "exec", "expect": {"error": CONSTRAINT}}]
        events = [ev(0, "error", CONSTRAINT), ev(0, "error", {"category": "driver", "phase": "execute"})]
        comparison = self.compare(operations, events)
        first = self.assert_first(comparison, "/operations/0", "unexpected")
        self.assertIn("error observé plusieurs fois", first["reason"])
        self.assertEqual(self.status(comparison, "/operations/0/expect/error/category"), "match")

    def test_first_difference_is_the_earliest_step(self) -> None:
        operations = [{"op": "exec", "expect": {"affected": 1}}, {"op": "exec", "expect": {"affected": 1}}]
        comparison = self.compare(operations, [ev(0, "result", {"affected": 2}), ev(1, "result", {"affected": 3})])
        self.assert_first(comparison, "/operations/0/expect/affected", "mismatch")
        self.assertEqual(comparison["diverging"], 2)

    def test_json_pointer_escapes_table_names(self) -> None:
        operations = [{"op": "state", "expect": {"state": {"a/b~c": rows([])}}}]
        comparison = self.compare(operations, [ev(0, "db_state", {"state": {"a/b~c": seen([])}})])
        self.assertEqual(self.status(comparison, "/operations/0/expect/state/a~1b~0c"), "match")

    # --- sorties bornées et sans secret --------------------------------------

    def test_reported_values_never_carry_a_secret(self) -> None:
        operations = [{"op": "query", "expect": {"key": "x"}}, {"op": "exec", "expect": {"affected": 1}}]
        events = [ev(0, "result", {"key": DSN}),
                  ev(1, "error", {"category": "driver", "phase": "execute", "message": f"échec sur {DSN}"})]
        comparison = self.compare(operations, events, secrets=(DSN,))
        self.assert_first(comparison, "/operations/0/expect/key", "mismatch")
        self.assertNotIn("motdepasse", json.dumps(comparison, ensure_ascii=False))

    def test_secret_escaped_in_json_is_neither_accepted_nor_reported(self) -> None:
        # Un programme recopie le secret dans un texte JSON : il y figure échappé, pas en clair.
        for secret in ('pa"ss-synth42', "ab\\cd-synth42", "mot\tpassé-synth42"):
            with self.subTest(secret=secret):
                secrets = run.environment_secrets({"DOCTRUST_DB_PASSWORD": secret})
                event = ev(0, "result", {"key": secret})
                for ascii_only in (False, True):
                    line = json.dumps(event, ensure_ascii=ascii_only).encode("utf-8")
                    with self.assertRaisesRegex(run.TraceError, "secret"):
                        run.TraceChecker(CASE_ID, secrets).check(line)
                comparison = self.compare([{"op": "query", "expect": {"key": "x"}}], [event],
                                          secrets=tuple(secrets))
                self.assert_first(comparison, "/operations/0/expect/key", "mismatch")
                for ascii_only in (False, True):
                    self.assertNotIn("synth42", json.dumps(comparison, ensure_ascii=ascii_only))

    def test_reported_values_are_bounded(self) -> None:
        operations = [{"op": "query", "expect": {"key": "a" * 5000}}]
        first = self.assert_first(self.compare(operations, [ev(0, "result", {"key": "b" * 5000})]),
                                  "/operations/0/expect/key", "mismatch")
        for side in ("expected", "observed"):
            self.assertLessEqual(len(first[side]), run.EXCERPT_CHARS)
            self.assertTrue(first[side].endswith("…"))


if __name__ == "__main__":
    unittest.main()
