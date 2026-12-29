"""Tests des indicateurs d'un run et des fenêtres d'endurance de tools/bench/run.py (docs/reference-php-et-memoire.md
§ X1.4, point 3 ; DOCT-131) : percentiles au rang le plus proche hors préchauffage, temps jusqu'à la première ligne,
débit, pic RSS, lots en vol, connexions prêtées, annulations, erreurs et transactions ; fenêtres régulières, fenêtre
de préchauffage et dérive des points après nettoyage.

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur). Les tests de bout en bout lancent le
lanceur en processus avec tools/bench/tests/fake_load.py comme programme de charge.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import pathlib
import statistics
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
FAKE = HERE / "fake_load.py"
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402
import fake_load  # noqa: E402

PG_URL = "postgres://doctrust@db:5432/test"  # URL synthétique, sans serveur derrière


def nearest_rank(values: list[int], percent: int) -> int:
    """Percentile au rang le plus proche, recalculé ici : la ⌈percent·n/100⌉-ième plus petite valeur."""
    ordered = sorted(values)
    return ordered[-(-percent * len(ordered) // 100) - 1]


def event(step: int, kind: str, data: dict, phase: str = "run") -> dict:
    return {"v": 1, "case": "load.worker", "phase": phase, "step": step, "event": kind, "data": data}


def worker_trace(lots: list[int], rss: list[int]) -> list[dict]:
    """Trace observée d'un worker : par lot i, sa durée lots[i] et son point après nettoyage rss[i], à 1 ms
    d'intervalle ; puis la durée de la charge."""
    events = [{"v": 1, "case": "load.worker", "phase": "setup", "event": "lifecycle", "data": {"state": "start"}}]
    for step, (elapsed, point) in enumerate(zip(lots, rss)):
        events += [event(step, "lot", {}), event(step, "measure", {"scope": "lot", "elapsed_us": elapsed}),
                   event(step, "measure", {"scope": "lag", "elapsed_us": 0}),
                   event(step, "sample", {"at_us": 1000 * (step + 1), "rss_bytes": point, "peak_bytes": point + 1,
                                          "in_flight": 0, "leased": step % 2})]
    events.append(event(len(lots), "measure", {"scope": "run", "elapsed_us": 1000 * len(lots)}))
    return events


class PercentilesTest(unittest.TestCase):
    def test_percentiles_take_the_nearest_rank(self) -> None:
        self.assertIsNone(run.percentiles([]))
        self.assertEqual(run.percentiles([7]), {"count": 1, "p50": 7, "p95": 7})
        twenty = list(range(1, 21))
        # p95 de 20 valeurs : la 19e (⌈19⌉), jamais une interpolation ni la 20e.
        self.assertEqual(run.percentiles(twenty[::-1]), {"count": 20, "p50": 10, "p95": 19})
        ninety = [3 * value for value in range(90, 0, -1)]
        # ⌈85,5⌉ = 86 : le rang arrondi vers le bas (85) donnerait 255.
        self.assertEqual(run.percentiles(ninety), {"count": 90, "p50": 135, "p95": 258})
        for values in (twenty, ninety, [5, 1, 4, 2, 3, 3]):
            self.assertEqual(run.percentiles(values)["p50"], statistics.median_low(values))
            self.assertEqual(run.percentiles(values)["p95"], nearest_rank(values, 95))


