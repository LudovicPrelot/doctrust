#!/bin/sh
# Inventaire de compatibilité PHP (docs/compatibilite-php.md § K1.1 points 2 et 3).
#
#   sh tools/compat/signatures.sh files > file-map.tmp && mv file-map.tmp contracts/compat/php/file-map.json
#
# Installe la combinaison de référence dans un dossier jetable (tools/compat/lib.sh),
# puis lance tools/compat/signatures.php sans réseau dans php:8.4-cli.
# files : inventaire par fichier, sans charger les classes.
# Écrit le JSON sur stdout. Rend le code de signatures.php (1 : écart de version
# ou de révision), 2 en usage invalide ou si l'installation échoue.
# Dépendances hôte : sh, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
. "$ROOT_DIR/tools/compat/lib.sh"

case ${1:-} in
  files) mode=$1 ;;
  *) sed -n '4p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac

work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
compat_install "$work" || exit 2
cp "$ROOT_DIR/sources.json" "$work/sources.json" || exit 2

compat_php "$work" signatures.php "$mode" sources.json
