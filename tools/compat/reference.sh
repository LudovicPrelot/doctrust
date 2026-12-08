#!/bin/sh
# Vérifie la combinaison PHP de référence (docs/compatibilite-php.md § K1.1 point 1).
#
#   sh tools/compat/reference.sh [--sources <sources.json>]
#
# 1. Installe tools/compat/reference/composer.lock dans un dossier jetable, avec
#    l'image $COMPOSER_IMAGE (réseau, sans scripts ni plugins, sans dépendances
#    de développement). Cette image embarque un PHP plus récent : seule
#    l'exigence de version PHP est ignorée à l'installation ; Composer ne
#    génère alors pas de platform_check.php et le probe vérifie lui-même la
#    version mineure de PHP. Le lock doit être à jour de composer.json.
# 2. Lance tools/compat/reference/probe.php dans $PHP_IMAGE, sans réseau, sur
#    une copie en lecture seule : ReflectionClass charge les classes témoins et
#    les révisions installées sont comparées à sources.json.
#
# Écrit le rapport JSON du probe sur stdout, complété des empreintes d'image.
# Rend 0 si tout concorde, 1 si une révision, une version ou un chemin diffère
# ou si PHP n'est pas à la version de reference_combination (écarts nommés sur
# stderr), 2 en usage invalide, si le lock est périmé ou si l'installation échoue.
# Interrompu (HUP, INT, TERM), il purge son dossier jetable et rend 130.
# Dépendances hôte : sh, git, jq, docker. Aucun runtime PHP sur l'hôte.
set -u

COMPOSER_IMAGE=composer:2.11.3
PHP_IMAGE=php:8.4-cli

ROOT_DIR=$(git rev-parse --show-toplevel 2>/dev/null) || ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
REF="$ROOT_DIR/tools/compat/reference"
sources="$ROOT_DIR/sources.json"

while [ $# -gt 0 ]; do
  case $1 in
    --sources) [ $# -ge 2 ] || { echo 'reference.sh: --sources demande un fichier' >&2; exit 2; }; sources=$2; shift 2 ;;
    *) sed -n '3,4p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done
[ -f "$sources" ] || { echo "reference.sh: $sources introuvable" >&2; exit 2; }

work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
cp "$REF/composer.json" "$REF/composer.lock" "$REF/probe.php" "$work/" || exit 2
cp "$sources" "$work/sources.json" || exit 2

user="$(id -u):$(id -g)"
if ! docker run --rm -u "$user" -e COMPOSER_HOME=/tmp/composer -v "$work:/app:ro" -w /app "$COMPOSER_IMAGE" \
  composer validate --no-check-publish --no-check-all --check-lock >&2; then
  echo "reference.sh: composer.json ou composer.lock invalide (lock périmé ?)" >&2
  exit 2
fi
if ! docker run --rm -u "$user" -e COMPOSER_HOME=/tmp/composer -v "$work:/app" -w /app "$COMPOSER_IMAGE" \
  composer install --no-dev --no-scripts --no-plugins --no-interaction --no-progress \
  --ignore-platform-req=php >&2; then
  echo "reference.sh: composer install a échoué" >&2
  exit 2
fi

report=$(docker run --rm --network none -u "$user" -v "$work:/app:ro" -w /app "$PHP_IMAGE" \
  php -d display_errors=stderr probe.php sources.json)
rc=$?
case $rc in
  0 | 1) ;;
  *) echo "reference.sh: le probe a échoué (rc=$rc)" >&2; exit 2 ;;
esac

digest() { docker image inspect --format '{{index .RepoDigests 0}}' "$1" 2>/dev/null || echo "$1"; }
printf '%s' "$report" | jq --arg c "$(digest "$COMPOSER_IMAGE")" --arg p "$(digest "$PHP_IMAGE")" \
  '. + {images: {composer: $c, php: $p}}' || exit 2
exit "$rc"
