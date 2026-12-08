#!/bin/sh
# Profil d'application Doctrine (docs/compatibilite-php.md § K1.1 point 2 et « Fini »).
#
#   sh tools/compat/profile.sh [--app <dossier backend>] [--name <nom>] [--scenarios <fichier>]
#   (défauts : ../caracal/backend, caracal, tools/compat/profiles/<nom>.scenarios.json)
#   régénération : sh tools/compat/profile.sh > caracal.tmp && mv caracal.tmp contracts/compat/php/profiles/caracal.json
#
# Installe la combinaison de référence (tools/compat/lib.sh), puis lance
# tools/compat/profile.php dans php:8.4-cli sans réseau. De l'application, seuls
# src/, tests/, migrations/, config/packages/doctrine.yaml et messenger.yaml,
# composer.json et composer.lock sont montés, en lecture seule : ni .env, ni secrets, ni vendor/.
# Écrit le profil JSON sur stdout. Rend le code de profile.php (1 : PHP pas à
# la version attendue), 2 en usage invalide, application incomplète ou
# installation en échec. Dépendances hôte : sh, git, docker.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
. "$ROOT_DIR/tools/compat/lib.sh"

app="$ROOT_DIR/../caracal/backend"
name=caracal
scenarios=""
while [ $# -gt 0 ]; do
  case $1 in
    --app | --name | --scenarios)
      [ $# -ge 2 ] || { echo "profile.sh: $1 demande une valeur" >&2; exit 2; }
      case $1 in --app) app=$2 ;; --name) name=$2 ;; --scenarios) scenarios=$2 ;; esac
      shift 2 ;;
    *) sed -n '4,5p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done
[ -n "$scenarios" ] || scenarios="$ROOT_DIR/tools/compat/profiles/$name.scenarios.json"
app=$(CDPATH= cd -- "$app" 2>/dev/null && pwd) || { echo "profile.sh: application introuvable" >&2; exit 2; }
for f in src composer.json composer.lock config/packages/doctrine.yaml; do
  [ -e "$app/$f" ] || { echo "profile.sh: $app/$f manquant" >&2; exit 2; }
done
[ -f "$scenarios" ] || { echo "profile.sh: $scenarios introuvable" >&2; exit 2; }

commit=$(git -C "$app" rev-parse HEAD 2>/dev/null) || { echo "profile.sh: $app n'est pas dans un dépôt Git" >&2; exit 2; }
dirty=0
[ -z "$(git -C "$app" status --porcelain --ignored -- src tests migrations config/packages/doctrine.yaml config/packages/messenger.yaml composer.json composer.lock)" ] || dirty=1

work=$(mktemp -d) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
compat_install "$work" || exit 2
cp "$ROOT_DIR/sources.json" "$work/sources.json" || exit 2
cp "$ROOT_DIR/contracts/compat/php/surface.json" "$work/surface.json" || exit 2
cp "$scenarios" "$work/scenarios.json" || exit 2
mkdir -p "$work/app/src" "$work/app/tests" "$work/app/migrations" "$work/app/config/packages" || exit 2
: > "$work/app/config/packages/messenger.yaml"
: > "$work/app/composer.json"
: > "$work/app/composer.lock"
: > "$work/app/config/packages/doctrine.yaml"

set -- -v "$work:/app:ro" -v "$app/src:/app/app/src:ro"
[ -d "$app/tests" ] && set -- "$@" -v "$app/tests:/app/app/tests:ro"
[ -d "$app/migrations" ] && set -- "$@" -v "$app/migrations:/app/app/migrations:ro"
[ -f "$app/config/packages/messenger.yaml" ] \
  && set -- "$@" -v "$app/config/packages/messenger.yaml:/app/app/config/packages/messenger.yaml:ro"
docker run --rm --network none -u "$(id -u):$(id -g)" "$@" \
  -v "$app/config/packages/doctrine.yaml:/app/app/config/packages/doctrine.yaml:ro" \
  -v "$app/composer.json:/app/app/composer.json:ro" \
  -v "$app/composer.lock:/app/app/composer.lock:ro" \
  -w /app "$PHP_IMAGE" \
  php -d display_errors=stderr profile.php sources.json surface.json scenarios.json "$name" "$commit" "$dirty"
