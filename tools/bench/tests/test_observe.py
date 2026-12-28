"""Tests de --observe dans tools/bench/run.py (docs/reference-php-et-memoire.md § X1.4, point 2 ; DOCT-130) : série
périodique du RSS sur le PID exact du programme, échantillons du programme après chaque fin d'unité, PID vérifié,
systèmes non pris en charge.

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur). La CI les rejoue aussi sous Windows,
où la série passe par K32GetProcessMemoryInfo.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
FAKE = HERE / "fake_load.py"
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402

STATUS = ("Name:\tdoctrust-load\nState:\tS (sleeping)\nVmPeak:\t   20480 kB\nVmHWM:\t    9000 kB\n"
          "VmRSS:\t    8192 kB\nThreads:\t1\n")
HEAVY = 128 << 20  # fake_load.HEAVY_BYTES : mémoire écrite par un fils, bien au-delà de celle du lanceur
# Charges du faux programme et leurs unités : 3 paquets, 3 lectures, 40 lots.
LOADS = {
    "writes": (["--scenario", "writes", "--rows", "1203", "--batch-size", "500", "--incomplete-batch", "1"], 3),
    "reads": (["--scenario", "reads", "--roots", "250", "--fanout", "3", "--chunk", "100"], 3),
    "worker": (["--scenario", "worker", "--requests", "40", "--concurrency", "4", "--rate", "1000", "--keys", "16",
                "--corpus", "200"], 40),
}
SAMPLE = {"at_us": 10, "rss_bytes": 8_000, "peak_bytes": 9_000, "in_flight": 1, "leased": 2}
ENGINE = {"pid": 4242, "engine": "sqlite", "embedded": True, "source": "/proc/self/status"}


class Reader:
    """Lecteur simulé : rend ses relevés dans l'ordre, puis None (processus fini), ou lève failure à leur place."""

    def __init__(self, values: list[tuple[int, int]], failure: Exception | None = None) -> None:
        self.values = list(values)
        self.failure = failure
        self.closed = False

    def read(self) -> tuple[int, int] | None:
        if self.values:
            return self.values.pop(0)
        if self.failure is not None:
            raise self.failure
        return None

    def close(self) -> None:
        self.closed = True


def own_peak() -> int:
    """Pic mémoire du processus de test, qui est aussi le lanceur : il doit rester sous HEAVY pour qu'un pic
    au-delà ne puisse venir que du fils."""
    reader = run.open_memory_reader(os.getpid())
    try:
        return reader.read()[1]
    finally:
        reader.close()


