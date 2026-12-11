#!/bin/sh
# Tests de contracts/compat/php/naming.json (docs/compatibilite-php.md § K1.2 point 2).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/naming_test.sh
# Dépendances hôte : sh, jq, grep.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
NAMING="$ROOT_DIR/contracts/compat/php/naming.json"
PROFILE="$ROOT_DIR/contracts/compat/php/profiles/caracal.json"
MAP="$ROOT_DIR/contracts/compat/php/file-map.json"
SCRIPT="$ROOT_DIR/tools/compat/naming.sh"
FIXTURES="$ROOT_DIR/tools/compat/tests/fixtures/naming"

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }

# Vue condensée : une ligne par symbole, une par méthode, une par collision.
summary() {
  jq -r '(.symbols[] | "\(.name) \(.rule) \(.rust_target) \(.rust_path)",
           (.methods[] | "  \(.php) -> \(.rust) \(.rule) allow=\(.allow_non_snake_case) repr=\(.representation | join(",")) sig=\(.signature_from)")),
         (.collisions[] | "collision \(.symbol) \(.rust): \(.php | join(", "))")' "$1"
}

test_rules_on_the_synthetic_profile() {
  if ! sh "$SCRIPT" "$FIXTURES/profile.json" "$FIXTURES/surface.json" "$FIXTURES/file-map.json" > "$TMP/fixture.json" 2>"$TMP/stderr"; then
    ko "naming.sh réussit sur le profil synthétique" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  summary "$TMP/fixture.json" > "$TMP/got"
  cat > "$TMP/want" <<'EOF'
Doctrine\ORM\Fake\Builder mirrored crates/orm/src/Fake/Builder.rs doctrust_orm::Fake::Builder::Builder
  __construct -> new runtime allow=false repr= sig=Doctrine\ORM\Fake\Builder
  getMessage -> null runtime allow=false repr= sig=null
  new -> new kept allow=false repr=static_return sig=Doctrine\ORM\Fake\Builder
  where -> r#where raw_identifier allow=false repr=dynamic,optional,static_return,variadic sig=Doctrine\ORM\Fake\Builder
  wrapInTransaction -> wrapInTransaction kept allow=true repr=dynamic sig=Doctrine\ORM\Fake\Builder
Doctrine\ORM\Fake\ManagerInterface mirrored crates/orm/src/Fake/ManagerInterface.rs doctrust_orm::Fake::ManagerInterface::ManagerInterface
  clear -> clear kept allow=false repr=by_ref,nullable,optional,union sig=Doctrine\ORM\Fake\Manager
  getObject -> getObject kept allow=true repr= sig=null
Doctrine\Persistence\ObjectManager php_dependency null null
Symfony\Bridge\Doctrine\Fake outside_combination null null
collision Doctrine\ORM\Fake\Builder new: __construct, new
EOF
  if cmp -s "$TMP/got" "$TMP/want"; then
    ok "profil synthétique : calque, dépendance PHP, hors combinaison, mot réservé, magique, runtime, héritage d'interface et collision"
  else
    ko "profil synthétique : règles attendues" "$(diff "$TMP/want" "$TMP/got" | head -n 8 | tr '\n' ' ')"
  fi
}

# R3.1.a : un type calqué dans une crate de pilote prend le chemin de module de
# cette crate (tiret changé en soulignement), pas celui du paquet.
test_rust_path_follows_a_driver_crate() {
  jq '(.files[] | select(.path == "src/Fake/Builder.php") | .rust_target) = "crates/orm-driver/src/Fake/Builder.rs"' \
    "$FIXTURES/file-map.json" > "$TMP/driver-map.json"
  if ! sh "$SCRIPT" "$FIXTURES/profile.json" "$FIXTURES/surface.json" "$TMP/driver-map.json" > "$TMP/driver.json" 2>"$TMP/stderr"; then
    ko "naming.sh réussit avec une cible de crate de pilote" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  got=$(jq -r '.symbols[] | select(.name == "Doctrine\\ORM\\Fake\\Builder") | .rust_path' "$TMP/driver.json")
  if [ "$got" = "doctrust_orm_driver::Fake::Builder::Builder" ]; then
    ok "cible dans une crate de pilote : chemin de module de cette crate"
  else ko "cible dans une crate de pilote : chemin de module de cette crate" "$got"; fi
}

test_naming_covers_every_profile_symbol() {
  want=$(jq -r '.symbols[].name' "$PROFILE" | sort)
  got=$(jq -r '.symbols[].name' "$NAMING" | sort -u)
  extra=$(jq -r '.examples[].symbol' "$NAMING" | sort -u)
  if [ "$(printf '%s\n%s\n' "$want" "$extra" | sort -u)" = "$got" ]; then
    ok "les $(printf '%s\n' "$want" | wc -l) symboles du profil (et les exemples du plan) ont une règle"
  else ko "chaque symbole du profil a une règle" "$(printf '%s\n' "$want" | head -n 2)"; fi
  got=$(jq -r '[.symbols[] | .rule] | group_by(.) | map("\(.[0]) \(length)") | join(", ")' "$NAMING")
  if [ "$got" = "mirrored 41, outside_combination 7, php_dependency 8" ]; then ok "répartition : $got"
  else ko "répartition des règles de symbole" "$got"; fi
}