class WindowBoundsTest(unittest.TestCase):
    def test_the_steady_units_make_ten_regular_windows_ending_on_the_last_unit(self) -> None:
        long = run.window_bounds(30_000, 100)
        self.assertEqual(len(long), run.ENDURANCE_WINDOWS)
        self.assertEqual(long[0], [101, 3090])
        self.assertEqual(long[-1], [27_011, 30_000])
        self.assertEqual({last - first + 1 for first, last in long}, {2990})
        writes = run.window_bounds(200, 1)
        self.assertEqual([last - first + 1 for first, last in writes], [19] + [20] * 9)
        self.assertEqual((writes[0][0], writes[-1][1]), (2, 200))
        for (_, last), (first, _) in zip(writes, writes[1:]):
            self.assertEqual(first, last + 1)

    def test_fewer_steady_units_than_windows_make_none(self) -> None:
        self.assertIsNone(run.window_bounds(10, 1))
        self.assertIsNone(run.window_bounds(3, 0))
        self.assertEqual(len(run.window_bounds(11, 1)), 10)

    def test_the_unit_count_comes_from_the_profile(self) -> None:
        self.assertEqual(run.unit_count("worker", {"requests": 30_000}), 30_000)
        self.assertEqual(run.unit_count("slow-consumer", {"requests": 2_000}), 2_000)
        self.assertEqual(run.unit_count("writes", {"rows": 100_000, "batch_size": 500}), 200)
        self.assertEqual(run.unit_count("growth", {"rows": 1_000, "batch_size": 100}), 10)
        self.assertEqual(run.unit_count("writes", {"rows": 1_203, "batch_size": 500}), 3)
        self.assertEqual(run.unit_count("reads", {"roots": 10}), 3)

    def test_the_manifest_names_what_its_warmup_window_covers(self) -> None:
        smoke = run.manifest_windows("worker", {"requests": 400}, 40)
        self.assertEqual(smoke["excluded"],
                         {"name": "préchauffage", "units": 40, "covers": "démarrage à froid et préchauffage"})
        self.assertEqual((len(smoke["bounds"]), smoke["bounds"][0], smoke["reason"]), (10, [41, 76], None))
        # reads n'exclut rien : la fenêtre nommée ne couvre aucune unité.
        reads = run.manifest_windows("reads", {"roots": 10}, 0)
        self.assertEqual(reads["excluded"], {"name": "préchauffage", "units": 0, "covers": "aucune unité"})
        self.assertEqual(reads["bounds"], None)


class EnduranceWindowsTest(unittest.TestCase):
    def test_the_drift_compares_the_last_window_to_the_first_stable_one(self) -> None:
        # 2 lots de préchauffage, puis 10 fenêtres de 3 lots. Le préchauffage a les plus gros points : une dérive
        # calculée sur lui serait négative.
        rss = [9_000, 9_000, 100, 300, 50_000, *[1_000] * 24, 700, 800, 60_000]
        lots = list(range(10, 42))
        windows = run.endurance_windows(worker_trace(lots, rss), "worker", 2)
        self.assertIsNone(windows["reason"])
        self.assertEqual(windows["unit"], "lot")
        warmup = windows["warmup"]
        self.assertEqual((warmup["name"], warmup["units"], warmup["span_us"], warmup["units_per_s"]),
                         ("préchauffage", [1, 2], None, None))
        self.assertEqual(warmup["rss_bytes"], {"median": 9_000, "max": 9_000})
        self.assertEqual(len(windows["windows"]), 10)
        first, last = windows["windows"][0], windows["windows"][-1]
        self.assertEqual((first["index"], first["units"], last["index"], last["units"]), (1, [3, 5], 10, [30, 32]))
        # Médiane basse des points de la fenêtre : 300 et 800, et non les moyennes 16 800 et 20 500.
        self.assertEqual(first["rss_bytes"], {"median": 300, "max": 50_000})
        self.assertEqual(last["rss_bytes"], {"median": 800, "max": 60_000})
        self.assertEqual(windows["drift"], {"from": 1, "to": 10, "from_median_bytes": 300, "to_median_bytes": 800,
                                            "delta_bytes": 500, "ratio": round(800 / 300, 6)})
        self.assertEqual((first["peak_bytes"], first["leased_max"]), (50_001, 1))
        self.assertEqual(first["unit_us"], {"count": 3, "p50": 13, "p95": 14})
        # Du dernier lot du préchauffage (2 ms) au dernier de la fenêtre (5 ms) : 3 lots en 3 ms.
        self.assertEqual((first["span_us"], first["units_per_s"]), (3000, 1000.0))

    def test_a_window_spans_from_the_latest_end_of_the_units_before_it(self) -> None:
        events = worker_trace(list(range(10, 42)), [1_000] * 32)
        late = next(item for item in events if item["event"] == "sample" and item["step"] == 0)
        # Le lot 1 finit après les lots 3 et 4 : la fenêtre 1 (lots 3 à 5) part de sa fin, et non de celle du lot 2.
        late["data"]["at_us"] = 4_500
        first = run.endurance_windows(events, "worker", 2)["windows"][0]
        self.assertEqual((first["span_us"], first["units_per_s"]), (500, 6000.0))
        # Fini après les fenêtres 1 et 2 : ni durée ni débit plutôt qu'une durée négative ; la fenêtre 3 part de lui.
        late["data"]["at_us"] = 9_000
        windows = run.endurance_windows(events, "worker", 2)["windows"]
        self.assertEqual([(window["span_us"], window["units_per_s"]) for window in windows[:3]],
                         [(None, None), (None, None), (2000, 1500.0)])

    def test_sequential_loads_publish_no_leased_connections(self) -> None:
        # Les mêmes points en paquets : le sample suit le bail rendu, leased y vaut 0 par construction.
        events = [{**item, "data": {**item["data"], "scope": "batch"}}
                  if item["event"] == "measure" and item["data"]["scope"] == "lot" else item
                  for item in worker_trace(list(range(10, 42)), [1_000] * 32)]
        windows = run.endurance_windows(events, "writes", 0)
        self.assertEqual(windows["warmup"]["units"], [1, 1])
        self.assertEqual({window["leased_max"] for window in [windows["warmup"], *windows["windows"]]}, {None})

    def test_a_load_with_fewer_steady_units_than_windows_has_no_window(self) -> None:
        windows = run.endurance_windows(worker_trace(list(range(1, 11)), [1_000] * 10), "worker", 1)
        self.assertEqual((windows["warmup"], windows["windows"], windows["drift"]), (None, None, None))
        self.assertIn("9 unité(s) hors préchauffage", windows["reason"])


