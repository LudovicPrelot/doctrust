#!/bin/sh
# Cas exécutables de compatibilité (docs/compatibilite-php.md § K1.1 point 3).
#
#   sh tools/compat/cases.sh [cas...]     (sans argument : tous les cas)
#
# Installe la combinaison de référence (tools/compat/lib.sh) et lance chaque
# tools/compat/cases/<cas>.php dans php:8.4-cli sans réseau, SQLite en mémoire,
# données synthétiques. Écrit une ligne JSON par cas {case, ok, checks}.
# Rend 0 si tous réussissent, 1 sinon, 2 en usage invalide ou si l'installation
# échoue. Dépendances hôte : sh, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
. "$ROOT_DIR/tools/compat/lib.sh"
CASES="$ROOT_DIR/tools/compat/cases"

if [ $# -eq 0 ]; then
  set -- $(cd "$CASES" && ls *.php | grep -v '^bootstrap\.php$' | sed 's/\.php$//' | sort)
fi
for c in "$@"; do
  [ -f "$CASES/$c.php" ] || { echo "cases.sh: cas inconnu « $c »" >&2; exit 2; }
done

work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
compat_install "$work" || exit 2
cp -R "$CASES" "$work/cases" || exit 2

status=0
for c in "$@"; do
  compat_php "$work" "cases/$c.php" || status=1
done
exit "$status"
