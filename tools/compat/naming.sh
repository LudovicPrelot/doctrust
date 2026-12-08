#!/bin/sh
# Règles de nommage Rust du profil (docs/compatibilite-php.md § K1.2 point 2).
#
#   sh tools/compat/naming.sh > naming.tmp && mv naming.tmp contracts/compat/php/naming.json
#   sh tools/compat/naming.sh <profil.json> <surface.json> <file-map.json>
#
# Croise le profil d'application, surface.json et file-map.json par
# tools/compat/naming.jq et écrit le JSON sur stdout. Sans argument : profil
# Caracal et contrats versionnés. Rend 2 en usage invalide ou si jq échoue.
# Dépendances hôte : sh, jq.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
CONTRACTS="$ROOT_DIR/contracts/compat/php"

if [ $# -eq 0 ]; then
  set -- "$CONTRACTS/profiles/caracal.json" "$CONTRACTS/surface.json" "$CONTRACTS/file-map.json"
elif [ $# -ne 3 ]; then
  sed -n '4,5p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
fi
for file in "$@"; do
  [ -f "$file" ] || { echo "naming: $file introuvable" >&2; exit 2; }
done

jq -n --indent 4 --slurpfile profile "$1" --slurpfile surface "$2" --slurpfile map "$3" \
  -f "$ROOT_DIR/tools/compat/naming.jq" || exit 2
