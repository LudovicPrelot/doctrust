#!/bin/sh
# Tests de tools/compat/check-map.py (docs/compatibilite-php.md § K1.2 point 3).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/check_map_test.sh
# Dépendances hôte : sh, docker (image de tools/compat/check-map.sh). Chaque cas
# construit un arbre synthétique jetable : manifeste, miroirs Rust, sources PHP.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
SCRIPT="$ROOT_DIR/tools/compat/check-map.sh"

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }

# entry <chemin PHP> <cible Rust> <statut> : une ligne de manifeste doctrine/orm.
entry() {
  printf '{"package": "doctrine/orm", "path": "%s", "rust_target": "%s", "status": "%s", "tests": []}' "$1" "$2" "$3"
}

# tree <nom> <entrées JSON séparées par des virgules> : arbre synthétique valide de base.
tree() {
  T="$TMP/$1"
  mkdir -p "$T/contracts/compat/php" "$T/crates/orm/src/Query" "$T/php/orm/src/Query"
  printf '{"schema_version": 2, "packages": [{"package": "doctrine/orm"}], "files": [%s], "resources": []}\n' "$2" \
    > "$T/contracts/compat/php/file-map.json"
  : > "$T/crates/orm/src/lib.rs"
  : > "$T/crates/orm/src/EntityManager.rs"
  : > "$T/php/orm/src/EntityManager.php"
  : > "$T/php/orm/src/Query/Expr.php"
}

BASE="$(entry src/EntityManager.php crates/orm/src/EntityManager.rs ported), $(entry src/Query/Expr.php crates/orm/src/Query/Expr.rs pending)"

# run <arbre> : lance check-map sur l'arbre avec les sources PHP synthétiques ; renseigne RC et OUT.
run() {
  OUT=$(sh "$SCRIPT" --root "$TMP/$1" --php-src "doctrine/orm=php/orm" 2>&1)
  RC=$?
}

expect() { # expect <nom> <rc attendu> <motif attendu dans la sortie>
  if [ "$RC" = "$2" ] && printf '%s\n' "$OUT" | grep -Fq -- "$3"; then ok "$1"
  else ko "$1" "rc=$RC $(printf '%s' "$OUT" | tr '\n' ' ' | cut -c1-300)"; fi
}

test_valid_tree_passes() {
  tree valid "$BASE"
  run valid
  expect "arbre conforme : rc 0, cible pending absente tolérée" 0 "check-map: ok (2 lignes"
}

test_missing_manifest_lines() {
  tree missing "$BASE"
  : > "$T/crates/orm/src/Orphan.rs"
  : > "$T/php/orm/src/NotListed.php"
  run missing
  expect "fichier Rust miroir sans ligne de manifeste" 1 "ligne manquante : crates/orm/src/Orphan.rs n'est la cible d'aucune entrée"
  expect "source PHP sans ligne de manifeste" 1 "ligne manquante : doctrine/orm src/NotListed.php absent du manifeste"
}

test_case_insensitive_collisions() {
  tree collision "$BASE, $(entry src/Query/expr.php crates/orm/src/Query/expr.rs pending)"
  : > "$T/php/orm/src/Query/expr.php"
  run collision
  expect "deux cibles qui ne diffèrent que par la casse" 1 "collision de casse : crates/orm/src/Query/Expr.rs, crates/orm/src/Query/expr.rs"
}

test_case_difference_between_source_and_target() {
  tree case "$(entry src/EntityManager.php crates/orm/src/EntityManager.rs ported), $(entry src/Query/Expr.php crates/orm/src/query/Expr.rs pending)"
  run case
  expect "cible dont la casse diffère du chemin source" 1 "différence de casse : doctrine/orm src/Query/Expr.php → crates/orm/src/query/Expr.rs (attendu crates/orm/src/Query/Expr.rs)"
}

test_absent_targets_when_implemented() {
  tree absent "$BASE, $(entry src/Missing.php crates/orm/src/Missing.rs parity)"
  : > "$T/php/orm/src/Missing.php"
  run absent
  expect "cible absente d'une entrée parity" 1 "cible absente : crates/orm/src/Missing.rs (statut parity)"
}

test_on_disk_case_difference() {
  tree disk "$BASE, $(entry src/Query/Lexer.php crates/orm/src/Query/Lexer.rs ported)"
  : > "$T/php/orm/src/Query/Lexer.php"
  : > "$T/crates/orm/src/Query/lexer.rs"
  run disk
  expect "cible présente sur disque avec une autre casse" 1 "casse sur disque : crates/orm/src/Query/Lexer.rs existe sous crates/orm/src/Query/lexer.rs"
}

test_current_tree_passes() {
  OUT=$(sh "$SCRIPT" 2>&1)
  RC=$?
  expect "arbre courant du dépôt : check-map passe" 0 "check-map: ok ("
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

test_valid_tree_passes
test_missing_manifest_lines
test_case_insensitive_collisions
test_case_difference_between_source_and_target
test_absent_targets_when_implemented
test_on_disk_case_difference
test_current_tree_passes

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
