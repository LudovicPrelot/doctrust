"""Tests de la sous-commande endurance de tools/bench/run.py (docs/reference-php-et-memoire.md § X1.4, points 1
à 4) : build release, profils versionnés, répétitions appariées dans un ordre tiré d'une graine, préchauffage,
démarrage à froid, indicateurs et fenêtres d'endurance des paires comparables, manifeste et résultats bruts.

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur).
Chaque test lance le lanceur en processus avec tools/bench/tests/fake_load.py comme programme de charge, sur un
fichier de profils propre au test, puis lit le code retour, manifest.json, report.json et les bruts de chaque run.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import pathlib
import random
import re
import statistics
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
FAKE = HERE / "fake_load.py"
ROOT = HERE.parents[2]
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402
import fake_load  # noqa: E402

DSN = run.DSN_ENV[0]
# URL synthétique, sans serveur derrière : ni son utilisateur ni son mot de passe ne doivent apparaître dans une sortie.
SECRET_DSN = "postgres://alice-synthetique:motdepasse-synthetique@db:5432/test?sslmode=disable"
FORWARD, BACKWARD = list(run.LOAD_DRIVERS), list(reversed(run.LOAD_DRIVERS))
PROFILES = {
    "version": 3,
    "profiles": {
        "worker-40": {"scenario": "worker", "description": "worker court",
                      "parameters": {"requests": 40, "concurrency": 4, "rate": 1000, "keys": 16, "corpus": 200}},
        "writes-small": {"scenario": "writes", "description": "écritures courtes",
                         "parameters": {"rows": 1203, "batch_size": 500, "incomplete_batch": 1}},
        "reads-small": {"scenario": "reads", "description": "lectures courtes",
                        "parameters": {"roots": 250, "fanout": 3, "chunk": 100, "mode": "stream"}},
    },
}


def expected_order(runs: int, seed: int) -> list[list[str]]:
    """Ordre attendu : ⌈runs/2⌉ fois doctrust puis sqlx, ⌊runs/2⌋ fois l'inverse, mélangés par Random(seed)."""
    orders = [list(FORWARD) for _ in range(runs - runs // 2)] + [list(BACKWARD) for _ in range(runs // 2)]
    random.Random(seed).shuffle(orders)
    return orders


def summary(values: list[int]) -> dict:
    return {"min": min(values), "median": statistics.median_low(values), "max": max(values)}


def fake_us(driver: str, index: int) -> int:
    """Durée de l'unité de rang index chez fake_load.py : 100 + rang, 80 % sous le témoin."""
    return 100 + index if driver == "doctrust" else (100 + index) * 4 // 5


class EnduranceTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        self.outs = 0
        self.fresh_out()
        self.profiles = self.tmp / "profiles.json"
        self.write_profiles(PROFILES)
        hermetic.scrub_secrets(self)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fresh_out(self) -> None:
        """Un --out neuf pour le sous-test qui commence : un sous-test en échec ne laisse pas le sien au suivant."""
        self.outs += 1
        self.out = self.tmp / f"out-{self.outs}"

    def write_profiles(self, content: dict) -> None:
        self.profiles.write_text(json.dumps(content, ensure_ascii=False), encoding="utf-8")

    def launch(self, variant: str = "ok", *extra: str, profile: str = "worker-40", runs: int = 2, seed: int = 1,
               engine: str = "sqlite", pg_url: str | None = None) -> tuple[int, str]:
        """Lance run.py endurance en processus, fake_load.py <variant> comme programme ; pg_url fixe
        ORM_TEST_POSTGRES_URL."""
        argv = ["endurance", "--profile", profile, "--profiles", str(self.profiles), "--engine", engine,
                "--runs", str(runs), "--seed", str(seed), "--out", str(self.out), "--program", sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}", *extra]
        err, out = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ), contextlib.redirect_stderr(err), contextlib.redirect_stdout(out):
            if pg_url is not None:
                os.environ[DSN] = pg_url
            code = run.main(argv)
        self.stdout = out.getvalue()
        return code, err.getvalue()

    def manifest(self) -> dict:
        return json.loads((self.out / "manifest.json").read_text(encoding="utf-8"))

    def report(self) -> dict:
        return json.loads((self.out / "report.json").read_text(encoding="utf-8"))

    def test_each_repetition_runs_both_drivers_in_the_order_drawn_from_the_seed(self) -> None:
        order = expected_order(4, 7)
        # Sinon, un ordre fixe passerait pour l'ordre tiré.
        self.assertNotEqual(order, [FORWARD, FORWARD, BACKWARD, BACKWARD])
        calls: list[str] = []
        real = run.load

        def recording(args):  # noqa: ANN001, ANN202
            calls.append(args.driver)
            return real(args)

        with mock.patch.object(run, "load", side_effect=recording):
            code, err = self.launch(runs=4, seed=7)
        self.assertEqual(code, 0, err)
        self.assertEqual(calls, [driver for pair in order for driver in pair])
        self.assertEqual(self.manifest()["order"], order)
        report = self.report()
        self.assertEqual([pair["order"] for pair in report["pairs"]], order)
        self.assertEqual([pair["index"] for pair in report["pairs"]], [1, 2, 3, 4])
        self.assertEqual((report["status"], report["comparable_pairs"]), ("complete", 4))

    def test_the_order_is_balanced_and_the_same_for_the_same_seed(self) -> None:
        orders = []
        for _ in range(2):
            self.fresh_out()
            code, err = self.launch(runs=7, seed=3)
            self.assertEqual(code, 0, err)
            orders.append(self.manifest()["order"])
        self.assertEqual(orders[0], orders[1])
        self.assertEqual(orders[0], expected_order(7, 3))
        self.assertEqual((orders[0].count(FORWARD), orders[0].count(BACKWARD)), (4, 3))

    def test_the_raw_results_of_each_run_are_kept(self) -> None:
        code, err = self.launch(runs=2)
        self.assertEqual(code, 0, err)
        for index in (1, 2):
            for driver in run.LOAD_DRIVERS:
                with self.subTest(index=index, driver=driver):
                    folder = self.out / "runs" / f"{index:02d}-{driver}"
                    own = json.loads((folder / "report.json").read_text(encoding="utf-8"))
                    self.assertEqual((own["command"], own["driver"], own["status"]), ("load", driver, "conforming"))
                    self.assertTrue((folder / "traces" / "load.worker.jsonl").stat().st_size > 0)
                    self.assertTrue((folder / "stderr" / "load.worker.log").exists())
                    pair = self.report()["pairs"][index - 1]
                    self.assertEqual(pair["runs"][driver], {
                        "status": "conforming", "exit_code": 0,
                        "report": f"runs/{index:02d}-{driver}/report.json",
                        "trace": f"runs/{index:02d}-{driver}/traces/load.worker.jsonl"})

    def test_a_pair_with_a_failed_run_enters_no_calculation(self) -> None:
        code, err = self.launch("sqlx-bad-digest", runs=2)
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual((report["status"], report["comparable_pairs"]), ("incomplete", 0))
        for pair in report["pairs"]:
            self.assertEqual(pair["status"], "not_comparable")
            self.assertIn("sqlx divergent", pair["reason"])
            self.assertEqual((pair["units"], pair["indicators"], pair["windows"]), (None, None, None))

    def test_a_pair_whose_traces_differ_enters_no_calculation(self) -> None:
        code, err = self.launch("sqlx-swapped", runs=2)
        self.assertEqual(code, 1, err)
        report = self.report()
        self.assertEqual(report["comparable_pairs"], 0)
        for pair in report["pairs"]:
            self.assertEqual(pair["runs"]["sqlx"]["status"], "conforming")
            self.assertEqual(pair["status"], "not_comparable")
            self.assertIn("sorties différentes", pair["reason"])
            self.assertFalse(pair["identity"]["identical"])
            self.assertIsNotNone(pair["identity"]["first_diff"])
            self.assertEqual((pair["units"], pair["indicators"], pair["windows"]), (None, None, None))

    def test_a_debug_build_is_refused(self) -> None:
        code, err = self.launch("debug-build")
        self.assertEqual(code, 3, err)
        self.assertIn("--release --locked", err)
        self.assertFalse((self.out / "runs").exists())

    def test_a_program_without_a_readable_version_is_an_environment_failure(self) -> None:
        code, err = self.launch("no-version")
        self.assertEqual(code, 3, err)
        self.assertIn("--version", err)
        self.assertFalse((self.out / "runs").exists())

    def test_bad_command_lines_are_usage_failures(self) -> None:
        cases = {
            "profil inconnu": ({"profile": "inconnu"}, (), "inconnu"),
            "option de charge en surcharge": ({}, ("--requests", "5"), "--requests"),
            "une seule répétition": ({"runs": 1}, (), "--runs"),
            "trop de répétitions": ({"runs": 101}, (), "--runs"),
        }
        for name, (options, extra, hint) in cases.items():
            with self.subTest(name):
                self.fresh_out()
                code, err = self.launch("ok", *extra, **options)
                self.assertEqual(code, 2, err)
                self.assertIn(hint, err)
        with self.subTest("--out non vide"):
            self.fresh_out()
            self.out.mkdir()
            (self.out / "reste").write_text("x", encoding="utf-8")
            code, err = self.launch()
            self.assertEqual(code, 2, err)
            self.assertIn("--out", err)

    def test_an_invalid_profile_is_a_usage_failure(self) -> None:
        worker = PROFILES["profiles"]["worker-40"]
        cases = {
            "option d'un autre scénario": {**worker, "parameters": {**worker["parameters"], "rows": 5}},
            "option manquante": {**worker, "parameters": {"requests": 40, "concurrency": 4}},
            "valeur hors bornes": {**worker, "parameters": {**worker["parameters"], "concurrency": 9}},
            "scénario inconnu": {**worker, "scenario": "inconnu"},
            "paramètre non entier": {**worker, "parameters": {**worker["parameters"], "requests": "40"}},
            "paramètre booléen": {**worker, "parameters": {**worker["parameters"], "requests": True}},
        }
        for name, profile in cases.items():
            with self.subTest(name):
                self.fresh_out()
                self.write_profiles({**PROFILES, "profiles": {"worker-40": profile}})
                code, err = self.launch()
                self.assertEqual(code, 2, err)
                self.assertIn("worker-40", err)

    def test_an_unreadable_profiles_file_is_an_environment_failure(self) -> None:
        contents = {"absent": None, "JSON invalide": "{", "sans version": "{\"profiles\": {}}",
                    "sans table de profils": "{\"version\": 1, \"profiles\": []}",
                    "entier démesuré": "{\"version\": " + "9" * 5000 + ", \"profiles\": {}}",
                    "imbrication profonde": "[" * 100000 + "]" * 100000}
        for name, content in contents.items():
            with self.subTest(name):
                self.fresh_out()
                if content is None:
                    self.profiles.unlink(missing_ok=True)
                else:
                    self.profiles.write_text(content, encoding="utf-8")
                code, err = self.launch()
                self.assertEqual(code, 3, err)
                self.assertIn("profils", err)

    def test_postgres_without_its_url_is_an_environment_failure(self) -> None:
        code, err = self.launch(engine="postgres")
        self.assertEqual(code, 3, err)
        self.assertIn(DSN, err)
        self.assertFalse((self.out / "runs").exists())

    def test_the_worker_warmup_and_the_cold_start_are_reported_apart(self) -> None:
        code, err = self.launch(runs=2)
        self.assertEqual(code, 0, err)
        # 40 lots : préchauffage de 10 %, sous la limite de 100 demandes.
        self.assertEqual(self.manifest()["warmup"], {"unit": "lot", "count": 4})
        for pair in self.report()["pairs"]:
            for driver in run.LOAD_DRIVERS:
                with self.subTest(pair=pair["index"], driver=driver):
                    lots = [fake_us(driver, index) for index in range(40)]
                    self.assertEqual(pair["units"][driver], {
                        "unit": "lot", "cold_start": {"first_us": lots[0]},
                        "warmup": summary(lots[:4]), "steady": summary(lots[4:])})

    def test_without_warmup_the_cold_start_still_leaves_the_steady_units(self) -> None:
        code, err = self.launch(profile="writes-small", runs=2)
        self.assertEqual(code, 0, err)
        self.assertEqual(self.manifest()["warmup"], {"unit": "batch", "count": 0})
        batches = [fake_us("doctrust", index) for index in range(3)]
        self.assertEqual(self.report()["pairs"][0]["units"]["doctrust"], {
            "unit": "batch", "cold_start": {"first_us": batches[0]}, "warmup": None,
            "steady": summary(batches[1:])})
        self.fresh_out()
        code, err = self.launch(profile="reads-small", runs=2)
        self.assertEqual(code, 0, err)
        # Une page, un export et une jointure : trois lectures différentes, aucune série à résumer.
        self.assertEqual(self.report()["pairs"][0]["units"]["sqlx"], {
            "unit": "query", "cold_start": {"first_us": fake_us("sqlx", 0)}, "warmup": None, "steady": None})

    def test_each_comparable_pair_publishes_the_indicators_and_the_windows_of_its_runs(self) -> None:
        code, err = self.launch(runs=2)
        self.assertEqual(code, 0, err)
        # 40 lots, dont 4 de préchauffage : 36 lots en 10 fenêtres de 3 ou 4, la dernière finit sur le lot 40.
        bounds = [[5, 7], [8, 11], [12, 14], [15, 18], [19, 22], [23, 25], [26, 29], [30, 32], [33, 36], [37, 40]]
        windows = self.manifest()["windows"]
        self.assertEqual({key: windows[key] for key in ("unit", "regular", "excluded", "bounds", "reason")}, {
            "unit": "lot", "regular": 10, "bounds": bounds, "reason": None,
            "excluded": {"name": "préchauffage", "units": 4, "covers": "démarrage à froid et préchauffage"}})
        self.assertTrue(all(isinstance(windows[key], str) for key in ("points", "drift", "percentiles")), windows)
        for pair in self.report()["pairs"]:
            for driver in run.LOAD_DRIVERS:
                with self.subTest(pair=pair["index"], driver=driver):
                    own = json.loads((self.out / pair["runs"][driver]["report"]).read_text(encoding="utf-8"))
                    self.assertEqual(pair["indicators"][driver], own["indicators"])
                    published = pair["windows"][driver]
                    self.assertEqual((published["unit"], published["reason"]), ("lot", None))
                    self.assertEqual((published["warmup"]["name"], published["warmup"]["units"]),
                                     ("préchauffage", [1, 4]))
                    self.assertEqual([window["units"] for window in published["windows"]], bounds)
                    self.assertEqual([window["index"] for window in published["windows"]], list(range(1, 11)))

                    def median(first: int, last: int) -> int:
                        return statistics.median_low(fake_load.sample_data(unit - 1, driver == "sqlx")["rss_bytes"]
                                                     for unit in range(first, last + 1))

                    low, high = median(5, 7), median(37, 40)
                    self.assertEqual(published["drift"], {"from": 1, "to": 10, "from_median_bytes": low,
                                                          "to_median_bytes": high, "delta_bytes": high - low,
                                                          "ratio": round(high / low, 6)})

    def test_a_profile_shorter_than_ten_windows_publishes_none(self) -> None:
        code, err = self.launch(profile="writes-small", runs=2)
        self.assertEqual(code, 0, err)
        windows = self.manifest()["windows"]
        self.assertEqual((windows["unit"], windows["excluded"]["units"], windows["bounds"]), ("batch", 1, None))
        self.assertIn("2 unité(s) hors préchauffage", windows["reason"])
        published = self.report()["pairs"][0]["windows"]["doctrust"]
        self.assertEqual((published["windows"], published["drift"]), (None, None))
        self.assertEqual(published["reason"], windows["reason"])

    def test_the_manifest_records_the_series_without_any_secret(self) -> None:
        code, err = self.launch(runs=2, engine="postgres", pg_url=SECRET_DSN)
        self.assertEqual(code, 0, err)
        for path in self.out.rglob("*"):
            if path.is_file():
                for secret in ("motdepasse", "alice"):
                    self.assertNotIn(secret, path.read_text(encoding="utf-8", errors="replace"), path)
        manifest = self.manifest()
        self.assertEqual((manifest["schema_version"], manifest["command"], manifest["engine"]),
                         (1, "endurance", "postgres"))
        profile = manifest["profile"]
        self.assertEqual((profile["name"], profile["version"], profile["scenario"], profile["parameters"]),
                         ("worker-40", 3, "worker", PROFILES["profiles"]["worker-40"]["parameters"]))
        self.assertRegex(profile["sha256"], r"^[0-9a-f]{64}$")
        build = manifest["build"]
        self.assertEqual((build["version"], build["profile"]), ("doctrust-load 0.0.0", "release"))
        self.assertEqual(build["program"], [sys.executable, str(FAKE), "ok"])
        self.assertEqual(build["sha256"], manifest["environment"]["program_sha256"])
        self.assertEqual((manifest["seed"], manifest["runs"], len(manifest["order"])), (1, 2, 2))
        self.assertEqual(manifest["schema"], run.LOAD_SCHEMAS["worker"])
        self.assertEqual(manifest["transport"], {"kind": "postgres", "host": "db", "port": 5432, "sslmode": "disable"})
        self.assertEqual(manifest["settings"], run.ENGINE_SETTINGS["postgres"])
        self.assertEqual(manifest["pool"], {"size": 4, "acquire_timeout_s": 5, "doctrust": run.POOL_DOCTRUST,
                                            "witness": run.POOL_WITNESS})
        # Sous PostgreSQL, le serveur est hors du processus mesuré, et rien n'y est embarqué.
        process = manifest["process"]
        self.assertEqual((process["program"], process["excludes"]), ("doctrust-load", ["serveur PostgreSQL"]))
        self.assertEqual(process["includes"], ["client", "doctrust-dbal", "pilote"])
        self.assertEqual(manifest["environment"]["postgres_url"], "fournie")

    def test_every_run_is_observed_and_the_manifest_names_what_is_measured(self) -> None:
        code, err = self.launch()
        self.assertEqual(code, 0, err)
        manifest = self.manifest()
        self.assertEqual(manifest["process"]["includes"], ["client", "doctrust-dbal", "pilote", "SQLite embarqué"])
        self.assertEqual(manifest["process"]["excludes"], [])
        self.assertIn("engine", manifest["process"]["pid"])
        self.assertEqual(manifest["memory"]["launcher"], {"source": run.memory_source(),
                                                          "interval_s": run.SAMPLE_INTERVAL_S,
                                                          "max_gap_ms": run.MAX_SAMPLE_GAP_MS})
        self.assertEqual((manifest["memory"]["program"]["event"], manifest["memory"]["program"]["after"]),
                         ("sample", "lag"))
        for pair in self.report()["pairs"]:
            for driver, entry in pair["runs"].items():
                with self.subTest(pair=pair["index"], driver=driver):
                    report = json.loads((self.out / entry["report"]).read_text(encoding="utf-8"))
                    self.assertTrue(report["observe"])
                    self.assertEqual((report["observation"]["samples"], report["observation"]["problem"]),
                                     (40, None))
                    self.assertIsNone(report["run"]["memory"]["problem"])

    def test_a_system_whose_memory_cannot_be_read_is_refused_before_the_manifest(self) -> None:
        with mock.patch.object(run.sys, "platform", "darwin"):
            code, err = self.launch()
        self.assertEqual(code, run.EXIT_ENVIRONMENT)
        self.assertIn("darwin", err)
        self.assertFalse((self.out / "manifest.json").exists())

    def test_a_url_that_cannot_be_described_safely_is_refused(self) -> None:
        # Un « / », « ? » ou « # » non encodé coupe l'autorité avant le « @ » : l'hôte lu serait l'utilisateur, et
        # le port, le début du mot de passe.
        for url in ("postgres://alice-synthetique:4242/motdepasse@db/test",
                    "postgres://alice-synthetique:4242?motdepasse@db/test",
                    "postgres://alice-synthetique:4242#motdepasse@db/test",
                    "postgres://alice-synthetique:motdepasse@[::1/test",
                    "postgres://db:pasunport/test",
                    "host=db user=alice-synthetique password=motdepasse"):
            with self.subTest(url):
                self.fresh_out()
                code, err = self.launch(runs=2, engine="postgres", pg_url=url)
                self.assertEqual(code, 3, err)
                self.assertIn(DSN, err)
                for secret in ("alice", "4242", "motdepasse"):
                    self.assertNotIn(secret, err)
                self.assertFalse(self.out.exists())

    def test_the_sqlite_transport_is_a_private_file(self) -> None:
        code, err = self.launch(profile="writes-small", runs=2)
        self.assertEqual(code, 0, err)
        manifest = self.manifest()
        self.assertEqual(manifest["transport"]["kind"], "sqlite")
        self.assertEqual(manifest["settings"], run.ENGINE_SETTINGS["sqlite"])
        self.assertEqual(manifest["pool"]["size"], 1)

    def test_a_lost_environment_aborts_the_series(self) -> None:
        code, err = self.launch("env-failure", runs=4, seed=7)
        self.assertEqual(code, 3, err)
        report = self.report()
        first = expected_order(4, 7)[0][0]
        self.assertEqual((report["status"], report["comparable_pairs"]), ("aborted", 0))
        self.assertIn(f"répétition 1, {first}", report["aborted"])
        self.assertIn("sort en 3", report["aborted"])
        [pair] = report["pairs"]
        self.assertEqual((pair["status"], pair["units"], pair["identity"]), ("aborted", None, None))
        self.assertEqual(list(pair["runs"]), [first])
        self.assertEqual(pair["runs"][first]["status"], "abnormal")
        self.assertEqual([path.name for path in (self.out / "runs").iterdir()], [f"01-{first}"])

    def test_a_run_that_cannot_be_launched_aborts_the_series(self) -> None:
        calls = {"n": 0}
        real = run.run_program

        def failing_fourth(*args, **kwargs):  # noqa: ANN002, ANN003, ANN202
            calls["n"] += 1
            if calls["n"] == 4:
                raise run.LaunchError("programme disparu")
            return real(*args, **kwargs)

        with mock.patch.object(run, "run_program", side_effect=failing_fourth):
            code, err = self.launch(runs=4, seed=7)
        self.assertEqual(code, 3, err)
        order = expected_order(4, 7)
        report = self.report()
        self.assertEqual((report["status"], report["comparable_pairs"]), ("aborted", 1))
        self.assertIn(f"répétition 2, {order[1][1]} : load rend 3", report["aborted"])
        self.assertEqual([pair["status"] for pair in report["pairs"]], ["comparable", "aborted"])
        self.assertEqual(list(report["pairs"][1]["runs"]), order[1])
        self.assertEqual(sorted(path.name for path in (self.out / "runs").iterdir()),
                         sorted(f"{index:02d}-{driver}" for index in (1, 2) for driver in run.LOAD_DRIVERS))

    def test_a_program_rebuilt_during_the_series_aborts_it(self) -> None:
        real = run.describe_environment
        calls = {"n": 0}

        def rebuilt_after_two_runs(program):  # noqa: ANN001, ANN202
            calls["n"] += 1  # 1 : le manifeste ; 2 et 3 : la première paire
            environment = real(program)
            return {**environment, "program_sha256": "0" * 64} if calls["n"] > 3 else environment

        with mock.patch.object(run, "describe_environment", side_effect=rebuilt_after_two_runs):
            code, err = self.launch(runs=2)
        self.assertEqual(code, 3, err)
        report = self.report()
        self.assertEqual((report["status"], report["comparable_pairs"]), ("aborted", 1))
        self.assertIn("reconstruit", report["aborted"])

    def test_the_warmup_is_a_tenth_of_a_short_worker_and_at_most_100_lots(self) -> None:
        cases = {("worker", 30000): 100, ("worker", 1000): 100, ("slow-consumer", 999): 99, ("worker", 5): 1,
                 ("writes", 30000): 0, ("growth", 5): 0, ("reads", 5): 0}
        for (scenario, requests), count in cases.items():
            with self.subTest(scenario=scenario, requests=requests):
                self.assertEqual(run.warmup_count(scenario, {"requests": requests, "rows": requests}), count)

    def test_the_engine_settings_are_those_of_the_drivers(self) -> None:
        crates = ROOT / "crates"
        sqlite = (crates / "driver-sqlite/src/Driver/SQLite3/Driver.rs").read_text(encoding="utf-8")
        postgres = (crates / "driver-postgres/src/Driver/PgSQL/Driver.rs").read_text(encoding="utf-8")
        direct = (crates / "load/src/direct.rs").read_text(encoding="utf-8")
        settings = run.ENGINE_SETTINGS
        self.assertEqual(settings["sqlite"]["journal_mode"], "WAL")
        self.assertIs(settings["sqlite"]["foreign_keys"], True)
        for source in (sqlite, direct):
            self.assertIn(".journal_mode(SqliteJournalMode::Wal)", source)
            self.assertIn(".foreign_keys(true)", source)
        # Attente d'un écrivain concurrent : celle du programme de charge, pour ses deux pilotes, et non le
        # défaut du pilote SQLite (5 s), qu'un fsync bloqué pendant un COMMIT épuise.
        harness = (crates / "load/src/harness.rs").read_text(encoding="utf-8")
        fresh = (crates / "load/src/fresh.rs").read_text(encoding="utf-8")
        busy, rows = settings["sqlite"]["busy_timeout_s"], settings["sqlite"]["row_buffer"]
        self.assertEqual(busy, 60)
        self.assertIn(f"pub const BUSY_TIMEOUT: Duration = Duration::from_secs({busy});", harness)
        self.assertIn("SqliteDriver::file(&self.path).with_busy_timeout(BUSY_TIMEOUT)", fresh)
        self.assertIn(".busy_timeout(BUSY_TIMEOUT)", direct)
        self.assertIn(f"DEFAULT_ROW_BUFFER: usize = {rows};", sqlite)
        self.assertIn(".row_buffer_size(DEFAULT_ROW_BUFFER)", direct)
        self.assertIn(f'APPLICATION_NAME: &str = "{settings["postgres"]["application_name"]}";', postgres)
        self.assertIn(".application_name(APPLICATION_NAME)", direct)
        for witness in (".min_connections(0)", ".test_before_acquire(false)", ".connect_lazy_with("):
            self.assertIn(witness, direct)

    def test_the_shipped_profiles_are_valid(self) -> None:
        profiles = run.load_profiles(run.PROFILES_PATH)
        self.assertEqual(set(profiles["profiles"]), {"worker-long", "slow-consumer", "writes-100k", "reads-fanout-2",
                                                     "reads-fanout-50", "growth-64k", "smoke"})
        self.assertIsInstance(profiles["version"], int)

    def test_the_declared_schemas_are_those_of_the_load_program(self) -> None:
        source = "".join(path.read_text(encoding="utf-8")
                         for path in sorted((ROOT / "crates" / "load" / "src").glob("*.rs")))
        source = re.sub(r"\\\n\s*", "", source)  # chaînes Rust continuées par « \ »
        self.assertEqual(set(run.LOAD_SCHEMAS), set(run.LOAD_CASES))
        for scenario, statements in run.LOAD_SCHEMAS.items():
            for statement in statements:
                with self.subTest(scenario=scenario, statement=statement):
                    # writes et growth créent leur table par un gabarit (crates/load/src/writes.rs).
                    template = re.sub(r"^CREATE TABLE (record|growth) ", "CREATE TABLE {table} ", statement)
                    self.assertTrue(statement in source or template in source)


if __name__ == "__main__":
    unittest.main()
