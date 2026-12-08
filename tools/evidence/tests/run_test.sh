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

# --- E0.2.b : commandes, sorties et code retour --------------------------------

test_outputs_and_exit_code_are_kept() {
  record --task E0.2 -- sh -c 'echo "sortie standard"; echo "sortie erreur" >&2; exit 3'
  check "le code retour de la commande est rendu" test "$RC" -eq 3
  check "stdout.log contient la sortie standard" grep -qx 'sortie standard' "$DIR/stdout.log"
  check "stderr.log contient la sortie d'erreur" grep -qx 'sortie erreur' "$DIR/stderr.log"
  check "stdout.log ne mélange pas la sortie d'erreur" sh -c "test -f '$DIR/stdout.log' && ! grep -q 'sortie erreur' '$DIR/stdout.log'"
  check "commands.txt rejoue la commande avec ses guillemets" \
    grep -qxF "sh -c 'echo \"sortie standard\"; echo \"sortie erreur\" >&2; exit 3'" "$DIR/commands.txt"
  check "commands.txt indique le répertoire de lancement" grep -qxF "# cwd: $PWD" "$DIR/commands.txt"
  check "la sortie standard reste visible pour l'appelant" grep -qx 'sortie standard' "$TMP/out"
}

test_missing_command_is_recorded_as_failure() {
  record --task E0.2 -- commande-introuvable-doctrust
  check "une commande introuvable rend 127" test "$RC" -eq 127
  check "son erreur est dans stderr.log" test -s "$DIR/stderr.log"
}

# --- E0.2.c : run.json ---------------------------------------------------------

jqcheck() { # jqcheck <nom> <filtre booléen>
  if jq -e "$2" "$DIR/run.json" >/dev/null 2>&1; then ok "$1"; else ko "$1" "$2"; fi
}

test_run_json_describes_the_run() {
  FAKE_CARGO='printf "%s\n" "test a ... ok" "test result: ok. 4 passed; 1 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.00s" "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"'
  record --task E0.2 --param profile=sqlite --seed 42 \
    --toolchain "rust:1.99.1-bookworm" --server "sqlite 3.46" --driver "sqlx 0.9" -- sh -c "$FAKE_CARGO"
  check "run.json est un JSON valide" jq -e . "$DIR/run.json"
  jqcheck "IDs de tâche et de run" ".task_id == \"E0.2\" and .run_id == \"$(basename "$DIR")\""
  jqcheck "révision complète du commit" ".revision.commit == \"$(git -C "$ROOT_DIR" rev-parse HEAD)\""
  jqcheck "état Git : branche et propreté" '(.git.branch | type == "string") and (.git.dirty | type == "boolean") and (.git.status | type == "array")'
  jqcheck "OS, noyau et architecture" ".host.os == \"$(uname -s)\" and .host.arch == \"$(uname -m)\" and .host.kernel == \"$(uname -r)\""
  jqcheck "toolchain, serveur et pilotes déclarés" '.toolchain == "rust:1.99.1-bookworm" and .server == "sqlite 3.46" and .drivers == ["sqlx 0.9"]'
  jqcheck "commande sous forme de liste d'arguments" '.command[0] == "sh" and .command[1] == "-c" and (.command | length) == 3'
  jqcheck "paramètres déclarés et graine" '.params == {"profile": "sqlite"} and .seed == "42"'
  jqcheck "horaires UTC ISO 8601" '[.started_at, .finished_at] | all(test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$"))'
  jqcheck "code retour" '.exit_code == 0'
  jqcheck "compteurs cumulés sur les binaires de test" '.counts == {"passed": 7, "failed": 1, "skipped": 2}'
  jqcheck "fichiers produits avec SHA-256" '[.files[].path] == ["commands.txt", "stderr.log", "stdout.log"] and (.files | all(.sha256 | test("^[0-9a-f]{64}$")))'
  sum=$(sha256sum "$DIR/stdout.log" | cut -d' ' -f1)
  jqcheck "l'empreinte correspond au fichier" ".files[] | select(.path == \"stdout.log\") | .sha256 == \"$sum\""
}

