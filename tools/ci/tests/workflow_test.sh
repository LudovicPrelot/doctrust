#!/bin/sh
# Tests statiques du workflow CI .github/workflows/ci.yml (docs/plan.md § E0.3).
# Lancement depuis la racine du dépôt : sh tools/ci/tests/workflow_test.sh
# Dépendances : sh, git, grep, sed (rejoué aussi par le job fmt de la CI).
# L'exécution réelle se constate sur GitHub.
set -u

ROOT_DIR=$(git rev-parse --show-toplevel 2>/dev/null) || ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
WF="$ROOT_DIR/.github/workflows/ci.yml"
CHANNEL=$(sed -n "s/^[[:space:]]*channel[[:space:]]*=[[:space:]]*[\"']\\([^\"']*\\)[\"'].*/\\1/p" \
  "$ROOT_DIR/rust-toolchain.toml" | head -n 1)
[ -n "$CHANNEL" ] || { echo 'workflow_test: canal introuvable dans rust-toolchain.toml' >&2; exit 2; }

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
has() { # has <nom> <motif grep -E>
  if grep -Eq "$2" "$WF"; then ok "$1"; else ko "$1" "motif absent : $2"; fi
}
has_not() { # has_not <nom> <motif grep -E>
  if grep -Eq "$2" "$WF"; then ko "$1" "$(grep -En "$2" "$WF" | head -n 1)"; else ok "$1"; fi
}

# --- E0.3.c : la CI rejoue les contrôles locaux -------------------------------

if [ ! -f "$WF" ]; then
  ko ".github/workflows/ci.yml existe" "$WF"
else
  ok ".github/workflows/ci.yml existe"
  # Le bloc on: est figé : tout push et toute pull request, sans filtre.
  on_block=$(sed -n '/^on:/,/^[^[:space:]]/p' "$WF" | sed '$d' | grep -v '^[[:space:]]*$' | tr -d ' ' | tr '\n' ' ')
  if [ "$on_block" = "on: push: pull_request: " ]; then
    ok "déclenché sur chaque push et chaque pull request, sans filtre"
  else
    ko "déclenché sur chaque push et chaque pull request, sans filtre" "$on_block"
  fi
  has_not "pas de pull_request_target" 'pull_request_target'
  has "permissions limitées à contents: read" '^[[:space:]]*contents:[[:space:]]*read[[:space:]]*$'
  has_not "aucun droit d'écriture" ':[[:space:]]*write([[:space:]]|$)|write-all'
  has_not "aucun secret" 'secrets\.'
  images=$(sed -n 's/^[[:space:]]*image:[[:space:]]*\([^[:space:]#]*\).*/\1/p' "$WF")
  if [ "$images" = "rust:$CHANNEL-bookworm" ]; then
    ok "une seule image, alignée sur rust-toolchain.toml (rust:$CHANNEL-bookworm)"
  else
    ko "une seule image, alignée sur rust-toolchain.toml (rust:$CHANNEL-bookworm)" "$(printf '%s' "$images" | tr '\n' ' ')"
  fi
  has_not "les actions sont épinglées par SHA" 'uses:[[:space:]]*[^[:space:]]+@([^0-9a-f[:space:]]|[0-9a-f]{0,39}([^0-9a-f]|$))'
  has "un job par contrôle (matrice fmt, clippy, test)" 'control:[[:space:]]*\[[[:space:]]*fmt,[[:space:]]*clippy,[[:space:]]*test[[:space:]]*\]'
  has "un échec n'annule pas les autres contrôles" 'fail-fast:[[:space:]]*false'
  has "main n'annule pas ses runs" "cancel-in-progress:[[:space:]]*\\$\\{\\{[[:space:]]*github\\.ref != 'refs/heads/main'"
  has "le job appelle le point d'entrée local" 'sh tools/ci/check\.sh "?\$\{\{ matrix\.control \}\}"?'
  has "la CI rejoue ce test" 'sh tools/ci/tests/workflow_test\.sh'
  # E0.3.d : les preuves des runs CI sont exportées (docs/plan.md § E0.2 point 1).
  has "le contrôle passe par l'enregistreur de preuves" 'sh tools/evidence/run\.sh --task ci '
  has "les preuves vont dans artifacts/ du checkout" 'DOCTRUST_ARTIFACTS="\$GITHUB_WORKSPACE/artifacts"'
  has "les preuves sont publiées en artefact CI" 'uses:[[:space:]]*actions/upload-artifact@'
  has "un nom d'artefact par contrôle" 'name:[[:space:]]*preuves-\$\{\{ matrix\.control \}\}[[:space:]]*$'
  has "l'artefact reprend le dossier de DOCTRUST_ARTIFACTS" '^[[:space:]]*path:[[:space:]]*artifacts/[[:space:]]*$'
  has "git lit le checkout malgré le root du conteneur" 'git config --global --add safe\.directory "\$GITHUB_WORKSPACE"'
  if grep -B2 'actions/upload-artifact@' "$WF" | grep -Eq 'if:[[:space:]]*always\(\)'; then
    ok "les preuves sont publiées même en échec"
  else
    ko "les preuves sont publiées même en échec"
  fi
  # K1.2.e : compilation et check-map sous Linux (sensible à la casse) et Windows.
  has "un job chemins sur Linux et Windows" 'os:[[:space:]]*\[[[:space:]]*ubuntu-latest,[[:space:]]*windows-latest[[:space:]]*\]'
  has "le job chemins tourne sur l'OS de la matrice" 'runs-on:[[:space:]]*\$\{\{ matrix\.os \}\}'
  has "la chaîne vient de rust-toolchain.toml" 'rustup toolchain install[[:space:]]*$'
  has "le job chemins compile le workspace" 'cargo build --locked --workspace --all-targets'
  has "le job chemins lance les tests des miroirs" 'cargo test --locked --workspace'
  has "le job chemins lance check-map sur le checkout" 'tools/compat/check-map\.py --root \.'
  others=$(grep -Eo 'rust:[0-9][^[:space:]"]*' "$WF" | grep -Fxv "rust:$CHANNEL-bookworm" || true)
  if [ -z "$others" ]; then ok "toute mention d'image Rust suit le canal"
  else ko "toute mention d'image Rust suit le canal" "$(printf '%s' "$others" | tr '\n' ' ')"; fi
fi

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
