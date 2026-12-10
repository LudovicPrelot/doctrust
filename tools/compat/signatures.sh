#!/bin/sh
# Inventaire de compatibilité PHP (docs/compatibilite-php.md § K1.1 points 2 et 3).
#
#   sh tools/compat/signatures.sh files > file-map.tmp && mv file-map.tmp contracts/compat/php/file-map.json
#
# Installe la combinaison de référence dans un dossier jetable (tools/compat/lib.sh),
# puis lance tools/compat/signatures.php sans réseau dans php:8.4-cli.
# files [file-map.json] : inventaire par fichier et ressources conservées, sans
# charger les classes ; statut, tests et façade sont reconduits depuis le
# manifeste donné (par défaut le file-map.json versionné) pour une source
# d'empreinte inchangée (docs/compatibilite-php.md § K1.2).
# surface : API publique et protégée par réflexion isolée, à partir du
# file-map.json versionné :
#   sh tools/compat/signatures.sh surface [file-map.json] > surface.tmp && mv surface.tmp contracts/compat/php/surface.json
# Écrit le JSON sur stdout. Rend le code de signatures.php (1 : écart de version
# ou de révision), 2 en usage invalide ou si l'installation échoue.
# Dépendances hôte : sh, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
. "$ROOT_DIR/tools/compat/lib.sh"

map="$ROOT_DIR/contracts/compat/php/file-map.json"
case ${1:-} in
  files) mode=$1; [ -z "${2:-}" ] || map=$2 ;;
  surface) mode=$1; [ -z "${2:-}" ] || map=$2 ;;
  *) sed -n '4p;14p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac

work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
compat_install "$work" || exit 2
cp "$ROOT_DIR/sources.json" "$work/sources.json" || exit 2

if [ "$mode" = surface ]; then
  cp "$map" "$work/file-map.json" || exit 2
  compat_php "$work" signatures.php surface sources.json file-map.json
elif [ -f "$map" ]; then
  cp "$map" "$work/file-map.json" || exit 2
  compat_php "$work" signatures.php files sources.json file-map.json
else
  compat_php "$work" signatures.php files sources.json
fi