test_mirrored_symbols_have_a_file_map_target() {
  bad=$(jq -r --slurpfile m "$MAP" '.symbols[] | select(.rule == "mirrored") | .name as $n | .rust_target as $t
      | select([$m[0].files[] | select(.rust_target == $t) | .symbols[].name] | index($n) | not) | $n' "$NAMING" | head -n 3)
  if [ -z "$bad" ]; then ok "chaque symbole calqué a la cible Rust de son fichier dans file-map.json"
  else ko "chaque symbole calqué a la cible Rust de son fichier" "$bad"; fi
}

test_plan_examples_keep_their_identifier() {
  got=$(jq -r '.symbols[] | .name as $s | .methods[]
      | select(($s | endswith("\\Connection")) and .php == "executeQuery"
        or ($s | endswith("\\EntityManagerInterface")) and (.php | IN("wrapInTransaction", "find", "persist", "flush", "clear")))
      | "\(.php)=\(.rust):\(.rule):\(.signature != null)"' "$NAMING" | sort | tr '\n' ' ')
  want="clear=clear:kept:true executeQuery=executeQuery:kept:true find=find:kept:true flush=flush:kept:true persist=persist:kept:true wrapInTransaction=wrapInTransaction:kept:true "
  if [ "$got" = "$want" ]; then ok "executeQuery, wrapInTransaction, find, persist, flush, clear gardent leur identifiant et leur signature PHP"
  else ko "les exemples du plan gardent identifiant et signature" "$got"; fi
  got=$(jq -r '.symbols[] | select(.name | endswith("\\QueryBuilder")) | .methods[] | select(.php == "where") | "\(.rust) \(.rule)"' "$NAMING")
  if [ "$got" = "r#where raw_identifier" ]; then ok "QueryBuilder::where devient r#where (mot réservé Rust)"
  else ko "QueryBuilder::where devient r#where" "$got"; fi
}

test_signatures_and_collisions() {
  missing=$(jq -r '.symbols[] | .name as $s | .methods[]
      | select(.rule != "runtime" and .signature == null and (.declaring_class | startswith("Doctrine\\ORM\\") or startswith("Doctrine\\DBAL\\")))
      | "\($s)::\(.php)"' "$NAMING" | head -n 3)
  if [ -z "$missing" ]; then ok "chaque méthode déclarée dans le port a sa signature PHP exacte"
  else ko "chaque méthode déclarée dans le port a sa signature PHP exacte" "$missing"; fi
  got=$(jq -c '.collisions' "$NAMING")
  if [ "$got" = "[]" ]; then ok "aucune collision d'identifiant Rust dans le profil"
  else ko "aucune collision d'identifiant Rust dans le profil" "$got"; fi
}

test_naming_is_regenerated_identically() {
  if sh "$SCRIPT" > "$TMP/generated" 2>"$TMP/stderr" && cmp -s "$TMP/generated" "$NAMING"; then
    ok "naming.sh régénère naming.json à l'identique"
  else ko "naming.sh régénère naming.json à l'identique" "$(tail -n 2 "$TMP/stderr") $(diff "$NAMING" "$TMP/generated" | head -n 4 | tr '\n' ' ')"; fi
}

# #[allow(non_snake_case)] jamais au niveau d'un crate ni d'un bloc, seulement sur
# un module ou une fonction calqués.
test_non_snake_case_is_scoped() {
  crate_level=$(grep -rn '^[[:space:]]*#!\[allow(non_snake_case)\]' "$ROOT_DIR/crates" "$ROOT_DIR/src" 2>/dev/null)
  loose=$(grep -rn -A2 '^[[:space:]]*#\[allow(non_snake_case)\]' "$ROOT_DIR/crates" "$ROOT_DIR/src" 2>/dev/null \
    | awk '/[:-][[:space:]]*#\[allow\(non_snake_case\)\]/ { want = 1; at = $0; next }
           want && /#\[path/ { next }
           want { if ($0 !~ /(pub mod|mod|fn) [A-Za-z_#]/) print at; want = 0 }')
  if [ -z "$crate_level$loose" ]; then ok "#[allow(non_snake_case)] limité aux modules et fonctions calqués"
  else ko "#[allow(non_snake_case)] limité aux modules et fonctions calqués" "$crate_level $loose"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

test_rules_on_the_synthetic_profile
test_rust_path_follows_a_driver_crate
if [ -f "$NAMING" ]; then
  test_naming_covers_every_profile_symbol
  test_mirrored_symbols_have_a_file_map_target
  test_plan_examples_keep_their_identifier
  test_signatures_and_collisions
  test_naming_is_regenerated_identically
else
  ko "naming.json existe" "$NAMING"
fi
test_non_snake_case_is_scoped

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
