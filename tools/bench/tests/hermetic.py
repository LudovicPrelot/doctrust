"""Environnement hermétique des tests du banc (tools/bench/tests).

Le lanceur refuse, sans la recopier, toute ligne de trace qui contient la valeur d'une variable au nom de secret
ou d'ORM_TEST_POSTGRES_URL, dès 4 caractères (run.environment_secrets). Les variables du poste ou du runner ne
doivent pas décider d'un test : PGPASSWORD vaut root sur les runners Windows de GitHub, et le SQL des lectures de
charge nomme la table root. Importé par les tests après run, une fois tools/bench rendu importable.
"""

from __future__ import annotations

import os
import unittest
from unittest import mock

import run


def scrub_secrets(test: unittest.TestCase) -> None:
    """Retire de l'environnement, le temps du test, chaque variable dont le lanceur tiendrait la valeur pour
    secrète (même règle, run.environment_secrets) : le test pose lui-même celles qu'il exerce. L'environnement
    d'origine revient au nettoyage du test."""
    environ = mock.patch.dict(os.environ)
    environ.start()
    test.addCleanup(environ.stop)
    for name in [name for name, value in os.environ.items() if run.environment_secrets({name: value})]:
        del os.environ[name]
