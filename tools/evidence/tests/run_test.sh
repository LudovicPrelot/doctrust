#!/bin/sh
# Tests de l'enregistreur de preuves tools/evidence/run.sh.
# Lancement depuis la racine du dépôt : sh tools/evidence/tests/run_test.sh
# Dépendances hôte : sh, git, jq, sha256sum.
set -u

ROOT_DIR=$(git rev-parse --show-toplevel) || exit 2
RUN="$ROOT_DIR/tools/evidence/run.sh"
TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT INT TERM
export DOCTRUST_ARTIFACTS="$TMP/artifacts"

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
check() { # check <nom> <commande...>
  name=$1; shift
  if "$@" >/dev/null 2>&1; then ok "$name"; else ko "$name" "$*"; fi
}

# Exécute l'enregistreur ; renseigne RC et DIR (dossier du run, lu sur stderr).
record() {
  "$RUN" "$@" >"$TMP/out" 2>"$TMP/err"
  RC=$?
  DIR=$(sed -n 's/^preuve: //p' "$TMP/err" | tail -n 1)
}

# --- E0.2.a : un dossier de preuves par run, hors Git -------------------------

test_artifacts_are_ignored_by_git() {
  check "artifacts/ est ignoré par Git" git -C "$ROOT_DIR" check-ignore -q artifacts/E0.2/run/run.json
}

test_run_gets_its_own_directory() {
  record --task E0.2 -- true
  check "le run crée artifacts/<task-id>/<run-id>/" test -d "$DIR"
  case $DIR in
    "$DOCTRUST_ARTIFACTS"/E0.2/*) ok "le dossier est rangé sous l'ID de tâche" ;;
    *) ko "le dossier est rangé sous l'ID de tâche" "$DIR" ;;
  esac
  run_id=$(basename "$DIR")
  short=$(git -C "$ROOT_DIR" rev-parse --short HEAD)
  if printf '%s' "$run_id" | grep -Eq "^[0-9]{8}T[0-9]{6}Z-$short\$"; then
    ok "run-id = date UTC + commit abrégé"
  else
    ko "run-id = date UTC + commit abrégé" "$run_id"
  fi
}

test_colliding_runs_get_a_suffix() {
  DOCTRUST_RUN_STAMP=20260101T000000Z record --task E0.2 -- true
  first=$DIR
  DOCTRUST_RUN_STAMP=20260101T000000Z record --task E0.2 -- true
  second=$DIR
  if [ -n "$first" ] && [ -n "$second" ] && [ "$first" != "$second" ] && [ "$second" = "$first-2" ]; then
    ok "une collision de run-id reçoit un suffixe"
  else
    ko "une collision de run-id reçoit un suffixe" "$first / $second"
  fi
}

test_invalid_task_id_is_refused() {
  for bad in "../evil" "a/b" ".." ""; do
    record --task "$bad" -- true
    if [ "$RC" -eq 64 ] && [ -z "$DIR" ] && [ ! -e "$TMP/evil" ]; then
      ok "l'ID de tâche « $bad » est refusé"
    else
      ko "l'ID de tâche « $bad » est refusé" "rc=$RC dir=$DIR"
    fi
  done
}

test_default_root_is_the_main_checkout() {
  common=$(git -C "$ROOT_DIR" rev-parse --path-format=absolute --git-common-dir)
  expected="$(dirname "$common")/artifacts"
  got=$(env -u DOCTRUST_ARTIFACTS "$RUN" --print-root 2>/dev/null)
  if [ "$got" = "$expected" ]; then
    ok "par défaut, les preuves vont dans le checkout principal"
  else
    ko "par défaut, les preuves vont dans le checkout principal" "$got != $expected"
  fi
}

test_artifacts_are_ignored_by_git
test_run_gets_its_own_directory
test_colliding_runs_get_a_suffix
test_invalid_task_id_is_refused
test_default_root_is_the_main_checkout

printf '\n%s passed; %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
