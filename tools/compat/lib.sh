# Fonctions partagées des outils de compatibilité PHP (docs/compatibilite-php.md § K1.1).
# À sourcer après avoir défini ROOT_DIR : . "$ROOT_DIR/tools/compat/lib.sh"
#
# compat_install <dossier>
#   Copie composer.json, composer.lock et les scripts PHP de tools/compat/ dans
#   <dossier>, valide que le lock est à jour, puis installe le lock avec
#   $COMPOSER_IMAGE (réseau, sans scripts ni plugins ni dépendances de
#   développement). Cette image embarque un PHP plus récent : seule l'exigence de
#   version PHP est ignorée ; Composer ne génère alors pas de platform_check.php
#   et chaque script PHP vérifie lui-même la version mineure attendue.
#   Rend 2 si le lock est périmé ou si l'installation échoue.
# compat_php <dossier> <arguments php...>
#   Lance php dans $PHP_IMAGE, sans réseau, sur <dossier> monté en lecture seule,
#   avertissements sur stderr. Rend le code retour de php.
# compat_digest <image>
#   Empreinte de l'image locale, ou son nom si elle est inconnue.

COMPOSER_IMAGE=composer:2.11.3
PHP_IMAGE=php:8.4-cli
COMPAT_REF="$ROOT_DIR/tools/compat/reference"

compat_install() {
  cp "$COMPAT_REF/composer.json" "$COMPAT_REF/composer.lock" "$COMPAT_REF"/*.php "$ROOT_DIR"/tools/compat/*.php "$1/" || return 2
  compat_user="$(id -u):$(id -g)"
  if ! docker run --rm -u "$compat_user" -e COMPOSER_HOME=/tmp/composer -v "$1:/app:ro" -w /app "$COMPOSER_IMAGE" \
    composer validate --no-check-publish --no-check-all --check-lock >&2; then
    echo "compat: composer.json ou composer.lock invalide (lock périmé ?)" >&2
    return 2
  fi
  if ! docker run --rm -u "$compat_user" -e COMPOSER_HOME=/tmp/composer -v "$1:/app" -w /app "$COMPOSER_IMAGE" \
    composer install --no-dev --no-scripts --no-plugins --no-interaction --no-progress \
    --ignore-platform-req=php >&2; then
    echo "compat: composer install a échoué" >&2
    return 2
  fi
}

compat_php() {
  compat_dir=$1
  shift
  docker run --rm --network none -u "$(id -u):$(id -g)" -v "$compat_dir:/app:ro" -w /app "$PHP_IMAGE" \
    php -d display_errors=stderr "$@"
}

compat_digest() {
  docker image inspect --format '{{index .RepoDigests 0}}' "$1" 2>/dev/null || echo "$1"
}
