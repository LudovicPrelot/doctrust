#!/bin/sh
# Tests de contracts/compat/php/file-map.json (docs/compatibilite-php.md § K1.1 points 2 et 3).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/file_map_test.sh
# Dépendances hôte : sh, git, jq, sha256sum ; docker pour la régénération
# (images composer:<version> et php:8.4-cli, réseau pour Packagist).
# DOCTRUST_COMPAT_STATIC=1 ne lance que les cas statiques.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
MAP="$ROOT_DIR/contracts/compat/php/file-map.json"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/signatures.sh"

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

rev_of() { jq -r --arg p "$1" '.repositories[] | select(.package == $p) | .revision' "$SOURCES"; }
dir_of() { jq -r --arg p "$1" '.repositories[] | select(.package == $p) | .directory' "$SOURCES"; }

# --- K1.1.c : inventaire par fichier -------------------------------------------

test_map_exists_and_is_json() {
  if [ -f "$MAP" ] && jq -e . "$MAP" >/dev/null 2>&1; then ok "file-map.json existe et se lit en JSON"
  else ko "file-map.json existe et se lit en JSON" "$MAP"; return 1; fi
}

test_map_declares_the_reference_commits() {
  for pkg in doctrine/orm doctrine/dbal; do
    got=$(jq -r --arg p "$pkg" '.packages[] | select(.package == $p) | .commit' "$MAP")
    if [ "$got" = "$(rev_of "$pkg")" ]; then ok "$pkg est inventorié à la révision de sources.json"
    else ko "$pkg est inventorié à la révision de sources.json" "file-map=$got"; fi
    other=$(jq --arg p "$pkg" --arg r "$(rev_of "$pkg")" '[.files[] | select(.package == $p and .commit != $r)] | length' "$MAP")
    if [ "$other" = 0 ]; then ok "chaque fichier de $pkg porte la révision de sources.json"
    else ko "chaque fichier de $pkg porte la révision de sources.json" "$other entrées divergentes"; fi
  done
  foreign=$(jq '[.files[] | select(.package | IN("doctrine/orm", "doctrine/dbal") | not)] | length' "$MAP")
  if [ "$foreign" = 0 ]; then ok "file-map.json ne couvre que doctrine/orm et doctrine/dbal"
  else ko "file-map.json ne couvre que doctrine/orm et doctrine/dbal" "$foreign entrées"; fi
}

test_every_entry_has_the_required_fields() {
  bad=$(jq -r '.files[] | select(
      (.package | type) != "string" or (.commit | test("^[0-9a-f]{40}$") | not)
      or (.path | test("^src/.+\\.php$") | not) or (.sha256 | test("^[0-9a-f]{64}$") | not)
      or (.rust_target | type) != "string" or (has("php_facade") | not)
      or (.symbols | type) != "array" or (.status | IN("pending", "ported", "parity") | not)
      or (.tests | type) != "array") | .path' "$MAP" | head -n 3)
  if [ -z "$bad" ]; then ok "chaque entrée porte paquet, commit, chemin, empreinte, cible, façade, symboles, statut et tests"
  else ko "chaque entrée porte tous les champs" "$bad"; fi
  pending=$(jq '[.files[] | select(.status != "pending")] | length' "$MAP")
  if [ "$pending" = 0 ]; then ok "aucun fichier n'est annoncé porté : statut pending partout"
  else ko "aucun fichier n'est annoncé porté sans preuve" "$pending entrées hors pending"; fi
}