class MemoryTest(unittest.TestCase):
    def test_the_status_gives_the_resident_set_and_its_peak_in_bytes(self) -> None:
        self.assertEqual(run.parse_proc_status(STATUS), (8_192 * 1_024, 9_000 * 1_024))

    def test_a_status_without_its_memory_proves_the_end_of_the_process(self) -> None:
        # Le noyau n'écrit VmRSS que tant que le processus a sa mémoire : zombie, ou en train de la rendre.
        for status in ("Name:\tx\nState:\tZ (zombie)\nThreads:\t1\n", "State:\tR (running)\nVmHWM:\t9000 kB\n",
                       "State:\tS (sleeping)\nVmRSSx:\t8192 kB\nVmHWM:\t9000 kB\n"):
            with self.subTest(status=status):
                self.assertIsNone(run.parse_proc_status(status))

    def test_unreadable_counters_are_a_failed_reading_not_an_end(self) -> None:
        for status in ("State:\tS (sleeping)\nVmRSS:\t8192 kB\n", "State:\tS\nVmRSS:\t8192 kB\nVmHWM:\tbeaucoup kB\n",
                       "State:\tS\nVmRSS:\t8192\nVmHWM:\t9000 kB\n", "VmRSS:\t8192 kB\nVmHWM:\t9000 kB\n", ""):
            with self.subTest(status=status), self.assertRaises(run.MemoryReadError):
                run.parse_proc_status(status)

    @unittest.skipUnless(sys.platform == "linux", "/proc/<pid>/status")
    def test_on_linux_only_a_gone_or_zombie_process_ends_the_series(self) -> None:
        child = subprocess.Popen([sys.executable, "-c", "pass"])
        reader = run.ProcStatusReader(child.pid)
        try:
            os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOWAIT)  # fini, pas encore récolté : zombie
            self.assertIsNone(reader.read())
        finally:
            child.wait()
        self.assertIsNone(reader.read())  # récolté : plus de /proc/<pid>
        reader.path = tempfile.gettempdir()  # un dossier : erreur de lecture, sans preuve de fin
        with self.assertRaises(run.MemoryReadError):
            reader.read()

    @unittest.skipUnless(sys.platform == "win32", "K32GetProcessMemoryInfo")
    def test_on_windows_only_a_signalled_handle_ends_the_series(self) -> None:
        child = subprocess.Popen([sys.executable, "-c", "pass"])
        reader = run.WindowsMemoryReader(child.pid)
        try:
            child.wait()
            self.assertIsNone(reader.read())  # le handle du lanceur reste valide et signalé
        finally:
            reader.close()
        refused = run.WindowsMemoryReader(0)  # le processus inactif du système ne s'ouvre pas
        with self.assertRaises(run.MemoryReadError) as raised:
            refused.read()
        self.assertIn("OpenProcess", str(raised.exception))

    def test_a_failed_reading_leaves_the_series_faulty(self) -> None:
        for failure, reason in ((run.MemoryReadError("VmRSS illisible"), "relevé impossible : VmRSS illisible"),
                                (ValueError("imprévu"), "relevé impossible : ValueError : imprévu")):
            with self.subTest(reason=reason):
                reader = Reader([(8_000, 9_000)], failure)
                watch = run.MemoryWatch(reader, 0.0, interval=0.001, clock=iter([0.1, 0.2]).__next__).start()
                watch.join()
                report = watch.report(1)
                self.assertEqual((report["problem"], len(report["samples"]), report["max_gap_ms"]), (reason, 1, 100))
                self.assertTrue(reader.closed)

    def test_the_largest_gap_runs_from_the_launch_to_the_end_of_the_series(self) -> None:
        self.assertEqual(run.max_gap_ms(0.0, [0.01, 0.26, 0.51], 0.6), 250)
        self.assertEqual(run.max_gap_ms(0.0, [0.2], 1.4), 1200)  # du dernier relevé à la fin
        self.assertEqual(run.max_gap_ms(0.0, [0.9, 1.0], 1.1), 900)  # du lancement au premier relevé
        self.assertIsNone(run.max_gap_ms(0.0, [], 1.0))

    def test_the_series_holds_each_reading_until_the_process_ends(self) -> None:
        clock = iter([0.1, 0.35, 0.6]).__next__
        reader = Reader([(8_000, 9_000), (8_500, 9_000)])
        watch = run.MemoryWatch(reader, 0.0, interval=0.001, clock=clock).start()
        watch.join()
        report = watch.report(4242)
        self.assertEqual(report["samples"], [{"t_ms": 100, "rss_bytes": 8_000, "peak_bytes": 9_000},
                                             {"t_ms": 350, "rss_bytes": 8_500, "peak_bytes": 9_000}])
        self.assertEqual((report["pid"], report["peak_bytes"], report["max_gap_ms"], report["problem"]),
                         (4242, 9_000, 250, None))
        self.assertTrue(reader.closed)

    def test_a_gap_of_more_than_a_second_or_no_reading_is_a_faulty_series(self) -> None:
        clock = iter([0.1, 1.6, 1.7]).__next__
        watch = run.MemoryWatch(Reader([(8_000, 9_000), (8_000, 9_000)]), 0.0, interval=0.001, clock=clock).start()
        watch.join()
        self.assertEqual(watch.report(1)["max_gap_ms"], 1500)
        self.assertIn("1500 ms", watch.report(1)["problem"])
        watch = run.MemoryWatch(Reader([]), 0.0, interval=0.001, clock=iter([0.5]).__next__).start()
        watch.join()
        self.assertEqual(watch.report(1)["samples"], [])
        self.assertIn("aucun relevé", watch.report(1)["problem"])

    def test_a_live_child_is_read_on_its_exact_pid_at_least_every_second(self) -> None:
        # Le fils écrit HEAVY octets, le dit, puis attend : relevé par /proc ou K32GetProcessMemoryInfo, chaque
        # point atteint cette taille, que le lanceur n'atteint pas.
        code = f"import time; data = b'x' * {HEAVY}; print('pret', flush=True); time.sleep(1.5)"
        child = subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(child.stdout.readline().strip(), "pret")
            watch = run.MemoryWatch(run.open_memory_reader(child.pid), time.monotonic()).start()
            time.sleep(1.2)
            watch.stop()
        finally:
            child.wait()
            child.stdout.close()
        report = watch.report(child.pid)
        self.assertIsNone(report["problem"], report)
        self.assertGreaterEqual(len(report["samples"]), 3, report)
        self.assertLessEqual(report["max_gap_ms"], run.MAX_SAMPLE_GAP_MS)
        for sample in report["samples"]:
            self.assertGreaterEqual(sample["rss_bytes"], HEAVY, sample)
            self.assertGreaterEqual(sample["peak_bytes"], sample["rss_bytes"])
        self.assertLess(own_peak(), HEAVY)

    def test_samples_and_engines_hold_only_their_integers(self) -> None:
        run.check_sample("sample", dict(SAMPLE))
        run.check_engine("engine", dict(ENGINE))
        for data in ({**SAMPLE, "peak_bytes": 7_999}, {**SAMPLE, "extra": 1}, {**SAMPLE, "leased": True},
                     {**SAMPLE, "in_flight": -1}, {key: SAMPLE[key] for key in SAMPLE if key != "at_us"}):
            with self.subTest(data=data), self.assertRaises(run.TraceError):
                run.check_sample("sample", data)
        for data in ({**ENGINE, "engine": "mysql"}, {**ENGINE, "embedded": 1}, {**ENGINE, "pid": 0},
                     {**ENGINE, "source": "ps"}, {**ENGINE, "message": "x"}):
            with self.subTest(data=data), self.assertRaises(run.TraceError):
                run.check_engine("engine", data)


