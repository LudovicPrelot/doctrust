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

# own <cible Rust> : un fichier propre au projet déclaré dans project_files.
own() {
  printf '{"rust_target": "%s", "reason": "module propre au projet (test)"}' "$1"
}

# tree <nom> <entrées JSON séparées par des virgules> [<fichiers propres JSON>] :
# arbre synthétique valide de base.
tree() {
  T="$TMP/$1"
  mkdir -p "$T/contracts/compat/php" "$T/crates/orm/src/Query" "$T/php/orm/src/Query"
  printf '{"schema_version": 2, "packages": [{"package": "doctrine/orm"}], "files": [%s], "resources": [], "project_files": [%s]}\n' \
    "$2" "${3:-}" > "$T/contracts/compat/php/file-map.json"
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

# --- R2.1.a : fichiers propres au projet déclarés dans project_files -------------

test_declared_project_file_passes() {
  tree own "$BASE" "$(own crates/orm/src/value.rs), $(own crates/orm/src/sub_dir/row_meta.rs)"
  mkdir -p "$T/crates/orm/src/sub_dir"
  : > "$T/crates/orm/src/value.rs"
  : > "$T/crates/orm/src/sub_dir/row_meta.rs"
  run own
  expect "fichiers propres déclarés : rc 0, comptés à part des miroirs" 0 \
    "check-map: ok (2 lignes, 0 ressources, 1 fichiers Rust miroirs, 2 fichiers propres)"
}

test_undeclared_project_file_is_missing() {
  tree undeclared "$BASE"
  : > "$T/crates/orm/src/value.rs"
  run undeclared
  expect "fichier snake_case non déclaré : ligne manquante" 1 \
    "ligne manquante : crates/orm/src/value.rs n'est la cible d'aucune entrée"
}

test_declared_project_file_absent() {
  tree ownabsent "$BASE" "$(own crates/orm/src/row.rs)"
  run ownabsent
  expect "fichier propre déclaré mais absent" 1 "fichier propre absent : crates/orm/src/row.rs"
}

test_declared_project_file_on_disk_case() {
  tree owncase "$BASE" "$(own crates/orm/src/error.rs)"
  : > "$T/crates/orm/src/Error.rs"
  run owncase
  expect "fichier propre présent sous une autre casse" 1 \
    "casse sur disque : crates/orm/src/error.rs existe sous crates/orm/src/Error.rs"
}

test_project_file_shape() {
  tree ownshape "$BASE" "$(own crates/orm/src/Value.rs), $(own crates/orm/tests/value.rs), $(own crates/other/src/value.rs), \"crates/orm/src/row.rs\""
  : > "$T/crates/orm/src/Value.rs"
  run ownshape
  for path in crates/orm/src/Value.rs crates/orm/tests/value.rs crates/other/src/value.rs '"crates/orm/src/row.rs"'; do
    expect "fichier propre mal formé : $path" 1 \
      "fichier propre mal formé : $path (crates/<paquet>/src/….rs en snake_case, paquet du manifeste)"
  done
}

test_project_file_collisions() {
  tree owncollide "$BASE" "$(own crates/orm/src/entitymanager.rs), $(own crates/orm/src/value.rs), $(own crates/orm/src/value.rs)"
  : > "$T/crates/orm/src/value.rs"
  run owncollide
  expect "fichier propre qui ne diffère d'une cible miroir que par la casse" 1 \
    "collision de casse : fichier propre crates/orm/src/entitymanager.rs et cible crates/orm/src/EntityManager.rs"
  expect "fichier propre déclaré deux fois" 1 "collision : fichier propre crates/orm/src/value.rs déclaré 2 fois"
}

# --- R3.1.a : crates de pilotes déclarées dans driver_crates ---------------------

# driver <paquet> <préfixe> <crate> : une répartition de driver_crates.
driver() {
  printf '{"package": "%s", "prefix": "%s", "crate": "%s"}' "$1" "$2" "$3"
}

# dtree <nom> <entrées> <driver_crates> : arbre de base avec doctrine/dbal et ses pilotes.
dtree() {
  T="$TMP/$1"
  mkdir -p "$T/contracts/compat/php" "$T/crates/dbal/src" "$T/crates/driver-sqlite/src/Driver/SQLite3" \
    "$T/php/dbal/src/Driver/SQLite3/Exception"
  printf '{"schema_version": 2, "packages": [{"package": "doctrine/dbal"}], "files": [%s], "resources": [], "project_files": [%s], "driver_crates": [%s]}\n' \
    "$2" "${4:-}" "$3" > "$T/contracts/compat/php/file-map.json"
  : > "$T/crates/dbal/src/lib.rs"
  : > "$T/crates/driver-sqlite/src/lib.rs"
  : > "$T/crates/driver-sqlite/src/Driver/SQLite3/Driver.rs"
  : > "$T/php/dbal/src/Driver/SQLite3/Driver.php"
  : > "$T/php/dbal/src/Driver/SQLite3/Exception/Busy.php"
}

dentry() { # dentry <chemin PHP> <cible Rust> <statut> : ligne doctrine/dbal.
  printf '{"package": "doctrine/dbal", "path": "%s", "rust_target": "%s", "status": "%s", "tests": []}' "$1" "$2" "$3"
}

DRIVERS="$(driver doctrine/dbal src/Driver/SQLite3/ driver-sqlite)"
DBASE="$(dentry src/Driver/SQLite3/Driver.php crates/driver-sqlite/src/Driver/SQLite3/Driver.rs ported), $(dentry src/Driver/SQLite3/Exception/Busy.php crates/driver-sqlite/src/Driver/SQLite3/Exception/Busy.rs pending)"

drun() {
  OUT=$(sh "$SCRIPT" --root "$TMP/$1" --php-src "doctrine/dbal=php/dbal" 2>&1)
  RC=$?
}

test_driver_crate_mirror_passes() {
  dtree drv "$DBASE" "$DRIVERS" "$(own crates/driver-sqlite/src/bind.rs)"
  : > "$T/crates/driver-sqlite/src/bind.rs"
  drun drv
  expect "miroir de pilote dans sa crate : rc 0, fichier propre de la crate admis" 0 \
    "check-map: ok (2 lignes, 0 ressources, 1 fichiers Rust miroirs, 1 fichiers propres)"
}

test_driver_mirror_left_in_package_crate() {
  dtree drvpkg "$(dentry src/Driver/SQLite3/Driver.php crates/dbal/src/Driver/SQLite3/Driver.rs pending), $(dentry src/Driver/SQLite3/Exception/Busy.php crates/driver-sqlite/src/Driver/SQLite3/Exception/Busy.rs pending)" "$DRIVERS"
  drun drvpkg
  expect "source d'un pilote ciblée hors de sa crate" 1 \
    "cible non miroir : doctrine/dbal src/Driver/SQLite3/Driver.php → crates/dbal/src/Driver/SQLite3/Driver.rs (attendu crates/driver-sqlite/src/Driver/SQLite3/Driver.rs)"
}

test_driver_crate_orphan_file() {
  dtree drvorphan "$DBASE" "$DRIVERS"
  : > "$T/crates/driver-sqlite/src/Driver/SQLite3/Orphan.rs"
  drun drvorphan
  expect "fichier de crate de pilote sans ligne" 1 \
    "ligne manquante : crates/driver-sqlite/src/Driver/SQLite3/Orphan.rs n'est la cible d'aucune entrée"
}

test_driver_crates_shape() {
  dtree drvshape "$DBASE" "$DRIVERS, $(driver doctrine/dbal Driver/PgSQL/ driver-postgres), $(driver doctrine/dbal src/Driver/X/ Driver_X), $(driver doctrine/other src/Driver/Y/ driver-y), $(driver doctrine/dbal src/Driver/SQLite3/ driver-lite)"
  drun drvshape
  expect "préfixe hors de src/ ou sans / final" 1 "driver_crates mal formé : doctrine/dbal Driver/PgSQL/ → driver-postgres"
  expect "crate hors convention" 1 "driver_crates mal formé : doctrine/dbal src/Driver/X/ → Driver_X"
  expect "paquet absent du manifeste" 1 "driver_crates mal formé : doctrine/other src/Driver/Y/ → driver-y"
  expect "préfixe déclaré deux fois" 1 "collision : driver_crates doctrine/dbal src/Driver/SQLite3/ déclaré 2 fois"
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
test_declared_project_file_passes
test_undeclared_project_file_is_missing
test_declared_project_file_absent
test_declared_project_file_on_disk_case
test_project_file_shape
test_project_file_collisions
test_driver_crate_mirror_passes
test_driver_mirror_left_in_package_crate
test_driver_crate_orphan_file
test_driver_crates_shape
test_current_tree_passes

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
