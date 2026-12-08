#!/bin/sh
# Tests de la combinaison PHP de référence (docs/compatibilite-php.md § K1.1 point 1).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/reference_test.sh
# Dépendances hôte : sh, git, jq ; docker pour les cas d'intégration
# (images composer:<version> et php:8.4-cli, réseau pour Packagist).
# DOCTRUST_COMPAT_STATIC=1 ne lance que les cas statiques.
set -u

ROOT_DIR=$(git rev-parse --show-toplevel) || exit 2
REF="$ROOT_DIR/tools/compat/reference"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/reference.sh"

ORM_TAG=3.8.0
DBAL_TAG=4.6.0

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

# Version Composer normalisée (sans « v » initial) : lock_field <paquet> <version|reference>
lock_field() {
  jq -r --arg p "$1" --arg f "$2" \
    '.packages[] | select(.name == $p) | if $f == "version" then (.version | ltrimstr("v")) else .source.reference end' \
    "$REF/composer.lock"
}

# --- K1.1.a : la combinaison est déclarée et verrouillée ----------------------

test_reference_files_exist() {
  for f in composer.json composer.lock; do
    if [ -f "$REF/$f" ]; then ok "tools/compat/reference/$f existe"
    else ko "tools/compat/reference/$f existe" "$REF/$f"; fi
  done
}

test_composer_json_pins_the_published_tags() {
  [ -f "$REF/composer.json" ] || { ko "composer.json épingle les tags publiés" "fichier absent"; return; }
  got=$(jq -r '[.require["doctrine/orm"], .require["doctrine/dbal"], .require.php] | join(" ")' "$REF/composer.json")
  if [ "$got" = "$ORM_TAG $DBAL_TAG ~8.4.0" ]; then ok "composer.json exige orm $ORM_TAG, dbal $DBAL_TAG et PHP 8.4"
  else ko "composer.json exige orm $ORM_TAG, dbal $DBAL_TAG et PHP 8.4" "$got"; fi
}

test_lock_resolves_the_combination() {
  [ -f "$REF/composer.lock" ] || { ko "composer.lock résout la combinaison" "fichier absent"; return; }
  orm=$(lock_field doctrine/orm version)
  dbal=$(lock_field doctrine/dbal version)
  bundle=$(lock_field doctrine/doctrine-bundle version)
  if [ "$orm $dbal" = "$ORM_TAG $DBAL_TAG" ]; then ok "le lock résout orm $orm et dbal $dbal"
  else ko "le lock résout orm $ORM_TAG et dbal $DBAL_TAG" "orm=$orm dbal=$dbal"; fi
  case $bundle in
    3.*) ok "le lock résout doctrine-bundle 3.x ($bundle)" ;;
    *) ko "le lock résout doctrine-bundle 3.x" "doctrine-bundle=$bundle" ;;
  esac
  # Symfony 8.2 : README et décision du 2026-12-08 (8.0.* bloqué par avis Packagist).
  fb=$(lock_field symfony/framework-bundle version)
  case $fb in
    8.2.*) ok "le lock résout symfony/framework-bundle 8.2 ($fb)" ;;
    *) ko "le lock résout symfony/framework-bundle 8.2" "symfony/framework-bundle=$fb" ;;
  esac
  if [ "$(jq '."packages-dev" | length' "$REF/composer.lock")" = 0 ]; then ok "le lock n'a aucune dépendance de développement"
  else ko "le lock n'a aucune dépendance de développement"; fi
}

test_sources_follow_the_lock() {
  [ -f "$REF/composer.lock" ] || { ko "sources.json suit le lock" "composer.lock absent"; return; }
  n=$(jq '.repositories | length' "$SOURCES")
  i=0
  while [ "$i" -lt "$n" ]; do
    entry=$(jq -c ".repositories[$i]" "$SOURCES")
    i=$((i + 1))
    pkg=$(printf '%s' "$entry" | jq -r .package)
    lock_rev=$(lock_field "$pkg" reference)
    if [ -z "$lock_rev" ]; then
      # Hors combinaison : le motif doit être écrit.
      reason=$(printf '%s' "$entry" | jq -r '.outside_combination // empty')
      if [ -n "$reason" ]; then ok "$pkg hors combinaison, motif déclaré"
      else ko "$pkg absent du lock sans motif outside_combination"; fi
      continue
    fi
    if printf '%s' "$entry" | jq -e 'has("outside_combination")' >/dev/null; then
      ko "$pkg est dans le lock mais marqué outside_combination"
      continue
    fi
    want="$(lock_field "$pkg" version) $lock_rev"
    got=$(printf '%s' "$entry" | jq -r '"\(.version // "") \(.revision)"')
    if [ "$got" = "$want" ]; then ok "$pkg suit le lock ($want)"
    else ko "$pkg suit le lock" "sources.json=« $got » lock=« $want »"; fi
    if printf '%s' "$entry" | jq -e 'has("branch")' >/dev/null; then
      ko "$pkg est épinglé sur un tag, pas une branche" "$(printf '%s' "$entry" | jq -r .branch)"
    fi
  done
}