class ObservedLoadTest(unittest.TestCase):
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

    def launch(self, variant: str, *extra: str, load: str = "writes", command: str = "load") -> int:
        argv = [command, "--engine", "sqlite", *LOADS[load][0], "--out", str(self.out), "--program", sys.executable,
                f"--program-arg={FAKE}", f"--program-arg={variant}", *extra]
        err, out = io.StringIO(), io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(out):
            code = run.main(argv)
        self.stderr = err.getvalue()
        return code

    def report(self, folder: str = "") -> dict:
        return json.loads((self.out / folder / "report.json").read_text(encoding="utf-8"))

    def program_argv(self, case: str, folder: str = "") -> list[str]:
        return json.loads((self.out / folder / "stderr" / f"{case}.log").read_text(encoding="utf-8").splitlines()[0])

    def test_an_observed_load_counts_one_sample_per_unit_on_the_exact_pid(self) -> None:
        for load, (_, units) in LOADS.items():
            with self.subTest(load=load):
                self.fresh_out()
                self.assertEqual(self.launch("ok", "--observe", load=load), run.EXIT_OK, self.stderr)
                report = self.report()
                observation, memory = report["observation"], report["run"]["memory"]
                self.assertEqual((report["status"], report["observe"]), ("conforming", True))
                self.assertEqual((observation["samples"], observation["problem"]), (units, None), observation)
                self.assertEqual(observation["pid"], memory["pid"])
                self.assertEqual(observation["engine"]["engine"], "sqlite")
                self.assertIsNone(memory["problem"], memory)
                self.assertGreaterEqual(len(memory["samples"]), 1)
                self.assertEqual(memory["source"], run.memory_source())
                self.assertIn("--observe", self.program_argv(run.LOAD_CASES[load]))

    def test_without_observe_the_load_is_not_watched(self) -> None:
        self.assertEqual(self.launch("ok"), run.EXIT_OK, self.stderr)
        report = self.report()
        self.assertEqual((report["observe"], report["observation"]), (False, None))
        self.assertNotIn("memory", report["run"])
        self.assertNotIn("--observe", self.program_argv("load.writes"))

    def test_observed_events_stay_unknown_without_observe(self) -> None:
        # Sans --observe, la trace reste celle de X1.3 : sample et engine y sont des types inconnus.
        self.assertEqual(self.launch("observed-always"), run.EXIT_ABNORMAL)
        report = self.report()
        self.assertEqual((report["status"], report["run"]["trace"]), ("abnormal", "invalid"))
        self.assertIn("événement inconnu : 'engine'", report["run"]["problem"]["reason"])

    def test_a_unit_without_its_sample_is_abnormal(self) -> None:
        for load in LOADS:
            with self.subTest(load=load):
                self.fresh_out()
                self.assertEqual(self.launch("missing-sample", "--observe", load=load), run.EXIT_ABNORMAL)
                report = self.report()
                self.assertEqual(report["status"], "abnormal")
                self.assertEqual(report["comparison"]["verdict"], "conforming")
                self.assertIn("étape 1 : aucun échantillon", report["observation"]["problem"])

    def test_another_pid_than_the_one_watched_is_abnormal(self) -> None:
        self.assertEqual(self.launch("foreign-pid", "--observe"), run.EXIT_ABNORMAL)
        problem = self.report()["observation"]["problem"]
        self.assertIn("PID", problem)
        self.assertIn("pas le processus échantillonné", problem)

    def test_an_engine_out_of_its_place_is_abnormal(self) -> None:
        # Après une autre ligne de setup, ou juste après lifecycle start mais en run : deux défauts distincts.
        for variant in ("late-engine", "run-engine"):
            with self.subTest(variant=variant):
                self.fresh_out()
                self.assertEqual(self.launch(variant, "--observe"), run.EXIT_ABNORMAL, self.stderr)
                self.assertIn("engine suit directement lifecycle start, en setup",
                              self.report()["observation"]["problem"])

    def test_the_series_reads_the_program_not_the_launcher(self) -> None:
        # Le faux programme garde HEAVY octets écrits : seul son PID, pas celui du lanceur, porte ce pic.
        self.assertEqual(self.launch("heavy", "--observe"), run.EXIT_OK, self.stderr)
        memory = self.report()["run"]["memory"]
        self.assertIsNone(memory["problem"], memory)
        self.assertGreaterEqual(memory["peak_bytes"], HEAVY, memory)
        self.assertLess(own_peak(), HEAVY)

    def watched_order(self, variant: str, *extra: str) -> tuple[int, list[str]]:
        """Code et suite des arrêts de la série (stop), arrêts forcés (kill) et attentes (wait) du programme
        observé, dans l'ordre où le lanceur les fait."""
        calls: list[tuple[str, int | None]] = []
        wait, kill = subprocess.Popen.wait, run.kill_tree

        def recording_wait(proc: subprocess.Popen, *args: object, **kwargs: object) -> int:
            calls.append(("wait", proc.pid))
            return wait(proc, *args, **kwargs)

        def recording_kill(proc: subprocess.Popen) -> None:
            calls.append(("kill", proc.pid))
            kill(proc)

        class Watch(run.MemoryWatch):
            def stop(self) -> None:
                calls.append(("stop", None))
                super().stop()

        with mock.patch.object(subprocess.Popen, "wait", recording_wait), \
                mock.patch.object(run, "kill_tree", recording_kill), mock.patch.object(run, "MemoryWatch", Watch):
            code = self.launch(variant, "--observe", *extra)
        pid = self.report()["run"]["memory"]["pid"]
        return code, [kind for kind, of in calls if of in (None, pid)]

    def test_the_series_stops_before_the_program_is_waited_for(self) -> None:
        # Attendu, le processus est récolté et son PID libéré : la série doit déjà être close.
        code, calls = self.watched_order("ok")
        self.assertEqual(code, run.EXIT_OK, self.stderr)
        self.assertLess(calls.index("stop"), calls.index("wait"), calls)

    def test_the_series_stops_before_the_program_is_killed(self) -> None:
        code, calls = self.watched_order("hang", "--timeout", "1")
        self.assertEqual(code, run.EXIT_ABNORMAL, self.stderr)
        self.assertLess(calls.index("stop"), calls.index("kill"), calls)

    def test_a_series_with_a_hole_of_more_than_a_second_is_abnormal(self) -> None:
        # Le programme vit 1,2 s : relevé toutes les 5 s, la série n'a qu'un point, suivi d'un trou de 1,2 s.
        with mock.patch.object(run, "SAMPLE_INTERVAL_S", 5.0):
            self.assertEqual(self.launch("linger", "--observe"), run.EXIT_ABNORMAL)
        report = self.report()
        self.assertGreater(report["run"]["memory"]["max_gap_ms"], run.MAX_SAMPLE_GAP_MS)
        self.assertIn("série du lanceur", report["observation"]["problem"])

    def test_a_lingering_program_is_read_at_least_every_second(self) -> None:
        self.assertEqual(self.launch("linger", "--observe"), run.EXIT_OK, self.stderr)
        memory = self.report()["run"]["memory"]
        self.assertGreaterEqual(len(memory["samples"]), 3, memory)
        self.assertLessEqual(memory["max_gap_ms"], run.MAX_SAMPLE_GAP_MS)

    def test_the_witness_leaves_samples_and_engines_out_of_the_identity(self) -> None:
        # Sous sqlx, le faux programme relève d'autres RSS, et son PID diffère toujours.
        self.assertEqual(self.launch("ok", "--observe", load="worker", command="witness"), run.EXIT_OK, self.stderr)
        report = self.report()
        self.assertEqual(report["status"], "comparable")
        for driver in run.LOAD_DRIVERS:
            self.assertEqual(self.report(driver)["observation"]["samples"], 40)

    def test_an_unsupported_system_refuses_observation(self) -> None:
        for command in ("load", "witness"):
            with self.subTest(command=command):
                self.fresh_out()
                with mock.patch.object(run.sys, "platform", "darwin"):
                    self.assertEqual(self.launch("ok", "--observe", command=command), run.EXIT_ENVIRONMENT)
                self.assertIn("darwin", self.stderr)
                self.assertFalse(self.out.exists())
        # Sans --observe, rien n'est relevé : la charge passe partout.
        self.fresh_out()
        with mock.patch.object(run.sys, "platform", "darwin"):
            self.assertEqual(self.launch("ok"), run.EXIT_OK, self.stderr)


if __name__ == "__main__":
    unittest.main()