# Hors dépôt lisible (dossier hors Git, « dubious ownership » en CI) : l'état Git
# est inconnu, pas propre.
test_unreadable_git_state_is_null() {
  mkdir -p "$TMP/hors-git"
  (cd "$TMP/hors-git" && GIT_CEILING_DIRECTORIES="$TMP" "$RUN" --task E0.2 -- true) >"$TMP/out" 2>"$TMP/err"
  DIR=$(sed -n 's/^preuve: //p' "$TMP/err" | tail -n 1)
  jqcheck "commit inconnu hors dépôt" '.revision.commit == null and .git.branch == null'
  jqcheck "propreté inconnue hors dépôt (null, pas false)" '.git.dirty == null'
}

test_absent_values_are_null() {
  record --task E0.2 -- true
  jqcheck "sans valeur déclarée : null, pas de valeur inventée" '.toolchain == null and .server == null and .drivers == [] and .seed == null and .params == {}'
  jqcheck "sans sortie de cargo test : compteurs null" '.counts == {"passed": null, "failed": null, "skipped": null}'
}

test_invalid_param_is_refused() {
  record --task E0.2 --param sans-egal -- true
  check "un paramètre sans clé=valeur est refusé" test "$RC" -eq 64
}

# --- E0.2.d : aucun secret dans les preuves ------------------------------------

# absent <nom> <valeur> : la valeur n'apparaît dans aucun fichier du run.
absent() {
  if [ -z "$DIR" ] || [ ! -d "$DIR" ]; then ko "$1" "dossier du run absent"; return; fi
  if grep -rqF -- "$2" "$DIR"; then ko "$1" "$(grep -rlF -- "$2" "$DIR" | tr '\n' ' ')"; else ok "$1"; fi
}

test_dsn_password_is_masked() {
  record --task E0.2 -- sh -c 'echo "connexion postgres://app:mdp-dsn-1@db:5432/x"; echo "echec postgresql://app:mdp-dsn-1@db/x" >&2'
  absent "le mot de passe d'un DSN n'apparaît dans aucun fichier" mdp-dsn-1
  check "le DSN reste lisible sans son mot de passe" grep -qF 'postgres://app:***@db:5432/x' "$DIR/stdout.log"
}

test_secret_environment_values_are_masked() {
  DOCTRUST_TEST_TOKEN=jeton-de-test-42 record --task E0.2 -- sh -c 'echo "jeton=$DOCTRUST_TEST_TOKEN"'
  absent "la valeur d'une variable *TOKEN* n'apparaît dans aucun fichier" jeton-de-test-42
  check "la sortie garde la place du secret" grep -qxF 'jeton=***' "$DIR/stdout.log"
}

test_secret_assignments_and_headers_are_masked() {
  record --task E0.2 -- env DB_PASSWORD=mdp-affecte-7 sh -c 'echo "Authorization: Bearer porteur-99"'
  absent "une affectation PASSWORD=… n'apparaît dans aucun fichier" mdp-affecte-7
  absent "un jeton Bearer n'apparaît dans aucun fichier" porteur-99
  check "la clé masquée reste identifiable" grep -qF 'DB_PASSWORD=***' "$DIR/commands.txt"
}

test_secret_params_are_masked() {
  record --task E0.2 --param api_token=param-secret-3 --param profile=sqlite -- true
  absent "un paramètre secret n'apparaît dans aucun fichier" param-secret-3
  jqcheck "le paramètre secret est déclaré masqué" '.params == {"api_token": "***", "profile": "sqlite"}'
}

# --- E0.2.e : un cas ignoré porte son motif ------------------------------------