test_rust_target_mirrors_the_php_path() {
  bad=$(jq -r '.files[] | (.package | sub("^doctrine/"; "")) as $c
      | select(.rust_target != ("crates/" + $c + "/" + (.path | sub("\\.php$"; ".rs")))) | .path' "$MAP" | head -n 3)
  if [ -z "$bad" ]; then ok "la cible Rust reprend chemin, casse et nom de base (crates/<paquet>/src/X.rs)"
  else ko "la cible Rust reprend chemin, casse et nom de base" "$bad"; fi
  dup=$(jq -r '.files[] | .rust_target | ascii_downcase' "$MAP" | sort | uniq -d | head -n 3)
  if [ -z "$dup" ]; then ok "aucune collision de cible Rust indépendamment de la casse"
  else ko "aucune collision de cible Rust indépendamment de la casse" "$dup"; fi
}

test_known_symbols_are_declared() {
  for case in "src/EntityManager.php class Doctrine\\ORM\\EntityManager" \
              "src/Connection.php class Doctrine\\DBAL\\Connection" \
              "src/EntityManagerInterface.php interface Doctrine\\ORM\\EntityManagerInterface" \
              "src/Types/Types.php class Doctrine\\DBAL\\Types\\Types"; do
    set -- $case
    got=$(jq -r --arg path "$1" --arg n "$3" \
      '.files[] | select(.path == $path) | .symbols[] | select(.name == $n) | .kind' "$MAP" | head -n 1)
    if [ "$got" = "$2" ]; then ok "$1 déclare $2 $3"
    else ko "$1 déclare $2 $3" "kind=$got"; fi
  done
  # Invariant PSR-4 de Doctrine : chaque fichier déclare exactement le symbole
  # que son chemin désigne (repère aussi bien un symbole en trop qu'un manquant).
  bad=$(jq -r '.files[] | ((if .package == "doctrine/orm" then "Doctrine\\ORM\\" else "Doctrine\\DBAL\\" end)
      + (.path | sub("^src/"; "") | sub("\\.php$"; "") | gsub("/"; "\\"))) as $fq
      | select(([.symbols[].name] | unique) != [$fq]) | .path' "$MAP" | head -n 3)
  if [ -z "$bad" ]; then ok "chaque fichier déclare exactement le symbole PSR-4 de son chemin"
  else ko "chaque fichier déclare exactement le symbole PSR-4 de son chemin" "$bad"; fi
}

test_symbol_extraction_edge_cases() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "l'extraction des symboles traite les cas limites des fixtures" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  got=$(docker run --rm --network none -v "$ROOT_DIR/tools/compat:/c:ro" -w /c php:8.4-cli \
    php -d display_errors=stderr signatures.php symbols \
    tests/fixtures/symbols/braced_namespaces.php tests/fixtures/symbols/edge_cases.php 2>&1 |
    jq -c '[to_entries[] | .value[] | "\(.kind) \(.name)"]' 2>&1)
  want='["function A\\f","class A\\C","function g","class D","class Fixture\\Edge\\Named","interface Fixture\\Edge\\Contract","trait Fixture\\Edge\\Helper","enum Fixture\\Edge\\Backed","enum Fixture\\Edge\\Pure","function Fixture\\Edge\\conditional","function Fixture\\Edge\\byReference"]'
  if [ "$got" = "$want" ]; then
    ok "extraction : namespaces à accolades, fonctions conditionnelles, classes anonymes, use function, enums"
  else
    ko "extraction des cas limites des fixtures" "$got"
  fi
}

test_map_matches_the_git_trees() {
  php_root="$ROOT_DIR/$(jq -r .php_root "$SOURCES")"
  if [ ! -d "$php_root" ]; then
    skip "file-map.json couvre exactement src/ avec les empreintes des blobs Git" "$php_root absent (CI ou clone isolé)"
    return
  fi
  for pkg in doctrine/orm doctrine/dbal; do
    repo="$php_root/$(dir_of "$pkg")"
    rev=$(rev_of "$pkg")
    git -C "$repo" ls-tree -r --name-only "$rev" src | grep '\.php$' | sort > "$TMP/git"
    jq -r --arg p "$pkg" '.files[] | select(.package == $p) | .path' "$MAP" | sort > "$TMP/map"
    if cmp -s "$TMP/git" "$TMP/map"; then ok "$pkg : les $(wc -l < "$TMP/map") fichiers PHP de src/ sont inventoriés, sans surplus"
    else ko "$pkg : les fichiers PHP de src/ sont inventoriés, sans surplus" "$(diff "$TMP/git" "$TMP/map" | head -n 4 | tr '\n' ' ')"; fi
    jq -r --arg p "$pkg" '.files[] | select(.package == $p) | "\(.sha256) \(.path)"' "$MAP" > "$TMP/sums"
    wrong=0
    while read -r sum path; do
      [ "$(git -C "$repo" show "$rev:$path" | sha256sum | cut -d' ' -f1)" = "$sum" ] || wrong=$((wrong + 1))
    done < "$TMP/sums"
    if [ "$wrong" = 0 ]; then ok "$pkg : chaque empreinte est celle du blob Git à la révision"
    else ko "$pkg : chaque empreinte est celle du blob Git à la révision" "$wrong écarts"; fi
  done
}

test_map_is_regenerated_identically() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "signatures.sh files régénère file-map.json à l'identique" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  if ! sh "$SCRIPT" files > "$TMP/generated" 2>"$TMP/stderr"; then
    ko "signatures.sh files réussit" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  ok "signatures.sh files réussit"
  if cmp -s "$TMP/generated" "$MAP"; then ok "signatures.sh files régénère file-map.json à l'identique"
  else ko "signatures.sh files régénère file-map.json à l'identique" "$(diff "$MAP" "$TMP/generated" | head -n 4 | tr '\n' ' ')"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

if test_map_exists_and_is_json; then
  test_map_declares_the_reference_commits
  test_every_entry_has_the_required_fields
  test_rust_target_mirrors_the_php_path
  test_known_symbols_are_declared
  test_symbol_extraction_edge_cases
  test_map_matches_the_git_trees
fi
test_map_is_regenerated_identically

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
