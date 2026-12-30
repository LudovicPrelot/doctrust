#!/bin/sh
# Tests du point d'entrée des contrôles tools/ci/check.sh (docs/plan.md § E0.3).
# Lancement depuis la racine du dépôt : sh tools/ci/tests/check_test.sh
# Dépendances hôte : sh, git, docker (image rust:<canal>-bookworm, réseau pour
# rustfmt et clippy). Chaque cas travaille sur une copie jetable du socle.
set -u

ROOT_DIR=$(git rev-parse --show-toplevel) || exit 2
CHANNEL=$(sed -n "s/^[[:space:]]*channel[[:space:]]*=[[:space:]]*[\"']\\([^\"']*\\)[\"'].*/\\1/p" \
  "$ROOT_DIR/rust-toolchain.toml" | head -n 1)
[ -n "$CHANNEL" ] || { echo 'check_test: canal introuvable dans rust-toolchain.toml' >&2; exit 2; }
IMAGE="rust:$CHANNEL-bookworm"
TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT
trap 'exit 130' INT TERM

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }

# Copie jetable du socle (fichiers suivis et non ignorés) : fresh_copy <nom> ; renseigne WORK.
# tests/ (contrat partagé, allocateur de comptage) et contracts/ (conversions,
# fixtures, carte des miroirs) sont inclus ou lus par les tests des crates.
fresh_copy() {
  WORK="$TMP/$1"
  mkdir -p "$WORK"
  git -C "$ROOT_DIR" ls-files -z --cached --others --exclude-standard -- Cargo.toml Cargo.lock rust-toolchain.toml src crates tests contracts tools/ci \
    | (cd "$ROOT_DIR" && xargs -0 tar -cf -) | tar -xf - -C "$WORK"
}

# Lance check.sh dans le conteneur : check <args...> ; renseigne RC et OUT.
check() {
  # target/ reste dans le conteneur : rien de root ne revient sur l'hôte.
  OUT=$(docker run --rm -e CARGO_TARGET_DIR=/tmp/target -v "$WORK:/w" -w /w "$IMAGE" \
    sh tools/ci/check.sh "$@" 2>&1)
  RC=$?
}

expect_status() { # expect_status <nom> <contrôle> <ok|ECHEC>
  if printf '%s\n' "$OUT" | grep -Eq "^check $2: $3\$"; then ok "$1"
  else ko "$1" "$(printf '%s\n' "$OUT" | grep '^check ' | tr '\n' ' ')"; fi
}

# --- E0.3.b : le socle présent passe les trois contrôles ------------------------

test_current_code_passes_every_control() {
  fresh_copy nominal
  check
  if [ "$RC" -eq 0 ]; then ok "le socle présent rend 0"; else ko "le socle présent rend 0" "rc=$RC"; fi
  expect_status "fmt est vert" fmt ok
  expect_status "clippy est vert" clippy ok
  expect_status "test est vert" test ok
  if printf '%s\n' "$OUT" | grep -q '^check postgres:'; then ko "postgres n'est pas dans le lot par défaut"
  else ok "postgres n'est pas dans le lot par défaut"; fi
}

test_a_single_control_can_be_run() {
  fresh_copy single
  check fmt
  [ "$RC" -eq 0 ] && ok "check.sh fmt rend 0" || ko "check.sh fmt rend 0" "rc=$RC"
  expect_status "le formatage est lancé" fmt ok
  if printf '%s\n' "$OUT" | grep -Eq '^check (clippy|test):'; then
    ko "check.sh fmt ne lance que le formatage"
  else
    ok "check.sh fmt ne lance que le formatage"
  fi
}

test_unknown_control_is_refused_before_any_run() {
  fresh_copy unknown
  check fmt deploy
  [ "$RC" -eq 2 ] && ok "un contrôle inconnu est refusé (rc=2)" || ko "un contrôle inconnu est refusé (rc=2)" "rc=$RC"
  if printf '%s\n' "$OUT" | grep -q 'contrôle inconnu « deploy »'; then ok "le refus nomme le contrôle inconnu"
  else ko "le refus nomme le contrôle inconnu" "$(printf '%s' "$OUT" | head -n 2)"; fi
  if printf '%s\n' "$OUT" | grep -q '^check fmt:'; then ko "rien n'est lancé avant le refus"
  else ok "rien n'est lancé avant le refus"; fi
}

# --- chaque contrôle échoue pour sa propre raison -------------------------------

test_misformatted_code_fails_fmt() {
  fresh_copy fmt
  mkdir -p "$WORK/tests"
  printf '#[test]\nfn   mal_formate( ) {}\n' >"$WORK/tests/mal_formate.rs"
  check
  [ "$RC" -ne 0 ] && ok "un code mal formaté fait échouer check.sh" || ko "un code mal formaté fait échouer check.sh"
  expect_status "fmt signale le défaut" fmt ECHEC
  expect_status "clippy tourne quand même" clippy ok
  expect_status "test tourne quand même" test ok
}