test_ignored_cases_carry_their_reason() {
  FAKE='printf "%s\n" "test identity::a ... ok" "test pg::needs_server ... ignored, serveur PostgreSQL requis" "test slow::endurance ... ignored" "test result: ok. 1 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.00s"'
  record --task E0.2 -- sh -c "$FAKE"
  jqcheck "chaque cas ignoré est listé avec son motif" '.skipped == [{"name": "pg::needs_server", "reason": "serveur PostgreSQL requis"}, {"name": "slow::endurance", "reason": null}]'
  jqcheck "un cas ignoré sans motif est signalé" '.warnings == ["cas ignoré sans motif : slow::endurance"]'
  jqcheck "le compteur skipped correspond à la liste" '.counts.skipped == (.skipped | length)'
}

test_no_ignored_case_gives_empty_lists() {
  record --task E0.2 -- true
  jqcheck "sans cas ignoré : listes vides" '.skipped == [] and .warnings == []'
}

# --- E0.2.f : fiche de reprise d'un échec --------------------------------------

test_failure_produces_a_resume_sheet() {
  FAIL='printf "%s\n" "test identity::a ... ok" "test identity::b ... FAILED" "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"; echo "connexion postgres://app:mdp-reprise-5@db/x refusée" >&2; exit 101'
  record --task E0.2 --scope "carte d'identité" --tried "cargo clean" --tried "relance isolée" \
    --next "lire identity::b dans stdout.log" -- sh -c "$FAIL"
  sheet="$DIR/reprise.md"
  check "un échec produit reprise.md" test -s "$sheet"
  check "la fiche donne le code retour" grep -qF 'Code retour : 101' "$sheet"
  check "la fiche cite le symptôme" grep -qF 'test identity::b ... FAILED' "$sheet"
  check "la fiche donne le scope affecté" grep -qF "Scope affecté : carte d'identité" "$sheet"
  check "la fiche liste les corrections essayées" sh -c "grep -qxF -- '- cargo clean' '$sheet' && grep -qxF -- '- relance isolée' '$sheet'"
  check "la fiche donne la prochaine action" grep -qF 'Prochaine action : lire identity::b dans stdout.log' "$sheet"
  check "la fiche donne la commande de relance" grep -qF "cd $PWD && sh -c" "$sheet"
  absent "le symptôme cité est déjà masqué" mdp-reprise-5
  jqcheck "reprise.md figure dans les fichiers produits" '[.files[].path] | index("reprise.md") != null'
}

test_failure_without_details_states_what_is_missing() {
  record --task E0.2 -- sh -c 'exit 2'
  check "sans scope déclaré, la fiche le dit" grep -qF 'Scope affecté : non renseigné' "$DIR/reprise.md"
  check "sans correction essayée, la fiche le dit" grep -qxF -- '- aucune' "$DIR/reprise.md"
  check "sans prochaine action, la fiche propose l'analyse et la relance" grep -qF 'Prochaine action : analyser le symptôme' "$DIR/reprise.md"
}

test_success_has_no_resume_sheet() {
  record --task E0.2 --scope "carte d'identité" -- true
  check "un succès ne produit pas de fiche de reprise" test ! -e "$DIR/reprise.md"
}

# --- Constats de revue : masquage sûr, interruption, signaux ------------------

test_run_json_stays_valid_when_masking() {
  FEATURE_TOKEN=true record --task E0.2 -- sh -c 'echo "API_TOKEN=abc12345"'
  check "run.json reste un JSON valide après masquage" jq -e . "$DIR/run.json"
  jqcheck "un secret égal à un mot-clé JSON ne corrompt pas run.json" '.git.dirty | type == "boolean"'
  absent "une affectation entre guillemets n'apparaît dans aucun fichier" abc12345
}

test_secret_with_quotes_does_not_leak() {
  X_TOKEN='ab"cd\ef' record --task E0.2 -- env 'X_TOKEN=ab"cd\ef' printenv X_TOKEN
  check "run.json reste valide avec un secret à guillemets" jq -e . "$DIR/run.json"
  absent "aucune partie d'un secret à guillemets ne fuit" 'cd\ef'
  absent "aucune partie d'un secret à guillemets ne fuit (JSON échappé)" 'cd\\ef'
}