test_lock_doctrine_packages_are_in_sources() {
  [ -f "$REF/composer.lock" ] || { ko "chaque paquet doctrine/* du lock figure dans sources.json" "composer.lock absent"; return; }
  missing=$(jq -r --slurpfile s "$SOURCES" \
    '[$s[0].repositories[].package] as $known | .packages[].name | select(startswith("doctrine/")) | select(. as $n | $known | index($n) | not)' \
    "$REF/composer.lock" | tr '\n' ' ')
  if [ -z "$missing" ]; then ok "chaque paquet doctrine/* du lock figure dans sources.json"
  else ko "chaque paquet doctrine/* du lock figure dans sources.json" "absents : $missing"; fi
}

test_local_checkouts_match_sources() {
  php_root="$ROOT_DIR/$(jq -r .php_root "$SOURCES")"
  if [ ! -d "$php_root" ]; then
    skip "les checkouts locaux sont aux révisions de sources.json" "$php_root absent (CI ou clone isolé)"
    return
  fi
  jq -r '.repositories[] | select(has("outside_combination") | not) | "\(.directory) \(.revision)"' "$SOURCES" |
    while read -r dir rev; do
      head=$(git -C "$php_root/$dir" rev-parse HEAD 2>/dev/null || echo absent)
      if [ "$head" = "$rev" ]; then echo "ok $dir"; else echo "ko $dir HEAD=$head attendu=$rev"; fi
    done > "$TMP/checkouts"
  while read -r status dir rest; do
    if [ "$status" = ok ]; then ok "../doctrine-php/$dir est à la révision de sources.json"
    else ko "../doctrine-php/$dir est à la révision de sources.json" "$rest"; fi
  done < "$TMP/checkouts"
}

# --- K1.1.a : l'autoload réel charge la combinaison ---------------------------

test_autoload_loads_the_reference() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "l'autoload réel charge orm et dbal de référence" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  out=$(sh "$SCRIPT" 2>"$TMP/stderr")
  rc=$?
  if [ "$rc" -eq 0 ]; then ok "reference.sh réussit sur sources.json"
  else ko "reference.sh réussit sur sources.json" "rc=$rc $(tail -n 5 "$TMP/stderr")"; return; fi
  for case in "Doctrine\\ORM\\EntityManager doctrine/orm vendor/doctrine/orm/src/EntityManager.php" \
              "Doctrine\\DBAL\\Connection doctrine/dbal vendor/doctrine/dbal/src/Connection.php"; do
    set -- $case
    want_rev=$(jq -r --arg p "$2" '.repositories[] | select(.package == $p) | .revision' "$SOURCES")
    got=$(printf '%s' "$out" | jq -r --arg c "$1" '.classes[] | select(.class == $c) | "\(.package) \(.reference) \(.file)"')
    if [ "$got" = "$2 $want_rev $3" ]; then ok "$1 est chargé depuis $3 à $want_rev"
    else ko "$1 est chargé depuis $3 à $want_rev" "$got"; fi
  done
  php=$(printf '%s' "$out" | jq -r .php_version)
  case $php in
    8.4.*) ok "le probe tourne sous PHP $php" ;;
    *) ko "le probe tourne sous PHP 8.4" "php_version=$php" ;;
  esac
  if [ "$(printf '%s' "$out" | jq -r .network)" = none ]; then ok "le probe tourne sans réseau"
  else ko "le probe tourne sans réseau"; fi
}

test_autoload_rejects_a_wrong_revision() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "une révision attendue fausse fait échouer reference.sh" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  jq '(.repositories[] | select(.package == "doctrine/orm") | .revision) = "516e5385a867e6267b2add72e605b3b7d60e8902"' \
    "$SOURCES" > "$TMP/sources.json"
  sh "$SCRIPT" --sources "$TMP/sources.json" >"$TMP/out" 2>"$TMP/stderr"
  rc=$?
  if [ "$rc" -eq 1 ] && grep -q '^écart : doctrine/orm : révision attendue 516e5385' "$TMP/stderr"; then
    ok "une révision attendue fausse fait échouer reference.sh (rc=1, écart nommé)"
  else
    ko "une révision attendue fausse fait échouer reference.sh" "rc=$rc $(tail -n 3 "$TMP/stderr")"
  fi
}

test_autoload_rejects_a_wrong_php_version() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "une version PHP attendue fausse fait échouer reference.sh" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  jq '.reference_combination.php = "8.3"' "$SOURCES" > "$TMP/sources-php.json"
  sh "$SCRIPT" --sources "$TMP/sources-php.json" >"$TMP/out" 2>"$TMP/stderr"
  rc=$?
  if [ "$rc" -eq 1 ] && grep -q '^écart : php : version attendue 8.3' "$TMP/stderr"; then
    ok "une version PHP attendue fausse fait échouer reference.sh (rc=1, écart nommé)"
  else
    ko "une version PHP attendue fausse fait échouer reference.sh" "rc=$rc $(tail -n 3 "$TMP/stderr")"
  fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

test_reference_files_exist
test_composer_json_pins_the_published_tags
test_lock_resolves_the_combination
test_sources_follow_the_lock
test_lock_doctrine_packages_are_in_sources
test_local_checkouts_match_sources
test_autoload_loads_the_reference
test_autoload_rejects_a_wrong_revision
test_autoload_rejects_a_wrong_php_version

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
