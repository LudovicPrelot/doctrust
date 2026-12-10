#!/bin/sh
# Valide les fixtures de conformité (docs/reference-php-et-memoire.md § X1.1) dans
# un conteneur Python jetable, sans réseau, dépôt monté en lecture seule.
#
#   sh tools/fixtures/validate.sh [--root <arbre>]
#
# Rend le code de validate.py : 0 conforme, 1 écart, 2 usage invalide.
# Dépendances hôte : sh, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2

docker run --rm --network none -u "$(id -u):$(id -g)" -e PYTHONDONTWRITEBYTECODE=1 \
  -v "$ROOT_DIR:/w:ro" -w /w python:3.13-slim \
  python -I tools/fixtures/validate.py --root /w "$@"
