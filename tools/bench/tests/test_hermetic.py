"""Tests de tools/bench/tests/hermetic.py : les tests du banc partent d'un environnement sans variable au nom
de secret ni DSN, quelles que soient celles du poste ou du runner, et le retrouvent ensuite.

Lancement : sh tools/bench/tests/run_test.sh (Python standard en conteneur).
"""

from __future__ import annotations

import os
import pathlib
import sys
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]  # run, puis hermetic, même lancé directement sous -I

import run  # noqa: E402
import hermetic  # noqa: E402

# Valeurs synthétiques. DOCTRUST_LABEL n'a pas un nom de secret : elle reste, même si sa valeur figure dans une trace.
PLANTED = {"PGPASSWORD": "root", "DOCTRUST_DB_PASSWORD": "ledger", "GITHUB_TOKEN": "jeton-synthetique",
           run.DSN_ENV[0]: "postgres://doctrust@db:5432/test", "DOCTRUST_LABEL": "ledger"}


class HermeticTest(unittest.TestCase):
    def test_secret_variables_are_removed_for_the_test_then_restored(self) -> None:
        with mock.patch.dict(os.environ, PLANTED):
            case = unittest.TestCase()
            hermetic.scrub_secrets(case)
            self.assertEqual({name for name in PLANTED if name in os.environ}, {"DOCTRUST_LABEL"})
            self.assertEqual(run.environment_secrets(os.environ), [])
            case.doCleanups()
            self.assertEqual({name: os.environ.get(name) for name in PLANTED}, PLANTED)


if __name__ == "__main__":
    unittest.main()
