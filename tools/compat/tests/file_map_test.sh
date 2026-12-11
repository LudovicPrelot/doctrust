#!/bin/sh
# Tests de contracts/compat/php/file-map.json (docs/compatibilite-php.md § K1.1
# points 2 et 3, § K1.2 points 1 et 3 : statuts, tests portés, ressources conservées).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/file_map_test.sh
# Dépendances hôte : sh, git, jq, sha256sum ; docker pour la régénération
# (images composer:<version> et php:8.4-cli, réseau pour Packagist).
# DOCTRUST_COMPAT_STATIC=1 ne lance que les cas statiques.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
MAP="$ROOT_DIR/contracts/compat/php/file-map.json"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/signatures.sh"
RULES="$ROOT_DIR/tools/compat/file-map-rules.jq"
FIXTURES="$ROOT_DIR/tools/compat/tests/fixtures/file-map"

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
  other=$(jq --slurpfile s "$SOURCES" '[.resources[] | . as $r
      | select($r.commit != ($s[0].repositories[] | select(.package == $r.package) | .revision))] | length' "$MAP")
  if [ "$other" = 0 ]; then ok "chaque ressource conservée porte la révision de sources.json"
  else ko "chaque ressource conservée porte la révision de sources.json" "$other entrées divergentes"; fi
  foreign=$(jq '[.files[], .resources[] | select(.package | IN("doctrine/orm", "doctrine/dbal") | not)] | length' "$MAP")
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
  got=$(jq -c '[.schema_version, (.statuses | keys), (.resources | type), (.project_files | type)]' "$MAP")
  if [ "$got" = '[2,["parity","pending","ported"],"array","array"]' ]; then
    ok "schéma 2 : statuts pending, ported, parity, sections resources et project_files"
  else ko "schéma 2 : statuts pending, ported, parity, sections resources et project_files" "$got"; fi
}

# --- K1.2.b : statuts, tests portés et ressources conservées ---------------------

test_rules_accept_the_valid_fixture() {
  got=$(jq -r -f "$RULES" "$FIXTURES/valid.json" 2>&1)
  if [ -z "$got" ]; then ok "règles : pending, ported sans test, parity avec test relié à l'amont et ressource sont acceptés"
  else ko "règles : la fixture valide est acceptée" "$got"; fi
}

test_rules_report_the_invalid_fixture() {
  if jq -r -f "$RULES" "$FIXTURES/invalid.json" > "$TMP/violations" 2>&1 \
    && cmp -s "$TMP/violations" "$FIXTURES/invalid.expected"; then
    ok "règles : parity sans test, statut inconnu, références rust/upstream mal formées et ressource sans chemin public sont signalés"
  else
    ko "règles : la fixture invalide produit les violations attendues" "$(diff "$FIXTURES/invalid.expected" "$TMP/violations" | head -n 6 | tr '\n' ' ')"
  fi
}

test_map_follows_the_rules() {
  got=$(jq -r -f "$RULES" "$MAP" 2>&1 | head -n 3)
  if [ -z "$got" ]; then
    ok "file-map.json respecte les règles ($(jq -r '[.files[], .resources[] | .status] | group_by(.) | map("\(.[0]) \(length)") | join(", ")' "$MAP"))"
  else ko "file-map.json respecte les règles de statut et de tests" "$got"; fi
}

test_resources_are_inventoried() {
  got=$(jq -r '[.resources[] | "\(.package) \(.path) \(.rust_target) \(.public_path) \(.used_by | join(","))"] | join(" | ")' "$MAP")
  want="doctrine/orm doctrine-mapping.xsd crates/orm/doctrine-mapping.xsd http://doctrine-project.org/schemas/orm/doctrine-mapping src/Mapping/Driver/XmlDriver.php"
  if [ "$got" = "$want" ]; then ok "doctrine-mapping.xsd est relié à son espace de noms public et à XmlDriver.php"
  else ko "doctrine-mapping.xsd est relié à son espace de noms public et à XmlDriver.php" "$got"; fi
}

