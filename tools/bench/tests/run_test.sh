#!/bin/sh
# Tests de tools/bench/run.py (docs/reference-php-et-memoire.md § X1.2) :
# test_run.py (lanceur, en processus) et test_compare.py (comparateur, en mémoire).
# Lancement depuis la racine du dépôt : sh tools/bench/tests/run_test.sh [-k <motif>]
# Dépendances hôte : sh, docker. Python standard dans un conteneur jetable, sans
# réseau, dépôt monté en lecture seule ; les corpus et sorties de test vivent dans /tmp.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2

docker run --rm --network none -u "$(id -u):$(id -g)" -e PYTHONDONTWRITEBYTECODE=1 \
  -v "$ROOT_DIR:/w:ro" -w /w python:3.13-slim \
  python -I -m unittest discover -s tools/bench/tests -p 'test_*.py' "$@"
