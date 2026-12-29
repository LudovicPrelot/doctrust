"""Tests des ratios appariés d'endurance et de la sous-commande compare de tools/bench/run.py
(docs/reference-php-et-memoire.md § X1.4, point 4 ; DOCT-132) : médiane des ratios de pic RSS et de p95, intervalle
bootstrap à graine déclarée, incertitude sous dix paires, empreinte des sorties, refus des séries incompatibles.

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur). Les tests d'endurance lancent le lanceur
en processus avec tools/bench/tests/fake_load.py. Ceux de compare partent d'une série ainsi produite, réduite à son
manifeste et à son rapport, et n'y changent que ce qu'ils exercent.
"""

from __future__ import annotations

import contextlib
import copy
import hashlib
import io
import json
import math
import os
import pathlib
import random
import sys
import tempfile
import unittest
from typing import Any, Callable
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402
import test_endurance  # noqa: E402 : le module, et non sa classe, qui serait rejouée ici

# Dix ratios, dans l'ordre des paires. Médiane 0,98 ; médiane basse 0,97.
RATIOS = [0.91, 0.97, 1.02, 0.88, 1.10, 0.95, 1.05, 0.99, 1.21, 0.93]
# Pic RSS et p95 de la répétition 1 ; la répétition i en vaut i fois plus : un mauvais appariement change les ratios.
VALUES = {"doctrust": (100_000, 2_000), "sqlx": (300_000, 5_000)}
METRICS = ("peak_rss", "p95")


def launch(argv: list[str]) -> tuple[int, str, str]:
    """Lance run.py en processus ; rend son code, son stdout et son stderr."""
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = run.main(argv)
    return code, out.getvalue(), err.getvalue()


def record(out: pathlib.Path, variant: str = "ok", profile: str = "worker-40", runs: int = 2,
           seed: int = 1) -> tuple[int, str, str]:
    """Produit la série out par run.py endurance, avec fake_load.py <variant> comme programme de charge."""
    profiles = out.with_name(f"{out.name}-profiles.json")
    profiles.write_text(json.dumps(test_endurance.PROFILES, ensure_ascii=False), encoding="utf-8")
    return launch(["endurance", "--profile", profile, "--profiles", str(profiles), "--engine", "sqlite",
                   "--runs", str(runs), "--seed", str(seed), "--out", str(out), "--program", sys.executable,
                   f"--program-arg={test_endurance.FAKE}", f"--program-arg={variant}"])


def read(folder: pathlib.Path, name: str = "report.json") -> dict:
    return json.loads((folder / name).read_text(encoding="utf-8"))