test_rust_target_mirrors_the_php_path() {
  bad=$(jq -r '(.driver_crates // []) as $d | .files[] | . as $e
      | (([$d[] | select(. as $r | .package == $e.package and ($e.path | startswith($r.prefix)))] | max_by(.prefix | length) | .crate)
         // (.package | sub("^doctrine/"; ""))) as $c
      | select(.rust_target != ("crates/" + $c + "/" + (.path | sub("\\.php$"; ".rs")))) | .path' "$MAP" 2>&1 | head -n 3)
  if [ -z "$bad" ]; then ok "la cible Rust reprend chemin, casse et nom de base (crates/<paquet ou pilote>/src/X.rs)"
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
    # Ressources conservées : schémas XSD à la racine et tout fichier non PHP de src/.
    { git -C "$repo" ls-tree --name-only "$rev" | grep '\.xsd$'
      git -C "$repo" ls-tree -r --name-only "$rev" src | grep -v '\.php$'; } | sort > "$TMP/git"
    jq -r --arg p "$pkg" '.resources[] | select(.package == $p) | .path' "$MAP" | sort > "$TMP/map"
    wrong=0
    for path in $(jq -r --arg p "$pkg" '.resources[] | select(.package == $p) | "\(.sha256):\(.path)"' "$MAP"); do
      [ "$(git -C "$repo" show "$rev:${path#*:}" | sha256sum | cut -d' ' -f1)" = "${path%%:*}" ] || wrong=$((wrong + 1))
    done
    if cmp -s "$TMP/git" "$TMP/map" && [ "$wrong" = 0 ]; then
      ok "$pkg : les $(wc -l < "$TMP/map") ressources conservées sont inventoriées avec l'empreinte du blob Git"
    else ko "$pkg : les ressources conservées sont inventoriées avec l'empreinte du blob Git" "$(diff "$TMP/git" "$TMP/map" | head -n 4 | tr '\n' ' ') ; $wrong écarts"; fi
    # Chaque test porté désigne un test amont présent à la révision.
    missing=0
    count=0
    for ref in $(jq -r --arg p "$pkg" '.files[], .resources[] | select(.package == $p) | .tests[] | .upstream' "$MAP"); do
      count=$((count + 1))
      git -C "$repo" show "$rev:${ref%%::*}" 2>/dev/null | grep -q "function ${ref##*::}(" || missing=$((missing + 1))
    done
    if [ "$missing" = 0 ]; then ok "$pkg : les $count tests portés désignent une méthode de test amont existante"
    else ko "$pkg : chaque test porté désigne une méthode de test amont existante" "$missing références introuvables"; fi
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

# La régénération reconduit statut, tests et façade d'une source inchangée ; une
# empreinte différente ramène l'entrée à pending en gardant ses tests.
test_regeneration_keeps_the_curated_fields() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "signatures.sh files reconduit statut, tests et façade du manifeste" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  ref='[{"rust": "crates/orm/tests/fixture.rs::kept", "upstream": "tests/Tests/ORM/FixtureTest.php::testKept"}]'
  jq --argjson t "$ref" '.files[0] |= (.status = "parity" | .tests = $t | .php_facade = "php/src/AbstractQuery.php")
      | .files[1] |= (.status = "ported" | .tests = $t | .sha256 = ("0" * 64))
      | .resources[0] |= (.status = "ported")
      | .project_files = [{"rust_target": "crates/dbal/src/value.rs", "reason": "tenu à la main"}]' "$MAP" > "$TMP/curated.json"
  if ! sh "$SCRIPT" files "$TMP/curated.json" > "$TMP/regenerated" 2>"$TMP/stderr"; then
    ko "signatures.sh files <manifeste> réussit" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  got=$(jq -c --slurpfile m "$MAP" '[.files[0].status, .files[0].tests[0].upstream, .files[0].php_facade,
      .files[1].status, .files[1].tests[0].rust, .files[1].sha256 == $m[0].files[1].sha256, .resources[0].status,
      .project_files[0].reason]' "$TMP/regenerated")
  want='["parity","tests/Tests/ORM/FixtureTest.php::testKept","php/src/AbstractQuery.php","pending","crates/orm/tests/fixture.rs::kept",true,"ported","tenu à la main"]'
  if [ "$got" = "$want" ]; then ok "régénération : statut, tests, façade et fichiers propres reconduits ; empreinte changée ramenée à pending, tests gardés"
  else ko "régénération : champs curés reconduits, empreinte changée ramenée à pending" "$got"; fi
  # R3.1.a : driver_crates est reconduit et fixe la crate des sources qu'il couvre.
  jq '.driver_crates = [{"package": "doctrine/dbal", "prefix": "src/Driver/", "crate": "driver-any"},
                        {"package": "doctrine/dbal", "prefix": "src/Driver/SQLite3/", "crate": "driver-lite"}]' \
    "$MAP" > "$TMP/drivers.json"
  if ! sh "$SCRIPT" files "$TMP/drivers.json" > "$TMP/regenerated" 2>"$TMP/stderr"; then
    ko "signatures.sh files <manifeste avec driver_crates> réussit" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  got=$(jq -c '[(.driver_crates | length),
      (.files[] | select(.package == "doctrine/dbal" and (.path | IN("src/Driver/SQLite3/Driver.php",
         "src/Driver/PgSQL/Driver.php", "src/Connection.php"))) | .rust_target)] ' "$TMP/regenerated")
  want='[2,"crates/dbal/src/Connection.rs","crates/driver-any/src/Driver/PgSQL/Driver.rs","crates/driver-lite/src/Driver/SQLite3/Driver.rs"]'
  if [ "$got" = "$want" ]; then ok "régénération : driver_crates reconduit, plus long préfixe retenu pour la cible"
  else ko "régénération : driver_crates reconduit, plus long préfixe retenu pour la cible" "$got"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

if test_map_exists_and_is_json; then
  test_map_declares_the_reference_commits
  test_every_entry_has_the_required_fields
  test_map_follows_the_rules
  test_resources_are_inventoried
  test_rust_target_mirrors_the_php_path
  test_known_symbols_are_declared
  test_symbol_extraction_edge_cases
  test_map_matches_the_git_trees
fi
test_rules_accept_the_valid_fixture
test_rules_report_the_invalid_fixture
test_map_is_regenerated_identically
test_regeneration_keeps_the_curated_fields

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