test_short_secret_value_keeps_counts() {
  DB_PASSWORD=test record --task E0.2 -- sh -c 'printf "%s\n" "test lent ... ignored, motif court" "test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s"'
  jqcheck "un secret court ne détruit pas les compteurs" '.counts == {"passed": 2, "failed": 0, "skipped": 1}'
  jqcheck "un secret court ne détruit pas la liste des cas ignorés" '.skipped == [{"name": "lent", "reason": "motif court"}]'
}

test_tty_output_is_normalised() {
  record --task E0.2 -- sh -c 'printf "test a ... \033[33mignored\033[0m, motif\r\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\r\n"'
  jqcheck "sortie pseudo-TTY : le cas ignoré garde son motif" '.skipped == [{"name": "a", "reason": "motif"}] and .counts.skipped == 1'
}

test_other_secret_forms_are_masked() {
  record --task E0.2 -- sh -c 'echo "--password hunter22"; echo "password: \"hunter33\""; echo "postgres://u:ab/cd55@h/x"'
  absent "--password <valeur> est masqué" hunter22
  absent "password: \"<valeur>\" est masqué" hunter33
  absent "un mot de passe d'URL contenant / est masqué" 'ab/cd55'
}

test_interrupted_run_is_finalised_and_masked() {
  start=$(date +%s)
  SECRET_X=fuite-signal-1 "$RUN" --task E0.2 -- sh -c 'echo "$SECRET_X"; exec sleep 30' >"$TMP/out" 2>"$TMP/err" &
  pid=$!
  sleep 1
  kill -TERM "$pid"
  wait "$pid"
  RC=$?
  DIR=$(sed -n 's/^preuve: //p' "$TMP/err" | tail -n 1)
  check "un run interrompu rend 128 + signal" test "$RC" -eq 143
  check "la commande interrompue est arrêtée" test $(( $(date +%s) - start )) -lt 15
  jqcheck "un run interrompu a son run.json" '.exit_code == 143 and (.warnings | index("run interrompu par le signal TERM") != null)'
  absent "un run interrompu ne laisse aucun secret en clair" fuite-signal-1
}

test_nonzero_exit_without_counted_failure_warns() {
  record --task E0.2 -- sh -c 'exit 3'
  jqcheck "un échec sans test en échec compté est signalé" '.warnings | index("code retour 3 sans test en échec compté") != null'
}

test_skipped_mismatch_warns() {
  record --task E0.2 -- sh -c 'echo "test result: ok. 0 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out"'
  jqcheck "un écart entre cas ignorés comptés et listés est signalé" '.warnings | index("2 cas ignorés comptés, 0 listés") != null'
}

test_unsafe_ids_are_refused() {
  record --task "$(printf 'a\nb')" -- true
  check "un ID de tâche contenant un retour à la ligne est refusé" test "$RC" -eq 64
  DOCTRUST_RUN_STAMP=../x record --task E0.2 -- true
  check "un horodatage forcé non conforme est refusé" test "$RC" -eq 64
}

test_artifacts_are_ignored_by_git
test_run_gets_its_own_directory
test_colliding_runs_get_a_suffix
test_invalid_task_id_is_refused
test_default_root_is_the_main_checkout
test_outputs_and_exit_code_are_kept
test_missing_command_is_recorded_as_failure
test_run_json_describes_the_run
test_unreadable_git_state_is_null
test_absent_values_are_null
test_invalid_param_is_refused
test_dsn_password_is_masked
test_secret_environment_values_are_masked
test_secret_assignments_and_headers_are_masked
test_secret_params_are_masked
test_ignored_cases_carry_their_reason
test_no_ignored_case_gives_empty_lists
test_failure_produces_a_resume_sheet
test_failure_without_details_states_what_is_missing
test_success_has_no_resume_sheet
test_run_json_stays_valid_when_masking
test_secret_with_quotes_does_not_leak
test_short_secret_value_keeps_counts
test_tty_output_is_normalised
test_other_secret_forms_are_masked
test_interrupted_run_is_finalised_and_masked
test_nonzero_exit_without_counted_failure_warns
test_skipped_mismatch_warns
test_unsafe_ids_are_refused

printf '\n%s passed; %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