class IndicatorsTest(unittest.TestCase):
    """Indicateurs du rapport de load, de bout en bout sur le faux programme."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        self.outs = 0
        self.fresh_out()
        hermetic.scrub_secrets(self)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fresh_out(self) -> None:
        self.outs += 1
        self.out = self.tmp / f"out-{self.outs}"

    def launch(self, variant: str, *load: str, engine: str = "sqlite") -> int:
        argv = ["load", "--engine", engine, *load, "--out", str(self.out), "--program", sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}"]
        err, out = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, {run.DSN_ENV[0]: PG_URL}), contextlib.redirect_stderr(err), \
                contextlib.redirect_stdout(out):
            code = run.main(argv)
        self.err, self.stdout = err.getvalue(), out.getvalue()
        return code

    def report(self) -> dict:
        return json.loads((self.out / "report.json").read_text(encoding="utf-8"))

    WORKER = ("--scenario", "worker", "--requests", "100", "--concurrency", "4", "--rate", "1000", "--keys", "16",
              "--corpus", "200")

    def test_a_worker_run_publishes_its_indicators_out_of_its_warmup(self) -> None:
        self.assertEqual(self.launch("ok", *self.WORKER, "--observe"), 0, self.err)
        report = self.report()
        indicators = report["indicators"]
        # 100 lots, 10 de préchauffage (10 % d'un worker de moins de 1 000 demandes), démarrage à froid compris.
        steady = range(10, 100)
        self.assertEqual((indicators["unit"], indicators["units"], indicators["excluded"]), ("lot", 100, 10))
        self.assertEqual(indicators["unit_us"], run.percentiles([100 + step for step in steady]))
        self.assertEqual(indicators["unit_us"], {"count": 90, "p50": 154, "p95": 195})
        self.assertEqual(indicators["first_row_us"], {"count": 90, "p50": 94, "p95": 135})
        self.assertEqual(indicators["lag_us"], {"count": 90, "p50": 1, "p95": 2})
        # 100 lots en 1 000 µs, préchauffage compris.
        self.assertEqual(indicators["throughput"], {"units_per_s": 100_000.0})
        launcher_peak = report["run"]["memory"]["peak_bytes"]
        self.assertEqual(indicators["peak_rss_bytes"], max(launcher_peak, fake_load.sample_data(99)["peak_bytes"]))
        # Connexions des autres lots quand l'un finit : au plus 1 ici, jamais lues sur in_flight (au plus 2).
        self.assertEqual((indicators["in_flight_max"], indicators["leased_max"]), (4, 1))
        self.assertIsNone(indicators["problem"])
        # Lots 25, 50, 75 et 100 abandonnés ; lots 20 à 100, tous les 20, annulés par la violation injectée.
        self.assertEqual(indicators["cancellations"], 4)
        self.assertEqual(indicators["errors"], {"total": 5, "categories": {"constraint_violation": 5}})
        self.assertEqual(indicators["transactions"], {"committed": 95, "rolled_back": 5, "unknown": 0})

    def test_the_peak_is_the_highest_of_the_launcher_and_the_program(self) -> None:
        # Le programme annonce le plus haut pic.
        self.assertEqual(self.launch("high-peak", *self.WORKER, "--observe"), 0, self.err)
        self.assertEqual(self.report()["indicators"]["peak_rss_bytes"], fake_load.HIGH_PEAK)
        # Le lanceur relève le plus haut : 128 Mio gardés, bien au-delà des sample du programme.
        self.fresh_out()
        self.assertEqual(self.launch("heavy", *self.WORKER, "--observe"), 0, self.err)
        report = self.report()
        self.assertGreaterEqual(report["run"]["memory"]["peak_bytes"], fake_load.HEAVY_BYTES)
        self.assertEqual(report["indicators"]["peak_rss_bytes"], report["run"]["memory"]["peak_bytes"])

    def test_without_observation_the_memory_indicators_are_null(self) -> None:
        self.assertEqual(self.launch("ok", *self.WORKER), 0, self.err)
        indicators = self.report()["indicators"]
        self.assertEqual((indicators["peak_rss_bytes"], indicators["leased_max"]), (None, None))
        self.assertEqual((indicators["in_flight_max"], indicators["cancellations"]), (4, 4))
        self.assertEqual(indicators["unit_us"], {"count": 90, "p50": 154, "p95": 195})

    def test_reads_publish_the_first_row_of_each_read(self) -> None:
        code = self.launch("ok", "--scenario", "reads", "--roots", "250", "--fanout", "3", "--chunk", "100",
                           "--observe")
        self.assertEqual(code, 0, self.err)
        indicators = self.report()["indicators"]
        self.assertEqual((indicators["unit"], indicators["units"], indicators["excluded"]), ("query", 3, 0))
        self.assertEqual(indicators["first_row_us"], {"page": 50, "export": 51, "join": 52})
        self.assertEqual((indicators["unit_us"], indicators["lag_us"], indicators["transactions"]),
                         (None, None, None))
        self.assertEqual(indicators["throughput"], {"units_per_s": 3000.0})
        # Une lecture à la fois, son bail rendu avant son sample : ni lots en vol ni connexions prêtées.
        self.assertEqual((indicators["in_flight_max"], indicators["leased_max"], indicators["cancellations"]),
                         (None, None, 0))
        self.assertEqual(indicators["errors"], {"total": 0, "categories": {}})

    def test_writes_count_their_transactions_and_errors_of_the_run_only(self) -> None:
        writes = ("--scenario", "writes", "--rows", "1203", "--batch-size", "500", "--incomplete-batch", "1")
        self.assertEqual(self.launch("ok", *writes), 0, self.err)
        indicators = self.report()["indicators"]
        self.assertEqual((indicators["unit"], indicators["units"], indicators["excluded"]), ("batch", 3, 1))
        # Le démarrage à froid (paquet 0) est une mesure à part : restent les paquets 1 et 2.
        self.assertEqual(indicators["unit_us"], {"count": 2, "p50": 101, "p95": 102})
        self.assertEqual((indicators["first_row_us"], indicators["lag_us"]), (None, None))
        self.assertEqual(indicators["transactions"], {"committed": 2, "rolled_back": 1, "unknown": 0})
        self.assertEqual(indicators["errors"], {"total": 1, "categories": {"constraint_violation": 1}})
        # Une erreur de plus dans la charge est comptée ; celle du cleanup (extra-events) ne l'est pas.
        for variant, errors in (("extra-error", {"total": 2, "categories": {"constraint_violation": 1,
                                                                             "timeout": 1}}),
                                ("extra-events", {"total": 1, "categories": {"constraint_violation": 1}})):
            with self.subTest(variant):
                self.fresh_out()
                self.assertEqual(self.launch(variant, *writes), 1, self.err)
                self.assertEqual(self.report()["indicators"]["errors"], errors)

    def test_an_unhashable_outcome_leaves_the_load_divergent(self) -> None:
        writes = ("--scenario", "writes", "--rows", "1203", "--batch-size", "500", "--incomplete-batch", "1")
        self.assertEqual(self.launch("list-outcome", *writes), 1, self.err)
        report = self.report()
        self.assertEqual(report["status"], "divergent")
        # L'issue en liste n'est comptée nulle part : restent le paquet 2 validé et le paquet 1 annulé.
        self.assertEqual(report["indicators"]["transactions"], {"committed": 1, "rolled_back": 1, "unknown": 0})

    def test_unsafe_measures_make_a_conforming_load_abnormal(self) -> None:
        for variant, problem in (("duplicate-measure", "deux mesures lot à l'étape 50"),
                                 ("missing-measure", "mesure lot absente à l'étape 1 (100 unité(s)"),
                                 ("slow-first-row", "first_row plus long que lot à l'étape 3")):
            with self.subTest(variant):
                self.fresh_out()
                self.assertEqual(self.launch(variant, *self.WORKER), 1, self.err)
                report = self.report()
                self.assertEqual((report["status"], report["comparison"]["verdict"]), ("abnormal", "conforming"))
                self.assertIn(problem, report["indicators"]["problem"])
                self.assertIn(f"mesures : {problem}", self.stdout)
                if variant == "missing-measure":
                    # Le préchauffage se compte en étapes : le lot 2 sans mesure n'exclut pas le lot 11 à sa place.
                    self.assertEqual(report["indicators"]["unit_us"]["count"], 90)

    def test_the_shape_of_the_measures_is_checked_unit_by_unit(self) -> None:
        problem = run.measures_problem
        self.assertEqual(problem({"batch": {0: 1, 2: 1}}, "writes", 2, 1),
                         "mesure batch absente à l'étape 1 (2 unité(s), une mesure chacune)")
        self.assertEqual(problem({"batch": {0: 1, 1: 1, 2: 1}}, "writes", 2, 1),
                         "mesure batch hors des unités à l'étape 2 (2 unité(s), une mesure chacune)")
        self.assertEqual(problem({"batch": {0: 1, 1: 1}}, "writes", 2, 0), "0 mesure(s) run, une attendue")
        self.assertEqual(problem({"query": {0: 1}, "first_row": {1: 1}}, "reads", 1, 1),
                         "mesure first_row hors des unités, à l'étape 1")
        self.assertEqual(problem({"lot": {0: 5}, "first_row": {0: 5}}, "worker", 1, 1),
                         "mesure lag absente à l'étape 0 (1 unité(s), une mesure chacune)")
        self.assertIsNone(problem({"lot": {0: 5}, "lag": {0: 0}, "first_row": {0: 5}}, "worker", 1, 1))
        # Une portée étrangère au scénario, relevée au fil de la trace.
        events = [event(0, "measure", {"scope": "lot", "elapsed_us": 10}),
                  event(0, "measure", {"scope": "batch", "elapsed_us": 1}),
                  event(0, "measure", {"scope": "lag", "elapsed_us": 0}),
                  event(1, "measure", {"scope": "run", "elapsed_us": 10})]
        self.assertEqual(run.load_indicators(events, "worker", 1, None, 1)["problem"],
                         "mesure batch étrangère au scénario worker, à l'étape 0")

    def test_the_indicators_come_from_the_masked_trace_only(self) -> None:
        self.assertEqual(self.launch("ok", *self.WORKER, "--observe"), 0, self.err)
        report = self.report()
        trace = self.out / "traces" / "load.worker.jsonl"
        recomputed = run.load_indicators(run.read_trace(trace), "worker", 10, report["run"]["memory"], 100)
        self.assertEqual(recomputed, report["indicators"])


if __name__ == "__main__":
    unittest.main()
