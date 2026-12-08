#!/bin/sh
# Tests du diff d'inventaire (docs/compatibilite-php.md § K1.2, critère Fini) :
# une nouvelle révision amont ouvre un diff lisible de file-map.json, et check-map
# échoue tant que ce diff n'est pas accepté. Révision synthétique, sans réseau.
# Lancement depuis la racine du dépôt : sh tools/compat/tests/inventory_diff_test.sh
# Dépendances hôte : sh, jq, docker (image de tools/compat/check-map.sh).
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
DIFF="$ROOT_DIR/tools/compat/inventory-diff.sh"
CHECK="$ROOT_DIR/tools/compat/check-map.sh"
OLD=1111111111111111111111111111111111111111
NEW=2222222222222222222222222222222222222222

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }

# entry <chemin> <empreinte> <statut> <révision>
entry() {
  printf '{"package": "doctrine/orm", "commit": "%s", "path": "src/%s.php", "sha256": "%s", "rust_target": "crates/orm/src/%s.rs", "php_facade": null, "symbols": [], "status": "%s", "tests": []}' \
    "$4" "$1" "$2" "$1" "$3"
}
map() { # map <révision> <entrées>
  printf '{"schema_version": 2, "packages": [{"package": "doctrine/orm", "version": "x", "commit": "%s"}], "files": [%s], "resources": []}\n' "$1" "$2"
}
sources() { # sources <révision>
  printf '{"php_root": "../doctrine-php", "repositories": [{"package": "doctrine/orm", "revision": "%s"}]}\n' "$1"
}

setup() {
  T="$TMP/tree"
  mkdir -p "$T/contracts/compat/php" "$T/crates/orm/src"
  : > "$T/crates/orm/src/lib.rs"
  : > "$T/crates/orm/src/Ported.rs"
  : > "$T/crates/orm/src/Touched.rs"
  a=$(printf 'a%.0s' $(seq 64)); b=$(printf 'b%.0s' $(seq 64)); c=$(printf 'c%.0s' $(seq 64))
  # Révision OLD : Kept, Removed (pending), Ported (ported, inchangé), Touched (parity, modifié).
  map "$OLD" "$(entry Kept "$a" pending $OLD), $(entry Ported "$a" ported $OLD), $(entry Removed "$a" pending $OLD), $(entry Touched "$a" parity $OLD)" > "$TMP/old.json"
  # Révision NEW, telle que signatures.sh files la régénère : Touched modifié repasse
  # en pending, Added apparaît, Removed disparaît.
  map "$NEW" "$(entry Added "$c" pending $NEW), $(entry Kept "$a" pending $NEW), $(entry Ported "$a" ported $NEW), $(entry Touched "$b" pending $NEW)" > "$TMP/new.json"
}

run_check() { OUT=$(sh "$CHECK" --root "$T" 2>&1); RC=$?; }

expect() { # expect <nom> <rc> <motif>
  if [ "$RC" = "$2" ] && printf '%s\n' "$OUT" | grep -Fq -- "$3"; then ok "$1"
  else ko "$1" "rc=$RC $(printf '%s' "$OUT" | tr '\n' ' ' | cut -c1-400)"; fi
}

test_new_revision_is_refused_until_inventoried() {
  cp "$TMP/old.json" "$T/contracts/compat/php/file-map.json"
  sources "$NEW" > "$T/sources.json"
  run_check
  expect "révision de sources.json non inventoriée : check-map échoue" 1 \
    "révision amont non inventoriée : doctrine/orm $OLD dans file-map.json, $NEW dans sources.json"
}

test_diff_is_readable() {
  if ! sh "$DIFF" "$TMP/old.json" "$TMP/new.json" > "$TMP/diff.json" 2>"$TMP/stderr"; then
    ko "inventory-diff.sh produit le diff" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  got=$(jq -c '[.accepted, [.revisions[] | "\(.package) \(.from)→\(.to)"], .added, .removed,
      [.changed[] | "\(.path) \(.previous_status) ported_touched=\(.ported_touched)"], .summary]' "$TMP/diff.json")
  want="[false,[\"doctrine/orm $OLD→$NEW\"],[\"doctrine/orm src/Added.php\"],[\"doctrine/orm src/Removed.php\"],[\"src/Touched.php parity ported_touched=true\"],\"1 ajouté, 1 supprimé, 1 modifié dont 1 cible portée touchée\"]"
  if [ "$got" = "$want" ]; then ok "diff lisible : révisions, ajoutés, supprimés, modifiés et cible portée touchée"
  else ko "diff lisible" "$got"; fi
  got=$(sh "$DIFF" --text "$TMP/diff.json" 2>&1)
  if printf '%s\n' "$got" | grep -Fq "~ doctrine/orm src/Touched.php (était parity, cible portée touchée : crates/orm/src/Touched.rs)"; then
    ok "rendu texte : une ligne par changement"
  else ko "rendu texte : une ligne par changement" "$(printf '%s' "$got" | tr '\n' ' ')"; fi
}

test_unaccepted_diff_fails_check_map() {
  cp "$TMP/new.json" "$T/contracts/compat/php/file-map.json"
  cp "$TMP/diff.json" "$T/contracts/compat/php/inventory-diff.json"
  run_check
  expect "diff non accepté : check-map échoue" 1 \
    "diff d'inventaire non accepté : 1 ajouté, 1 supprimé, 1 modifié dont 1 cible portée touchée"
  expect "la cible portée touchée est nommée" 1 \
    "cible portée touchée : doctrine/orm src/Touched.php (était parity)"
}

test_accepted_diff_passes() {
  sh "$DIFF" accept "$T/contracts/compat/php/inventory-diff.json" 2>"$TMP/stderr"
  run_check
  expect "diff accepté : check-map passe" 0 "check-map: ok (4 lignes"
}

test_stale_diff_fails() {
  jq --arg r "$OLD" '.revisions[0].to = $r' "$T/contracts/compat/php/inventory-diff.json" > "$TMP/stale.json"
  cp "$TMP/stale.json" "$T/contracts/compat/php/inventory-diff.json"
  run_check
  expect "diff qui ne mène pas à la révision du manifeste : check-map échoue" 1 \
    "diff d'inventaire périmé : doctrine/orm mène à $OLD, file-map.json est à $NEW"
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

setup
test_new_revision_is_refused_until_inventoried
test_diff_is_readable
test_unaccepted_diff_fails_check_map
test_accepted_diff_passes
test_stale_diff_fails

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
