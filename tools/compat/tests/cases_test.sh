#!/bin/sh
# Tests des cas exécutables (docs/compatibilite-php.md § K1.1 point 3).
# Lancement : sh tools/compat/tests/cases_test.sh
# Dépendances hôte : sh, jq ; docker pour l'exécution des cas.
# DOCTRUST_COMPAT_STATIC=1 ne lance que les cas statiques.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
PROFILE="$ROOT_DIR/contracts/compat/php/profiles/caracal.json"
CASES="$ROOT_DIR/tools/compat/cases"
SCRIPT="$ROOT_DIR/tools/compat/cases.sh"

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

# --- K1.1.f : usages hors surface publique -------------------------------------

test_profile_lists_special_usages() {
  n=$(jq '.special_usages | length' "$PROFILE")
  if [ "${n:-0}" -gt 0 ]; then ok "le profil recense $n usages hors surface publique (événements, extensions, API interne)"
  else ko "le profil recense les usages hors surface publique" "special_usages vide ou absent"; return; fi
  kinds=$(jq -c '[.special_usages[].kind] | unique' "$PROFILE")
  if [ "$kinds" = '["event","extension","filter","internal_api"]' ]; then ok "événements, extensions, filtre et API interne sont couverts"
  else ko "événements, extensions, filtre et API interne sont couverts" "$kinds"; fi
  bad=$(jq -r '.special_usages[] | select((.case // "") == "" or (.reason // "") == "") | .name' "$PROFILE")
  if [ -z "$bad" ]; then ok "chaque usage porte son motif et son cas"
  else ko "chaque usage porte son motif et son cas" "$bad"; fi
  missing=$(jq -r '.special_usages[].case' "$PROFILE" | sort -u | while read -r c; do
    [ -f "$CASES/$c.php" ] || printf '%s ' "$c"
  done)
  if [ -z "$missing" ]; then ok "chaque cas cité existe sous tools/compat/cases/"
  else ko "chaque cas cité existe sous tools/compat/cases/" "$missing"; fi
  noevidence=$(jq -r '.special_usages[] | select(.kind != "extension" and (.evidence | length) == 0) | .name' "$PROFILE")
  if [ -z "$noevidence" ]; then ok "chaque usage applicatif a au moins un fichier de Caracal en preuve"
  else ko "chaque usage applicatif a un fichier en preuve" "$noevidence"; fi
}

test_cases_run_green() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "les cas tournent et réussissent sur la combinaison de référence" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  sh "$SCRIPT" > "$TMP/out" 2>"$TMP/stderr"
  rc=$?
  total=$(ls "$CASES"/*.php | grep -vc '/bootstrap\.php$')
  lines=$(jq -s 'length' "$TMP/out" 2>/dev/null || echo 0)
  red=$(jq -r 'select(.ok | not) | .case' "$TMP/out" 2>/dev/null | tr '\n' ' ')
  if [ "$rc" -eq 0 ] && [ "$lines" = "$total" ] && [ -z "$red" ]; then ok "les $total cas réussissent (rc=0, une ligne JSON par cas)"
  else ko "les $total cas réussissent" "rc=$rc lignes=$lines en échec : $red $(grep -m1 -E 'Fatal|Uncaught' "$TMP/stderr")"; fi
  # Chaque cas cité par le profil a produit son rapport.
  jq -r '.special_usages[].case' "$PROFILE" | sort -u > "$TMP/cited"
  for c in $(cat "$TMP/cited"); do
    id=$(sed -n "s/^\\\\report('\\([^']*\\)'.*/\\1/p; s/^report('\\([^']*\\)'.*/\\1/p" "$CASES/$c.php" | head -n 1)
    if jq -e --arg id "$id" 'select(.case == $id and .ok)' "$TMP/out" >/dev/null 2>&1; then ok "le cas $c ($id) a réussi"
    else ko "le cas $c a réussi" "id=$id"; fi
  done
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

test_profile_lists_special_usages
test_cases_run_green

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