# needless_return est un lint de niveau warn : seul -D warnings le rend bloquant.
test_clippy_warning_fails_clippy() {
  fresh_copy clippy
  printf '\npub fn retour_superflu() -> u8 {\n    return 1;\n}\n' >>"$WORK/src/lib.rs"
  check clippy
  [ "$RC" -ne 0 ] && ok "un avertissement clippy fait échouer check.sh" || ko "un avertissement clippy fait échouer check.sh"
  expect_status "clippy signale l'avertissement" clippy ECHEC
  if printf '%s\n' "$OUT" | grep -q 'needless_return'; then ok "l'échec vient bien du lint needless_return"
  else ko "l'échec vient bien du lint needless_return"; fi
}

test_failing_test_fails_test() {
  fresh_copy test
  printf '\n#[cfg(test)]\nmod echec_volontaire {\n    #[test]\n    fn echoue() {\n        panic!(\"échec volontaire\");\n    }\n}\n' >>"$WORK/src/lib.rs"
  check test
  [ "$RC" -ne 0 ] && ok "un test en échec fait échouer check.sh" || ko "un test en échec fait échouer check.sh"
  expect_status "test signale l'échec" test ECHEC
}

test_stale_lockfile_is_refused_not_rewritten() {
  fresh_copy locked
  sed -i 's/^version = "0.1.0"/version = "0.1.1"/' "$WORK/Cargo.toml"
  before=$(sha256sum "$WORK/Cargo.lock")
  check
  after=$(sha256sum "$WORK/Cargo.lock")
  [ "$RC" -ne 0 ] && ok "un Cargo.lock périmé fait échouer check.sh" || ko "un Cargo.lock périmé fait échouer check.sh"
  expect_status "clippy refuse le lock périmé" clippy ECHEC
  expect_status "test refuse le lock périmé" test ECHEC
  [ "$before" = "$after" ] && ok "Cargo.lock n'est pas réécrit" || ko "Cargo.lock n'est pas réécrit"
}

# --- R3.3 : le contrôle serveur réel exige son URL ------------------------------

test_postgres_without_url_fails_clearly() {
  fresh_copy postgres
  check postgres
  [ "$RC" -eq 1 ] && ok "check.sh postgres sans URL rend 1" || ko "check.sh postgres sans URL rend 1" "rc=$RC"
  expect_status "postgres signale l'échec" postgres ECHEC
  if printf '%s\n' "$OUT" | grep -q 'ORM_TEST_POSTGRES_URL absente'; then ok "le refus nomme la variable manquante"
  else ko "le refus nomme la variable manquante" "$(printf '%s' "$OUT" | head -n 3)"; fi
  if printf '%s\n' "$OUT" | grep -Eq '^check (fmt|clippy|test):'; then ko "check.sh postgres ne lance que postgres"
  else ok "check.sh postgres ne lance que postgres"; fi
}

# Cargo factice, sans conteneur : seule la commande lancée est vérifiée. URL synthétique.
test_postgres_runs_every_server_test() {
  fresh_copy postgres-cargo
  mkdir -p "$TMP/fake-bin"
  cat >"$TMP/fake-bin/cargo" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >>"$TMP/cargo.log"
EOF
  chmod +x "$TMP/fake-bin/cargo"
  OUT=$(PATH="$TMP/fake-bin:$PATH" ORM_TEST_POSTGRES_URL=postgres://synthetique@db/test \
    sh "$WORK/tools/ci/check.sh" postgres 2>&1)
  RC=$?
  [ "$RC" -eq 0 ] && ok "check.sh postgres rend 0 avec une URL" || ko "check.sh postgres rend 0 avec une URL" "rc=$RC"
  expected='test --locked -p doctrust-driver-postgres -p doctrust-load -p doctrust-conformance --features doctrust-driver-postgres/test-postgres,doctrust-load/test-postgres,doctrust-conformance/test-postgres'
  if [ "$(cat "$TMP/cargo.log" 2>/dev/null)" = "$expected" ]; then ok "postgres lance les tests du pilote, de la charge et de la conformité"
  else ko "postgres lance les tests du pilote, de la charge et de la conformité" "$(cat "$TMP/cargo.log" 2>/dev/null)"; fi
}

test_current_code_passes_every_control
test_a_single_control_can_be_run
test_postgres_without_url_fails_clearly
test_postgres_runs_every_server_test
test_unknown_control_is_refused_before_any_run
test_misformatted_code_fails_fmt
test_clippy_warning_fails_clippy
test_failing_test_fails_test
test_stale_lockfile_is_refused_not_rewritten

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
