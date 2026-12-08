#!/bin/sh
# Lance tools/compat/check-map.py dans un conteneur Python jetable, sans réseau,
# dépôt monté en lecture seule (docs/compatibilite-php.md § K1.2 point 3).
#
#   sh tools/compat/check-map.sh [--root <arbre>] [--php-src <paquet>=<dossier>]...
#
# --root : arbre contrôlé (défaut : racine du dépôt) ; --php-src : dossier, relatif
# à l'arbre, dont src/ est la source PHP du paquet. Rend le code de check-map.py
# (0 conforme, 1 écart, 2 usage invalide).
# Dépendances hôte : sh, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
PYTHON_IMAGE=python:3.13-slim

LINTER="$ROOT_DIR/tools/compat/check-map.py"
# Sans ce garde, docker créerait un dossier vide à la place du fichier monté.
[ -f "$LINTER" ] || { echo "check-map: $LINTER introuvable" >&2; exit 2; }

tree=$ROOT_DIR
if [ "${1:-}" = --root ]; then
  [ -n "${2:-}" ] || { echo "check-map: --root sans valeur" >&2; exit 2; }
  tree=$(CDPATH= cd -- "$2" && pwd) || exit 2
  shift 2
fi

docker run --rm --network none -u "$(id -u):$(id -g)" \
  -v "$LINTER:/check-map.py:ro" -v "$tree:/w:ro" -w /w \
  "$PYTHON_IMAGE" python -I /check-map.py --root /w "$@"
