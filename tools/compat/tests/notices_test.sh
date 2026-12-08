#!/bin/sh
# Tests de THIRD_PARTY_NOTICES.md (docs/compatibilite-php.md § K1.1 point 1).
# Lancement depuis la racine du dépôt : sh tools/compat/tests/notices_test.sh
# Dépendances hôte : sh, git, jq. Le contrôle de fraîcheur demande ../doctrine-php.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
NOTICES="$ROOT_DIR/THIRD_PARTY_NOTICES.md"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/notices.sh"

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

# --- K1.1.b : provenance et licences ------------------------------------------

test_notices_file_exists() {
  if [ -f "$NOTICES" ]; then ok "THIRD_PARTY_NOTICES.md existe à la racine"
  else ko "THIRD_PARTY_NOTICES.md existe à la racine" "$NOTICES"; fi
}

test_every_source_has_its_notice() {
  [ -f "$NOTICES" ] || { ko "chaque entrée de sources.json a sa notice" "fichier absent"; return; }
  jq -r '.repositories[] | [.package, (.version // "non publiée"), .revision, .origin] | @tsv' "$SOURCES" > "$TMP/entries"
  tab=$(printf '\t')
  while IFS=$tab read -r pkg version rev origin; do
    # La section d'un paquet va de son titre au titre suivant.
    section=$(awk -v h="## $pkg" '$0 == h {on = 1; print; next} /^## / {on = 0} on' "$NOTICES")
    if [ -z "$section" ]; then ko "$pkg a sa section dans THIRD_PARTY_NOTICES.md"; continue; fi
    missing=""
    for want in "Version : $version" "Commit : \`$rev\`" "Origine : $origin" "Licence : "; do
      printf '%s\n' "$section" | grep -Fq -- "$want" || missing="$missing « $want »"
    done
    # Sans ../doctrine-php (CI), seul ce contrôle garantit le copyright conservé.
    if ! printf '%s\n' "$section" | grep -q '^Copyright'; then
      missing="$missing « ligne Copyright du texte de licence »"
    fi
    if [ -z "$missing" ]; then ok "$pkg : origine, version, commit, licence et texte présents"
    else ko "$pkg : origine, version, commit, licence et texte présents" "manque :$missing"; fi
  done < "$TMP/entries"
}

test_no_orphan_notice() {
  [ -f "$NOTICES" ] || return
  orphans=$(sed -n 's/^## \(.*\)$/\1/p' "$NOTICES" | while read -r pkg; do
    jq -e --arg p "$pkg" '.repositories | any(.package == $p)' "$SOURCES" >/dev/null || printf '%s ' "$pkg"
  done)
  if [ -z "$orphans" ]; then ok "aucune notice sans entrée dans sources.json"
  else ko "aucune notice sans entrée dans sources.json" "$orphans"; fi
}

test_notices_are_regenerated_from_sources() {
  php_root="$ROOT_DIR/$(jq -r .php_root "$SOURCES")"
  if [ ! -d "$php_root" ]; then
    skip "THIRD_PARTY_NOTICES.md est à jour de sources.json" "$php_root absent (CI ou clone isolé)"
    return
  fi
  if ! sh "$SCRIPT" > "$TMP/generated" 2>"$TMP/stderr"; then
    ko "notices.sh génère les notices" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  ok "notices.sh génère les notices"
  if cmp -s "$TMP/generated" "$NOTICES"; then ok "THIRD_PARTY_NOTICES.md est à jour de sources.json"
  else ko "THIRD_PARTY_NOTICES.md est à jour de sources.json" "régénérer : sh tools/compat/notices.sh > THIRD_PARTY_NOTICES.md"; fi
}

test_generator_reads_the_pinned_revision() {
  php_root="$ROOT_DIR/$(jq -r .php_root "$SOURCES")"
  [ -d "$php_root" ] || { skip "notices.sh échoue sur une révision inconnue" "$php_root absent"; return; }
  jq '(.repositories[] | select(.package == "doctrine/orm") | .revision) = "0000000000000000000000000000000000000000"' \
    "$SOURCES" > "$TMP/sources.json"
  sh "$SCRIPT" --sources "$TMP/sources.json" >/dev/null 2>"$TMP/stderr"
  rc=$?
  if [ "$rc" -eq 1 ] && grep -q 'doctrine/orm' "$TMP/stderr"; then ok "notices.sh échoue sur une révision inconnue (rc=1, paquet nommé)"
  else ko "notices.sh échoue sur une révision inconnue" "rc=$rc $(tail -n 2 "$TMP/stderr")"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

test_notices_file_exists
test_every_source_has_its_notice
test_no_orphan_notice
test_notices_are_regenerated_from_sources
test_generator_reads_the_pinned_revision

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
