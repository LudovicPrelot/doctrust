#!/bin/sh
# Tests de l'épinglage de la chaîne Rust (docs/plan.md § E0.3 point 1).
# Lancement depuis la racine du dépôt : sh tools/ci/tests/toolchain_test.sh
# Dépendances hôte : sh, git, docker (image rust:<canal>-bookworm, réseau pour
# installer rustfmt et clippy au premier appel de rustup).
set -u

ROOT_DIR=$(git rev-parse --show-toplevel) || exit 2
FILE="$ROOT_DIR/rust-toolchain.toml"

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }

# Valeur d'une clé chaîne de la section [toolchain] : toml_string <clé>
toml_string() {
  sed -n "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*[\"']\\([^\"']*\\)[\"'].*/\\1/p" "$FILE" | head -n 1
}

# --- E0.3.a : la chaîne de référence est épinglée ------------------------------

test_toolchain_file_pins_an_exact_release() {
  if [ ! -f "$FILE" ]; then
    ko "rust-toolchain.toml existe à la racine" "$FILE"
    return
  fi
  ok "rust-toolchain.toml existe à la racine"
  channel=$(toml_string channel)
  if printf '%s' "$channel" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
    ok "le canal est une version exacte ($channel)"
  else
    ko "le canal est une version exacte" "channel='$channel'"
  fi
}

test_container_uses_the_pinned_toolchain() {
  channel=$(toml_string channel)
  [ -n "$channel" ] || { ko "le conteneur applique l'épinglage" "canal illisible"; return; }
  image="rust:$channel-bookworm"
  out=$(docker run --rm -v "$ROOT_DIR:/w" -w /w "$image" sh -c \
    'rustup show active-toolchain 2>/dev/null | head -n 1 && rustup component list --installed && rustc -V && cargo -V && cargo fmt --version && cargo clippy --version')
  rc=$?
  if [ "$rc" -eq 0 ]; then ok "rustc, cargo, rustfmt et clippy répondent dans $image"
  else ko "rustc, cargo, rustfmt et clippy répondent dans $image" "rc=$rc $(printf '%s' "$out" | tail -n 3)"; fi
  # Seule la ligne de la chaîne active prouve l'épinglage : le tag de l'image
  # porte déjà la même version.
  if printf '%s\n' "$out" | head -n 1 | grep -Eq "^$channel-[^ ]+ \\(overridden by '.*/rust-toolchain\\.toml'\\)"; then
    ok "la chaîne active vient de rust-toolchain.toml"
  else
    ko "la chaîne active vient de rust-toolchain.toml" "$(printf '%s' "$out" | head -n 1)"
  fi
  for component in rustfmt clippy; do
    if printf '%s\n' "$out" | grep -q "^$component-"; then
      ok "le composant $component est installé par l'épinglage"
    else
      ko "le composant $component est installé par l'épinglage"
    fi
  done
  if printf '%s\n' "$out" | grep -Fq "rustc $channel "; then
    ok "rustc -V annonce $channel"
  else
    ko "rustc -V annonce $channel" "$(printf '%s\n' "$out" | grep '^rustc' || true)"
  fi
}

test_toolchain_file_pins_an_exact_release
test_container_uses_the_pinned_toolchain

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