def outputs_digest(trace: pathlib.Path) -> str:
    """Empreinte des sorties d'une trace, recalculée ici : SHA-256 de ses événements, un par ligne, sans pool,
    engine ni sample, une mesure réduite à sa portée."""
    digest = hashlib.sha256()
    for line in trace.read_text(encoding="utf-8").splitlines():
        event = json.loads(line)
        if event["event"] in ("pool", "engine", "sample"):
            continue
        data = {"scope": event["data"]["scope"]} if event["event"] == "measure" else event["data"]
        row = [event["phase"], event.get("step"), event["event"], data]
        digest.update((json.dumps(row, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8"))
    return digest.hexdigest()


def shortened(runs: int) -> Callable[[dict, dict], None]:
    """Changement d'une série réduite à ses runs premières répétitions, dans ses deux documents."""
    def change(manifest: dict, report: dict) -> None:
        manifest.update(runs=runs, order=manifest["order"][:runs])
        report.update(runs=runs, pairs=report["pairs"][:runs])
    return change


class RatioSummaryTest(unittest.TestCase):
    def test_the_median_of_an_even_count_is_the_middle_of_the_two_central_ratios(self) -> None:
        self.assertEqual(run.ratio_summary([4.0, 1.0, 2.0], 1)["median"], 2.0)
        # La médiane basse rendrait 2.0, le plus favorable des deux ratios centraux.
        self.assertEqual(run.ratio_summary([8.0, 1.0, 4.0, 2.0], 1)["median"], 3.0)

    def test_the_interval_is_the_one_drawn_from_the_seed(self) -> None:
        # Valeurs calculées hors de run.py, identiques sous Python 3.11 et 3.13.
        self.assertEqual(run.ratio_summary(RATIOS, 1), {"pairs": 10, "median": 0.98, "low": 0.93, "high": 1.06,
                                                        "uncertain": False, "reason": None})
        # Avec 19 rééchantillons, la borne basse est leur plus petite médiane : chaque graine a la sienne.
        with mock.patch.object(run, "BOOTSTRAP_RESAMPLES", 19):
            lows = [run.ratio_summary(RATIOS, seed)["low"] for seed in range(1, 9)]
        self.assertEqual(lows, [0.94, 0.92, 0.88, 0.92, 0.92, 0.905, 0.91, 0.94])

    def test_the_bounds_are_symmetrical_ranks_of_the_resamples(self) -> None:
        # 9 999 rééchantillons : 250e plus petite médiane, et 250e plus grande.
        ordered = list(range(1, run.BOOTSTRAP_RESAMPLES + 1))
        self.assertEqual((run.nearest_rank(ordered, 25), run.nearest_rank(ordered, 975)), (250, 9_750))
        self.assertEqual(len(ordered) - 9_750 + 1, 250)

    def test_the_interval_covers_the_true_ratio_about_as_often_as_announced(self) -> None:
        # Vrai ratio 1, log-ratios d'écart type 0,2 : environ 93 % des intervalles de dix paires le contiennent.
        world, covered, trials = random.Random(42), 0, 600
        with mock.patch.object(run, "BOOTSTRAP_RESAMPLES", 999):
            for trial in range(trials):
                summary = run.ratio_summary([math.exp(world.gauss(0, 0.2)) for _ in range(10)], trial)
                covered += summary["low"] <= 1 <= summary["high"]
        self.assertGreaterEqual(covered / trials, 0.90)
        self.assertLessEqual(covered / trials, 0.97)

    def test_fewer_than_ten_pairs_are_uncertain_with_the_reason(self) -> None:
        for count in (0, 1, 2, 9, 10, 11):
            with self.subTest(count=count):
                summary = run.ratio_summary([1.0 + index / 10 for index in range(count)], 1)
                self.assertEqual(summary["pairs"], count)
                self.assertEqual(summary["uncertain"], count < 10)
                if count < 10:
                    self.assertIn(f"{count} paire(s) valide(s)", summary["reason"])
                    self.assertIn("10", summary["reason"])
                else:
                    self.assertIsNone(summary["reason"])
                # Sans paire, aucune médiane ; une seule paire ne dit rien de la dispersion.
                self.assertEqual(summary["median"] is None, count == 0)
                self.assertEqual((summary["low"] is None, summary["high"] is None), (count < 2, count < 2))

    def test_a_missing_or_zero_value_gives_no_ratio(self) -> None:
        def indicators(peak: Any, p95: Any) -> dict:
            return {"peak_rss_bytes": peak, "unit_us": p95 if p95 is None else {"count": 3, "p50": 1, "p95": p95}}

        good = indicators(300, 40)
        self.assertEqual(run.indicator_ratios(indicators(150, 60), good), {"peak_rss": 0.5, "p95": 1.5})
        for name, bad in {"absent": None, "nul": 0, "négatif": -5, "booléen": True, "texte": "40",
                          "hors 64 bits": 10 ** 400}.items():
            with self.subTest(name):
                self.assertEqual(run.indicator_ratios(indicators(bad, bad), good), {"peak_rss": None, "p95": None})
                self.assertEqual(run.indicator_ratios(good, indicators(bad, bad)), {"peak_rss": None, "p95": None})
        self.assertEqual(run.indicator_ratios({}, good), {"peak_rss": None, "p95": None})

    def test_a_pair_without_a_value_is_named_and_leaves_the_others(self) -> None:
        summaries = run.summarize_ratios({1: {"peak_rss": 1.0, "p95": None}, 2: {"peak_rss": 2.0, "p95": 4.0},
                                          3: {"peak_rss": 3.0, "p95": 6.0}}, 1)
        self.assertEqual((summaries["peak_rss"]["pairs"], summaries["peak_rss"]["missing"]), (3, []))
        self.assertEqual((summaries["p95"]["pairs"], summaries["p95"]["missing"], summaries["p95"]["median"]),
                         (2, [1], 5.0))


class EnduranceRatiosTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = pathlib.Path(tmp.name) / "out"
        hermetic.scrub_secrets(self)

    def test_a_comparable_pair_publishes_its_ratios_and_the_series_their_summary(self) -> None:
        code, stdout, err = record(self.out)
        self.assertEqual(code, 0, err)
        report = read(self.out)
        # 40 lots, dont 4 de préchauffage : le p95 est la 35e des 36 durées restantes, celle du lot 39.
        p95 = {driver: test_endurance.fake_us(driver, 38) for driver in run.LOAD_DRIVERS}
        peaks = []
        for pair in report["pairs"]:
            own = {driver: read(self.out / "runs" / f"{pair['index']:02d}-{driver}")["indicators"]
                   for driver in run.LOAD_DRIVERS}
            self.assertEqual({driver: own[driver]["unit_us"]["p95"] for driver in own}, p95)
            peaks.append(own["doctrust"]["peak_rss_bytes"] / own["sqlx"]["peak_rss_bytes"])
            self.assertEqual(pair["ratios"], {"peak_rss": round(peaks[-1], 6),
                                              "p95": round(p95["doctrust"] / p95["sqlx"], 6)})
        self.assertEqual(set(report["ratios"]), set(METRICS))
        ratio = round(p95["doctrust"] / p95["sqlx"], 6)
        self.assertEqual({key: report["ratios"]["p95"][key] for key in ("pairs", "missing", "median", "low", "high")},
                         {"pairs": 2, "missing": [], "median": ratio, "low": ratio, "high": ratio})
        self.assertEqual(report["ratios"]["peak_rss"]["median"], round(sum(peaks) / 2, 6))
        # Deux paires seulement : marqué, sans changer le code de sortie.
        self.assertTrue(all(report["ratios"][metric]["uncertain"] for metric in METRICS))
        self.assertIn("incertain : 2 paire(s) valide(s)", stdout)

    def test_a_pair_that_is_not_comparable_gives_no_ratio(self) -> None:
        for variant in ("sqlx-bad-digest", "sqlx-swapped"):
            with self.subTest(variant):
                out = self.out.with_name(variant)
                code, _, err = record(out, variant)
                self.assertEqual(code, 1, err)
                report = read(out)
                for pair in report["pairs"]:
                    self.assertEqual((pair["status"], pair["ratios"]), ("not_comparable", None))
                for metric in METRICS:
                    summary = report["ratios"][metric]
                    self.assertEqual((summary["pairs"], summary["missing"], summary["median"], summary["low"],
                                      summary["uncertain"]), (0, [], None, None, True))

    def test_reads_have_a_peak_ratio_and_no_p95(self) -> None:
        code, _, err = record(self.out, profile="reads-small")
        self.assertEqual(code, 0, err)
        ratios = read(self.out)["ratios"]
        self.assertEqual((ratios["peak_rss"]["pairs"], ratios["p95"]["pairs"], ratios["p95"]["missing"]),
                         (2, 0, [1, 2]))

    def test_an_interrupted_series_keeps_the_ratios_of_its_finished_pairs(self) -> None:
        real, calls = run.run_program, {"n": 0}

        def failing_fourth(*args, **kwargs):  # noqa: ANN002, ANN003, ANN202
            calls["n"] += 1
            if calls["n"] == 4:
                raise run.LaunchError("programme disparu")
            return real(*args, **kwargs)

        with mock.patch.object(run, "run_program", side_effect=failing_fourth):
            code, _, err = record(self.out, runs=3)
        self.assertEqual(code, 3, err)
        report = read(self.out)
        self.assertEqual([(pair["status"], pair["ratios"] is None) for pair in report["pairs"]],
                         [("comparable", False), ("aborted", True)])
        self.assertEqual(report["ratios"]["p95"]["pairs"], 1)

    def test_the_manifest_announces_the_statistic_before_the_runs(self) -> None:
        code, _, err = record(self.out, seed=7)
        self.assertEqual(code, 0, err)
        statistics = read(self.out, "manifest.json")["statistics"]
        self.assertEqual(statistics, run.describe_statistics("doctrust / sqlx, paire par paire", 7))
        interval = statistics["interval"]
        self.assertEqual((interval["confidence"], interval["resamples"], interval["seed"]), (95, 9_999, 7))
        self.assertEqual((statistics["decision_pairs"], set(statistics["metrics"])), (10, set(METRICS)))

    def test_the_intervals_of_a_series_are_drawn_from_its_seed(self) -> None:
        # Les durées de fake_load.py varient trop peu pour que deux graines donnent deux intervalles : on relève la
        # graine reçue. Ce qu'elle tire est vérifié par RatioSummaryTest.
        with mock.patch.object(run, "ratio_summary", wraps=run.ratio_summary) as summary:
            code, _, err = record(self.out, seed=7)
        self.assertEqual(code, 0, err)
        self.assertEqual([call.args[1] for call in summary.call_args_list], [7] * len(METRICS))

    def test_a_lone_surrogate_in_the_outputs_has_a_digest(self) -> None:
        # « \ud800 » est du JSON valide, que l'UTF-8 strict refuse.
        event = {"phase": "run", "step": 1, "event": "row", "data": {"text": "\ud800"}}
        identity = run.witness_identity([event], [event], [])
        self.assertTrue(identity["identical"])
        self.assertRegex(identity["digest"], "^[0-9a-f]{64}$")

    def test_the_outputs_of_a_comparable_pair_have_a_digest(self) -> None:
        self.assertEqual(record(self.out)[0], 0)
        digests = set()
        for pair in read(self.out)["pairs"]:
            digests.add(pair["identity"]["digest"])
            for driver in run.LOAD_DRIVERS:
                self.assertEqual(pair["identity"]["digest"], outputs_digest(self.out / pair["runs"][driver]["trace"]))
        # Durées, pool et mémoire changent d'un run à l'autre, pas les sorties.
        self.assertEqual(len(digests), 1)
        other = self.out.with_name("autre")
        self.assertEqual(record(other, "sqlx-swapped")[0], 1)
        self.assertEqual([pair["identity"]["digest"] for pair in read(other)["pairs"]], [None, None])


class CompareTest(unittest.TestCase):
    template: tuple[dict, dict] | None = None  # manifeste et rapport d'une série de dix répétitions, faite une fois

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = pathlib.Path(tmp.name)
        self.out = self.tmp / "out"
        hermetic.scrub_secrets(self)
        if CompareTest.template is None:
            recorded = self.tmp / "modele"
            code, _, err = record(recorded, runs=10)
            self.assertEqual(code, 0, err)
            CompareTest.template = read(recorded, "manifest.json"), read(recorded)

    def series(self, name: str, factors: Callable[[int], dict] = lambda index: {},
               change: Callable[[dict, dict], Any] | None = None) -> pathlib.Path:
        """Écrit la série name : dix répétitions comparables aux VALUES connues, multipliées par factors(index), par
        pilote (pic, p95), puis change(manifeste, rapport). Sans dossier runs/ : compare ne lit que ces deux
        documents."""
        assert CompareTest.template is not None
        manifest, report = copy.deepcopy(CompareTest.template)
        for pair in report["pairs"]:
            for driver, (peak, p95) in VALUES.items():
                by_peak, by_p95 = factors(pair["index"]).get(driver, (1, 1))
                pair["indicators"][driver]["peak_rss_bytes"] = round(peak * pair["index"] * by_peak)
                pair["indicators"][driver]["unit_us"]["p95"] = round(p95 * pair["index"] * by_p95)
        if change is not None:
            change(manifest, report)
        folder = self.tmp / name
        folder.mkdir()
        for file, document in (("manifest.json", manifest), ("report.json", report)):
            (folder / file).write_text(json.dumps(document, ensure_ascii=False), encoding="utf-8")
        return folder

    def compare(self, baseline: pathlib.Path, candidate: pathlib.Path) -> tuple[int, str, str]:
        return launch(["compare", "--baseline", str(baseline), "--candidate", str(candidate), "--out", str(self.out)])

    def test_each_ratio_is_the_candidate_over_the_baseline_repetition_by_repetition(self) -> None:
        baseline = self.series("reference")
        candidate = self.series("candidate", lambda index: {"doctrust": (1.1, 0.5), "sqlx": (1, 2)},
                                lambda manifest, _: manifest["build"].update(sha256="a" * 64))
        code, stdout, err = self.compare(baseline, candidate)
        self.assertEqual(code, 0, err)
        report = read(self.out)
        self.assertEqual((report["schema_version"], report["command"], report["engine"], report["seed"],
                          report["runs"]), (1, "compare", "sqlite", 1, 10))
        self.assertEqual((report["status"], report["used_pairs"], report["same_build"]), ("complete", 10, False))
        self.assertEqual(report["profile"], {"name": "worker-40", "scenario": "worker",
                                             "parameters": test_endurance.PROFILES["profiles"]["worker-40"]["parameters"]})
        self.assertEqual(report["candidate"]["build"]["sha256"], "a" * 64)
        self.assertNotEqual(report["baseline"]["build"]["sha256"], "a" * 64)
        ratio = "candidate / référence, répétition par répétition, pour chaque pilote"
        self.assertEqual(report["statistics"], run.describe_statistics(ratio, 1))
        for pair in report["pairs"]:
            self.assertEqual((pair["status"], pair["reason"]), ("used", None))
            self.assertEqual(pair["ratios"], {"doctrust": {"peak_rss": 1.1, "p95": 0.5},
                                              "sqlx": {"peak_rss": 1.0, "p95": 2.0}})
        expected = {("doctrust", "peak_rss"): 1.1, ("doctrust", "p95"): 0.5, ("sqlx", "peak_rss"): 1.0,
                    ("sqlx", "p95"): 2.0}
        for (driver, metric), ratio in expected.items():
            self.assertEqual(report["ratios"][driver][metric],
                             {"pairs": 10, "missing": [], "median": ratio, "low": ratio, "high": ratio,
                              "uncertain": False, "reason": None})
        self.assertIn("10/10 répétitions", stdout)
        self.assertNotIn("incertain", stdout)

    def test_two_series_of_the_same_binary_measure_the_noise_with_the_same_statistic(self) -> None:
        baseline = self.series("reference")
        candidate = self.series("candidate", lambda index: {"doctrust": (RATIOS[index - 1], 1)})
        code, stdout, err = self.compare(baseline, candidate)
        self.assertEqual(code, 0, err)
        report = read(self.out)
        self.assertTrue(report["same_build"])
        self.assertIn("même binaire (A/A)", stdout)
        self.assertEqual(report["ratios"]["doctrust"]["peak_rss"],
                         {"pairs": 10, "missing": [], "median": 0.98, "low": 0.93, "high": 1.06,
                          "uncertain": False, "reason": None})

    def test_the_interval_is_drawn_from_the_seed_of_both_series(self) -> None:
        def seeded(manifest: dict, report: dict) -> None:
            for document in (manifest, report):
                document.update(seed=3)

        baseline = self.series("reference", change=seeded)
        candidate = self.series("candidate", lambda index: {"doctrust": (RATIOS[index - 1], 1)}, seeded)
        with mock.patch.object(run, "BOOTSTRAP_RESAMPLES", 19):
            code, _, err = self.compare(baseline, candidate)
        self.assertEqual(code, 0, err)
        report = read(self.out)
        self.assertEqual((report["seed"], report["statistics"]["interval"]["seed"]), (3, 3))
        # Borne basse de la graine 3 (RatioSummaryTest) ; la graine 1 donnerait 0,94.
        self.assertEqual(report["ratios"]["doctrust"]["peak_rss"]["low"], 0.88)

    def test_two_unreadable_binaries_are_not_taken_for_the_same(self) -> None:
        def unread(manifest: dict, _: dict) -> None:
            manifest["build"]["sha256"] = None

        code, stdout, err = self.compare(self.series("reference", change=unread),
                                         self.series("candidate", change=unread))
        self.assertEqual(code, 0, err)
        self.assertFalse(read(self.out)["same_build"])
        self.assertNotIn("A/A", stdout)

    def test_incompatible_series_are_refused_with_the_field_and_both_values(self) -> None:
        def both(**values: Any) -> Callable[[dict, dict], None]:
            return lambda manifest, report: (manifest.update(values), report.update(values))

        def renamed(manifest: dict, report: dict) -> None:
            manifest["profile"]["name"] = report["profile"] = "autre"

        def slower(manifest: dict, _: dict) -> None:
            manifest["profile"]["scenario"] = "slow-consumer"
            manifest["profile"]["parameters"]["consumer_delay_us"] = 500

        cases: dict[str, tuple[Callable[[dict, dict], Any], tuple[str, ...]]] = {
            "profil": (renamed, ("worker-40", "autre")),
            "scénario": (slower, ("worker", "slow-consumer")),
            "paramètres": (lambda manifest, _: manifest["profile"]["parameters"].update(rate=900), ("1000", "900")),
            "moteur": (both(engine="postgres"), ("sqlite", "postgres")),
            "graine": (both(seed=2), ("1", "2")),
            "répétitions": (shortened(9), ("10", "9")),
            "ordre des pilotes": (lambda manifest, _: manifest["order"].reverse(), ("doctrust", "sqlx")),
            "préchauffage": (lambda manifest, _: manifest["warmup"].update(count=5), ("4", "5")),
            "schéma SQL": (lambda manifest, _: manifest["schema"].append("CREATE INDEX i ON slot (hits)"),
                           ("CREATE INDEX",)),
        }
        baseline = self.series("reference")
        for index, (label, (change, values)) in enumerate(cases.items()):
            with self.subTest(label):
                candidate = self.series(f"candidate-{index}", change=change)
                for pair in ((baseline, candidate), (candidate, baseline)):
                    code, _, err = self.compare(*pair)
                    self.assertEqual(code, 2, err)
                    self.assertIn("séries incompatibles", err)
                    self.assertIn(label, err)
                    for value in values:
                        self.assertIn(value, err)
                    self.assertFalse(self.out.exists())

    def test_every_incompatible_field_is_named(self) -> None:
        def change(manifest: dict, report: dict) -> None:
            for document in (manifest, report):
                document.update(engine="postgres", seed=2)

        code, _, err = self.compare(self.series("reference"), self.series("candidate", change=change))
        self.assertEqual(code, 2, err)
        self.assertIn("moteur", err)
        self.assertIn("graine", err)

    def test_the_other_differences_are_listed_without_blocking(self) -> None:
        def change(manifest: dict, _: dict) -> None:
            manifest["settings"]["busy_timeout_s"] = 5
            manifest["environment"].update(os_release="autre-noyau", program_sha256="b" * 64)
            manifest["build"]["sha256"] = "b" * 64
            manifest["profile"]["description"] = "même charge, autre texte"
            del manifest["pool"]["witness"]

        code, _, err = self.compare(self.series("reference"), self.series("candidate", change=change))
        self.assertEqual(code, 0, err)
        listed = {entry["path"]: (entry["baseline"], entry["candidate"]) for entry in read(self.out)["differences"]}
        # Le binaire est décrit à part ; une clé absente vaut null, une valeur est citée en JSON.
        self.assertEqual(set(listed), {"settings.busy_timeout_s", "environment.os_release", "profile.description",
                                       "pool.witness"})
        self.assertEqual(listed["settings.busy_timeout_s"], ("60", "5"))
        self.assertEqual(listed["environment.os_release"][1], '"autre-noyau"')
        self.assertIsNone(listed["pool.witness"][1])

    def test_two_identical_manifests_list_no_difference(self) -> None:
        code, _, err = self.compare(self.series("reference"), self.series("candidate"))
        self.assertEqual(code, 0, err)
        self.assertEqual(read(self.out)["differences"], [])

    def test_a_repetition_that_cannot_be_paired_is_discarded_with_its_reason(self) -> None:
        def interrupted(_: dict, report: dict) -> None:
            report.update(status="aborted", pairs=report["pairs"][:8])
            report["pairs"][7].update(status="aborted", reason="répétition 8, sqlx : load rend 3", identity=None,
                                      indicators=None, ratios=None)

        def damaged(_: dict, report: dict) -> None:
            report["pairs"][2].update(status="not_comparable", reason="run non conforme : sqlx divergent",
                                      indicators=None, ratios=None)
            report["pairs"][4]["identity"]["digest"] = "0" * 64

        code, stdout, err = self.compare(self.series("reference", change=interrupted),
                                         self.series("candidate", lambda index: {"doctrust": (index, 1)}, damaged))
        self.assertEqual(code, 1, err)
        report = read(self.out)
        self.assertEqual((report["status"], report["used_pairs"]), ("incomplete", 5))
        self.assertEqual([pair["index"] for pair in report["pairs"] if pair["status"] == "used"], [1, 2, 4, 6, 7])
        reasons = {pair["index"]: pair["reason"] for pair in report["pairs"] if pair["status"] == "discarded"}
        for index, hints in {3: ("candidate", "sqlx divergent"), 5: ("sorties différentes", "0" * 12),
                             8: ("référence", "load rend 3"), 9: ("référence", "absente"),
                             10: ("référence", "absente")}.items():
            for hint in hints:
                self.assertIn(hint, reasons[index])
        self.assertTrue(all(pair["ratios"] is None for pair in report["pairs"] if pair["status"] == "discarded"))
        summary = report["ratios"]["doctrust"]["peak_rss"]
        # Ratios 1, 2, 4, 6 et 7 : la médiane ne vient que des répétitions utilisées.
        self.assertEqual((summary["pairs"], summary["median"], summary["uncertain"]), (5, 4.0, True))
        self.assertIn("5/10 répétitions", stdout)
        self.assertIn("incertain : 5 paire(s) valide(s)", stdout)

    def test_a_value_missing_in_one_series_leaves_the_repetition_in_the_other_ratios(self) -> None:
        def change(_: dict, report: dict) -> None:
            report["pairs"][1]["indicators"]["doctrust"]["unit_us"] = None

        code, _, err = self.compare(self.series("reference"), self.series("candidate", change=change))
        self.assertEqual(code, 0, err)
        ratios = read(self.out)["ratios"]
        self.assertEqual((ratios["doctrust"]["p95"]["pairs"], ratios["doctrust"]["p95"]["missing"],
                          ratios["doctrust"]["p95"]["uncertain"]), (9, [2], True))
        self.assertEqual((ratios["doctrust"]["peak_rss"]["pairs"], ratios["sqlx"]["p95"]["pairs"]), (10, 10))

    def test_an_unreadable_series_is_an_environment_failure(self) -> None:
        def drop_digest(_: dict, report: dict) -> None:
            for pair in report["pairs"]:
                del pair["identity"]["digest"]

        def set_pair(**values: Any) -> Callable[[dict, dict], None]:
            return lambda _, report: report["pairs"][3].update(values)

        changes: dict[str, tuple[Callable[[dict, dict], Any], str]] = {
            "série d'avant l'empreinte": (drop_digest, "empreinte"),
            "rapport d'une autre commande": (lambda _, report: report.update(command="witness"), "endurance"),
            "version inconnue": (lambda manifest, _: manifest.update(schema_version=99), "schema_version"),
            "format d'événements inconnu": (lambda _, report: report.update(event_format=99), "event_format"),
            "aucune répétition": (shortened(0), "runs"),
            "une seule répétition": (shortened(1), "runs"),
            "manifeste d'une autre série": (lambda manifest, _: manifest.update(seed=2), "même série"),
            "profil invalide": (lambda manifest, _: manifest["profile"]["parameters"].update(rows=5), "rows"),
            "moteur inconnu": (lambda manifest, report: (manifest.update(engine="oracle"),
                                                         report.update(engine="oracle")), "engine"),
            "ordre mal formé": (lambda manifest, _: manifest.update(order=[["doctrust"]] * 10), "order"),
            "préchauffage absent": (lambda manifest, _: manifest.pop("warmup"), "warmup"),
            "schéma absent": (lambda manifest, _: manifest.pop("schema"), "schema"),
            "paire en trop": (lambda _, report: report["pairs"].append({**report["pairs"][0], "index": 11}), "pairs"),
            "paires hors liste": (lambda _, report: report.update(pairs={}), "pairs"),
            "paire répétée": (set_pair(index=3), "pairs"),
            "paire de statut inconnu": (set_pair(status="used"), "pairs"),
            "paire sans indicateurs": (set_pair(indicators=None), "pairs"),
            "empreinte du binaire mal formée": (lambda manifest, _: manifest["build"].update(sha256="x"), "build"),
        }
        baseline = self.series("reference")
        for index, (name, (change, hint)) in enumerate(changes.items()):
            with self.subTest(name):
                code, _, err = self.compare(baseline, self.series(f"candidate-{index}", change=change))
                self.assertEqual(code, 3, err)
                self.assertIn(hint, err)
                self.assertFalse(self.out.exists())

    def test_a_missing_or_malformed_document_is_an_environment_failure(self) -> None:
        baseline, candidate = self.series("reference"), self.series("candidate")
        valid = (candidate / "report.json").read_text(encoding="utf-8")
        contents = {"absent": None, "JSON invalide": "{", "liste": "[]", "imbrication profonde": "[" * 100_000,
                    "clé en double": valid.replace('"seed": 1', '"seed": 1, "seed": 1', 1),
                    "constante non admise": valid.replace('"seed": 1', '"seed": NaN', 1),
                    "entier démesuré": valid.replace('"seed": 1', '"seed": ' + "9" * 5000, 1),
                    "UTF-8 invalide": b"\xff"}
        for name, content in contents.items():
            with self.subTest(name):
                path = candidate / "report.json"
                if content is None:
                    path.unlink()
                elif isinstance(content, bytes):
                    path.write_bytes(content)
                else:
                    self.assertNotEqual(content, valid)
                    path.write_text(content, encoding="utf-8")
                code, _, err = self.compare(baseline, candidate)
                self.assertEqual(code, 3, err)
                self.assertIn("report.json", err)
                self.assertFalse(self.out.exists())
        with self.subTest("dossier absent"):
            code, _, err = self.compare(self.tmp / "nulle-part", baseline)
            self.assertEqual(code, 3, err)
            self.assertIn("nulle-part", err)

    def test_a_document_that_python_reads_but_cannot_use_is_an_environment_failure(self) -> None:
        # Un caractère qu'aucun rapport ne recopierait en UTF-8 ; une imbrication que Python 3.13 lit sans que le
        # parcours du manifeste puisse la suivre.
        values = {"caractère isolé": '"\\ud800"', "imbrication profonde": '{"a":' * 3_000 + "1" + "}" * 3_000}
        baseline = self.series("reference")
        for index, (name, value) in enumerate(values.items()):
            with self.subTest(name):
                candidate = self.series(f"candidate-{index}")
                path = candidate / "manifest.json"
                valid = path.read_text(encoding="utf-8")
                content = valid.replace('"settings": {', '"settings": {"note": ' + value + ", ", 1)
                self.assertNotEqual(content, valid)
                path.write_text(content, encoding="utf-8")
                code, _, err = self.compare(baseline, candidate)
                self.assertEqual(code, 3, err)
                self.assertIn("illisible", err)
                self.assertFalse(self.out.exists())

    def test_a_series_is_never_compared_to_itself(self) -> None:
        baseline = self.series("reference")
        code, _, err = self.compare(baseline, baseline / ".." / "reference")
        self.assertEqual(code, 2, err)
        self.assertIn("même série", err)
        self.assertFalse(self.out.exists())

    def test_the_output_folder_must_be_empty(self) -> None:
        self.out.mkdir()
        (self.out / "reste").write_text("x", encoding="utf-8")
        code, _, err = self.compare(self.series("reference"), self.series("candidate"))
        self.assertEqual(code, 2, err)
        self.assertIn("--out", err)
        self.assertEqual([path.name for path in self.out.iterdir()], ["reste"])

    def test_a_missing_option_is_a_usage_failure(self) -> None:
        for argv in (["compare"], ["compare", "--baseline", "a", "--out", "b"],
                     ["compare", "--baseline", "a", "--candidate", "b"]):
            with self.subTest(argv):
                self.assertEqual(launch(argv)[0], 2)

    def test_no_secret_of_a_series_is_copied(self) -> None:
        dsn = test_endurance.SECRET_DSN

        def leaky(manifest: dict, report: dict) -> None:
            manifest["settings"].update({"note": dsn, dsn: 1, "option": "--db-password=motdepasse-synthetique",
                                         "db_password": "nue-synthetique"})
            manifest["build"]["version"] = f"doctrust-load {dsn}"
            report["pairs"][2].update(status="not_comparable", reason=f"connexion {dsn} refusée", indicators=None)

        def named(manifest: dict, report: dict) -> None:
            manifest["profile"]["name"] = report["profile"] = f"profil {dsn}"

        with mock.patch.dict(os.environ, {test_endurance.DSN: dsn}):
            leaked = self.series("fuite", change=leaky)
            code, stdout, err = self.compare(self.series("reference"), leaked)
            self.assertEqual(code, 1, err)
            texts = [stdout, err, (self.out / "report.json").read_text(encoding="utf-8")]
            code, stdout, err = launch(["compare", "--baseline", str(leaked), "--candidate",
                                        str(self.series("nommee", change=named)), "--out", str(self.tmp / "refus")])
            self.assertEqual(code, 2, err)
            texts += [stdout, err]
            both = self.tmp / "meme-nom"
            code, stdout, err = launch(["compare", "--baseline", str(self.tmp / "nommee"), "--candidate",
                                        str(self.series("nommee-aussi", change=named)), "--out", str(both)])
            self.assertEqual(code, 0, err)
            texts.append((both / "report.json").read_text(encoding="utf-8"))
        for text in [*texts, stdout, err]:
            for secret in ("motdepasse", "alice", "nue-synthetique"):
                self.assertNotIn(secret, text)
        self.assertIn("***", texts[2])
        # Le champ reste cité : seule sa valeur est masquée.
        listed = {entry["path"]: entry for entry in json.loads(texts[2])["differences"]}
        self.assertEqual(listed["settings.db_password"],
                         {"path": "settings.db_password", "baseline": None, "candidate": "***"})

    def test_no_secret_of_a_path_is_copied(self) -> None:
        secret = "motdepasse-synthetique"
        with mock.patch.dict(os.environ, {test_endurance.DSN: test_endurance.SECRET_DSN}):
            baseline, named, absent = self.series("reference"), self.series(secret), self.tmp / f"{secret}-absente"
            out, other = self.tmp / f"sortie-{secret}", self.tmp / f"autre-{secret}"
            # Comparaison faite, dossier de sortie déjà rempli, même série, série absente.
            for expected, left, right, folder in ((0, baseline, named, out), (2, baseline, named, out),
                                                  (2, named, named, other), (3, baseline, absent, other)):
                with self.subTest(expected=expected, baseline=left.name, candidate=right.name):
                    code, stdout, err = launch(["compare", "--baseline", str(left), "--candidate", str(right),
                                                "--out", str(folder)])
                    self.assertEqual(code, expected, err)
                    self.assertNotIn(secret, stdout + err)
        self.assertNotIn(secret, (out / "report.json").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
